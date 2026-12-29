//! Pictures on their way to the encoder, and the preview of them.

use super::*;

/// Sharing a still screen sends the same picture again and again, which must not draw
/// the window again; a picture that came too soon after the last still has to show.
#[test]
fn preview_shows_every_change_and_nothing_twice() {
    let surface = Arc::new(Surface::default());
    let mut preview = Preview::new(surface.clone(), surface.begin());
    surface.set_shown(true);
    assert!(preview.due(), "a new preview needs a picture");
    assert!(!preview.due(), "the screen hasn't changed");
    preview.last = None;
    assert!(!preview.due(), "the screen still hasn't changed");
    preview.behind = true;
    assert!(preview.due());
    preview.behind = true;
    assert!(!preview.due(), "the last picture has only just been shown");
    preview.last = Instant::now().checked_sub(PREVIEW_FRAME);
    assert!(preview.due(), "the change shows once it is due");

    let picture = Shared::new(Box::new(NV12Buffer::new(6, 4)));
    preview.show(&picture);
    let (frame, shown) = surface.picture().expect("a picture");
    assert_eq!((frame.width, frame.height), (6, 4));
    let PlaneData::Nv12([(y, sy), (uv, suv)]) = shown.planes() else {
        panic!("the encoder's picture is shown as it is");
    };
    assert!(y.len() >= sy * 3 + 6 && uv.len() >= suv + 6);
}

const HD: (u32, u32) = (1280, 720);

#[test]
fn capture_conversion_preserves_bgra_channels_padding_and_bounds() {
    let mut pixels = vec![0_u8; 24 * 4];
    for row in pixels.as_chunks_mut::<24>().0 {
        for pixel in row[..16].as_chunks_mut::<4>().0 {
            pixel.copy_from_slice(&[0, 0, 255, 255]);
        }
    }
    let buffer = video_buffer(&pixels, 24, 4, 4, HD).unwrap();
    let (y, u, v) = buffer.data();
    assert!(y[0] > 60 && y[0] < 100);
    assert!(v[0] > 200 && u[0] < 130, "Red must not become blue");
    assert!(video_buffer(&pixels[..5], 24, 4, 4, HD).is_err());
    assert!(video_buffer(&pixels, 2, 4, 4, HD).is_err());
    assert!(video_buffer(&pixels, 24, -1, 4, HD).is_err());
    let pixels = vec![128; 1920 * 1080 * 4];
    let scaled = video_buffer(&pixels, 1920 * 4, 1920, 1080, HD).unwrap();
    assert_eq!((scaled.width(), scaled.height()), (1280, 720));
    let full = video_buffer(
        &pixels,
        1920 * 4,
        1920,
        1080,
        super::super::super::super::publishing::Preset::Quality
            .quality()
            .max_size(),
    );
    assert_eq!(
        full.map(|b| (b.width(), b.height())).unwrap(),
        (1920, 1080),
        "never enlarged"
    );
    let performance = video_buffer(
        &pixels,
        1920 * 4,
        1920,
        1080,
        super::super::super::super::publishing::Preset::Performance
            .quality()
            .max_size(),
    );
    assert_eq!(
        performance.map(|b| (b.width(), b.height())).unwrap(),
        (1280, 720)
    );
}

#[cfg(target_os = "windows")]
#[test]
fn a_camera_picture_is_copied_as_it_is_past_its_row_padding() {
    use super::super::super::super::camera::Planes;
    // 5×3 with padded rows: odd sizes round the colour planes up to 3×2.
    let plane = |row: usize, rows: usize, stride: usize, base: u8| -> Vec<u8> {
        let mut bytes = vec![255; stride * rows];
        for line in 0..rows {
            for column in 0..row {
                bytes[line * stride + column] = base + (line * row + column) as u8;
            }
        }
        bytes
    };
    let (y, u, v) = (plane(5, 3, 8, 0), plane(3, 2, 4, 100), plane(3, 2, 6, 200));
    let planes = Planes {
        data: [&y, &u, &v],
        strides: [8, 4, 6],
        width: 5,
        height: 3,
    };
    let buffer = video_buffer_from_planes(&planes, HD, &mut None).unwrap();
    assert_eq!((buffer.width(), buffer.height()), (5, 3));
    let (sy, su, sv) = buffer.strides();
    let (by, bu, bv) = buffer.data();
    for (got, stride, row, rows, base) in [
        (by, sy as usize, 5, 3, 0_u8),
        (bu, su as usize, 3, 2, 100),
        (bv, sv as usize, 3, 2, 200),
    ] {
        for line in 0..rows {
            let want: Vec<u8> = (0..row).map(|c| base + (line * row + c) as u8).collect();
            assert_eq!(&got[line * stride..][..row], want);
        }
    }
    // A plane too short for its size is refused, not read past.
    let short = Planes {
        data: [&y[..10], &u, &v],
        ..planes
    };
    assert!(video_buffer_from_planes(&short, HD, &mut None).is_err());
    // Larger than the share allows, it is scaled down like a captured screen.
    let big = vec![128; 1920 * 1080];
    let chroma = vec![128; 960 * 540];
    let scaled = video_buffer_from_planes(
        &Planes {
            data: [&big, &chroma, &chroma],
            strides: [1920, 960, 960],
            width: 1920,
            height: 1080,
        },
        HD,
        &mut None,
    )
    .unwrap();
    assert_eq!((scaled.width(), scaled.height()), (1280, 720));
}
