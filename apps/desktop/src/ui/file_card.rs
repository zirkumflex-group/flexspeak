//! Files sent in chat (#118): the card a file's line draws as in the history, the downloads
//! over the message box, and a picture shown full size over the window. What loads, and
//! when, is `chat_preview`'s.
//!
//! A card is one well: the kind's glyph, the file's own name (its extension always shows),
//! its size and the day Files lets it go, and Ghost buttons to download it or open its page.
//! Below a hairline in the same well sits what can be shown of it: a picture's thumbnail,
//! which opens full size, the start of a text or code file, coloured, rendered Markdown, or
//! the files a zip holds. Long text folds after a few lines.

use rune::{El, Span, TextStyle, Tx, col, el, icon, rich, row, text};
use rune_kit::{Kit, Markdown, MarkdownStyle};

use super::dispatch::{dispatch, send};
use super::file_lists::{self, Files, Look};
use super::icons;
use super::theme::{Theme, ty};
use super::widgets::{Variant, button, divider, icon_button, meter, well};
use crate::chat_files::size_text;
use crate::chat_preview::{Download, Kind, Preview, Previews, Ready, Saving, Shared, Shown};
use crate::{App, Message};

/// Lines of text or code a folded preview shows, and the most an unfolded one does.
const FOLDED: usize = 8;
const UNFOLDED: usize = 200;
/// Markdown folds by its source lines, a few more of them since they render looser.
const FOLDED_MARKDOWN: usize = 12;
/// The largest a thumbnail is drawn, in points.
const THUMB_W: f32 = 280.0;
const THUMB_H: f32 = 220.0;
/// A picture's place while it loads.
const LOADING_H: f32 = 120.0;
/// Code and plain text, a step under body text.
const CODE: TextStyle = TextStyle::new(11.5, 400.0).lh(17.0).mono();
const CAPTION_NUMBERS: TextStyle = ty::CAPTION.features("'tnum' 1");

pub(super) fn glyph(kind: Kind) -> &'static rune::Icon {
    match kind {
        Kind::Image => &icons::FILE_IMAGE,
        Kind::Markdown | Kind::Text(None) => &icons::FILE_TEXT,
        Kind::Text(Some(_)) => &icons::FILE_CODE,
        Kind::Zip => &icons::FILE_ARCHIVE,
        Kind::Other => &icons::FILE,
    }
}

/// A file's name with its extension kept in view: a long name fades out before the dot.
pub(super) fn file_name(t: &Theme, name: &str) -> El {
    let (stem, extension) = match name.rfind('.') {
        Some(dot) if dot > 0 && name.len() - dot <= 12 => name.split_at(dot),
        _ => (name, ""),
    };
    let mut line = row().w_full().min_w(0.0).child(
        text(stem.to_owned())
            .font(ty::SMALL_STRONG)
            .color(t.text)
            .truncate_fade()
            .shrink()
            .min_w(0.0)
            .help_when_truncated(name.to_owned()),
    );
    if !extension.is_empty() {
        line = line.child(
            text(extension.to_owned())
                .font(ty::SMALL_STRONG)
                .color(t.text),
        );
    }
    line.a11y_hidden()
}

/// The file's whole name once Files said it, else the line's.
fn name_of<'a>(shared: &'a Shared, ready: Option<&'a Ready>) -> &'a str {
    ready
        .map(|ready| ready.name.as_str())
        .filter(|name| !name.is_empty())
        .unwrap_or(&shared.name)
}

