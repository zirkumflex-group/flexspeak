use std::time::Duration;

use super::*;
use crate::streaming::draw::{Area, PeerKey, Point};

/// A sheet you may draw on, as it is once a share has let you.
fn sheet() -> Sheet {
    let sheet = Sheet::default();
    sheet.set(true, None);
    sheet.begin(1);
    let canvas = draw::Canvas::new(
        draw::Lets {
            offered: true,
            open: true,
        },
        false,
    );
    let you = PeerKey {
        client: 1,
        serial: 1,
    };
    canvas.expect(you, "You");
    let hello = sheet.take(1);
    canvas.heard(you, &hello.marks);
    for packet in canvas.take() {
        sheet.heard(1, &packet.marks);
    }
    assert!(sheet.terms().is_some_and(|terms| terms.open));
    sheet
}

const PICTURE: [f32; 2] = [960.0, 540.0];

fn line(sheet: &Sheet, from: [f32; 2], steps: usize) {
    sheet.begin_line(Point::new(from[0], from[1]), false);
    for n in 1..=steps {
        let turn = n as f32 * 0.35;
        let at = [from[0] + n as f32 * 0.012, from[1] + turn.sin() * 0.08];
        sheet.line_to(Point::new(at[0], at[1]), PICTURE);
    }
    sheet.end_line();
}

#[test]
fn a_new_line_costs_the_gpu_only_its_own_strokes() {
    let sheet = sheet();
    line(&sheet, [0.1, 0.2], 30);
    line(&sheet, [0.1, 0.5], 30);
    let mut strokes = Strokes::default();
    let now = Instant::now();
    strokes.follow(0, &sheet, PICTURE, now);
    let two = strokes.bytes.clone();
    assert_eq!(two.len() % STROKE, 0);
    assert!(strokes.count() > 100, "{}", strokes.count());

    // Handed over, then nothing happens: nothing is written again.
    strokes.kept = two.len();
    strokes.follow(0, &sheet, PICTURE, now);
    assert_eq!((strokes.kept, &strokes.bytes), (two.len(), &two));

    line(&sheet, [0.1, 0.8], 10);
    strokes.follow(0, &sheet, PICTURE, now);
    assert_eq!(strokes.kept, two.len(), "the first two stay where they are");
    assert_eq!(strokes.bytes[..two.len()], two);
    assert!(strokes.bytes.len() > two.len());

    // Taken away again, only what came after it is sent once more.
    sheet.undo();
    strokes.follow(0, &sheet, PICTURE, now);
    assert_eq!(strokes.bytes, two);

    // Shown at another size, every stroke lies elsewhere.
    strokes.follow(0, &sheet, [480.0, 270.0], now);
    assert_eq!(strokes.kept, 0);
    assert_ne!(strokes.bytes, two);
}

#[test]
fn strokes_are_made_again_only_when_something_looks_different() {
    let sheet = sheet();
    let mut strokes = Strokes::default();
    let start = Instant::now();
    strokes.follow(0, &sheet, PICTURE, start);
    let of = |sheet: &Sheet| (0, sheet.changes(), PICTURE);
    let later = start + Duration::from_secs(60);
    assert!(!strokes.stale(of(&sheet), later), "an empty picture");

    line(&sheet, [0.1, 0.2], 5);
    assert!(strokes.stale(of(&sheet), start));
    strokes.follow(0, &sheet, PICTURE, start);
    // Your own pointer goes after a while, and isn't among them anyway.
    strokes.follow(0, &sheet, PICTURE, later);
    assert!(!strokes.stale(of(&sheet), later + Duration::from_secs(60)));

    // A click's ring moves until it is gone.
    sheet.ring(Point::new(0.5, 0.5));
    let now = Instant::now();
    strokes.follow(0, &sheet, PICTURE, now);
    assert_eq!(strokes.next, Some(Next::Now));
    assert!(strokes.stale(of(&sheet), now));
    let gone = now + Duration::from_secs(5);
    strokes.follow(0, &sheet, PICTURE, gone);
    assert_eq!(strokes.next, Some(Next::Never));
}

/// A picture lies in the middle of its box, as `video.wgsl` puts it there.
#[test]
fn marks_lie_where_the_picture_does() {
    assert_eq!(
        fitted((1920, 1080), [960.0, 540.0]),
        [0.0, 0.0, 960.0, 540.0]
    );
    assert_eq!(
        fitted((1920, 1080), [960.0, 740.0]),
        [0.0, 100.0, 960.0, 540.0]
    );
    assert_eq!(
        fitted((400, 400), [600.0, 200.0]),
        [200.0, 0.0, 200.0, 200.0]
    );
}

