//! The same over a line that drops, delays or narrows what goes through it.

use super::*;

/// Pictures to go through in turn, made beforehand as that takes longer than a tick.
fn reel((width, height): (u32, u32)) -> Vec<Shared> {
    (0..12)
        .map(|shift| noise(width, height, shift * 24))
        .collect()
}

/// A quiet screen, a few late packets, then motion: the connection was fine all along, and
/// the picture has to move at once. Shown without the floor and the measuring first, as it
/// was, then with them.
#[tokio::test]
#[ignore = "Native codec/UDP integration over a simulated line, about 45 s; no capture or server"]
async fn late_packets_after_a_still_picture_leave_it_moving() -> Result<()> {
    let factory = test_factory();
    let quality = Quality::default();
    let mut results = Vec::new();
    for helped in [false, true] {
        let audio = NativeAudioSource::new(AudioSourceOptions::default(), 48000, 2, 0);
        let relay = Relay::new();
        let weather = relay.weather.clone();
        weather.delay_ms.store(15, Ordering::Relaxed);
        let pair = Pair::join(&factory, &audio, quality, false, true, Some(relay)).await?;
        if !helped {
            let mut limits = pair.sender.line.limits(quality);
            limits.floor = None;
            limit(&pair.sender.pc, quality, limits)?;
        }
        let start = Instant::now();
        let mut show = Show {
            pair,
            audio,
            quality,
            reel: reel((1280, 720)),
            pictures: Pictures::new(frame_interval(quality), start),
            start,
            tick: 0,
            follows: helped.then_some(1280 * 720),
            read: start,
        };
        show.run(5.0, true, |_| {}).await?;
        let moving = show.pair.outbound().await?.kbps;
        show.run(6.0, false, |_| {}).await?;
        let still = show.pair.outbound().await?.kbps;
        // Packets come later and later for half a second, then on time again.
        show.run(1.2, false, |at| {
            let late = if at < 0.6 { at } else { (1.2 - at).max(0.0) } * 500.0;
            weather.delay_ms.store(15 + late as u64, Ordering::Relaxed);
        })
        .await?;
        weather.delay_ms.store(15, Ordering::Relaxed);
        let mut before = show.pair.outbound().await?;
        let late = before.kbps;
        let mut line = format!(
            "helped {helped}: target {moving:.0} kbit/s moving, {still:.0} still, {late:.0} after late packets; then moving:"
        );
        let (mut slowest, mut least) = (u32::MAX, f64::MAX);
        for second in 0..8 {
            show.run(1.0, true, |_| {}).await?;
            let now = show.pair.outbound().await?;
            let fps = now.pictures - before.pictures;
            slowest = slowest.min(fps);
            if second >= 4 {
                least = least.min(now.kbps);
            }
            line += &format!(" {fps} fps at {:.0}", now.kbps);
            before = now;
        }
        println!("{line}");
        results.push((late, slowest, least));
    }
    let (late, slowest, least) = results[1];
    ensure!(
        late >= 350.0,
        "The target fell below the floor to {late:.0}"
    );
    ensure!(slowest >= 15, "The picture fell to {slowest} a second");
    ensure!(
        least >= 1500.0,
        "Seconds later the target was still {least:.0}"
    );
    Ok(())
}

