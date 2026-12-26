//! Start with Windows: a value under the current user's Run key that opens this copy at sign-in,
//! with `--minimized` when it should start in the notification area. The registry is the only
//! record, so the switches show what Windows will really do: Task Manager and Windows' own
//! settings switch such an entry off beside it, under StartupApproved. Other platforms have none.

/// The flag the Run entry passes for Start Minimized.
pub const MINIMIZED: &str = "--minimized";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Autostart {
    pub enabled: bool,
    pub minimized: bool,
}

pub const SUPPORTED: bool = cfg!(windows);

/// The command line Windows runs at sign-in.
pub fn command(exe: &std::path::Path, minimized: bool) -> String {
    let mut command = format!("\"{}\"", exe.display());
    if minimized {
        command.push(' ');
        command.push_str(MINIMIZED);
    }
    command
}

/// Whether a Run entry opens another copy than `exe`.
#[cfg(any(windows, test))]
fn elsewhere(entry: &str, exe: &std::path::Path) -> bool {
    let ours = command(exe, parse(Some(entry)).minimized);
    entry.trim().to_lowercase() != ours.to_lowercase()
}

/// Whether Windows skips an entry, by what Task Manager keeps about it: the first byte is odd
/// for one that was switched off there.
#[cfg(any(windows, test))]
fn switched_off(approval: &[u8]) -> bool {
    approval.first().is_some_and(|state| state % 2 == 1)
}

/// What an existing Run entry asks for.
pub fn parse(command: Option<&str>) -> Autostart {
    command.map_or_else(Autostart::default, |command| Autostart {
        enabled: true,
        minimized: command.split_whitespace().any(|part| part == MINIMIZED),
    })
}

#[cfg(windows)]
mod native {
    use windows_sys::Win32::System::Registry::{
        HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_BINARY, RRF_RT_REG_SZ, RegDeleteKeyValueW,
        RegGetValueW, RegSetKeyValueW,
    };

    const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    /// Where Task Manager's Startup apps and Windows' settings keep what they switched off.
    const APPROVED: &str =
        r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
    const NAME: &str = "Flexspeak";

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(Some(0)).collect()
    }

    pub fn read() -> Option<String> {
        let (path, name) = (wide(RUN), wide(NAME));
        let mut data = vec![0_u16; 1024];
        let mut bytes = (data.len() * 2) as u32;
        // SAFETY: the buffers outlive the call and `bytes` is the size of `data` in bytes.
        let result = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                path.as_ptr(),
                name.as_ptr(),
                RRF_RT_REG_SZ,
                std::ptr::null_mut(),
                data.as_mut_ptr().cast(),
                &mut bytes,
            )
        };
        if result != 0 {
            return None;
        }
        let length = data
            .iter()
            .position(|unit| *unit == 0)
            .unwrap_or(data.len());
        Some(String::from_utf16_lossy(&data[..length]))
    }

    /// What Windows keeps about the entry having been switched on or off elsewhere.
    pub fn approval() -> Vec<u8> {
        let (path, name) = (wide(APPROVED), wide(NAME));
        let mut data = [0_u8; 64];
        let mut bytes = data.len() as u32;
        // SAFETY: the buffers outlive the call and `bytes` is the size of `data`.
        let result = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                path.as_ptr(),
                name.as_ptr(),
                RRF_RT_REG_BINARY,
                std::ptr::null_mut(),
                data.as_mut_ptr().cast(),
                &mut bytes,
            )
        };
        if result != 0 {
            return Vec::new();
        }
        data[..(bytes as usize).min(data.len())].to_vec()
    }

    /// Forgets it, so that the entry counts again.
    pub fn approve() {
        let (path, name) = (wide(APPROVED), wide(NAME));
        // SAFETY: both are NUL-terminated buffers that outlive the call.
        unsafe {
            RegDeleteKeyValueW(HKEY_CURRENT_USER, path.as_ptr(), name.as_ptr());
        }
    }

    pub fn write(command: Option<&str>) -> Result<(), String> {
        let (path, name) = (wide(RUN), wide(NAME));
        // SAFETY: every pointer is to a NUL-terminated buffer that outlives the call.
        let result = unsafe {
            match command {
                Some(command) => {
                    let value = wide(command);
                    RegSetKeyValueW(
                        HKEY_CURRENT_USER,
                        path.as_ptr(),
                        name.as_ptr(),
                        REG_SZ,
                        value.as_ptr().cast(),
                        (value.len() * 2) as u32,
                    )
                }
                None => RegDeleteKeyValueW(HKEY_CURRENT_USER, path.as_ptr(), name.as_ptr()),
            }
        };
        // Removing an entry that isn't there leaves things as asked.
        const ERROR_FILE_NOT_FOUND: u32 = 2;
        if result == 0 || (command.is_none() && result == ERROR_FILE_NOT_FOUND) {
            Ok(())
        } else {
            let error = std::io::Error::from_raw_os_error(result as i32);
            Err(super::unchanged(&error))
        }
    }
}

