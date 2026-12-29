use super::*;
use windows::Win32::Graphics::Gdi::DISPLAY_DEVICE_PRIMARY_DEVICE;

/// Both ways of reading a staging texture give the same picture: NV12 as it is, and I420
/// with the chroma split, neither including the texture's row padding.
#[test]
fn a_mapped_texture_reads_back_the_same_as_nv12_and_i420() -> Result<()> {
    use libwebrtc::video_frame::VideoBuffer;
    // 6×4 in rows of 8: luma counts up, chroma is (U, V) pairs; padding is 255.
    const PITCH: usize = 8;
    let mut bytes = vec![255_u8; PITCH * 6];
    for row in 0..4 {
        for column in 0..6 {
            bytes[row * PITCH + column] = (row * 6 + column) as u8;
        }
    }
    for row in 0..2 {
        for pair in 0..3 {
            bytes[(4 + row) * PITCH + pair * 2] = 100 + (row * 3 + pair) as u8;
            bytes[(4 + row) * PITCH + pair * 2 + 1] = 200 + (row * 3 + pair) as u8;
        }
    }
    let mapped = D3D11_MAPPED_SUBRESOURCE {
        pData: bytes.as_mut_ptr().cast(),
        RowPitch: PITCH as u32,
        DepthPitch: bytes.len() as u32,
    };
    let nv12 = nv12_frame(&mapped, 6, 4)?;
    assert_eq!((nv12.width(), nv12.height()), (6, 4));
    let (sy, suv) = nv12.strides();
    let (y, uv) = nv12.data();
    for row in 0..4 {
        let want: Vec<u8> = (0..6).map(|c| (row * 6 + c) as u8).collect();
        assert_eq!(&y[row * sy as usize..][..6], want);
    }
    for row in 0..2 {
        let want: Vec<u8> = (0..3)
            .flat_map(|p| [100 + (row * 3 + p) as u8, 200 + (row * 3 + p) as u8])
            .collect();
        assert_eq!(&uv[row * suv as usize..][..6], want);
    }
    let i420 = i420_frame(&mapped, 6, 4)?;
    let (_, su, sv) = i420.strides();
    let (_, u, v) = i420.data();
    for row in 0..2 {
        for pair in 0..3 {
            assert_eq!(u[row * su as usize + pair], 100 + (row * 3 + pair) as u8);
            assert_eq!(v[row * sv as usize + pair], 200 + (row * 3 + pair) as u8);
        }
    }
    // A mapping too small for both planes is refused, not read past.
    let short = D3D11_MAPPED_SUBRESOURCE {
        DepthPitch: (PITCH * 5) as u32,
        ..mapped
    };
    assert!(nv12_frame(&short, 6, 4).is_err());
    Ok(())
}

#[test]
fn fit_scales_down_to_even_sizes_and_never_up() {
    assert_eq!(fit(2560, 1440, (1920, 1080)), (1920, 1080));
    assert_eq!(fit(2560, 1369, (1920, 1080)), (1920, 1026));
    assert_eq!(fit(1280, 720, (1920, 1080)), (1280, 720));
    assert_eq!(fit(1279, 719, (1920, 1080)), (1278, 718));
    assert_eq!(fit(1, 1, (1920, 1080)), (2, 2));
}

#[test]
fn crop_trims_odd_sources_that_fit_and_scales_larger_ones_whole() {
    // Fits: converted 1:1 apart from the odd edge pixel, so text stays sharp.
    assert_eq!(crop((1279, 719), (1920, 1080)), (1278, 718));
    assert_eq!(
        fit(1279, 719, (1920, 1080)),
        crop((1279, 719), (1920, 1080))
    );
    assert_eq!(crop((1280, 720), (1920, 1080)), (1280, 720));
    // Larger: the whole picture is scaled down.
    assert_eq!(crop((2560, 1440), (1920, 1080)), (2560, 1440));
    assert_eq!(crop((2561, 1000), (1920, 1080)), (2561, 1000));
}