/// A 1440p share to one viewer whose line carried 6 Mbit/s and more, for the floor it then
/// has (see [`pace`]) and for the one every line has. `bad` is what happens to the line,
/// second by second; what comes out is, for each second of motion after it, the pictures
/// the viewer got and the target.
async fn after_a_good_spell(
    higher: bool,
    still: f64,
    bad: impl Fn(&Weather, f64),
    lasts: f64,
    seconds: u32,
) -> Result<Vec<(u64, f64)>> {
    let factory = test_factory();
    let size = (2560, 1440);
    let quality = crate::streaming::publishing::Preset::Quality.quality();
    let audio = NativeAudioSource::new(AudioSourceOptions::default(), 48000, 2, 0);
    let relay = Relay::new();
    let weather = relay.weather.clone();
    weather.delay_ms.store(15, Ordering::Relaxed);
    let mut pair = Pair::join(&factory, &audio, quality, true, true, Some(relay)).await?;
    let start = Instant::now();
    pair.sender.line.usual_floor = !higher;
    let mut show = Show {
        pair,
        audio,
        quality,
        reel: reel(size),
        pictures: Pictures::new(frame_interval(quality), start),
        start,
        tick: 0,
        follows: Some(size.0 * size.1),
        read: start,
    };
    show.run(8.0, true, |_| {}).await?;
    let good = show.pair.outbound().await?.kbps;
    ensure!(good > 4200.0, "The line only came to {good:.0} kbit/s");
    show.run(still, false, |_| {}).await?;
    show.run(lasts, false, |at| bad(&weather, at)).await?;
    let mut seen = Vec::new();
    let shown = |pair: &Pair| pair.surface.latest().map_or(0, |frame| frame.sequence);
    let mut before = shown(&show.pair);
    for _ in 0..seconds {
        show.run(1.0, true, |_| {}).await?;
        let now = shown(&show.pair);
        seen.push((now - before, show.pair.outbound().await?.kbps));
        before = now;
    }
    let sender = &show.pair.sender;
    println!(
        "higher floor {higher}: {good:.0} kbit/s before; then {:?}, {:?}, {:?}",
        seen.iter()
            .map(|(fps, kbps)| format!("{fps} at {kbps:.0}"))
            .collect::<Vec<_>>(),
        sender.reading,
        sender.line.limits(quality),
    );
    Ok(seen)
}

/// The estimate falls for a few late packets on a line that is fine: the higher floor
/// keeps what the picture needs.
#[test]
#[ignore = "Native codec/UDP integration over a simulated line, about 25 s; no capture or server"]
fn late_packets_leave_a_large_picture_what_it_needs() -> Result<()> {
    let [_, higher] = both(|higher| {
        let late = |weather: &Weather, at: f64| {
            let late = if at < 0.6 { at } else { (1.2 - at).max(0.0) } * 500.0;
            weather.delay_ms.store(15 + late as u64, Ordering::Relaxed);
        };
        after_a_good_spell(higher, 6.0, late, 1.2, 8)
    })?;
    let least = higher
        .iter()
        .map(|(_, kbps)| *kbps)
        .fold(f64::MAX, f64::min);
    ensure!(least > 1700.0, "The target fell to {least:.0}");
    Ok(())
}

/// The line really gets worse, to less than the higher floor: that must not cost the
/// viewer much more of the picture than the usual one does.
#[test]
#[ignore = "Native codec/UDP integration over a simulated line, about 30 s; no capture or server"]
fn a_good_line_that_gets_worse_loses_its_higher_floor() -> Result<()> {
    let seen = both(|higher| {
        let worse = |weather: &Weather, _: f64| weather.kbps.store(1200, Ordering::Relaxed);
        after_a_good_spell(higher, 0.0, worse, 0.1, 18)
    })?;
    let got = seen.map(|seen| seen.iter().map(|(fps, _)| *fps).sum::<u64>());
    println!("Pictures in 18 s: {got:?}");
    ensure!(got[1] * 10 >= got[0] * 8, "The higher floor cost pictures");
    Ok(())
}