/// A file's line in the history, as its card. Loads its preview once it comes on screen.
pub fn card(t: &Theme, k: &Kit, previews: &Previews, shared: &Shared) -> El {
    let kind = shared.kind();
    let preview = previews.preview(&shared.token);
    let ready = match preview {
        Some(Preview::Ready(ready)) => Some(ready),
        _ => None,
    };
    let gone = matches!(preview, Some(Preview::Gone));
    let name = name_of(shared, ready);
    let size = ready.map_or_else(|| shared.size.clone(), |ready| size_text(ready.size));
    let until = shared.until.clone().or_else(|| {
        ready
            .filter(|ready| ready.expires_at > 0)
            .and_then(|ready| {
                use chrono::TimeZone;
                chrono::Local.timestamp_opt(ready.expires_at, 0).single()
            })
            .map(|when| when.format("%-d %b").to_string())
    });
    let detail = match (gone, until) {
        (true, _) => format!("{size} · no longer available"),
        (false, Some(until)) => format!("{size} · kept until {until}"),
        (false, None) => size,
    };
    let saving = previews
        .download_of(&shared.token)
        .is_some_and(|download| download.state.busy());
    // A text preview's copy button, in the head so a short file needs no row under it.
    let copy = ready.and_then(|ready| match ready.body {
        Shown::Text { cut, .. } => Some(icon_button(
            t,
            "copy",
            &icons::COPY,
            if cut {
                "Copy the first 64 KB"
            } else {
                "Copy the text"
            },
            Variant::Ghost,
            Some(Message::ChatPreviewCopy(shared.token.clone())),
        )),
        _ => None,
    });
    let actions = row()
        .key("actions")
        .gap(2.0)
        .children(copy)
        .child(icon_button(
            t,
            "download",
            &icons::DOWNLOAD,
            if saving { "Downloading" } else { "Download" },
            Variant::Ghost,
            (!gone && !saving).then(|| Message::ChatDownload(shared.clone())),
        ))
        .child(icon_button(
            t,
            "browser",
            &icons::EXTERNAL_LINK,
            "Open in the browser",
            Variant::Ghost,
            (!gone).then(|| Message::ChatFileLink(shared.link.clone())),
        ));
    let head = row()
        .key("head")
        .w_full()
        .pl(10.0)
        .pr(4.0)
        .py(4.0)
        .gap(8.0)
        .center_y()
        .child(
            icon(glyph(kind), 16.0)
                .color(if gone { t.faint } else { t.muted })
                .a11y_hidden(),
        )
        .child(
            col()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .gap(1.0)
                .child(file_name(t, name))
                .child(
                    text(detail.clone())
                        .font(CAPTION_NUMBERS)
                        .color(t.faint)
                        .truncate_fade()
                        .min_w(0.0)
                        .help_when_truncated(detail.clone())
                        .a11y_hidden(),
                ),
        )
        .child(actions);
    let body = match preview {
        Some(Preview::Ready(ready)) => shown(t, k, previews, shared, ready),
        Some(Preview::Queued | Preview::Loading) => Some(loading(t, kind)),
        // Not seen yet: its place is kept, so the history doesn't jump when it loads.
        None if shared.previewed() => Some(loading(t, kind)),
        // It broke too often to be tried again by itself.
        Some(Preview::Failed(_)) if previews.given_up(&shared.token) => {
            Some(again(t, shared.clone()))
        }
        _ => None,
    };
    let seen = shared.clone();
    well(t)
        .key("file")
        .mt(3.0)
        .role("group")
        .label(format!("{name}, {detail}"))
        .opacity(if gone { 0.8 } else { 1.0 })
        .child(head)
        .children(body.map(|body| col().w_full().child(divider(t)).child(body)))
        .on_visible(move |s: &mut App, on, tx: &mut Tx| {
            if on {
                dispatch(s, tx, Message::ChatPreviewSeen(seen.clone()));
            }
        })
}

/// The place of a preview on its way: about the height it will take, and nothing moving, so
/// an idle window stays idle.
fn loading(t: &Theme, kind: Kind) -> El {
    let height = match kind {
        Kind::Image => LOADING_H,
        Kind::Zip => 44.0,
        _ => 64.0,
    };
    el().key("loading")
        .w_full()
        .h(height)
        .padding(8.0)
        .a11y_hidden()
        .child(el().w_full().h_full().radius(4.0).fill(t.wash(0.04)))
}

/// In the place of a preview that didn't load: says so, and tries again when it is pressed.
fn again(t: &Theme, shared: Shared) -> El {
    row()
        .key("again")
        .role("button")
        .label("The preview didn't load. Try again.")
        .help("Try again")
        .w_full()
        .h(28.0)
        .px(10.0)
        .center_y()
        .radius(4.0)
        .focusable(true)
        .cursor(rune::Cursor::Pointer)
        .hover(t.wash(0.06))
        .press(t.wash(0.10))
        .focus_ring(2.0, -2.0, t.accent.alpha(0.7))
        .on_press(send(Message::ChatPreviewAgain(shared)))
        .child(
            text("The preview didn't load")
                .font(ty::CAPTION)
                .color(t.faint)
                .a11y_hidden(),
        )
}

