//! A share and its viewer over a real connection inside this computer.

use super::codecs::rtx_for_every_video_codec;
use super::*;

/// The whole way from a share to a viewer, with generated pictures and sound: the picture
/// keeps its colours, and the sound arrives in stereo with its bass, for a viewer whose app
/// asks for that and for one that doesn't.
#[tokio::test]
#[ignore = "Native codec/UDP integration; generated pixels and audio only, no capture or server"]
async fn publisher_sends_generated_video_and_stereo_audio() -> Result<()> {
    let factory = test_factory();
    let expected = if video_codecs(&factory, true)[0]
        .mime_type
        .eq_ignore_ascii_case("video/AV1")
    {
        "AV1"
    } else {
        "VP8"
    };
    ensure!(
        video_codecs(&factory, false)
            .iter()
            .filter(|c| !c.mime_type.eq_ignore_ascii_case("video/rtx"))
            .all(|c| c.mime_type.eq_ignore_ascii_case("video/VP8")),
        "Without the hardware AV1 option only VP8 may be offered"
    );
    for asks_stereo in [true, false] {
        let audio = NativeAudioSource::new(AudioSourceOptions::default(), 48000, 2, 0);
        let mut pair = Pair::join(
            &factory,
            &audio,
            Quality::default(),
            true,
            asks_stereo,
            None,
        )
        .await?;
        for (sdp, who) in [(&pair.offer, "offer"), (&pair.answer, "answer")] {
            ensure!(
                rtx_for_every_video_codec(sdp),
                "Every video codec in the {who} needs RTX, so padding stays off the video stream"
            );
            ensure!(
                sdp::resends_sound(sdp),
                "The {who} must let sound be sent again"
            );
            ensure!(
                sdp.contains("\r\na=candidate:"),
                "The {who} must carry its addresses"
            );
        }
        ensure!(pair.offer.contains("m=audio") && pair.offer.contains("a=ssrc-group:FID"));
        ensure!(
            !pair.answer.contains("a=sendrecv") && !pair.answer.contains("a=sendonly"),
            "Receiver must not send media"
        );
        ensure!(
            pair.answer.contains("stereo=1"),
            "The viewer must ask for stereo"
        );
        let negotiated = first_video_codec(&pair.answer);
        ensure!(
            negotiated.as_deref() == Some(expected),
            "Expected {expected} video, negotiated {negotiated:?}"
        );
        let mut decoded_video = 0;
        let mut distinct = std::collections::HashSet::new();
        let mut heard: Vec<f32> = Vec::new();
        let start = Instant::now();
        let mut count = 0_u64;
        let mut tick = tokio::time::interval(Duration::from_millis(10));
        // Half a second to settle, then a second and a half to listen to.
        while heard.len() < 2 * 48000 * 2 || decoded_video < 8 || distinct.len() < 2 {
            ensure!(
                start.elapsed() < Duration::from_secs(20),
                "Generated publishing test timed out: {decoded_video} pictures, {} samples",
                heard.len()
            );
            tick.tick().await;
            pair.drain()?;
            count += 1;
            if count.is_multiple_of(3) {
                // The same red picture in both layouts, turn about: the standard
                // capture and cameras send I420, fast capture sends NV12 to NVENC.
                let luma = 60 + (count % 100) as u8;
                let buffer: BoxVideoBuffer = if count.is_multiple_of(2) {
                    let mut buffer = I420Buffer::new(320, 180);
                    let (y, u, v) = buffer.data_mut();
                    y.fill(luma);
                    u.fill(90);
                    v.fill(220);
                    Box::new(buffer)
                } else {
                    let mut buffer = NV12Buffer::new(320, 180);
                    let (y, uv) = buffer.data_mut();
                    y.fill(luma);
                    for chroma in uv.as_chunks_mut::<2>().0 {
                        *chroma = [90, 220];
                    }
                    Box::new(buffer)
                };
                let mut frame = VideoFrame::new(VideoRotation::VideoRotation0, buffer);
                frame.timestamp_us = start.elapsed().as_micros() as i64;
                pair.sender.video.capture_frame(&frame);
            }
            // Its own tone on each side, and the same deep one on both.
            let mut data = Vec::with_capacity(960);
            for i in 0..480 {
                let at = (count * 480 + i) as f64 * std::f64::consts::TAU / 48000.0;
                let bass = (at * 50.0).sin();
                for own in [440.0, 1000.0] {
                    data.push((((at * own).sin() + bass) * 6000.0) as i16);
                }
            }
            audio.capture_frame(&block(data)).await?;
            if let Some(crate::streaming::Image { pixels, .. }) = pair.surface.take() {
                // Until the first picture of the share itself, the test's own.
                let at = (pixels.len() / 8) * 4;
                let [r, g, b] = [0, 1, 2].map(|c| i32::from(pixels[at + c]));
                if decoded_video > 0 || r > g + 60 {
                    decoded_video += 1;
                    distinct.insert(r);
                    // Swapped or misplaced chroma would turn the red blue or green.
                    ensure!(
                        r > g + 60 && r > b + 60,
                        "The picture must stay red, got {r} {g} {b}"
                    );
                }
            }
            let mut pcm = [0.0_f32; 960];
            pair.surface.mix_audio(&mut pcm, &mut |_, _| {});
            if start.elapsed() > Duration::from_millis(500) {
                heard.extend(pcm);
            }
        }
        // Tenths of a second, as the player stretches sound a little here and there.
        let strength = |channel, frequency| {
            let mut parts: Vec<f64> = heard
                .as_chunks::<9600>()
                .0
                .iter()
                .map(|part| tone(part, channel, frequency))
                .collect();
            parts.sort_by(f64::total_cmp);
            parts[parts.len() / 2]
        };
        let sides = [[440.0, 1000.0], [1000.0, 440.0]];
        for (channel, [own, other]) in sides.into_iter().enumerate() {
            let (own, other, bass) = (
                strength(channel, own),
                strength(channel, other),
                strength(channel, 50.0),
            );
            println!(
                "asks for stereo: {asks_stereo}, channel {channel}: own tone {own:.3}, the other side's {other:.4}, bass {bass:.3}"
            );
            ensure!(
                (own - 0.183).abs() < 0.03,
                "A side's own tone keeps its strength"
            );
            ensure!(
                other < own * 0.05,
                "The other side's tone must not be heard"
            );
            ensure!((bass / own - 1.0).abs() < 0.12, "The bass must survive");
        }
        ensure!(
            !factory.adm_recording_enabled(),
            "The publishing test must never enable microphone capture"
        );
        println!(
            "Publisher proof: {expected} video, {decoded_video} decoded video frames, {} distinct levels; offer {} bytes, answer {} bytes; no capture devices or server",
            distinct.len(),
            pair.offer.len(),
            pair.answer.len()
        );
        let Pair {
            sender,
            mut receiver,
            surface,
            ..
        } = pair;
        drop(sender);
        let mut receiver_output = std::mem::replace(&mut receiver.output, mpsc::channel(1).1);
        drop(receiver);
        tokio::time::timeout(Duration::from_secs(5), async {
            while receiver_output.recv().await.is_some() {}
        })
        .await?;
        assert!(surface.take().is_none());
        // The last of the sound dies away in the first block after.
        surface.mix_audio(&mut [0.0; 960], &mut |_, _| {});
        let mut pcm = [0.0; 960];
        surface.mix_audio(&mut pcm, &mut |_, _| {});
        assert!(pcm.iter().all(|v| *v == 0.0));
    }
    Ok(())
}

