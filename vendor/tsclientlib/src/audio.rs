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

use audiopus::{packet, Channels, ErrorCode, SampleRate};
use thiserror::Error;
use tracing::{debug, info_span, trace, warn, Span};
use tsproto_packets::packets::{AudioData, CodecType, InAudioBuf};

use crate::ClientId;

mod decoder;
use decoder::Decoder;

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
/// Buffer for maximal 0.25 s without playing anything: this counts both channels.
const MAX_BUFFER_TIME: usize = 48_000 / 2;
/// Decodes to judge by when the queue is far longer than it needs to be: 1 s.
const FAR_BEHIND_COUNT: u32 = 50;
/// Decodes left out of the judging after a stall, while what was held up still comes in.
const SETTLING_COUNT: u32 = 5;
/// This many frames more than needed is far behind: 60 ms. Up to there a talker is only sped up
/// a little; from there on whole pitch periods go as well.
const FAR_BEHIND_FRAMES: i64 = 3;
/// From here on, 160 ms, pitch periods go twice as often.
const VERY_FAR_BEHIND_FRAMES: i64 = 8;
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
/// The same while every packet came with at least `SPARE_FRAMES` to spare, so the buffer is
/// longer than this line needs: 10 s of speech.
const SPARE_DECAY_FRAMES: u32 = 500;
/// A frame shorter, the packet that cut it finest would still have been a frame early.
const SPARE_FRAMES: u16 = 2;
/// Frames of speech in which a second stall means the line keeps stalling: 30 s. One alone is
/// caught up with; from the second on the buffer stays long enough for them.
const STALL_MEMORY_FRAMES: u32 = 1500;
/// Utterances for which a talker whose first packets came out of order is given a moment more
/// to have them all, before the first one plays.
const SHUFFLE_MEMORY: u8 = 16;
/// How long after a talker's utterance ended its packets are still told from the next one's:
/// 1 s of playing.
const STRAGGLER_SAMPLES: u64 = 48_000;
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
	#[error("Opus decode failed: {0}")]
	Decode(#[source] audiopus::Error),
	#[error("Get duplicate packet id {0}")]
	Duplicate(u16),
	#[error("Failed to get packet samples: {0}")]
	GetPacketSample(#[source] audiopus::Error),
	#[error("Audio queue is full, dropping")]
	QueueFull,
	/// `filled_in`: something else played in its place. Otherwise it was heard already, or its
	/// utterance had begun or ended without it.
	#[error("Audio packet is too late, dropping (wanted {wanted}, got {got})")]
	TooLate { wanted: u16, got: u16, filled_in: bool },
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
	/// Buffered for this duration.
	buffered_for_samples: usize,
	/// The first decode was put off by a call, for packets still on their way.
	held: bool,
	/// Ids whose turn has come since the first decode. While there are none, a packet from
	/// before `next_id` is not late: the first ones came out of order.
	passed: u16,
	/// The ids before `next_id`, the last one in the lowest bit: set where the turn was filled
	/// in without the packet.
	filled_in: u64,
	/// How long the queue was at the last decodes, to tell when it is longer than it needs to be.
	depths: Depths,
	/// Behind, and playing a little faster until it isn't.
	speeding_up: bool,
	/// Far behind, and dropping pitch periods until it isn't.
	catching_up: bool,
	/// Frames until the next pitch period may go.
	cut_wait: u8,
	/// A packet that doesn't decode was already warned about.
	broken_seen: bool,
	/// The last packet used the music codec, where a change of pitch is heard.
	music: bool,
	/// Frames still to fill in ahead of the queue, to make it that much longer now.
	stretch_frames: u8,
	line: Line,
}

/// What a talker's packets have been like on their way here. It is about their network, so it is
/// kept from one utterance to the next.
#[derive(Clone, Copy, Debug)]
struct Line {
	/// Frames the buffer holds on top for packets that come late. Each packet dropped for
	/// coming after its turn was filled in adds how late it was, up to `MAX_LATE_FRAMES`;
	/// speeding up never takes the buffer below it, and it shrinks a frame after
	/// `LATE_DECAY_FRAMES` clean ones, or `SPARE_DECAY_FRAMES` with room to spare.
	late_frames: u8,
	/// Frames played as received since the last late packet or shrink.
	clean_frames: u32,
	/// The fewest frames any packet came ahead of its turn in that time.
	spare_frames: u16,
	/// Frames until a stall is forgotten; another one before that is no one-off.
	stall_memory: u32,
	/// Utterances until first packets that came out of order are forgotten.
	shuffled: u8,
	/// How the last utterance ended, while its stragglers may still come.
	ended: Option<Ended>,
}

/// Where a talker's last utterance ended.
#[derive(Clone, Copy, Debug)]
struct Ended {
	/// The id after its last packet.
	next_id: u16,
	/// Whispers are numbered apart from other voice.
	whispering: bool,
	/// By the clock of `AudioHandler::played`.
	at: u64,
}

impl Ended {
	/// Whether this packet belongs to the utterance that is over.
	fn covers(&self, data: &AudioData) -> bool {
		matches!(data, AudioData::S2CWhisper { .. }) == self.whispering
			&& (1..=MAX_BUFFER_PACKETS as u16).contains(&self.next_id.wrapping_sub(data.id()))
	}
}

/// How many samples were queued at each of the last decodes, for judging how many of them the
/// network's jitter really needs.
#[derive(Debug)]
struct Depths {
	least: SlidingWindowMinimum<i64>,
	most: SlidingWindowMinimum<Reverse<i64>>,
	/// Samples taken out of the queue to catch up, less those filled in on top. Added to every
	/// depth, so the spread shows what the network did and not what was done about it.
	taken: i64,
	/// Decodes since the start or the last stall.
	seen: u32,
	/// The spread in frames up to that stall, which holds until there are enough new decodes.
	before: i64,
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
	/// Received but not played: too late, a duplicate, broken, or the queue was full.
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
	/// What was learned about each talker's network by the end of their last utterance. The next
	/// one starts from there instead of learning it again.
	lines: HashMap<Id, Line>,
	/// Samples of each channel played so far, as a clock.
	played: u64,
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

impl Default for Line {
	fn default() -> Self {
		Self {
			late_frames: 0,
			clean_frames: 0,
			spare_frames: u16::MAX,
			stall_memory: 0,
			shuffled: 0,
			ended: None,
		}
	}
}

impl Line {
	/// Something came `late_by` frames after its turn was filled in. Returns how many frames the
	/// buffer grows for it.
	fn late(&mut self, late_by: u8) -> u8 {
		let before = self.late_frames;
		self.late_frames = before.saturating_add(late_by).min(MAX_LATE_FRAMES);
		self.start_over();
		self.late_frames - before
	}

	/// Packets were held up for `frames` frames and then came after all. Filling in for them has
	/// made the queue that much longer already; this says whether it stays so.
	fn stalled(&mut self, frames: usize) {
		if frames > usize::from(MAX_LATE_FRAMES) {
			return;
		}
		if self.stall_memory > 0 {
			self.late(frames as u8);
		}
		self.stall_memory = STALL_MEMORY_FRAMES;
	}

	/// A packet played as received.
	fn clean(&mut self) {
		self.stall_memory = self.stall_memory.saturating_sub(1);
		if self.late_frames == 0 {
			return;
		}
		self.clean_frames += 1;
		let spare = self.spare_frames >= SPARE_FRAMES;
		let enough = if spare { SPARE_DECAY_FRAMES } else { LATE_DECAY_FRAMES };
		if self.clean_frames >= enough {
			self.late_frames -= 1;
			self.start_over();
		}
	}

	fn start_over(&mut self) {
		self.clean_frames = 0;
		self.spare_frames = u16::MAX;
	}
}

impl Depths {
	fn new() -> Self {
		Self {
			least: SlidingWindowMinimum::new(LAST_BUFFER_SIZE_COUNT),
			most: SlidingWindowMinimum::new(LAST_BUFFER_SIZE_COUNT),
			taken: 0,
			seen: 0,
			before: 0,
		}
	}

	/// After a stall the queue has another length, and the old ones say nothing about it.
	fn start_over(&mut self) {
		let before = if self.judges(FAR_BEHIND_COUNT) { self.spread() } else { self.before };
		*self = Self { before, ..Self::new() };
	}

	fn push(&mut self, samples: usize) {
		self.seen = self.seen.saturating_add(1);
		if self.seen > SETTLING_COUNT {
			let depth = samples as i64 + self.taken;
			self.least.push(depth);
			self.most.push(Reverse(depth));
		}
	}

	/// Whether there are `count` decodes to go by.
	fn judges(&self, count: u32) -> bool {
		self.seen >= SETTLING_COUNT + count
	}

	/// How many frames the network moved the queue up and down.
	fn spread(&self) -> i64 {
		(self.most.get_min().0 - self.least.get_min()) / USUAL_FRAME_SIZE as i64
	}

	/// The samples that were in the queue all the time without ever being needed.
	fn excess(&self, late_frames: u8) -> i64 {
		let before = if self.judges(LAST_BUFFER_SIZE_COUNT.into()) { 0 } else { self.before };
		let needed = self.spread().max(before).max(MIN_BUFFER_PACKETS.max(late_frames).into());
		self.least.get_min() - self.taken - needed * USUAL_FRAME_SIZE as i64
	}
}

/// The samples of each channel a packet holds.
fn packet_samples(data: &[u8]) -> Result<usize> {
	let samples = data
		.try_into()
		.and_then(|packet| packet::nb_samples(packet, SAMPLE_RATE))
		.map_err(Error::GetPacketSample)?;
	if samples == 0 {
		// It says it holds no frames, which only a broken one does.
		return Err(Error::GetPacketSample(ErrorCode::InvalidPacket.into()));
	}
	if samples > MAX_BUFFER_SIZE {
		return Err(Error::TooManySamples);
	}
	Ok(samples)
}

impl AudioQueue {
	fn new(packet: InAudioBuf) -> Result<Self> {
		let data = packet.data().data();
		let last_packet_samples = packet_samples(data.data())?;
		let whispering = matches!(data, AudioData::S2CWhisper { .. });

		let mut res = Self {
			span: Span::current(),
			decoder: Decoder::new().map_err(Error::CreateDecoder)?,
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
			buffered_for_samples: 0,
			held: false,
			passed: 0,
			filled_in: 0,
			depths: Depths::new(),
			speeding_up: false,
			catching_up: false,
			cut_wait: 0,
			broken_seen: false,
			music: false,
			stretch_frames: 0,
			line: Default::default(),
		};
		res.add_packet(packet)?;
		Ok(res)
	}

	pub fn is_whispering(&self) -> bool {
		self.whispering
	}
	/// Frames this talker's buffer holds on top for packets that come late.
	pub fn late_frames(&self) -> u8 {
		self.line.late_frames
	}

	/// The turn of the next `count` ids has come; `filled_in` if something else played instead.
	fn pass(&mut self, count: u16, filled_in: bool) {
		self.next_id = self.next_id.wrapping_add(count);
		self.passed = self.passed.saturating_add(count);
		let marks = 1u64.checked_shl(count.into()).unwrap_or(0).wrapping_sub(1);
		self.filled_in = self.filled_in.checked_shl(count.into()).unwrap_or(0)
			| if filled_in { marks } else { 0 };
	}

	fn add_packet(&mut self, packet: InAudioBuf) -> Result<()> {
		let _span = self.span.clone().entered();
		if self.packet_buffer.len() >= MAX_BUFFER_PACKETS {
			return Err(Error::QueueFull);
		}
		let data = packet.data().data();
		let id = data.id();
		let end = data.data().len() <= 1;
		let samples = if end { 0 } else { packet_samples(data.data())? };

		let ahead = id.wrapping_sub(self.next_id);
		if ahead > MAX_BUFFER_PACKETS as u16 {
			let late_by = self.next_id.wrapping_sub(id);
			let old = self.line.ended.is_some_and(|ended| ended.covers(data));
			if old || end || self.passed > 0 || late_by > u16::from(MAX_LATE_FRAMES) {
				return Err(self.too_late(id, late_by, old));
			}
			// Nothing has played yet, so it is in time. An utterance can begin with a burst of
			// packets, what was said just before it was noticed, and they come in any order.
			self.next_id = id;
			self.line.shuffled = SHUFFLE_MEMORY;
		} else if self.passed > 0 {
			self.line.spare_frames = self.line.spare_frames.min(ahead);
		}
		if end {
			// Nothing more is coming to wait for.
			self.buffering_samples = 0;
		}
		let packet = QueuePacket { packet, samples, id };

		// Put into first spot where the id is smaller, counted from the next one due: with an
		// earlier first packet the queue can span more ids than it holds packets.
		let due = self.next_id;
		let i = self.packet_buffer.len()
			- self
				.packet_buffer
				.iter()
				.rev()
				.take_while(|p| p.id.wrapping_sub(due) >= id.wrapping_sub(due))
				.count();
		// Check for duplicate packet
		if let Some(p) = self.packet_buffer.get(i) {
			if p.id == packet.id {
				return Err(Error::Duplicate(p.id));
			}
		}

		trace!("Insert packet {} at {}", id, i);
		// It counts towards the wait along with the lost ones between it and the rest. One from
		// the middle was counted as lost when the one after it came.
		let gap = if i == self.packet_buffer.len() {
			self.packet_buffer.back().map(|last| id.wrapping_sub(last.id))
		} else if i == 0 {
			self.packet_buffer.front().map(|first| first.id.wrapping_sub(id))
		} else {
			None
		};
		if let Some(gap) = gap {
			let lost = usize::from(gap.saturating_sub(1)) * self.last_packet_samples;
			self.buffering_samples = self.buffering_samples.saturating_sub(samples + lost);
		}

		self.packet_buffer_samples += packet.samples;
		self.packet_buffer.insert(i, packet);

		Ok(())
	}

	/// What becomes of a packet that came `late_by` ids after its turn; `old` is from the
	/// utterance before.
	fn too_late(&mut self, id: u16, late_by: u16, old: bool) -> Error {
		let mark = 1u64.checked_shl(u32::from(late_by) - 1).unwrap_or(0);
		let filled_in = self.filled_in & mark != 0;
		if filled_in {
			self.filled_in &= !mark;
			if late_by <= u16::from(MAX_LATE_FRAMES) {
				// From now on the buffer holds that much more, filled in at once ahead of the
				// queue, so the next one that late is in time.
				self.stretch_frames += self.line.late(late_by as u8);
			}
		} else if !old
			&& late_by > self.passed
			&& late_by - self.passed <= u16::from(MAX_LATE_FRAMES)
		{
			// The first packets came out of order and the first tick fell between them.
			self.line.shuffled = SHUFFLE_MEMORY;
		}
		Error::TooLate { wanted: self.next_id, got: id, filled_in }
	}

	/// The samples from the next id to the end of the queue, lost packets among them included.
	fn queued_samples(&self) -> usize {
		let lost = self.packet_buffer.back().map_or(0, |last| {
			usize::from(last.id.wrapping_sub(self.next_id)) + 1 - self.packet_buffer.len()
		});
		self.packet_buffer_samples + lost * self.last_packet_samples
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
		let mut data = None;
		let mut len = self.last_packet_samples;
		if let Some(packet) = packet {
			let audio = packet.packet.data().data();
			data = Some(audio.data());
			len = packet.samples;
			self.whispering = matches!(audio, AudioData::S2CWhisper { .. });
			self.music = audio.codec() == CodecType::OpusMusic;
		}
		// Counted before decoding, so a talker whose packets fail to decode goes away too.
		self.concealed_samples += if len == 0 { USUAL_FRAME_SIZE } else { len };

		let start = self.decoded_buffer.len();
		self.decoded_buffer.resize(start + len * CHANNEL_NUM, 0.0);
		let output = &mut self.decoded_buffer[start..];
		let mut decoded = self.decoder.decode(data, output, fec);
		let mut broken = false;
		if let (Err(error), Some(data)) = (&decoded, data) {
			// Anyone can send a broken packet, so it says so once. It is filled in like a lost one.
			if self.broken_seen {
				debug!(%error, len = data.len(), "Broken audio packet");
			} else {
				warn!(%error, len = data.len(), "Broken audio packet");
				self.broken_seen = true;
			}
			broken = true;
			decoded = self.decoder.decode(None, output, false);
		}
		let len = match decoded {
			Ok(len) => len,
			Err(error) => {
				self.decoded_buffer.truncate(start);
				return Err(Error::Decode(error));
			}
		};
		self.last_packet_samples = len;
		self.decoded_buffer.truncate(start + len * CHANNEL_NUM);

		if packet.is_some() && !fec {
			// Its turn came, whatever was in it.
			self.stalled_samples = 0;
		}
		if packet.is_some() && !fec && !broken {
			self.concealed_samples = 0;
			self.stats.played += 1;
			self.line.clean();
		} else if fec && !broken {
			self.stats.recovered += 1;
		} else if !inserted {
			self.stats.concealed += 1;
			if broken && !fec {
				self.stats.dropped += 1;
			}
		}
		Ok(())
	}

	/// Plays what was just decoded a little faster while the queue is longer than the line needs.
	///
	/// After a stall everything that was held up plays that much later, and only this takes the
	/// delay away again while someone talks on. Nothing is dropped in one piece for it.
	fn catch_up(&mut self) {
		if self.stalled_samples > 0 {
			// Nothing is queued: either a stall, after which everything is judged anew, or
			// packets that are lost, which no buffer would have held.
			return;
		}
		self.depths.push(self.queued_samples());
		if !self.depths.judges(FAR_BEHIND_COUNT) {
			return;
		}
		let left = self.depths.excess(self.line.late_frames);
		let excess = left / USUAL_FRAME_SIZE as i64;
		if excess >= FAR_BEHIND_FRAMES {
			self.catching_up = true;
		} else if excess < 1 {
			self.catching_up = false;
		}
		// A frame too many starts it. It ends when that frame is gone, not when it has begun to
		// go: the rest would stay for good, a frame of delay for as long as they talk.
		if left <= 0 {
			self.speeding_up = false;
		} else if excess >= 1 {
			self.speeding_up |=
				self.catching_up || self.depths.judges(LAST_BUFFER_SIZE_COUNT.into());
		}
		if !self.speeding_up {
			return;
		}

		let frames = self.last_packet_samples;
		let start = self.decoded_buffer.len() - frames * CHANNEL_NUM;
		let mut percent = excess.clamp(1, 2) as usize;
		if self.catching_up {
			if self.cut_wait > 0 {
				self.cut_wait -= 1;
				percent = 0;
			} else if cut_period(&mut self.decoded_buffer, start, frames, self.music) {
				self.cut_wait = if excess >= VERY_FAR_BEHIND_FRAMES { 1 } else { 2 };
				percent = 0;
			} else {
				// Nothing repeats here, so it isn't a voiced sound and has no pitch to change.
				percent = 3;
			}
		}
		if self.music {
			percent = 1;
		}
		let kept = (self.decoded_buffer.len() - start) / CHANNEL_NUM;
		speed_up(&mut self.decoded_buffer, start, kept, percent);
		let kept = (self.decoded_buffer.len() - start) / CHANNEL_NUM;
		debug!(excess, frames, kept, "Speed-up buffer");
		self.depths.taken += (frames - kept) as i64;
	}

	/// Decode data and return the requested length of buffered data.
	///
	/// Returns `true` in the second return value when the stream ended,
	/// `false` when it continues normally.
	pub fn get_next_data(&mut self, len: usize) -> Result<(&mut [f32], bool)> {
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
				return Ok((&mut [], false));
			}
		}
		if self.passed == 0 && self.line.shuffled > 0 && !self.held {
			// Where the first packets come out of order, the very first may be the last to come,
			// a moment from now. It would be too late once another one has played.
			self.held = true;
			return Ok((&mut [], false));
		}
		// Need to refill buffer
		self.decoded_buffer.drain(..self.decoded_pos);
		// They are gone now, and must not go a second time if this returns early.
		self.decoded_pos = 0;

		while self.decoded_buffer.len() < len {
			trace!(decoded_buffer = self.decoded_buffer.len(), len, "get_next_data");

			// Longer for a late packet: a frame filled in ahead of what is queued, which then
			// plays a frame later. With nothing queued, waiting does the same.
			if self.stretch_frames > 0
				&& self.packet_buffer.front().is_some_and(|packet| packet.samples > 0)
			{
				self.stretch_frames -= 1;
				debug!(late_frames = self.line.late_frames, "Lengthening buffer for late packets");
				self.decode_packet(None, false, true)?;
				self.depths.taken -= self.last_packet_samples as i64;
				if self.last_packet_samples == 0 {
					break;
				}
				continue;
			}

			// Decode a packet
			if let Some(packet) = self.packet_buffer.pop_front() {
				if packet.packet.data().data().data().len() <= 1 {
					// End of stream
					self.next_id = packet.id.wrapping_add(1);
					return Ok((&mut self.decoded_buffer, true));
				}

				self.packet_buffer_samples -= packet.samples;
				// Ids lost while the queue was empty were filled in as they fell due.
				let frame = self.last_packet_samples.max(1);
				let covered = (self.stalled_samples / frame)
					.min(usize::from(packet.id.wrapping_sub(self.next_id)));
				self.stalled_samples -= covered * frame;
				self.pass(covered as u16, true);
				let need = self.next_id;
				if packet.id != need {
					debug_assert!(
						packet.id.wrapping_sub(need) <= MAX_BUFFER_PACKETS as u16,
						"Invalid packet queue state: {} < {}",
						packet.id,
						need
					);
					// Packet loss
					debug!(need, have = packet.id, "Audio packet loss");
					self.pass(1, true);
					if packet.id == self.next_id {
						// Can use forward-error-correction
						self.decode_packet(Some(&packet), true, false)?;
					} else {
						self.decode_packet(None, false, false)?;
					}
					self.packet_buffer_samples += packet.samples;
					self.packet_buffer.push_front(packet);
				} else {
					let held_up = self.stalled_samples / USUAL_FRAME_SIZE;
					if held_up > 0 {
						// They weren't lost, only held up, and everything plays that much later.
						debug!(frames = held_up, "Audio stalled");
						self.line.stalled(held_up);
						self.depths.start_over();
						self.speeding_up = false;
						self.catching_up = false;
					}
					self.pass(1, false);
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

			self.catch_up();
		}

		if self.decoded_buffer.len() < len {
			self.decoded_buffer.resize(len, 0.0);
		}
		self.decoded_pos = len;
		Ok((&mut self.decoded_buffer[..len], false))
	}
}

/// Takes one pitch period, or up to 10 ms of near silence, out of the last `frames` of the buffer
/// and fades across the joint, so what is left keeps its pitch. Returns whether anything went:
/// with nothing in it that repeats, or with `quiet_only` and a sound, all of it stays.
fn cut_period(buffer: &mut Vec<f32>, start: usize, frames: usize, quiet_only: bool) -> bool {
	/// Pitch periods from 400 Hz down to 100 Hz. A lower voice has two of them in 20 ms at most
	/// once, and is sped up instead where that doesn't fit.
	const SHORTEST: usize = 48_000 / 400;
	const LONGEST: usize = 48_000 / 100;
	/// Quieter than this, −50 dBFS, nobody hears what went.
	const QUIET: f32 = 0.003;
	/// How alike two periods must be, as NetEQ has it.
	const ALIKE: f32 = 0.9;
	/// The search looks at every fourth sample and place first.
	const COARSE: usize = 4;

	let longest = LONGEST.min(frames / 2);
	if longest < SHORTEST {
		return false;
	}
	let mono: Vec<f32> = buffer[start..start + frames * CHANNEL_NUM]
		.chunks(CHANNEL_NUM)
		.map(|f| f[0] + f[1])
		.collect();
	let energy: f32 = mono.iter().map(|sample| sample * sample).sum();
	let period = if energy <= (QUIET * CHANNEL_NUM as f32).powi(2) * frames as f32 {
		longest
	} else if quiet_only {
		return false;
	} else {
		let alike = |lag: usize, step: usize| {
			let (mut both, mut first, mut second) = (0.0, 1e-9, 1e-9);
			for i in (0..frames - longest).step_by(step) {
				let (a, b) = (mono[i], mono[i + lag]);
				both += a * b;
				first += a * a;
				second += b * b;
			}
			both / f32::sqrt(first * second)
		};
		let best = |lags: &mut dyn Iterator<Item = usize>, step: usize| {
			lags.map(|lag| (alike(lag, step), lag)).fold((-1.0, SHORTEST), |best, next| {
				if next.0 > best.0 {
					next
				} else {
					best
				}
			})
		};
		let (_, near) = best(&mut (SHORTEST..=longest).step_by(COARSE), COARSE);
		let near = near.saturating_sub(COARSE - 1).max(SHORTEST)..=(near + COARSE - 1).min(longest);
		let (alike, period) = best(&mut near.into_iter(), 1);
		if alike < ALIKE {
			return false;
		}
		period
	};
	let (first, second) =
		buffer[start..start + 2 * period * CHANNEL_NUM].split_at_mut(period * CHANNEL_NUM);
	let frames = first.chunks_mut(CHANNEL_NUM).zip(second.chunks(CHANNEL_NUM)).enumerate();
	for (i, (first, second)) in frames {
		let t = i as f32 / period as f32;
		for (first, second) in first.iter_mut().zip(second) {
			*first += (second - *first) * t;
		}
	}
	buffer.drain(start + period * CHANNEL_NUM..start + 2 * period * CHANNEL_NUM);
	true
}

/// Shortens the last `frames` of the buffer by `percent`, resampling them along a smooth curve.
/// Dropping samples instead leaves a small step at each one. The first and last frame stay as
/// they are, so the audio on either side still joins up.
fn speed_up(buffer: &mut Vec<f32>, start: usize, frames: usize, percent: usize) {
	let kept = frames - frames * percent / 100;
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
				* t
				* (c - a + t * (2.0 * a - 5.0 * b + 4.0 * c - d + t * (3.0 * (b - c) + d - a)));
		}
	}
	buffer.truncate(start + kept * CHANNEL_NUM);
}

