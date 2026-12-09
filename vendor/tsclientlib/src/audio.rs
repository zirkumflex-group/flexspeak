//! Handle receiving audio.
//!
//! The [`AudioHandler`] collects all incoming audio packets and queues them per
//! client. It decodes the audio, handles out-of-order packets and missing
//! packets. It automatically adjusts the queue length based on the jitter of
//! incoming packets.

use std::cmp::Reverse;
use std::collections::{HashMap, VecDeque};
use std::convert::TryInto;
use std::fmt::Debug;
use std::hash::Hash;

use audiopus::coder::Decoder;
#[cfg(feature = "audiopus-unstable")]
use audiopus::coder::GenericCtl;
use audiopus::{packet, Channels, SampleRate};
use thiserror::Error;
use tracing::{debug, info_span, trace, warn, Span};
use tsproto_packets::packets::{AudioData, CodecType, InAudioBuf};

use crate::ClientId;

const SAMPLE_RATE: SampleRate = SampleRate::Hz48000;
const CHANNELS: Channels = Channels::Stereo;
const CHANNEL_NUM: usize = 2;
/// After this many samples with nothing real to play, we assume the stream stopped: 500 ms.
///
/// Counted in time, not packets. A burst of three lost or late packets is 60 ms, and a talker
/// taken away for that loses what is queued and waits for a new buffer in the middle of a
/// sentence or a song.
const MAX_CONCEALED_SAMPLES: usize = 48_000 / 2;
/// Store the buffer sizes for the last `LAST_BUFFER_SIZE_COUNT` packets.
const LAST_BUFFER_SIZE_COUNT: u8 = 255;
/// The amount of samples to maximally buffer. Equivalent to 0.5 s.
const MAX_BUFFER_SIZE: usize = 48_000 / 2;
/// Maximum number of packets in the queue.
const MAX_BUFFER_PACKETS: usize = 50;
/// Buffer for maximal 0.5 s without playing anything.
const MAX_BUFFER_TIME: usize = 48_000 / 2;
/// Play one part in `step` faster when speeding-up.
const SPEED_CHANGE_STEPS: usize = 100;
/// The amount of samples a new talker waits for before playing: 40 ms. A packet that
/// arrives late then finds audio still queued, instead of a gap that has to be concealed.
const INITIAL_BUFFER_SAMPLES: usize = 2 * USUAL_FRAME_SIZE;
/// Speeding-up never takes the buffer below this many queued packets.
const MIN_BUFFER_PACKETS: u8 = 1;
/// The most a talker's buffer grows for packets that came after their turn: 8 frames, 160 ms.
/// A packet later than that is dropped without growing it, as a one-off.
const MAX_LATE_FRAMES: u8 = 8;
/// Frames played as received, with none of them late, before that growth shrinks by one
/// frame: 30 s of speech.
const LATE_DECAY_FRAMES: u32 = 1500;
/// The usual amount of samples in a frame.
///
/// Use 48 kHz, 20 ms frames (50 per second) and mono data (1 channel).
/// This means 1920 samples and 7.5 kiB.
const USUAL_FRAME_SIZE: usize = 48000 / 50;

type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Error)]
#[non_exhaustive]
pub enum Error {
	#[error("Failed to create opus decoder: {0}")]
	CreateDecoder(#[source] audiopus::Error),
	#[error("Opus decode failed: {error} (packet: {packet:?})")]
	Decode {
		#[source]
		error: audiopus::Error,
		packet: Option<Vec<u8>>,
	},
	#[error("Get duplicate packet id {0}")]
	Duplicate(u16),
	#[error("Failed to get packet samples: {0}")]
	GetPacketSample(#[source] audiopus::Error),
	#[error("Audio queue is full, dropping")]
	QueueFull,
	#[error("Audio packet is too late, dropping (wanted {wanted}, got {got})")]
	TooLate { wanted: u16, got: u16 },
	#[error("Packet has too many samples")]
	TooManySamples,
	#[error("Only opus audio is supported, ignoring {0:?}")]
	UnsupportedCodec(CodecType),
}

#[derive(Clone, Debug)]
struct SlidingWindowMinimum<T: Copy + Default + Ord> {
	/// How long a value stays in the sliding window.
	size: u8,
	/// This is a sliding window minimum, it contains
	/// `(insertion time, value)`.
	///
	/// When we insert a value, we can remove all bigger sample counts,
	/// thus the queue always stays sorted with the minimum at the front
	/// and the maximum at the back (latest entry).
	///
	/// Provides amortized O(1) minimum.
	/// Source: https://people.cs.uct.ac.za/~ksmith/articles/sliding_window_minimum.html#sliding-window-minimum-algorithm
	queue: VecDeque<(u8, T)>,
	/// The current insertion time.
	cur_time: u8,
}

#[derive(Debug)]
struct QueuePacket {
	packet: InAudioBuf,
	samples: usize,
	id: u16,
}

/// A queue for audio packets for one audio stream.
pub struct AudioQueue {
	span: Span,
	decoder: Decoder,
	pub volume: f32,
	/// The id of the next packet that should be decoded.
	///
	/// Used to check for packet loss.
	next_id: u16,
	/// If the last packet was a whisper packet.
	whispering: bool,
	packet_buffer: VecDeque<QueuePacket>,
	/// Amount of samples in the `packet_buffer`.
	packet_buffer_samples: usize,
	/// Temporary buffer that contains the samples of one decoded packet.
	decoded_buffer: Vec<f32>,
	/// The number of samples in `decoded_buffer` that have been returned.
	decoded_pos: usize,
	/// The number of samples in the last packet.
	last_packet_samples: usize,
	/// The amount of samples filled in since the last packet that decoded as itself.
	concealed_samples: usize,
	/// The amount of samples filled in while no packet was queued. The ids that turn out to
	/// be lost in that time were due then, so they are not filled in a second time.
	stalled_samples: usize,
	/// Decodes since the handler last collected them.
	stats: VoiceStats,
	/// The amount of samples to buffer until this queue is ready to play.
	buffering_samples: usize,
	/// The amount of packets in the buffer when a packet was decoded.
	///
	/// Uses the amount of samples in the `packet_buffer` / `USUAL_PACKET_SAMPLES`.
	/// Used to expand or reduce the buffer.
	last_buffer_size_min: SlidingWindowMinimum<u8>,
	last_buffer_size_max: SlidingWindowMinimum<Reverse<u8>>,
	/// Buffered for this duration.
	buffered_for_samples: usize,
	/// Frames the buffer holds on top for packets that come late. Each packet dropped for
	/// coming after its turn adds how late it was, up to `MAX_LATE_FRAMES`; speeding up never
	/// takes the buffer below it, and it shrinks a frame after `LATE_DECAY_FRAMES` clean ones.
	late_frames: u8,
	/// Frames played as received since the last late packet or shrink.
	clean_frames: u32,
	/// Frames still to fill in ahead of the queue, to make it that much longer now.
	stretch_frames: u8,
}

/// What became of incoming voice, counted in packets.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct VoiceStats {
	/// Decoded and played as received.
	pub played: u64,
	/// Missing when due and filled in by the decoder.
	pub concealed: u64,
	/// Missing when due and rebuilt from the packet after it.
	pub recovered: u64,
	/// Received but not played: too late, a duplicate, or the queue was full.
	pub dropped: u64,
	/// Of `dropped`, the ones that came after their turn had been filled in. Each makes that
	/// talker's buffer longer.
	pub late: u64,
	/// Talkers taken away because nothing arrived for too long.
	pub timed_out: u64,
}

impl VoiceStats {
	pub fn add(&mut self, other: Self) {
		self.played += other.played;
		self.concealed += other.concealed;
		self.recovered += other.recovered;
		self.dropped += other.dropped;
		self.late += other.late;
		self.timed_out += other.timed_out;
	}
}

/// Handles incoming audio, has one [`AudioQueue`] per sending client.
pub struct AudioHandler<Id: Clone + Debug + Eq + Hash + PartialEq = ClientId> {
	queues: HashMap<Id, AudioQueue>,
	stats: VoiceStats,
	/// The same, for each talker.
	talker_stats: HashMap<Id, VoiceStats>,
	/// How much longer each talker's buffer was for late packets when their last utterance
	/// ended, and the clean frames since: `AudioQueue::late_frames`, `AudioQueue::clean_frames`.
	/// The next one starts from there instead of learning it again.
	late: HashMap<Id, (u8, u32)>,
}

impl<T: Copy + Default + Ord> SlidingWindowMinimum<T> {
	fn new(size: u8) -> Self {
		Self { size, queue: Default::default(), cur_time: 0 }
	}

