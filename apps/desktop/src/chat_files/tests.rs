use super::*;
use std::sync::{Mutex, Weak};

use super::uploading::{Reader, Speed, next_chunk, safe};
use crate::pacing::Pace;

fn room() -> ChatFile {
    ChatFile {
        upload_url: "https://files.example/api/v1/chat/uploads/u1".into(),
        upload_token: "token".into(),
        link: "https://files.example/share#secret".into(),
        expires_at: 0,
    }
}

fn add(queue: &mut Queue, name: &str, size: u64) -> u64 {
    queue
        .add(
            chat::Scope::Channel,
            5,
            Source::Bytes(Arc::from(vec![0; 4])),
            name.into(),
            size,
        )
        .unwrap()
}

fn problem(error: &str, message: &str) -> Problem {
    Problem {
        error: error.into(),
        message: message.into(),
        tries_left: None,
    }
}

#[test]
fn one_file_goes_at_a_time_and_its_line_is_posted_where_it_was_sent() {
    let mut queue = Queue::default();
    let first = add(&mut queue, "a.zip", 10);
    let second = queue
        .add(
            chat::Scope::Server,
            0,
            Source::Path("b.png".into()),
            "b.png".into(),
            2_500_000,
        )
        .unwrap();
    let Some(Effect::Ask { id, name, size }) = queue.next() else {
        panic!("the first file asks for room");
    };
    assert_eq!((id, name.as_str(), size), (first, "a.zip", 10));
    assert!(queue.next().is_none(), "one at a time");

    let (
        Some(Effect::Upload {
            id,
            room: given,
            resume,
            ..
        }),
        false,
    ) = queue.asked(first, Ok(room()))
    else {
        panic!("room given, the bytes go");
    };
    assert_eq!((id, given, resume), (first, room(), false));
    queue.progress(first, 4, Some(2.0));
    assert_eq!(
        queue.files()[0].state,
        State::Sending {
            sent: 4,
            speed: Some(2.0)
        }
    );
    let Some(Effect::Post {
        id,
        to,
        channel,
        text,
    }) = queue.sent(first, Ok(()))
    else {
        panic!("done, its line is posted");
    };
    assert_eq!((id, to, channel), (first, chat::Scope::Channel, 5));
    assert!(text.starts_with("a.zip (10 B"), "{text}");
    assert!(
        text.ends_with(" https://files.example/share#secret"),
        "{text}"
    );
    assert!(queue.next().is_none(), "not before it's posted");
    queue.posted(first, Instant::now());

    // The next goes to its own conversation.
    let Some(Effect::Ask { id, .. }) = queue.next() else {
        panic!("then the second");
    };
    assert_eq!(id, second);
    queue.asked(second, Ok(room()));
    let Some(Effect::Post { to, .. }) = queue.sent(second, Ok(())) else {
        panic!();
    };
    assert_eq!(to, chat::Scope::Server);
    queue.posted(second, Instant::now());
    assert!(queue.files().is_empty());
}

/// A folder's zip `size` bytes long, and whether it is still held anywhere.
fn zip_of(size: u64) -> (folder_zip::Zipped, Weak<File>) {
    let file = Arc::new(File::open(std::env::current_exe().unwrap()).unwrap());
    let held = Arc::downgrade(&file);
    let zipped = folder_zip::Zipped {
        file,
        size,
        held: folder_zip::Count {
            files: 3,
            bytes: 900,
        },
        took: Duration::from_millis(5),
    };
    (zipped, held)
}

fn add_folder(queue: &mut Queue, name: &str, bytes: u64) -> u64 {
    let source = Source::Folder(name.into());
    queue
        .add(chat::Scope::Channel, 5, source, name.into(), bytes)
        .unwrap()
}

