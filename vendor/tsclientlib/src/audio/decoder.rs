//! The Opus decoder, called directly.
//!
//! audiopus keeps its decoder's pointer to itself and offers no way to set the complexity, and
//! that is what turns on the neural concealment in libopus 1.5 and newer.

use std::convert::TryFrom;
use std::ptr::{null, NonNull};
use std::sync::Once;

use audiopus::coder::Encoder;
use audiopus::{ffi, Application, Channels, Error, ErrorCode, SampleRate};

use super::{CHANNELS, CHANNEL_NUM, SAMPLE_RATE, USUAL_FRAME_SIZE};

/// From 5 on, missing packets are filled in by a neural network instead of by repeating the
/// last pitch period, which turns to a buzz after 20 ms. 6 and 7 would run every packet through
/// another network, for more time than decoding takes and no measurable gain.
const COMPLEXITY: i32 = 5;

pub(super) struct Decoder(NonNull<ffi::OpusDecoder>);

/// libopus keeps no state outside the decoder, so it may move between threads.
unsafe impl Send for Decoder {}

fn checked(code: i32) -> Result<usize, Error> {
	usize::try_from(code).map_err(|_| Error::Opus(ErrorCode::from(code)))
}

impl Decoder {
	pub(super) fn new() -> Result<Self, Error> {
		let mut code = 0;
		// Safety: `code` outlives the call; the result is checked for null.
		let decoder =
			unsafe { ffi::opus_decoder_create(SAMPLE_RATE as i32, CHANNELS as i32, &mut code) };
		let decoder =
			Self(NonNull::new(decoder).ok_or_else(|| Error::Opus(ErrorCode::from(code)))?);
		// An older libopus doesn't know this for a decoder and one built without the network has
		// nothing to turn on; both then conceal as they always did.
		// Safety: the pointer is a live decoder, and this request takes one int.
		unsafe {
			ffi::opus_decoder_ctl(
				decoder.0.as_ptr(),
				ffi::OPUS_SET_COMPLEXITY_REQUEST,
				COMPLEXITY as std::os::raw::c_int,
			);
		}
		Ok(decoder)
	}

	/// Decodes `packet` into `output`, interleaved, and returns the samples of each channel.
	/// Without a packet, or with `fec` for the one before `packet`, it fills in what is missing,
	/// as much as `output` holds.
	pub(super) fn decode(
		&mut self,
		packet: Option<&[u8]>,
		output: &mut [f32],
		fec: bool,
	) -> Result<usize, Error> {
		let too_long = |_| Error::Opus(ErrorCode::BadArgument);
		let samples = i32::try_from(output.len() / CHANNEL_NUM).map_err(too_long)?;
		let length = i32::try_from(packet.map_or(0, <[u8]>::len)).map_err(too_long)?;
		// Safety: the pointer is a live decoder, and both lengths describe their buffers. An
		// absent packet is a null pointer, which libopus takes for a lost one.
		checked(unsafe {
			ffi::opus_decode_float(
				self.0.as_ptr(),
				packet.map_or(null(), <[u8]>::as_ptr),
				length,
				output.as_mut_ptr(),
				samples,
				fec as i32,
			)
		})
	}
}

impl Drop for Decoder {
	fn drop(&mut self) {
		// Safety: created by `opus_decoder_create` and dropped once.
		unsafe { ffi::opus_decoder_destroy(self.0.as_ptr()) }
	}
}

/// Fills in one packet on a thread of its own, once per process. The network's weights are read
/// from the program file the first time they are used, which can take longer than the 10 ms the
/// audio thread has for everything.
pub(super) fn warm_up() {
	static DONE: Once = Once::new();
	DONE.call_once(|| {
		// Without the thread the first missing packet is slow, nothing worse.
		let _ = std::thread::Builder::new().name("opus-warm-up".into()).spawn(|| {
			let _ = conceal_once();
		});
	});
}

/// A few packets of a tone, then a missing one.
fn conceal_once() -> Result<(), Error> {
	let encoder = Encoder::new(SampleRate::Hz48000, Channels::Mono, Application::Voip)?;
	let mut decoder = Decoder::new()?;
	let mut packet = [0; 1275];
	let mut output = [0.0; USUAL_FRAME_SIZE * CHANNEL_NUM];
	for frame in 0..5 {
		let mut tone = [0.0; USUAL_FRAME_SIZE];
		for (i, sample) in tone.iter_mut().enumerate() {
			let at = (frame * USUAL_FRAME_SIZE + i) as f32 / 48_000.0;
			*sample = 0.2 * (at * 200.0 * std::f32::consts::TAU).sin();
		}
		let length = encoder.encode_float(&tone, &mut packet[..])?;
		decoder.decode(Some(&packet[..length]), &mut output, false)?;
	}
	decoder.decode(None, &mut output, false).map(|_| ())
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn fills_in_missing_packets_and_survives_broken_ones() {
		conceal_once().unwrap();
		let mut decoder = Decoder::new().unwrap();
		let mut output = [1.0; USUAL_FRAME_SIZE * CHANNEL_NUM];
		// Nothing was decoded yet, so there is nothing to go by but silence.
		assert_eq!(decoder.decode(None, &mut output, false).unwrap(), USUAL_FRAME_SIZE);
		assert!(output.iter().all(|sample| *sample == 0.0));
		// 2.5 ms frames whose sizes don't add up.
		assert!(decoder.decode(Some(&[0xe3, 2, 1, 2, 3]), &mut output, false).is_err());
		assert_eq!(decoder.decode(None, &mut output, false).unwrap(), USUAL_FRAME_SIZE);
	}
}
