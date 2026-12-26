//! System notifications, for pokes, messages, watch requests and servers you are thrown off while
//! Flexspeak is behind other windows.
//!
//! Each platform uses what it ships with: Notification Center on macOS (an `osascript`
//! fallback outside an app bundle), a toast on Windows, and `notify-send` on Linux. Delivery is
//! best effort: a missing helper or a denied permission only means no banner, never an error
//! dialog. The text never passes through a shell; it travels as arguments, or inside the toast.
//!
//! A click on a Windows toast opens a link of the app's own (`SCHEME`), which starts Flexspeak
//! again: `rune::single_instance` hands the link to the copy that runs, and `ui::run` takes it
//! from there. The link holds a number and nothing about you or anybody else; what the number
//! stands for only this run knows ([`Links`]).

// Tests count notifications instead of showing them.
#![cfg_attr(test, allow(dead_code))]

use std::collections::VecDeque;

use crate::{chat::Scope, hub::SessionId};

/// The scheme of the links a click on a notification opens. Windows only: `register` names this
/// copy for it, and `--uninstall` takes that away again.
pub const SCHEME: &str = "flexspeak-notice";

/// What a notification is about, and so what a click on it brings up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum About {
    /// Messages for you in this conversation.
    Messages(SessionId, Scope),
    /// A poke, from the person filed under this key.
    Poke(SessionId, String),
    /// Somebody asking to watch a stream of yours.
    Watch(SessionId),
    /// Your microphone, which came on as you connected.
    Microphone(SessionId),
    /// The server at this address, which you aren't on any more or couldn't get to.
    Server(String),
    Caffeine,
}

/// The links of the notifications shown lately. A link from an earlier run, or one somebody made
/// up, stands for nothing: a random word of this run's is part of each.
pub struct Links {
    run: String,
    next: u64,
    kept: VecDeque<Kept>,
}

struct Kept {
    number: u64,
    about: About,
    /// Its notification was shown and not taken away again.
    out: bool,
}

impl Default for Links {
    fn default() -> Self {
        Self {
            run: format!("{:032x}", crate::chat_share::key()),
            next: 1,
            kept: VecDeque::new(),
        }
    }
}

impl Links {
    /// More than these at once, and a click on the oldest only brings the window forward.
    const KEPT: usize = 64;

    /// The link for the notification about `about` that is shown now: the one it had before, so
    /// that Windows puts the newer notification in the older one's place.
    pub fn link(&mut self, about: About) -> String {
        let number = match self.kept.iter_mut().find(|kept| kept.about == about) {
            Some(kept) => {
                kept.out = true;
                kept.number
            }
            None => {
                let number = self.next;
                self.next += 1;
                if self.kept.len() == Self::KEPT {
                    self.kept.pop_front();
                }
                self.kept.push_back(Kept {
                    number,
                    about,
                    out: true,
                });
                number
            }
        };
        self.written(number)
    }

    fn written(&self, number: u64) -> String {
        format!("{SCHEME}://open/{}/{number}", self.run)
    }

    /// What the notifications are about that were shown and not taken away again.
    pub fn out(&self) -> impl Iterator<Item = &About> {
        self.kept
            .iter()
            .filter(|kept| kept.out)
            .map(|kept| &kept.about)
    }

    /// The link to take the notification about `about` away by. A click on it still leads there.
    pub fn take_back(&mut self, about: &About) -> Option<String> {
        let kept = self
            .kept
            .iter_mut()
            .find(|kept| kept.out && kept.about == *about)?;
        kept.out = false;
        let number = kept.number;
        Some(self.written(number))
    }

    pub fn about(&self, link: &str) -> Option<&About> {
        let (scheme, rest) = link.split_once("://")?;
        let number = rest
            .strip_prefix("open/")?
            .strip_prefix(self.run.as_str())?
            .strip_prefix('/')?;
        let number: u64 = number.trim_end_matches('/').parse().ok()?;
        self.kept
            .iter()
            .find(|kept| scheme.eq_ignore_ascii_case(SCHEME) && kept.number == number)
            .map(|kept| &kept.about)
    }
}