#[test]
fn a_folder_is_zipped_beside_an_upload_and_its_zip_goes_as_a_file() {
    let mut queue = Queue::default();
    let folder = add_folder(&mut queue, "raid logs", 900);
    let next = add_folder(&mut queue, "screens", 50);
    let file = add(&mut queue, "a.png", 10);
    assert_eq!(queue.files()[0].name, "raid logs.zip");
    // The file doesn't wait for the folder's zip, and one folder is zipped at a time.
    assert!(matches!(queue.next(), Some(Effect::Zip { id, .. }) if id == folder));
    assert!(matches!(queue.next(), Some(Effect::Ask { id, .. }) if id == file));
    assert!(queue.next().is_none());
    queue.zipping(folder, 300);
    assert_eq!(queue.files()[0].state, State::Zipping(300));

    let (zip, held) = zip_of(400);
    queue.zipped(folder, Ok(zip));
    assert_eq!(queue.files()[0].state, State::Waiting);
    assert!(queue.next().is_none(), "one zip ahead is enough");
    queue.asked(file, Ok(room()));
    queue.sent(file, Ok(()));
    queue.posted(file, Instant::now());
    // Its room is asked for at the zip's size, and the next folder's turn comes.
    assert!(
        matches!(queue.next(), Some(Effect::Ask { id, name, size: 400 }) if id == folder && name == "raid logs.zip")
    );
    assert!(matches!(queue.next(), Some(Effect::Zip { id, .. }) if id == next));
    let (Some(Effect::Upload { source, .. }), _) = queue.asked(folder, Ok(room())) else {
        panic!("the zip goes");
    };
    assert!(matches!(source, Source::Zip(_)));
    drop(source);
    // A break keeps the zip for another try; once it's on Files it is let go.
    queue.sent(folder, Err(Failure::Broke("The connection broke.".into())));
    assert!(held.upgrade().is_some());
    queue.retry(folder);
    assert!(matches!(
        queue.next(),
        Some(Effect::Upload { resume: true, .. })
    ));
    let Some(Effect::Post { text, .. }) = queue.sent(folder, Ok(())) else {
        panic!("done, its line is posted");
    };
    assert!(text.starts_with("raid logs.zip (400 B"), "{text}");
    assert!(held.upgrade().is_none());
}

#[test]
fn a_folder_taken_off_or_too_big_leaves_no_zip_behind() {
    let mut queue = Queue::default();
    let folder = add_folder(&mut queue, "raid logs", 900);
    let Some(Effect::Zip { cancel, .. }) = queue.next() else {
        panic!("it is zipped");
    };
    assert!(queue.cancel(folder).is_none(), "no room to give back");
    assert!(cancel.load(Ordering::SeqCst), "the zipping hears it");
    let (zip, held) = zip_of(400);
    queue.zipped(folder, Ok(zip));
    assert!(queue.files().is_empty() && held.upgrade().is_none());

    // One that couldn't be zipped, or came out too big, is zipped anew when tried again.
    let folder = add_folder(&mut queue, "raid logs", 900);
    queue.next();
    queue.zipped(folder, Err("a.log can't be read".into()));
    assert_eq!(
        queue.files()[0].state,
        State::Failed("a.log can't be read".into())
    );
    queue.retry(folder);
    assert!(matches!(queue.next(), Some(Effect::Zip { .. })));
    let (zip, held) = zip_of(CHAT_FILE_BYTES + 1);
    queue.zipped(folder, Ok(zip));
    assert!(matches!(&queue.files()[0].state, State::Failed(why) if why.contains("25 GB")));
    assert!(held.upgrade().is_none());
}

#[test]
fn a_folders_zip_keeps_a_name_the_backend_takes() {
    let mut queue = Queue::default();
    add_folder(&mut queue, &"名".repeat(255), 900);
    let name = &queue.files()[0].name;
    assert_eq!(name.chars().count(), CHAT_FILE_NAME_CHARS);
    assert!(name.ends_with("名.zip"));
}

#[test]
fn a_waiting_folder_is_counted_for_as_long_as_it_waits() {
    let count = |files, bytes| folder_zip::Count { files, bytes };
    let mut tray = Tray::default();
    let id = tray
        .add(Source::Folder("raid logs".into()), "raid logs".into(), 0)
        .unwrap();
    let wanted = tray.wanted(id);
    tray.counted(id, count(3, 900), false);
    let held = |tray: &Tray| {
        let file = tray.get(id).unwrap();
        let folder = file.folder.as_ref().unwrap();
        (folder.files, file.size, folder.counted)
    };
    assert_eq!(held(&tray), (3, 900, false));
    tray.counted(id, count(4, 1000), true);
    assert_eq!(held(&tray), (4, 1000, true));
    assert_eq!(wanted.strong_count(), 1);
    tray.take(id);
    assert_eq!(wanted.strong_count(), 0, "the counting hears it");
    assert_eq!(tray.wanted(id).strong_count(), 0);

    assert_eq!(folder_fits("raid logs", count(2, 0)), Ok(()));
    assert!(folder_fits("raid logs", count(0, 0)).is_err());
    let big = folder_fits("raid logs", count(1, CHAT_FILE_BYTES + 1));
    assert!(big.unwrap_err().contains("25 GB"));
}

