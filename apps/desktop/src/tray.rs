//! Flexspeak's icon in the Windows notification area or the macOS menu bar, as TeamSpeak has
//! one: a ring while your microphone is open that lights up while you talk, a struck
//! microphone while muted and struck headphones while deafened, or the app's badge while no
//! server is connected, be it that one is on its way. It stands for every server you are on: the ring shows as long as one of
//! them can hear you. A dot on it says that messages for you came in while the window was away,
//! on whichever server. A click brings the window forward; the menu mutes and deafens on the
//! server on screen, disconnects it, shows or quits.
//!
//! Windows uses Rune's own tray. macOS stays on the `tray-icon` crate: Rune's tray opens its
//! menu on a secondary click there, where a menu bar item opens on any click. Linux has none
//! yet; Rune's tray could give it one (StatusNotifierItem), but nobody has tried it there.
#![cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]

use std::sync::atomic::{AtomicBool, Ordering};

use crate::ui::icons;

/// Whether this platform has a tray icon at all.
pub const SUPPORTED: bool = cfg!(any(windows, target_os = "macos"));

/// Set by `main` for a real run, so headless scenes and tests never put an icon on screen.
static ALLOWED: AtomicBool = AtomicBool::new(false);

pub fn allow() {
    ALLOWED.store(true, Ordering::Release);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum State {
    Offline,
    /// The first connection to a server is being made.
    Connecting,
    /// A lost connection waits for the next attempt to make it again.
    Lost,
    /// That attempt.
    Reconnecting,
    Open,
    Talking,
    Muted,
    Deafened,
}

impl State {
    #[cfg(test)]
    pub const ALL: [State; 8] = [
        State::Offline,
        State::Connecting,
        State::Lost,
        State::Reconnecting,
        State::Open,
        State::Talking,
        State::Muted,
        State::Deafened,
    ];

    fn label(self) -> &'static str {
        match self {
            State::Offline => "Not connected",
            State::Connecting => "Connecting",
            State::Lost => "Connection lost",
            State::Reconnecting => "Reconnecting",
            State::Open => "Microphone on",
            State::Talking => "Talking",
            State::Muted => "Microphone muted",
            State::Deafened => "Deafened",
        }
    }
}

/// What the icon, its tooltip and its menu show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Status {
    pub state: State,
    /// The servers that hear you, or all you are on while none does, or those on their way;
    /// empty while there is none.
    pub server: String,
    /// The server on screen, which the menu's items are about, where there are others.
    pub shown: Option<String>,
    /// Whether there is one to leave, connected or on its way.
    pub leavable: bool,
    /// Whether its microphone and sound can be switched yet, and how they are.
    pub switchable: bool,
    pub muted: bool,
    pub deafened: bool,
    /// Messages for you that came since the window was last in front.
    pub unread: u32,
}

impl Status {
    pub fn tooltip(&self) -> String {
        let mut text = String::from("Flexspeak · ");
        match self.unread {
            0 => {}
            1 => text.push_str("1 new message for you · "),
            count => text.push_str(&format!("{} new messages for you · ", count.min(999))),
        }
        text.push_str(self.state.label());
        match self.state {
            State::Offline => return text,
            State::Connecting | State::Reconnecting => text.push_str(" to "),
            _ => text.push_str(" · "),
        }
        // Windows keeps 127 characters of a tooltip.
        text.extend(self.server.chars().take(60));
        text
    }

    /// What the menu's first items say: mute, deafen and disconnect. They name the server they
    /// are about where there are several.
    fn labels(&self) -> [String; 3] {
        let about = |does: &str, joint: &str| match &self.shown {
            Some(server) => {
                let server: String = server.chars().take(40).collect();
                format!("{does} {joint} {server}")
            }
            None => does.to_owned(),
        };
        [
            about("Mute Microphone", "on"),
            about("Deafen", "on"),
            about("Disconnect", "From"),
        ]
    }

