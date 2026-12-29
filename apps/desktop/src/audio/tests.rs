use super::*;
use audiopus::coder::Decoder;
use audiopus::coder::Encoder;
use audiopus::{Application, Channels, SampleRate};
use cpal::Sample;
use tsclientlib::{ClientId, audio::AudioHandler};
use tsproto_packets::packets::CodecType;
use tsproto_packets::packets::{AudioData, InAudioBuf};

use super::playback::{Downmix, Flow, Join, record_playback, write_playback};
use super::watchdog::{Watchdog, is_route_change};
use crate::audio_processing::sample_time;

/// Two seconds of 10 ms worker ticks against device callbacks of `frames`; the callbacks
/// that found too little audio queued.
fn starved_callbacks(target: usize, frames: usize) -> usize {
    let mut engine =
        AudioEngine::without_devices(crate::transmission::Settings::default()).unwrap();
    engine.output_target = target;
    let mut starved = 0;
    let mut next_callback = 0;
    for tick in 0..200 {
        engine.tick(false, |_| {}).unwrap();
        let elapsed = (tick + 1) * RATE / 100;
        while next_callback + frames <= elapsed {
            if (0..frames)
                .filter(|_| engine.playback.pop().is_some())
                .count()
                < frames
            {
                starved += 1;
            }
            next_callback += frames;
        }
    }
    starved
}

#[test]
fn the_ios_playback_queue_covers_a_phone_sized_callback() {
    assert!(starved_callbacks(playback_target(48_000, false), 1024) > 0);
    assert_eq!(starved_callbacks(playback_target(48_000, true), 1024), 0);
    assert_eq!(starved_callbacks(playback_target(48_000, true), 2048), 0);
}

#[test]
fn streams_that_stop_without_an_error_are_noticed() {
    let start = Instant::now();
    let at = |ms: u64| start + Duration::from_millis(ms);
    // Counts carry on from the streams before these.
    let mut dog = Watchdog::new([40, 90], start);
    assert!(!dog.stalled([41, 91], at(1900)));
    assert!(!dog.stalled([41, 92], at(3800)));
    assert!(dog.stalled([41, 93], at(3900)), "the microphone stopped");
    assert!(!dog.stalled([42, 94], at(4000)));
    assert!(dog.stalled([60, 94], at(6000)), "playback stopped");

    // A microphone that never ran isn't a reason to keep opening the devices.
    let mut dog = Watchdog::new([0, 0], start);
    assert!(!dog.stalled([0, 1], at(1000)));
    assert!(!dog.stalled([0, 2], at(2900)));
    assert!(dog.stalled([0, 2], at(4900)));
}

#[test]
fn only_route_changes_survive_on_ios() {
    assert!(is_route_change(
        cpal::ErrorKind::DeviceChanged,
        "Audio route changed"
    ));
    assert!(is_route_change(
        cpal::ErrorKind::StreamInvalidated,
        "Audio route changed"
    ));
    assert!(!is_route_change(
        cpal::ErrorKind::StreamInvalidated,
        "Audio media services were reset"
    ));
    assert!(!is_route_change(
        cpal::ErrorKind::DeviceNotAvailable,
        "No suitable audio route"
    ));
}

#[test]
fn playback_matches_the_original_ramp_and_channel_conversion() {
    for channels in [1, 2, 6] {
        for (initial, target) in [(0.0_f32, 1.0_f32), (1.0, 0.0), (0.37, 0.37)] {
            let queue = ArrayQueue::new(700);
            let mut expected = vec![0_i16; 800 * channels];
            let mut old_gain = initial;
            // Past the end of the queue the last sample dies away.
            let decay = Flow::new(48_000).decay;
            let mut last = [0.0_f32; 2];
            for (index, frame) in expected.chunks_exact_mut(channels).enumerate() {
                old_gain += (target - old_gain).clamp(-1.0_f32 / 240.0, 1.0 / 240.0);
                if index < 700 {
                    last = [index as f32 / 1000.0, -(index as f32) / 2000.0];
                    queue.push(last).unwrap();
                } else {
                    last = last.map(|value| {
                        let value = value * decay;
                        if value.abs() < 1e-5 { 0.0 } else { value }
                    });
                }
                let [left, right] = last;
                frame[0] = i16::from_sample(if channels == 1 {
                    (left + right) * 0.5 * old_gain
                } else {
                    left * old_gain
                });
                if channels > 1 {
                    frame[1] = i16::from_sample(right * old_gain);
                }
            }
            let mut actual = vec![123_i16; expected.len()];
            let mut gain = initial;
            let mut flow = Flow::new(48_000);
            for chunk in actual.chunks_mut(channels * 137) {
                write_playback(
                    chunk,
                    channels,
                    &queue,
                    &mut flow,
                    &mut gain,
                    target,
                    1.0 / 240.0,
                );
            }
            assert_eq!(actual, expected);
            assert_eq!(gain, old_gain);
            assert!(queue.is_empty());
        }
    }
}

