//! Your voice on its way out: encoded, or marked as silence, and stronger where packets are lost.

use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use audiopus::coder::{Encoder, GenericCtl};
use audiopus::{Application, Bitrate, Channels, SampleRate};
use tsproto_packets::packets::CodecType;

use super::FRAME;

/// What the microphone has for everyone who hears you.
#[derive(Debug, Clone, PartialEq)]
pub enum Spoken {
    /// 20 ms of your voice.
    Frame(Box<[f32; FRAME]>),
    /// You stopped: muted, let go of the key, or paused.
    End,
}

/// Your voice on its way to one server. Each has its own, since their channels differ in codec
/// and quality, their connections in what gets lost, and you may be muted on one of them in the
/// middle of a sentence.
pub struct VoiceEncoder {
    pub(super) encoder: Encoder,
    pub codec: CodecType,
    /// The channel's voice quality, 0 to 10.
    quality: usize,
    recovery: Recovery,
    /// Whether the encoder is set to send recovery data.
    pub recovering: bool,
    /// In the middle of an utterance.
    talking: bool,
}

impl VoiceEncoder {
    pub fn new() -> Result<Self> {
        let mut encoder = Encoder::new(SampleRate::Hz48000, Channels::Mono, Application::Voip)?;
        encoder.set_bitrate(Bitrate::BitsPerSecond(32_768))?;
        Ok(Self {
            encoder,
            codec: CodecType::OpusVoice,
            quality: 7,
            recovery: Recovery::default(),
            recovering: false,
            talking: false,
        })
    }

    /// Takes the codec and quality of the channel you are in there. True when that ended what
    /// was being said, which goes on as a new utterance.
    pub fn set_codec(&mut self, codec: CodecType, quality: u8) -> Result<bool> {
        let quality = quality.min(10) as usize;
        let bitrate = match codec {
            CodecType::OpusVoice => [
                4096, 8192, 12288, 16384, 20480, 24576, 28672, 32768, 36864, 40960, 45056,
            ][quality],
            CodecType::OpusMusic => [
                7200, 14400, 21600, 28800, 36000, 43200, 50400, 57600, 64800, 72000, 79200,
            ][quality],
            _ => bail!(
                "This prototype supports Opus channels only. Select an Opus Voice or Opus Music channel."
            ),
        };
        let application = if codec == CodecType::OpusMusic {
            Application::Audio
        } else {
            Application::Voip
        };
        let mut ended = false;
        if self.encoder.application()? != application {
            // Opus takes another application only before its first frame.
            ended = self.end();
            self.encoder.reset_state()?;
            self.encoder.set_application(application)?;
        }
        self.encoder.set_bitrate(Bitrate::BitsPerSecond(bitrate))?;
        self.codec = codec;
        self.quality = quality;
        self.set_recovery()?;
        Ok(ended)
    }

    /// Takes how much of your voice the server says it is losing, in percent, when it says so.
    pub fn set_loss(&mut self, percent: Option<f32>, now: Instant) -> Result<()> {
        self.recovery.update(percent, now);
        self.set_recovery()
    }

    /// Turns the encoder's recovery data on or off, where the codec carries it at all.
    fn set_recovery(&mut self) -> Result<()> {
        let wanted = self.recovery.on
            && self.codec == CodecType::OpusVoice
            && self.quality >= Recovery::QUALITY;
        if wanted != std::mem::replace(&mut self.recovering, wanted) {
            self.encoder.set_inband_fec(wanted)?;
            self.encoder
                .set_packet_loss_perc(if wanted { Recovery::EXPECTED } else { 0 })?;
        }
        Ok(())
    }

    /// 20 ms of your voice as a packet. The first of an utterance starts the encoder afresh, as
    /// the listeners' decoders do.
    pub fn encode(&mut self, frame: &[f32; FRAME]) -> Result<Vec<u8>> {
        if !std::mem::replace(&mut self.talking, true) {
            self.encoder.reset_state()?;
        }
        let mut encoded = [0; 1275];
        let count = self.encoder.encode_float(frame, &mut encoded)?;
        Ok(encoded[..count].to_vec())
    }

    /// Ends the utterance. True when one was under way, whose listeners are to be told.
    pub fn end(&mut self) -> bool {
        std::mem::take(&mut self.talking)
    }
}

/// Whether your voice carries recovery data: with each packet a rougher copy of the one before,
/// which a listener plays when that one was lost. It takes its share of the same bitrate, so it
/// is on only while the server reports packets of yours missing.
#[derive(Debug, Default)]
struct Recovery {
    on: bool,
    /// Since when the loss has been back under `LOSS`.
    clean_since: Option<Instant>,
}

impl Recovery {
    /// The outgoing loss that turns it on, in percent.
    const LOSS: f32 = 1.0;
    const CLEAN: Duration = Duration::from_secs(60);
    /// The loss Opus is told to expect, in percent. With less it leaves the copies out at most
    /// of the bitrates TeamSpeak's qualities stand for.
    const EXPECTED: u8 = 10;
    /// Below this quality Opus has no room for the copies, or dulls the voice to make some.
    const QUALITY: usize = 6;

    fn update(&mut self, loss: Option<f32>, now: Instant) {
        // Nothing reported changes nothing.
        let Some(loss) = loss else { return };
        if loss > Self::LOSS {
            self.on = true;
            self.clean_since = None;
        } else if self.on {
            let since = *self.clean_since.get_or_insert(now);
            if now.saturating_duration_since(since) >= Self::CLEAN {
                *self = Self::default();
            }
        }
    }
}
