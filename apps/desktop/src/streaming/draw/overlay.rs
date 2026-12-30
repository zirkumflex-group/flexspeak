//! Shows a share's marks on the shared screen itself, for whoever shares: ordinary windows of
//! this app that lie above it, that clicks go through and that never take the keyboard. They
//! exist only while there is something to see.
//!
//! Nothing here touches another program. It isn't written to, hooked or read, apart from
//! where a shared window is. The marks are also not hidden from a capture, as a cheat would
//! have reason to: on a shared screen that is how viewers see them. A game in exclusive full
//! screen has the screen to itself, so nothing shows above one.

use std::ptr::{null, null_mut};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{
    CloseHandle, HANDLE, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM,
};
use windows_sys::Win32::Graphics::Dwm::{DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
use windows_sys::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, ANTIALIASED_QUALITY, BI_RGB, BITMAPINFO, BITMAPINFOHEADER,
    BLENDFUNCTION, CLIP_DEFAULT_PRECIS, CreateCompatibleDC, CreateDIBSection, CreateFontW,
    DEFAULT_CHARSET, DIB_RGB_COLORS, DeleteDC, DeleteObject, FW_SEMIBOLD, GdiFlush,
    GetTextExtentPoint32W, HBITMAP, HDC, HFONT, HGDIOBJ, OPAQUE, OUT_DEFAULT_PRECIS, SelectObject,
    SetBkColor, SetBkMode, SetTextColor, TextOutW,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::{CreateEventW, INFINITE, SetEvent};
use windows_sys::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GW_HWNDPREV, GetWindow,
    HTTRANSPARENT, HWND_TOP, HWND_TOPMOST, MA_NOACTIVATE, MSG, MWMO_INPUTAVAILABLE,
    MsgWaitForMultipleObjectsEx, PM_REMOVE, PeekMessageW, QS_ALLINPUT, RegisterClassW,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOSIZE, SWP_SHOWWINDOW, SetWindowPos,
    TranslateMessage, ULW_ALPHA, UPDATELAYEREDWINDOWINFO, UpdateLayeredWindowIndirect,
    WM_MOUSEACTIVATE, WM_NCHITTEST, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TRANSPARENT, WS_POPUP,
};
use windows_sys::core::w;

use super::board::Next;
use super::canvas::{Pointing, Shown};
use super::painting::{Mask, Painting};
use super::raster::{Area, Rect, joined, whole, within};
use super::{Canvas, INK, colour, shape, size};
use crate::streaming::publishing::SourceKind;

/// How often marks that move or fade are painted.
const FRAME: Duration = Duration::from_millis(15);
/// The least time between two paints. Several viewers' pointers otherwise cost one each.
const BREATH: Duration = Duration::from_millis(5);
/// How often it is looked at where a shared window is, while it moves and while it doesn't.
const FOLLOW: Duration = Duration::from_millis(15);
const GLANCE: Duration = Duration::from_millis(100);
/// How often marks on a screen come to the top again: a game that opens later may be above
/// everything too, and the screen may have another size.
const RISE: Duration = Duration::from_secs(1);
/// The window for lines and words grows by steps of this many pixels.
const STEP: i32 = 128;

/// What is shared.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Target {
    /// A screen, by its index among display devices.
    Screen(u64),
    /// A window, by its handle.
    Window(u64),
}

/// Has `canvas` shown on what is shared. The thread for that starts with the first mark and
/// ends with the canvas.
pub fn attach(canvas: &Arc<Canvas>, source: &SourceKind) {
    let target = match source {
        SourceKind::Screen(Some(id)) => Target::Screen(*id),
        SourceKind::Window(id) => Target::Window(*id),
        SourceKind::Screen(None) | SourceKind::Camera(_) => return,
    };
    let Some(wake) = Wake::new() else {
        tracing::warn!(target: "flexspeak::stream", "drawings can't be shown on the screen");
        return;
    };
    let shows = Shows {
        canvas: Arc::downgrade(canvas),
        target,
        wake: Arc::new(wake),
        started: Mutex::new(false),
    };
    canvas.shown_by(move || shows.show());
}

/// What a canvas calls when its marks change.
struct Shows {
    canvas: Weak<Canvas>,
    target: Target,
    wake: Arc<Wake>,
    started: Mutex<bool>,
}