	fn push(&mut self, value: T) {
		while self.queue.back().map(|(_, s)| *s >= value).unwrap_or_default() {
			self.queue.pop_back();
		}
		let i = self.cur_time;
		self.queue.push_back((i, value));
		while self
			.queue
			.front()
			.map(|(i, _)| self.cur_time.wrapping_sub(*i) >= self.size)
			.unwrap_or_default()
		{
			self.queue.pop_front();
		}
		self.cur_time = self.cur_time.wrapping_add(1);
	}

	fn get_min(&self) -> T {
		self.queue.front().map(|(_, s)| *s).unwrap_or_default()
	}
}

impl AudioQueue {
	fn new(packet: InAudioBuf) -> Result<Self> {
		let data = packet.data().data();
		let opus_packet = data.data().try_into().map_err(Error::GetPacketSample)?;
		let last_packet_samples =
			packet::nb_samples(opus_packet, SAMPLE_RATE).map_err(Error::GetPacketSample)?;
		if last_packet_samples > MAX_BUFFER_SIZE {
			return Err(Error::TooManySamples);
		}

		let last_packet_samples = last_packet_samples * CHANNEL_NUM;
		let whispering = matches!(data, AudioData::S2CWhisper { .. });
		let decoder = Decoder::new(SAMPLE_RATE, CHANNELS).map_err(Error::CreateDecoder)?;

		// Enable DRED and NoLACE, ignore errors e.g. if unsupported
		#[cfg(feature = "audiopus-unstable")]
		let decoder = {
			let mut decoder = decoder;
			if let Err(error) = decoder.set_complexity(7) {
				debug!(%error, "Failed setting opus decoder complexity, ignoring");
			}
			decoder
		};

		let mut res = Self {
			span: Span::current(),
			decoder,
			volume: 1.0,
			next_id: data.id(),
			whispering,
			packet_buffer: Default::default(),
			packet_buffer_samples: 0,
			decoded_buffer: Default::default(),
			decoded_pos: 0,
			last_packet_samples,
			concealed_samples: 0,
			stalled_samples: 0,
			stats: Default::default(),
			buffering_samples: 0,
			last_buffer_size_min: SlidingWindowMinimum::new(LAST_BUFFER_SIZE_COUNT),
			last_buffer_size_max: SlidingWindowMinimum::<Reverse<u8>>::new(LAST_BUFFER_SIZE_COUNT),
			buffered_for_samples: 0,
			late_frames: 0,
			clean_frames: 0,
			stretch_frames: 0,
		};
		res.add_buffer_size(0);
		res.add_packet(packet)?;
		Ok(res)
	}

	pub fn get_decoder(&self) -> &Decoder {
		&self.decoder
	}
	pub fn is_whispering(&self) -> bool {
		self.whispering
	}
	/// Frames this talker's buffer holds on top for packets that come late.
	pub fn late_frames(&self) -> u8 {
		self.late_frames
	}

	/// Size is in samples.
	fn add_buffer_size(&mut self, size: usize) {
		if let Ok(size) = (size / USUAL_FRAME_SIZE).try_into() {
			self.last_buffer_size_min.push(size);
			self.last_buffer_size_max.push(Reverse(size));
		} else {
			warn!(parent: &self.span, size, "Failed to put amount of packets into an u8");
		}
	}

	/// The approximate deviation of the buffer size.
	fn get_deviation(&self) -> u8 {
		let min = self.last_buffer_size_min.get_min();
		let max = self.last_buffer_size_max.get_min();
		max.0 - min
	}

	fn add_packet(&mut self, packet: InAudioBuf) -> Result<()> {
		let _span = self.span.enter();
		if self.packet_buffer.len() >= MAX_BUFFER_PACKETS {
			return Err(Error::QueueFull);
		}
		let samples;
		if packet.data().data().data().len() <= 1 {
			// End of stream: nothing more is coming to wait for.
			samples = 0;
			self.buffering_samples = 0;
		} else {
			let opus_packet =
				packet.data().data().data().try_into().map_err(Error::GetPacketSample)?;
			samples =
				packet::nb_samples(opus_packet, SAMPLE_RATE).map_err(Error::GetPacketSample)?;
			if samples > MAX_BUFFER_SIZE {
				return Err(Error::TooManySamples);
			}
		}

		let id = packet.data().data().id();
		let packet = QueuePacket { packet, samples, id };
		if id.wrapping_sub(self.next_id) > MAX_BUFFER_PACKETS as u16 {
			// It came after its turn was filled in. From now on the buffer holds that much
			// more, filled in at once ahead of the queue, so the next one that late is in time.
			let late_by = self.next_id.wrapping_sub(id);
			if (1..=u16::from(MAX_LATE_FRAMES)).contains(&late_by) {
				let target = self.late_frames.saturating_add(late_by as u8).min(MAX_LATE_FRAMES);
				self.stretch_frames = self.stretch_frames.saturating_add(target - self.late_frames);
				self.late_frames = target;
				self.clean_frames = 0;
			}
			return Err(Error::TooLate { wanted: self.next_id, got: id });
		}

		// Put into first spot where the id is smaller
		let i = self.packet_buffer.len()
			- self
				.packet_buffer
				.iter()
				.enumerate()
				.rev()
				.take_while(|(_, p)| p.id.wrapping_sub(id) <= MAX_BUFFER_PACKETS as u16)
				.count();
		// Check for duplicate packet
		if let Some(p) = self.packet_buffer.get(i) {
			if p.id == packet.id {
				return Err(Error::Duplicate(p.id));
			}
		}

		trace!("Insert packet {} at {}", id, i);
		let last_id = self.packet_buffer.back().map(|p| p.id.wrapping_add(1)).unwrap_or(id);
		if last_id <= id {
			self.buffering_samples = self.buffering_samples.saturating_sub(samples);
			// Reduce buffering counter by lost packets if there are some
			self.buffering_samples = self
				.buffering_samples
				.saturating_sub(usize::from(id - last_id) * self.last_packet_samples);
		}

		self.packet_buffer_samples += packet.samples;
		self.packet_buffer.insert(i, packet);

		Ok(())
	}