#[test]
fn the_soft_limit_leaves_normal_levels_alone_and_keeps_peaks_inside_full_scale() {
    for sample in [0.0, 0.3, -0.8, 0.8] {
        assert_eq!(soft_limit(sample), sample);
    }
    let mut last = 0.8;
    for tenths in 9..40 {
        let limited = soft_limit(tenths as f32 / 10.0);
        assert!(limited >= last && limited <= 1.0, "{tenths}: {limited}");
        assert_eq!(soft_limit(-(tenths as f32) / 10.0), -limited);
        last = limited;
    }
}

#[test]
fn mute_and_deafen_cues_are_short_quiet_and_all_different() {
    let cues = [
        Cue::MicOff,
        Cue::MicOn,
        Cue::SoundOff,
        Cue::SoundOn,
        Cue::Joined,
        Cue::Moved,
        Cue::ViewerJoined,
        Cue::ViewerLeft,
        Cue::StreamOn,
        Cue::StreamOff,
        Cue::StillMuted,
    ]
    .map(cue_samples);
    for cue in &cues {
        assert!(cue.len() < RATE * 3 / 10, "brief enough to repeat quickly");
        assert!(cue.iter().all(|sample| sample.abs() <= 0.2));
        assert!(cue.iter().any(|sample| sample.abs() > 0.08));
    }
    for (index, cue) in cues.iter().enumerate() {
        assert!(cues[index + 1..].iter().all(|other| other != cue));
    }
}

#[test]
fn the_poke_chime_is_short_quiet_and_fades_out() {
    let chime = cue_samples(Cue::Poke);
    assert_eq!(chime.len(), RATE * 7 / 20);
    assert!(chime.iter().all(|sample| sample.abs() <= 0.28));
    assert!(chime.iter().any(|sample| sample.abs() > 0.1));
    assert!(
        chime[chime.len() - 10..]
            .iter()
            .all(|sample| sample.abs() < 0.06)
    );
}

fn chime(id: u16, level: f32, length: usize) -> Chime {
    Chime {
        id,
        urgent: false,
        samples: vec![level; length],
    }
}

fn heard(chimes: &mut Chimes) -> Vec<f32> {
    std::iter::from_fn(|| chimes.next()).collect()
}

#[test]
fn sounds_play_over_each_other() {
    let mut chimes = Chimes::default();
    chimes.add(chime(1, 0.25, 3));
    chimes.add(chime(2, 0.5, 2));
    assert_eq!(chimes.next(), Some(0.75), "both at once");
    chimes.add(chime(3, 1.0, 1));
    assert_eq!(heard(&mut chimes), [1.75, 0.25]);
    assert!(!chimes.sounding());
    chimes.add(chime(1, 0.1, 0));
    assert!(!chimes.sounding(), "nothing to play");
}

#[test]
fn a_burst_of_the_same_news_is_heard_once() {
    // Five people arriving at once are one sound, no louder than for one of them, and so
    // are two a moment apart.
    let mut chimes = Chimes::default();
    for _ in 0..5 {
        chimes.add(chime(7, 0.5, RATE * 2));
    }
    assert_eq!(chimes.next(), Some(0.5));
    for _ in 0..RATE / 2 {
        chimes.next();
    }
    chimes.add(chime(7, 0.5, RATE * 2));
    assert_eq!(chimes.playing.len(), 1, "still the same news");
    // Later than that it is someone else, heard once more however many follow.
    for _ in 0..RATE {
        chimes.next();
    }
    chimes.add(chime(7, 0.5, RATE * 2));
    chimes.add(chime(7, 0.5, RATE * 2));
    assert_eq!(chimes.playing.len(), 2);

    // Many different ones stay within bounds.
    let mut chimes = Chimes::default();
    for id in 1..=10 {
        chimes.add(chime(id, 0.1, 2));
    }
    assert_eq!(chimes.playing.len(), Chimes::AT_ONCE);
}

