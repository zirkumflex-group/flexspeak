//! What can be shared: screens, windows and cameras, listed with a still of each.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, ensure};
#[cfg(not(target_os = "ios"))]
use libwebrtc::desktop_capturer::{
    CaptureError, DesktopCaptureSourceType, DesktopCapturer, DesktopCapturerOptions,
};

#[cfg(not(target_os = "ios"))]
use super::super::super::camera;
use super::super::super::publish_media::*;
use super::super::super::publishing::SourceKind;
use super::pictures::Sink;

/// macOS's stand-in id for its main display, which it finds by itself.
#[cfg(target_os = "macos")]
const MAIN_DISPLAY: u64 = 0;

#[cfg(target_os = "macos")]
const NO_CAPTURE: Plain =
    Plain("macOS doesn't let Flexspeak record the screen. Allow it in System Settings.");

#[cfg(target_os = "windows")]
const NO_CAPTURE: Plain = Plain("Windows didn't let Flexspeak record the screen.");

/// With `picker`, macOS asks the user what to share; without it, the app says.
#[cfg(not(target_os = "ios"))]
pub(super) fn capturer(window: bool, picker: bool) -> Result<DesktopCapturer> {
    #[cfg(target_os = "macos")]
    let source_type = match (picker, window) {
        (true, _) => DesktopCaptureSourceType::Generic,
        (false, true) => DesktopCaptureSourceType::Window,
        (false, false) => DesktopCaptureSourceType::Screen,
    };
    #[cfg(target_os = "windows")]
    let _ = picker;
    #[cfg(target_os = "windows")]
    let source_type = if window {
        DesktopCaptureSourceType::Window
    } else {
        DesktopCaptureSourceType::Screen
    };
    let mut options = DesktopCapturerOptions::new(source_type);
    options.set_include_cursor(true);
    #[cfg(target_os = "macos")]
    options.set_sck_system_picker(picker);
    DesktopCapturer::new(options).ok_or_else(|| anyhow!(NO_CAPTURE))
}

/// Why a source can't be shared any more, once it is gone.
#[cfg(not(target_os = "ios"))]
pub(super) fn gone(kind: &SourceKind) -> Plain {
    Plain(match kind {
        SourceKind::Window(_) => "The window was closed.",
        SourceKind::Screen(Some(_)) => "That screen isn't connected any more.",
        // The system chose it, and ended it.
        SourceKind::Screen(None) => "The screen or window can't be recorded any more.",
        SourceKind::Camera(_) => "The camera isn't connected any more.",
    })
}

/// The capturer's id for the main screen: the screen the system calls primary, else the
/// first one on. The capturer numbers screens by their place among display devices,
/// counting the ones that are off.
#[cfg(target_os = "windows")]
fn main_screen() -> Option<u64> {
    use windows_sys::Win32::Graphics::Gdi::{
        DISPLAY_DEVICE_ACTIVE, DISPLAY_DEVICE_PRIMARY_DEVICE, DISPLAY_DEVICEW, EnumDisplayDevicesW,
    };
    let mut first = None;
    for index in 0..64_u32 {
        // SAFETY: zeroed is valid for this plain struct, whose size is set as the call needs.
        let flags = unsafe {
            let mut device: DISPLAY_DEVICEW = std::mem::zeroed();
            device.cb = std::mem::size_of::<DISPLAY_DEVICEW>() as u32;
            if EnumDisplayDevicesW(std::ptr::null(), index, &mut device, 0) == 0 {
                break;
            }
            device.StateFlags
        };
        if flags & DISPLAY_DEVICE_ACTIVE == 0 {
            continue;
        }
        if flags & DISPLAY_DEVICE_PRIMARY_DEVICE != 0 {
            return Some(u64::from(index));
        }
        first.get_or_insert(u64::from(index));
    }
    first
}

/// The system's own name for the monitor a screen shows, which stays the same while the
/// screen's place in the list may pass to another one. None if there is none there.
#[cfg(target_os = "windows")]
pub fn monitor(screen: u64) -> Option<String> {
    use windows_sys::Win32::Graphics::Gdi::{DISPLAY_DEVICEW, EnumDisplayDevicesW};
    use windows_sys::Win32::UI::WindowsAndMessaging::EDD_GET_DEVICE_INTERFACE_NAME;
    let screen = u32::try_from(screen).ok()?;
    // SAFETY: zeroed is valid for this plain struct, whose size is set as the calls need,
    // and the name passed on is the one the first call ended with a zero.
    let id = unsafe {
        let mut device: DISPLAY_DEVICEW = std::mem::zeroed();
        device.cb = std::mem::size_of::<DISPLAY_DEVICEW>() as u32;
        if EnumDisplayDevicesW(std::ptr::null(), screen, &mut device, 0) == 0 {
            return None;
        }
        let adapter = device.DeviceName;
        if EnumDisplayDevicesW(
            adapter.as_ptr(),
            0,
            &mut device,
            EDD_GET_DEVICE_INTERFACE_NAME,
        ) == 0
        {
            return None;
        }
        device.DeviceID
    };
    let end = id.iter().position(|unit| *unit == 0).unwrap_or(id.len());
    Some(String::from_utf16_lossy(&id[..end])).filter(|id| !id.is_empty())
}