#[test]
fn a_failed_upload_taken_off_gives_its_room_back() {
    let mut queue = Queue::default();
    let id = add(&mut queue, "a.zip", 10);
    queue.next();
    queue.asked(id, Ok(room()));
    queue.sent(id, Err(Failure::Broke("The connection broke.".into())));
    assert!(matches!(
        queue.cancel(id),
        Some(Effect::GiveUp { room: given }) if given == room()
    ));
    // One that never got room, or is all on Files, has none to give.
    let waiting = add(&mut queue, "b.zip", 10);
    assert!(queue.cancel(waiting).is_none());
    let held = add(&mut queue, "c.zip", 10);
    queue.next();
    queue.asked(held, Ok(room()));
    queue.sent(held, Ok(()));
    queue.held(held, "You left the channel it was for.".into());
    assert!(queue.cancel(held).is_none());
    // Room that comes after its file was taken off goes back too.
    let late = add(&mut queue, "d.zip", 10);
    queue.next();
    assert!(queue.cancel(late).is_none(), "no room yet");
    assert!(matches!(
        queue.asked(late, Ok(room())),
        (Some(Effect::GiveUp { .. }), false)
    ));
}

#[test]
fn a_posted_file_whose_line_is_refused_comes_back_for_a_minute() {
    let now = Instant::now();
    let mut queue = Queue::default();
    let posted = |queue: &mut Queue, name: &str, at: Instant| {
        let id = add(queue, name, 10);
        queue.next();
        queue.asked(id, Ok(room()));
        assert!(matches!(queue.sent(id, Ok(())), Some(Effect::Post { .. })));
        queue.posted(id, at);
        id
    };
    let a = posted(&mut queue, "a.zip", now);
    assert!(queue.files().is_empty());
    queue.refused(a, "The server didn't take its line.".into());
    let [file] = queue.files() else {
        panic!("listed again");
    };
    assert_eq!(
        file.state,
        State::Held("The server didn't take its line.".into())
    );
    assert_eq!(file.link(), Some("https://files.example/share#secret"));
    queue.cancel(a);

    // Past the minute it's gone for good: a refusal then is someone else's line.
    let b = posted(&mut queue, "b.zip", now);
    let _ = posted(&mut queue, "c.zip", now + REFUSAL);
    queue.refused(b, "The server didn't take its line.".into());
    assert!(queue.files().is_empty());
}

#[test]
fn a_refusal_fails_the_file_until_it_is_tried_again() {
    let mut queue = Queue::default();
    let id = add(&mut queue, "a.zip", 10);
    queue.next();
    let slow = problem(problem::SLOW_DOWN, "Files sent in a day can come to 50 GB.");
    assert!(matches!(queue.asked(id, Err(slow)), (None, false)));
    assert_eq!(
        queue.files()[0].state,
        State::Failed("Files sent in a day can come to 50 GB.".into())
    );
    // A failed file holds nobody up.
    let other = add(&mut queue, "b.zip", 10);
    assert!(matches!(queue.next(), Some(Effect::Ask { id, .. }) if id == other));
    let ended = problem(problem::SIGNED_OUT, "");
    assert!(matches!(queue.asked(other, Err(ended)), (None, true)));
    assert_eq!(
        queue.files()[1].state,
        State::Failed("Sign in again to send files.".into())
    );

    queue.retry(id);
    assert_eq!(queue.files()[0].state, State::Waiting);
    assert!(matches!(queue.next(), Some(Effect::Ask { id: again, .. }) if again == id));
    queue.cancel(other);
    assert_eq!(queue.files().len(), 1);
}

#[test]
fn a_broken_upload_carries_on_where_it_stopped_and_a_lost_room_is_asked_again() {
    let mut queue = Queue::default();
    let id = add(&mut queue, "a.zip", 10);
    queue.next();
    queue.asked(id, Ok(room()));
    assert!(
        queue
            .sent(id, Err(Failure::Broke("The connection broke.".into())))
            .is_none()
    );
    assert_eq!(
        queue.files()[0].state,
        State::Failed("The connection broke.".into())
    );
    queue.retry(id);
    let Some(Effect::Upload {
        resume, room: kept, ..
    }) = queue.next()
    else {
        panic!("no need to ask again");
    };
    assert_eq!((resume, kept), (true, room()));

    queue.sent(id, Err(Failure::Gone("Files lost it.".into())));
    queue.retry(id);
    assert!(
        matches!(queue.next(), Some(Effect::Ask { .. })),
        "room asked again"
    );
}