/// What the GPU makes of `strokes` on a dark target this large, as RGBA.
fn painted(
    device: &rune::render::Gpu,
    gpu: &mut Gpu,
    place: &mut Place,
    [w, h]: [u32; 2],
) -> Vec<u8> {
    let (device, queue) = (&device.device, &device.queue);
    place.upload(device, queue);
    let format = gpu::TextureFormat::Rgba8Unorm;
    let target = device.create_texture(&gpu::TextureDescriptor {
        label: None,
        size: gpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: gpu::TextureDimension::D2,
        format,
        usage: gpu::TextureUsages::RENDER_ATTACHMENT | gpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    let view = target.create_view(&Default::default());
    let mut pass = encoder.begin_render_pass(&gpu::RenderPassDescriptor {
        label: None,
        color_attachments: &[Some(gpu::RenderPassColorAttachment {
            view: &view,
            depth_slice: None,
            resolve_target: None,
            ops: gpu::Operations {
                load: gpu::LoadOp::Clear(gpu::Color::TRANSPARENT),
                store: gpu::StoreOp::Store,
            },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    let at = [place.at[0], place.at[1], 0.0, 0.0];
    let whole = [0.0, 0.0, w as f32, h as f32];
    let placed = placed(at, whole, [0; 4], [w as f32, h as f32, 1.0, 1.0]);
    gpu.paint(device, &mut pass, place, format, placed);
    drop(pass);
    let pitch = (w * 4).next_multiple_of(gpu::COPY_BYTES_PER_ROW_ALIGNMENT);
    let pixels = device.create_buffer(&gpu::BufferDescriptor {
        label: None,
        size: u64::from(pitch * h),
        usage: gpu::BufferUsages::MAP_READ | gpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    encoder.copy_texture_to_buffer(
        target.as_image_copy(),
        gpu::TexelCopyBufferInfo {
            buffer: &pixels,
            layout: gpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(pitch),
                rows_per_image: None,
            },
        },
        target.size(),
    );
    queue.submit([encoder.finish()]);
    pixels.map_async(gpu::MapMode::Read, .., |mapped| mapped.unwrap());
    device.poll(gpu::PollType::wait_indefinitely()).unwrap();
    let rows = pixels.get_mapped_range(..).unwrap().to_vec();
    let rows = rows.chunks(pitch as usize);
    rows.flat_map(|row| &row[..w as usize * 4])
        .copied()
        .collect()
}

/// A line has to look the same on the shared screen, where the processor paints it, and in the
/// window of whoever draws it: there it lies exactly over the one in the picture.
#[test]
#[ignore = "Draws on the GPU"]
fn the_gpu_paints_what_the_processor_does() {
    let device = rune::render::Gpu::try_with_features(
        rune::render::Gpu::instance(),
        None,
        gpu::Features::empty(),
    )
    .unwrap();
    println!("{}", rune::describe_gpu(&device.device));
    gpu::register_wgsl_compiler();
    device
        .device
        .on_uncaptured_error(Arc::new(|error: gpu::Error| panic!("{error}")));

    let sheet = sheet();
    line(&sheet, [0.1, 0.2], 60);
    line(&sheet, [0.1, 0.35], 60);
    sheet.begin_line(Point::new(0.9, 0.9), false);
    sheet.end_line();
    sheet.ring(Point::new(0.3, 0.7));
    let now = Instant::now() + Duration::from_millis(300);
    let mut place = Place {
        at: [20.0, 10.0],
        ..Default::default()
    };
    place.strokes.follow(0, &sheet, PICTURE, now);

    let started = Instant::now();
    let mut gpu = Gpu::new(&device.device, &device.queue);
    gpu.add_format(&device.device, gpu::TextureFormat::Rgba8Unorm);
    println!("built in {:.1} ms", started.elapsed().as_secs_f64() * 1e3);
    let size = [1000, 560];
    let on_gpu = painted(&device, &mut gpu, &mut place, size);

    let mut pixels = vec![0_u32; (size[0] * size[1]) as usize];
    let mut area = Area {
        pixels: &mut pixels,
        width: size[0] as usize,
        origin: [-20, -10],
    };
    let whole = area.rect();
    let mut dabs = Vec::new();
    sheet.look(now, |board| {
        for mark in &board.person(ME).unwrap().marks {
            draw::dabs(&mut dabs, mark, PICTURE, now);
        }
    });
    dabs.iter().for_each(|dab| area.dab(dab, whole));

    let (mut most, mut covered) = (0, 0);
    for (n, (gpu, cpu)) in on_gpu.chunks(4).zip(&pixels).enumerate() {
        let [b, g, r, a] = cpu.to_le_bytes();
        covered += u32::from(a > 0);
        for (gpu, cpu) in gpu.iter().zip([r, g, b, a]) {
            let differ = gpu.abs_diff(cpu);
            let (x, y) = (n as u32 % size[0], n as u32 / size[0]);
            assert!(differ <= 4, "{gpu} and {cpu} at {x}, {y}");
            most = most.max(differ);
        }
    }
    println!("{covered} pixels painted, {most} of 255 apart at most");
    assert!(covered > 5_000, "{covered}");
}