    /// The parts the icon shows.
    fn icon(&self) -> (State, bool) {
        (self.state, self.unread > 0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Show,
    Mute,
    Deafen,
    Disconnect,
    Quit,
}

/// Colours for the taskbar or menu bar behind the icon, not the app's theme: the default
/// themes' status colours, the glyph as grey as the tree's, and the dot as private messages
/// are in the chat.
struct Ink {
    glyph: &'static str,
    good: &'static str,
    poor: &'static str,
    unread: &'static str,
}

fn ink(dark: bool) -> Ink {
    if dark {
        Ink {
            glyph: "#c9c9cf",
            good: "#6fdc9a",
            poor: "#ff7a8a",
            unread: "#d2a8ff",
        }
    } else {
        Ink {
            glyph: "#55555c",
            good: "#1c9354",
            poor: "#d43d55",
            unread: "#8a3fd1",
        }
    }
}

/// An icon's SVG body with its `currentColor` replaced and its strokes a little heavier, so
/// they hold up at 16 px.
fn paint(icon: &rune::Icon, color: &str, weight: &str) -> String {
    icon.body
        .replace("currentColor", color)
        .replace(
            r#"stroke-width="2.6""#,
            &format!(r#"stroke-width="{weight}""#),
        )
        .replace(
            r#"stroke-width="2""#,
            &format!(r#"stroke-width="{weight}""#),
        )
}

/// The icon for `state` on a dark or light taskbar, as a 24 × 24 SVG, with a dot in the corner
/// while something for you is `unread`.
pub fn svg(state: State, dark: bool, unread: bool) -> String {
    let ink = ink(dark);
    let body = match state {
        State::Offline | State::Connecting | State::Lost | State::Reconnecting if !unread => {
            return include_str!("../assets/icon/flexspeak.svg").to_owned();
        }
        // The badge is drawn 1024 units wide.
        State::Offline | State::Connecting | State::Lost | State::Reconnecting => format!(
            r#"<g transform="scale(0.0234375)">{}</g>"#,
            include_str!("../assets/icon/flexspeak.svg")
        ),
        State::Open => format!(
            r#"<circle cx="12" cy="12" r="6.6" fill="none" stroke="{}" stroke-width="2.6"/>"#,
            ink.glyph
        ),
        State::Talking => format!(
            r#"<defs><radialGradient id="glow"><stop offset="0.45" stop-color="{good}" stop-opacity="0.55"/><stop offset="1" stop-color="{good}" stop-opacity="0"/></radialGradient></defs><circle cx="12" cy="12" r="12" fill="url(#glow)"/><circle cx="12" cy="12" r="7.9" fill="{good}"/>"#,
            good = ink.good
        ),
        State::Muted => {
            paint(&icons::MIC_OFF_GLYPH, ink.glyph, "2.4") + &paint(&icons::STRIKE, ink.poor, "2.9")
        }
        State::Deafened => {
            paint(&icons::HEADPHONE_OFF_GLYPH, ink.glyph, "2.4")
                + &paint(&icons::STRIKE, ink.poor, "2.9")
        }
    };
    // The dot stands clear of the glyph, whatever colour the taskbar behind them is.
    let body = if unread {
        format!(
            r#"<defs><mask id="clear" maskUnits="userSpaceOnUse" x="0" y="0" width="24" height="24"><rect width="24" height="24" fill="white"/><circle cx="19" cy="5" r="6.3" fill="black"/></mask></defs><g mask="url(#clear)">{body}</g><circle cx="19" cy="5" r="4.7" fill="{}"/>"#,
            ink.unread
        )
    } else {
        body
    };
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24">{body}</svg>"#
    )
}

/// The icon as straight RGBA, `size` pixels square.
pub fn pixels((state, unread): (State, bool), dark: bool, size: u32) -> Vec<u8> {
    let size = size.max(1);
    let bytes = size as usize * size as usize * 4;
    let options = rune::SvgRasterOptions::new(size);
    match rune::svg_rgba_with_options(svg(state, dark, unread).as_bytes(), &options) {
        Ok((width, height, rgba)) if (width, height) == (size, size) => rgba,
        _ => vec![0; bytes],
    }
}

/// Shows `status` in the tray, adding the icon if needed, or removes it for `None`. Call on
/// the UI thread. `actions` is asked for a handler only when the icon is first added.
#[cfg(any(windows, target_os = "macos"))]
pub fn sync<F>(status: Option<Status>, actions: impl FnOnce() -> Option<F>)
where
    F: Fn(Action) + Send + Sync + 'static,
{
    if !ALLOWED.load(Ordering::Acquire) {
        return;
    }
    native::sync(status, actions);
}

#[cfg(not(any(windows, target_os = "macos")))]
pub fn sync<F>(_: Option<Status>, _: impl FnOnce() -> Option<F>)
where
    F: Fn(Action) + Send + Sync + 'static,
{
}

/// Windows: Rune's tray, which keeps the icon on a thread of its own, puts it back when
/// Explorer restarts and takes it off the taskbar as the app quits.
#[cfg(windows)]
mod native {
    use std::{
        cell::RefCell,
        time::{Duration, Instant},
    };

    use rune::{Tray, TrayEvent, TrayIcon, TrayItem, TraySpec};

    use super::{Action, State, Status, pixels};

    /// How often the taskbar's light or dark mode is read again.
    const APPEARANCE_CHECK: Duration = Duration::from_secs(2);

    struct Live {
        tray: Tray,
        shown: Status,
        dark: bool,
        checked_at: Instant,
    }

    thread_local! {
        /// Made, changed and dropped on the UI thread.
        static TRAY: RefCell<Option<Live>> = const { RefCell::new(None) };
    }

    pub(super) fn sync<F>(status: Option<Status>, actions: impl FnOnce() -> Option<F>)
    where
        F: Fn(Action) + Send + Sync + 'static,
    {
        TRAY.with_borrow_mut(|tray| {
            let Some(status) = status else {
                // Dropping it takes the icon off the taskbar.
                *tray = None;
                return;
            };
            match tray {
                Some(live) => live.show(status),
                None => {
                    if let Some(actions) = actions() {
                        match Live::new(status, actions) {
                            Ok(live) => *tray = Some(live),
                            Err(error) => tracing::warn!("Tray icon not shown: {error}"),
                        }
                    }
                }
            }
        });
    }

    fn icon(shown: (State, bool), dark: bool) -> TrayIcon {
        let size = size();
        TrayIcon::rgba(size, size, pixels(shown, dark, size))
    }

    /// The notification area's icon size at the system's scale: 16 px at 100%, 32 at 200%.
    fn size() -> u32 {
        use windows_sys::Win32::UI::{
            HiDpi::{GetDpiForSystem, GetSystemMetricsForDpi},
            WindowsAndMessaging::SM_CXSMICON,
        };
        // SAFETY: Both calls only read system metrics.
        let size = unsafe { GetSystemMetricsForDpi(SM_CXSMICON, GetDpiForSystem()) };
        u32::try_from(size)
            .ok()
            .filter(|&size| size >= 16)
            .unwrap_or(16)
    }

    /// Whether the icon sits on a dark taskbar: Windows' "Windows mode" in Colours, which can
    /// differ from the app mode.
    fn dark() -> bool {
        use windows_sys::Win32::System::Registry::{
            HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW,
        };
        let key =
            windows_sys::core::w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
        let value = windows_sys::core::w!("SystemUsesLightTheme");
        let mut light: u32 = 0;
        let mut size = std::mem::size_of::<u32>() as u32;
        // SAFETY: The key and value names are NUL-terminated and `light` holds one DWORD.
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                key,
                value,
                RRF_RT_REG_DWORD,
                std::ptr::null_mut(),
                (&mut light as *mut u32).cast(),
                &mut size,
            )
        };
        // Without the value, Windows' taskbar is dark.
        status != 0 || light == 0
    }

    /// The menu a right click opens. The ticks and greyed items are part of it, so it is
    /// made again whenever they change.
    pub(super) fn menu(status: &Status) -> Vec<TrayItem> {
        let [mute, deafen, disconnect] = status.labels();
        vec![
            TrayItem::check("mute", mute, status.muted).enabled(status.switchable),
            TrayItem::check("deafen", deafen, status.deafened).enabled(status.switchable),
            TrayItem::action("disconnect", disconnect).enabled(status.leavable),
            TrayItem::Separator,
            TrayItem::action("show", "Show Flexspeak"),
            TrayItem::action("quit", "Quit Flexspeak"),
        ]
    }

    /// What a click on the icon or a pick from its menu asks for.
    pub(super) fn action(event: &TrayEvent) -> Option<Action> {
        match event {
            TrayEvent::Activate { .. } => Some(Action::Show),
            TrayEvent::Menu(id) => match id.as_str() {
                "mute" => Some(Action::Mute),
                "deafen" => Some(Action::Deafen),
                "disconnect" => Some(Action::Disconnect),
                "show" => Some(Action::Show),
                "quit" => Some(Action::Quit),
                _ => None,
            },
            _ => None,
        }
    }

    impl Live {
        fn new(
            status: Status,
            actions: impl Fn(Action) + Send + Sync + 'static,
        ) -> Result<Self, String> {
            let dark = dark();
            let spec = TraySpec::new("flexspeak", "Flexspeak", icon(status.icon(), dark))
                .tooltip(status.tooltip())
                .menu(menu(&status));
            // Runs on the tray's own thread.
            let tray = Tray::new(spec, move |event| {
                if let Some(action) = action(&event) {
                    actions(action);
                }
            })
            .map_err(|error| error.to_string())?;
            Ok(Self {
                tray,
                shown: status,
                dark,
                checked_at: Instant::now(),
            })
        }

        fn show(&mut self, status: Status) {
            let now = Instant::now();
            let mut dark = self.dark;
            if now.saturating_duration_since(self.checked_at) >= APPEARANCE_CHECK {
                self.checked_at = now;
                dark = self::dark();
            }
            if (status.icon() != self.shown.icon() || dark != self.dark)
                && let Err(error) = self.tray.set_icon(icon(status.icon(), dark))
            {
                tracing::debug!("Tray icon not updated: {error}");
            }
            self.dark = dark;
            if status == self.shown {
                return;
            }
            if status.tooltip() != self.shown.tooltip() {
                self.tray.set_tooltip(status.tooltip());
            }
            self.tray.set_menu(menu(&status));
            self.shown = status;
        }
    }
}

/// macOS: the `tray-icon` crate, whose menu opens on a click as the menu bar's items do.
#[cfg(target_os = "macos")]
mod native {
    use std::{
        cell::RefCell,
        sync::Arc,
        time::{Duration, Instant},
    };

