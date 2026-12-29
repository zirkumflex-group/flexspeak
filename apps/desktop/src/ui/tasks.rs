//! What a message leaves to do after it: jobs on the runtime, dialogs, the clipboard, links.

use rune::Tx;
use tokio::sync::mpsc;

use super::dispatch::{dispatch, dispatch_visible, no_dialog, not_started};
use super::state::Field;
use crate::{App, Message, client};

/// A [`Task::Stream`] job: interim messages go to the callback, the result is the last one.
pub type StreamJob = dyn FnOnce(&dyn Fn(Message)) -> Message + Send;

pub enum Task {
    None,
    Batch(Vec<Task>),
    Exit,
    Copy(String),
    Focus(Field),
    /// The system's file picker, for files to send in chat.
    PickFiles,
    /// The same, for identities TeamSpeak exported.
    PickIdentityFiles,
    /// The same, for a server's picture. The number says which choice the answer belongs to.
    PickServerIcon(u64),
    /// The system's save dialog for a file sent in chat, offering its name; the answer comes
    /// back as `Message::ChatDownloadTo`.
    SaveChatFile {
        token: String,
        name: String,
    },
    /// Opens a web address in the browser.
    OpenUrl(String),
    /// Shows a file selected in its folder.
    Reveal(std::path::PathBuf),
    /// Blocking work for a worker thread; its message returns to the UI thread.
    Perform(Box<dyn FnOnce() -> Message + Send>),
    /// Blocking work for a worker thread that reports along the way: it gets a sender for
    /// interim messages (download progress) and returns its final one.
    Stream(Box<StreamJob>),
    /// A session's backend events, forwarded until the worker closes the channel.
    Events(crate::hub::SessionId, mpsc::Receiver<client::Event>),
    /// The system's open dialog, for TeamSpeak whisper lists to import.
    ChooseWhisperLists,
    /// Brings a row into view in the list that scrolls, both by their keys.
    ScrollTo(&'static str, String),
}

impl Task {
    pub fn none() -> Self {
        Self::None
    }

    pub fn batch(tasks: impl IntoIterator<Item = Task>) -> Self {
        Self::Batch(tasks.into_iter().collect())
    }

    /// Runs `future` to completion on a worker's own current-thread runtime.
    pub fn perform<T: Send + 'static>(
        future: impl Future<Output = T> + Send + 'static,
        map: impl FnOnce(T) -> Message + Send + 'static,
    ) -> Self {
        Self::Perform(Box::new(move || {
            let output = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map(|runtime| runtime.block_on(future));
            match output {
                Ok(value) => map(value),
                // Report through the normal alert path rather than losing the request.
                Err(error) => Message::Alert(crate::alerts::Source::Worker, not_started(&error)),
            }
        }))
    }
}

impl Task {
    pub fn stream(job: impl FnOnce(&dyn Fn(Message)) -> Message + Send + 'static) -> Self {
        Self::Stream(Box::new(job))
    }
}