/// What a loaded preview shows, if anything.
fn shown(t: &Theme, k: &Kit, previews: &Previews, shared: &Shared, ready: &Ready) -> Option<El> {
    match &ready.body {
        Shown::None => None,
        Shown::Image {
            thumbnail,
            size,
            natural,
        } => {
            let aspect = size.0 as f32 / size.1.max(1) as f32;
            // As large as fits, never larger than the picture itself.
            let width = THUMB_W
                .min(THUMB_H * aspect)
                .min(natural.0 as f32)
                .max(24.0);
            let label = format!("Show {} full size", name_of(shared, Some(ready)));
            Some(
                el().w_full().padding(8.0).child(
                    el().key("picture")
                        .w_full()
                        .max_w(width)
                        .aspect_ratio(aspect)
                        .radius(4.0)
                        .pixels(thumbnail)
                        .role("button")
                        .label(label)
                        .help("Show full size")
                        .focusable(true)
                        .cursor(rune::Cursor::Pointer)
                        .focus_ring(2.0, 2.0, t.accent.alpha(0.7))
                        .on_press(send(Message::ChatPreviewOpen(shared.clone()))),
                ),
            )
        }
        Shown::Text { text: source, cut } => {
            Some(text_preview(t, k, previews, shared, source, *cut))
        }
        Shown::Zip { files, count } => Some(zip_list(t, files, *count)),
    }
}

/// The start of `source` in whole lines, at most `lines` of them, and how many it has.
fn first_lines(source: &str, lines: usize) -> (&str, usize) {
    let total = source.split('\n').count();
    let end = source
        .match_indices('\n')
        .nth(lines.saturating_sub(1))
        .map_or(source.len(), |(at, _)| at);
    (&source[..end], total)
}

/// A text, code or Markdown file's start, folded after a few lines, with Show All and Copy.
fn text_preview(
    t: &Theme,
    k: &Kit,
    previews: &Previews,
    shared: &Shared,
    source: &str,
    cut: bool,
) -> El {
    let kind = shared.kind();
    let expanded = previews.expanded(&shared.token);
    let folded = if kind == Kind::Markdown {
        FOLDED_MARKDOWN
    } else {
        FOLDED
    };
    let (part, total) = first_lines(source, if expanded { UNFOLDED } else { folded });
    let content = match kind {
        Kind::Markdown => Markdown::new(part)
            .style(markdown_style(t, k))
            .selectable(true)
            .wrap_anywhere(true)
            .on_link_tx(|s: &mut App, url: &str, tx: &mut Tx| {
                // Someone else's file: web addresses only, never mail or anything local.
                let lower = url.trim_start().to_ascii_lowercase();
                if lower.starts_with("https://") || lower.starts_with("http://") {
                    super::tasks::open_link(s, url, tx);
                }
            })
            .build(k)
            .key("markdown")
            .w_full(),
        Kind::Text(lang) => code(t, k, lang, part),
        _ => code(t, k, None, part),
    };
    let foldable = total > folded;
    let rest = cut || total > UNFOLDED;
    let note = rest && (expanded || !foldable);
    let mut footer = row()
        .key("more")
        .w_full()
        .min_h(32.0)
        .pl(4.0)
        .pr(10.0)
        .pb(4.0)
        .gap(8.0)
        .center_y();
    if foldable {
        let label = if expanded {
            "Show Less".to_owned()
        } else if rest {
            "Show More".to_owned()
        } else {
            format!("Show All {total} Lines")
        };
        footer = footer.child(button(
            t,
            "fold",
            label,
            None,
            Variant::Ghost,
            Some(Message::ChatPreviewExpand(shared.token.clone())),
        ));
    }
    if note {
        // Lined up with the text above when it stands alone.
        footer = footer.child(
            text("The rest is in the file.")
                .font(ty::CAPTION)
                .color(t.faint)
                .pl(if foldable { 0.0 } else { 6.0 }),
        );
    }
    col()
        .w_full()
        .child(
            col()
                .w_full()
                .px(10.0)
                .pt(8.0)
                .pb(if foldable || note { 2.0 } else { 10.0 })
                .child(content),
        )
        .children((foldable || note).then_some(footer))
}