#[test]
fn a_file_is_under_way_until_it_is_there_or_fails() {
    let mut queue = Queue::default();
    let [a, b] = ["a.zip", "b.zip"].map(|name| add(&mut queue, name, 10));
    queue.next();
    queue.asked(a, Ok(room()));
    assert_eq!(queue.under_way(), 2, "one goes, the other waits for it");
    queue.sent(a, Ok(()));
    queue.held(a, "You left the channel it was for.".into());
    assert_eq!(queue.under_way(), 1, "the first is there");
    queue.next();
    queue.asked(b, Err(problem(problem::SLOW_DOWN, "Too many today.")));
    assert_eq!(queue.under_way(), 0);
    queue.retry(b);
    assert_eq!(queue.under_way(), 1);
}

#[test]
fn a_line_that_cant_be_posted_keeps_its_link_to_copy() {
    let mut queue = Queue::default();
    let id = add(&mut queue, "a.zip", 10);
    queue.next();
    queue.asked(id, Ok(room()));
    assert_eq!(queue.files()[0].link(), None, "not while it goes");
    queue.sent(id, Ok(()));
    queue.held(id, "You left the channel it was for.".into());
    assert_eq!(
        queue.files()[0].link(),
        Some("https://files.example/share#secret")
    );
    // It holds nobody up, and goes when taken off.
    let other = add(&mut queue, "b.zip", 10);
    assert!(matches!(queue.next(), Some(Effect::Ask { id, .. }) if id == other));
    queue.cancel(id);
    assert_eq!(queue.files().len(), 1);
}

#[test]
fn taking_a_file_off_stops_its_upload_and_a_late_answer_is_dropped() {
    let mut queue = Queue::default();
    let id = add(&mut queue, "a.zip", 10);
    queue.next();
    let (Some(Effect::Upload { cancel, .. }), _) = queue.asked(id, Ok(room())) else {
        panic!();
    };
    queue.cancel(id);
    assert!(cancel.load(Ordering::SeqCst), "the upload hears it");
    assert!(queue.sent(id, Err(Failure::Stopped)).is_none());
    assert!(queue.sent(id, Ok(())).is_none(), "nothing is posted");
    assert!(queue.files().is_empty());

    // Leaving the server stops everything, and so does closing it.
    let a = add(&mut queue, "a.zip", 10);
    queue.next();
    let (Some(Effect::Upload { cancel, .. }), _) = queue.asked(a, Ok(room())) else {
        panic!();
    };
    add(&mut queue, "b.zip", 10);
    queue.clear();
    assert!(cancel.load(Ordering::SeqCst));
    assert!(queue.files().is_empty());

    let mut queue = Queue::default();
    let a = add(&mut queue, "a.zip", 10);
    queue.next();
    let (Some(Effect::Upload { cancel, .. }), _) = queue.asked(a, Ok(room())) else {
        panic!();
    };
    drop(queue);
    assert!(cancel.load(Ordering::SeqCst));
}

#[test]
fn empty_huge_and_too_many_files_are_turned_away() {
    let mut queue = Queue::default();
    let path = || Source::Path("x".into());
    let empty = queue.add(chat::Scope::Channel, 5, path(), "e.txt".into(), 0);
    assert_eq!(empty, Err("e.txt is empty.".into()));
    let huge = queue.add(
        chat::Scope::Channel,
        5,
        path(),
        "h.iso".into(),
        CHAT_FILE_BYTES + 1,
    );
    assert!(huge.unwrap_err().contains("25 GB"));
    for n in 0..LISTED {
        add(&mut queue, &format!("{n}.txt"), 1);
    }
    assert!(
        queue
            .add(chat::Scope::Channel, 5, path(), "x.txt".into(), 1)
            .is_err()
    );
}

