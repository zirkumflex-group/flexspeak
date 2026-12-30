//! Opening the window, or drawing a picture of one for the previews.

use rune::{AppSpec, El, el};

use super::dispatch::dispatch;
use super::keys::{on_key, on_key_capture};
use super::polling::{on_close_request, on_quit, poll, setup};
use super::theme::Theme;
use super::{fx, scenes, view};
use crate::{App, Message};

/// A one-point speck of frosted glass in the canvas colour, for the first frame only. The
/// renderer builds its blur pipelines the first time it draws one, which froze the window for
/// a moment when Settings first opened; drawn here, launch absorbs that wait instead. The fade
/// makes it a layer, as Settings is while it opens, which has a pipeline of its own.
pub(super) fn blur_warm_up(t: &Theme) -> El {
    el().key("blur-warm-up")
        .absolute(0.0, 0.0)
        .size(1.0, 1.0)
        .opacity(0.5)
        .fill(t.canvas)
        .a11y_hidden()
        .child(el().size(1.0, 1.0).backdrop_blur(1.0).fill(t.canvas))
}

/// How this launch opens the window.
pub struct Launch {
    /// Open where the window was when it last closed; previews keep their own size.
    pub restore_place: bool,
    /// Start in the notification area, as Start Minimized asks at sign-in.
    pub minimized: bool,
}

/// The window starts hidden in the tray; read once by `App::new`.
pub static STARTED_HIDDEN: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// Opens the window and runs until the app quits.
pub fn run(launch: Launch) {
    rune::prewarm_gpu();
    // Wayland app id and X11 class: desktops match it to flexspeak.desktop and its icon.
    rune::set_app_id("flexspeak");
    let spec = AppSpec::<App> {
        min_size: Some(crate::MIN_SIZE),
        setup: Some(setup),
        poll: Some(poll),
        on_key: Some(on_key),
        scenes: if tooling() { scenes::for_launch() } else { &[] },
        ..AppSpec::new("Flexspeak", (1180.0, 790.0), placeholder, view)
    };
    let saved = launch
        .restore_place
        .then(crate::settings::path)
        .and_then(Result::ok)
        .and_then(|path| crate::settings::load(&path).ok().flatten());
    let place = saved
        .as_ref()
        .and_then(|saved| saved.window)
        .filter(|place| {
            crate::window_place::usable(place) && crate::window_place::on_screen(place)
        });
    if place.is_some_and(|place| place.maximized) {
        crate::window_place::maximize_when_shown();
    }
    // Hidden only with a tray icon to come back from.
    let hidden = launch.minimized
        && crate::tray::SUPPORTED
        && !saved.is_some_and(|saved| saved.appearance.hide_tray_icon);
    STARTED_HIDDEN.store(hidden, std::sync::atomic::Ordering::Relaxed);
    let app = rune::App::new(spec);
    let handle = app.handle();
    app.init(move || App::new(Some(handle)))
        // macOS: the header is the titlebar. The traffic lights sit centred in its 52 pt band
        // and only `window_drag` regions move the window, so header controls stay clickable.
        .chrome(rune::Chrome {
            full_size_content: true,
            traffic_lights: Some((20.0, 19.0)),
            drag_regions: true,
        })
        .window_options({
            let mut options = rune::WindowOptions::default()
                .borderless(cfg!(windows))
                .visible(!hidden);
            options.position = place.map(|place| (place.x, place.y));
            options.physical_size = place.map(|place| (place.width, place.height));
            options
        })
        .compositor(fx::Effects::default())
        // A clicked notification: the window comes forward as it does from the tray.
        .on_open_url(|s, link, tx| {
            if let Some(handle) = &s.handle {
                handle.open();
            }
            dispatch(s, tx, Message::OpenNotice(link.to_owned()));
        })
        .keep_running()
        .on_key_capture(on_key_capture)
        .on_close_request(on_close_request)
        .on_quit(on_quit)
        .run();
}

/// `AppSpec` needs an `init`; the real state comes from `App::init`, which has the handle.
pub(super) fn placeholder() -> App {
    App::with_devices(crate::audio::Devices::default(), None)
}

/// This run renders a still with `--snap`, so entrance animations start settled.
pub fn snapping() -> bool {
    static SNAP: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *SNAP.get_or_init(|| std::env::args().any(|arg| arg == "--snap"))
}

/// This run is Rune's tooling (`--snap`, `--scene`, `--tree`, …), beside the real client. Its
/// state is often a made-up scene, so it writes none of the client's files and fetches no
/// file a scene's made-up link names.
pub fn tooling() -> bool {
    static TOOLING: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *TOOLING.get_or_init(|| std::env::args().skip(1).any(|arg| is_tool_flag(&arg)))
}

/// This run draws into files (`--snap`, `--strip`, …), and no window shows. It makes no sound,
/// and waits for what a window would fill in a moment later.
pub fn headless() -> bool {
    static HEADLESS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *HEADLESS.get_or_init(|| std::env::args().skip(1).any(|arg| opens_no_window(&arg)))
}

/// `--scene` opens its scene in a window, which `--size` and the like only describe.
fn opens_no_window(arg: &str) -> bool {
    is_tool_flag(arg) && !matches!(arg, "--scene" | "--size" | "--scale" | "--at")
}

/// The window size a headless run asks for with `--size WxH`, so a single frame lays out
/// against it before any layout has reported the real size.
pub fn requested_size() -> Option<(f32, f32)> {
    parse_size(&value_of("--size")?)
}

/// What this launch was given after `flag`.
pub fn value_of(flag: &str) -> Option<String> {
    let mut args = std::env::args().skip_while(|arg| arg != flag);
    args.nth(1)
}

fn parse_size(value: &str) -> Option<(f32, f32)> {
    let (w, h) = value.split_once(['x', 'X'])?;
    let size = (w.trim().parse().ok()?, h.trim().parse().ok()?);
    (size.0 > 0.0 && size.1 > 0.0).then_some(size)
}

#[cfg(test)]
#[test]
fn a_scene_by_itself_opens_a_window() {
    for arg in ["--scene", "--size", "--scale", "monster-usual"] {
        assert!(!opens_no_window(arg), "{arg}");
    }
    for arg in ["--snap", "--strip", "--script", "--tree", "--list-scenes"] {
        assert!(opens_no_window(arg), "{arg}");
    }
}

#[cfg(test)]
#[test]
fn a_requested_size_is_read_as_width_by_height() {
    assert_eq!(parse_size("760x560"), Some((760.0, 560.0)));
    assert_eq!(parse_size("760"), None);
    assert_eq!(parse_size("0x5"), None);
}

/// Flags handled by Rune's headless tooling rather than the app.
pub fn is_tool_flag(arg: &str) -> bool {
    matches!(
        arg,
        "--snap"
            | "--scene"
            | "--list-scenes"
            | "--tree"
            | "--script"
            | "--trace"
            | "--frames"
            | "--video"
            | "--size"
            | "--scale"
            | "--at"
            | "--out"
            | "--strip"
    )
}