	/// `inserted`: filled in on top, to make the buffer longer, rather than for a missing packet.
	fn decode_packet(
		&mut self,
		packet: Option<&QueuePacket>,
		fec: bool,
		inserted: bool,
	) -> Result<()> {
		let _span = self.span.clone().entered();
		trace!(has_packet = packet.is_some(), fec, inserted, "Decoding packet");
		let packet_data;
		let len;
		if let Some(p) = packet {
			packet_data =
				Some(p.packet.data().data().data().try_into().map_err(Error::GetPacketSample)?);
			len = p.samples;
			self.whispering = matches!(p.packet.data().data(), AudioData::S2CWhisper { .. });
		} else {
			packet_data = None;
			len = self.last_packet_samples;
		}
		// Counted before decoding, so a talker whose packets fail to decode goes away too.
		self.concealed_samples += if len == 0 { USUAL_FRAME_SIZE } else { len };

		let orig_buffer_len = self.decoded_buffer.len();
		self.decoded_buffer.resize(orig_buffer_len + len * CHANNEL_NUM, 0.0);
		let len = self
			.decoder
			.decode_float(
				packet_data,
				(&mut self.decoded_buffer[orig_buffer_len..])
					.try_into()
					.map_err(Error::GetPacketSample)?,
				fec,
			)
			.map_err(|e| Error::Decode {
				error: e,
				packet: packet.map(|p| p.packet.raw_data().to_vec()),
			})?;
		self.last_packet_samples = len;
		self.decoded_buffer.truncate(orig_buffer_len + len * CHANNEL_NUM);

		if packet.is_some() && !fec {
			self.concealed_samples = 0;
			self.stalled_samples = 0;
			self.stats.played += 1;
			if self.late_frames > 0 {
				self.clean_frames += 1;
				if self.clean_frames >= LATE_DECAY_FRAMES {
					self.late_frames -= 1;
					self.clean_frames = 0;
				}
			}
		} else if fec {
			self.stats.recovered += 1;
		} else if !inserted {
			self.stats.concealed += 1;
		}

		// Update last_buffer_size
		let mut count = self.packet_buffer_samples;
		if let Some(last) = self.packet_buffer.back() {
			// Lost packets
			trace!(
				last.id,
				next_id = self.next_id,
				first_id = self.packet_buffer.front().unwrap().id,
				buffer_len = self.packet_buffer.len(),
				"Ids"
			);
			count += (usize::from(last.id.wrapping_sub(self.next_id)) + 1
				- self.packet_buffer.len())
				* self.last_packet_samples;
		}
		self.add_buffer_size(count);

		Ok(())
	}