/// Runs every 15 seconds on Home. On Windows it asks the system directly: a capturer starts
/// a graphics device each time, which took about 180 ms, kept 2 handles and could hold up
/// the microphone.
#[cfg(not(target_os = "ios"))]
pub fn quick_sources() -> Result<Vec<ShareSource>> {
    let screen = |id| ShareSource {
        kind: SourceKind::Screen(Some(id)),
        name: "Main screen".into(),
    };
    #[cfg(target_os = "macos")]
    {
        let mut quick = vec![screen(MAIN_DISPLAY)];
        let is_game = super::super::super::games::detector();
        quick.extend(
            capturer(true, false)?
                .get_source_list()
                .into_iter()
                .find(|window| is_game(window.id()))
                .map(|window| ShareSource {
                    kind: SourceKind::Window(window.id()),
                    name: window
                        .title()
                        .chars()
                        .filter(|c| !c.is_control())
                        .take(160)
                        .collect(),
                }),
        );
        Ok(quick)
    }
    #[cfg(target_os = "windows")]
    {
        let mut quick: Vec<ShareSource> = main_screen().map(screen).into_iter().collect();
        quick.extend(
            super::super::super::games::game_window().map(|(id, name)| ShareSource {
                kind: SourceKind::Window(id),
                name,
            }),
        );
        Ok(quick)
    }
}

#[cfg(not(target_os = "ios"))]
pub async fn camera_access() -> Result<()> {
    camera::request_access().await
}

#[cfg(not(target_os = "ios"))]
pub fn still(source: &ShareSource) -> Result<Option<Still>> {
    let (window, id) = match &source.kind {
        SourceKind::Camera(id) => return camera::still(id).map(Some),
        // The system picker chooses the screen or window only once sharing starts.
        SourceKind::Screen(None) => return Ok(None),
        SourceKind::Screen(Some(id)) => (false, *id),
        SourceKind::Window(id) => (true, *id),
    };
    let mut desktop = capturer(window, false)?;
    let selected = desktop
        .get_source_list()
        .into_iter()
        .find(|source| source.id() == id)
        .ok_or_else(|| anyhow!("The selected screen or window is no longer available"))?;
    let taken = std::sync::Arc::new(Mutex::new(None));
    let slot = taken.clone();
    desktop.start_capture(Some(selected), move |frame| {
        if let Ok(frame) = frame {
            *slot.lock().unwrap() =
                Still::from_bgra(frame.data(), frame.stride(), frame.width(), frame.height());
        }
    });
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        desktop.capture_frame();
        if let Some(still) = taken.lock().unwrap().take() {
            return Ok(Some(still));
        }
        ensure!(Instant::now() < deadline, "No picture arrived in time");
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[cfg(not(target_os = "ios"))]
pub fn sources() -> Result<Vec<ShareSource>> {
    #[cfg(target_os = "macos")]
    {
        let mut sources = vec![ShareSource {
            kind: SourceKind::Screen(None),
            name: "Screen or window".into(),
        }];
        sources.extend(camera::sources());
        Ok(sources)
    }
    #[cfg(target_os = "windows")]
    {
        let mut sources = Vec::new();
        let primary = main_screen();
        for window in [false, true] {
            for (index, source) in capturer(window, false)?
                .get_source_list()
                .into_iter()
                .take(128)
                .enumerate()
            {
                let name = source
                    .title()
                    .chars()
                    .filter(|c| !c.is_control())
                    .take(160)
                    .collect::<String>();
                sources.push(ShareSource {
                    kind: if window {
                        SourceKind::Window(source.id())
                    } else {
                        SourceKind::Screen(Some(source.id()))
                    },
                    name: if !window && Some(source.id()) == primary {
                        "Main screen".into()
                    } else if name.is_empty() {
                        format!("Screen {}", index + 1)
                    } else {
                        name
                    },
                });
            }
        }
        sources.extend(camera::sources());
        Ok(sources)
    }
}

/// Starts WebRTC's own capture of a screen or window, which hands its pictures to `sink`.
#[cfg(not(target_os = "ios"))]
pub(super) fn start_desktop(kind: &SourceKind, sink: Arc<Sink>) -> Result<DesktopCapturer> {
    let (window, id) = match *kind {
        SourceKind::Window(id) => (true, Some(id)),
        SourceKind::Screen(id) => (false, id),
        SourceKind::Camera(_) => bail!("A camera is not captured as a screen"),
    };
    let mut desktop = capturer(window, id.is_none())?;
    // Without its picker, macOS captures the main display when given no source.
    #[cfg(target_os = "macos")]
    let id = id.filter(|_| window);
    let selected = id
        .map(|id| {
            desktop
                .get_source_list()
                .into_iter()
                .find(|source| source.id() == id)
                .ok_or_else(|| anyhow!(gone(kind)))
        })
        .transpose()?;
    let over = gone(kind);
    desktop.start_capture(selected, move |frame| match frame {
        Ok(frame) => sink.bgra(frame.data(), frame.stride(), frame.width(), frame.height()),
        Err(CaptureError::Permanent) => {
            *sink.failure.lock().unwrap() = Some(anyhow!("The capture ended").context(over));
        }
        Err(CaptureError::Temporary) => {}
    });
    Ok(desktop)
}