/// Whether the app was started with a notification's link.
pub fn is_link(argument: &str) -> bool {
    argument
        .split_once("://")
        .is_some_and(|(scheme, _)| scheme.eq_ignore_ascii_case(SCHEME))
}

/// Shows `title` and `body` as a system notification without blocking the caller. `link` opens
/// with a click on it, on Windows.
pub fn show(title: &str, body: &str, link: String) {
    let (title, body) = (clean(title, 64), clean(body, 240));
    let _ = std::thread::Builder::new()
        .name("flexspeak-notify".into())
        .spawn(move || {
            if let Err(error) = platform::show(&title, &body, &link) {
                tracing::info!(%error, "system notification not shown");
            }
        });
}

/// Takes the notification with this link away again, once what it said has been seen or dealt
/// with. Windows keeps them in its notification centre otherwise; elsewhere this does nothing.
pub fn withdraw(link: String) {
    #[cfg(windows)]
    let _ = std::thread::Builder::new()
        .name("flexspeak-notify".into())
        .spawn(move || {
            // It may have been closed there, or turned away by Windows.
            if let Err(error) = platform::withdraw(&link) {
                tracing::debug!("System notification not taken away: {error}");
            }
        });
    #[cfg(not(windows))]
    drop(link);
}

/// Control characters dropped, length bounded.
fn clean(text: &str, limit: usize) -> String {
    text.chars()
        .filter(|c| !c.is_control())
        .take(limit)
        .collect()
}

#[cfg(target_os = "macos")]
mod platform {
    use std::process::Command;

    use block2::RcBlock;
    use objc2::runtime::Bool;
    use objc2_foundation::{NSError, NSString};
    use objc2_user_notifications::{
        UNAuthorizationOptions, UNMutableNotificationContent, UNNotificationRequest,
        UNUserNotificationCenter,
    };

    pub fn show(title: &str, body: &str, _link: &str) -> Result<(), String> {
        // Notification Center needs the bundle's identity; `cargo run` has none.
        let bundled = std::env::current_exe().is_ok_and(|exe| {
            exe.ancestors()
                .any(|path| path.extension().is_some_and(|extension| extension == "app"))
        });
        if bundled {
            center(title, body);
            Ok(())
        } else {
            let status = Command::new("/usr/bin/osascript")
                .args([
                    "-e",
                    "on run argv",
                    "-e",
                    "display notification (item 2 of argv) with title (item 1 of argv)",
                    "-e",
                    "end run",
                    title,
                    body,
                ])
                .status()
                .map_err(|error| error.to_string())?;
            status
                .success()
                .then_some(())
                .ok_or_else(|| format!("osascript exited with {status}"))
        }
    }

    fn center(title: &str, body: &str) {
        let center = UNUserNotificationCenter::currentNotificationCenter();
        // macOS asks once; later calls return the stored answer at once.
        let asked = RcBlock::new(|_granted: Bool, _error: *mut NSError| {});
        center.requestAuthorizationWithOptions_completionHandler(
            UNAuthorizationOptions::Alert,
            &asked,
        );
        let content = UNMutableNotificationContent::new();
        content.setTitle(&NSString::from_str(title));
        content.setBody(&NSString::from_str(body));
        let id = format!(
            "flexspeak-poke-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|elapsed| elapsed.as_millis())
                .unwrap_or_default()
        );
        let request = UNNotificationRequest::requestWithIdentifier_content_trigger(
            &NSString::from_str(&id),
            &content,
            None,
        );
        center.addNotificationRequest_withCompletionHandler(&request, None);
    }
}

#[cfg(windows)]
mod platform {
    use std::{path::Path, sync::Once};

    use windows::{
        Data::Xml::Dom::XmlDocument,
        UI::Notifications::{
            NotificationSetting, ToastNotification, ToastNotificationManager, ToastNotifier,
        },
    };
    use windows_core::HSTRING;