#[test]
fn what_you_do_over_and_over_does_not_pile_up() {
    let urgent = |id, level: f32| Chime {
        id,
        urgent: true,
        samples: vec![level; Chimes::FADE * 3],
    };
    let mut chimes = Chimes::default();
    for id in 1..=Chimes::AT_ONCE as u16 {
        chimes.add(chime(id, 0.0, 2));
    }
    chimes.add(urgent(8, 0.5));
    assert_eq!(chimes.next(), Some(0.5), "heard however much is going on");
    chimes.next();
    chimes.add(urgent(9, 0.25));
    let played = heard(&mut chimes);
    assert_eq!(played.len(), Chimes::FADE * 3, "only the last one is left");
    assert_eq!(played[0], 0.75, "carries on from where the old sound was");
    assert!(
        played[..Chimes::FADE]
            .windows(2)
            .all(|pair| pair[1] < pair[0]),
        "which fades out under the new one"
    );
    assert_eq!(played[Chimes::FADE..], [0.25; Chimes::FADE * 2]);
    // Without a moment between them either.
    for id in [8, 9, 8, 9] {
        chimes.add(urgent(id, 0.1));
    }
    assert_eq!(heard(&mut chimes).len(), Chimes::FADE * 3);
    // What happens on the server plays on beside it.
    chimes.add(chime(1, 0.25, RATE));
    chimes.add(urgent(8, 0.5));
    assert_eq!(chimes.next(), Some(0.75));
    assert_eq!(heard(&mut chimes).len(), RATE - 1);
}

