use super::*;
use crate::streaming::draw::{Act, Kind, Lets, Point, wire};
use crate::streaming::publish_media::PeerKey;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    FindWindowExW, GWL_EXSTYLE, GetForegroundWindow, GetWindowLongW, GetWindowRect,
    GetWindowThreadProcessId, IsWindow, IsWindowVisible, SW_MINIMIZE, SW_RESTORE, SendMessageW,
    ShowWindow, WS_EX_TOPMOST, WS_OVERLAPPEDWINDOW, WS_VISIBLE, WindowFromPoint,
};

#[link(name = "user32")]
unsafe extern "system" {
    fn CreateDesktopW(
        name: *const u16,
        device: *const u16,
        mode: *const u8,
        flags: u32,
        access: u32,
        security: *const u8,
    ) -> HANDLE;
    fn SetThreadDesktop(desktop: HANDLE) -> i32;
    fn CloseDesktop(desktop: HANDLE) -> i32;
}

/// Runs `test` on a desktop nobody sees, so no window of it shows anywhere.
fn unseen(test: impl FnOnce() + Send + 'static) {
    const ALL: u32 = 0x1000_0000;
    std::thread::spawn(move || {
        // SAFETY: a desktop of this thread's own, which has no windows yet.
        let desktop = unsafe {
            let desktop = CreateDesktopW(w!("fs-drawings"), null(), null(), 0, ALL, null());
            assert!(!desktop.is_null() && SetThreadDesktop(desktop) != 0);
            SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            desktop as usize
        };
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(test));
        // SAFETY: opened above; it goes once this thread is over.
        unsafe { CloseDesktop(desktop as HANDLE) };
        if let Err(panic) = result {
            std::panic::resume_unwind(panic);
        }
    })
    .join()
    .unwrap();
}

/// Somebody else's window, as far as the overlay can tell.
fn window(at: [i32; 4]) -> HWND {
    // SAFETY: a plain window of a class Windows brings along.
    let window = unsafe {
        CreateWindowExW(
            0,
            w!("Static"),
            w!("Game"),
            WS_OVERLAPPEDWINDOW | WS_VISIBLE,
            at[0],
            at[1],
            at[2],
            at[3],
            null_mut(),
            null_mut(),
            null_mut(),
            null(),
        )
    };
    assert!(!window.is_null());
    window
}

const PETER: PeerKey = PeerKey {
    client: 5,
    serial: 1,
};

fn canvas(in_picture: bool) -> Arc<Canvas> {
    let lets = Lets {
        offered: true,
        open: true,
    };
    let canvas = Canvas::new(lets, in_picture);
    canvas.expect(PETER, "Peter");
    let mut packet = Vec::new();
    wire::hello(&mut packet, true);
    canvas.heard(PETER, &packet);
    canvas
}

fn draws(canvas: &Canvas, acts: &[Act]) {
    let mut packet = Vec::new();
    for act in acts {
        act.write(&mut packet);
    }
    canvas.heard(PETER, &packet);
}

fn a_line(id: u16, points: &[(f32, f32)]) -> Act {
    Act::Line {
        id,
        begins: true,
        fades: false,
        points: points.iter().map(|(x, y)| Point::new(*x, *y)).collect(),
    }
}

fn rect_of(window: HWND) -> Rect {
    let mut rect = RECT::default();
    // SAFETY: plain out value.
    assert_ne!(unsafe { GetWindowRect(window, &mut rect) }, 0);
    [rect.left, rect.top, rect.right, rect.bottom]
}

fn above(window: HWND) -> HWND {
    // SAFETY: a window that is gone has none before it.
    unsafe { GetWindow(window, GW_HWNDPREV) }
}

