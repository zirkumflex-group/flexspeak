//! Files in chat, from the message box to the previews of those sent, and the chat's settings.

use std::sync::LazyLock;

use super::chat::{chat_tabs, say};
use super::chat_history::writer;
use super::connected::connected;
use super::settings_pages::settings_at;
use crate::chat_preview::Shared;
use crate::{App, SettingsPage, chat, settings};

/// On the server the backend keeps channel history for, the Lobby shows what was said there
/// last night, read back after you came in, above what you saw said since.
pub fn chat_shared_history(s: &mut App) {
    connected(s);
    s.chat_options.hidden = false;
    let midnight = chrono::Local::now()
        .date_naive()
        .and_hms_opt(0, 0, 0)
        .and_then(|time| time.and_local_timezone(chrono::Local).single())
        .map_or(0, |time| time.timestamp());
    s.server_mut().chat.enter(1, "Lobby");
    say(
        s,
        chat::Scope::Channel,
        false,
        "Theo",
        "Lobby",
        "morning! still on for tonight?",
        "09:12",
    );
    let kept = |number: i64, own: bool, from: &str, text: &str, before: i64| chat::KeptLine {
        number,
        at_ms: (midnight - before * 60) * 1000,
        own,
        from: from.into(),
        who: writer(from),
        text: text.into(),
    };
    s.server_mut().chat.merge_kept(
        1,
        "Lobby",
        vec![
            kept(1, false, "Mara", "anyone up for a round tomorrow?", 150),
            kept(2, false, "Theo", "after 8, I'm in", 148),
            kept(3, true, "Jan", "same, see you then", 146),
        ],
    );
}

/// On the backend's server, files on their way from the chat: one on Files whose line couldn't
/// be posted, one turned away, one going and one waiting. The paperclip shows by the send
/// button.
pub fn chat_files(s: &mut App) {
    use crate::chat_files::Source;
    chat_tabs(s);
    let session = s.server_mut();
    session.files_ready = true;
    let files = &mut session.files;
    let room = |n: u32| flexspeak_api::ChatFile {
        upload_url: format!("https://files.zirkumflex.io/api/v1/chat/uploads/{n}"),
        upload_token: String::new(),
        link: format!("https://files.zirkumflex.io/share#{n}"),
        expires_at: 0,
    };
    let mut add = |name: &str, size: u64| {
        files
            .add(
                chat::Scope::Channel,
                1,
                Source::Path(name.into()),
                name.into(),
                size,
            )
            .unwrap_or_default()
    };
    let held = add("raid-notes.pdf", 2_400_000);
    let turned = add("patch-day-vod.mp4", 18_500_000_000);
    let going = add("Clip 2026-12-08 21-14.mp4", 845_000_000);
    add("screenshot.png", 1_300_000);
    files.next();
    files.asked(held, Ok(room(1)));
    files.sent(held, Ok(()));
    files.held(held, "You left the channel it was for.".into());
    files.next();
    files.asked(
        turned,
        Err(flexspeak_api::Problem {
            error: flexspeak_api::problem::SLOW_DOWN.into(),
            message: "Files sent in a day can come to 50 GB, and 41.2 GB went in the last day. Wait a while or send a smaller file."
                .into(),
            tries_left: None,
        }),
    );
    files.next();
    files.asked(going, Ok(room(3)));
    files.progress(going, 312_000_000, Some(9_400_000.0));
}

pub fn chat_files_light(s: &mut App) {
    chat_files(s);
    s.appearance.scheme = settings::ColorScheme::Light;
}

/// As many files as the list takes, one on its way: the list scrolls under a line that says how
/// far along they are, and leaves the message box and some of the conversation in view.
pub fn chat_files_many(s: &mut App) {
    use crate::chat_files::{LISTED, Source};
    chat_tabs(s);
    let session = s.server_mut();
    session.files_ready = true;
    let files = &mut session.files;
    let mut first = None;
    for n in 1..=LISTED {
        let name = format!("raid-{n:02}.png");
        let id = files
            .add(
                chat::Scope::Channel,
                1,
                Source::Path(name.clone().into()),
                name,
                1_200_000 + n as u64 * 37_000,
            )
            .unwrap_or_default();
        first.get_or_insert(id);
    }
    let first = first.unwrap_or_default();
    files.next();
    files.asked(
        first,
        Ok(flexspeak_api::ChatFile {
            upload_url: "https://files.zirkumflex.io/api/v1/chat/uploads/1".into(),
            upload_token: String::new(),
            link: "https://files.zirkumflex.io/share#1".into(),
            expires_at: 0,
        }),
    );
    files.progress(first, 700_000, Some(2_100_000.0));
}