    use super::SCHEME;

    /// The toast's sender. Windows shows toasts from unpackaged apps once this ID is registered.
    const APP_ID: &str = "io.venator.flexspeak";
    const GROUP: &str = "notices";

    pub fn show(title: &str, body: &str, link: &str) -> Result<(), String> {
        static REGISTERED: Once = Once::new();
        // Again in each run: this copy may lie somewhere else than the one that did it last.
        REGISTERED.call_once(|| {
            let registered = std::env::current_exe()
                .map_err(|error| error.to_string())
                .and_then(|exe| entries(&exe).iter().try_for_each(write));
            if let Err(error) = registered {
                tracing::warn!("Notifications are not registered with Windows: {error}");
            }
        });
        let notifier = notifier(APP_ID).map_err(|error| error.to_string())?;
        // Showing one anyway goes nowhere and reports nothing. An app Windows hasn't seen one
        // from yet has no setting to read.
        if let Ok(setting) = notifier.Setting()
            && setting != NotificationSetting::Enabled
        {
            return Err("Notifications from Flexspeak are turned off in Windows".into());
        }
        toast(title, body, link)
            .and_then(|toast| notifier.Show(&toast))
            .map_err(|error| error.to_string())
    }

    pub fn withdraw(link: &str) -> windows_core::Result<()> {
        take_away(APP_ID, link)
    }

    fn take_away(app: &str, link: &str) -> windows_core::Result<()> {
        ToastNotificationManager::History()?.RemoveGroupedTagWithId(
            &tag(link),
            &HSTRING::from(GROUP),
            &HSTRING::from(app),
        )
    }

