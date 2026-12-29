//! What you were writing to a server when its connection ended by itself, kept for when it is
//! made again.

use crate::{App, ServerSession, chat, hub};

/// What a server's message box held.
pub struct Unsent {
    /// Whom it was for, and what they are called.
    scope: chat::Scope,
    name: String,
    text: String,
    /// The channel you were in, for a message to the channel.
    room: u64,
}

impl Unsent {
    /// What is in a server's message box, if anything is: its words alone, as the files with them
    /// go with the connection.
    pub(super) fn of(session: &ServerSession) -> Option<Self> {
        let chat = &session.chat;
        if chat.draft.trim().is_empty() {
            return None;
        }
        let name = match &chat.target {
            // Known by their client number alone, which is somebody else's next time.
            chat::Scope::Private(key) if key.starts_with('#') => return None,
            chat::Scope::Private(key) => chat.peer(key).map(|peer| peer.name.clone()),
            chat::Scope::Past(_) => return None,
            chat::Scope::Channel | chat::Scope::Server => None,
        };
        Some(Self {
            scope: chat.target.clone(),
            name: name.unwrap_or_default(),
            text: chat.draft.clone(),
            room: chat.here,
        })
    }
}

impl App {
    /// Puts back what was being written to the server at `address` when its last connection
    /// ended, unless something is in the box already.
    pub(super) fn bring_back_unsent(&mut self, id: hub::SessionId, address: &str) {
        if let Some(unsent) = self.unsent.remove(address)
            && let Some(session) = self.session_mut(id)
        {
            let Unsent {
                scope,
                name,
                text,
                room,
            } = unsent;
            session.chat.bring_back(scope, &name, text, room);
        }
    }
}

/// Why a connection ended, and that the `files` on their way there stopped with it.
pub(super) fn with_files(why: String, files: usize) -> String {
    let stop = if why.ends_with(['.', '!', '?']) {
        ""
    } else {
        "."
    };
    match files {
        0 => why,
        1 => format!("{why}{stop} The file on its way stopped."),
        files => format!("{why}{stop} The {files} files on their way stopped."),
    }
}