#[test]
fn a_muted_microphone_is_still_processed_but_nothing_is_sent_or_metered() -> Result<()> {
    let mut engine = AudioEngine::without_devices(crate::transmission::Settings::default())?;
    engine.levels.on = true;
    let speak = |engine: &mut AudioEngine| {
        for i in 0..FRAME * 2 {
            let at = i as f32 / RATE as f32;
            engine.push_mic((at * 440.0 * std::f32::consts::TAU).sin() * 0.3);
        }
    };
    // Muted from the start: the samples are taken off the device queue and processed.
    speak(&mut engine);
    assert!(engine.tick(false, |_| {})?.is_empty());
    assert!(engine.capture.samples.is_empty());
    assert!(engine.pcm.samples.is_empty());
    assert_eq!(engine.level(), 0.0);
    assert!(!engine.transmitting());
    assert_eq!(engine.levels.mic.captured.samples(), 0);
    // Unmuted, the same audio is sent and measured.
    engine.set_capture(true)?;
    speak(&mut engine);
    let spoken = engine.tick(false, |_| {})?;
    assert!(spoken.iter().any(is_voice));
    assert!(engine.levels.mic.captured.samples() > 0);
    assert!(engine.levels.sent_frames > 0);
    // Muting again ends the utterance and stops sending at once.
    engine.set_capture(false)?;
    speak(&mut engine);
    let spoken = engine.tick(false, |_| {})?;
    assert!(!spoken.iter().any(is_voice));
    assert!(engine.capture.samples.is_empty());
    Ok(())
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
#[test]
fn microphone_audio_without_timing_keeps_echo_cancellation_running() -> Result<()> {
    let mut engine = AudioEngine::without_devices(crate::transmission::Settings::default())?;
    engine.processor = Processor::new(audio_processing::Settings {
        echo_cancellation: true,
        ..audio_processing::Settings::default()
    })?;
    // Muted from the start and then sending: neither stops on samples with no timestamp.
    for sending in [false, true] {
        engine.set_capture(sending)?;
        for _ in 0..FRAME * 3 {
            engine.push_mic(0.1);
        }
        engine.tick(false, |_| {})?;
        assert!(engine.capture.samples.is_empty());
    }
    Ok(())
}

fn is_voice(spoken: &Spoken) -> bool {
    matches!(spoken, Spoken::Frame(_))
}

/// 100 ms of a tone into the microphone, and what comes out for the servers.
fn hum(engine: &mut AudioEngine) -> Result<Vec<Spoken>> {
    for i in 0..FRAME * 5 {
        let at = i as f32 / RATE as f32;
        engine.push_mic((at * 440.0 * std::f32::consts::TAU).sin() * 0.3);
    }
    engine.tick(false, |_| {})
}

#[test]
fn the_codec_changes_between_voice_and_music_while_you_speak() -> Result<()> {
    let frame = [0.1; FRAME];
    let mut voice = VoiceEncoder::new()?;
    assert!(!voice.set_codec(CodecType::OpusVoice, 7)?);
    assert!(!voice.end(), "nothing was said yet");
    for codec in [CodecType::OpusMusic, CodecType::OpusVoice] {
        assert!(!voice.encode(&frame)?.is_empty());
        // What was being said ends, and goes on as a new utterance.
        assert!(voice.set_codec(codec, 7)?);
        assert_eq!(voice.codec, codec);
        assert!(!voice.end());
        assert!(!voice.encode(&frame)?.is_empty());
    }
    // Another quality of the same codec interrupts nothing.
    assert!(!voice.set_codec(CodecType::OpusVoice, 10)?);
    assert!(voice.end());
    Ok(())
}

#[test]
fn recovery_data_goes_out_only_while_your_packets_get_lost() -> Result<()> {
    let start = Instant::now();
    let at = |seconds| start + Duration::from_secs(seconds);
    let mut voice = VoiceEncoder::new()?;
    voice.set_codec(CodecType::OpusVoice, 7)?;
    let sent = |voice: &VoiceEncoder| {
        let expected = voice.encoder.packet_loss_perc().unwrap();
        assert_eq!(voice.encoder.inband_fec().unwrap(), expected > 0);
        expected
    };
    for loss in [None, Some(0.0), Some(1.0)] {
        voice.set_loss(loss, at(0))?;
        assert_eq!(sent(&voice), 0);
    }
    voice.set_loss(Some(3.0), at(1))?;
    assert_eq!(sent(&voice), 10);
    // The figure going missing changes nothing, a clean minute does, and loss in between
    // starts that minute over.
    voice.set_loss(None, at(100))?;
    voice.set_loss(Some(0.0), at(101))?;
    voice.set_loss(Some(0.0), at(160))?;
    assert_eq!(sent(&voice), 10);
    voice.set_loss(Some(2.0), at(160))?;
    voice.set_loss(Some(0.0), at(161))?;
    voice.set_loss(Some(0.0), at(220))?;
    assert_eq!(sent(&voice), 10);
    // It would switch music to speech coding, and dull a low quality.
    voice.set_codec(CodecType::OpusMusic, 7)?;
    assert_eq!(sent(&voice), 0);
    voice.set_codec(CodecType::OpusVoice, 5)?;
    assert_eq!(sent(&voice), 0);
    voice.set_codec(CodecType::OpusVoice, 6)?;
    assert_eq!(sent(&voice), 10);
    voice.set_loss(Some(0.0), at(221))?;
    assert_eq!(sent(&voice), 0);
    Ok(())
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
#[test]
fn a_lost_buffer_does_not_end_what_you_are_saying() -> Result<()> {
    for echo_cancellation in [false, true] {
        let mut engine = AudioEngine::without_devices(crate::transmission::Settings::default())?;
        engine.processor = Processor::new(audio_processing::Settings {
            echo_cancellation,
            automatic_gain: true,
            ..audio_processing::Settings::default()
        })?;
        engine.reference = echo_cancellation
            .then(|| Reference::new(RATE as u32))
            .transpose()?;
        engine.set_capture(true)?;
        for at in [None, Some(Instant::now())] {
            // With a time, echo cancellation is running; without, it still waits for that.
            if let Some(reference) = engine.reference.as_ref().filter(|_| at.is_some()) {
                for _ in 0..RATE / 10 {
                    let _ = reference.samples.push(Timed {
                        value: [0.1; 2],
                        at,
                    });
                }
            }
            hum(&mut engine)?;
        }
        for (cause, ends) in [
            (Discontinuity::MIC_GLITCH, false),
            (Discontinuity::PLAYBACK_GLITCH, false),
            (Discontinuity::ECHO_PILED_UP, false),
            (Discontinuity::PILED_UP, true),
        ] {
            assert!(hum(&mut engine)?.iter().any(is_voice));
            engine.capture.discontinuity.set(cause);
            let spoken = hum(&mut engine)?;
            assert_eq!(
                spoken.contains(&Spoken::End),
                ends,
                "echo {echo_cancellation}, cause {cause}"
            );
            // What was queued is only dropped when it had piled up.
            assert_eq!(spoken.len() >= 5, !ends, "{}", spoken.len());
        }
    }
    Ok(())
}

#[test]
fn a_hole_in_the_microphone_audio_does_not_click() {
    const CUT: usize = 1021;
    let tone = |i: usize| (i as f32 / 48.0 * std::f32::consts::TAU).sin() * 0.5;
    let mut join = Join::new(48_000);
    // Half a turn is missing where the tone is at its peak.
    let joined: Vec<f32> = (0..CUT)
        .chain(CUT + 24..3000)
        .scan(0, |before, i| {
            let cut = i > *before + 1;
            *before = i;
            Some(join.next(tone(i), cut))
        })
        .collect();
    let steepest = |samples: &[f32]| {
        samples
            .windows(2)
            .map(|pair| (pair[1] - pair[0]).abs())
            .fold(0.0, f32::max)
    };
    assert!(
        (tone(CUT + 24) - tone(CUT - 1)).abs() > 0.9,
        "a jump without it"
    );
    assert!(steepest(&joined) < 0.1, "{}", steepest(&joined));
    // Untouched before, and again 5 ms after.
    assert_eq!(joined[..CUT], (0..CUT).map(tone).collect::<Vec<_>>());
    assert!((joined[CUT + 240] - tone(CUT + 24 + 240)).abs() < 2e-3);
    join.next(f32::NAN, false);
    join.next(0.5, true);
    assert_eq!(join.next(0.25, false), 0.25);
}

/// Plays two channels, each a steady level in dBFS, to a downmix in buffers of 10 ms and
/// returns how loud the last one of `seconds` came out.
fn mixed(downmix: &mut Downmix, seconds: f32, levels: [f32; 2]) -> f32 {
    let [left, right] = levels.map(|db| 10.0_f32.powf(db / 20.0));
    let mut last = 0.0;
    for _ in 0..(seconds * 100.0) as usize {
        for _ in 0..480 {
            last = downmix.mix([left, right].into_iter());
        }
        downmix.weigh(480);
    }
    20.0 * last.log10()
}

#[test]
fn a_microphone_on_one_input_of_two_is_sent_at_its_own_level() {
    let near = |a: f32, b: f32| assert!((a - b).abs() < 0.2, "{a} dB, not {b}");
    let mut downmix = Downmix::new(2, 48_000);
    // Before anyone speaks both count, as far as anyone can tell.
    near(mixed(&mut downmix, 5.0, [-70.0, -200.0]), -76.0);
    near(mixed(&mut downmix, 0.5, [-20.0, -60.0]), -25.9);
    // After a second of speech the other input is out, and it stays out in a pause, where
    // its hum is the louder of the two.
    near(mixed(&mut downmix, 1.0, [-20.0, -60.0]), -20.0);
    near(mixed(&mut downmix, 5.0, [-80.0, -60.0]), -80.0);
    near(mixed(&mut downmix, 0.1, [-20.0, -60.0]), -20.0);
    // Someone on the second input counts again.
    near(mixed(&mut downmix, 1.0, [-20.0, -20.0]), -20.0);
    near(mixed(&mut downmix, 1.0, [-20.0, -30.0]), -23.6);

    // A stereo microphone stays as it was, one voice nearer to one side.
    let mut downmix = Downmix::new(2, 48_000);
    near(mixed(&mut downmix, 3.0, [-20.0, -32.0]), -24.1);
    // And the share moves without a step.
    let mut downmix = Downmix::new(2, 48_000);
    let mut before = 0.05;
    for _ in 0..200 {
        for _ in 0..480 {
            let now = downmix.mix([0.1, 0.0].into_iter());
            assert!((now - before).abs() < 1e-4);
            before = now;
        }
        downmix.weigh(480);
    }
    assert!((before - 0.1).abs() < 1e-4);
    // One channel is just that.
    let mut single = Downmix::new(1, 48_000);
    assert_eq!(single.mix([0.3].into_iter()), 0.3);
    single.weigh(1);
    assert_eq!(single.mix([0.3].into_iter()), 0.3);
}

#[test]
fn capture_generations_reject_inflight_audio_after_a_reset() {
    let capture = Capture {
        samples: ArrayQueue::new(8),
        generation: AtomicU64::new(0),
        level: AtomicU32::new(0),
        sending: AtomicBool::new(false),
        discontinuity: Arc::default(),
    };
    capture.clear(true);
    let before_mute = capture.generation.load(Ordering::Acquire);
    capture.clear(false);
    capture
        .samples
        .push((
            before_mute,
            Timed {
                value: 0.9,
                at: None,
            },
        ))
        .ok()
        .unwrap();
    assert!(capture.pop().is_none());
    capture.clear(true);
    capture
        .samples
        .push((
            before_mute,
            Timed {
                value: 0.8,
                at: None,
            },
        ))
        .ok()
        .unwrap();
    let current = capture.generation.load(Ordering::Acquire);
    capture
        .samples
        .push((
            current,
            Timed {
                value: 0.2,
                at: None,
            },
        ))
        .ok()
        .unwrap();
    assert_eq!(capture.pop().unwrap().value, 0.2);
    assert!(capture.pop().is_none());
}

#[test]
fn echo_reference_matches_quantized_output_after_volume_layout_and_underflow() {
    let now = Instant::now();
    for channels in [1, 2, 6] {
        let playback = ArrayQueue::new(3);
        playback.push([0.8, -0.2]).unwrap();
        playback.push([0.4, 0.6]).unwrap();
        let mut submitted = vec![0_i16; channels * 3];
        write_playback(
            &mut submitted,
            channels,
            &playback,
            &mut Flow::new(48_000),
            &mut 0.0,
            0.5,
            0.25,
        );
        let reference = ArrayQueue::new(3);
        let dropped = Discontinuity::default();
        record_playback(&submitted, channels, 48000, Some(now), &reference, &dropped);
        for (index, actual) in submitted.chunks_exact(channels).enumerate() {
            let sample = reference.pop().unwrap();
            let left = f32::from_sample(actual[0]);
            let right = if channels == 1 {
                left
            } else {
                f32::from_sample(actual[1])
            };
            assert_eq!(sample.value, [left, right]);
            assert_eq!(sample.at, sample_time(Some(now), index, 48000));
        }
        assert_eq!(dropped.take(), 0);
        let small = ArrayQueue::new(1);
        record_playback(&submitted, channels, 48000, Some(now), &small, &dropped);
        assert_eq!(
            dropped.take(),
            Discontinuity::ECHO_PILED_UP,
            "Overflow must request a DSP reset"
        );
    }
}

#[test]
fn resampled_timestamps_include_filter_delay_and_variable_frame_counts() -> Result<()> {
    let start = Instant::now();
    for rate in [44100, 48000, 96000] {
        let mut converter = RateConverter::new(rate, 48000, 1, rate as usize / 100)?;
        let mut clock = ResampleClock::default();
        let mut produced = 0;
        for block in 0..100 {
            let delay = converter.output_delay();
            let (_, count) = converter.process()?;
            let first = start + Duration::from_millis(block * 10);
            let at = clock
                .advance(Some(first), rate as usize / 100, count, rate, delay)
                .unwrap();
            let expected = sample_time(Some(start), produced, 48000).unwrap()
                - Duration::from_secs_f64(delay as f64 / 48000.0);
            assert!(at.max(expected).duration_since(at.min(expected)) <= Duration::from_nanos(1));
            produced += count;
        }
    }
    Ok(())
}

#[test]
fn microphone_gaps_are_logged_by_cause_at_most_once_a_second() -> Result<()> {
    let mut engine = AudioEngine::without_devices(crate::transmission::Settings::default())?;
    // A gap a device callback reports is taken by the next tick.
    engine.capture.discontinuity.set(Discontinuity::MIC_GLITCH);
    engine.tick(false, |_| {})?;
    assert_eq!(engine.capture.discontinuity.take(), 0);
    assert_eq!(
        engine.gaps,
        Gaps::default(),
        "the first one is logged at once"
    );

    let start = Instant::now() + Duration::from_secs(2);
    let both = Discontinuity::PILED_UP | Discontinuity::ECHO_PILED_UP;
    engine.gaps.count(both, Duration::from_millis(300));
    assert_eq!(
        engine.gaps_due(start),
        Some(Gaps {
            times: 1,
            piled_up: 1,
            echo_piled_up: 1,
            away: Duration::from_millis(300),
            ..Gaps::default()
        })
    );
    engine
        .gaps
        .count(Discontinuity::PLAYBACK_GLITCH, Duration::from_millis(10));
    let glitches = Discontinuity::MIC_GLITCH | Discontinuity::PLAYBACK_GLITCH;
    engine.gaps.count(glitches, Duration::from_millis(12));
    assert_eq!(engine.gaps_due(start + Duration::from_millis(500)), None);
    assert_eq!(
        engine.gaps_due(start + Duration::from_secs(1)),
        Some(Gaps {
            times: 2,
            mic_glitches: 1,
            playback_glitches: 2,
            away: Duration::from_millis(12),
            ..Gaps::default()
        }),
        "held ones follow a second after the last line, without waiting for another gap"
    );
    assert_eq!(engine.gaps_due(start + Duration::from_secs(5)), None);
    Ok(())
}

#[test]
fn buffer_glitches_do_not_end_audio_or_crowd_out_device_failures() {
    let errors = ArrayQueue::new(4);
    for _ in 0..100 {
        report_stream_error(cpal::ErrorKind::Xrun.into(), &errors);
    }
    assert!(
        errors.is_empty(),
        "Buffer glitches must not fail the next audio tick"
    );

    for kind in [
        cpal::ErrorKind::DeviceNotAvailable,
        cpal::ErrorKind::StreamInvalidated,
        cpal::ErrorKind::PermissionDenied,
        cpal::ErrorKind::BackendError,
    ] {
        let error = cpal::Error::new(kind);
        report_stream_error(error.clone(), &errors);
        report_stream_error(cpal::ErrorKind::Xrun.into(), &errors);
        assert_eq!(errors.pop(), Some(error.to_string()));
        assert!(errors.is_empty());
    }
}

#[test]
fn playback_volume_scales_channels_and_zero_volume_drains_to_silence() {
    let volume = PlaybackVolume::default();
    assert_eq!(volume.percent(), 100);
    volume.set_percent(200);
    assert_eq!(volume.percent(), 100);
    for (percent, expected) in [(100, [0.8, -0.4]), (50, [0.4, -0.2]), (0, [0.0, 0.0])] {
        volume.set_percent(percent);
        let queue = ArrayQueue::new(2);
        queue.push([0.8, -0.4]).unwrap();
        let mut output = [1.0_f32; 2];
        let mut gain = volume.gain();
        write_playback(
            &mut output,
            2,
            &queue,
            &mut Flow::new(48_000),
            &mut gain,
            volume.gain(),
            0.01,
        );
        assert_eq!(output, expected);
        assert!(queue.is_empty());
    }
    let queue = ArrayQueue::new(1);
    queue.push([0.8, -0.4]).unwrap();
    let mut mono = [0.0_f32];
    write_playback(
        &mut mono,
        1,
        &queue,
        &mut Flow::new(48_000),
        &mut 0.5,
        0.5,
        0.01,
    );
    assert!((mono[0] - 0.1).abs() < 1e-6);
}

#[test]
fn a_dry_queue_dies_away_and_the_next_audio_fades_in() {
    let queue = ArrayQueue::new(2048);
    let mut flow = Flow::new(48_000);
    let mut output = [1.0_f32; 2 * 900];
    // Nothing has played yet: waiting for the first sample is not a gap.
    write_playback(&mut output, 2, &queue, &mut flow, &mut 1.0, 1.0, 0.01);
    assert_eq!(flow.gaps, 0);
    assert!(output.iter().all(|sample| *sample == 0.0));
    // A steady 0.8 for 300 frames, nothing for the next 300, then 0.8 again.
    for (part, gaps) in output.chunks_mut(2 * 300).zip([0, 1, 1]) {
        if gaps != 1 || flow.gaps == 1 {
            for _ in 0..300 {
                queue.push([0.8, -0.8]).unwrap();
            }
        }
        write_playback(part, 2, &queue, &mut flow, &mut 1.0, 1.0, 0.01);
        assert_eq!(flow.gaps, gaps);
    }
    let left: Vec<f32> = output.iter().step_by(2).copied().collect();
    assert_eq!(left[299], 0.8);
    // No step anywhere: an abrupt cut would jump by 0.8.
    let step = left
        .windows(2)
        .map(|pair| (pair[1] - pair[0]).abs())
        .fold(0.0, f32::max);
    assert!(step < 0.03, "largest step {step}");
    assert!(left[599].abs() < 1e-3);
    assert_eq!(left[899], 0.8);
    assert!(
        output
            .as_chunks::<2>()
            .0
            .iter()
            .all(|frame| frame[0] == -frame[1])
    );
}

#[test]
fn live_volume_changes_ramp_without_overshoot() {
    let queue = ArrayQueue::new(241);
    for _ in 0..241 {
        queue.push([1.0, 1.0]).unwrap();
    }
    let mut output = [0.0_f32; 482];
    let mut gain = 1.0;
    write_playback(
        &mut output,
        2,
        &queue,
        &mut Flow::new(48_000),
        &mut gain,
        0.0,
        1.0 / 240.0,
    );
    assert!(output[0] > 0.99 && output[0] < 1.0);
    assert_eq!(gain, 0.0);
    assert!(
        output
            .as_chunks::<2>()
            .0
            .iter()
            .all(|frame| frame[0] == frame[1] && (0.0..=1.0).contains(&frame[0]))
    );
    assert!(output.windows(2).all(|pair| pair[1] <= pair[0]));
    assert!(queue.is_empty());
}

#[test]
fn teamspeak_voice_packets_decode_through_the_playback_queue() -> Result<()> {
    use tsproto_packets::packets::{Direction, OutAudio};
    let encoder = Encoder::new(SampleRate::Hz48000, Channels::Mono, Application::Voip)?;
    let mut handler = AudioHandler::new();
    for id in 0..12_u16 {
        let input: Vec<f32> = (0..FRAME)
            .map(|i| {
                ((id as usize * FRAME + i) as f32 * 440.0 * std::f32::consts::TAU / RATE as f32)
                    .sin()
                    * 0.25
            })
            .collect();
        let mut encoded = [0; 1275];
        let len = encoder.encode_float(&input, &mut encoded)?;
        let packet = OutAudio::new(&AudioData::S2C {
            id,
            from: 42,
            codec: CodecType::OpusVoice,
            data: &encoded[..len],
        });
        handler.handle_packet(
            ClientId(42),
            InAudioBuf::try_new(Direction::S2C, packet.into_vec())?,
        )?;
    }
    let mut energy = 0.0;
    for _ in 0..16 {
        let mut output = [0.0; FRAME * 2];
        handler.fill_buffer(&mut output);
        assert!(output.iter().all(|sample| sample.is_finite()));
        energy += output.iter().map(|sample| sample * sample).sum::<f32>();
    }
    assert!(
        energy > 1.0,
        "Incoming voice packets must produce audible stereo PCM"
    );
    Ok(())
}

#[test]
fn opus_roundtrip_preserves_audible_signal() -> Result<()> {
    let encoder = Encoder::new(SampleRate::Hz48000, Channels::Mono, Application::Voip)?;
    let mut decoder = Decoder::new(SampleRate::Hz48000, Channels::Mono)?;
    let mut energy = 0.0;
    for block in 0..10 {
        let input: Vec<f32> = (0..FRAME)
            .map(|i| {
                ((block * FRAME + i) as f32 * 440.0 * std::f32::consts::TAU / RATE as f32).sin()
                    * 0.25
            })
            .collect();
        let mut encoded = [0; 1275];
        let len = encoder.encode_float(&input, &mut encoded)?;
        let mut output = [0.0; FRAME];
        let frames = decoder.decode_float(
            Some((&encoded[..len]).try_into()?),
            (&mut output[..]).try_into()?,
            false,
        )?;
        assert_eq!(frames, FRAME);
        energy += output.iter().map(|v| v * v).sum::<f32>();
    }
    assert!(energy / (FRAME * 10) as f32 > 0.005);
    Ok(())
}

#[test]
fn converts_common_device_rates_without_drift() -> Result<()> {
    for (from, to) in [
        (44100, 48000),
        (48000, 44100),
        (16000, 48000),
        (96000, 48000),
    ] {
        let mut converter = RateConverter::new(from, to, 1, from as usize / 100)?;
        let mut written = 0;
        for _ in 0..100 {
            converter.input[0].fill(0.1);
            let (samples, count) = converter.process()?;
            assert!(samples[0][..count].iter().all(|s| s.is_finite()));
            written += count;
        }
        assert!(
            written.abs_diff(to as usize) < 500,
            "{from} -> {to}: {written}"
        );
    }
    Ok(())
}

/// What a look at the devices costs, which a page that lists them has every two seconds, and
/// the hub's smaller one. Neither opens a device.
#[test]
#[ignore = "reads which audio devices this computer has"]
fn looking_at_the_devices_costs_little() {
    let time = |name: &str, look: &dyn Fn()| {
        let mut took: Vec<_> = (0..40)
            .map(|_| {
                let started = Instant::now();
                look();
                started.elapsed()
            })
            .collect();
        let first = took[0];
        took.sort();
        println!(
            "{name}: first {first:?}, then {:?}, at most {:?}",
            took[20], took[39]
        );
        took[20]
    };
    let listed = devices().unwrap();
    println!(
        "{} microphones, {} outputs",
        listed.inputs.len(),
        listed.outputs.len()
    );
    let page = time("the lists", &|| drop(devices()));
    let hub = time("the defaults", &|| {
        for input in [true, false] {
            stand_in(None, input);
        }
    });
    let chosen = listed.inputs.first().zip(listed.outputs.first());
    if let Some((input, output)) = chosen {
        time("a chosen pair", &|| {
            stand_in(Some(input), true);
            stand_in(Some(output), false);
        });
    }
    assert!(page < Duration::from_millis(500) && hub < Duration::from_millis(500));
}
