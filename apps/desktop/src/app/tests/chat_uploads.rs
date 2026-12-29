//! Files and folders sent in the chat, from the box to the channel, and those that can't go.

use super::collecting;
use super::*;
use crate::folder_zip;
use backend_api::api::{ChatFile, ChatServer};

/// The backend's server, as TeamSpeak 6 writes its uid.
const SERVER6: &str = "c2VydmVyLXNpeA==";

/// Connected as "Me" to the backend's server, signed in with that identity linked, in the
/// Lobby (channel 1): files can be sent.
fn ready() -> (App, hub::SessionId, mpsc::Receiver<client::Command>) {
    let ready = on_the_backends_server(true);
    assert!(ready.0.server().files_ready);
    ready
}

/// The same, with a backend that says whether it takes files.
fn on_the_backends_server(files: bool) -> (App, hub::SessionId, mpsc::Receiver<client::Command>) {
    let (mut app, mut commands) = collecting(true);
    let me = app.monster.me.take();
    app.monster
        .set_server(Some("https://collection.example".into()));
    app.monster.me = me;
    app.monster.session = Some("s1".into());
    let id = app.active.unwrap();
    let mut state = app.server().state.clone();
    state.server_uid6 = SERVER6.into();
    let _ = app.update(Message::Backend(id, client::Event::State(state)));
    let generation = app.chat_server.generation();
    let _ = app.update(Message::ChatServerAnswer(
        generation,
        Ok(Some(ChatServer {
            uid: SERVER6.into(),
            files,
        })),
    ));
    let _ = app.chat_share_tick(Instant::now());
    while commands.try_recv().is_ok() {}
    (app, id, commands)
}

fn room() -> ChatFile {
    ChatFile {
        upload_url: "https://files.example/api/v1/chat/uploads/u1".into(),
        upload_token: "token".into(),
        link: "https://files.example/share#secret".into(),
        expires_at: chrono::Utc::now().timestamp() + 7 * 24 * 3600,
    }
}

/// What the file list asked for since the last look.
fn asked(app: &mut App) -> Vec<chat_files::Effect> {
    std::mem::take(&mut app.chat_files_sent)
        .into_iter()
        .map(|(_, effect)| effect)
        .collect()
}

/// The chat lines handed to the connection since the last look.
fn posted(commands: &mut mpsc::Receiver<client::Command>) -> Vec<String> {
    std::iter::from_fn(|| commands.try_recv().ok())
        .filter_map(|command| match command {
            client::Command::Chat(client::ChatTarget::Channel, text, _) => Some(text),
            _ => None,
        })
        .collect()
}

/// A picture pasted into the box and sent gets room, its upload starts, and the file's id.
fn pasted(app: &mut App, id: hub::SessionId) -> u64 {
    let _ = app.update(Message::ChatImage(Arc::from(vec![7u8; 2048])));
    assert!(asked(app).is_empty(), "nothing goes before Send");
    let _ = app.update(Message::Chat(chat::Action::Send));
    let effects = asked(app);
    let [
        chat_files::Effect::Ask {
            id: file,
            name,
            size,
        },
    ] = effects.as_slice()
    else {
        panic!("room is asked for");
    };
    assert!(name.starts_with("Image ") && name.ends_with(".png"));
    assert_eq!(*size, 2048);
    let file = *file;
    let _ = app.update(Message::ChatFileRoom(id, file, Ok(room())));
    assert!(matches!(
        asked(app).as_slice(),
        [chat_files::Effect::Upload {
            resume: false,
            size: 2048,
            ..
        }]
    ));
    file
}

#[test]
fn a_pasted_picture_goes_to_files_and_its_link_to_the_channel() {
    let (mut app, id, mut commands) = ready();
    let file = pasted(&mut app, id);
    let _ = app.update(Message::ChatFileProgress(id, file, 1024, Some(512.0)));
    assert_eq!(
        app.server().files.files()[0].state,
        chat_files::State::Sending {
            sent: 1024,
            speed: Some(512.0)
        }
    );
    let _ = app.update(Message::ChatFileSent(id, file, Ok(())));
    let lines = posted(&mut commands);
    let [line] = lines.as_slice() else {
        panic!("one line: {lines:?}");
    };
    assert!(line.starts_with("Image "), "{line}");
    assert!(
        line.ends_with("[URL]https://files.example/share#secret[/URL]"),
        "{line}"
    );
    assert!(app.server().files.files().is_empty());
}