	/// Decode data and return the requested length of buffered data.
	///
	/// Returns `true` in the second return value when the stream ended,
	/// `false` when it continues normally.
	pub fn get_next_data(&mut self, len: usize) -> Result<(&[f32], bool)> {
		let _span = self.span.clone().entered();
		if self.buffering_samples > 0 {
			if self.buffered_for_samples >= MAX_BUFFER_TIME {
				self.buffering_samples = 0;
				self.buffered_for_samples = 0;
				trace!(
					buffered_for_samples = self.buffered_for_samples,
					buffering_samples = self.buffering_samples,
					"Buffered for too long"
				);
			} else {
				self.buffered_for_samples += len;
				trace!(
					buffered_for_samples = self.buffered_for_samples,
					buffering_samples = self.buffering_samples,
					"Buffering"
				);
				return Ok((&[], false));
			}
		}
		// Need to refill buffer
		self.decoded_buffer.drain(..self.decoded_pos);

		while self.decoded_buffer.len() < len {
			trace!(decoded_buffer = self.decoded_buffer.len(), len, "get_next_data");

			// Longer for a late packet: a frame filled in ahead of what is queued, which then
			// plays a frame later. With nothing queued, waiting does the same.
			if self.stretch_frames > 0
				&& self.packet_buffer.front().is_some_and(|packet| packet.samples > 0)
			{
				self.stretch_frames -= 1;
				debug!(late_frames = self.late_frames, "Lengthening buffer for late packets");
				self.decode_packet(None, false, true)?;
				if self.last_packet_samples == 0 {
					break;
				}
				continue;
			}

			// Decode a packet
			if let Some(packet) = self.packet_buffer.pop_front() {
				if packet.packet.data().data().data().len() <= 1 {
					// End of stream
					return Ok((&self.decoded_buffer, true));
				}

				self.packet_buffer_samples -= packet.samples;
				// Ids lost while the queue was empty were filled in as they fell due.
				let frame = self.last_packet_samples.max(1);
				let covered = (self.stalled_samples / frame)
					.min(usize::from(packet.id.wrapping_sub(self.next_id)));
				self.stalled_samples -= covered * frame;
				let cur_id = self.next_id.wrapping_add(covered as u16);
				self.next_id = cur_id.wrapping_add(1);
				if packet.id != cur_id {
					debug_assert!(
						packet.id.wrapping_sub(cur_id) < MAX_BUFFER_PACKETS as u16,
						"Invalid packet queue state: {} < {}",
						packet.id,
						cur_id
					);
					// Packet loss
					debug!(need = cur_id, have = packet.id, "Audio packet loss");
					if packet.id == self.next_id {
						// Can use forward-error-correction
						self.decode_packet(Some(&packet), true, false)?;
					} else {
						self.decode_packet(None, false, false)?;
					}
					self.packet_buffer_samples += packet.samples;
					self.packet_buffer.push_front(packet);
				} else {
					self.decode_packet(Some(&packet), false, false)?;
				}
			} else {
				debug!("No packets in queue");
				// Packet loss or end of stream
				self.decode_packet(None, false, false)?;
				self.stalled_samples += self.last_packet_samples;
			}

			if self.last_packet_samples == 0 {
				break;
			}

			// Check if we should speed-up playback
			let min = self.last_buffer_size_min.get_min();
			let dev = self.get_deviation();
			if min > (MAX_BUFFER_SIZE / USUAL_FRAME_SIZE) as u8 {
				debug!(min, "Truncating buffer");
				// Throw out all but min samples
				let mut keep_samples = 0;
				let keep = self
					.packet_buffer
					.iter()
					.rev()
					.take_while(|p| {
						keep_samples += p.samples;
						keep_samples < usize::from(min) + USUAL_FRAME_SIZE
					})
					.count();
				let len = self.packet_buffer.len() - keep;
				self.packet_buffer.drain(..len);
				self.packet_buffer_samples = self.packet_buffer.iter().map(|p| p.samples).sum();
				if let Some(p) = self.packet_buffer.front() {
					self.next_id = p.id;
				}
			} else if min > dev.max(MIN_BUFFER_PACKETS).max(self.late_frames) {
				// Speed-up
				debug!(
					min,
					cur_packet_count = self.packet_buffer.len(),
					last_packet_samples = self.last_packet_samples,
					dev,
					"Speed-up buffer"
				);
				let start = self.decoded_buffer.len() - self.last_packet_samples * CHANNEL_NUM;
				compact_catch_up(&mut self.decoded_buffer, start, self.last_packet_samples);
			}
		}

		self.decoded_pos = len;
		Ok((&self.decoded_buffer[..len], false))
	}
}

/// Shortens the last `frames` of the buffer by one part in `SPEED_CHANGE_STEPS`, resampling
/// them along a smooth curve. Dropping samples instead leaves a small step at each one.
/// The first and last frame stay as they are, so the audio on either side still joins up.
fn compact_catch_up(buffer: &mut Vec<f32>, start: usize, frames: usize) {
	let kept = frames - frames / SPEED_CHANGE_STEPS;
	if kept == frames || kept < 2 {
		return;
	}
	let source = buffer[start..start + frames * CHANNEL_NUM].to_vec();
	let at = |frame: isize, channel: usize| {
		source[frame.clamp(0, frames as isize - 1) as usize * CHANNEL_NUM + channel]
	};
	let ratio = (frames - 1) as f64 / (kept - 1) as f64;
	for out in 0..kept {
		let position = out as f64 * ratio;
		let index = position as isize;
		let t = (position - index as f64) as f32;
		for channel in 0..CHANNEL_NUM {
			// Catmull-Rom through the four frames around the position.
			let (a, b, c, d) = (
				at(index - 1, channel),
				at(index, channel),
				at(index + 1, channel),
				at(index + 2, channel),
			);
			buffer[start + out * CHANNEL_NUM + channel] = b + 0.5
				* t * (c - a
				+ t * (2.0 * a - 5.0 * b + 4.0 * c - d + t * (3.0 * (b - c) + d - a)));
		}
	}
	buffer.truncate(start + kept * CHANNEL_NUM);
}

#[test]
fn catch_up_shortens_smoothly() {
	for frames in 0..SPEED_CHANGE_STEPS * 4 {
		for start in [0, 2, 18] {
			// A ramp stays a ramp, a little steeper, and what is before it is untouched.
			let original: Vec<f32> = (0..start + frames * CHANNEL_NUM).map(|i| i as f32).collect();
			let mut actual = original.clone();
			compact_catch_up(&mut actual, start, frames);
			let kept = frames - frames / SPEED_CHANGE_STEPS;
			assert_eq!(actual.len(), start + kept * CHANNEL_NUM);
			assert_eq!(actual[..start], original[..start]);
			if frames == 0 {
				continue;
			}
			let (first, last) = (start, start + (kept - 1) * CHANNEL_NUM);
			assert_eq!(actual[first..first + CHANNEL_NUM], original[first..first + CHANNEL_NUM]);
			for (actual, original) in
				actual[last..].iter().zip(&original[original.len() - CHANNEL_NUM..])
			{
				assert!((actual - original).abs() < 1e-2, "{actual} against {original}");
			}
			let slope = (frames.max(2) - 1) as f32 / (kept.max(2) - 1) as f32 * CHANNEL_NUM as f32;
			for pair in actual[start..].chunks(CHANNEL_NUM).collect::<Vec<_>>().windows(2) {
				assert!((pair[1][0] - pair[0][0] - slope).abs() < 0.01 * slope + 1e-3);
				assert!((pair[0][1] - pair[0][0] - 1.0).abs() < 1e-2);
			}
		}
	}
}

#[test]
fn catch_up_leaves_no_steps_in_a_tone() {
	// 3 kHz at 48 kHz: neighbouring samples differ by at most 0.39. A dropped sample
	// doubles that at one point; resampling must not.
	let frames = USUAL_FRAME_SIZE;
	let mut tone: Vec<f32> = (0..frames)
		.flat_map(|i| {
			let value = (i as f32 * std::f32::consts::TAU * 3000.0 / 48000.0).sin();
			[value; CHANNEL_NUM]
		})
		.collect();
	compact_catch_up(&mut tone, 0, frames);
	assert_eq!(tone.len(), (frames - frames / SPEED_CHANGE_STEPS) * CHANNEL_NUM);
	let step = tone
		.chunks(CHANNEL_NUM)
		.collect::<Vec<_>>()
		.windows(2)
		.map(|pair| (pair[1][0] - pair[0][0]).abs())
		.fold(0.0, f32::max);
	assert!(step < 0.41, "largest step {step}");
}

impl<Id: Clone + Debug + Eq + Hash + PartialEq> Default for AudioHandler<Id> {
	fn default() -> Self {
		Self {
			queues: Default::default(),
			stats: Default::default(),
			talker_stats: Default::default(),
			late: Default::default(),
		}
	}
}

impl<Id: Clone + Debug + Eq + Hash + PartialEq> AudioHandler<Id> {
	pub fn new() -> Self {
		Default::default()
	}

	/// Delete all queues
	pub fn reset(&mut self) {
		self.queues.clear();
	}

	pub fn get_queues(&self) -> &HashMap<Id, AudioQueue> {
		&self.queues
	}
	pub fn get_mut_queues(&mut self) -> &mut HashMap<Id, AudioQueue> {
		&mut self.queues
	}

	/// What became of incoming voice since this was last called.
	pub fn take_stats(&mut self) -> VoiceStats {
		std::mem::take(&mut self.stats)
	}

	/// What became of each talker's voice since this was last called.
	pub fn drain_talker_stats(&mut self) -> impl Iterator<Item = (Id, VoiceStats)> + '_ {
		self.talker_stats.drain()
	}

	/// The most packets any talker has waiting to be played.
	pub fn queued_packets(&self) -> usize {
		self.queues.values().map(|queue| queue.packet_buffer.len()).max().unwrap_or(0)
	}

	/// `buf` is not cleared before filling it.
	///
	/// Returns the clients that are not talking anymore.
	pub fn fill_buffer(&mut self, buf: &mut [f32]) -> Vec<Id> {
		self.fill_buffer_with_proc(buf, |_, _| {})
	}