impl Shows {
    fn show(&self) {
        let mut started = self.started.lock().unwrap();
        if !*started {
            let (canvas, target, wake) = (self.canvas.clone(), self.target, self.wake.clone());
            let thread = std::thread::Builder::new()
                .name("drawings".into())
                .spawn(move || run(&canvas, target, &wake));
            match thread {
                Ok(_) => *started = true,
                Err(error) => {
                    tracing::warn!(target: "flexspeak::stream", "drawings can't be shown: {error}");
                    return;
                }
            }
        }
        drop(started);
        self.wake.up();
    }
}

impl Drop for Shows {
    /// The canvas is gone, which its thread finds out by looking for it.
    fn drop(&mut self) {
        self.wake.up();
    }
}

/// Wakes the thread that shows marks.
struct Wake(HANDLE);

// SAFETY: an event may be set and waited for from any thread.
unsafe impl Send for Wake {}
// SAFETY: as above.
unsafe impl Sync for Wake {}

impl Wake {
    fn new() -> Option<Self> {
        // SAFETY: a nameless event with default security, which resets itself.
        let event = unsafe { CreateEventW(null(), 0, 0, null()) };
        (!event.is_null()).then_some(Self(event))
    }

    fn up(&self) {
        // SAFETY: the handle is open for as long as this exists.
        unsafe { SetEvent(self.0) };
    }