/// A graphics card encodes only so many videos at once. Whoever watches beyond that gets
/// their picture from the processor instead.
#[tokio::test]
#[ignore = "Uses the graphics card's encoder for about 20 s; generated pixels only, no capture or server"]
async fn viewers_beyond_the_encoders_limit_still_get_a_picture() -> Result<()> {
    let factory = test_factory();
    if !video_codecs(&factory, true)
        .iter()
        .any(|codec| codec.mime_type.eq_ignore_ascii_case("video/AV1"))
    {
        println!("No AV1 encoder here");
        return Ok(());
    }
    let quality = Quality::default();
    let audio = NativeAudioSource::new(AudioSourceOptions::default(), 48000, 2, 0);
    let mut pairs = Vec::new();
    for _ in 0..14 {
        pairs.push(Pair::join(&factory, &audio, quality, true, true, None).await?);
    }
    // As the graphics card makes them for its encoder, and the other one has to take them.
    let reel: Vec<_> = reel((640, 360))
        .iter()
        .map(|picture| {
            let from = picture.0.to_i420();
            let mut to = NV12Buffer::new(640, 360);
            let stride = from.strides().0 as usize;
            let own = to.strides().0 as usize;
            let (y, uv) = to.data_mut();
            for (row, line) in y.chunks_mut(own).enumerate() {
                line[..640].copy_from_slice(&from.data().0[row * stride..][..640]);
            }
            uv.fill(128);
            Shared::new(Box::new(to))
        })
        .collect();
    let start = Instant::now();
    let mut tick = frame_tick(quality);
    let mut count = 0;
    while start.elapsed() < Duration::from_secs(8) {
        tick.tick().await;
        count += 1;
        let mut picture = VideoFrame::new(
            VideoRotation::VideoRotation0,
            reel[count % reel.len()].clone(),
        );
        picture.timestamp_us = start.elapsed().as_micros() as i64;
        for pair in &mut pairs {
            pair.sender.video.capture_frame(&picture);
            pair.drain()?;
        }
    }
    let mut encoders = Vec::new();
    for (viewer, pair) in pairs.iter().enumerate() {
        let sent = pair.outbound().await?;
        let shown = pair.surface.picture().map_or(0, |(frame, _)| frame.width);
        ensure!(
            shown == 640 && sent.pictures > 150,
            "Viewer {} got {} pictures",
            viewer + 1,
            sent.pictures
        );
        encoders.push(sent.encoder);
    }
    println!("Fourteen viewers at once, all with a picture, from {encoders:?}");
    Ok(())
}

/// A line that really carries only so much: what a struggling viewer gets, and that the
/// one beside them on a good line loses nothing by it.
#[tokio::test]
#[ignore = "Native codec/UDP integration over a simulated line, about 50 s; no capture or server"]
async fn a_weak_line_changes_one_viewers_picture_alone() -> Result<()> {
    let factory = test_factory();
    let size = (1280_u32, 720_u32);
    let reel = reel(size);
    for struggle in Struggle::ALL {
        let quality = Quality {
            struggle,
            ..Quality::default()
        };
        let audio = NativeAudioSource::new(AudioSourceOptions::default(), 48000, 2, 0);
        let relay = Relay::new();
        let weather = relay.weather.clone();
        let mut weak = Pair::join(&factory, &audio, quality, false, true, Some(relay)).await?;
        let mut good = Pair::join(&factory, &audio, quality, false, true, None).await?;
        weather.kbps.store(400, Ordering::Relaxed);
        let clock = Instant::now();
        let mut tick = tokio::time::interval(frame_interval(quality));
        let mut read = Instant::now();
        let mut count = 0;
        let mut seen = Vec::new();
        while clock.elapsed() < Duration::from_secs(24) {
            tick.tick().await;
            count += 1;
            let mut picture = VideoFrame::new(
                VideoRotation::VideoRotation0,
                reel[count % reel.len()].clone(),
            );
            picture.timestamp_us = clock.elapsed().as_micros() as i64;
            for pair in [&mut weak, &mut good] {
                pair.sender.video.capture_frame(&picture);
                pair.drain()?;
            }
            if read.elapsed() >= VIEWER_STATS {
                read = Instant::now();
                for pair in [&mut weak, &mut good] {
                    pair.follow(quality, size.0 * size.1).await?;
                }
                seen.push((weak.outbound().await?, good.outbound().await?));
            }
        }
        // Over the last 12 s: a weak line's frame rate swings between 5 and 30 from one
        // reading to the next.
        let last = seen.len() - 1;
        let fps = |of: fn(&(Outbound, Outbound)) -> &Outbound| {
            f64::from(of(&seen[last]).pictures - of(&seen[last - 6]).pictures) / 12.0
        };
        let (weak_fps, good_fps) = (fps(|seen| &seen.0), fps(|seen| &seen.1));
        let (weak_now, good_now) = &seen[last];
        println!(
            "{}: weak line {weak_fps} fps, {} wide, target {:.0}, {:?}; good line {good_fps} fps, {} wide",
            struggle.label(),
            weak_now.width,
            weak_now.kbps,
            weak.sender.line.limits(quality),
            good_now.width,
        );
        ensure!(
            good_fps > 25.0 && good_now.width == 1280,
            "The good line lost something"
        );
        match struggle {
            Struggle::Sharpness => ensure!(weak_now.width == 1280 && weak_fps < 20.0),
            Struggle::Smoothness => ensure!(weak_now.width < 1280 && weak_fps > 15.0),
        }
    }
    Ok(())
}