/// Files dragged over the chat on the backend's server.
pub fn chat_files_drop(s: &mut App) {
    chat_tabs(s);
    s.server_mut().files_ready = true;
    s.ui.chat_drop = true;
}

pub fn chat_files_drop_light(s: &mut App) {
    chat_files_drop(s);
    s.appearance.scheme = settings::ColorScheme::Light;
}

/// Puts a file in the message box as dropping or pasting does; a picture gets its thumbnail.
pub fn attach(s: &mut App, name: &str, size: u64) {
    use crate::chat_files::Source;
    let session = s.server_mut();
    let picture = crate::chat_preview::Kind::of(name) == crate::chat_preview::Kind::Image;
    if let Ok(id) = session.staged.add(
        Source::Bytes(std::sync::Arc::from(vec![0u8; size as usize])),
        name.into(),
        size,
    ) {
        session.chat.attached.push(id);
        if picture {
            session.staged.thumbnail(id, scene_picture(96, 54));
        }
    }
}

/// On the backend's server, three files dropped on the chat wait in the message box under who
/// gets them, with a line being written: nothing has gone yet.
pub fn chat_attached(s: &mut App) {
    chat_tabs(s);
    s.server_mut().files_ready = true;
    attach(s, "Image 2026-12-08 21.14.07.png", 1_340_000);
    attach(s, "raid-notes-week-49.pdf", 2_400_000);
    attach(s, "boss-timers.zip", 18_200_000);
    s.server_mut().chat.draft = "tonight's plan, have a look".into();
    s.ui.chat_input.focused = true;
}

pub fn chat_attached_light(s: &mut App) {
    chat_attached(s);
    s.appearance.scheme = settings::ColorScheme::Light;
}

/// A screenshot pasted on its own: the box asks for an optional message, and Enter sends it.
pub fn chat_attached_one(s: &mut App) {
    chat_tabs(s);
    s.server_mut().files_ready = true;
    attach(s, "Image 2026-12-08 21.14.07.png", 1_340_000);
    s.ui.chat_input.focused = true;
}

/// Both lists full: as many files on their way as can be, and eight more waiting in the box. At
/// `--size 760x560` each is a line.
pub fn chat_attached_busy(s: &mut App) {
    chat_files_many(s);
    for n in 1..=8 {
        attach(
            s,
            &format!("raid-{:02}.png", 20 + n),
            1_100_000 + n * 41_000,
        );
    }
}

/// All three lists at once: files waiting, files on their way, and three being saved, one of
/// which broke off.
pub fn chat_files_everywhere(s: &mut App) {
    use crate::chat_preview::{Download, Saving};
    use std::sync::{Arc, atomic::AtomicBool};
    chat_attached_busy(s);
    let running = || Saving::Running(Arc::new(AtomicBool::new(false)));
    for (n, name, got, total, state) in [
        (
            1,
            "Raid Helper Setup 2.4.exe",
            7_100_000,
            18_300_000,
            running(),
        ),
        (2, "boss-kill.jpg", 1_200_000, 3_400_000, running()),
        (
            3,
            "modpack-1.20.zip",
            0,
            48_200_000,
            Saving::Failed("The download broke off.".into()),
        ),
    ] {
        s.previews.show_download(
            &format!("{:A<43}", format!("scene{n}")),
            Download {
                shared: scene_shared(n, name),
                name: name.into(),
                path: Some(format!("C:\\Users\\jan\\Downloads\\{name}").into()),
                got,
                total,
                state,
            },
        );
    }
}

pub fn chat_files_everywhere_light(s: &mut App) {
    chat_files_everywhere(s);
    s.appearance.scheme = settings::ColorScheme::Light;
}

/// The same with the files being sent opened by a press on their line: the others are a line
/// each, and in a small window it takes most of the conversation's place.
pub fn chat_files_opened(s: &mut App) {
    chat_files_everywhere(s);
    s.ui.chat_files
        .pick(super::super::file_lists::Files::Sending, true);
}

/// Puts a folder in the message box as dropping it does, counted or still being counted.
fn attach_folder(s: &mut App, name: &str, files: u64, bytes: u64, counted: bool) {
    use crate::{chat_files::Source, folder_zip::Count};
    let session = s.server_mut();
    let folder = Source::Folder(name.into());
    if let Ok(id) = session.staged.add(folder, name.into(), 0) {
        let count = Count { files, bytes };
        session.staged.counted(id, count, counted);
        session.chat.attached.push(id);
    }
}