    /// Returns once woken, or after `most`. Windows' own messages are taken care of.
    fn wait(&self, most: Option<Duration>) {
        // Rounded up, or it would wake just before the time.
        let most = most.map_or(INFINITE, |most| {
            u32::try_from(most.as_micros().div_ceil(1000)).unwrap_or(INFINITE - 1)
        });
        // SAFETY: one open handle; messages are this thread's own.
        unsafe {
            MsgWaitForMultipleObjectsEx(1, &self.0, most, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
            let mut message = MSG::default();
            while PeekMessageW(&mut message, null_mut(), 0, 0, PM_REMOVE) != 0 {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    }
}

impl Drop for Wake {
    fn drop(&mut self) {
        // SAFETY: opened by `new`, closed once.
        unsafe { CloseHandle(self.0) };
    }
}

fn run(canvas: &Weak<Canvas>, target: Target, wake: &Wake) {
    // SAFETY: only this thread is affected. Marks are placed in the screen's own pixels.
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let mut overlay = Overlay::new(target);
    while let Some(canvas) = canvas.upgrade() {
        let now = Instant::now();
        let shown = canvas.look(now);
        // Not held while painting, so the share can end meanwhile.
        drop(canvas);
        let wait = overlay.show(&shown, now);
        std::thread::sleep(BREATH.saturating_sub(now.elapsed()));
        wake.wait(wait);
    }
}

/// A window that is only a picture, wherever that covers.
struct Pane(HWND);

impl Pane {
    fn new() -> Option<Self> {
        static CLASS: std::sync::Once = std::sync::Once::new();
        const NAME: *const u16 = w!("FlexspeakDrawings");
        // SAFETY: the class lives as long as the process; its procedure is below.
        unsafe {
            let instance = GetModuleHandleW(null());
            CLASS.call_once(|| {
                RegisterClassW(&WNDCLASSW {
                    lpfnWndProc: Some(procedure),
                    hInstance: instance,
                    lpszClassName: NAME,
                    ..Default::default()
                });
            });
            let window = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                NAME,
                w!("Flexspeak drawings"),
                WS_POPUP,
                0,
                0,
                0,
                0,
                null_mut(),
                null_mut(),
                instance,
                null(),
            );
            (!window.is_null()).then_some(Self(window))
        }
    }

    /// Shows `image` at this place on the desktop, this much of it, or only the `part` of it
    /// that changed.
    fn show(&self, image: &Image, at: [i32; 2], alpha: u8, part: Option<Rect>) {
        let place = POINT { x: at[0], y: at[1] };
        let size = SIZE {
            cx: image.width,
            cy: image.height,
        };
        let from = POINT::default();
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: alpha,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        let dirty = part.map(|[left, top, right, bottom]| RECT {
            left,
            top,
            right,
            bottom,
        });
        let info = UPDATELAYEREDWINDOWINFO {
            cbSize: std::mem::size_of::<UPDATELAYEREDWINDOWINFO>() as u32,
            hdcDst: null_mut(),
            pptDst: &place,
            psize: &size,
            hdcSrc: image.dc,
            pptSrc: &from,
            crKey: 0,
            pblend: &blend,
            dwFlags: ULW_ALPHA,
            prcDirty: dirty.as_ref().map_or(null(), |dirty| dirty),
        };
        // SAFETY: everything pointed to lives until the call returns.
        if unsafe { UpdateLayeredWindowIndirect(self.0, &info) } == 0 {
            tracing::debug!(target: "flexspeak::stream", "drawings weren't shown: {}", std::io::Error::last_os_error());
        }
    }

    /// Puts it directly above `below`, or above everything.
    fn rise(&self, below: Option<HWND>) {
        // SAFETY: handles that are gone only make these fail.
        unsafe {
            let after = match below {
                None => HWND_TOPMOST,
                // Under whatever lies above that already. Nothing there means the top.
                Some(below) => match GetWindow(below, GW_HWNDPREV) {
                    before if before == self.0 => return,
                    before if before.is_null() => HWND_TOP,
                    before => before,
                },
            };
            SetWindowPos(
                self.0,
                after,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_SHOWWINDOW,
            );
        }
    }
}

impl Drop for Pane {
    fn drop(&mut self) {
        // SAFETY: made by this thread, which is the only one that may destroy it.
        unsafe { DestroyWindow(self.0) };
    }
}

unsafe extern "system" fn procedure(
    window: HWND,
    message: u32,
    wide: WPARAM,
    long: LPARAM,
) -> LRESULT {
    match message {
        // The mouse belongs to whatever lies below.
        WM_NCHITTEST => HTTRANSPARENT as LRESULT,
        WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT,
        // SAFETY: passes on what it was given.
        _ => unsafe { DefWindowProcW(window, message, wide, long) },
    }
}

/// An image in memory that Windows can show.
struct Image {
    dc: HDC,
    bitmap: HBITMAP,
    before: HGDIOBJ,
    pixels: *mut u32,
    width: i32,
    height: i32,
}

impl Image {
    /// All of it see-through.
    fn new(width: i32, height: i32) -> Option<Self> {
        if width <= 0 || height <= 0 {
            return None;
        }
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                // Negative: the first row is the top one.
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut pixels = null_mut();
        // SAFETY: `info` describes the bitmap made; what was made is let go again on failure.
        unsafe {
            let dc = CreateCompatibleDC(null_mut());
            if dc.is_null() {
                return None;
            }
            let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut pixels, null_mut(), 0);
            if bitmap.is_null() || pixels.is_null() {
                DeleteDC(dc);
                return None;
            }
            let before = SelectObject(dc, bitmap);
            Some(Self {
                dc,
                bitmap,
                before,
                pixels: pixels.cast(),
                width,
                height,
            })
        }
    }

    fn pixels(&mut self) -> &mut [u32] {
        // SAFETY: the bitmap has this many pixels of four bytes, aligned, and lives as long as
        // this; nobody else writes to it once drawing into it is done.
        unsafe {
            GdiFlush();
            std::slice::from_raw_parts_mut(self.pixels, self.width as usize * self.height as usize)
        }
    }

    /// Its pixels, the first of which is at `origin`.
    fn area(&mut self, origin: [i32; 2]) -> Area<'_> {
        let width = self.width as usize;
        Area {
            pixels: self.pixels(),
            width,
            origin,
        }
    }
}

impl Drop for Image {
    fn drop(&mut self) {
        // SAFETY: made by `new`, and let go once, in the order Windows asks for.
        unsafe {
            SelectObject(self.dc, self.before);
            DeleteObject(self.bitmap);
            DeleteDC(self.dc);
        }
    }
}

/// Turns words into images with the system's own font.
#[derive(Default)]
struct Letters {
    font: Option<(i32, HFONT)>,
}

impl Letters {
    fn font(&mut self, height: i32) -> HFONT {
        if let Some((same, font)) = self.font
            && same == height
        {
            return font;
        }
        self.let_go();
        // SAFETY: a font by its name; one that isn't there is replaced by Windows.
        let font = unsafe {
            CreateFontW(
                // Negative: the height of the letters, not of a line.
                -height,
                0,
                0,
                0,
                FW_SEMIBOLD as i32,
                0,
                0,
                0,
                DEFAULT_CHARSET as u32,
                OUT_DEFAULT_PRECIS as u32,
                CLIP_DEFAULT_PRECIS as u32,
                // Grey edges: coloured ones would need to know what lies below.
                ANTIALIASED_QUALITY as u32,
                0,
                w!("Segoe UI"),
            )
        };
        self.font = Some((height, font));
        font
    }

