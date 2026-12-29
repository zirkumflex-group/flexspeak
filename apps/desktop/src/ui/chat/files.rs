//! Files in the chat: dropped, pasted or picked, waiting in the message box, and on their way.

use std::path::PathBuf;
use std::sync::Arc;

use rune::{El, Tx, col, el, icon, row, text};
use rune_kit::Kit;

use super::super::dispatch::dispatch;
use super::super::file_lists::{self, Files, Look};
use super::super::theme::{Theme, radius, ty};
use super::super::widgets::{Variant, icon_button, meter};
use super::super::{file_card, icons};
use super::composer::inline_button;
use crate::chat::Scope;
use crate::chat_files::{self, Outgoing, Staged};
use crate::monster::facts::thousands;
use crate::{App, Message, chat_preview};

/// Lets `panel` take files dropped on it, where files can be sent.
pub(super) fn drops(s: &App, t: &Theme, panel: El) -> El {
    if !s.server().files_ready {
        return panel;
    }
    panel
        .on_drop_files(|s: &mut App, files: &[PathBuf], tx: &mut Tx| {
            s.ui.chat_drop = false;
            dispatch(s, tx, Message::ChatFiles(files.to_vec()));
        })
        .accepts_drag(|s: &App, _: &[PathBuf]| takes_files(s))
        .on_drop_hover(|s: &mut App, over, _: &mut Tx| s.ui.chat_drop = over)
        .children((s.ui.chat_drop && takes_files(s)).then(|| drop_target(t)))
}

/// Whether the chat takes files just now: on the backend's server, pointed at a conversation
/// that can be written to.
fn takes_files(s: &App) -> bool {
    let server = s.server();
    server.files_ready && !matches!(server.chat.target, Scope::Past(_))
}

/// The paperclip, where files can be sent: it picks files to add to the message.
pub(super) fn attach(s: &App, t: &Theme, enabled: bool) -> Option<El> {
    s.server().files_ready.then(|| {
        icon_button(
            t,
            "chat-attach",
            &icons::PAPERCLIP,
            "Add files · kept 7 days",
            Variant::Ghost,
            (enabled && takes_files(s)).then_some(Message::ChatPickFiles),
        )
    })
}

/// A paste into the message box. Files copied in the file manager, or a picture with no text
/// beside it (a screenshot), wait in the box where files can be sent; anything else pastes as
/// text.
pub(super) fn paste(s: &mut App, content: &rune::ClipboardContent, tx: &mut Tx) -> bool {
    // Where files can't go, a notice says why, unless there is text to paste instead.
    if !takes_files(s) && !content.text().trim().is_empty() {
        return false;
    }
    if !content.files().is_empty() {
        dispatch(s, tx, Message::ChatFiles(content.files().to_vec()));
        return true;
    }
    // Office copies text with a picture of it: that pastes as the text.
    if let Some(image) = content.image()
        && content.text().trim().is_empty()
    {
        dispatch(s, tx, Message::ChatImage(Arc::from(image.png())));
        return true;
    }
    false
}

/// Over the chat while files are dragged onto it: dropped, they wait in the message box, to go
/// with the message.
fn drop_target(t: &Theme) -> El {
    el().key("chat-drop")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .padding(8.0)
        .fill(t.canvas.alpha(0.88))
        .child(
            col()
                .w_full()
                .h_full()
                .center()
                .gap(6.0)
                .radius(radius::CARD)
                .fill(t.accent.alpha(if t.dark { 0.12 } else { 0.09 }))
                .border(1.5, t.accent.alpha(0.6))
                .child(icon(&icons::PAPERCLIP, 24.0).color(t.accent).a11y_hidden())
                .child(text("Drop to add").font(ty::HEADING).color(t.text))
                .child(
                    text("Sent with your message · kept 7 days")
                        .font(ty::CAPTION)
                        .color(t.muted),
                ),
        )
}

/// Whether a folder waits in the message box, which its count then doesn't call a file.
pub(super) fn has_folder(s: &App) -> bool {
    let server = s.server();
    let mut waiting = server.chat.attached.iter();
    waiting.any(|&id| {
        server
            .staged
            .get(id)
            .is_some_and(|file| file.folder.is_some())
    })
}

/// The files and folders waiting in the message box, between who gets them and the field.
/// Nothing of them has left this computer: Send sends them with the text, and each can be taken
/// out first.
pub(super) fn tray(s: &App, t: &Theme, k: &Kit, look: Look) -> Option<El> {
    let server = s.server();
    let files: Vec<&Staged> = server
        .chat
        .attached
        .iter()
        .filter_map(|&id| server.staged.get(id))
        .collect();
    if files.is_empty() {
        return None;
    }
    let several = files.len() > 1;
    let line = (several || !matches!(look, Look::Whole(_))).then(|| {
        let total = files.iter().map(|file| file.size).sum();
        let words = format!(
            "{} {} · {}",
            files.len(),
            match (has_folder(s), several) {
                (true, true) => "items",
                (true, false) => "folder",
                (false, true) => "files",
                (false, false) => "file",
            },
            chat_files::size_text(total)
        );
        let clear = several.then(|| {
            inline_button(
                t,
                "chat-unstage-all",
                "Remove All",
                "Take every file out of this message",
                Message::ChatUnstageAll,
            )
        });
        let open = look != Look::Folded;
        file_lists::line(t, Files::Waiting, open, [words, String::new()], clear)
    });
    let rows = files.iter().map(|file| staged(t, file)).collect();
    let list = file_lists::list(k, Files::Waiting, look, line, rows);
    Some(
        col()
            .key(Files::Waiting.key())
            .w_full()
            .px(4.0)
            .pb(2.0)
            .child(list),
    )
}