	/// `buf` is not cleared before filling it.
	///
	/// Same as [`fill_buffer`] but before merging a queue into the output buffer, a preprocessor
	/// function is called. The queue volume is applied after calling the preprocessor.
	///
	/// Returns the clients that are not talking anymore.
	pub fn fill_buffer_with_proc<F: FnMut(&Id, &[f32])>(
		&mut self,
		buf: &mut [f32],
		mut handle: F,
	) -> Vec<Id> {
		trace!(len = buf.len(), "Filling audio buffer");
		let mut to_remove = Vec::new();
		for (id, queue) in self.queues.iter_mut() {
			if queue.concealed_samples >= MAX_CONCEALED_SAMPLES {
				debug!(concealed_samples = queue.concealed_samples, "Removing talker");
				self.stats.timed_out += 1;
				self.talker_stats.entry(id.clone()).or_default().timed_out += 1;
				to_remove.push(id.clone());
				continue;
			}

			let vol = queue.volume;
			match queue.get_next_data(buf.len()) {
				Err(error) => {
					warn!(%error, "Failed to decode audio packet");
				}
				Ok((r, is_end)) => {
					handle(id, r);
					for i in 0..r.len() {
						buf[i] += r[i] * vol;
					}
					if is_end {
						to_remove.push(id.clone());
					}
				}
			}
			let stats = std::mem::take(&mut queue.stats);
			if stats != VoiceStats::default() {
				self.stats.add(stats);
				self.talker_stats.entry(id.clone()).or_default().add(stats);
			}
		}

		for id in &to_remove {
			// What the talker's network needed lasts beyond the utterance.
			if let Some(queue) = self.queues.remove(id) {
				if queue.late_frames > 0 {
					self.late.insert(id.clone(), (queue.late_frames, queue.clean_frames));
				} else {
					self.late.remove(id);
				}
			}
		}
		to_remove
	}

	/// Add a packet to the audio queue.
	///
	/// If a new client started talking, returns the id of this client.
	pub fn handle_packet(&mut self, id: Id, packet: InAudioBuf) -> Result<Option<Id>> {
		let empty = packet.data().data().data().len() <= 1;
		let codec = packet.data().data().codec();
		if codec != CodecType::OpusMusic && codec != CodecType::OpusVoice {
			return Err(Error::UnsupportedCodec(codec));
		}

		if let Some(queue) = self.queues.get_mut(&id) {
			if let Err(error) = queue.add_packet(packet) {
				let mut dropped = VoiceStats::default();
				match error {
					Error::TooLate { wanted, got }
						if (1..=MAX_BUFFER_PACKETS as u16).contains(&wanted.wrapping_sub(got)) =>
					{
						dropped.dropped = 1;
						dropped.late = 1;
					}
					Error::TooLate { .. } | Error::Duplicate(_) | Error::QueueFull => {
						dropped.dropped = 1;
					}
					_ => {}
				}
				if dropped != VoiceStats::default() {
					self.stats.add(dropped);
					self.talker_stats.entry(id).or_default().add(dropped);
				}
				return Err(error);
			}
			Ok(None)
		} else {
			if empty {
				return Ok(None);
			}

			let _span = info_span!("audio queue", client = ?id);
			trace!("Adding talker");
			let mut queue = AudioQueue::new(packet)?;
			// A talker whose packets came late before starts with the buffer that needed.
			if let Some(&(late_frames, clean_frames)) = self.late.get(&id) {
				queue.late_frames = late_frames;
				queue.clean_frames = clean_frames;
			}
			queue.buffering_samples =
				INITIAL_BUFFER_SAMPLES.max(usize::from(queue.late_frames) * USUAL_FRAME_SIZE);
			self.queues.insert(id.clone(), queue);
			Ok(Some(id))
		}
	}
}

#[cfg(test)]
mod test {
	use anyhow::{bail, Result};
	use audiopus::coder::Encoder;
	use tsproto_packets::packets::{Direction, OutAudio};

	use super::*;
	use crate::tests::create_logger;

	/// Fills of one usual frame until a talker with nothing to play is taken away.
	const SILENT_FILLS: usize = MAX_CONCEALED_SAMPLES / USUAL_FRAME_SIZE + 2;

	enum SimulateAction {
		CreateEncoder,
		/// Create packet with id.
		///
		/// The `bool` is `false` if packet handling should fail.
		ReceivePacket(u16, bool),
		ReceiveRaw(u16, Vec<u8>),
		/// Fetch audio of this sample count and expect a certain packet id.
		FillBuffer(usize, Option<u16>),
		/// Custom check
		Check(Box<dyn FnOnce(&AudioHandler<ClientId>)>),
	}

	/// Helper function to check an audio packet.
	#[allow(dead_code)]
	fn check_packet(data: &[u8]) -> Result<()> {
		create_logger();
		let mut handler = AudioHandler::<ClientId>::new();
		let id = ClientId(0);
		let mut buf = vec![0.0; 48_000 / 100 * 2];

		// Sometimes, TS sends short, non-opus packets
		let packet =
			OutAudio::new(&AudioData::S2C { id: 30, codec: CodecType::OpusMusic, from: 0, data });
		let input = InAudioBuf::try_new(Direction::S2C, packet.into_vec()).unwrap();
		handler.handle_packet(id, input)?;

		handler.fill_buffer(&mut buf);
		handler.fill_buffer(&mut buf);
		Ok(())
	}

	fn simulate(actions: Vec<SimulateAction>) -> Result<()> {
		let mut encoder = None;
		let mut opus_output = [0; 1275]; // Max size for an opus packet
		let id = ClientId(0);
		create_logger();
		let mut handler = AudioHandler::<ClientId>::new();

		for a in actions {
			println!("\nCurrent state");
			for q in &handler.queues {
				print!("Queue {:?}:", q.0);
				for p in &q.1.packet_buffer {
					print!(" {:?},", p);
				}
				println!();
			}

			match a {
				SimulateAction::CreateEncoder => {
					encoder = Some(Encoder::new(
						audiopus::SampleRate::Hz48000,
						audiopus::Channels::Mono,
						audiopus::Application::Voip,
					)?);
				}
				SimulateAction::ReceivePacket(i, success) => {
					let e = encoder.as_mut().unwrap();
					let data = vec![i as f32; USUAL_FRAME_SIZE];
					let len = e.encode_float(&data, &mut opus_output[..])?;
					let packet = OutAudio::new(&AudioData::S2C {
						id: i,
						codec: CodecType::OpusMusic,
						from: 0,
						data: &opus_output[..len],
					});
					let input = InAudioBuf::try_new(Direction::S2C, packet.into_vec()).unwrap();
					if handler.handle_packet(id, input).is_ok() != success {
						bail!("handle_packet returned {:?} but expected {:?}", !success, success);
					}
					// These tests follow the order of packets, so a talker plays at once.
					// `a_new_talker_waits_for_a_buffer` covers the wait.
					if let Some(queue) = handler.queues.get_mut(&id) {
						queue.buffering_samples = 0;
					}
				}
				SimulateAction::ReceiveRaw(i, data) => {
					let packet = OutAudio::new(&AudioData::S2C {
						id: i,
						codec: CodecType::OpusMusic,
						from: 0,
						data: &data,
					});
					let input = InAudioBuf::try_new(Direction::S2C, packet.into_vec()).unwrap();
					let _ = handler.handle_packet(id, input);
				}
				SimulateAction::FillBuffer(size, expect) => {
					let mut buf = vec![0.0; size * 2]; // Stereo
					let cur_packet_id =
						handler.queues.get(&id).and_then(|q| q.packet_buffer.front()).map(|p| p.id);
					handler.fill_buffer(&mut buf);
					let next_packet_id =
						handler.queues.get(&id).and_then(|q| q.packet_buffer.front()).map(|p| p.id);

					if expect.is_some() {
						assert_eq!(expect, cur_packet_id);
						assert_ne!(cur_packet_id, next_packet_id);
					}

					/*if let Some(e) = expect {
						let e = *e as f32;
						for b in &buf {
							if (*b - e).abs() > 0.01 {
								bail!("Buffer contains wrong value, \
									expected {}: {:?}", e, buf);
							}
						}
					}*/
				}
				SimulateAction::Check(f) => {
					f(&handler);
				}
			}
		}
		Ok(())
	}