    fn let_go(&mut self) {
        if let Some((_, font)) = self.font.take() {
            // SAFETY: made above, and in no device context any more.
            unsafe { DeleteObject(font) };
        }
    }

    fn mask(&mut self, text: &str, size: f32) -> Mask {
        let text: Vec<u16> = text.encode_utf16().collect();
        let count = text.len() as i32;
        let font = self.font(size.round() as i32);
        let mut extent = SIZE::default();
        // SAFETY: `text` has `count` units; the context is let go before the font is.
        unsafe {
            let dc = CreateCompatibleDC(null_mut());
            let before = SelectObject(dc, font);
            GetTextExtentPoint32W(dc, text.as_ptr(), count, &mut extent);
            SelectObject(dc, before);
            DeleteDC(dc);
        }
        let Some(mut image) = Image::new(extent.cx, extent.cy) else {
            return Mask::default();
        };
        // SAFETY: as above, on the image's own context.
        unsafe {
            let before = SelectObject(image.dc, font);
            SetBkMode(image.dc, OPAQUE as i32);
            SetBkColor(image.dc, 0);
            SetTextColor(image.dc, 0x00ff_ffff);
            TextOutW(image.dc, 0, 0, text.as_ptr(), count);
            SelectObject(image.dc, before);
        }
        Mask {
            covered: image.pixels().iter().map(|pixel| *pixel as u8).collect(),
            width: extent.cx as usize,
            height: extent.cy as usize,
        }
    }
}

impl Drop for Letters {
    fn drop(&mut self) {
        self.let_go();
    }
}

/// The window lines, rings and words are in: as large as they need.
struct Sheet {
    pane: Pane,
    image: Image,
    /// The part of the picture it shows.
    rect: Rect,
}

/// Somebody's pointer, in a window of its own that only has to be moved.
struct Pin {
    who: u8,
    name: Arc<str>,
    /// How large that is in letters.
    words: [f32; 2],
    paint: u8,
    height: f32,
    pane: Pane,
    image: Image,
    /// Where its window begins from where it points.
    from: [i32; 2],
    /// Where and how much of it shows.
    shown: Option<([i32; 2], u8)>,
}

struct Overlay {
    target: Target,
    letters: Letters,
    painting: Painting,
    sheet: Option<Sheet>,
    pins: Vec<Pin>,
    /// Where what is shared was last on the desktop.
    place: Option<Rect>,
    /// When it moved last, and when the marks came to the top, unless there are new ones.
    moved: Instant,
    rose: Option<Instant>,
}

impl Overlay {
    fn new(target: Target) -> Self {
        let now = Instant::now();
        Self {
            target,
            letters: Letters::default(),
            painting: Painting::default(),
            sheet: None,
            pins: Vec::new(),
            place: None,
            moved: now,
            rose: None,
        }
    }

    /// Shows the marks as they are now. How long that stays right, if nothing else happens.
    fn show(&mut self, shown: &Shown, now: Instant) -> Option<Duration> {
        if shown.marks.is_empty() && shown.pointers.is_empty() {
            self.hide();
            return None;
        }
        let Some(place) = self.target.place() else {
            // Minimized, or on another desktop: it is looked for until it is back.
            self.hide();
            return Some(GLANCE);
        };
        let moved = self.place.replace(place) != Some(place);
        if moved {
            self.moved = now;
        }
        self.show_marks(shown, place, moved, now);
        self.show_pins(shown, place, now);
        self.rise(now);
        let by_itself = match shown.next {
            Next::Now => FRAME,
            Next::At(at) => at.saturating_duration_since(now),
            Next::Never => RISE,
        };
        Some(by_itself.min(match self.target {
            Target::Screen(_) => RISE,
            Target::Window(_) if now.duration_since(self.moved) < RISE => FOLLOW,
            Target::Window(_) => GLANCE,
        }))
    }

    fn hide(&mut self) {
        self.sheet = None;
        self.pins.clear();
        self.painting = Painting::default();
        self.place = None;
    }