/// One file waiting in the message box: a picture's thumbnail or the kind's glyph, the name
/// with its extension in view, its size, and the button that takes it out. A folder says how many
/// files it holds as well, and that they go as a zip once they are counted.
fn staged(t: &Theme, file: &Staged) -> El {
    let size = chat_files::size_text(file.size);
    let size = match &file.folder {
        None => size,
        Some(held) => {
            let files = thousands(held.files);
            let files = format!("{files} {}", if held.files == 1 { "file" } else { "files" });
            match (held.counted, held.files) {
                (true, _) => format!("{files} · {size} · as a zip"),
                (false, 0) => "Counting its files".to_owned(),
                (false, _) => format!("Counting · {files} · {size}"),
            }
        }
    };
    let glyph = if file.folder.is_some() {
        &icons::FOLDER
    } else {
        file_card::glyph(chat_preview::Kind::of(&file.name))
    };
    let preview = el().key("thumb").size(32.0, 32.0).radius(4.0).a11y_hidden();
    let preview = match &file.thumbnail {
        Some(pixels) => preview.pixels_fit(pixels, rune::SurfaceFit::Fill),
        None => preview
            .fill(t.wash(0.06))
            .center()
            .child(icon(glyph, 16.0).color(t.muted)),
    };
    row()
        .key(format!("chat-staged-{}", file.id))
        .role("listitem")
        .label(format!("{}, {size}", file.name))
        .w_full()
        .h(file_lists::WAITING_ROW)
        .pl(6.0)
        .pr(2.0)
        .gap(8.0)
        .center_y()
        .child(preview)
        .child(
            col()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .gap(1.0)
                .child(file_card::file_name(t, &file.name))
                .child(
                    text(size.clone())
                        .font(ty::CAPTION.features("'tnum' 1"))
                        .color(t.faint)
                        .truncate()
                        .shrink()
                        .min_w(0.0)
                        .help_when_truncated(size)
                        .a11y_hidden(),
                ),
        )
        .child(icon_button(
            t,
            "remove",
            &icons::X,
            "Remove",
            Variant::Ghost,
            Some(Message::ChatUnstage(file.id)),
        ))
}

/// The files on their way from this server's chat, oldest first.
pub(super) fn uploads(s: &App, t: &Theme, k: &Kit, look: Look) -> Option<El> {
    let files = s.server().files.files();
    let rows = files
        .iter()
        .map(|file| upload(t, file, s.chat_file_reaches(file)))
        .collect();
    let words = file_lists::sending(files);
    file_lists::over_box(t, k, Files::Sending, look, words, rows)
}

/// One file being sent: its name, how far it got or why it stopped, and what can be done.
/// `reaches` is whether the line of one that lacks only that could be posted now.
fn upload(t: &Theme, file: &Outgoing, reaches: bool) -> El {
    use chat_files::{State, size_text};
    let size = size_text(file.size);
    let (detail, ink, level) = match &file.state {
        State::Waiting => (format!("{size} · waiting"), t.faint, None),
        State::Zipping(done) => (
            format!("Zipping · {} of {size}", size_text(*done)),
            t.muted,
            Some(*done as f32 / file.size.max(1) as f32),
        ),
        State::Asking => (format!("{size} · starting"), t.faint, Some(0.0)),
        State::Sending { sent, speed } => {
            let mut detail = format!("{} of {size}", size_text(*sent));
            if let Some(speed) = speed {
                detail.push_str(&format!(" · {}/s", size_text(*speed as u64)));
            }
            (
                detail,
                t.muted,
                Some(*sent as f32 / file.size.max(1) as f32),
            )
        }
        State::Failed(why) => (why.clone(), t.fair, None),
        State::Held(why) => (file_lists::held(why, reaches), t.muted, None),
    };
    let id = file.id;
    let glyph = file_card::glyph(chat_preview::Kind::of(&file.name));
    let mut actions = row().key("actions").gap(2.0);
    let lacks_line = matches!(file.state, State::Held(_));
    if matches!(file.state, State::Failed(_)) || (lacks_line && reaches) {
        actions = actions.child(icon_button(
            t,
            "retry",
            &icons::ROTATE_CW,
            "Try again",
            Variant::Ghost,
            Some(Message::ChatFileRetry(id)),
        ));
    }
    if lacks_line {
        actions = actions.child(icon_button(
            t,
            "copy",
            &icons::LINK,
            "Copy link",
            Variant::Ghost,
            Some(Message::ChatFileCopy(id)),
        ));
    }
    actions = actions.child(icon_button(
        t,
        "stop",
        &icons::X,
        match file.state {
            State::Failed(_) | State::Held(_) => "Remove",
            State::Zipping(_) => "Stop zipping",
            _ => "Stop sending",
        },
        Variant::Ghost,
        Some(Message::ChatFileCancel(id)),
    ));
    row()
        .key(format!("chat-file-{id}"))
        .role("listitem")
        .label(file.name.clone())
        .w_full()
        .py(4.0)
        .gap(8.0)
        .center_y()
        .child(icon(glyph, 16.0).color(t.muted).a11y_hidden())
        .child(
            col()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .gap(2.0)
                .child(file_card::file_name(t, &file.name))
                .child(
                    text(detail)
                        .font(ty::CAPTION.features("'tnum' 1"))
                        .color(ink)
                        .w_full()
                        .wrap(),
                )
                .children(level.map(|level| meter(t, "progress", level, t.accent))),
        )
        .child(actions)
}
