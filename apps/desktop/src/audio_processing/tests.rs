use super::*;
use std::f32::consts::TAU;

#[test]
fn echo_gain_reads_per_band_and_leaves_out_silent_bands() {
    let mut energy = EchoEnergy::default();
    assert_eq!(energy.gain(), None);
    energy.add(EchoEnergy {
        before: [1.0, 0.5, 0.0],
        after: [1.0, 0.25, 0.0],
    });
    energy.add(EchoEnergy {
        before: [1.0, 0.5, 1e-6],
        after: [1.0, 0.25, 0.0],
    });
    assert_eq!(energy.gain().as_deref(), Some("0.0/-3.0/-"));
    energy.before[2] = 1.0;
    energy.after[2] = 0.0;
    assert_eq!(energy.gain().as_deref(), Some("0.0/-3.0/-120.0"));
}

#[test]
fn defaults_bypass_without_quantization_and_local_test_keeps_echo_off() -> Result<()> {
    let mut processor = Processor::new(Settings::default())?;
    let input = [0.000_001, -0.0, -0.321_987, 1.0];
    let mut output = Processed::default();
    processor.capture(&input[..1], None, &mut output, None)?;
    processor.capture(&input[1..], None, &mut output, None)?;
    assert_eq!(
        output
            .samples
            .into_iter()
            .map(f32::to_bits)
            .collect::<Vec<_>>(),
        input.map(f32::to_bits)
    );
    let selected = Settings {
        noise_suppression: true,
        automatic_gain: true,
        echo_cancellation: true,
        ..Settings::default()
    };
    let local = selected.for_session(true);
    assert!(!local.echo_cancellation);
    assert_eq!(local.noise_suppression, AVAILABLE);
    assert_eq!(local.automatic_gain, AVAILABLE);
    assert_eq!(selected.for_session(false).echo_cancellation, AVAILABLE);
    assert_eq!(pcm16(-1.0), i16::MIN);
    assert_eq!(pcm16(1.0), i16::MAX);
    assert_eq!(pcm16(0.5), 16384);
    for invalid in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        assert_eq!(pcm16(invalid), 0);
    }
    Ok(())
}

#[test]
fn callback_timing_maps_independent_origins_and_rejects_implausible_latency() {
    let now = Instant::now();
    let stamp = |milliseconds| cpal::StreamInstant::from_millis(milliseconds);
    assert_eq!(
        callback_time(stamp(990), stamp(1000), now),
        Some(now - Duration::from_millis(10))
    );
    assert_eq!(
        callback_time(stamp(90_020), stamp(90_000), now),
        Some(now + Duration::from_millis(20))
    );
    assert!(callback_time(stamp(0), stamp(501), now).is_none());
    assert!(callback_time(stamp(1501), stamp(1000), now).is_none());
    assert_eq!(
        sample_time(Some(now), 441, 44_100),
        Some(now + Duration::from_millis(10))
    );
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
#[test]
fn native_processing_handles_irregular_chunks_and_clearing_discards_partial_speech() -> Result<()> {
    let settings = Settings {
        noise_suppression: true,
        automatic_gain: true,
        ..Settings::default()
    };
    let mut processor = Processor::new(settings)?;
    let mut whole = Processor::new(settings)?;
    let input: Vec<_> = (0..SAMPLES * 8)
        .map(|i| (i as f32 * 0.0576).sin() * 0.2)
        .collect();
    let mut expected = Processed::default();
    whole.capture(&input, None, &mut expected, None)?;
    let mut output = Processed::default();
    for chunk in input.chunks(137) {
        processor.capture(chunk, None, &mut output, None)?;
    }
    assert_eq!(output.samples, expected.samples);
    assert_eq!(output.samples.len(), input.len());
    assert!(
        output
            .samples
            .iter()
            .all(|sample| sample.is_finite() && sample.abs() <= 1.0)
    );
    assert!(output.samples.iter().any(|sample| sample.abs() > 0.001));
    processor.capture(&[0.8; 123], None, &mut output, None)?;
    processor.clear();
    output.clear();
    processor.capture(&[0.0; SAMPLES - 1], None, &mut output, None)?;
    assert!(output.samples.is_empty());
    processor.capture(&[0.0], None, &mut output, None)?;
    assert_eq!(output.samples.len(), SAMPLES);
    Ok(())
}

/// Deterministic low-passed noise, like a fan or rumble. RNNoise is trained on real noise
/// and handles synthetic white noise unevenly.
fn rumble(blocks: usize) -> Vec<f32> {
    let mut seed = 1_u32;
    let mut low = 0.0_f32;
    (0..SAMPLES * blocks)
        .map(|_| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let white = (seed >> 8) as f32 / (1 << 24) as f32 * 2.0 - 1.0;
            low = 0.97 * low + 0.03 * white;
            low * 0.08
        })
        .collect()
}