    /// Keeps the marks above what is shared: a shared window's directly above it, so a window
    /// that covers it covers them too.
    fn rise(&mut self, now: Instant) {
        let sheet = self.sheet.iter().map(|sheet| &sheet.pane);
        // Names lie above lines.
        let panes: Vec<&Pane> = sheet.chain(self.pins.iter().map(|pin| &pin.pane)).collect();
        match self.target {
            Target::Screen(_) => {
                if self
                    .rose
                    .is_none_or(|rose| now.duration_since(rose) >= RISE)
                {
                    self.rose = Some(now);
                    for pane in panes {
                        pane.rise(None);
                    }
                }
            }
            Target::Window(id) => {
                let mut above = id as HWND;
                let there = std::iter::from_fn(|| {
                    // SAFETY: a window that is gone has none before it.
                    above = unsafe { GetWindow(above, GW_HWNDPREV) };
                    panes.iter().any(|pane| pane.0 == above).then_some(())
                });
                if self.rose.is_none() || there.count() < panes.len() {
                    self.rose = Some(now);
                    for pane in panes.into_iter().rev() {
                        pane.rise(Some(id as HWND));
                    }
                }
            }
        }
    }

    fn show_marks(&mut self, shown: &Shown, place: Rect, moved: bool, now: Instant) {
        let (w, h) = (place[2] - place[0], place[3] - place[1]);
        let picture = [w as f32, h as f32];
        let letters = &mut self.letters;
        let parts = self
            .painting
            .update(&shown.marks, picture, now, &mut |text, size| {
                letters.mask(text, size)
            });
        let bounds = self.painting.bounds();
        let Some(bounds) = bounds.and_then(|bounds| within(bounds, [0, 0, w, h])) else {
            self.sheet = None;
            return;
        };
        let at = |rect: Rect| [place[0] + rect[0], place[1] + rect[1]];
        let area = |rect: Rect| i64::from(rect[2] - rect[0]) * i64::from(rect[3] - rect[1]);
        let fits = |sheet: &Sheet| {
            within(bounds, sheet.rect) == Some(bounds)
                && within(sheet.rect, [0, 0, w, h]) == Some(sheet.rect)
                // Far larger than it has to be, once most of it was taken away.
                && area(sheet.rect) <= 6 * area(grown(bounds, w, h))
        };
        match self.sheet.as_mut().filter(|sheet| fits(sheet)) {
            Some(sheet) => {
                let [left, top, ..] = sheet.rect;
                for part in parts.iter().filter_map(|part| within(*part, sheet.rect)) {
                    let mut area = sheet.image.area([left, top]);
                    self.painting.paint(&mut area, part);
                    let part = [part[0] - left, part[1] - top, part[2] - left, part[3] - top];
                    sheet
                        .pane
                        .show(&sheet.image, at(sheet.rect), 255, Some(part));
                }
                if moved && parts.is_empty() {
                    let nothing = Some([0, 0, 0, 0]);
                    sheet.pane.show(&sheet.image, at(sheet.rect), 255, nothing);
                }
            }
            None => {
                let rect = grown(bounds, w, h);
                let image = Image::new(rect[2] - rect[0], rect[3] - rect[1]);
                let pane = self.sheet.take().map(|sheet| sheet.pane).or_else(Pane::new);
                let (Some(mut image), Some(pane)) = (image, pane) else {
                    tracing::warn!(target: "flexspeak::stream", "there is no memory to show drawings");
                    return;
                };
                let mut area = image.area([rect[0], rect[1]]);
                self.painting.paint(&mut area, rect);
                pane.show(&image, at(rect), 255, None);
                self.sheet = Some(Sheet { pane, image, rect });
                self.rose = None;
            }
        }
    }

    fn show_pins(&mut self, shown: &Shown, place: Rect, now: Instant) {
        self.pins
            .retain(|pin| shown.pointers.iter().any(|p| p.who == pin.who));
        let picture = [(place[2] - place[0]) as f32, (place[3] - place[1]) as f32];
        for pointing in &shown.pointers {
            let at = pointing.pointer.at.on(picture).map(f32::round);
            let alpha = (pointing.pointer.left(now) * 255.0) as u8;
            let Some(pin) = self.pin(pointing, at, picture) else {
                continue;
            };
            let on = [
                place[0] + at[0] as i32 + pin.from[0],
                place[1] + at[1] as i32 + pin.from[1],
            ];
            if pin.shown.replace((on, alpha)) != Some((on, alpha)) {
                pin.pane.show(&pin.image, on, alpha, None);
            }
        }
    }

