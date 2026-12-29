use super::*;
use std::io::Write;
use std::path::Path;

use super::archives::{zip_end, zip_files};
use super::fetching::text;

const TOKEN: &str = "AbCdEfGhIjKlMnOpQrStUvWxYz0123456789-_abcde";
const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

fn line(name: &str, size: &str) -> String {
    format!("{name} ({size}, kept until 15 Dec) {ORIGIN}/share#{TOKEN}")
}

/// A line for the `n`th file, named `name`, each with its own link.
fn file(n: u8, name: &str) -> Shared {
    let token = format!(
        "{}{}{}",
        &TOKEN[..41],
        ALPHABET[usize::from(n / 64)] as char,
        ALPHABET[usize::from(n % 64)] as char
    );
    let name = if name.is_empty() { "x.png" } else { name };
    Shared::parse(&format!("{name} (2 KB) {ORIGIN}/share#{token}")).unwrap()
}

fn fetched(body: Body) -> Fetched {
    Fetched {
        name: "a.png".into(),
        size: 2048,
        expires_at: 0,
        body,
    }
}

fn picture() -> Body {
    Body::Image {
        thumbnail: Picture {
            width: 2,
            height: 1,
            rgba: vec![0; 8],
        },
        natural: (2, 1),
    }
}

fn grant(name: &str) -> Grant {
    Grant {
        name: name.into(),
        size: 10,
        expires_at: 0,
        download: "/api/v1/shares/x/download".into(),
        cookie: "a=b".into(),
    }
}

#[test]
fn a_file_line_reads_back_into_its_parts() {
    assert_eq!(TOKEN.len(), 43);
    let shared = Shared::parse(&line("report (final).pdf", "812 KB")).unwrap();
    assert_eq!(shared.name, "report (final).pdf");
    assert_eq!(shared.size, "812 KB");
    assert_eq!(shared.until.as_deref(), Some("15 Dec"));
    assert_eq!(shared.token, TOKEN);
    assert_eq!(shared.link, format!("{ORIGIN}/share#{TOKEN}"));
    // As chat_files writes it.
    let expires = chrono::Local::now().timestamp() + 7 * 24 * 3600;
    let written =
        crate::chat_files::message("a.png", 2_048, &format!("{ORIGIN}/share#{TOKEN}"), expires);
    let shared = Shared::parse(&written).unwrap();
    assert_eq!(
        (shared.name.as_str(), shared.size.as_str(), shared.kind()),
        ("a.png", "2 KB", Kind::Image)
    );
    assert!(shared.until.is_some());
    // Without the day.
    let shared = Shared::parse(&format!("a.png (2 KB) {ORIGIN}/share#{TOKEN}")).unwrap();
    assert_eq!(shared.until, None);
}

#[test]
fn only_lines_linking_to_files_become_cards() {
    // Another site, a link with no secret, a link said in passing, a size that isn't one.
    for text in [
        format!("a.png (2 KB) https://example.com/share#{TOKEN}"),
        format!("a.png (2 KB) {ORIGIN}/share#short"),
        format!("look at this {ORIGIN}/share#{TOKEN}"),
        format!("a.png (big) {ORIGIN}/share#{TOKEN}"),
        format!(" (2 KB) {ORIGIN}/share#{TOKEN}"),
        format!("a.png (2 KB) {ORIGIN}/share#{TOKEN}/x"),
    ] {
        assert!(Shared::parse(&text).is_none(), "{text}");
    }
    // The share page's own form of a link reads too.
    assert!(Shared::parse(&format!("a.png (2 KB) {ORIGIN}/share#token={TOKEN}")).is_some());
}

#[test]
fn sizes_are_read_rounded_up() {
    assert_eq!(bytes_of("812 B"), Some(812));
    assert_eq!(bytes_of("812 KB"), Some(812_500));
    assert_eq!(bytes_of("12.3 MB"), Some(12_350_000));
    assert_eq!(bytes_of("4.1 GB"), Some(4_150_000_000));
    assert_eq!(bytes_of("12 parsecs"), None);
    assert_eq!(bytes_of("-1 KB"), None);
}