#[test]
#[ignore = "Makes windows, on a desktop nobody sees"]
fn marks_lie_directly_above_a_shared_window_and_nothing_notices_them() {
    unseen(|| {
        let game = window([200, 150, 900, 600]);
        // Something else covers a part of it.
        let other = window([700, 400, 600, 400]);
        let canvas = canvas(false);
        let mut overlay = Overlay::new(Target::Window(game as u64));
        // SAFETY: asks which window has the keyboard.
        let foreground = unsafe { GetForegroundWindow() };
        let show = |overlay: &mut Overlay| {
            let now = Instant::now();
            overlay.show(&canvas.look(now), now)
        };
        assert_eq!(show(&mut overlay), None, "nothing to show, nothing to do");
        assert!(overlay.sheet.is_none() && overlay.pins.is_empty());

        draws(&canvas, &[a_line(1, &[(0.25, 0.25), (0.5, 0.5)])]);
        let wait = show(&mut overlay).expect("a shared window may move");
        assert!(wait <= FOLLOW);
        let sheet = overlay.sheet.as_ref().unwrap();
        let (lines, name) = (sheet.pane.0, overlay.pins[0].pane.0);
        let at = |overlay: &Overlay| {
            let sheet = overlay.sheet.as_ref().unwrap().rect;
            let place = overlay.target.place().unwrap();
            [
                place[0] + sheet[0],
                place[1] + sheet[1],
                place[0] + sheet[2],
                place[1] + sheet[3],
            ]
        };
        assert_eq!(rect_of(lines), at(&overlay));
        // SAFETY: questions about windows of this thread.
        unsafe {
            assert_ne!(IsWindowVisible(lines), 0);
            let style = GetWindowLongW(lines, GWL_EXSTYLE) as u32;
            let never = WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_LAYERED;
            assert_eq!(style & never, never);
            assert_eq!(
                style & WS_EX_TOPMOST,
                0,
                "only as high as the shared window"
            );
            assert_eq!(
                GetForegroundWindow(),
                foreground,
                "the keyboard stays where it was"
            );
            // The mouse is told to look below. Which window it finds can only be asked on the
            // desktop that is in front.
            let through = HTTRANSPARENT as LRESULT;
            assert_eq!(SendMessageW(lines, WM_NCHITTEST, 0, 0), through);
            assert_eq!(SendMessageW(name, WM_NCHITTEST, 0, 0), through);
        }
        // The game, its lines, the name, and then what covers them all.
        assert_eq!(
            [above(game), above(lines), above(name)],
            [lines, name, other]
        );
        show(&mut overlay);
        assert_eq!(
            [above(game), above(lines), above(name)],
            [lines, name, other]
        );

        // The game comes to the front and moves: the marks go with it.
        // SAFETY: a window of this thread.
        unsafe { SetWindowPos(game, HWND_TOP, 40, 30, 1000, 700, SWP_NOACTIVATE) };
        assert_ne!(above(game), lines);
        show(&mut overlay);
        let sheet = overlay.sheet.as_ref().unwrap();
        let (lines, name) = (sheet.pane.0, overlay.pins[0].pane.0);
        assert_eq!([above(game), above(lines)], [lines, name]);
        assert_eq!(rect_of(lines), at(&overlay));

        // SAFETY: as above.
        unsafe { ShowWindow(game, SW_MINIMIZE) };
        assert_eq!(
            show(&mut overlay),
            Some(GLANCE),
            "looked for until it's back"
        );
        // SAFETY: asks whether they are still there.
        unsafe { assert_eq!(IsWindow(lines) + IsWindow(name), 0) };
        // SAFETY: as above.
        unsafe { ShowWindow(game, SW_RESTORE) };
        show(&mut overlay);
        assert!(overlay.sheet.is_some());

        canvas.clear();
        assert_eq!(show(&mut overlay), None);
        assert!(
            overlay.sheet.is_none() && overlay.pins.is_empty(),
            "no window is left"
        );
        // SAFETY: made by this thread.
        unsafe {
            DestroyWindow(game);
            DestroyWindow(other);
        }
        draws(&canvas, &[a_line(2, &[(0.1, 0.1)])]);
        assert_eq!(show(&mut overlay), Some(GLANCE), "closed");
        assert!(overlay.sheet.is_none());
    });
}

/// The process a window belongs to.
fn process(window: HWND) -> u32 {
    let mut process = 0;
    // SAFETY: a plain out value; it stays as it is for a window that is gone.
    unsafe { GetWindowThreadProcessId(window, &mut process) };
    process
}