/// Code or plain text in the mono face, coloured as `lang` when it has one.
fn code(t: &Theme, k: &Kit, lang: Option<&str>, source: &str) -> El {
    let spans: Vec<Span> = match lang {
        Some(lang) => rune_kit::syntax::SyntaxTheme::from_kit(k).spans(
            &rune_kit::syntax::Highlighter::builtin().highlight(Some(lang), source),
            0,
        ),
        None => Vec::new(),
    };
    rich(source.to_owned(), spans)
        .key("code")
        .font(CODE)
        .color(t.text)
        .wrap()
        .wrap_anywhere()
        .w_full()
        .selectable(true)
}

/// Markdown at the chat's scale: body text, headings a step or two up, tight margins.
fn markdown_style(t: &Theme, k: &Kit) -> MarkdownStyle {
    let body = ty::BODY.lh(19.0);
    let heading = |size: f32| TextStyle::new(size, 620.0).lh(size + 7.0);
    let mut style = MarkdownStyle::from_kit(k)
        .text(t.text)
        .muted(t.muted)
        .link(t.accent)
        .body_font(body)
        .heading_font(1, heading(16.0))
        .heading_font(2, heading(14.5))
        .heading_font(3, heading(13.0))
        .heading_font(4, heading(13.0))
        .code_block_font(CODE)
        .code_block_padding(8.0, 6.0)
        .code_block_radius(4.0)
        .list(18.0, 2.0)
        .paragraph_margin(0.0, 6.0)
        .code_margin(4.0, 8.0)
        .image_margin(4.0, 4.0);
    for level in 1..=4 {
        style = style.heading_margin(level, 6.0, 4.0);
    }
    style
}

/// The files a zip holds: the first few with their sizes, and how many more.
fn zip_list(t: &Theme, files: &[(String, u64)], count: usize) -> El {
    let mut list = col().key("zip").w_full().px(10.0).py(8.0).gap(3.0);
    if count == 0 {
        return list.child(text("An empty zip").font(ty::CAPTION).color(t.faint));
    }
    for (name, size) in files {
        list = list.child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(
                    text(name.clone())
                        .font(ty::CAPTION)
                        .color(t.muted)
                        .truncate_fade()
                        .grow(1.0)
                        .shrink()
                        .min_w(0.0),
                )
                .child(text(size_text(*size)).font(CAPTION_NUMBERS).color(t.faint)),
        );
    }
    if count > files.len() {
        let more = count - files.len();
        list = list.child(
            text(format!(
                "and {more} more {}",
                if more == 1 { "file" } else { "files" }
            ))
            .font(ty::CAPTION)
            .color(t.faint),
        );
    }
    list
}

// ---- downloads ----

/// Files being saved from chat, over the message box as files on their way out are.
pub fn downloads(s: &App, t: &Theme, k: &Kit, look: Look) -> Option<El> {
    let files = s.previews.downloads();
    let words = file_lists::saving(files.map(|(_, download)| download));
    let files = s.previews.downloads();
    let rows = files.map(|(token, download)| download_row(t, token, download));
    file_lists::over_box(t, k, Files::Saving, look, words, rows.collect())
}