    use tray_icon::{
        Icon, TrayIcon, TrayIconBuilder,
        menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem},
    };

    use super::{Action, State, Status, pixels};

    /// How often the menu bar's light or dark mode is read again.
    const APPEARANCE_CHECK: Duration = Duration::from_secs(2);

    struct Live {
        icon: TrayIcon,
        mute: CheckMenuItem,
        deafen: CheckMenuItem,
        disconnect: MenuItem,
        shown: Status,
        dark: bool,
        checked_at: Instant,
    }

    thread_local! {
        /// The tray's types aren't `Send`; they stay on the UI thread that made them.
        static TRAY: RefCell<Option<Live>> = const { RefCell::new(None) };
    }

    pub(super) fn sync<F>(status: Option<Status>, actions: impl FnOnce() -> Option<F>)
    where
        F: Fn(Action) + Send + Sync + 'static,
    {
        TRAY.with_borrow_mut(|tray| {
            let Some(status) = status else {
                // Dropping it takes the icon off the menu bar.
                *tray = None;
                return;
            };
            match tray {
                Some(live) => live.show(status),
                None => {
                    if let Some(actions) = actions() {
                        match Live::new(status, actions) {
                            Ok(live) => *tray = Some(live),
                            Err(error) => tracing::warn!("Tray icon not shown: {error}"),
                        }
                    }
                }
            }
        });
    }