/// Lost sound comes again: a line that loses a packet in twenty.
#[tokio::test]
#[ignore = "Native codec/UDP integration; generated audio only, no capture or server"]
async fn lost_sound_is_sent_again() -> Result<()> {
    let factory = test_factory();
    let audio = NativeAudioSource::new(AudioSourceOptions::default(), 48000, 2, 0);
    let relay = Relay::new();
    let weather = relay.weather.clone();
    let quality = Quality::default();
    let pair = Pair::join(&factory, &audio, quality, false, true, Some(relay)).await?;
    weather.loss_percent.store(5, Ordering::Relaxed);
    let mut tick = tokio::time::interval(Duration::from_millis(10));
    for count in 0..600_u64 {
        tick.tick().await;
        let tone = |i| ((count * 480 + i) as f64 * 0.0576).sin() * 8000.0;
        let data = (0..480).flat_map(|i| [tone(i) as i16; 2]).collect();
        audio.capture_frame(&block(data)).await?;
    }
    let again = pair.outbound().await?.sound_again;
    println!("300 packets of sound at 5% loss: {again} sent again");
    ensure!((5..60).contains(&again), "{again} packets were sent again");
    Ok(())
}

/// How long a flash takes to the eye and its beep to the ear, in milliseconds, for each of
/// a row of them, and what the viewer's app thought of it then. `late` says how much longer than usual
/// packets take, by seconds since the start.
async fn flash_and_beep(
    factory: &PeerConnectionFactory,
    hardware_av1: bool,
    seconds: f64,
    late: impl Fn(f64) -> u64,
) -> Result<(Vec<(f64, f64, crate::streaming::Sound)>, Vec<u64>)> {
    /// How old a picture is when the capture hands it over.
    const PICTURE_AGE: Duration = Duration::from_millis(13);
    /// From the mix to the ear, as measured with a USB headset: 20 ms queued before the
    /// device, which takes another 32. And from a new picture to the eye.
    const TO_EAR: Duration = Duration::from_millis(52);
    const TO_EYE: Duration = Duration::from_millis(20);
    let audio = NativeAudioSource::new(AudioSourceOptions::default(), 48000, 2, 0);
    let relay = Relay::new();
    let weather = relay.weather.clone();
    weather.delay_ms.store(15 + late(0.0), Ordering::Relaxed);
    let quality = Quality::default();
    let mut pair = Pair::join(factory, &audio, quality, hardware_av1, true, Some(relay)).await?;
    let done = Arc::new(AtomicBool::new(false));
    let start = Instant::now();
    let nap = || std::thread::sleep(Duration::from_micros(500));
    let shown = {
        let (video, done) = (pair.sender.video.clone(), done.clone());
        std::thread::spawn(move || {
            let dark = noise(320, 180, 0);
            let mut lit = I420Buffer::new(320, 180);
            let (y, u, v) = lit.data_mut();
            y.fill(235);
            u.fill(128);
            v.fill(128);
            let lit = Shared::new(Box::new(lit));
            // Ones on their way from the capture, by when they were taken.
            let mut taken = std::collections::VecDeque::new();
            let (mut pictures, mut blocks) = (0_u32, 0_u32);
            let mut flashes: Vec<Duration> = Vec::new();
            let mut last = start.elapsed();
            while !done.load(Ordering::Relaxed) {
                let now = start.elapsed();
                if now - last > Duration::from_millis(40) {
                    println!("this computer stalled for {:?} at {now:?}", now - last);
                }
                last = now;
                if now >= Duration::from_secs(1) * pictures / 30 {
                    pictures += 1;
                    let due = Duration::from_millis(1000 + 1010 * flashes.len() as u64);
                    if now >= due {
                        flashes.push(now);
                    }
                    let on = flashes
                        .last()
                        .is_some_and(|at| now - *at < Duration::from_millis(120));
                    taken.push_back((now, if on { lit.clone() } else { dark.clone() }));
                }
                if taken
                    .front()
                    .is_some_and(|(at, _)| now >= *at + PICTURE_AGE)
                {
                    let (at, picture) = taken.pop_front().unwrap();
                    let mut frame = VideoFrame::new(VideoRotation::VideoRotation0, picture);
                    frame.timestamp_us = at.as_micros() as i64;
                    video.capture_frame(&frame);
                }
                // A block can only go out once all of it was heard.
                if now >= Duration::from_millis(10) * (blocks + 1) {
                    let data = (0..480)
                        .flat_map(|i| {
                            let at = f64::from(blocks) * 0.01 + f64::from(i) / 48000.0;
                            let since = flashes.last().map_or(-1.0, |f| at - f.as_secs_f64());
                            let on = (0.0..0.06).contains(&since);
                            let wave = (since * 1500.0 * std::f64::consts::TAU).cos();
                            [if on { (wave * 16000.0) as i16 } else { 0 }; 2]
                        })
                        .collect();
                    blocks += 1;
                    futures::executor::block_on(audio.capture_frame(&block(data))).unwrap();
                }
                nap();
            }
            flashes
        })
    };
    let seen = {
        let (surface, done) = (pair.surface.clone(), done.clone());
        std::thread::spawn(move || {
            let (mut flashes, mut beeps) = (Vec::new(), Vec::new());
            let (mut sequence, mut was_lit) = (0, false);
            // How long each picture stayed, and since when the last one does.
            let (mut stays, mut last) = (Vec::new(), start.elapsed());
            let (mut blocks, mut quiet) = (0_u32, 0);
            while !done.load(Ordering::Relaxed) {
                let now = start.elapsed();
                if let Some((frame, picture)) = surface.picture()
                    && frame.sequence != sequence
                {
                    sequence = frame.sequence;
                    stays.push((now - last).as_millis() as u64);
                    last = now;
                    let PlaneData::I420([(y, stride), ..]) = picture.planes() else {
                        unreachable!()
                    };
                    let lit = y[(frame.height / 2) as usize * stride + 9] > 200;
                    if lit && !was_lit {
                        flashes.push(now + TO_EYE);
                    }
                    was_lit = lit;
                }
                if now >= Duration::from_millis(10) * (blocks + 1) {
                    blocks += 1;
                    let mut pcm = [0.0_f32; 960];
                    surface.set_output_delay(TO_EAR);
                    surface.mix_audio(&mut pcm, &mut |_, _| {});
                    for (i, [left, _]) in pcm.as_chunks::<2>().0.iter().enumerate() {
                        if left.abs() < 0.1 {
                            quiet += 1;
                            continue;
                        }
                        if quiet > 48 * 200 {
                            let into = Duration::from_micros(i as u64 * 125 / 6);
                            beeps.push(now + into + TO_EAR);
                        }
                        quiet = 0;
                    }
                }
                nap();
            }
            (flashes, beeps, stays)
        })
    };
    let mut told = Vec::new();
    let mut tick = tokio::time::interval(Duration::from_millis(10));
    while start.elapsed().as_secs_f64() < seconds {
        tick.tick().await;
        pair.drain()?;
        let at = start.elapsed().as_secs_f64();
        weather.delay_ms.store(15 + late(at), Ordering::Relaxed);
        told.push((at, pair.stats.sound));
    }
    done.store(true, Ordering::Relaxed);
    let shown = shown.join().unwrap();
    let (flashes, beeps, mut stays) = seen.join().unwrap();
    let near = |all: &[Duration], at: Duration| {
        let of = |t: &Duration| (*t).saturating_sub(at).as_secs_f64() * 1000.0;
        all.iter()
            .filter(|t| **t > at)
            .map(of)
            .find(|ms| *ms < 1000.0)
    };
    stays.sort_unstable();
    let apart = shown
        .iter()
        .filter_map(|at| {
            let (picture, sound) = (near(&flashes, *at)?, near(&beeps, *at)?);
            let said = told.iter().rfind(|(t, _)| *t < at.as_secs_f64() + 0.3)?.1;
            Some((picture, sound, said))
        })
        .collect();
    Ok((apart, stays))
}