#[test]
fn kinds_come_from_the_name() {
    assert_eq!(Kind::of("Photo.JPG"), Kind::Image);
    assert_eq!(Kind::of("README.md"), Kind::Markdown);
    assert_eq!(Kind::of("server.log"), Kind::Text(None));
    assert_eq!(Kind::of("main.rs"), Kind::Text(Some("rust")));
    assert_eq!(Kind::of("mods.zip"), Kind::Zip);
    assert_eq!(Kind::of("setup.exe"), Kind::Other);
    assert_eq!(Kind::of("noextension"), Kind::Other);
}

#[test]
fn big_pictures_and_unknown_files_load_nothing() {
    let mut previews = Previews::default();
    let now = Instant::now();
    let big = Shared::parse(&line("huge.png", "20.0 MB")).unwrap();
    assert!(previews.seen(&big, now).is_empty());
    let other = Shared::parse(&line("setup.exe", "2 KB")).unwrap();
    assert!(previews.seen(&other, now).is_empty());
    assert!(previews.preview(TOKEN).is_none());
    // Nor does anything, offline.
    previews.offline = true;
    assert!(previews.seen(&file(0, "a.png"), now).is_empty());
}

#[test]
fn previews_load_two_at_a_time_and_once_each() {
    let mut previews = Previews::default();
    let now = Instant::now();
    assert_eq!(previews.seen(&file(0, "0.png"), now).len(), 1);
    assert_eq!(previews.seen(&file(1, "1.png"), now).len(), 1);
    // Two are loading: the third waits, and seeing one again starts nothing.
    assert!(previews.seen(&file(2, "2.png"), now).is_empty());
    assert!(previews.seen(&file(0, "0.png"), now).is_empty());
    assert!(matches!(
        previews.preview(&file(2, "").token),
        Some(Preview::Queued)
    ));
    let next = previews.fetched(&file(0, "").token, Err(Failure::Gone), now);
    assert_eq!(
        next,
        vec![Job {
            token: file(2, "").token,
            kind: Kind::Image
        }]
    );
    assert!(matches!(
        previews.preview(&file(0, "").token),
        Some(Preview::Gone)
    ));
    assert!(previews.seen(&file(0, "0.png"), now + RETRY).is_empty());
}

#[test]
fn a_failed_preview_is_tried_again_later_and_not_for_ever() {
    let mut previews = Previews::default();
    let mut now = Instant::now();
    let shared = file(0, "notes.txt");
    for _ in 0..ATTEMPTS {
        assert_eq!(previews.seen(&shared, now).len(), 1);
        let _ = previews.fetched(&shared.token, Err(Failure::Broken("x".into())), now);
        // Not at once.
        assert!(previews.seen(&shared, now).is_empty());
        now += RETRY;
    }
    assert!(previews.seen(&shared, now).is_empty());
}

#[test]
fn busy_files_holds_every_preview() {
    let mut previews = Previews::default();
    let now = Instant::now();
    assert_eq!(previews.seen(&file(0, "0.png"), now).len(), 1);
    assert!(
        previews
            .fetched(&file(0, "").token, Err(Failure::Busy(30)), now)
            .is_empty()
    );
    assert!(previews.seen(&file(1, "1.png"), now).is_empty());
    assert!(previews.due(now + Duration::from_secs(29)).is_empty());
    let jobs = previews.due(now + Duration::from_secs(30));
    let tokens: Vec<&str> = jobs.iter().map(|job| job.token.as_str()).collect();
    // The one turned away goes first, as what it was.
    assert_eq!(tokens, [file(0, "").token, file(1, "").token]);
    assert_eq!(jobs[0].kind, Kind::Image);
}

#[test]
fn a_broken_preview_on_screen_tries_again_by_itself() {
    let mut previews = Previews::default();
    let mut now = Instant::now();
    let shared = file(0, "notes.txt");
    assert_eq!(previews.seen(&shared, now).len(), 1);
    for _ in 1..ATTEMPTS {
        let _ = previews.fetched(&shared.token, Err(Failure::Broken("x".into())), now);
        assert!(
            previews
                .due(now + RETRY - Duration::from_secs(1))
                .is_empty()
        );
        now += RETRY;
        let jobs = previews.due(now);
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0].kind, Kind::Text(None));
    }
    let _ = previews.fetched(&shared.token, Err(Failure::Broken("x".into())), now);
    assert!(previews.due(now + RETRY * 10).is_empty());
    assert!(matches!(
        previews.preview(&shared.token),
        Some(Preview::Failed(_))
    ));
}