fn energy(samples: impl IntoIterator<Item = f32>) -> f64 {
    samples.into_iter().map(|s| f64::from(s).powi(2)).sum()
}

fn run(processor: &mut Processor, input: &[f32]) -> Result<Vec<f32>> {
    let mut output = Processed::default();
    for chunk in input.chunks(137) {
        processor.capture(chunk, None, &mut output, None)?;
    }
    Ok(output.samples.into())
}

#[test]
fn strong_suppression_runs_everywhere_and_quiets_noise() -> Result<()> {
    let strong = Settings {
        typing_suppression: true,
        ..Settings::default()
    };
    assert!(strong.enabled());
    assert_eq!(
        strong.for_session(true),
        strong,
        "it needs no native library"
    );
    let mut processor = Processor::new(strong)?;
    let input = rumble(300);
    let output = run(&mut processor, &input)?;
    assert_eq!(output.len(), input.len());
    let tail = 200 * SAMPLES;
    let reduction = 10.0
        * (energy(output[tail..].iter().copied()) / energy(input[tail..].iter().copied())).log10();
    assert!(reduction < -10.0, "noise is reduced, got {reduction:.1} dB");
    assert!(output.iter().all(|s| s.is_finite() && s.abs() <= 1.0));
    Ok(())
}

/// Something like a voice, at about -18 dBFS: a gliding pitch with its overtones shaped by
/// two resonances, in syllables of 200 ms with 100 ms between.
fn voice(blocks: usize) -> &'static [f32] {
    // Worked out once for all tests, as long as the longest of them needs: it took most of
    // their time.
    static VOICE: std::sync::LazyLock<Vec<f32>> = std::sync::LazyLock::new(|| {
        let mut phase = 0.0_f32;
        (0..SAMPLES * 2000)
            .map(|i| {
                let t = i as f32 / RATE as f32;
                let pitch = 130.0 + 25.0 * (t * 7.0).sin();
                phase = (phase + pitch / RATE as f32) % 1.0;
                let shape = |hz: f32, at: f32, width: f32| (-((hz - at) / width).powi(2)).exp();
                let vowel = if ((t / 0.3) as usize).is_multiple_of(2) {
                    1100.0
                } else {
                    1900.0
                };
                let sum: f32 = (1..30)
                    .map(|k| {
                        let hz = k as f32 * pitch;
                        let loud = shape(hz, 500.0, 300.0) + 0.5 * shape(hz, vowel, 300.0) + 0.02;
                        loud * (TAU * phase * k as f32).sin()
                    })
                    .sum();
                let within = (t % 0.3) / 0.2;
                let envelope = if within < 1.0 {
                    (within * std::f32::consts::PI).sin()
                } else {
                    0.0
                };
                0.14 * sum * envelope
            })
            .collect()
    });
    &VOICE[..SAMPLES * blocks]
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
fn decibels(samples: &[f32]) -> f64 {
    10.0 * (energy(samples.iter().copied()) / samples.len() as f64 + 1e-20).log10()
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
fn scaled(samples: &[f32], db: f32) -> Vec<f32> {
    let gain = 10.0_f32.powf(db / 20.0);
    samples.iter().map(|sample| sample * gain).collect()
}

#[test]
fn the_two_saved_switches_make_one_choice() {
    let saved = |noise_suppression, typing_suppression| Settings {
        noise_suppression,
        typing_suppression,
        ..Settings::default()
    };
    // What the versions with two switches wrote.
    assert_eq!(saved(false, false).suppression(), Suppression::Off);
    assert_eq!(saved(true, false).suppression(), Suppression::Standard);
    assert_eq!(saved(false, true).suppression(), Suppression::Strong);
    assert_eq!(saved(true, true).suppression(), Suppression::Strong);
    let settings = Settings {
        suppression_level: SuppressionLevel::High,
        automatic_gain: true,
        ..Settings::default()
    };
    for suppression in Suppression::ALL {
        if !suppression.available() {
            continue;
        }
        let chosen = settings.with_suppression(suppression);
        assert_eq!(chosen.suppression(), suppression);
        assert_eq!(chosen.suppression_level, SuppressionLevel::High);
        assert!(chosen.automatic_gain);
        // The older versions' switches for it are off exactly when it is.
        let on = chosen.noise_suppression || chosen.typing_suppression;
        assert_eq!(on, suppression != Suppression::Off);
    }
    let first = Settings::first_run();
    assert_eq!(first.suppression(), Suppression::Strong);
    assert_eq!(first.automatic_gain, AVAILABLE);
    assert!(!first.echo_cancellation);
    assert_eq!(Settings::default().suppression(), Suppression::Off);
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
#[test]
fn a_voice_keeps_its_highest_sounds() -> Result<()> {
    const TONES: [f32; 2] = [2_000.0, 17_000.0];
    // Short, as an "s" is short: suppression takes a steady tone for noise.
    let input: Vec<f32> = (0..SAMPLES * 300)
        .map(|i| {
            let on = f32::from(u8::from(i / SAMPLES % 30 < 10));
            let tone = |hz: f32| (i as f32 * hz / RATE as f32 % 1.0 * TAU).sin();
            on * 0.03 * TONES.map(tone).iter().sum::<f32>()
        })
        .collect();
    // How much of a tone is in it, in dB.
    let level = |samples: &[f32], hz: f32| {
        let (mut re, mut im) = (0.0_f64, 0.0_f64);
        for (i, sample) in samples.iter().enumerate() {
            let turn = i as f64 * f64::from(hz) / f64::from(RATE) % 1.0 * f64::from(TAU);
            re += f64::from(*sample) * turn.cos();
            im += f64::from(*sample) * turn.sin();
        }
        10.0 * ((re * re + im * im) / (samples.len() as f64).powi(2) + 1e-20).log10()
    };
    for settings in [
        (true, Suppression::Off, false),
        (true, Suppression::Standard, false),
        (false, Suppression::Off, true),
        (true, Suppression::Standard, true),
    ]
    .map(|(automatic_gain, suppression, echo_cancellation)| {
        Settings {
            automatic_gain,
            echo_cancellation,
            ..Settings::default()
        }
        .with_suppression(suppression)
    }) {
        let mut processor = Processor::new(settings)?;
        // No playback to wait for.
        processor.waiting = None;
        let output = run(&mut processor, &input)?;
        // One of the bursts, past what the stages delay it by.
        let burst = SAMPLES * 273..SAMPLES * 279;
        let [middle, high] =
            TONES.map(|hz| level(&output[burst.clone()], hz) - level(&input[burst.clone()], hz));
        assert!(
            high > middle - 6.0,
            "17 kHz comes out at {high:.1} dB and 2 kHz at {middle:.1} with {settings:?}"
        );
    }
    Ok(())
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
#[test]
fn gain_comes_after_the_noise_is_gone_and_so_still_raises_a_quiet_voice() -> Result<()> {
    // A voice at -34 dBFS beside a fan at -44: gain won't raise that noise with it.
    let speech = scaled(voice(1000), -16.0);
    let fan = scaled(&rumble(1000), -44.0 - decibels(&rumble(1000)) as f32);
    let input: Vec<f32> = speech.iter().zip(&fan).map(|(s, f)| s + f).collect();
    let raised = |settings: Settings| -> Result<f64> {
        let output = run(&mut Processor::new(settings)?, &input)?;
        Ok(decibels(&output[SAMPLES * 700..]) - decibels(&input[SAMPLES * 700..]))
    };
    let gain = Settings {
        automatic_gain: true,
        ..Settings::default()
    };
    let strong = raised(Settings {
        typing_suppression: true,
        ..gain
    })?;
    let alone = raised(gain)?;
    assert!(strong > 8.0, "raised by {strong:.1} dB");
    assert!(alone < 4.0, "without suppression by {alone:.1} dB");
    Ok(())
}

#[test]
fn strong_suppression_says_how_likely_each_frame_is_speech() -> Result<()> {
    let strong = Settings {
        typing_suppression: true,
        ..Settings::default()
    };
    let likely = |input: &[f32]| -> Result<Vec<Option<f32>>> {
        let mut processor = Processor::new(strong)?;
        let mut output = Processed::default();
        let mut likely = Vec::new();
        for chunk in input.chunks(700) {
            processor.capture(chunk, None, &mut output, None)?;
            while let Some((_, speech)) = output.frame::<{ SAMPLES * 2 }>() {
                likely.push(speech);
            }
        }
        Ok(likely)
    };
    let speech = likely(voice(300))?;
    assert_eq!(speech.len(), 150);
    let sure =
        |likely: &[Option<f32>]| likely.iter().filter(|likely| likely.unwrap() > 0.8).count();
    assert!(sure(&speech) > 75, "{speech:?}");
    assert_eq!(sure(&likely(&rumble(300))?[25..]), 0);

    // The higher of a frame's two blocks counts, and without RNNoise there is none.
    let mut processed = Processed::default();
    processed.samples.extend([0.0; SAMPLES * 3]);
    processed.speech.extend([0.1, 0.9, 0.2]);
    assert_eq!(processed.frame::<{ SAMPLES * 2 }>().unwrap().1, Some(0.9));
    assert!(processed.frame::<{ SAMPLES * 2 }>().is_none());
    processed.samples.extend([0.0; SAMPLES]);
    processed.speech.push_back(0.3);
    assert_eq!(processed.frame::<{ SAMPLES * 2 }>().unwrap().1, Some(0.3));
    processed.samples.extend([0.0; SAMPLES * 2]);
    assert_eq!(processed.frame::<{ SAMPLES * 2 }>().unwrap().1, None);
    Ok(())
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
#[test]
fn a_known_microphone_starts_at_the_gain_it_settled_at() -> Result<()> {
    let settings = Settings {
        automatic_gain: true,
        ..Settings::default()
    };
    for level in [-28.0, -10.0, 0.0] {
        // A second of a quiet room, then twenty of speech.
        let mut input = scaled(&rumble(100), -40.0);
        input.extend(scaled(voice(2000), level));
        // The mean output level of one second, from `at` seconds of speech on.
        let second = |output: &[f32], at: usize| decibels(&output[(at + 1) * 48_000..][..48_000]);
        let mut processor = Processor::new(settings)?;
        assert_eq!(processor.settled_gain(), None);
        let cold = run(&mut processor, &input)?;
        let learned = processor
            .settled_gain()
            .expect("twenty seconds were spoken");
        let settled = second(&cold, 19);

        let gains = Gains::default();
        assert_eq!(gains.start("mic"), Gains::UNKNOWN);
        gains.note("mic", learned);
        let mut known = Processor::starting_at(settings, gains.start("mic"))?;
        let warm = run(&mut known, &input[..96_000])?;
        let (cold, warm) = (second(&cold, 0) - settled, second(&warm, 0) - settled);
        assert!(
            warm.abs() < 4.0 && warm.abs() + 1.0 < cold.abs(),
            "at {level} dB the first second is {warm:.1} dB off, {cold:.1} when new"
        );
    }
    // What nobody hears says nothing: WebRTC's gain stands still then.
    let mut muted = Processor::new(settings)?;
    muted.set_output_muted(true)?;
    run(&mut muted, voice(1000))?;
    assert_eq!(muted.settled_gain(), None);
    Ok(())
}

/// Closed just after a shout, the app remembered the gain that shout had pulled down, and the
/// next start sent the first sentences up to 10 dB too quiet.
#[cfg(any(target_os = "macos", target_os = "windows"))]
#[test]
fn one_loud_moment_is_not_what_a_microphone_settled_at() {
    let mut meter = GainMeter::default();
    let talk = |meter: &mut GainMeter, seconds: usize, db: f32| {
        let gain = 10.0_f32.powf(db / 20.0);
        for _ in 0..seconds * 100 {
            meter.add(&[0.1 / gain; SAMPLES], &[0.1; SAMPLES]);
        }
    };
    talk(&mut meter, 3, 15.0);
    // A few words and a shout say nothing yet.
    talk(&mut meter, 4, 2.0);
    assert_eq!(meter.settled(), None);
    let mut meter = GainMeter::default();
    talk(&mut meter, 3, 15.0);
    // The way from the start gain is left out, and the first minute counts in full.
    talk(&mut meter, 40, 11.0);
    assert!((meter.settled().unwrap() - 11.0).abs() < 0.1);
    talk(&mut meter, 3, 2.0);
    assert!((meter.settled().unwrap() - 11.0).abs() < 1.0);
    // Turned down for good, it is followed.
    talk(&mut meter, 180, 2.0);
    assert!((meter.settled().unwrap() - 2.0).abs() < 1.0);
}

#[test]
fn gains_are_kept_per_microphone_and_saved_only_when_they_change() {
    let gains = Gains::default();
    gains.note("", 5.0);
    assert_eq!(gains.unsaved(), None, "tests have no device");
    gains.note("mic", 5.04);
    gains.note("headset", -4.0);
    assert_eq!(gains.start("mic"), 3.0);
    assert_eq!(gains.start("headset"), 0.0, "WebRTC only ever amplifies");
    assert_eq!(gains.start("other"), 15.0);
    let saved = gains.unsaved().unwrap();
    assert_eq!(saved.len(), 2);
    assert_eq!(gains.unsaved(), None);
    gains.note("mic", 6.5);
    assert_eq!(gains.unsaved(), None, "as good as what is known");
    gains.note("mic", 7.5);
    assert!(gains.unsaved().is_some());

    // A file adds what isn't known yet.
    let dir = std::env::temp_dir().join(format!("flexspeak-gain-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = Gains::path(&dir.join("settings.json"));
    let later = Gains::default();
    later.note("mic", 20.0);
    later.unsaved();
    later.load(&path);
    std::fs::write(&path, "{ not json").unwrap();
    later.load(&path);
    assert_eq!(later.start("headset"), 15.0, "no file, or a broken one");
    Gains::save(&path, &saved).unwrap();
    later.load(&path);
    std::fs::remove_dir_all(dir).unwrap();
    assert_eq!(later.start("mic"), 18.0);
    assert_eq!(later.start("headset"), 0.0);
    assert_eq!(later.unsaved(), None);
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
#[test]
fn muted_processing_keeps_running() -> Result<()> {
    let mut processor = Processor::new(Settings {
        noise_suppression: true,
        automatic_gain: true,
        echo_cancellation: true,
        ..Settings::default()
    })?;
    processor.set_output_muted(true)?;
    processor.waiting = None;
    let output = run(&mut processor, &[0.2; SAMPLES])?;
    assert_eq!(output.len(), SAMPLES, "muted audio is still processed");
    processor.set_output_muted(false)?;
    let stats = processor.echo_stats();
    assert!(stats.is_some(), "echo cancellation reports itself");
    Ok(())
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
#[test]
fn echo_delay_accounts_for_both_devices_and_drops_the_hint_when_timing_is_unusable() -> Result<()> {
    let mut processor = Processor::new(Settings {
        echo_cancellation: true,
        ..Settings::default()
    })?;
    let now = Instant::now();
    assert_eq!(processor.delay(Some(now), now), None);
    assert_eq!(processor.delay(None, now), None);
    processor.reference = Some((
        now + Duration::from_millis(20),
        now - Duration::from_millis(5),
    ));
    assert_eq!(
        processor.delay(Some(now - Duration::from_millis(15)), now),
        Some(40)
    );
    // Future, too old, or a stalled reference: no hint, never an error.
    assert_eq!(
        processor.delay(Some(now + Duration::from_millis(1)), now),
        None
    );
    assert_eq!(
        processor.delay(Some(now - Duration::from_millis(501)), now),
        None
    );
    assert_eq!(
        processor.delay(
            Some(now - Duration::from_millis(15)),
            now + Duration::from_millis(300)
        ),
        None
    );
    // At startup, microphone audio waits for the first playback reference.
    processor.clear();
    let mut output = Processed::default();
    processor.capture(&[0.4; SAMPLES], Some(Instant::now()), &mut output, None)?;
    assert!(output.samples.is_empty());
    // Once that wait is over, the microphone keeps working even without usable timing.
    processor.waiting = Some(now - Duration::from_secs(1));
    processor.capture(&[0.4; SAMPLES], Some(Instant::now()), &mut output, None)?;
    assert_eq!(output.samples.len(), SAMPLES);
    Ok(())
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
#[test]
fn native_echo_canceller_reduces_a_delayed_synthetic_echo() -> Result<()> {
    let mut processor = Processor::new(Settings {
        echo_cancellation: true,
        ..Settings::default()
    })?;
    let mut random = 12345_u32;
    let mut history = VecDeque::from(vec![vec![0.0; SAMPLES]; 6]);
    let mut input_energy = 0.0_f64;
    let mut output_energy = 0.0_f64;
    for frame in 0..400 {
        let render: Vec<f32> = (0..SAMPLES)
            .map(|_| {
                random ^= random << 13;
                random ^= random >> 17;
                random ^= random << 5;
                (random as f64 / u32::MAX as f64 * 0.4 - 0.2) as f32
            })
            .collect();
        let now = Instant::now();
        processor.render(
            &[render.clone(), render.clone()],
            SAMPLES,
            Some(now + Duration::from_millis(20)),
        )?;
        history.push_back(render);
        let echo: Vec<_> = history
            .pop_front()
            .unwrap()
            .iter()
            .map(|value| value * 0.6)
            .collect();
        let mut output = Processed::default();
        processor.capture(
            &echo,
            Some(now - Duration::from_millis(20)),
            &mut output,
            None,
        )?;
        let output = output.samples;
        assert_eq!(output.len(), SAMPLES);
        if frame >= 300 {
            input_energy += echo.iter().map(|v| f64::from(*v).powi(2)).sum::<f64>();
            output_energy += output.iter().map(|v| f64::from(*v).powi(2)).sum::<f64>();
        }
    }
    assert!(
        output_energy < input_energy * 0.5,
        "Echo should be attenuated: input {input_energy}, output {output_energy}"
    );
    Ok(())
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
#[test]
fn native_suppression_levels_change_actual_noise_attenuation() -> Result<()> {
    let mut energies = Vec::new();
    for suppression_level in SuppressionLevel::ALL {
        let mut processor = Processor::new(Settings {
            noise_suppression: true,
            suppression_level,
            ..Settings::default()
        })?;
        let mut random = 12345_u32;
        let mut energy = 0.0_f64;
        for block in 0..300 {
            let input: [f32; SAMPLES] = std::array::from_fn(|_| {
                random ^= random << 13;
                random ^= random >> 17;
                random ^= random << 5;
                (random as f64 / u32::MAX as f64 * 0.2 - 0.1) as f32
            });
            let output = run(&mut processor, &input)?;
            assert_eq!(output.len(), SAMPLES);
            if block >= 200 {
                energy += output
                    .iter()
                    .map(|value| f64::from(*value).powi(2))
                    .sum::<f64>();
            }
        }
        energies.push(energy);
    }
    assert!(
        energies.windows(2).all(|pair| pair[1] < pair[0]),
        "Stronger levels must change native filtering: {energies:?}"
    );
    Ok(())
}