/// One file being saved: its name, how far it got, where it went or why it stopped.
fn download_row(t: &Theme, token: &str, download: &Download) -> El {
    let total = size_text(download.total);
    let (detail, ink, level) = match &download.state {
        Saving::Opening => ("Opening the link".to_owned(), t.faint, None),
        Saving::Choosing(_) => (format!("{total} · choose where to save it"), t.faint, None),
        Saving::Running(_) => (
            format!("{} of {total}", size_text(download.got)),
            t.muted,
            Some(download.got as f32 / download.total.max(1) as f32),
        ),
        Saving::Done => (format!("{total} · saved"), t.muted, None),
        Saving::Failed(why) => (why.clone(), t.fair, None),
    };
    let mut actions = row().key("actions").gap(2.0);
    if matches!(download.state, Saving::Done) {
        actions = actions.child(icon_button(
            t,
            "reveal",
            &icons::FOLDER_OPEN,
            "Show in its folder",
            Variant::Ghost,
            Some(Message::ChatDownloadReveal(token.to_owned())),
        ));
    }
    // The link opens anew, and the save dialog with it. None once the file is gone.
    if let (Saving::Failed(_), Some(shared)) = (&download.state, &download.shared) {
        actions = actions.child(icon_button(
            t,
            "retry",
            &icons::ROTATE_CW,
            "Try again",
            Variant::Ghost,
            Some(Message::ChatDownload(shared.clone())),
        ));
    }
    actions = actions.child(icon_button(
        t,
        "stop",
        &icons::X,
        if download.state.busy() {
            "Stop downloading"
        } else {
            "Remove"
        },
        Variant::Ghost,
        Some(Message::ChatDownloadStop(token.to_owned())),
    ));
    row()
        .key(format!("chat-download-{token}"))
        .role("listitem")
        .label(download.name.clone())
        .w_full()
        .py(4.0)
        .gap(8.0)
        .center_y()
        .child(icon(&icons::DOWNLOAD, 16.0).color(t.muted).a11y_hidden())
        .child(
            col()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .gap(2.0)
                .child(file_name(t, &download.name))
                .child(
                    text(detail)
                        .font(CAPTION_NUMBERS)
                        .color(ink)
                        .w_full()
                        .wrap(),
                )
                .children(level.map(|level| meter(t, "progress", level, t.accent))),
        )
        .child(actions)
}

// ---- the full-size picture ----

/// The picture a card opened, full size over the window with its zoom bar: the thumbnail
/// until the picture itself has loaded. Escape, the close button or a press beside it closes.
pub fn viewer(s: &App, t: &Theme, k: &Kit, reduced: bool) -> Option<El> {
    let viewer = s.previews.viewer.as_ref()?;
    let window = [s.window_size.0, s.window_size.1];
    let natural = [viewer.natural.0 as f32, viewer.natural.1 as f32];
    let picture = el().key("chat-viewer-picture").pixels(&viewer.pixels);
    let saving = (s.previews.download_of(&viewer.shared.token))
        .is_some_and(|download| download.state.busy());
    // Beside the zoom bar and part of the preview, which takes every press and key while open.
    let download = row()
        .padding(2.0)
        .radius(k.radius.lg)
        .fill(k.c.layer_01)
        .child(icon_button(
            t,
            "chat-viewer-download",
            &icons::DOWNLOAD,
            if saving { "Downloading" } else { "Download" },
            Variant::Ghost,
            (!saving).then(|| Message::ChatDownload(viewer.shared.clone())),
        ));
    let preview = rune_kit::Preview::new(|s: &mut App| &mut s.previews.zoom, natural, picture)
        .icons(&icons::MINUS, &icons::PLUS)
        .trailing(download)
        .on_close(|s: &mut App, tx: &mut Tx| dispatch(s, tx, Message::ChatPreviewClose))
        .build(&s.previews.zoom, k, window, reduced);
    let mut caption = row()
        .key("chat-viewer-caption")
        .pin(Some(0.0), Some(0.0), Some(0.0), None)
        .h(44.0)
        .px(16.0)
        .gap(8.0)
        .center()
        .child(
            text(viewer.name.clone())
                .font(ty::SMALL_STRONG)
                .color(t.text)
                .truncate_fade()
                .shrink()
                .min_w(0.0),
        );
    if let Some(problem) = &viewer.problem {
        caption = caption.child(
            text(format!("A smaller copy: {problem}"))
                .font(ty::CAPTION)
                .color(t.fair),
        );
    }
    Some(
        el().key("chat-viewer")
            .absolute(0.0, 0.0)
            .w_full()
            .h_full()
            .fill(t.canvas.alpha(0.96))
            .child(caption)
            .child(preview),
    )
}