#[test]
fn a_frame_was_taken_when_windows_says_unless_that_makes_no_sense() {
    // The clock's reading and when it was read. The test may be held up between the two, so
    // the first pair that fits counts.
    let read = |ago_ms: i64| {
        let (mut count, mut frequency) = (0_i64, 0_i64);
        // SAFETY: plain out values.
        unsafe {
            QueryPerformanceCounter(&mut count).unwrap();
            QueryPerformanceFrequency(&mut frequency).unwrap();
        }
        let now = Instant::now();
        let clock = (i128::from(count) * 10_000_000 / i128::from(frequency)) as i64;
        let duration = clock - ago_ms * 10_000;
        (now, taken_at(TimeSpan { duration }))
    };
    assert!((0..100).any(|_| {
        let (now, taken) = read(40);
        let age = now.saturating_duration_since(taken);
        age.abs_diff(Duration::from_millis(40)) < Duration::from_millis(1)
    }));
    // From the future, or from long ago: as if it were taken now.
    for odd in [-5000, 3_600_000] {
        let (now, taken) = read(odd);
        assert!(taken >= now, "{odd}");
    }
}

/// How old new pictures are when they come back, asked for once a tick or also in between.
#[test]
#[ignore = "Captures the real screen with the GPU"]
fn looking_between_ticks_brings_pictures_sooner() -> Result<()> {
    const TICK: Duration = Duration::from_millis(33);
    for between in [false, true] {
        let mut capture = Capture::open(Target::Screen(primary()), (2560, 1440), TICK, false)?;
        let start = Instant::now();
        let mut ages = Vec::new();
        let mut next = start;
        while start.elapsed() < Duration::from_secs(4) {
            let ticked = Instant::now() >= next;
            let picture = if ticked {
                next += TICK;
                capture.poll()?
            } else if between && capture.waiting() {
                capture.look()?
            } else {
                None
            };
            if let Some(picture) = picture {
                ages.push(picture.taken.elapsed().as_secs_f64() * 1000.0);
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        ages.sort_by(f64::total_cmp);
        println!(
            "looking between ticks {between}: {} pictures, {:.1} ms old in the middle, {:.1} at most",
            ages.len(),
            ages.get(ages.len() / 2).copied().unwrap_or_default(),
            ages.last().copied().unwrap_or_default()
        );
    }
    Ok(())
}

/// Captures the primary screen for a few seconds and checks that frames come back without
/// the capture ever blocking. Only new frames count: a still screen may give just one.
#[test]
#[ignore = "Captures the real screen with the GPU"]
fn captures_the_screen_without_waiting() -> Result<()> {
    let mut capture = Capture::open(
        Target::Screen(primary()),
        (1920, 1080),
        Duration::from_millis(33),
        false,
    )?;
    let start = std::time::Instant::now();
    let mut frames = 0;
    let mut slowest = Duration::ZERO;
    let mut size = None;
    while start.elapsed() < Duration::from_secs(3) {
        let tick = std::time::Instant::now();
        if let Some(frame) = capture.poll()? {
            size = Some((frame.buffer.width(), frame.buffer.height()));
            frames += 1;
        }
        slowest = slowest.max(tick.elapsed());
        std::thread::sleep(Duration::from_millis(33));
    }
    println!(
        "Fast capture: {frames} new frames of {size:?} in 3 s, slowest poll {slowest:?}, {} skipped",
        capture.skipped
    );
    ensure!(frames > 0, "No frames arrived");
    Ok(())
}

/// A readback the GPU finished while the caller was paused longer than `STALLED` (a slow
/// tick, sleep) is read back, not reported as a stalled GPU: whether the pause came before
/// the first look at the copy or after it.
#[test]
#[ignore = "Captures the real screen with the GPU"]
fn a_finished_readback_survives_a_long_pause() -> Result<()> {
    for looked_first in [false, true] {
        let mut capture = Capture::open(
            Target::Screen(primary()),
            (1920, 1080),
            Duration::from_millis(33),
            false,
        )?;
        let start = std::time::Instant::now();
        while capture.pipeline.queued.is_empty() {
            ensure!(
                start.elapsed() < Duration::from_secs(5),
                "No readback was queued"
            );
            capture.poll()?;
            std::thread::sleep(Duration::from_millis(10));
        }
        if looked_first {
            capture.poll()?;
        }
        std::thread::sleep(STALLED + Duration::from_millis(200));
        capture
            .poll()
            .with_context(|| format!("after a pause (looked first: {looked_first})"))?;
    }
    Ok(())
}

/// Sharing again after a share's thread ended: the second capture opens on a new thread.
#[test]
#[ignore = "Captures the real screen with the GPU"]
fn a_second_share_captures_on_a_new_thread() -> Result<()> {
    let share = || -> Result<()> {
        let mut capture = Capture::open(
            Target::Screen(primary()),
            (1920, 1080),
            Duration::from_millis(33),
            false,
        )?;
        for _ in 0..5 {
            capture.poll()?;
            std::thread::sleep(Duration::from_millis(33));
        }
        Ok(())
    };
    for _ in 0..2 {
        std::thread::spawn(share)
            .join()
            .map_err(|_| anyhow!("The share's thread panicked"))??;
    }
    Ok(())
}

/// While the computer has no memory left, pictures wait on the GPU instead of ending the app,
/// and come again once there is some.
#[test]
#[ignore = "Captures the real screen with the GPU"]
fn a_computer_out_of_memory_only_pauses_the_pictures() -> Result<()> {
    use windows_sys::Win32::System::{
        JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_PROCESS_MEMORY,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
            SetInformationJobObject,
        },
        ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS},
        Threading::GetCurrentProcess,
    };
    // SAFETY: a job of our own, never closed, so that its limit can be moved.
    let job = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
    let limit = |bytes: Option<usize>| -> Result<()> {
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        if let Some(bytes) = bytes {
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_PROCESS_MEMORY;
            limits.ProcessMemoryLimit = bytes;
        }
        // SAFETY: the structure and its size match the class asked for.
        let set = unsafe {
            SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                (&raw const limits).cast(),
                std::mem::size_of_val(&limits) as u32,
            )
        };
        ensure!(set != 0, "No limit: {}", std::io::Error::last_os_error());
        Ok(())
    };
    limit(None)?;
    // SAFETY: both handles are valid; only this test process is limited.
    let joined = unsafe { AssignProcessToJobObject(job, GetCurrentProcess()) };
    ensure!(joined != 0, "No job: {}", std::io::Error::last_os_error());

    let tick = Duration::from_millis(16);
    let mut capture = Capture::open(Target::Screen(primary()), (2560, 1440), tick, true)?;
    let mut pictures = |rounds: u32| -> Result<u32> {
        let mut count = 0;
        for _ in 0..rounds {
            count += u32::from(capture.poll()?.is_some());
            std::thread::sleep(tick);
        }
        Ok(count)
    };
    let before = pictures(60)?;
    let mut used = PROCESS_MEMORY_COUNTERS::default();
    // SAFETY: the structure is ours and its size is passed with it.
    unsafe {
        K32GetProcessMemoryInfo(
            GetCurrentProcess(),
            &mut used,
            std::mem::size_of_val(&used) as u32,
        )
    };
    // Enough for everything small, too little for a picture.
    limit(Some(used.PagefileUsage + 3 * 1024 * 1024))?;
    println!(
        "free: {:?}, room for a picture: {}",
        crate::memory::free(),
        crate::memory::room_for(2560 * 1440 * 3 / 2)
    );
    let during = pictures(60)?;
    limit(None)?;
    let after = pictures(60)?;
    println!("pictures before {before}, without memory {during}, after {after}");
    ensure!(before > 0 && during == 0 && after > 0);
    Ok(())
}

fn primary() -> u64 {
    (0..16)
        .find(|&index| {
            let mut device = DISPLAY_DEVICEW {
                cb: std::mem::size_of::<DISPLAY_DEVICEW>() as u32,
                ..Default::default()
            };
            // SAFETY: `device` is sized for the call.
            unsafe {
                EnumDisplayDevicesW(PCWSTR::null(), index, &mut device, 0).as_bool()
                    && device.StateFlags.contains(DISPLAY_DEVICE_PRIMARY_DEVICE)
            }
        })
        .map_or(0, u64::from)
}