pub(super) fn execute(s: &mut App, tx: &mut Tx, task: Task) {
    match task {
        Task::None => {}
        Task::Batch(tasks) => {
            for task in tasks {
                execute(s, tx, task);
            }
        }
        Task::Exit => tx.quit(),
        Task::ChooseWhisperLists => {
            let options = rune::FileDialogOptions {
                title: "Import Whisper Lists".into(),
                ..Default::default()
            }
            .filter("TeamSpeak whisper list", &["whisperlist"]);
            tx.open_file(options, |s: &mut App, result, tx| match result {
                Ok(Some(path)) => dispatch(
                    s,
                    tx,
                    Message::Whisper(crate::whisper_app::Msg::ImportFiles(vec![path])),
                ),
                Ok(None) => {}
                Err(error) => {
                    if let Some(import) = &mut s.whisper_import {
                        import.error = Some(no_dialog(&error));
                    }
                }
            });
        }
        Task::Copy(text) => tx.copy(text),
        Task::ScrollTo(list, row) => tx.scroll_into_view_in(list, row),
        Task::PickFiles => {
            let options = rune::FileDialogOptions {
                title: "Add Files".into(),
                ..Default::default()
            };
            tx.open_files(options, |s: &mut App, picked, tx| match picked {
                Ok(Some(paths)) => dispatch(s, tx, Message::ChatFiles(paths)),
                Ok(None) => {}
                Err(error) => dispatch(
                    s,
                    tx,
                    Message::Alert(crate::alerts::Source::Chat, no_dialog(&error)),
                ),
            });
        }
        Task::PickIdentityFiles => {
            let options = rune::FileDialogOptions {
                title: "Import Identities".into(),
                ..Default::default()
            };
            tx.open_files(options, |s: &mut App, picked, tx| match picked {
                Ok(Some(paths)) => dispatch(s, tx, Message::IdentityFiles(paths)),
                Ok(None) => {}
                Err(error) => {
                    s.identities.note = Some(Err(no_dialog(&error)));
                }
            });
        }
        Task::PickServerIcon(pick) => {
            let options = rune::FileDialogOptions {
                title: "Choose Picture".into(),
                filters: vec![(
                    "Pictures".into(),
                    ["png", "jpg", "jpeg", "webp", "gif", "bmp"]
                        .map(String::from)
                        .into(),
                )],
                ..Default::default()
            };
            tx.open_file(options, move |s: &mut App, picked, tx| match picked {
                Ok(path) => dispatch(s, tx, Message::ServerIconFile(pick, path)),
                Err(error) => {
                    dispatch(s, tx, Message::ServerIconRead(pick, Err(no_dialog(&error))));
                }
            });
        }
        Task::SaveChatFile { token, name } => {
            let options = rune::FileDialogOptions {
                title: "Save File".into(),
                directory: directories::UserDirs::new()
                    .and_then(|dirs| dirs.download_dir().map(std::path::Path::to_path_buf)),
                file_name: Some(name),
                ..Default::default()
            };
            tx.save_file(options, move |s: &mut App, picked, tx| {
                let place = picked.map_err(|error| {
                    tracing::warn!(%error, "no file dialog");
                    "The dialog for saving it didn't open.".to_owned()
                });
                dispatch(s, tx, Message::ChatDownloadTo(token, place));
            });
        }
        Task::OpenUrl(url) => open_link(s, &url, tx),
        Task::Reveal(path) => {
            // The system says nothing of a file that has gone since.
            let detail = if path.exists() {
                tx.reveal_path(&path).err().map(|error| {
                    tracing::warn!(%error, "a folder didn't open");
                    format!("Look for {} yourself.", path.display())
                })
            } else {
                Some("The file isn't there any more.".into())
            };
            if let Some(detail) = detail {
                dispatch(s, tx, Message::Alert(crate::alerts::Source::Folder, detail));
            }
        }
        Task::Focus(Field::ChannelPassword) => s.ui.channel_password.focused = true,
        Task::Focus(Field::PokeMessage) => s.ui.poke_message.focused = true,
        Task::Focus(Field::AwayMessage) => s.ui.away_message.focused = true,
        Task::Focus(Field::ModerationReason) => s.ui.moderation_reason.focused = true,
        // Selected, so that what is typed takes the old one's place.
        Task::Focus(Field::PassingName) => {
            s.sync_fields();
            let field = &mut s.ui.passing_name;
            (field.anchor, field.focus) = (0, field.text.len());
            field.focused = true;
        }
        Task::Focus(Field::GroupSearch) => s.ui.group_search.focused = true,
        Task::Perform(job) => {
            let handle = s.handle.clone();
            let spawned = std::thread::Builder::new()
                .name("flexspeak-task".into())
                .spawn(move || {
                    let message = job();
                    if let Some(handle) = handle {
                        handle.update(move |s, tx| dispatch(s, tx, message));
                    }
                });
            if let Err(error) = spawned {
                (s.alerts).raise(crate::alerts::Source::Worker, not_started(&error));
            }
        }
        Task::Stream(job) => {
            let handle = s.handle.clone();
            let spawned = std::thread::Builder::new()
                .name("flexspeak-task".into())
                .spawn(move || {
                    let deliver = |message: Message| {
                        if let Some(handle) = &handle {
                            handle.update(move |s, tx| dispatch(s, tx, message));
                        }
                    };
                    let message = job(&deliver);
                    deliver(message);
                });
            if let Err(error) = spawned {
                (s.alerts).raise(crate::alerts::Source::Worker, not_started(&error));
            }
        }
        Task::Events(id, mut events) => {
            let Some(handle) = s.handle.clone() else {
                return;
            };
            let spawned = std::thread::Builder::new()
                .name("flexspeak-events".into())
                .spawn(move || {
                    while let Some(event) = events.blocking_recv() {
                        let mut batch = vec![event];
                        // Bound the drain to the events already queued, so a busy producer
                        // cannot postpone delivery indefinitely.
                        for _ in 0..events.len() {
                            let Ok(event) = events.try_recv() else {
                                break;
                            };
                            batch.push(event);
                        }
                        // One visible event redraws the batch, wherever it falls in it.
                        handle.update_if(move |s, tx| {
                            batch.into_iter().fold(false, |visible, event| {
                                dispatch_visible(s, tx, Message::Backend(id, event)) | visible
                            })
                        });
                    }
                });
            if let Err(error) = spawned {
                (s.alerts).raise(crate::alerts::Source::Worker, not_started(&error));
            }
        }
    }
}

/// Opens a web or mail link, or says why it didn't open. It doesn't say which link: it may come
/// from a chat, and problems are written to the log.
pub(super) fn open_link(s: &mut App, url: &str, tx: &mut Tx) {
    let failed = |s: &mut App, tx: &mut Tx, error: rune::OpenUrlError| {
        let detail = match error {
            rune::OpenUrlError::Failed(why) => format!("The system said: {why}"),
            rune::OpenUrlError::UnsupportedScheme(kind) => {
                format!("Flexspeak opens web and mail links, not {kind}: links.")
            }
            _ => "It isn't a complete link.".into(),
        };
        dispatch(s, tx, Message::Alert(crate::alerts::Source::Link, detail));
    };
    let asked = tx.open_url_then(url, move |s: &mut App, opened, tx| {
        if let Err(error) = opened {
            failed(s, tx, error);
        }
    });
    if let Err(error) = asked {
        failed(s, tx, error);
    }
}