#[test]
fn a_files_line_fits_a_message_with_its_link_tagged() {
    assert_eq!(size_text(999), "999 B");
    assert_eq!(size_text(812_400), "812 KB");
    assert_eq!(size_text(12_340_000), "12.3 MB");
    assert_eq!(size_text(4_100_000_000), "4.1 GB");
    let link = "https://files.zirkumflex.io/share#abcdefghijklmnopqrstuvwxyz0123456789ABCDEFG";
    let expires = Local::now().timestamp() + 7 * 24 * 3600;
    let text = message("clip.mp4", 5_000_000, link, expires);
    assert!(text.starts_with("clip.mp4 (5.0 MB, kept until "), "{text}");
    let long = "名".repeat(400);
    let text = message(&long, 5_000_000, link, expires);
    let sent = chat::outgoing(&text).unwrap();
    assert!(sent.len() <= chat::MAX_BYTES, "{} bytes", sent.len());
    assert!(text.contains('…'));
    // The link is tagged for TeamSpeak's own clients.
    assert!(sent.ends_with(&format!("[URL]{link}[/URL]")), "{sent}");

    // A name that is an address gets tags too, and still leaves the link whole.
    let address = format!("www.example.{}", "a".repeat(1000));
    let sent = chat::outgoing(&message(&address, 10, link, expires)).unwrap();
    assert!(sent.len() <= chat::MAX_BYTES, "{} bytes", sent.len());
    assert!(sent.starts_with("[URL]www.example.aaa"), "{sent}");
    assert!(sent.ends_with(&format!("[URL]{link}[/URL]")), "{sent}");
    // Brackets would be BBCode.
    let text = message("[1080p] raid.mkv", 10, link, expires);
    assert!(text.starts_with("(1080p) raid.mkv (10 B"), "{text}");
}

#[test]
fn only_https_addresses_are_sent_to() {
    assert!(safe("https://files.zirkumflex.io/api/v1/chat/uploads/u1"));
    assert!(safe("http://127.0.0.1:3014/api/v1/chat/uploads/u1"));
    assert!(!safe("http://files.zirkumflex.io/api/v1/chat/uploads/u1"));
    assert!(!safe("file:///C:/secret"));
    assert!(!safe("/api/v1/chat/uploads/u1"));
}

#[test]
fn a_chunk_is_read_where_it_falls_and_a_shrunken_file_is_noticed() {
    let bytes: Arc<[u8]> = Arc::from((0u8..10).collect::<Vec<_>>());
    let source = Source::Bytes(bytes);
    let reader = Reader::open(&source).unwrap();
    assert_eq!(reader.read(4, 3).unwrap(), vec![4, 5, 6]);
    assert!(reader.read(8, 4).is_err());

    let path = std::env::temp_dir().join(format!("flexspeak-chat-file-{}", std::process::id()));
    std::fs::write(&path, b"0123456789").unwrap();
    let source = Source::Path(path.clone());
    let reader = Reader::open(&source).unwrap();
    assert_eq!(reader.read(6, 4).unwrap(), b"6789");
    assert_eq!(
        reader.read(8, 4).unwrap_err(),
        "The file changed while it was being sent."
    );
    drop(reader);
    let _ = std::fs::remove_file(path);
}