#[test]
fn a_preview_given_up_on_loads_again_once_you_ask() {
    let mut previews = Previews::default();
    let now = Instant::now();
    let shared = file(0, "notes.txt");
    let broken = || Err(Failure::Broken("x".into()));
    assert_eq!(previews.seen(&shared, now).len(), 1);
    let _ = previews.fetched(&shared.token, broken(), now);
    assert!(!previews.given_up(&shared.token), "it tries again itself");
    assert!(previews.again(&shared, now).is_empty());
    for n in 1..u32::from(ATTEMPTS) {
        assert_eq!(previews.due(now + RETRY * n).len(), 1);
        let _ = previews.fetched(&shared.token, broken(), now + RETRY * (n - 1));
    }
    assert!(previews.given_up(&shared.token));
    let later = now + RETRY * 10;
    assert_eq!(previews.again(&shared, later).len(), 1);
    assert!(!previews.given_up(&shared.token));
}

#[test]
fn previews_leave_claims_for_downloads() {
    let mut previews = Previews::default();
    let now = Instant::now();
    let mut started = 0;
    for n in 0..(CLAIMS as u8 + 5) {
        for job in previews.seen(&file(n, &format!("{n}.png")), now) {
            started += 1;
            let _ = previews.fetched(&job.token, Ok(fetched(Body::None)), now);
        }
    }
    assert_eq!(started, CLAIMS);
    assert!(
        previews
            .due(now + CLAIM_WINDOW - Duration::from_secs(1))
            .is_empty()
    );
    assert_eq!(previews.due(now + CLAIM_WINDOW).len(), AT_ONCE);
}

#[test]
fn old_thumbnails_are_dropped_and_load_again_when_seen() {
    let mut previews = Previews::default();
    let mut now = Instant::now();
    let count = KEPT_PICTURES as u8 + 2;
    for n in 0..count {
        for job in previews.seen(&file(n, &format!("{n}.png")), now) {
            let _ = previews.fetched(&job.token, Ok(fetched(picture())), now);
        }
        // Past the claims, a while later.
        now += CLAIM_WINDOW;
    }
    assert!(previews.preview(&file(0, "").token).is_none());
    assert!(previews.preview(&file(1, "").token).is_none());
    assert!(matches!(
        previews.preview(&file(2, "").token),
        Some(Preview::Ready(_))
    ));
    assert_eq!(previews.seen(&file(0, "0.png"), now).len(), 1);
}

#[test]
fn a_download_opens_the_link_asks_where_and_saves_once() {
    let mut previews = Previews::default();
    let now = Instant::now();
    let shared = file(0, "notes (1).txt");
    assert!(previews.download(&shared));
    // Pressed again while it is on its way: nothing more.
    assert!(!previews.download(&shared));
    // The dialog offers the file's own name, brackets and all.
    assert_eq!(
        previews
            .opened(&shared.token, Ok(grant("notes [1].txt")))
            .as_deref(),
        Some("notes [1].txt")
    );
    let (grant, stop) = previews
        .save_to(&shared.token, Some(PathBuf::from("notes [1].txt")))
        .unwrap();
    assert_eq!(grant.size, 10);
    previews.progress(&shared.token, 5, 10);
    assert_eq!(previews.download_of(&shared.token).unwrap().got, 5);
    let _ = previews.saved(&shared.token, Ok(()), now);
    assert!(matches!(
        previews.download_of(&shared.token).unwrap().state,
        Saving::Done
    ));
    assert!(!stop.load(Ordering::Relaxed));
    // Taken off the list.
    previews.stop(&shared.token);
    assert!(previews.download_of(&shared.token).is_none());
    // A link that no longer opens marks the card too.
    assert!(previews.download(&shared));
    assert!(previews.opened(&shared.token, Err(Failure::Gone)).is_none());
    assert!(matches!(
        previews.preview(&shared.token),
        Some(Preview::Gone)
    ));
}