    fn icon(shown: (State, bool), dark: bool) -> Option<Icon> {
        let size = size();
        Icon::from_rgba(pixels(shown, dark, size), size, size).ok()
    }

    /// The menu bar draws its icons 18 pt tall; two pixels a point for Retina screens.
    fn size() -> u32 {
        36
    }

    fn dark() -> bool {
        crate::system_appearance::is_dark().unwrap_or(true)
    }

    impl Live {
        fn new(
            status: Status,
            actions: impl Fn(Action) + Send + Sync + 'static,
        ) -> Result<Self, String> {
            let dark = super::native::dark();
            let labels = status.labels();
            let switches = status.switchable;
            let mute = CheckMenuItem::with_id("mute", &labels[0], switches, status.muted, None);
            let deafen =
                CheckMenuItem::with_id("deafen", &labels[1], switches, status.deafened, None);
            let menu = Menu::new();
            let separator = PredefinedMenuItem::separator();
            let disconnect = MenuItem::with_id("disconnect", &labels[2], status.leavable, None);
            let show = MenuItem::with_id("show", "Show Flexspeak", true, None);
            let quit = MenuItem::with_id("quit", "Quit Flexspeak", true, None);
            menu.append_items(&[&mute, &deafen, &disconnect, &separator, &show, &quit])
                .map_err(|error| error.to_string())?;
            MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
                let action = match event.id.0.as_str() {
                    "mute" => Action::Mute,
                    "deafen" => Action::Deafen,
                    "disconnect" => Action::Disconnect,
                    "show" => Action::Show,
                    "quit" => Action::Quit,
                    _ => return,
                };
                actions(action);
            })));
            let mut builder = TrayIconBuilder::new()
                .with_id("flexspeak")
                .with_tooltip(status.tooltip())
                .with_menu(Box::new(menu))
                .with_menu_on_left_click(true);
            if let Some(icon) = icon(status.icon(), dark) {
                builder = builder.with_icon(icon);
            }
            let icon = builder.build().map_err(|error| error.to_string())?;
            Ok(Self {
                icon,
                mute,
                deafen,
                disconnect,
                shown: status,
                dark,
                checked_at: Instant::now(),
            })
        }

        fn show(&mut self, status: Status) {
            let now = Instant::now();
            let mut dark = self.dark;
            if now.saturating_duration_since(self.checked_at) >= APPEARANCE_CHECK {
                self.checked_at = now;
                dark = super::native::dark();
            }
            if (status.icon() != self.shown.icon() || dark != self.dark)
                && let Err(error) = self.icon.set_icon(icon(status.icon(), dark))
            {
                tracing::debug!("Tray icon not updated: {error}");
            }
            if status.tooltip() != self.shown.tooltip() {
                let _ = self.icon.set_tooltip(Some(status.tooltip()));
            }
            // A click ticks a check item by itself; set both to what's true every time.
            let labels = status.labels();
            if labels != self.shown.labels() {
                self.mute.set_text(&labels[0]);
                self.deafen.set_text(&labels[1]);
                self.disconnect.set_text(&labels[2]);
            }
            self.mute.set_enabled(status.switchable);
            self.deafen.set_enabled(status.switchable);
            self.disconnect.set_enabled(status.leavable);
            self.mute.set_checked(status.muted);
            self.deafen.set_checked(status.deafened);
            self.shown = status;
            self.dark = dark;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_state_draws_something_opaque_at_tray_sizes() {
        for state in State::ALL {
            for (dark, unread) in [(false, false), (true, false), (false, true), (true, true)] {
                for size in [16, 20, 24, 32, 36] {
                    let rgba = pixels((state, unread), dark, size);
                    assert_eq!(rgba.len(), size as usize * size as usize * 4);
                    let opaque = rgba
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .filter(|p| p[3] > 200)
                        .count();
                    assert!(opaque > 8, "{state:?} at {size} px is nearly empty");
                }
            }
        }
    }

    #[test]
    fn only_the_strike_is_red() {
        let rgba = pixels((State::Muted, false), true, 32);
        let red = rgba
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|p| p[3] > 200 && p[0] > 200 && p[1] < 160)
            .count();
        let grey = rgba
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|p| p[3] > 200 && p[0].abs_diff(p[1]) < 12)
            .count();
        assert!(red > 10 && grey > 10, "red {red}, grey {grey}");
    }

    #[test]
    fn a_dot_stands_in_the_corner_while_something_for_you_is_unread() {
        let corner = |state, unread| {
            let rgba = pixels((state, unread), true, 24);
            let at = (5 * 24 + 18) * 4;
            <[u8; 4]>::try_from(&rgba[at..at + 4]).unwrap()
        };
        for state in State::ALL {
            let [r, g, b, a] = corner(state, true);
            assert_eq!([r, g, b, a], [0xd2, 0xa8, 0xff, 0xff], "{state:?}");
            assert_ne!(corner(state, false), [r, g, b, a], "{state:?}");
        }
    }

    #[test]
    fn the_tooltip_names_the_state_and_server() {
        let mut status = Status {
            state: State::Muted,
            server: "ts.zirkumflex.io".into(),
            shown: None,
            leavable: true,
            switchable: true,
            muted: true,
            deafened: false,
            unread: 0,
        };
        assert_eq!(
            status.tooltip(),
            "Flexspeak · Microphone muted · ts.zirkumflex.io"
        );
        status.unread = 1;
        assert_eq!(
            status.tooltip(),
            "Flexspeak · 1 new message for you · Microphone muted · ts.zirkumflex.io"
        );
        status.unread = 5000;
        status.server = "x".repeat(200);
        assert!(status.tooltip().contains("999 new messages for you"));
        assert!(status.tooltip().encode_utf16().count() <= 127);
        assert_eq!(status.labels(), ["Mute Microphone", "Deafen", "Disconnect"]);
        status.shown = Some("Raid Night".into());
        assert_eq!(
            status.labels(),
            [
                "Mute Microphone on Raid Night",
                "Deafen on Raid Night",
                "Disconnect From Raid Night"
            ]
        );
        let mut away = Status {
            state: State::Offline,
            server: String::new(),
            shown: None,
            leavable: false,
            switchable: false,
            muted: true,
            deafened: false,
            unread: 0,
        };
        assert_eq!(away.tooltip(), "Flexspeak · Not connected");
        away.server = "Raid Night".into();
        away.state = State::Reconnecting;
        assert_eq!(away.tooltip(), "Flexspeak · Reconnecting to Raid Night");
        away.state = State::Connecting;
        assert_eq!(away.tooltip(), "Flexspeak · Connecting to Raid Night");
        away.state = State::Lost;
        assert_eq!(away.tooltip(), "Flexspeak · Connection lost · Raid Night");
    }

    /// `FLEXSPEAK_TRAY_SHEET=out.png cargo test tray_sheet -- --ignored` draws every state on
    /// a light and a dark taskbar, at 16, 24 and 32 px and magnified, without and with the
    /// unread dot, for a look at them.
    #[test]
    #[ignore]
    fn tray_sheet() {
        use image::{Rgba, RgbaImage, imageops};
        let path = std::env::var("FLEXSPEAK_TRAY_SHEET").expect("FLEXSPEAK_TRAY_SHEET");
        let sizes = [16_u32, 24, 32];
        let zoom = 4_u32;
        let cell = 32 * zoom + 24;
        let columns = State::ALL.len() as u32;
        let band = cell + 48;
        let rows = [(false, false), (false, true), (true, false), (true, true)];
        let mut sheet = RgbaImage::new(columns * cell + 24, rows.len() as u32 * band);
        for (row, (dark, unread)) in rows.into_iter().enumerate() {
            let icon = |state, size| {
                RgbaImage::from_raw(size, size, pixels((state, unread), dark, size)).unwrap()
            };
            let bar = if dark {
                Rgba([0x1c, 0x1c, 0x1c, 255])
            } else {
                Rgba([0xee, 0xee, 0xee, 255])
            };
            let top = row as u32 * band;
            let fill = RgbaImage::from_pixel(sheet.width(), band, bar);
            imageops::replace(&mut sheet, &fill, 0, top.into());
            for (column, state) in State::ALL.into_iter().enumerate() {
                let left = 24 + column as u32 * cell;
                let mut x = left;
                for size in sizes {
                    let icon = icon(state, size);
                    imageops::overlay(&mut sheet, &icon, x.into(), (top + 12).into());
                    x += size + 10;
                }
                // The 16 px icon magnified, pixel for pixel, as it lands at 100% scale.
                let side = 16 * zoom * 2;
                let large =
                    imageops::resize(&icon(state, 16), side, side, imageops::FilterType::Nearest);
                imageops::overlay(&mut sheet, &large, left.into(), (top + 52).into());
            }
        }
        sheet.save(path).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn the_menu_ticks_and_greys_what_the_status_says() {
        use rune::TrayItem;
        let mut status = Status {
            state: State::Muted,
            server: "ts.zirkumflex.io".into(),
            shown: None,
            leavable: true,
            switchable: true,
            muted: true,
            deafened: false,
            unread: 0,
        };
        let menu = native::menu(&status);
        assert!(matches!(
            &menu[0],
            TrayItem::Check { id, enabled: true, checked: true, .. } if id == "mute"
        ));
        assert!(matches!(
            &menu[1],
            TrayItem::Check { id, enabled: true, checked: false, .. } if id == "deafen"
        ));
        assert!(matches!(
            &menu[2],
            TrayItem::Action { id, enabled: true, .. } if id == "disconnect"
        ));
        // Connecting for the first time: only the way out works.
        status.switchable = false;
        let enabled = |item: &TrayItem| match item {
            TrayItem::Check { enabled, .. } | TrayItem::Action { enabled, .. } => *enabled,
            _ => false,
        };
        let menu = native::menu(&status);
        assert_eq!([0, 1, 2].map(|at| enabled(&menu[at])), [false, false, true]);
        status.leavable = false;
        status.state = State::Offline;
        let menu = native::menu(&status);
        for item in &menu[..3] {
            assert!(matches!(
                item,
                TrayItem::Check { enabled: false, .. } | TrayItem::Action { enabled: false, .. }
            ));
        }
        // Showing the window and quitting work without a server.
        for item in &menu[4..] {
            assert!(matches!(item, TrayItem::Action { enabled: true, .. }));
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_click_shows_the_window_and_every_menu_item_has_its_action() {
        use rune::{TrayEvent, TrayItem};
        assert_eq!(
            native::action(&TrayEvent::Activate { token: None }),
            Some(Action::Show)
        );
        let status = Status {
            state: State::Open,
            server: "ts.zirkumflex.io".into(),
            shown: None,
            leavable: true,
            switchable: true,
            muted: false,
            deafened: false,
            unread: 0,
        };
        let actions: Vec<Action> = native::menu(&status)
            .into_iter()
            .filter_map(|item| match item {
                TrayItem::Check { id, .. } | TrayItem::Action { id, .. } => {
                    Some(native::action(&TrayEvent::Menu(id)).expect("an action for every item"))
                }
                _ => None,
            })
            .collect();
        assert_eq!(
            actions,
            [
                Action::Mute,
                Action::Deafen,
                Action::Disconnect,
                Action::Show,
                Action::Quit
            ]
        );
        assert_eq!(native::action(&TrayEvent::Menu("other".into())), None);
    }
}