/// Two folders dropped on the chat with a picture: one counted, and so ready to go, the other
/// still being counted.
pub fn chat_folder(s: &mut App) {
    chat_attached_one(s);
    attach_folder(s, "Raid logs week 51", 1_284, 3_200_000_000, true);
    attach_folder(s, "addons", 18_402, 845_000_000, false);
}

pub fn chat_folder_light(s: &mut App) {
    chat_folder(s);
    s.appearance.scheme = settings::ColorScheme::Light;
}

/// One folder on its own, counted: Enter zips and sends it.
pub fn chat_folder_one(s: &mut App) {
    chat_tabs(s);
    s.server_mut().files_ready = true;
    attach_folder(s, "Raid logs week 51", 1_284, 3_200_000_000, true);
    s.ui.chat_input.focused = true;
}

/// Sent folders: one being zipped beside a file on its way, one that couldn't be, one waiting.
pub fn chat_folder_zipping(s: &mut App) {
    use crate::chat_files::Source;
    chat_tabs(s);
    let session = s.server_mut();
    session.files_ready = true;
    let files = &mut session.files;
    let mut add = |name: &str, source: Source, size: u64| {
        files
            .add(chat::Scope::Channel, 1, source, name.into(), size)
            .unwrap_or_default()
    };
    let folder = |name: &str| Source::Folder(name.into());
    let clip = "Clip 2026-12-08 21-14.mp4";
    let locked = add("Outlook", folder("Outlook"), 2_100_000_000);
    let logs = add(
        "Raid logs week 51",
        folder("Raid logs week 51"),
        3_200_000_000,
    );
    let going = add(clip, Source::Path(clip.into()), 845_000_000);
    add("addons", folder("addons"), 845_000_000);
    files.next();
    files.zipped(
        locked,
        Err("mail.pst can't be read: another program is using it.".into()),
    );
    files.next();
    files.zipping(logs, 1_340_000_000);
    files.next();
    files.asked(
        going,
        Ok(flexspeak_api::ChatFile {
            upload_url: "https://files.zirkumflex.io/api/v1/chat/uploads/1".into(),
            upload_token: String::new(),
            link: "https://files.zirkumflex.io/share#1".into(),
            expires_at: 0,
        }),
    );
    files.progress(going, 312_000_000, Some(9_400_000.0));
}

pub fn chat_folder_zipping_light(s: &mut App) {
    chat_folder_zipping(s);
    s.appearance.scheme = settings::ColorScheme::Light;
}

/// A file sent in chat, as its line reads, from `from` in the Lobby; returns its link's secret.
pub fn file_line(s: &mut App, from: &str, name: &str, size: u64, time: &str, n: u32) -> String {
    let token = format!("{:A<43}", format!("scene{n}"));
    let text = line_of(&token, name, size);
    say(
        s,
        chat::Scope::Channel,
        from == "Jan",
        from,
        "Lobby",
        &text,
        time,
    );
    token
}

/// The line of a file sent in chat, as its card and its download start from.
fn scene_shared(n: u32, name: &str) -> Option<Shared> {
    let token = format!("{:A<43}", format!("scene{n}"));
    Shared::parse(&line_of(&token, name, 48_200_000))
}

fn line_of(token: &str, name: &str, size: u64) -> String {
    use chrono::TimeZone;
    let link = format!("{}/share#{token}", crate::chat_preview::ORIGIN);
    // A fixed day, so the shot doesn't change with the date it is taken on.
    let expires = chrono::Local
        .with_ymd_and_hms(2026, 12, 15, 12, 0, 0)
        .single()
        .map_or(0, |when| when.timestamp());
    crate::chat_files::message(name, size, &link, expires)
}

/// A picture whose preview broke too often to be loaded again by itself.
pub fn chat_file_broken(s: &mut App) {
    use crate::chat_preview::Failure;
    chat_tabs(s);
    let lost = file_line(s, "Mara", "boss-kill.jpg", 3_400_000, "21:20", 5);
    let failure = Failure::Broken("The download broke off.".into());
    s.previews.show(&lost, Err(failure));
    s.server_mut().chat.mark_seen(chat::Layout::Tabs);
}