#[test]
fn speeding_up_shortens_smoothly() {
	for frames in 0..400 {
		for (start, percent) in [(0, 1), (2, 3), (18, 1)] {
			// A ramp stays a ramp, a little steeper, and what is before it is untouched.
			let original: Vec<f32> = (0..start + frames * CHANNEL_NUM).map(|i| i as f32).collect();
			let mut actual = original.clone();
			speed_up(&mut actual, start, frames, percent);
			let kept = frames - frames * percent / 100;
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
				assert!((actual - original).abs() < 1e-2, "{} against {}", actual, original);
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
fn a_pitch_period_goes_without_a_step_or_a_change_of_pitch() {
	// A voice at 140 Hz: 343 samples a period, with overtones.
	let voice = |i: usize| {
		let at = i as f32 * 140.0 / 48_000.0;
		let sound: f32 = (1..6).map(|n| (at * n as f32 * std::f32::consts::TAU).sin()).sum();
		0.1 * sound
	};
	let frames = USUAL_FRAME_SIZE;
	let original: Vec<f32> = (0..frames).flat_map(|i| [voice(i); CHANNEL_NUM]).collect();
	let mut shorter = original.clone();
	assert!(cut_period(&mut shorter, 0, frames, false));
	let gone = frames - shorter.len() / CHANNEL_NUM;
	assert!(gone.abs_diff(343) <= 1, "a whole period went: {}", gone);
	// It goes on as if nothing had happened, at both ends too.
	assert_eq!(shorter[0], original[0]);
	assert_eq!(shorter.last(), original.last());
	for (i, sample) in shorter.chunks(CHANNEL_NUM).enumerate() {
		assert!((sample[0] - voice(i)).abs() < 0.02, "at {i}: {} for {}", sample[0], voice(i));
	}
	// The same for music leaves it alone, unless there is nothing to hear.
	let mut music = original.clone();
	assert!(!cut_period(&mut music, 0, frames, true));
	assert_eq!(music, original);
	let mut silence = vec![0.0; frames * CHANNEL_NUM];
	assert!(cut_period(&mut silence, 0, frames, true));
	assert_eq!(silence.len(), frames);
	// Noise doesn't repeat, and packets under 5 ms have no room for two periods.
	let mut state = 1u32;
	let mut noise = original.clone();
	for sample in &mut noise {
		state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
		*sample = state as f32 / u32::MAX as f32 - 0.5;
	}
	assert!(!cut_period(&mut noise, 0, frames, false));
	assert!(!cut_period(&mut silence, 0, 120, false));
}

#[test]
fn speeding_up_leaves_no_steps_in_a_tone() {
	// 3 kHz at 48 kHz: neighbouring samples differ by at most 0.39. A dropped sample
	// doubles that at one point; resampling must not.
	let frames = USUAL_FRAME_SIZE;
	let mut tone: Vec<f32> = (0..frames)
		.flat_map(|i| {
			let value = (i as f32 * std::f32::consts::TAU * 3000.0 / 48000.0).sin();
			[value; CHANNEL_NUM]
		})
		.collect();
	speed_up(&mut tone, 0, frames, 1);
	assert_eq!(tone.len(), (frames - frames / 100) * CHANNEL_NUM);
	let step = tone
		.chunks(CHANNEL_NUM)
		.collect::<Vec<_>>()
		.windows(2)
		.map(|pair| (pair[1][0] - pair[0][0]).abs())
		.fold(0.0, f32::max);
	assert!(step < 0.41, "largest step {}", step);
}

impl<Id: Clone + Debug + Eq + Hash + PartialEq> Default for AudioHandler<Id> {
	fn default() -> Self {
		decoder::warm_up();
		Self {
			queues: Default::default(),
			stats: Default::default(),
			talker_stats: Default::default(),
			lines: Default::default(),
			played: 0,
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
	/// function is called, which may change the samples. The queue volume is applied after calling
	/// the preprocessor.
	///
	/// Returns the clients that are not talking anymore.
	pub fn fill_buffer_with_proc<F: FnMut(&Id, &mut [f32])>(
		&mut self,
		buf: &mut [f32],
		mut handle: F,
	) -> Vec<Id> {
		trace!(len = buf.len(), "Filling audio buffer");
		self.played += (buf.len() / CHANNEL_NUM) as u64;
		let mut to_remove = Vec::new();
		for (id, queue) in self.queues.iter_mut() {
			// What was held up all that time can come at the last moment, and then plays.
			let resumed = queue.stalled_samples > 0 && !queue.packet_buffer.is_empty();
			if queue.concealed_samples >= MAX_CONCEALED_SAMPLES && !resumed {
				debug!(concealed_samples = queue.concealed_samples, "Removing talker");
				self.stats.timed_out += 1;
				self.talker_stats.entry(id.clone()).or_default().timed_out += 1;
				queue.packet_buffer.clear();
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

		let ended_at = self.played;
		to_remove.retain(|id| {
			let Some(mut queue) = self.queues.remove(id) else {
				return true;
			};
			// What the talker's network needed lasts beyond the utterance.
			let (next_id, whispering) = (queue.next_id, queue.whispering);
			queue.line.ended = Some(Ended { next_id, whispering, at: ended_at });
			self.lines.insert(id.clone(), queue.line);
			// After a short pause the next utterance is here already, behind the end of this one.
			for packet in std::mem::take(&mut queue.packet_buffer) {
				let _ = self.handle_packet(id.clone(), packet.packet);
			}
			match self.queues.get_mut(id) {
				Some(next) => {
					next.volume = queue.volume;
					false
				}
				None => true,
			}
		});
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
					Error::TooLate { filled_in, .. } => {
						dropped.dropped = 1;
						dropped.late = filled_in.into();
					}
					Error::Duplicate(_) | Error::QueueFull => dropped.dropped = 1,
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

			let mut line = self.lines.get(&id).copied().unwrap_or_default();
			line.ended =
				line.ended.filter(|ended| self.played.wrapping_sub(ended.at) < STRAGGLER_SAMPLES);
			if let Some(ended) = line.ended.filter(|ended| ended.covers(packet.data().data())) {
				// Alone it would play as a scrap of what was said before.
				let dropped = VoiceStats { dropped: 1, ..Default::default() };
				self.stats.add(dropped);
				self.talker_stats.entry(id).or_default().add(dropped);
				return Err(Error::TooLate {
					wanted: ended.next_id,
					got: packet.data().data().id(),
					filled_in: false,
				});
			}
			line.shuffled = line.shuffled.saturating_sub(1);

			let _span = info_span!("audio queue", client = ?id);
			trace!("Adding talker");
			let mut queue = AudioQueue::new(packet)?;
			// A talker whose packets came late before starts with the buffer that needed.
			queue.line = line;
			queue.buffering_samples =
				INITIAL_BUFFER_SAMPLES.max(usize::from(line.late_frames) * USUAL_FRAME_SIZE);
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
		// 4 and 5 are held up; 3 never comes in time and is filled in.
		a.push(SimulateAction::ReceivePacket(4, true));
		a.push(SimulateAction::ReceivePacket(5, true));
		a.push(SimulateAction::FillBuffer(USUAL_FRAME_SIZE, None));
		a.push(SimulateAction::FillBuffer(USUAL_FRAME_SIZE, Some(4)));
		a.push(SimulateAction::ReceivePacket(3, false));
		a.push(SimulateAction::Check(Box::new(|h| {
			assert_eq!(h.stats.dropped, 1);
			assert_eq!(h.stats.late, 1);
			assert_eq!(h.talker_stats[&ClientId(0)].late, 1);
			// Two frames after its turn: the buffer grows by two.
			assert_eq!(h.queues[&ClientId(0)].line.late_frames, 2);
		})));
		// Neither a second copy of it nor one of a packet that did play was missing, so the
		// buffer stays as it is.
		a.push(SimulateAction::ReceivePacket(3, false));
		a.push(SimulateAction::ReceivePacket(1, false));
		a.push(SimulateAction::Check(Box::new(|h| {
			assert_eq!((h.stats.dropped, h.stats.late), (3, 1));
			assert_eq!(h.queues[&ClientId(0)].line.late_frames, 2);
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
			assert_eq!((queue.line.late_frames, queue.stretch_frames), (1, 1));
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
		for id in (0..5).chain(6..20) {
			a.push(SimulateAction::ReceivePacket(id, true));
			a.push(SimulateAction::FillBuffer(USUAL_FRAME_SIZE, (id < 5).then_some(id)));
		}
		a.push(SimulateAction::FillBuffer(USUAL_FRAME_SIZE, Some(19)));
		a.push(SimulateAction::ReceivePacket(5, false));
		a.push(SimulateAction::Check(Box::new(|h| {
			assert_eq!(h.stats.late, 1);
			assert_eq!(h.queues[&ClientId(0)].line.late_frames, 0);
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
		queue.line.late_frames = 3;
		queue.line.clean_frames = LATE_DECAY_FRAMES - 2;
		queue.line.spare_frames = 1;
		handler.handle_packet(id, voice_packet(&encoder, 1)).unwrap();
		handler.fill_buffer(&mut buf);
		assert_eq!(handler.queues[&id].line.late_frames, 3);
		handler.fill_buffer(&mut buf);
		let queue = handler.queues.get_mut(&id).unwrap();
		assert_eq!(queue.line.late_frames, 2);
		assert_eq!(queue.line.clean_frames, 0);
		// Sooner when every packet had time to spare: this one is two frames ahead of its turn.
		queue.line.clean_frames = SPARE_DECAY_FRAMES - 1;
		for packet in [4, 3, 2] {
			handler.handle_packet(id, voice_packet(&encoder, packet)).unwrap();
		}
		assert_eq!(handler.queues[&id].line.spare_frames, 0);
		handler.fill_buffer(&mut buf);
		assert_eq!(handler.queues[&id].line.late_frames, 2, "2 came just in time");
		handler.queues.get_mut(&id).unwrap().line.spare_frames = SPARE_FRAMES;
		handler.fill_buffer(&mut buf);
		assert_eq!(handler.queues[&id].line.late_frames, 1);
	}

	#[test]
	fn a_talker_whose_packets_came_late_starts_with_the_longer_buffer() {
		let encoder = voice_encoder();
		let id = ClientId(0);
		let mut handler = AudioHandler::<ClientId>::new();
		let mut buf = vec![0.0; USUAL_FRAME_SIZE * CHANNEL_NUM];
		handler.handle_packet(id, voice_packet(&encoder, 0)).unwrap();
		handler.queues.get_mut(&id).unwrap().line.late_frames = 3;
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
		assert_eq!(queue.line.late_frames, 3);
		assert_eq!(queue.buffering_samples, 3 * USUAL_FRAME_SIZE);
		// Someone new starts with the usual wait.
		handler.handle_packet(ClientId(1), voice_packet(&encoder, 0)).unwrap();
		assert_eq!(handler.queues[&ClientId(1)].buffering_samples, INITIAL_BUFFER_SAMPLES);
	}

	/// The end of an utterance.
	fn end_packet_at(id: u16) -> InAudioBuf {
		raw_packet(id, CodecType::OpusVoice, &[])
	}

	fn raw_packet(id: u16, codec: CodecType, data: &[u8]) -> InAudioBuf {
		let packet = OutAudio::new(&AudioData::S2C { id, codec, from: 0, data });
		InAudioBuf::try_new(Direction::S2C, packet.into_vec()).unwrap()
	}

	/// One talker's network, played in the hub's 10 ms steps. Every packet holds 20 ms of a tone.
	struct Room {
		handler: AudioHandler<ClientId>,
		encoder: Encoder,
		/// The ids that were in the queue at the last step.
		queued: Vec<u16>,
		/// Every id that was decoded as itself, in order.
		heard: Vec<u16>,
	}

	impl Room {
		fn new() -> Self {
			let handler = AudioHandler::new();
			Self { handler, encoder: voice_encoder(), queued: Vec::new(), heard: Vec::new() }
		}

		fn receive(&mut self, id: u16) -> bool {
			let mut tone = [0.0; USUAL_FRAME_SIZE];
			for (i, sample) in tone.iter_mut().enumerate() {
				let at = (usize::from(id) * USUAL_FRAME_SIZE + i) as f32 / 48_000.0;
				*sample = 0.25 * (at * 200.0 * std::f32::consts::TAU).sin();
			}
			let mut data = [0; 1275];
			let len = self.encoder.encode_float(&tone, &mut data[..]).unwrap();
			let packet = raw_packet(id, CodecType::OpusVoice, &data[..len]);
			self.handler.handle_packet(ClientId(0), packet).is_ok()
		}

		fn end(&mut self, id: u16) {
			let _ = self.handler.handle_packet(ClientId(0), end_packet_at(id));
		}

		fn ids(&self) -> Vec<u16> {
			let queue = self.handler.queues.get(&ClientId(0));
			queue.map_or(Vec::new(), |queue| {
				let voice = queue.packet_buffer.iter().filter(|packet| packet.samples > 0);
				voice.map(|packet| packet.id).collect()
			})
		}

		fn line(&self) -> Line {
			match self.handler.queues.get(&ClientId(0)) {
				Some(queue) => queue.line,
				None => self.handler.lines[&ClientId(0)],
			}
		}

		/// 10 ms. Returns how loud they were.
		fn step(&mut self) -> f32 {
			self.queued = self.ids();
			let mut buf = vec![0.0; 960];
			self.handler.fill_buffer(&mut buf);
			let left = self.ids();
			self.heard.extend(self.queued.iter().filter(|id| !left.contains(id)));
			buf.iter().map(|sample| sample.abs()).sum()
		}

		/// Until nothing is left to play.
		fn play_out(&mut self) {
			for _ in 0..200 {
				if self.handler.queues.is_empty() {
					return;
				}
				self.step();
			}
			panic!("still playing");
		}
	}

	/// Every order four packets can come in.
	fn orders() -> Vec<[u16; 4]> {
		let mut orders = Vec::new();
		for a in 0..4 {
			for b in (0..4).filter(|b| *b != a) {
				for c in (0..4).filter(|c| ![a, b].contains(c)) {
					orders.push([a, b, c, 6 - a - b - c]);
				}
			}
		}
		assert_eq!(orders.len(), 24);
		orders
	}

	#[test]
	fn the_burst_an_utterance_begins_with_plays_whole_in_any_order() {
		// Also where the ids wrap around between the packets.
		for first in [100u16, 65_533, 65_534, 65_535, 0] {
			for order in orders() {
				let mut room = Room::new();
				for offset in order {
					assert!(room.receive(first.wrapping_add(offset)), "{:?} from {}", order, first);
				}
				for offset in 4..20 {
					room.step();
					room.step();
					assert!(room.receive(first.wrapping_add(offset)));
				}
				room.end(first.wrapping_add(20));
				room.play_out();
				let all: Vec<u16> = (0..20).map(|offset| first.wrapping_add(offset)).collect();
				assert_eq!(room.heard, all, "{order:?} from {first}");
				let played = VoiceStats { played: 20, ..Default::default() };
				assert_eq!(room.handler.take_stats(), played, "{order:?} from {first}");
				assert_eq!(room.line().late_frames, 0);
			}
		}
	}

	#[test]
	fn a_burst_longer_than_the_queue_keeps_its_order() {
		// After a second without a packet a whole queue of them can come at once, and the first
		// ones last. Some are lost.
		let mut room = Room::new();
		for id in std::iter::once(105).chain(112..=155).chain(vec![100, 101, 103, 102]) {
			assert!(room.receive(id), "{}", id);
		}
		let expected: Vec<u16> = (100..=103).chain(vec![105]).chain(112..=155).collect();
		assert_eq!(room.ids(), expected);
		room.end(156);
		room.play_out();
		assert_eq!(room.heard, expected);
	}

	#[test]
	fn as_many_lost_packets_as_the_queue_holds_are_no_broken_queue() {
		let mut room = Room::new();
		assert!(room.receive(0));
		while !room.ids().is_empty() {
			room.step();
		}
		assert!(room.receive(1 + MAX_BUFFER_PACKETS as u16));
		room.play_out();
	}

	#[test]
	fn a_burst_that_the_first_decode_falls_into_makes_no_buffer_longer() {
		for order in orders() {
			for split in 1..4 {
				let mut room = Room::new();
				let mut first = 0;
				for utterance in 0..4 {
					for (i, offset) in order.iter().enumerate() {
						if i == split {
							room.step();
						}
						room.receive(first + offset);
					}
					for offset in 4..20 {
						room.step();
						room.step();
						assert!(room.receive(first + offset));
					}
					room.end(first + 20);
					room.play_out();
					let stats = room.handler.take_stats();
					assert_eq!((stats.late, room.line().late_frames), (0, 0), "{order:?}/{split}");
					// At most the start of one frame is missed, and once it is known that they
					// come in any order, nothing is.
					let missed = if utterance == 0 { 1 } else { 0 };
					assert!(
						stats.played >= 20 - missed,
						"{:?}/{} {}: {:?}",
						order,
						split,
						utterance,
						stats
					);
					assert_eq!(stats.played + stats.dropped, 20);
					first += 21;
				}
			}
		}
	}

	#[test]
	fn a_burst_in_order_plays_without_waiting_for_more() {
		let mut room = Room::new();
		for id in 0..4 {
			room.receive(id);
		}
		room.step();
		assert_eq!(room.heard, [0], "at the first step");
		room.end(4);
		room.play_out();
		// Out of order, it waits one step for whatever is still on its way, and that is
		// remembered for a while.
		for (first, waits) in [(5, true), (10, true)] {
			for id in if first == 5 { [6, 5, 7, 8] } else { [10, 11, 12, 13] } {
				assert!(room.receive(id));
			}
			let before = room.heard.len();
			room.step();
			assert_eq!(room.heard.len() == before, waits);
			room.step();
			assert_eq!(room.heard.last(), Some(&first));
			room.end(first + 4);
			room.play_out();
		}
	}

	#[test]
	fn a_packet_that_is_really_late_still_makes_the_buffer_longer() {
		let mut room = Room::new();
		for id in [3, 0, 1, 2] {
			assert!(room.receive(id));
		}
		// 10 comes two frames after its turn was filled in.
		for id in (4..10).chain(11..) {
			room.step();
			room.step();
			assert!(room.receive(id));
			if room.handler.queues[&ClientId(0)].next_id == 12 {
				break;
			}
		}
		assert!(!room.receive(10));
		let line = room.line();
		assert_eq!(line.late_frames, 2);
		let stats = room.handler.take_stats();
		assert_eq!((stats.dropped, stats.late), (1, 1));
		assert_eq!(stats.concealed + stats.recovered, 1);
	}

	#[test]
	fn what_an_ended_utterance_left_behind_does_not_reach_the_next_one() {
		let mut room = Room::new();
		for id in 0..6 {
			assert!(room.receive(id));
		}
		room.end(6);
		room.play_out();
		room.handler.take_stats();
		// A second copy, and the marker's: too old to play, and no news about the network.
		assert!(!room.receive(5));
		room.end(6);
		assert!(room.handler.queues.is_empty(), "a scrap of the past is no one talking");
		// The next one comes in shuffled. It begins with 7, not with what 5 and 6 were.
		for id in [9, 8] {
			assert!(room.receive(id));
		}
		assert!(!room.receive(5));
		room.end(6);
		for id in [7, 10] {
			assert!(room.receive(id));
		}
		room.end(11);
		room.heard.clear();
		room.play_out();
		assert_eq!(room.heard, [7, 8, 9, 10]);
		assert_eq!(room.line().late_frames, 0);
		assert_eq!(room.handler.take_stats().late, 0);
		// A second later the numbers mean nothing any more: someone new may have the client id.
		for _ in 0..100 {
			room.step();
		}
		assert!(room.receive(5));
	}

	#[test]
	fn words_after_a_very_short_pause_are_not_dropped_with_the_end_of_the_last_ones() {
		let mut room = Room::new();
		for id in 0..4 {
			room.receive(id);
		}
		room.step();
		room.handler.queues.get_mut(&ClientId(0)).unwrap().volume = 0.5;
		// The pause was so short that the next burst comes while the last words still play.
		room.end(4);
		for id in [6, 5, 7, 8] {
			assert!(room.receive(id));
		}
		while !room.heard.contains(&3) {
			assert!(room.step() > 0.0);
		}
		while room.ids().len() == 4 {
			room.step();
		}
		assert_eq!(room.handler.queues[&ClientId(0)].volume, 0.5, "still at the volume set");
		room.end(9);
		room.play_out();
		assert_eq!(room.heard, [0, 1, 2, 3, 5, 6, 7, 8]);
		assert_eq!(room.handler.take_stats(), VoiceStats { played: 8, ..Default::default() });
	}

	#[test]
	fn a_packet_that_does_not_decode_is_filled_in_and_harms_nothing() {
		// Frames of 2.5, 5, 10 and 20 ms whose sizes don't add up, and one that says it holds
		// none. Under 10 ms the next step used to reach past the end of the buffer.
		for broken in [
			vec![0xe3, 2, 1, 2, 3],
			vec![0xeb, 2, 1, 2, 3],
			vec![0xf3, 2, 1, 2, 3],
			vec![0xfb, 2, 1, 2, 3],
			vec![0xfb, 0],
		] {
			let mut room = Room::new();
			for id in 0..3 {
				assert!(room.receive(id));
			}
			for id in 3..40 {
				room.step();
				let loud = room.step();
				assert!(id < 5 || loud > 10.0, "{:?}: {} before {}", broken, loud, id);
				if id == 10 {
					let packet = raw_packet(id, CodecType::OpusVoice, &broken);
					let _ = room.handler.handle_packet(ClientId(0), packet);
				} else {
					assert!(room.receive(id));
				}
			}
			room.end(40);
			room.play_out();
			let stats = room.handler.take_stats();
			assert_eq!(stats.played, 39, "{broken:?}: {stats:?}");
			// Its turn was filled in, and no one is missing it.
			assert_eq!(stats.concealed + stats.recovered, 1, "{broken:?}: {stats:?}");
			assert_eq!((stats.late, stats.timed_out), (0, 0));
			// Someone sending nothing else goes away like anyone who sends nothing.
			for id in 100..160 {
				let packet = raw_packet(id, CodecType::OpusVoice, &broken);
				let _ = room.handler.handle_packet(ClientId(0), packet);
				room.step();
				room.step();
			}
			for _ in 0..60 {
				room.step();
			}
			assert!(room.handler.queues.is_empty(), "{:?}", broken);
		}
	}

	#[quickcheck_macros::quickcheck]
	fn broken_packets_among_good_ones(broken: Vec<Vec<u8>>) {
		let mut room = Room::new();
		for id in 0..3 {
			room.receive(id);
		}
		let mut id = 3;
		for data in broken {
			let packet = raw_packet(id, CodecType::OpusVoice, &data);
			let _ = room.handler.handle_packet(ClientId(0), packet);
			room.receive(id + 1);
			id += 2;
			for _ in 0..4 {
				room.step();
			}
		}
	}

	/// Someone who talks without a pause: a voice at 90 to 180 Hz in syllables, with a little
	/// noise and gaps of 60 ms between them, 20 s long and then again from the start.
	fn talking_on(codec: CodecType) -> Vec<Vec<u8>> {
		let encoder = voice_encoder();
		let mut phase = 0.0;
		let mut seed = 1u32;
		(0..1000)
			.map(|frame| {
				let mut samples = [0.0; USUAL_FRAME_SIZE];
				for (i, sample) in samples.iter_mut().enumerate() {
					let at = (frame * USUAL_FRAME_SIZE + i) as f32 / 48_000.0;
					phase += (135.0 + 45.0 * (at * 2.0).sin()) / 48_000.0;
					phase %= 1.0;
					seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
					let noise = (seed as f32 / u32::MAX as f32 - 0.5) * 0.002;
					let voice: f32 = (1..12)
						.map(|n| (phase * n as f32 * std::f32::consts::TAU).sin() / n as f32)
						.sum();
					let gap = codec == CodecType::OpusVoice && at % 0.35 > 0.29;
					*sample = if gap { noise } else { 0.1 * voice + noise };
				}
				let mut packet = [0; 1275];
				let len = encoder.encode_float(&samples, &mut packet[..]).unwrap();
				packet[..len].to_vec()
			})
			.collect()
	}

	/// What a stall of `stall` ms does to someone who talks on: every packet of that time comes
	/// at its end. Returns the usual queue in ms, how long it was right after, the seconds until
	/// it was within a frame of the usual one again, and what became of the packets.
	fn after_a_stall(packets: &[Vec<u8>], codec: CodecType, stall: usize) -> Recovery {
		let id = ClientId(0);
		let mut handler = AudioHandler::<ClientId>::new();
		let mut buf = vec![0.0; 960];
		let start = 10_000;
		let mut recovery =
			Recovery { usual: 0.0, after: 0.0, seconds: None, stats: Default::default() };
		let (mut held, mut sum) = (Vec::new(), 0);
		for step in 1..=9_000usize {
			let at = step * 10;
			if at % 20 == 0 {
				let number = at / 20;
				let data = &packets[number % packets.len()];
				held.push(raw_packet(number as u16, codec, data));
				if at < start || at >= start + stall {
					for packet in held.drain(..) {
						let _ = handler.handle_packet(id, packet);
					}
				}
			}
			handler.fill_buffer(&mut buf);
			sum += handler.queued_packets() * 20;
			if at == start - 500 {
				recovery.usual = sum as f32 / 50.0;
			}
			if at % 500 == 0 {
				let queued = sum as f32 / 50.0;
				sum = 0;
				if at > start + stall {
					recovery.after = recovery.after.max(queued);
					if recovery.seconds.is_none() && queued <= recovery.usual + 21.0 {
						recovery.seconds = Some((at - start - stall) as f32 / 1000.0);
					}
				}
			}
		}
		recovery.stats = handler.take_stats();
		recovery
	}

	#[derive(Debug)]
	struct Recovery {
		usual: f32,
		after: f32,
		seconds: Option<f32>,
		stats: VoiceStats,
	}

	#[test]
	fn someone_who_talks_on_catches_up_soon_after_a_stall() {
		let packets = talking_on(CodecType::OpusVoice);
		// Before, 100 ms took 12 s and 440 ms took 49. From 560 ms on, all but one of the held-up
		// packets were thrown away at once after five seconds.
		for (stall, limit) in
			[(100, 3.0), (200, 4.0), (300, 5.0), (440, 5.5), (560, 6.5), (700, 7.0), (900, 8.0)]
		{
			let recovery = after_a_stall(&packets, CodecType::OpusVoice, stall);
			println!("{} ms: {:?}", stall, recovery);
			assert!(recovery.usual <= 50.0, "{} ms: {:?}", stall, recovery);
			assert!(recovery.seconds.is_some_and(|s| s <= limit), "{} ms: {:?}", stall, recovery);
			// Everything said is played, only faster, and no gap comes of the hurry.
			assert_eq!(recovery.stats.dropped, 0, "{} ms: {:?}", stall, recovery);
			assert!(recovery.stats.played >= 4490, "{} ms: {:?}", stall, recovery);
			let stalled = (stall / 20) as u64;
			assert!(recovery.stats.concealed <= stalled + 1, "{} ms: {:?}", stall, recovery);
		}
		// More than a second is more than the queue holds.
		let recovery = after_a_stall(&packets, CodecType::OpusVoice, 1000);
		println!("1000 ms: {:?}", recovery);
		assert!(recovery.stats.dropped <= 2 && recovery.seconds.is_some_and(|s| s <= 8.0));
	}

	#[test]
	fn a_stall_that_ends_as_the_talker_is_given_up_loses_nothing() {
		let packets = talking_on(CodecType::OpusVoice);
		// Half a second of nothing is where they are taken away.
		for stall in (480..=560).step_by(10) {
			let recovery = after_a_stall(&packets, CodecType::OpusVoice, stall);
			assert!(recovery.stats.played >= 4490, "{} ms: {:?}", stall, recovery);
		}
	}

	#[test]
	fn someone_who_talks_on_over_a_calm_line_ends_up_with_the_shortest_queue() {
		let packets = talking_on(CodecType::OpusVoice);
		let id = ClientId(0);
		let mut handler = AudioHandler::<ClientId>::new();
		let mut buf = vec![0.0; 960];
		let (mut number, mut waiting) = (0, 0);
		// An utterance begins with a burst of four packets, which is a queue it doesn't need.
		for step in 0..2000usize {
			while number <= 3 + step / 2 {
				let data = &packets[number % packets.len()];
				let packet = raw_packet(number as u16, CodecType::OpusVoice, data);
				handler.handle_packet(id, packet).unwrap();
				number += 1;
			}
			handler.fill_buffer(&mut buf);
			if step >= 1900 {
				waiting = waiting.max(handler.queued_packets());
			}
		}
		// The next packet and the one after it, right before the next one is decoded.
		assert!(waiting <= 2, "{} packets", waiting);
		assert_eq!(handler.take_stats().concealed, 0);
	}

	#[test]
	fn music_catches_up_without_a_change_of_pitch() {
		let packets = talking_on(CodecType::OpusMusic);
		let recovery = after_a_stall(&packets, CodecType::OpusMusic, 200);
		println!("{recovery:?}");
		assert_eq!(recovery.stats.dropped, 0);
		// 1 % at a time: 180 ms take 18 s.
		assert!(recovery.seconds.is_some_and(|s| (14.0..22.0).contains(&s)), "{:?}", recovery);
	}

	#[test]
	fn a_line_that_keeps_stalling_gets_a_buffer_that_holds() {
		let packets = talking_on(CodecType::OpusVoice);
		let id = ClientId(0);
		// 100 ms without a packet every 4, 8 or 16 s, for a minute and a half.
		for every in [4_000, 8_000, 16_000] {
			let mut handler = AudioHandler::<ClientId>::new();
			let mut buf = vec![0.0; 960];
			let (mut held, mut concealed) = (Vec::new(), Vec::new());
			for step in 1..=9_600usize {
				let at = step * 10;
				if at % 20 == 0 {
					let number = at / 20;
					let data = &packets[number % packets.len()];
					held.push(raw_packet(number as u16, CodecType::OpusVoice, data));
					if at % every >= 100 {
						for packet in held.drain(..) {
							handler.handle_packet(id, packet).unwrap();
						}
					}
				}
				handler.fill_buffer(&mut buf);
				if at % every == every - 10 {
					concealed.push(handler.take_stats().concealed);
				}
			}
			println!("every {} ms: {:?}, {:?}", every, concealed, handler.queues[&id].line);
			// The first ones are heard; after that the buffer is long enough for most.
			let total = concealed.iter().sum::<u64>();
			assert!(total <= 12, "every {} ms: {:?}", every, concealed);
		}
	}
}