/// A Files stand-in on this computer. It answers one request per connection with
/// `answers` in turn, `None` losing the answer (the request arrives, then the connection
/// drops), and notes each request's method.
fn files_server(answers: Vec<Option<&'static str>>) -> (ChatFile, Arc<Mutex<Vec<String>>>) {
    use std::io::{BufRead, BufReader, Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let room = ChatFile {
        upload_url: format!("http://{address}/api/v1/chat/uploads/u1"),
        ..room()
    };
    let heard = Arc::new(Mutex::new(Vec::new()));
    let log = heard.clone();
    std::thread::spawn(move || {
        for (answer, stream) in answers.into_iter().zip(listener.incoming()) {
            let mut stream = stream.unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            let mut length = 0;
            loop {
                let mut header = String::new();
                if reader.read_line(&mut header).unwrap_or(0) == 0 || header.trim().is_empty() {
                    break;
                }
                let header = header.to_ascii_lowercase();
                if let Some(value) = header.strip_prefix("content-length:") {
                    length = value.trim().parse().unwrap();
                }
            }
            reader.read_exact(&mut vec![0; length]).unwrap();
            log.lock()
                .unwrap()
                .push(line.split(' ').next().unwrap().to_owned());
            if let Some(answer) = answer {
                let answer = format!("{answer}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                stream.write_all(answer.as_bytes()).unwrap();
            }
        }
    });
    (room, heard)
}

fn run<T>(future: impl std::future::Future<Output = T>) -> T {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(future)
}

#[test]
fn a_file_files_is_still_taking_in_is_asked_about_not_sent_again() {
    // The last chunk's answer is lost while Files takes the whole file in, and HEAD answers
    // 503 until it's done. Sending the chunk again would meet 404 and fail a file that went
    // through.
    let busy = "HTTP/1.1 503 Service Unavailable\r\nRetry-After: 1";
    let done = "HTTP/1.1 200 OK\r\nUpload-Offset: 4\r\nUpload-Length: 4";
    let source = Source::Bytes(Arc::from(vec![1; 4]));
    let send = |room: &ChatFile, resume| {
        let cancel = AtomicBool::new(false);
        let heard = |_: u64, _: Option<f64>| {};
        run(upload(
            room,
            &source,
            4,
            resume,
            &cancel,
            &Arc::default(),
            &heard,
        ))
    };

    let (room, heard) = files_server(vec![None, Some(busy), Some(done)]);
    assert!(send(&room, false).is_ok());
    assert_eq!(*heard.lock().unwrap(), ["PATCH", "HEAD", "HEAD"]);

    // Carrying on later waits the same way.
    let (room, heard) = files_server(vec![Some(busy), Some(done)]);
    assert!(send(&room, true).is_ok());
    assert_eq!(*heard.lock().unwrap(), ["HEAD", "HEAD"]);

    // A file Files never finishes fails after the five waits, to be tried again, and its
    // chunk isn't sent a second time.
    let (room, heard) = files_server(vec![
        None,
        Some(busy),
        Some(busy),
        Some(busy),
        Some(busy),
        Some(busy),
    ]);
    assert!(matches!(send(&room, false), Err(Failure::Broke(_))));
    assert_eq!(
        *heard.lock().unwrap(),
        ["PATCH", "HEAD", "HEAD", "HEAD", "HEAD", "HEAD"]
    );
}

#[test]
fn a_slow_line_that_breaks_every_chunk_still_gets_there() {
    // Every chunk breaks, but each time Files has a byte more: that's a slow line, so the
    // tries start again instead of running out after five.
    let answers = (1..=6)
        .flat_map(|at| {
            let end = format!("HTTP/1.1 200 OK\r\nUpload-Offset: {at}\r\nUpload-Length: 6");
            [None, Some(&*end.leak())]
        })
        .collect();
    let (room, heard) = files_server(answers);
    let source = Source::Bytes(Arc::from(vec![1; 6]));
    let cancel = AtomicBool::new(false);
    let progress = Mutex::new(Vec::new());
    let note = |at: u64, _: Option<f64>| progress.lock().unwrap().push(at);
    let sent = run(upload(
        &room,
        &source,
        6,
        false,
        &cancel,
        &Arc::default(),
        &note,
    ));
    assert!(sent.is_ok());
    assert_eq!(heard.lock().unwrap().len(), 12);
    // What was handed over but didn't get there is taken back once Files has said so.
    let mut progress = progress.into_inner().unwrap();
    progress.retain(|at| (1..6).contains(at));
    progress.dedup();
    assert_eq!(progress, [1, 2, 3, 4, 5]);
}

/// Reads one request's head off `stream` and returns its method and how long its body is.
fn head_of(reader: &mut impl std::io::BufRead) -> (String, usize) {
    let mut lines = Vec::new();
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 || line.trim().is_empty() {
            break;
        }
        lines.push(line.to_ascii_lowercase());
    }
    let method = lines[0].split(' ').next().unwrap().to_owned();
    let length = lines
        .iter()
        .find_map(|line| line.strip_prefix("content-length:"))
        .map_or(0, |length| length.trim().parse().unwrap());
    (method, length)
}

#[test]
fn the_bar_moves_while_a_chunk_is_on_its_way() {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let room = ChatFile {
        upload_url: format!("http://{}/u1", listener.local_addr().unwrap()),
        ..room()
    };
    // Files has the chunk, but doesn't answer before the bar has moved.
    let (moved, wait) = std::sync::mpsc::channel();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut reader = std::io::BufReader::new(stream.try_clone().unwrap());
        let (method, length) = head_of(&mut reader);
        assert_eq!((method.as_str(), length), ("patch", 200_000));
        let mut body = vec![0; length];
        reader.read_exact(&mut body).unwrap();
        assert!(body.iter().enumerate().all(|(at, byte)| *byte == at as u8));
        let moved = wait.recv_timeout(Duration::from_secs(20));
        stream
            .write_all(
                b"HTTP/1.1 204 No Content\r\nUpload-Offset: 200000\r\nConnection: close\r\n\r\n",
            )
            .unwrap();
        moved.expect("the bar moved")
    });
    let source = Source::Bytes((0..200_000_u32).map(|at| at as u8).collect());
    let note = |at: u64, _: Option<f64>| {
        if at > 0 {
            let _ = moved.send(at);
        }
    };
    let sent = run(upload(
        &room,
        &source,
        200_000,
        false,
        &AtomicBool::new(false),
        &Arc::default(),
        &note,
    ));
    assert_eq!(sent, Ok(()));
    assert!(server.join().unwrap() <= 200_000);
}