/// A dusk over hills, drawn here: a screenshot someone sent.
fn scene_picture(width: u32, height: u32) -> crate::chat_preview::Picture {
    let mut rgba = Vec::with_capacity((width * height * 4) as usize);
    let mix = |a: [f32; 3], b: [f32; 3], t: f32| -> [f32; 3] {
        let t = t.clamp(0.0, 1.0);
        [
            a[0] + (b[0] - a[0]) * t,
            a[1] + (b[1] - a[1]) * t,
            a[2] + (b[2] - a[2]) * t,
        ]
    };
    for y in 0..height {
        for x in 0..width {
            let (u, v) = (x as f32 / width as f32, y as f32 / height as f32);
            let mut color = mix([38.0, 44.0, 102.0], [246.0, 158.0, 96.0], v / 0.62);
            let (dx, dy) = (u - 0.68, (v - 0.5) * height as f32 / width as f32);
            let sun = (dx * dx + dy * dy).sqrt();
            if sun < 0.055 {
                color = [255.0, 226.0, 168.0];
            } else if sun < 0.12 {
                color = mix(color, [255.0, 214.0, 150.0], (0.12 - sun) / 0.065 * 0.45);
            }
            let far = 0.56 + 0.05 * (u * 9.0).sin() + 0.03 * (u * 23.0 + 1.0).sin();
            let near = 0.70 + 0.06 * (u * 5.0 + 2.0).sin() + 0.02 * (u * 31.0).sin();
            if v > near {
                color = mix([42.0, 30.0, 58.0], [22.0, 18.0, 34.0], (v - near) / 0.3);
            } else if v > far {
                color = mix([104.0, 74.0, 120.0], [70.0, 52.0, 96.0], (v - far) / 0.15);
            }
            rgba.extend([color[0] as u8, color[1] as u8, color[2] as u8, 255]);
        }
    }
    crate::chat_preview::Picture {
        width,
        height,
        rgba,
    }
}

const SCENE_CODE: &str = "// raid_timer.rs: the pulls for tonight
use std::time::Duration;

pub struct Pull {
    pub name: &'static str,
    pub at: Duration,
}