    /// The pin of a pointer that is here, painted anew if it has to look different.
    fn pin(&mut self, pointing: &Pointing, at: [f32; 2], picture: [f32; 2]) -> Option<&mut Pin> {
        let height = picture[1];
        let size = size::name(height);
        let known = self.pins.iter().position(|pin| pin.who == pointing.who);
        // Its name is on the side where there is room for it.
        let sides = |words: [f32; 2]| {
            let tag = shape::tag(at, words, size, picture).map(f32::round);
            [
                tag[0] - at[0],
                tag[1] - at[1],
                tag[2] - at[0],
                tag[3] - at[1],
            ]
        };
        if let Some(n) = known {
            let pin = &self.pins[n];
            if pin.name == pointing.name
                && pin.paint == pointing.colour
                && pin.height == height
                && pin.from == from(sides(pin.words), height)
            {
                return Some(&mut self.pins[n]);
            }
        }
        let letters = self.letters.mask(&pointing.name, size);
        let tag = sides(letters.size());
        let origin = from(tag, height);
        let dot = dot_bounds(height);
        let all = joined(Some(whole(tag)), dot);
        let mut image = Image::new(all[2] - all[0], all[3] - all[1])?;
        let mut area = image.area(origin);
        let everything = area.rect();
        let paint = colour(pointing.colour);
        for dab in shape::dot([0.0, 0.0], paint, height) {
            area.dab(&dab, everything);
        }
        if letters.width > 0 {
            let [beside, above] = size::around(size);
            area.plate(tag, size::corner(size), paint, 1.0, everything);
            let at = [(tag[0] + beside) as i32, (tag[1] + above) as i32];
            area.letters(at, (&letters.covered, letters.width), INK, 1.0, everything);
        }
        let pane = match known {
            Some(n) => self.pins.swap_remove(n).pane,
            None => {
                self.rose = None;
                Pane::new()?
            }
        };
        self.pins.push(Pin {
            who: pointing.who,
            name: pointing.name.clone(),
            words: letters.size(),
            paint: pointing.colour,
            height,
            pane,
            image,
            from: origin,
            shown: None,
        });
        self.pins.last_mut()
    }
}

/// How far the dot reaches from where it points.
fn dot_bounds(height: f32) -> Rect {
    let [outer, _] = shape::dot([0.0, 0.0], [0; 3], height);
    whole(outer.bounds())
}

/// Where a pin's window begins, from where it points.
fn from(tag: [f32; 4], height: f32) -> [i32; 2] {
    let all = joined(Some(whole(tag)), dot_bounds(height));
    [all[0], all[1]]
}

/// `bounds` with some room to grow, on a picture this large.
fn grown(bounds: Rect, w: i32, h: i32) -> Rect {
    let down = |v: i32| v.div_euclid(STEP) * STEP;
    let up = |v: i32| -(-v).div_euclid(STEP) * STEP;
    [
        down(bounds[0]).max(0),
        down(bounds[1]).max(0),
        up(bounds[2]).min(w),
        up(bounds[3]).min(h),
    ]
}

impl Target {
    /// Where it is on the desktop. `None` while it can't be seen.
    fn place(self) -> Option<Rect> {
        match self {
            Self::Screen(id) => crate::streaming::wgc::screen_rect(id),
            Self::Window(id) => {
                if crate::streaming::window_state(id) != crate::streaming::WindowState::Shown {
                    return None;
                }
                let mut rect = RECT::default();
                // SAFETY: the pointer is valid for the size given; a closed window only makes
                // this fail. This is the part of it that is captured, without its shadow.
                let failed = unsafe {
                    DwmGetWindowAttribute(
                        id as HWND,
                        DWMWA_EXTENDED_FRAME_BOUNDS as u32,
                        (&mut rect as *mut RECT).cast(),
                        std::mem::size_of::<RECT>() as u32,
                    )
                };
                let rect = [rect.left, rect.top, rect.right, rect.bottom];
                (failed == 0 && rect[2] > rect[0] && rect[3] > rect[1]).then_some(rect)
            }
        }
    }
}

#[cfg(test)]
mod tests;