#[test]
fn an_upload_is_held_back_only_while_you_are_on_a_server() {
    let (mut app, id, _commands) = ready();
    assert_eq!(app.pace.next(Instant::now()).0, pacing::PIECE);
    let connection = usage::ConnectionUsage {
        ping_ms: Some(20.0),
        ..usage::ConnectionUsage::default()
    };
    let _ = app.update(Message::Backend(
        id,
        client::Event::Usage {
            network: usage::NetworkUsage::default(),
            connection,
        },
    ));
    assert!(app.pace.next(Instant::now()).0 < pacing::PIECE);
    let _ = app.update(Message::Backend(id, client::Event::Stopped(None)));
    assert_eq!(app.pace.next(Instant::now()).0, pacing::PIECE);
}

#[test]
fn a_dropped_file_waits_in_the_box_until_sent() {
    let (mut app, _id, mut commands) = ready();
    let folder = std::env::temp_dir().join(format!("flexspeak-drop-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let file = folder.join("notes.txt");
    std::fs::write(&file, b"pull left").unwrap();
    let _ = app.update(Message::ChatFiles(vec![file]));
    // Nothing has gone anywhere: no room asked, no line, only the box holds it.
    assert!(asked(&mut app).is_empty());
    assert!(app.server().files.files().is_empty());
    assert!(posted(&mut commands).is_empty());
    let [waiting] = app.server().chat.attached[..] else {
        panic!("one file in the box");
    };
    assert_eq!(app.server().staged.get(waiting).unwrap().name, "notes.txt");

    let _ = app.update(Message::Chat(chat::Action::Send));
    let effects = asked(&mut app);
    assert!(
        matches!(effects.as_slice(), [chat_files::Effect::Ask { name, size: 9, .. }] if name == "notes.txt"),
        "{effects:?}"
    );
    assert!(app.server().chat.attached.is_empty());
    assert!(app.server().staged.get(waiting).is_none());
    let _ = std::fs::remove_dir_all(folder);
}

/// A folder in the box, not counted yet: its id there, and its path.
fn dropped_folder(app: &mut App, name: &str) -> (u64, PathBuf) {
    let folder = std::env::temp_dir().join(format!("flexspeak-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let _ = app.update(Message::ChatFiles(vec![folder.clone()]));
    assert!(app.alerts.current().is_none(), "it isn't turned away");
    (*app.server().chat.attached.last().unwrap(), folder)
}

fn count(files: u64, bytes: u64) -> folder_zip::Count {
    folder_zip::Count { files, bytes }
}

#[test]
fn a_dropped_folder_is_counted_then_zipped_on_send_and_its_zip_goes_to_files() {
    let (mut app, id, mut commands) = ready();
    let (waiting, folder) = dropped_folder(&mut app, "raid-logs");
    let _ = app.update(Message::ChatFolderCount(id, waiting, count(2, 100)));
    // Not before it is known what would go.
    let _ = app.update(Message::Chat(chat::Action::Send));
    let alert = app.alerts.current().expect("it says why");
    assert!(alert.detail.contains("still being counted"));
    assert!(asked(&mut app).is_empty());
    let _ = app.update(Message::ChatFolderCounted(id, waiting, Ok(count(3, 900))));
    assert_eq!(app.server().staged.get(waiting).unwrap().size, 900);
    assert!(asked(&mut app).is_empty(), "nothing is zipped before Send");

    let _ = app.update(Message::Chat(chat::Action::Send));
    let effects = asked(&mut app);
    let [
        chat_files::Effect::Zip {
            id: file,
            folder: path,
            ..
        },
    ] = effects.as_slice()
    else {
        panic!("the folder is zipped: {effects:?}");
    };
    assert_eq!(*path, folder);
    let file = *file;
    let _ = app.update(Message::ChatFolderZipping(id, file, 450));
    assert_eq!(
        app.server().files.files()[0].state,
        chat_files::State::Zipping(450)
    );
    let zipped = folder_zip::Zipped {
        file: Arc::new(std::fs::File::open(std::env::current_exe().unwrap()).unwrap()),
        size: 400,
        held: count(3, 900),
        took: std::time::Duration::from_millis(5),
    };
    let _ = app.update(Message::ChatFolderZipped(id, file, Ok(zipped)));
    assert!(matches!(
        asked(&mut app).as_slice(),
        [chat_files::Effect::Ask { size: 400, name, .. }] if name.ends_with(".zip")
    ));
    let _ = app.update(Message::ChatFileRoom(id, file, Ok(room())));
    let _ = app.update(Message::ChatFileSent(id, file, Ok(())));
    let lines = posted(&mut commands);
    assert!(
        matches!(lines.as_slice(), [line] if line.contains(".zip (400 B")),
        "{lines:?}"
    );
    let _ = std::fs::remove_dir_all(folder);
}

/// A folder with nothing in it, or one that can't be read, leaves the box and the app says
/// why, also when its conversation isn't the one open any more.
#[test]
fn a_folder_that_cant_go_leaves_the_box() {
    let (mut app, id, _commands) = ready();
    let (empty, folder) = dropped_folder(&mut app, "empty");
    let _ = app.update(Message::ChatFolderCounted(id, empty, Ok(count(0, 0))));
    assert!(app.server().chat.attached.is_empty());
    assert!(app.server().staged.get(empty).is_none());
    let alert = app.alerts.current().expect("it says why");
    assert!(alert.detail.ends_with("has no files in it."));

    let _ = app.update(Message::ChatFiles(vec![folder.clone()]));
    let locked = app.server().chat.attached[0];
    app.server_mut().chat.open(chat::Scope::Server, "");
    assert!(app.server().chat.attached.is_empty(), "put aside");
    let failure = folder_zip::Failure::Broke(
        "secret can't be read: this computer doesn't allow it.".into(),
        std::io::ErrorKind::PermissionDenied,
    );
    let _ = app.update(Message::ChatFolderCounted(id, locked, Err(failure)));
    assert_eq!(app.server().chat.staged().count(), 0);
    assert_eq!(
        app.alerts.current().map(|alert| alert.detail.as_str()),
        Some("secret can't be read: this computer doesn't allow it.")
    );
    let _ = std::fs::remove_dir_all(folder);
}

#[test]
fn a_file_taken_out_of_the_box_is_never_sent() {
    let (mut app, _id, mut commands) = ready();
    for _ in 0..3 {
        let _ = app.update(Message::ChatImage(Arc::from(vec![7u8; 16])));
    }
    let [first, second, third] = app.server().chat.attached[..] else {
        panic!("three in the box");
    };
    let _ = app.update(Message::ChatUnstage(second));
    assert_eq!(app.server().chat.attached, [first, third]);
    assert!(app.server().staged.get(second).is_none());
    let _ = app.update(Message::ChatUnstageAll);
    assert!(app.server().chat.attached.is_empty());
    assert!(app.server().staged.get(first).is_none());
    // An empty box sends nothing.
    let _ = app.update(Message::Chat(chat::Action::Send));
    assert!(asked(&mut app).is_empty());
    assert!(posted(&mut commands).is_empty());
}

#[test]
fn a_message_goes_with_its_files() {
    let (mut app, _id, mut commands) = ready();
    let _ = app.update(Message::ChatImage(Arc::from(vec![7u8; 16])));
    let _ = app.update(Message::Chat(chat::Action::Draft("look at this".into())));
    let _ = app.update(Message::Chat(chat::Action::Send));
    assert_eq!(posted(&mut commands), ["look at this"]);
    assert!(matches!(
        asked(&mut app).as_slice(),
        [chat_files::Effect::Ask { size: 16, .. }]
    ));
    let chat = &app.server().chat;
    assert!(chat.draft.is_empty() && chat.attached.is_empty());
}

/// Files that can't go hold back the message too: it stays in the box with them, and the
/// box says why.
#[test]
fn a_message_whose_files_cant_go_stays_in_the_box() {
    let (mut app, _id, mut commands) = ready();
    let dropped =
        std::env::temp_dir().join(format!("flexspeak-chat-gone-{}.txt", std::process::id()));
    std::fs::write(&dropped, b"hello").unwrap();
    let _ = app.update(Message::ChatFiles(vec![dropped.clone()]));
    let _ = app.update(Message::Chat(chat::Action::Draft("here you go".into())));
    std::fs::remove_file(&dropped).unwrap();
    let _ = app.update(Message::Chat(chat::Action::Send));
    let alert = app.alerts.current().expect("it says why");
    assert!(
        alert.detail.contains("can't be read any more"),
        "{}",
        alert.detail
    );
    assert!(posted(&mut commands).is_empty());
    assert!(asked(&mut app).is_empty());
    assert_eq!(app.server().chat.draft, "here you go");
    assert_eq!(app.server().chat.attached.len(), 1);

    // Signed out meanwhile: the same.
    let _ = app.update(Message::ChatUnstageAll);
    let _ = app.update(Message::ChatImage(Arc::from(vec![7u8; 16])));
    app.server_mut().files_ready = false;
    app.monster.session = None;
    let _ = app.update(Message::Chat(chat::Action::Send));
    assert!(posted(&mut commands).is_empty());
    assert_eq!(app.server().chat.attached.len(), 1);
    assert_eq!(
        app.alerts.current().map(|alert| alert.detail.as_str()),
        Some(
            "Files go only on your account's own server. Sign in to your account in Settings to send them."
        )
    );
}

#[test]
fn a_box_holds_as_many_files_as_can_be_on_their_way() {
    let (mut app, _id, _commands) = ready();
    for _ in 0..chat_files::LISTED + 1 {
        let _ = app.update(Message::ChatImage(Arc::from(vec![7u8; 16])));
    }
    assert_eq!(app.server().chat.attached.len(), chat_files::LISTED);
    let alert = app.alerts.current().expect("the last is turned away");
    assert!(
        alert.detail.starts_with("A message can carry 20 files."),
        "{}",
        alert.detail
    );
    let _ = app.update(Message::Chat(chat::Action::Send));
    assert_eq!(app.server().files.files().len(), chat_files::LISTED);
    // While they are on their way, more can wait in the box but not go yet.
    let _ = app.update(Message::ChatImage(Arc::from(vec![7u8; 16])));
    let _ = app.update(Message::Chat(chat::Action::Send));
    assert_eq!(app.server().chat.attached.len(), 1);
    assert!(
        app.alerts
            .current()
            .unwrap()
            .detail
            .contains("still on their way")
    );
    // Once one is through there is room for one more, not for two.
    let first = app.server().files.files()[0].id;
    let _ = app.update(Message::ChatFileCancel(first));
    let _ = app.update(Message::ChatImage(Arc::from(vec![7u8; 16])));
    let _ = app.update(Message::Chat(chat::Action::Send));
    assert_eq!(app.server().chat.attached.len(), 2);
    assert_eq!(
        app.alerts.current().unwrap().detail,
        "Only 1 more file can go now: take some out, or wait until others are through."
    );
}

#[test]
fn nothing_is_sent_off_the_backends_server() {
    let (mut app, _commands) = collecting(true);
    let _ = app.chat_share_tick(Instant::now());
    assert!(!app.server().files_ready);
    let _ = app.update(Message::ChatImage(Arc::from(vec![7u8; 16])));
    assert!(asked(&mut app).is_empty());
    assert!(app.server().files.files().is_empty());
    assert!(app.server().chat.attached.is_empty(), "nor does it wait");
    assert!(app.alerts.current().is_some(), "it says why");
}

/// A backend that takes no files, or one from before them, still shares the history, but
/// nothing offers to send a file or sends one.
#[test]
fn a_backend_that_takes_no_files_is_sent_none() {
    let (mut app, _id, _commands) = on_the_backends_server(false);
    assert!(!app.server().files_ready);
    assert_eq!(app.server().share_logged, "on", "history is shared");
    let _ = app.update(Message::ChatImage(Arc::from(vec![7u8; 16])));
    let dropped = std::env::temp_dir().join(format!(
        "flexspeak-chat-file-test-{}.txt",
        std::process::id()
    ));
    std::fs::write(&dropped, b"hello").unwrap();
    let _ = app.update(Message::ChatFiles(vec![dropped.clone()]));
    let _ = std::fs::remove_file(&dropped);
    assert!(asked(&mut app).is_empty());
    assert!(app.server().files.files().is_empty());
    assert_eq!(
        app.alerts.current().map(|alert| alert.detail.as_str()),
        Some("This server takes no files.")
    );
}

/// Removing an upload that broke off gives its room on Files back, and a 404 for room
/// means the backend takes no files after all.
#[test]
fn a_failed_upload_taken_off_gives_its_room_back_and_a_404_ends_files() {
    let (mut app, id, _commands) = ready();
    let file = pasted(&mut app, id);
    let broke = chat_files::Failure::Broke("The connection broke.".into());
    let _ = app.update(Message::ChatFileSent(id, file, Err(broke)));
    let _ = app.update(Message::ChatFileCancel(file));
    assert!(matches!(
        asked(&mut app).as_slice(),
        [chat_files::Effect::GiveUp { room: given }] if *given == room()
    ));

    let _ = app.update(Message::ChatImage(Arc::from(vec![7u8; 16])));
    let _ = app.update(Message::Chat(chat::Action::Send));
    let effects = asked(&mut app);
    let [chat_files::Effect::Ask { id: second, .. }] = effects.as_slice() else {
        panic!("room is asked for: {effects:?}");
    };
    let gone = backend_api::Problem {
        error: backend_api::problem::NOT_FOUND.into(),
        message: "Not found.".into(),
        tries_left: None,
    };
    let _ = app.update(Message::ChatFileRoom(id, *second, Err(gone)));
    let _ = app.chat_share_tick(Instant::now());
    assert!(
        !app.server().files_ready,
        "no paperclip until it is asked again"
    );
}

/// The server refuses a file's line while something else is being written: the writing
/// stays in the box, and the file is listed again with its link to copy.
#[test]
fn a_refused_file_line_lists_the_file_again() {
    let (mut app, id, mut commands) = ready();
    let file = pasted(&mut app, id);
    let _ = app.update(Message::Chat(chat::Action::Draft("still typing".into())));
    let _ = app.update(Message::ChatFileSent(id, file, Ok(())));
    let numbers: Vec<u64> = std::iter::from_fn(|| commands.try_recv().ok())
        .filter_map(|command| match command {
            client::Command::Chat(client::ChatTarget::Channel, _, number) => number,
            _ => None,
        })
        .collect();
    let [number] = numbers[..] else {
        panic!("one line, with its number");
    };
    assert!(
        app.server().files.files().is_empty(),
        "done, as far as anyone knows"
    );
    let _ = app.update(Message::Backend(
        id,
        client::Event::ChatRefused(
            Some(number),
            "The server denied it: you lack the permission (insufficient client permissions)."
                .into(),
        ),
    ));
    assert_eq!(app.server().chat.draft, "still typing");
    let [out] = app.server().files.files() else {
        panic!("listed again");
    };
    assert_eq!(
        out.state,
        chat_files::State::Held("The server didn't take its line.".into())
    );
    assert!(matches!(
        app.update(Message::ChatFileCopy(file)),
        Task::Copy(link) if link == "https://files.example/share#secret"
    ));
}

#[test]
fn leaving_the_channel_first_keeps_the_link_to_copy() {
    let (mut app, id, mut commands) = ready();
    let file = pasted(&mut app, id);
    let mut moved = app.server().state.clone();
    moved.current = Some(moved.channels[1].clone());
    let _ = app.update(Message::Backend(id, client::Event::State(moved)));
    let _ = app.update(Message::ChatFileSent(id, file, Ok(())));
    assert!(posted(&mut commands).is_empty(), "not in the new channel");
    let out = &app.server().files.files()[0];
    assert_eq!(
        out.state,
        chat_files::State::Held("You left the channel it was for.".into())
    );
    assert!(matches!(
        app.update(Message::ChatFileCopy(file)),
        Task::Copy(link) if link == "https://files.example/share#secret"
    ));
    let _ = app.update(Message::ChatFileCancel(file));
    assert!(app.server().files.files().is_empty());
}

#[test]
fn a_file_that_lacks_only_its_line_is_posted_once_you_are_back() {
    let (mut app, id, mut commands) = ready();
    let file = pasted(&mut app, id);
    let there = app.server().state.clone();
    let mut moved = there.clone();
    moved.current = Some(moved.channels[1].clone());
    let _ = app.update(Message::Backend(id, client::Event::State(moved)));
    let _ = app.update(Message::ChatFileSent(id, file, Ok(())));
    assert!(!app.chat_file_reaches(&app.server().files.files()[0]));
    let _ = app.update(Message::ChatFileRetry(file));
    assert!(posted(&mut commands).is_empty(), "still elsewhere");
    let _ = app.update(Message::Backend(id, client::Event::State(there)));
    assert!(app.chat_file_reaches(&app.server().files.files()[0]));
    let _ = app.update(Message::ChatFileRetry(file));
    assert_eq!(posted(&mut commands).len(), 1);
    assert!(app.server().files.files().is_empty());
}

#[test]
fn a_file_that_stops_out_of_sight_says_so() {
    let broke = || chat_files::Failure::Broke("The connection broke.".into());
    let told = |app: &App| app.alerts.current().map(|alert| alert.detail.clone());
    // With its row on screen, that says it.
    let (mut app, id, _commands) = ready();
    app.window_focused = true;
    app.chat_options.hidden = false;
    let file = pasted(&mut app, id);
    let _ = app.update(Message::ChatFileSent(id, file, Err(broke())));
    assert_eq!(told(&app), None);
    // With the chat folded, a notice does.
    let _ = app.update(Message::ChatOpen(false));
    let _ = app.update(Message::ChatFileRetry(file));
    let _ = app.update(Message::ChatFileSent(id, file, Err(broke())));
    let said = told(&app).expect("a notice");
    assert!(
        said.starts_with("Image ") && said.ends_with(" wasn't sent. The connection broke."),
        "{said}"
    );
    // In the background it waits until you are back, as it fades after a while.
    let _ = app.update(Message::ChatFileRetry(file));
    assert_eq!(told(&app), None);
    let _ = app.update(Message::WindowFocus(false));
    let _ = app.update(Message::ChatFileSent(id, file, Err(broke())));
    assert_eq!(told(&app), None);
    let _ = app.update(Message::WindowFocus(true));
    assert_eq!(told(&app), Some(said));
}

#[test]
fn files_that_stop_one_after_another_are_counted_on_one_card() {
    let broke = || chat_files::Failure::Broke("The connection broke.".into());
    let (mut app, id, _commands) = ready();
    app.window_focused = true;
    app.chat_options.hidden = true;
    for _ in 0..4 {
        let _ = app.update(Message::ChatImage(Arc::from(vec![7u8; 16])));
    }
    let _ = app.update(Message::Chat(chat::Action::Send));
    app.raise_for(id, Source::Chat, "Flood");
    let files: Vec<u64> = (app.server().files.files().iter())
        .map(|out| out.id)
        .collect();
    let told = |app: &App| {
        let shown = app.alerts.visible();
        let card = shown.iter().find(|card| card.source == Source::ChatUpload);
        card.map(|card| (card.id, card.detail.clone()))
    };
    let stop = |app: &mut App, file: u64| {
        let _ = app.update(Message::ChatFileRoom(id, file, Ok(room())));
        let _ = app.update(Message::ChatFileSent(id, file, Err(broke())));
    };
    stop(&mut app, files[0]);
    let (card, one) = told(&app).expect("a card");
    stop(&mut app, files[1]);
    stop(&mut app, files[2]);
    assert_eq!(
        told(&app),
        Some((card, format!("3 files weren't sent. {one}")))
    );
    assert!(app.alerts.shows(Source::Chat), "about something else");
    // Closed, that is known: the next is told alone.
    app.alerts.dismiss(card);
    stop(&mut app, files[3]);
    let (_, last) = told(&app).expect("a new card");
    assert!(last.starts_with("Image "), "{last}");
}

#[test]
fn downloads_that_stop_one_after_another_are_counted_on_one_card() {
    let (mut app, _id, _commands) = ready();
    app.window_focused = true;
    app.chat_options.hidden = true;
    let shared = |n: char| {
        let token = n.to_string().repeat(43);
        let line = format!("{n}.zip (2 KB) {}/share#{token}", chat_preview::ORIGIN);
        chat_preview::Shared::parse(&line).unwrap()
    };
    let files = ['a', 'b'].map(shared);
    app.previews.offline = true;
    for file in &files {
        let _ = app.update(Message::ChatDownload(file.clone()));
    }
    for file in &files {
        let broke = chat_preview::Failure::Broken("The download broke off.".into());
        let _ = app.update(Message::ChatDownloadOpened(file.token.clone(), Err(broke)));
    }
    assert_eq!(
        app.alerts.current().unwrap().detail,
        "2 files weren't downloaded. a.zip wasn't downloaded. The download broke off."
    );
}

#[test]
fn several_dropped_files_that_cant_go_are_counted_in_one_notice() {
    let (mut app, _id, _commands) = ready();
    let gone = |n: u32| {
        std::env::temp_dir().join(format!("flexspeak-never-{n}-{}.txt", std::process::id()))
    };
    let _ = app.update(Message::ChatFiles(vec![gone(1)]));
    let one = app.alerts.current().unwrap().detail.clone();
    assert!(!one.contains("weren't added"), "{one}");
    let _ = app.update(Message::ChatFiles(vec![gone(1), gone(2), gone(3)]));
    let several = app.alerts.current().unwrap().detail.clone();
    assert_eq!(several, format!("3 files weren't added. {one}"));
}

#[test]
fn a_kick_says_that_the_files_on_their_way_stopped() {
    let (mut app, id, _commands) = ready();
    let _ = pasted(&mut app, id);
    let _ = app.update(Message::Backend(
        id,
        client::Event::Stopped(Some((Source::Connection, "Kicked: Take a break".into()))),
    ));
    let alert = app.alerts.current().unwrap();
    assert!(
        alert.detail.ends_with(". The file on its way stopped."),
        "{}",
        alert.detail
    );
}

#[test]
fn a_failed_upload_is_tried_again_where_it_stopped() {
    let (mut app, id, _commands) = ready();
    let file = pasted(&mut app, id);
    let broke = chat_files::Failure::Broke("The connection broke.".into());
    let _ = app.update(Message::ChatFileSent(id, file, Err(broke)));
    assert!(matches!(
        app.server().files.files()[0].state,
        chat_files::State::Failed(_)
    ));
    let _ = app.update(Message::ChatFileRetry(file));
    assert!(matches!(
        asked(&mut app).as_slice(),
        [chat_files::Effect::Upload { resume: true, .. }]
    ));
}

#[test]
fn a_signed_out_answer_ends_the_session() {
    let (mut app, id, _commands) = ready();
    let _ = app.update(Message::ChatImage(Arc::from(vec![7u8; 16])));
    let _ = app.update(Message::Chat(chat::Action::Send));
    let effects = asked(&mut app);
    let [chat_files::Effect::Ask { id: file, .. }] = effects.as_slice() else {
        panic!();
    };
    let ended = backend_api::Problem {
        error: backend_api::problem::SIGNED_OUT.into(),
        message: String::new(),
        tries_left: None,
    };
    let _ = app.update(Message::ChatFileRoom(id, *file, Err(ended)));
    assert_eq!(app.monster.session, None);
    assert_eq!(
        app.server().files.files()[0].state,
        chat_files::State::Failed("Sign in again to send files.".into())
    );
}