pub const PULLS: [Pull; 3] = [
    Pull { name: \"Left adds\", at: Duration::from_secs(45) },
    Pull { name: \"Boss\", at: Duration::from_secs(120) },
    Pull { name: \"Burn phase\", at: Duration::from_secs(300) },
];

/// The next pull after `after` into the fight.
pub fn next(after: Duration) -> Option<&'static Pull> {
    PULLS.iter().find(|pull| pull.at > after)
}";

const SCENE_MARKDOWN: &str = "# Raid night

**Start:** 21:30 in *Raid night*, voice on.

## Pulls
1. Tank pulls left, we burn the adds
2. Boss at two minutes: stack behind Ines
3. Burn phase, everything on cooldown

> Bring potions. We wipe without them.

Route: https://www.example.org/raid";

/// Files in the channel: a picture and a code file, as their cards show them.
pub fn chat_file_cards(s: &mut App) {
    use crate::chat_preview::{Body, Fetched};
    chat_tabs(s);
    let picture = file_line(s, "Mara", "dusk-over-the-hills.png", 1_840_000, "21:12", 1);
    let code = file_line(s, "Ines", "raid_timer.rs", 612, "21:14", 2);
    s.previews.show(
        &picture,
        Ok(Fetched {
            name: "dusk-over-the-hills.png".into(),
            size: 1_840_000,
            expires_at: 0,
            body: Body::Image {
                thumbnail: scene_picture(480, 270),
                natural: (1920, 1080),
            },
        }),
    );
    s.previews.show(
        &code,
        Ok(Fetched {
            name: "raid_timer.rs".into(),
            size: 612,
            expires_at: 0,
            body: Body::Text {
                text: SCENE_CODE.into(),
                cut: false,
            },
        }),
    );
    s.server_mut().chat.mark_seen(chat::Layout::Tabs);
}

pub fn chat_file_cards_light(s: &mut App) {
    chat_file_cards(s);
    s.appearance.scheme = settings::ColorScheme::Light;
}

/// The code file shown whole.
pub fn chat_file_code_open(s: &mut App) {
    chat_file_cards(s);
    s.previews.toggle(&format!("{:A<43}", "scene2"));
}

/// Notes in Markdown, rendered, and a zip's list of files.
pub fn chat_file_text(s: &mut App) {
    use crate::chat_preview::{Body, Fetched};
    chat_tabs(s);
    let notes = file_line(s, "Ines", "raid-notes.md", 284, "21:16", 3);
    let mods = file_line(s, "Theo", "modpack-1.20.zip", 48_200_000, "21:18", 4);
    s.previews.show(
        &notes,
        Ok(Fetched {
            name: "raid-notes.md".into(),
            size: 284,
            expires_at: 0,
            body: Body::Text {
                text: SCENE_MARKDOWN.into(),
                cut: false,
            },
        }),
    );
    let files = [
        ("mods/fabric-api-0.92.2.jar", 2_140_000),
        ("mods/sodium-0.5.8.jar", 1_020_000),
        ("mods/iris-1.7.0.jar", 2_610_000),
        ("mods/lithium-0.11.2.jar", 690_000),
        ("config/sodium-options.json", 1_200),
        ("shaderpacks/Complementary-r5.2.zip", 4_820_000),
        ("resourcepacks/Faithful-32x.zip", 36_400_000),
        ("README.txt", 2_300),
    ];
    s.previews.show(
        &mods,
        Ok(Fetched {
            name: "modpack-1.20.zip".into(),
            size: 48_200_000,
            expires_at: 0,
            body: Body::Zip {
                files: files
                    .iter()
                    .map(|(name, size)| ((*name).to_owned(), *size))
                    .collect(),
                count: 14,
            },
        }),
    );
    s.server_mut().chat.mark_seen(chat::Layout::Tabs);
}

pub fn chat_file_text_light(s: &mut App) {
    chat_file_text(s);
    s.appearance.scheme = settings::ColorScheme::Light;
}

/// A picture still loading, a file Files has let go, one with nothing to preview, and three
/// downloads over the message box: on its way, saved, and failed.
pub fn chat_file_states(s: &mut App) {
    use crate::chat_preview::{Download, Failure, Saving};
    use std::sync::{Arc, atomic::AtomicBool};
    chat_tabs(s);
    let loading = file_line(s, "Mara", "boss-kill.jpg", 3_400_000, "21:20", 5);
    let gone = file_line(s, "Theo", "patch-day-vod.mp4", 812_000_000, "21:21", 6);
    let setup = file_line(
        s,
        "Ines",
        "Raid Helper Setup 2.4.exe",
        18_300_000,
        "21:22",
        7,
    );
    s.previews.loading(&loading);
    s.previews.show(&gone, Err(Failure::Gone));
    let downloads = [
        (
            setup.clone(),
            "Raid Helper Setup 2.4.exe",
            7_100_000,
            Saving::Running(Arc::new(AtomicBool::new(false))),
        ),
        (
            format!("{:A<43}", "scene8"),
            "raid-notes.md",
            284,
            Saving::Done,
        ),
        (
            format!("{:A<43}", "scene9"),
            "modpack-1.20.zip",
            0,
            Saving::Failed("The download broke off.".into()),
        ),
    ];
    for (token, name, got, state) in downloads {
        let total = if name.ends_with(".exe") {
            18_300_000
        } else if name.ends_with(".zip") {
            48_200_000
        } else {
            284
        };
        s.previews.show_download(
            &token,
            Download {
                shared: Shared::parse(&line_of(&token, name, 48_200_000)),
                name: name.into(),
                path: Some(format!("C:\\Users\\jan\\Downloads\\{name}").into()),
                got,
                total,
                state,
            },
        );
    }
    s.server_mut().chat.mark_seen(chat::Layout::Tabs);
}

/// The picture shown full size over the window, once it has loaded.
pub fn chat_file_viewer(s: &mut App) {
    chat_file_cards(s);
    let shared = scene_shared(1, "dusk-over-the-hills.png").expect("its line");
    s.previews.open(&shared);
    let token = shared.token;
    static SENT: LazyLock<crate::chat_preview::Picture> =
        LazyLock::new(|| scene_picture(1920, 1080));
    s.previews.full(&token, Ok(SENT.clone()));
}

/// Settings › Chat with Clear History pressed, which asks.
pub fn settings_chat_history(s: &mut App) {
    settings_chat(s);
    s.ui.chat_clear_asked = true;
}

/// Settings › Chat. History is low on the page, and the panel stops growing at 800 points, so
/// snap it with a `--script` that wheels the page down:
/// `[{"type": "wheel", "key": "settings-body-Chat", "dy": -3000}]`.
pub fn settings_chat(s: &mut App) {
    settings_at(s, SettingsPage::Chat);
}

pub fn settings_chat_light(s: &mut App) {
    settings_chat(s);
    s.appearance.scheme = settings::ColorScheme::Light;
}