	#[test]
	fn sliding_window_minimum() {
		let data = &[
			(5, 5),
			(6, 5),
			(3, 3),
			(4, 3),
			(6, 3),
			(5, 3),
			(6, 3),
			(6, 4),
			(6, 5),
			(6, 5),
			(6, 6),
			(7, 6),
			(5, 5),
		];
		let mut window = SlidingWindowMinimum::new(5);
		assert_eq!(window.get_min(), 0);
		for (i, (val, min)) in data.iter().enumerate() {
			println!("{:?}", window);
			window.push(*val);
			assert_eq!(window.get_min(), *min, "Failed in iteration {} ({:?})", i, window);
		}
	}

	#[test]
	fn sliding_window_minimum_full() {
		let mut window = SlidingWindowMinimum::new(255);
		window.push(1);
		assert_eq!(window.get_min(), 1);
		for _ in 0..254 {
			window.push(2);
		}
		assert_eq!(window.get_min(), 1);
		window.push(2);
		assert_eq!(window.get_min(), 2);
	}

	#[test]
	fn packets_wrapping() {
		create_logger();
		let mut handler = AudioHandler::<ClientId>::new();
		let id = ClientId(0);
		let mut buf = vec![0.0; 48_000 / 100 * 2];

		for i in 0..100 {
			let packet = OutAudio::new(&AudioData::S2C {
				id: 65_500u16.wrapping_add(i),
				codec: CodecType::OpusMusic,
				from: 0,
				data: &[0, 0, 0, 0, 0, 0, 0],
			});
			let input = InAudioBuf::try_new(Direction::S2C, packet.into_vec()).unwrap();
			handler.handle_packet(id, input).unwrap();

			if i > 5 {
				handler.fill_buffer(&mut buf);
			}
		}
	}

	#[quickcheck_macros::quickcheck]
	fn short_packet_quickcheck(data: Vec<Vec<u8>>) {
		create_logger();
		let mut handler = AudioHandler::<ClientId>::new();
		let id = ClientId(0);
		let mut buf = vec![0.0; 48_000 / 100 * 2];

		for p in data {
			// Sometimes, TS sends short, non-opus packets
			let packet = OutAudio::new(&AudioData::S2C {
				id: 30,
				codec: CodecType::OpusMusic,
				from: 0,
				data: &p,
			});
			let input = InAudioBuf::try_new(Direction::S2C, packet.into_vec()).unwrap();
			let _ = handler.handle_packet(id, input);

			handler.fill_buffer(&mut buf);
			handler.fill_buffer(&mut buf);
		}
	}

	#[test]
	fn packets_wrapping2() -> Result<()> {
		let mut a = vec![SimulateAction::CreateEncoder];
		for i in 0..100 {
			let i = 65_500u16.wrapping_add(i);
			a.push(SimulateAction::ReceivePacket(i, true));
			a.push(SimulateAction::FillBuffer(USUAL_FRAME_SIZE, Some(i)));
		}
		for _ in 0..SILENT_FILLS {
			a.push(SimulateAction::FillBuffer(USUAL_FRAME_SIZE, None));
		}
		a.push(SimulateAction::Check(Box::new(|h| assert!(h.queues.is_empty()))));
		simulate(a)
	}

	#[test]
	fn silence() -> Result<()> {
		let mut a = vec![SimulateAction::CreateEncoder];
		for _ in 0..100 {
			a.push(SimulateAction::FillBuffer(USUAL_FRAME_SIZE, None));
		}
		simulate(a)
	}

	#[test]
	fn reversed() -> Result<()> {
		let mut a = vec![SimulateAction::CreateEncoder];
		for i in 0..5 {
			a.push(SimulateAction::ReceivePacket(i, true));
			a.push(SimulateAction::FillBuffer(USUAL_FRAME_SIZE, Some(i)));
		}
		a.push(SimulateAction::ReceivePacket(4, false));
		a.push(SimulateAction::ReceivePacket(3, false));
		for _ in 0..SILENT_FILLS {
			a.push(SimulateAction::FillBuffer(USUAL_FRAME_SIZE, None));
		}
		a.push(SimulateAction::Check(Box::new(|h| assert!(h.queues.is_empty()))));
		simulate(a)
	}

	#[test]
	fn duplicate() -> Result<()> {
		let mut a = vec![SimulateAction::CreateEncoder];
		a.push(SimulateAction::ReceivePacket(0, true));
		a.push(SimulateAction::ReceivePacket(0, false));
		a.push(SimulateAction::FillBuffer(USUAL_FRAME_SIZE, Some(0)));
		a.push(SimulateAction::FillBuffer(USUAL_FRAME_SIZE, None));
		simulate(a)
	}

	#[test]
	fn big_whole() -> Result<()> {
		let mut a = vec![SimulateAction::CreateEncoder];
		for i in 27120..27124 {
			a.push(SimulateAction::ReceivePacket(i, true));
			a.push(SimulateAction::FillBuffer(USUAL_FRAME_SIZE, Some(i)));
		}
		a.push(SimulateAction::ReceiveRaw(27124, vec![2]));
		for _ in 0..10 {
			a.push(SimulateAction::FillBuffer(USUAL_FRAME_SIZE, None));
		}
		a.push(SimulateAction::Check(Box::new(|h| assert!(h.queues.is_empty()))));
		for i in 27339..27349 {
			a.push(SimulateAction::ReceivePacket(i, true));
			a.push(SimulateAction::FillBuffer(USUAL_FRAME_SIZE, None));
		}
		for _ in 0..SILENT_FILLS {
			a.push(SimulateAction::FillBuffer(USUAL_FRAME_SIZE, None));
		}
		a.push(SimulateAction::Check(Box::new(|h| assert!(h.queues.is_empty()))));
		simulate(a)
	}

	#[test]
	fn end_packet() -> Result<()> {
		let mut a = vec![SimulateAction::CreateEncoder];
		for i in 0..10 {
			a.push(SimulateAction::ReceivePacket(i, true));
			a.push(SimulateAction::FillBuffer(USUAL_FRAME_SIZE, Some(i)));
		}
		a.push(SimulateAction::ReceiveRaw(10, vec![]));
		for _ in 0..SILENT_FILLS {
			a.push(SimulateAction::FillBuffer(USUAL_FRAME_SIZE, None));
		}
		a.push(SimulateAction::Check(Box::new(|h| assert!(h.queues.is_empty()))));
		simulate(a)
	}