#[test]
fn stopping_a_download_tells_it_to_stop() {
    let mut previews = Previews::default();
    let shared = file(0, "a.bin");
    assert!(previews.download(&shared));
    let _ = previews.opened(&shared.token, Ok(grant("a.bin")));
    let (_, stop) = previews
        .save_to(&shared.token, Some(PathBuf::from("a.bin")))
        .unwrap();
    // Previews wait behind it, one at a time.
    assert_eq!(previews.seen(&file(1, "1.png"), Instant::now()).len(), 1);
    assert!(previews.seen(&file(2, "2.png"), Instant::now()).is_empty());
    previews.stop(&shared.token);
    assert!(stop.load(Ordering::Relaxed));
    // A cancelled dialog takes it off the list.
    assert!(previews.download(&shared));
    let _ = previews.opened(&shared.token, Ok(grant("a.bin")));
    assert!(previews.save_to(&shared.token, None).is_none());
    assert!(previews.download_of(&shared.token).is_none());
}

/// Also while the download still has the file open.
#[test]
fn a_download_given_up_as_the_app_ends_leaves_no_part_of_a_file() {
    let folder = std::env::temp_dir().join(format!("flexspeak-given-up-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join("a.bin");
    let mut previews = Previews::default();
    let shared = file(0, "a.bin");
    assert!(previews.download(&shared));
    let _ = previews.opened(&shared.token, Ok(grant("a.bin")));
    let (_, stop) = previews.save_to(&shared.token, Some(path.clone())).unwrap();
    let open = std::fs::File::create(partial_path(&path)).unwrap();
    previews.give_up();
    assert!(stop.load(Ordering::Relaxed));
    drop(open);
    assert!(!partial_path(&path).exists());
    // One that is whole stays.
    std::fs::write(&path, b"whole").unwrap();
    let _ = previews.saved(&shared.token, Ok(()), Instant::now());
    previews.give_up();
    assert!(path.exists());
    std::fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn text_is_cut_at_its_last_whole_line_and_binary_is_not_text() {
    let Body::Text { text: shown, cut } = text(b"one\r\ntwo\r\nthr", true) else {
        panic!("text");
    };
    assert_eq!((shown.as_str(), cut), ("one\ntwo", true));
    // A character cut in half by the read.
    let Body::Text { text: shown, .. } = text("a\nä".as_bytes().split_last().unwrap().1, true)
    else {
        panic!("text");
    };
    assert_eq!(shown, "a");
    assert!(matches!(text(b"PK\x03\x04\0\0", false), Body::None));
    assert!(matches!(text(&[0xff, 0xfe, 0x41], false), Body::None));
    assert!(matches!(text(b"  \n", false), Body::None));
}

/// A zip as `zip` writes it, with `names` holding `size` bytes each.
fn zip_of(names: &[&str], size: usize) -> Vec<u8> {
    let mut out = std::io::Cursor::new(Vec::new());
    let mut writer = zip::ZipWriter::new(&mut out);
    let options =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for name in names {
        if name.ends_with('/') {
            writer.add_directory(*name, options).unwrap();
        } else {
            writer.start_file(*name, options).unwrap();
            writer.write_all(&vec![b'x'; size]).unwrap();
        }
    }
    writer.finish().unwrap();
    out.into_inner()
}

#[test]
fn a_zips_files_are_listed_from_its_end() {
    let names: Vec<String> = (0..12).map(|n| format!("mods/{n}.jar")).collect();
    let mut all = vec!["mods/"];
    all.extend(names.iter().map(String::as_str));
    let bytes = zip_of(&all, 100);
    let size = bytes.len() as u64;
    // Only the last bytes, as the preview reads them.
    let tail = &bytes[bytes.len() - 1200..];
    let end = zip_end(tail, size).unwrap();
    assert_eq!(end.entries, 13);
    let from = (end.offset - (size - tail.len() as u64)) as usize;
    let (files, count) = zip_files(&tail[from..from + end.size as usize], end.entries);
    assert_eq!(count, 12);
    assert_eq!(files.len(), ZIP_LISTED);
    assert_eq!(files[0], ("mods/0.jar".to_owned(), 100));
    // A directory too long to read whole still names its first files.
    let start = &tail[from..from + 600];
    assert_eq!(zip_files(start, end.entries).0, files);
    // An empty zip is its end record alone, as one sent in chat was.
    let empty = zip_of(&[], 0);
    assert_eq!(empty.len(), 22);
    let end = zip_end(&empty, 22).unwrap();
    assert_eq!((end.entries, end.size, end.offset), (0, 0, 0));
    // Not a zip at all.
    assert!(zip_end(b"just some text that is long enough to look at", 46).is_none());
}

#[test]
fn a_zip64_end_points_to_its_own_record() {
    let mut bytes = zip_of(&["big.iso"], 3);
    // Keep the entries and the central directory, then write the ZIP64 records by hand.
    let end = zip_end(&bytes, bytes.len() as u64).unwrap();
    bytes.truncate((end.offset + end.size) as usize);
    let record = bytes.len() as u64;
    bytes.extend_from_slice(&[0x50, 0x4b, 0x06, 0x06]);
    bytes.extend_from_slice(&44u64.to_le_bytes());
    bytes.extend_from_slice(&[45, 0, 45, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    bytes.extend_from_slice(&1u64.to_le_bytes());
    bytes.extend_from_slice(&1u64.to_le_bytes());
    bytes.extend_from_slice(&end.size.to_le_bytes());
    bytes.extend_from_slice(&end.offset.to_le_bytes());
    bytes.extend_from_slice(&[0x50, 0x4b, 0x06, 0x07, 0, 0, 0, 0]);
    bytes.extend_from_slice(&record.to_le_bytes());
    bytes.extend_from_slice(&1u32.to_le_bytes());
    bytes.extend_from_slice(&[0x50, 0x4b, 0x05, 0x06, 0, 0, 0, 0]);
    bytes.extend_from_slice(&[0xff; 12]);
    bytes.extend_from_slice(&[0, 0]);
    let size = bytes.len() as u64;
    let found = zip_end(&bytes, size).unwrap();
    assert_eq!(found, end);
    let directory = &bytes[found.offset as usize..(found.offset + found.size) as usize];
    assert_eq!(
        zip_files(directory, found.entries),
        (vec![("big.iso".to_owned(), 3)], 1)
    );
}

#[test]
fn a_picture_is_decoded_small_and_keeps_its_own_size() {
    let mut png = Vec::new();
    image::RgbaImage::from_pixel(1000, 500, image::Rgba([10, 20, 30, 255]))
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();
    let (picture, natural) = decode(&png, THUMBNAIL).unwrap();
    assert_eq!(
        (picture.width, picture.height, natural),
        (480, 240, (1000, 500))
    );
    assert_eq!(picture.rgba.len(), 480 * 240 * 4);
    let (picture, _) = decode(&png, FULL).unwrap();
    assert_eq!((picture.width, picture.height), (1000, 500));
    assert!(decode(b"not a picture", THUMBNAIL).is_none());
}

#[test]
fn a_picture_too_big_to_decode_is_refused() {
    // A PNG header claiming 16,000 × 16,000 pixels: a gigabyte to decode.
    let mut png = Vec::new();
    image::RgbaImage::from_pixel(1, 1, image::Rgba([0, 0, 0, 255]))
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();
    png[16..20].copy_from_slice(&16_000u32.to_be_bytes());
    png[20..24].copy_from_slice(&16_000u32.to_be_bytes());
    assert!(decode(&png, THUMBNAIL).is_none());
}

#[test]
fn save_names_are_safe_on_any_file_system() {
    assert_eq!(save_name("a/b:c?.txt"), "a_b_c_.txt");
    assert_eq!(save_name(".."), "file");
    assert_eq!(
        partial_path(Path::new("x/report.pdf")),
        Path::new("x/report.pdf.part")
    );
}

#[test]
fn a_grant_never_prints_its_secret() {
    let grant = Grant {
        download: "/api/v1/shares/secret-id/download".into(),
        cookie: "__Host-zf_share=secret".into(),
        ..grant("a")
    };
    let printed = format!("{grant:?}");
    assert!(!printed.contains("secret"), "{printed}");
}

#[test]
fn a_file_line_is_a_card_after_teamspeak_and_the_saved_history() {
    let link = format!("{ORIGIN}/share#{TOKEN}");
    let expires = chrono::Local::now().timestamp() + 7 * 86_400;
    let line = crate::chat_files::message("raid notes [v2] (final).md", 2_000, &link, expires);
    // As it goes out, with each address in `[URL]` for TeamSpeak's own clients.
    let wire = crate::chat::outgoing(&line).expect("a line");
    assert!(wire.contains(&format!("[URL]{link}[/URL]")), "{wire}");
    // What every client keeps of it, as it came over the server or from the saved history.
    let mut chat = crate::chat::Chat::default();
    let kept = chat
        .add(
            crate::chat::Scope::Channel,
            crate::chat::Kind::Message,
            false,
            "Ines".into(),
            "Lobby".into(),
            &wire,
            "21:16".into(),
        )
        .text
        .clone();
    let shared = Shared::parse(&kept).expect("a card");
    assert_eq!(shared.name, "raid notes (v2) (final).md");
    assert_eq!(shared.token, TOKEN);
    assert_eq!(shared.kind(), Kind::Markdown);
    assert!(shared.until.is_some());
    // TeamSpeak 3 writes a typed link with the address as its label too.
    let ts3 = format!("notes.md (2 KB) [URL={link}]{link}[/URL]");
    assert!(Shared::parse(&crate::chat::plain(&ts3)).is_some());
}

/// Against the real Zirkumflex Files: `FLEXSPEAK_FILES_LINK` holds a file's share link
/// (never printed). Loads its preview, then saves it whole, as Download does.
#[test]
#[ignore = "needs a live link in FLEXSPEAK_FILES_LINK"]
fn a_real_link_previews_and_saves() {
    let link = std::env::var("FLEXSPEAK_FILES_LINK").expect("FLEXSPEAK_FILES_LINK");
    let token = link
        .rsplit(['#', '='])
        .next()
        .unwrap_or_default()
        .trim()
        .to_owned();
    assert_eq!(token.len(), 43, "not a share link");
    let kind = Kind::of(&std::env::var("FLEXSPEAK_FILES_NAME").unwrap_or_default());
    let fetched = crate::updater::block_on(async {
        fetch(Job {
            token: token.clone(),
            kind,
        })
        .await
        .map_err(|failure| failure.text())
    })
    .expect("preview");
    eprintln!(
        "preview: {} bytes, {:?}",
        fetched.size,
        match &fetched.body {
            Body::None => "nothing".to_owned(),
            Body::Image { natural, .. } => format!("picture {natural:?}"),
            Body::Text { text, cut } => format!("{} chars of text, cut {cut}", text.len()),
            Body::Zip { files, count } => format!("zip of {count}, {} listed", files.len()),
        }
    );
    if let Body::Image { natural, .. } = &fetched.body {
        let full = crate::updater::block_on(async {
            fetch_full(token.clone())
                .await
                .map_err(|failure| failure.text())
        })
        .expect("full picture");
        assert!(full.width > 0 && full.width <= natural.0 && full.height <= natural.1);
        eprintln!("full picture: {}x{}", full.width, full.height);
    }
    let grant = crate::updater::block_on(async {
        open(token.clone()).await.map_err(|failure| failure.text())
    })
    .expect("open");
    let folder = std::env::temp_dir().join(format!("flexspeak-live-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join("saved");
    let stop = AtomicBool::new(false);
    crate::updater::block_on(async {
        save(&token, grant, &path, &stop, &|_, _| {})
            .await
            .map_err(|failure| failure.text())
    })
    .expect("save");
    let saved = std::fs::metadata(&path).unwrap().len();
    let _ = std::fs::remove_dir_all(&folder);
    assert_eq!(saved, fetched.size);
    eprintln!("saved {saved} bytes");
}