#[test]
fn taking_a_file_off_ends_the_request_under_way() {
    use std::io::Write;
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let room = ChatFile {
        upload_url: format!("http://{}/u1", listener.local_addr().unwrap()),
        ..room()
    };
    let cancel = Arc::new(AtomicBool::new(false));
    let off = cancel.clone();
    let server = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut reader = std::io::BufReader::new(stream);
        assert_eq!(head_of(&mut reader).0, "patch");
        // It is taken off while Files waits for the rest, which never comes.
        off.store(true, Ordering::SeqCst);
        let body = std::io::copy(&mut reader, &mut std::io::sink()).unwrap_or(0);
        let mut heard = Vec::new();
        for status in ["423 Locked", "204 No Content"] {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = std::io::BufReader::new(stream.try_clone().unwrap());
            heard.push(head_of(&mut reader).0);
            let answer =
                format!("HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            stream.write_all(answer.as_bytes()).unwrap();
        }
        (body, heard)
    });
    // Next to a call the chunk would take 16 seconds.
    let pace = Arc::new(Pace::default());
    pace.report(1, Some(20.0), false, Instant::now());
    let source = Source::Bytes(Arc::from(vec![1; CHUNK as usize]));
    let started = Instant::now();
    let sent = run(upload(
        &room,
        &source,
        CHUNK,
        false,
        &cancel,
        &pace,
        &|_: u64, _: Option<f64>| {},
    ));
    assert_eq!(sent, Err(Failure::Stopped));
    assert!(started.elapsed() < Duration::from_secs(10));
    let (body, heard) = server.join().unwrap();
    assert!(body < CHUNK / 2, "{body} bytes went all the same");
    assert_eq!(heard, ["delete", "delete"], "its room is given back");
}

#[test]
fn chunks_grow_on_a_fast_line() {
    let second = Duration::from_secs(1);
    assert_eq!(next_chunk(CHUNK, 34 * second), CHUNK);
    assert_eq!(next_chunk(CHUNK, 2 * second), CHUNK * 5 / 2);
    assert_eq!(next_chunk(CHUNK, second / 2), CHAT_FILE_CHUNK);
    assert_eq!(next_chunk(CHUNK, Duration::ZERO), CHAT_FILE_CHUNK);
    assert_eq!(next_chunk(4, 2 * second), CHUNK);
}

#[test]
fn the_speed_is_that_of_the_last_seconds() {
    let start = Instant::now();
    let at = |ms| start + Duration::from_millis(ms);
    let mut speed = Speed::new(start);
    // What fills the system's buffer in the first second doesn't count.
    assert_eq!(speed.at(500_000, at(100)), None);
    assert_eq!(speed.at(600_000, at(1_000)), None);
    assert_eq!(speed.at(650_000, at(1_500)), None);
    assert_eq!(speed.at(700_000, at(2_000)), Some(100_000.0));
    let mut sent = 700_000;
    for ms in (2_100..=10_000).step_by(100) {
        sent += 10_000;
        assert_eq!(speed.at(sent, at(ms)).unwrap().round(), 100_000.0);
    }
    // Slower now, and five seconds later nothing else shows.
    for ms in (10_100..=15_100).step_by(100) {
        sent += 1_000;
        speed.at(sent, at(ms));
    }
    assert_eq!(
        speed.at(sent + 1_000, at(15_200)).unwrap().round(),
        10_000.0
    );
    // Files had less than was handed over: it starts anew rather than go below nothing.
    assert_eq!(speed.at(sent - 50_000, at(15_300)), None);
    assert_eq!(speed.at(sent, at(16_300)), Some(50_000.0));
}