/// Windows starts the same programs as before.
#[cfg(windows)]
fn unchanged(error: &std::io::Error) -> String {
    format!(
        "Windows' list of what starts with it can't be changed: {}.",
        crate::file_words::why(error)
    )
}

/// What Windows does at sign-in now.
#[cfg(windows)]
pub fn current() -> Autostart {
    let entry = parse(native::read().as_deref());
    Autostart {
        enabled: entry.enabled && !switched_off(&native::approval()),
        ..entry
    }
}

#[cfg(not(windows))]
pub fn current() -> Autostart {
    Autostart::default()
}

/// Adds, changes or removes the Run entry for this copy.
#[cfg(windows)]
pub fn set(wanted: Autostart) -> Result<(), String> {
    if !wanted.enabled {
        return native::write(None);
    }
    let exe = std::env::current_exe().map_err(|error| unchanged(&error))?;
    native::write(Some(&command(&exe, wanted.minimized)))?;
    native::approve();
    Ok(())
}

/// Points an entry that opens another copy at this one, for the installed copy: it was switched
/// on in the one this was installed from, which may be gone.
#[cfg(windows)]
pub fn follow() {
    let (Some(entry), Ok(exe)) = (native::read(), std::env::current_exe()) else {
        return;
    };
    if elsewhere(&entry, &exe) {
        let ours = command(&exe, parse(Some(&entry)).minimized);
        match native::write(Some(&ours)) {
            Ok(()) => tracing::info!("Start with Windows opens the installed copy from now on"),
            Err(error) => tracing::warn!(error, "Start with Windows still opens another copy"),
        }
    }
}

#[cfg(not(windows))]
pub fn follow() {}

#[cfg(not(windows))]
pub fn set(_: Autostart) -> Result<(), String> {
    Err("Starting with the computer is only available on Windows".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_run_entry_round_trips() {
        let exe = std::path::Path::new(r"C:\Users\Jan\AppData\Local\Flexspeak\flexspeak.exe");
        for minimized in [false, true] {
            let parsed = parse(Some(&command(exe, minimized)));
            assert_eq!(
                parsed,
                Autostart {
                    enabled: true,
                    minimized
                }
            );
        }
        assert_eq!(parse(None), Autostart::default());
    }

    #[test]
    fn an_entry_for_another_copy_is_told_from_this_ones() {
        let exe = std::path::Path::new(r"C:\Users\Jan\AppData\Local\Programs\Flexspeak.exe");
        let same = command(exe, true)
            .to_uppercase()
            .replace("MINIMIZED", "minimized");
        assert!(!elsewhere(&command(exe, false), exe));
        assert!(!elsewhere(&same, exe));
        let download = std::path::Path::new(r"C:\Users\Jan\Downloads\Flexspeak.exe");
        assert!(elsewhere(&command(download, true), exe));
    }

    #[test]
    fn an_entry_switched_off_in_task_manager_is_off() {
        assert!(!switched_off(&[]), "never touched there");
        assert!(!switched_off(&[2, 0, 0, 0]));
        assert!(!switched_off(&[6, 0, 0, 0]));
        assert!(switched_off(&[3, 0, 0, 0, 0x5c, 0x11]));
    }
}