	fn voice_packet(encoder: &Encoder, id: u16) -> InAudioBuf {
		let mut opus_output = [0; 1275];
		let len = encoder.encode_float(&[0.25; USUAL_FRAME_SIZE], &mut opus_output[..]).unwrap();
		let packet = OutAudio::new(&AudioData::S2C {
			id,
			codec: CodecType::OpusVoice,
			from: 0,
			data: &opus_output[..len],
		});
		InAudioBuf::try_new(Direction::S2C, packet.into_vec()).unwrap()
	}

	#[test]
	fn a_new_talker_waits_for_a_buffer() {
		let encoder = Encoder::new(
			audiopus::SampleRate::Hz48000,
			audiopus::Channels::Mono,
			audiopus::Application::Voip,
		)
		.unwrap();
		let id = ClientId(0);
		let mut handler = AudioHandler::<ClientId>::new();
		let queued = |handler: &AudioHandler<ClientId>| handler.queues[&id].packet_buffer.len();
		let mut buf = vec![0.0; USUAL_FRAME_SIZE * CHANNEL_NUM];
		// Nothing plays until 40 ms more than the first packet has arrived.
		for (packet, waiting) in [(0, 1), (1, 2)] {
			handler.handle_packet(id, voice_packet(&encoder, packet)).unwrap();
			handler.fill_buffer(&mut buf);
			assert_eq!(queued(&handler), waiting);
		}
		handler.handle_packet(id, voice_packet(&encoder, 2)).unwrap();
		handler.fill_buffer(&mut buf);
		assert_eq!(queued(&handler), 2);
	}

	#[test]
	fn the_end_of_a_short_utterance_plays_it_at_once() {
		let encoder = Encoder::new(
			audiopus::SampleRate::Hz48000,
			audiopus::Channels::Mono,
			audiopus::Application::Voip,
		)
		.unwrap();
		let id = ClientId(0);
		let mut handler = AudioHandler::<ClientId>::new();
		let mut buf = vec![0.0; USUAL_FRAME_SIZE * CHANNEL_NUM];
		handler.handle_packet(id, voice_packet(&encoder, 0)).unwrap();
		handler.fill_buffer(&mut buf);
		assert_eq!(handler.queues[&id].packet_buffer.len(), 1);
		let end = OutAudio::new(&AudioData::S2C {
			id: 1,
			codec: CodecType::OpusVoice,
			from: 0,
			data: &[],
		});
		handler
			.handle_packet(id, InAudioBuf::try_new(Direction::S2C, end.into_vec()).unwrap())
			.unwrap();
		handler.fill_buffer(&mut buf);
		// The one packet has played; only the end marker is left to take the talker away.
		assert!(handler.queues.get(&id).is_none_or(|queue| queue.packet_buffer.len() <= 1));
		handler.fill_buffer(&mut buf);
		assert!(handler.queues.is_empty());
	}

	#[test]
	fn packet_loss() -> Result<()> {
		let mut a = vec![SimulateAction::CreateEncoder];
		a.push(SimulateAction::ReceivePacket(50, true));
		a.push(SimulateAction::ReceivePacket(53, true));
		for _ in 0..4 + SILENT_FILLS {
			a.push(SimulateAction::FillBuffer(USUAL_FRAME_SIZE, None));
		}
		a.push(SimulateAction::Check(Box::new(|h| assert!(h.queues.is_empty()))));
		simulate(a)
	}

	#[test]
	fn packet_wrapping_loss() -> Result<()> {
		let mut a = vec![SimulateAction::CreateEncoder];
		a.push(SimulateAction::ReceivePacket(65534, true));
		a.push(SimulateAction::ReceivePacket(0, true));
		for _ in 0..3 + SILENT_FILLS {
			a.push(SimulateAction::FillBuffer(USUAL_FRAME_SIZE, None));
		}
		a.push(SimulateAction::Check(Box::new(|h| assert!(h.queues.is_empty()))));
		simulate(a)
	}

	#[test]
	fn a_burst_of_loss_keeps_the_talker_and_its_queue() -> Result<()> {
		// 51 to 53 are lost. The old limit of three concealed packets took the talker away
		// here, with 54 and 55 still queued.
		let mut a = vec![SimulateAction::CreateEncoder];
		for id in [50, 54, 55] {
			a.push(SimulateAction::ReceivePacket(id, true));
		}
		for _ in 0..4 {
			a.push(SimulateAction::FillBuffer(USUAL_FRAME_SIZE, None));
		}
		a.push(SimulateAction::Check(Box::new(|h| {
			let queue = &h.queues[&ClientId(0)];
			assert_eq!(queue.packet_buffer.iter().map(|p| p.id).collect::<Vec<_>>(), [54, 55]);
			assert_eq!(
				h.stats,
				VoiceStats { played: 1, concealed: 2, recovered: 1, ..Default::default() }
			);
		})));
		a.push(SimulateAction::FillBuffer(USUAL_FRAME_SIZE, Some(54)));
		a.push(SimulateAction::FillBuffer(USUAL_FRAME_SIZE, Some(55)));
		a.push(SimulateAction::Check(Box::new(|h| {
			assert_eq!(h.queues[&ClientId(0)].concealed_samples, 0);
			assert_eq!(h.stats.timed_out, 0);
		})));
		simulate(a)
	}

	#[test]
	fn loss_while_nothing_was_queued_is_not_filled_in_twice() -> Result<()> {
		// 51 to 53 never arrive, and the queue is empty while they are due.
		let mut a = vec![SimulateAction::CreateEncoder];
		a.push(SimulateAction::ReceivePacket(50, true));
		for _ in 0..4 {
			a.push(SimulateAction::FillBuffer(USUAL_FRAME_SIZE, None));
		}
		a.push(SimulateAction::ReceivePacket(54, true));
		// Their time has passed, so 54 plays next instead of three more filled-in frames.
		a.push(SimulateAction::FillBuffer(USUAL_FRAME_SIZE, Some(54)));
		a.push(SimulateAction::Check(Box::new(|h| {
			assert_eq!(h.stats, VoiceStats { played: 2, concealed: 3, ..Default::default() });
		})));
		simulate(a)
	}

	#[test]
	fn late_packets_after_a_stall_all_play() -> Result<()> {
		// Nothing is lost: 51 and 52 are only late, and arrive together.
		let mut a = vec![SimulateAction::CreateEncoder];
		a.push(SimulateAction::ReceivePacket(50, true));
		for _ in 0..3 {
			a.push(SimulateAction::FillBuffer(USUAL_FRAME_SIZE, None));
		}
		a.push(SimulateAction::ReceivePacket(51, true));
		a.push(SimulateAction::ReceivePacket(52, true));
		a.push(SimulateAction::FillBuffer(USUAL_FRAME_SIZE, Some(51)));
		a.push(SimulateAction::FillBuffer(USUAL_FRAME_SIZE, Some(52)));
		a.push(SimulateAction::Check(Box::new(|h| {
			assert_eq!(h.stats, VoiceStats { played: 3, concealed: 2, ..Default::default() });
		})));
		simulate(a)
	}