/// All that a share shows on a real screen, by its own thread: the mouse finds what lies below
/// a mark, the keyboard stays where it was, and a capture has the mark in its picture, which is
/// how every viewer comes to see it.
#[test]
#[ignore = "Shows a word on the real screen for a moment and captures that"]
fn on_the_real_screen_clicks_go_through_and_a_capture_has_the_marks() {
    use crate::streaming::wgc::{self, screen_rect};
    // SAFETY: only this thread is affected.
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let ours = || {
        let mut last = null_mut();
        let all = std::iter::from_fn(|| {
            // SAFETY: both names end in a zero; a window that is gone ends the search.
            last = unsafe { FindWindowExW(null_mut(), last, w!("FlexspeakDrawings"), null()) };
            (!last.is_null()).then_some(last)
        });
        all.filter(|window| process(*window) == std::process::id())
            .count()
    };
    // The main screen begins where the desktop does.
    let main = |id: &u64| screen_rect(*id).is_some_and(|rect| rect[..2] == [0, 0]);
    let id = (0..16).find(main).expect("a main screen");
    let [.., w, h] = screen_rect(id).unwrap();
    let canvas = canvas(true);
    attach(&canvas, &SourceKind::Screen(Some(id)));

    // On the plate, left of the words, where there is nothing but its colour.
    let at = Point::new(0.86, 0.9);
    let [x, y] = at.on([w as f32, h as f32]);
    let [beside, _] = size::around(size::words(h as f32));
    let spot = [(x - beside * 0.5) as i32, y as i32];
    // SAFETY: asks which window the mouse would find there.
    let found = || unsafe {
        WindowFromPoint(POINT {
            x: spot[0],
            y: spot[1],
        })
    };
    let (target, often) = (wgc::Target::Screen(id), Duration::from_millis(5));
    let mut capture = wgc::Capture::open(target, (w as u32, h as u32), often, false).unwrap();
    // How long it takes until pictures of the screen have the mark there, or no longer.
    let mut until = |marked: bool| {
        let started = Instant::now();
        while started.elapsed() < Duration::from_secs(2) {
            if let Some(picture) = capture.poll().unwrap() {
                let i420 = picture.buffer.to_i420();
                let ((sy, su, sv), (y, u, v)) = (i420.strides(), i420.data());
                let [x, line] = spot.map(|v| v as usize);
                let is = [
                    y[line * sy as usize + x],
                    u[line / 2 * su as usize + x / 2],
                    v[line / 2 * sv as usize + x / 2],
                ];
                // The first viewer's orange.
                let same = |(is, wanted): (u8, u8)| is.abs_diff(wanted) < 16;
                if is.into_iter().zip([164, 67, 176]).all(same) == marked {
                    return Some(started.elapsed());
                }
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        None
    };
    until(false).expect("a picture without a mark");
    let before = found();
    assert_eq!(ours(), 0, "no window without a mark");
    let text = "Flexspeak".to_owned();
    draws(&canvas, &[Act::Words { id: 1, at, text }]);
    let after = until(true).expect("the mark is in the picture");
    println!("in a picture of the screen {after:?} after it came");
    assert_eq!(ours(), 1);
    assert_eq!(found(), before, "a click goes where it went before");
    // SAFETY: asks which window has the keyboard.
    let keyboard = unsafe { GetForegroundWindow() };
    assert_ne!(process(keyboard), std::process::id());
    canvas.clear();
    let after = until(false).expect("the mark goes from the picture");
    println!("gone from it {after:?} after it was cleared");
    assert_eq!(ours(), 0, "and its window with it");
}

/// What of a screen each pane covers, for a full look at it. Left in the folder named by
/// `FS_DRAWINGS`, if there is one.
#[test]
#[ignore = "Makes windows, on a desktop nobody sees"]
fn marks_on_a_screen_look_as_they_should() {
    unseen(|| {
        let canvas = canvas(true);
        let anna = PeerKey {
            client: 6,
            serial: 1,
        };
        canvas.expect(anna, "Anna-Lena");
        let mut packet = Vec::new();
        wire::hello(&mut packet, true);
        let turn = |n: usize| n as f32 / 40.0 * std::f32::consts::TAU;
        let circle: Vec<_> = (0..=40)
            .map(|n| (0.7 + 0.09 * turn(n).cos(), 0.35 + 0.16 * turn(n).sin()))
            .collect();
        a_line(1, &circle).write(&mut packet);
        Act::Point {
            count: 1,
            at: Point::new(0.97, 0.6),
        }
        .write(&mut packet);
        canvas.heard(anna, &packet);
        let wave: Vec<_> = (0..60)
            .map(|n| {
                let x = n as f32 / 60.0;
                (0.1 + 0.3 * x, 0.55 + 0.1 * (x * 12.0).sin())
            })
            .collect();
        draws(
            &canvas,
            &[
                a_line(1, &wave),
                a_line(2, &[(0.3, 0.2), (0.45, 0.32)]),
                a_line(3, &[(0.45, 0.32), (0.41, 0.31)]),
                a_line(4, &[(0.45, 0.32), (0.435, 0.27)]),
                Act::Words {
                    id: 5,
                    at: Point::new(0.12, 0.2),
                    text: "hier links rein, dann hoch 👈 ÄÖ gjpq".into(),
                },
                Act::Ring {
                    at: Point::new(0.55, 0.7),
                },
            ],
        );
        std::thread::sleep(Duration::from_millis(330));
        let mut overlay = Overlay::new(Target::Screen(0));
        let started = Instant::now();
        let shown = canvas.look(started);
        assert!(
            shown
                .marks
                .iter()
                .any(|m| matches!(m.kind, Kind::Ring { .. }))
        );
        assert_eq!(overlay.show(&shown, started), Some(FRAME), "a ring moves");
        println!("shown after {:?}", started.elapsed());
        let place = overlay.target.place().unwrap();
        let sheet = overlay.sheet.as_ref().unwrap();
        // SAFETY: a window of this thread.
        let style = unsafe { GetWindowLongW(sheet.pane.0, GWL_EXSTYLE) } as u32;
        assert_ne!(style & WS_EX_TOPMOST, 0);
        assert_eq!(overlay.pins.len(), 2);
        let Some(folder) = std::env::var_os("FS_DRAWINGS") else {
            return;
        };
        let (w, h) = (place[2] - place[0], place[3] - place[1]);
        let mut picture = image::RgbaImage::from_fn(w as u32, h as u32, |x, y| {
            let light = (x * 150 / w as u32 + y * 90 / h as u32) as u8;
            let tile = if (x / 60 + y / 60) % 2 == 0 { 8 } else { 0 };
            image::Rgba([light / 2 + tile, light + tile, light / 3 + 40 + tile, 255])
        });
        let mut lay = |image: &mut Image, at: [i32; 2]| {
            let width = image.width;
            for (n, pixel) in image.pixels().iter().enumerate() {
                let (x, y) = (at[0] + n as i32 % width, at[1] + n as i32 / width);
                if x < 0 || y < 0 || x >= w || y >= h {
                    continue;
                }
                let under = &mut picture.get_pixel_mut(x as u32, y as u32).0;
                let [b, g, r, a] = pixel.to_le_bytes();
                for (under, over) in under.iter_mut().zip([r, g, b]) {
                    *under = (u32::from(*under) * u32::from(255 - a) / 255) as u8 + over;
                }
            }
        };
        let sheet = overlay.sheet.as_mut().unwrap();
        let at = [sheet.rect[0], sheet.rect[1]];
        lay(&mut sheet.image, at);
        for pin in &mut overlay.pins {
            let (on, _) = pin.shown.unwrap();
            lay(&mut pin.image, [on[0] - place[0], on[1] - place[1]]);
        }
        let path = std::path::Path::new(&folder).join("overlay.png");
        picture.save(&path).unwrap();
        println!("{} pixels wide in {}", w, path.display());
    });
}