    fn notifier(app: &str) -> windows_core::Result<ToastNotifier> {
        ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(app))
    }

    /// The number at the link's end, which one about the same shares.
    fn tag(link: &str) -> HSTRING {
        HSTRING::from(link.rsplit('/').next().unwrap_or_default())
    }

    fn toast(title: &str, body: &str, link: &str) -> windows_core::Result<ToastNotification> {
        let xml = XmlDocument::new()?;
        xml.LoadXml(&HSTRING::from(content(title, body, link)))?;
        let toast = ToastNotification::CreateToastNotification(&xml)?;
        // One with the same tag takes the older one's place among the notifications.
        toast.SetTag(&tag(link))?;
        toast.SetGroup(&HSTRING::from(GROUP))?;
        Ok(toast)
    }

    /// The toast as Windows reads it. It makes no sound: the app plays its own.
    pub(super) fn content(title: &str, body: &str, link: &str) -> String {
        format!(
            r#"<toast activationType="protocol" launch="{}"><visual><binding template="ToastGeneric"><text>{}</text><text>{}</text></binding></visual><audio silent="true"/></toast>"#,
            escape(link),
            escape(title),
            escape(body)
        )
    }

    fn escape(text: &str) -> String {
        let mut escaped = String::with_capacity(text.len());
        for c in text.chars() {
            match c {
                '&' => escaped.push_str("&amp;"),
                '<' => escaped.push_str("&lt;"),
                '>' => escaped.push_str("&gt;"),
                '"' => escaped.push_str("&quot;"),
                '\'' => escaped.push_str("&apos;"),
                // No XML may hold these two.
                '\u{fffe}' | '\u{ffff}' => {}
                c => escaped.push(c),
            }
        }
        escaped
    }

    /// A text value under the current user's `Software\Classes`.
    #[derive(Debug, PartialEq, Eq)]
    pub(super) struct Entry {
        pub key: String,
        pub name: &'static str,
        pub value: String,
    }

    /// What Windows has to know: the name over the toasts, and that `exe` opens their links.
    /// `--uninstall` removes both keys (`crate::install`).
    pub(super) fn entries(exe: &Path) -> [Entry; 4] {
        let entry = |key: String, name, value: String| Entry { key, name, value };
        [
            entry(
                format!(r"AppUserModelId\{APP_ID}"),
                "DisplayName",
                "Flexspeak".into(),
            ),
            entry(SCHEME.into(), "", "URL:Flexspeak notification".into()),
            entry(SCHEME.into(), "URL Protocol", String::new()),
            entry(
                format!(r"{SCHEME}\shell\open\command"),
                "",
                format!("\"{}\" \"%1\"", exe.display()),
            ),
        ]
    }

    fn write(entry: &Entry) -> Result<(), String> {
        use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, REG_SZ, RegSetKeyValueW};
        let wide = |text: &str| -> Vec<u16> { text.encode_utf16().chain(Some(0)).collect() };
        let key = wide(&format!(r"Software\Classes\{}", entry.key));
        let (name, value) = (wide(entry.name), wide(&entry.value));
        // SAFETY: every pointer is to a NUL-terminated buffer that outlives the call.
        let result = unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                name.as_ptr(),
                REG_SZ,
                value.as_ptr().cast(),
                (value.len() * 2) as u32,
            )
        };
        if result == 0 {
            Ok(())
        } else {
            Err(std::io::Error::from_raw_os_error(result as i32).to_string())
        }
    }

    /// Whether Windows takes a notification and lets it be taken away again. It goes to the
    /// notification centre without a banner, from a sender of the test's own, since Flexspeak's
    /// may be turned off on this computer. The sender's key goes with it.
    #[cfg(test)]
    #[test]
    #[ignore = "puts a notification in this computer's notification centre for a moment"]
    fn windows_takes_a_notification_and_gives_it_back() {
        use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RegDeleteTreeW};
        const SENDER: &str = "io.venator.flexspeak.test";
        struct Clean;
        impl Drop for Clean {
            fn drop(&mut self) {
                for key in [
                    format!(r"Software\Classes\AppUserModelId\{SENDER}"),
                    format!(
                        r"Software\Microsoft\Windows\CurrentVersion\Notifications\Settings\{SENDER}"
                    ),
                ] {
                    let key: Vec<u16> = key.encode_utf16().chain(Some(0)).collect();
                    // SAFETY: the key is NUL-terminated and names only this test's own.
                    unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, key.as_ptr()) };
                }
            }
        }
        let _clean = Clean;
        write(&Entry {
            key: format!(r"AppUserModelId\{SENDER}"),
            name: "DisplayName",
            value: "Flexspeak Test".into(),
        })
        .unwrap();
        let link = format!("{SCHEME}://open/test/987654");
        let toast = toast("Flexspeak test", "Taken away again at once.", &link).unwrap();
        toast.SetSuppressPopup(true).unwrap();
        notifier(SENDER).unwrap().Show(&toast).unwrap();
        let there = || {
            let history = ToastNotificationManager::History().unwrap();
            let shown = history.GetHistoryWithId(&HSTRING::from(SENDER)).unwrap();
            shown
                .into_iter()
                .any(|toast: ToastNotification| toast.Tag().is_ok_and(|shown| shown == tag(&link)))
        };
        let within = |wanted: bool| {
            (0..100).any(|_| {
                std::thread::sleep(std::time::Duration::from_millis(20));
                there() == wanted
            })
        };
        assert!(within(true), "not in the notification centre");
        take_away(SENDER, &link).unwrap();
        assert!(within(false), "still there");
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
mod platform {
    pub fn show(title: &str, body: &str, _link: &str) -> Result<(), String> {
        let status = std::process::Command::new("notify-send")
            .args(["--app-name=Flexspeak", "--icon=flexspeak", title, body])
            .status()
            .map_err(|error| error.to_string())?;
        status
            .success()
            .then_some(())
            .ok_or_else(|| format!("notify-send exited with {status}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notification_text_drops_control_characters_and_is_bounded() {
        assert_eq!(clean("a\nb\u{7}c", 64), "abc");
        assert_eq!(clean(&"x".repeat(500), 240).len(), 240);
    }

    #[test]
    fn a_link_leads_to_what_its_notification_was_about_and_says_nothing_of_it() {
        let mut links = Links::default();
        let mara = About::Messages(SessionId(1), Scope::Private("uid-mara".into()));
        let first = links.link(mara.clone());
        let second = links.link(About::Watch(SessionId(2)));
        assert_ne!(first, second);
        assert!(is_link(&first) && !first.contains("mara"), "{first}");
        assert_eq!(links.about(&first), Some(&mara));
        assert_eq!(links.about(&second), Some(&About::Watch(SessionId(2))));
        // Windows may write the scheme its own way, and end the link with a slash.
        let written = format!("{}/", first.replace(SCHEME, "Flexspeak-Notice"));
        assert!(is_link(&written));
        assert_eq!(links.about(&written), Some(&mara));
        // The next one about the same takes its place.
        assert_eq!(links.link(mara.clone()), first);
        // Taken away, its link still leads there, and the next one has it again.
        assert_eq!(links.out().count(), 2);
        assert_eq!(links.take_back(&mara).as_ref(), Some(&first));
        assert_eq!(links.take_back(&mara), None, "once");
        assert!(links.out().eq([&About::Watch(SessionId(2))]));
        assert_eq!(links.about(&first), Some(&mara));
        assert_eq!(links.link(mara), first);
        assert_eq!(links.out().count(), 2);

        for made_up in [
            "flexspeak-notice://open",
            "flexspeak-notice://open/1",
            "flexspeak-notice://open/0123/1",
            "flexspeak-notice://",
            "https://open/1",
        ] {
            assert_eq!(links.about(made_up), None, "{made_up}");
        }
        assert_eq!(Links::default().about(&first), None, "an earlier run's");
    }

    #[test]
    fn only_the_latest_links_are_kept() {
        let mut links = Links::default();
        let all: Vec<String> = (0..=Links::KEPT as u64)
            .map(|id| links.link(About::Watch(SessionId(id))))
            .collect();
        assert_eq!(links.about(&all[0]), None);
        assert!(all[1..].iter().all(|link| links.about(link).is_some()));
    }

    #[cfg(windows)]
    #[test]
    fn a_name_can_not_change_what_the_toast_is() {
        use windows::Data::Xml::Dom::XmlDocument;
        let title = "</text><image src=\"x\"/> & 'Mara'\u{fffe}";
        let link = Links::default().link(About::Caffeine);
        let xml = platform::content(title, "a < b", &link);
        assert_eq!(xml.matches("<text>").count(), 2);
        assert!(!xml.contains("<image"), "{xml}");
        // Windows' own reader takes it, and finds the words and the link as they were.
        let document = XmlDocument::new().unwrap();
        document.LoadXml(&xml.into()).unwrap();
        let toast = document.DocumentElement().unwrap();
        assert_eq!(toast.GetAttribute(&"launch".into()).unwrap(), link.as_str());
        assert_eq!(
            toast.InnerText().unwrap(),
            "</text><image src=\"x\"/> & 'Mara'a < b"
        );
    }

    #[cfg(windows)]
    #[test]
    fn this_copy_opens_the_links_and_uninstalling_removes_every_key() {
        let exe = std::path::Path::new(r"C:\Users\A B\Downloads\Flexspeak.exe");
        let entries = platform::entries(exe);
        assert_eq!(entries[3].key, r"flexspeak-notice\shell\open\command");
        assert_eq!(
            entries[3].value,
            r#""C:\Users\A B\Downloads\Flexspeak.exe" "%1""#
        );
        for entry in &entries {
            let mut parts = entry.key.split('\\');
            let removed = match parts.next().unwrap() {
                "AppUserModelId" => format!(r"AppUserModelId\{}", parts.next().unwrap()),
                scheme => scheme.to_owned(),
            };
            let line = format!(r"Remove-Item -Path 'HKCU:\Software\Classes\{removed}' -Recurse");
            assert!(crate::install::UNINSTALL.contains(&line), "{line}");
        }
    }
}