	#[test]
	fn a_late_packet_counts_as_dropped() -> Result<()> {
		let mut a = vec![SimulateAction::CreateEncoder];
		for id in 0..3 {
			a.push(SimulateAction::ReceivePacket(id, true));
			a.push(SimulateAction::FillBuffer(USUAL_FRAME_SIZE, Some(id)));
		}
		a.push(SimulateAction::ReceivePacket(1, false));
		a.push(SimulateAction::Check(Box::new(|h| {
			assert_eq!(h.stats.dropped, 1);
			assert_eq!(h.stats.late, 1);
			assert_eq!(h.talker_stats[&ClientId(0)].late, 1);
			// Two frames after its turn: the buffer grows by two.
			assert_eq!(h.queues[&ClientId(0)].late_frames, 2);
		})));
		simulate(a)
	}

	#[test]
	fn a_late_packet_makes_the_buffer_longer_so_the_next_one_is_in_time() -> Result<()> {
		use SimulateAction::*;
		let queued = |h: &AudioHandler<ClientId>| {
			h.queues[&ClientId(0)].packet_buffer.iter().map(|p| p.id).collect::<Vec<_>>()
		};
		// A packet arrives for every frame played, and the queue plays one behind.
		let mut a = vec![CreateEncoder, ReceivePacket(0, true), ReceivePacket(1, true)];
		a.push(FillBuffer(USUAL_FRAME_SIZE, Some(0)));
		a.push(ReceivePacket(2, true));
		a.push(FillBuffer(USUAL_FRAME_SIZE, Some(1)));
		// 3 comes after 4, by when its turn was rebuilt from 4.
		a.push(FillBuffer(USUAL_FRAME_SIZE, Some(2)));
		a.push(ReceivePacket(4, true));
		a.push(FillBuffer(USUAL_FRAME_SIZE, None));
		a.push(ReceivePacket(3, false));
		a.push(Check(Box::new(|h| {
			let queue = &h.queues[&ClientId(0)];
			assert_eq!((queue.late_frames, queue.stretch_frames), (1, 1));
			assert_eq!((h.stats.dropped, h.stats.late), (1, 1));
		})));
		// A frame is filled in ahead of 4, so the queue plays two behind from now on.
		a.push(ReceivePacket(5, true));
		a.push(FillBuffer(USUAL_FRAME_SIZE, None));
		a.push(Check(Box::new(move |h| assert_eq!(queued(h), [4, 5]))));
		a.push(ReceivePacket(6, true));
		a.push(FillBuffer(USUAL_FRAME_SIZE, Some(4)));
		a.push(ReceivePacket(7, true));
		a.push(FillBuffer(USUAL_FRAME_SIZE, Some(5)));
		// 8 comes after 9 just as 3 came after 4, and is still in time.
		a.push(FillBuffer(USUAL_FRAME_SIZE, Some(6)));
		a.push(ReceivePacket(9, true));
		a.push(FillBuffer(USUAL_FRAME_SIZE, Some(7)));
		a.push(ReceivePacket(8, true));
		a.push(FillBuffer(USUAL_FRAME_SIZE, Some(8)));
		a.push(FillBuffer(USUAL_FRAME_SIZE, Some(9)));
		a.push(Check(Box::new(|h| {
			assert_eq!((h.stats.dropped, h.stats.late), (1, 1));
			// The frame filled in on top is not counted as a missing one: only 3's turn is.
			assert_eq!(h.stats.recovered + h.stats.concealed, 1);
			assert_eq!(h.stats.played, 9);
		})));
		simulate(a)
	}

	#[test]
	fn a_packet_too_late_to_wait_for_leaves_the_buffer_as_it_is() -> Result<()> {
		let mut a = vec![SimulateAction::CreateEncoder];
		for id in 0..20 {
			a.push(SimulateAction::ReceivePacket(id, true));
			a.push(SimulateAction::FillBuffer(USUAL_FRAME_SIZE, Some(id)));
		}
		a.push(SimulateAction::ReceivePacket(5, false));
		a.push(SimulateAction::Check(Box::new(|h| {
			assert_eq!(h.stats.late, 1);
			assert_eq!(h.queues[&ClientId(0)].late_frames, 0);
		})));
		simulate(a)
	}

	fn voice_encoder() -> Encoder {
		Encoder::new(
			audiopus::SampleRate::Hz48000,
			audiopus::Channels::Mono,
			audiopus::Application::Voip,
		)
		.unwrap()
	}

	#[test]
	fn the_longer_buffer_shrinks_after_a_while_without_late_packets() {
		let encoder = voice_encoder();
		let id = ClientId(0);
		let mut handler = AudioHandler::<ClientId>::new();
		let mut buf = vec![0.0; USUAL_FRAME_SIZE * CHANNEL_NUM];
		handler.handle_packet(id, voice_packet(&encoder, 0)).unwrap();
		let queue = handler.queues.get_mut(&id).unwrap();
		queue.buffering_samples = 0;
		queue.late_frames = 2;
		queue.clean_frames = LATE_DECAY_FRAMES - 2;
		handler.handle_packet(id, voice_packet(&encoder, 1)).unwrap();
		handler.fill_buffer(&mut buf);
		assert_eq!(handler.queues[&id].late_frames, 2);
		handler.fill_buffer(&mut buf);
		assert_eq!(handler.queues[&id].late_frames, 1);
		assert_eq!(handler.queues[&id].clean_frames, 0);
	}

	#[test]
	fn a_talker_whose_packets_came_late_starts_with_the_longer_buffer() {
		let encoder = voice_encoder();
		let id = ClientId(0);
		let mut handler = AudioHandler::<ClientId>::new();
		let mut buf = vec![0.0; USUAL_FRAME_SIZE * CHANNEL_NUM];
		handler.handle_packet(id, voice_packet(&encoder, 0)).unwrap();
		handler.queues.get_mut(&id).unwrap().late_frames = 3;
		let end = OutAudio::new(&AudioData::S2C {
			id: 1,
			codec: CodecType::OpusVoice,
			from: 0,
			data: &[],
		});
		handler
			.handle_packet(id, InAudioBuf::try_new(Direction::S2C, end.into_vec()).unwrap())
			.unwrap();
		for _ in 0..3 {
			handler.fill_buffer(&mut buf);
		}
		assert!(handler.queues.is_empty(), "the utterance ended");
		handler.handle_packet(id, voice_packet(&encoder, 40)).unwrap();
		let queue = &handler.queues[&id];
		assert_eq!(queue.late_frames, 3);
		assert_eq!(queue.buffering_samples, 3 * USUAL_FRAME_SIZE);
		// Someone new starts with the usual wait.
		handler.handle_packet(ClientId(1), voice_packet(&encoder, 0)).unwrap();
		assert_eq!(handler.queues[&ClientId(1)].buffering_samples, INITIAL_BUFFER_SAMPLES);
	}
}