/// A flash is seen when its beep is heard, on a good line and on worse ones.
#[tokio::test]
#[ignore = "Native codec/UDP integration over simulated lines, about a minute; generated pixels and audio only"]
async fn a_flash_and_its_beep_come_out_together() -> Result<()> {
    let dice = |at: f64, most: u64| {
        let n = ((at * 100.0) as u32).wrapping_mul(2_654_435_761) >> 16;
        u64::from(n) % (most + 1)
    };
    let lines = [
        ("even line", 0),
        ("up to 30 ms late", 30),
        ("up to 80 ms late", 80),
        ("0.4 s without a packet every 6 s", 400),
        ("0.7 s without a packet once", 700),
    ];
    let runs = [false, true].into_iter().flat_map(|hardware_av1| {
        lines.map(|(name, most)| async move {
            let factory = test_factory();
            let result = flash_and_beep(&factory, hardware_av1, 60.0, |at| match most {
                400 if at % 6.0 > 5.0 => (400.0 - (at % 6.0 - 5.0) * 1000.0).max(0.0) as u64,
                700 if (15.0..15.7).contains(&at) => (15_700.0 - at * 1000.0) as u64,
                400 | 700 => 0,
                _ => dice(at, most),
            })
            .await?;
            Ok::<_, anyhow::Error>((hardware_av1, name, result))
        })
    });
    let mut failed = Vec::new();
    for run in futures::future::join_all(runs).await {
        let (hardware_av1, name, (result, stays)) = run?;
        println!(
            "{} pictures, half of them for up to {} ms, 99% up to {}, the longest {:?}",
            stays.len(),
            stays[stays.len() / 2],
            stays[stays.len() * 99 / 100],
            &stays[stays.len() - 4..]
        );
        println!(
            "AV1 {hardware_av1}, {name}: seen after, heard after, apart (as the app thinks; hold)"
        );
        for part in result.chunks(8) {
            let line: Vec<_> = part
                .iter()
                .map(|(picture, sound, said)| {
                    format!(
                        "{picture:.0} {sound:.0} {:+.0} ({}; {:.0})",
                        sound - picture,
                        said.behind_ms.map_or("?".into(), |ms| format!("{ms:+.0}")),
                        said.hold_ms
                    )
                })
                .collect();
            println!("  {}", line.join(" | "));
        }
        // The first flash comes before the first look at the sound's wait. After that,
        // people notice sound that is some 45 ms early or 125 late.
        let mut apart: Vec<_> = result.iter().skip(1).map(|r| r.1 - r.0).collect();
        apart.sort_unstable_by(f64::total_cmp);
        let half = apart.get(apart.len() / 2).copied().unwrap_or(f64::NAN);
        let far = apart.iter().filter(|ms| ms.abs() > 45.0).count();
        let all = apart.len();
        println!("  half of them within {half:+.0} ms, {far} of {all} over 45 ms apart");
        if all < 50 || half.abs() > 30.0 || far * 5 > all {
            failed.push(format!(
                "AV1 {hardware_av1}, {name}: {half:+.0} ms, {far} of {all}"
            ));
        }
    }
    ensure!(failed.is_empty(), "sound and picture are apart: {failed:?}");
    Ok(())
}
