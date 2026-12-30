//! Your own shares while they run: what each says, its menu, who watches, and who asks to.

use rune::{Align, Color, El, Side, Transition, Tx, col, el, icon, row, text};
use rune_kit::{Kit, Menu, MenuItem, Placement};

use super::super::dispatch::dispatch;
use super::super::home::{VOICE_BUTTON, with_key};
use super::super::icons;
use super::super::state::ShareMenu;
use super::super::theme::{Theme, radius, size, ty};
use super::super::widgets::{
    Variant, button, icon_button, icon_button_with, lit_dot, muted, pulse,
};
use super::controls::text_width;
use super::overlays::fullscreen;
use super::quick_share::{SHARE_OPTIONS, who_watches};
use crate::app::LiveAgain;
use crate::app::drawing::Msg;
use crate::extras::Extra;
use crate::streaming::publishing::{self, Access, ShareSource, SourceGroup, SourceKind, Status};
use crate::{App, Message};

/// Your own shares, on the stage where the streams are: that you are live, and who watches.
/// The controls for them stay beside the voice buttons.
pub(super) fn own_live(s: &App, t: &Theme) -> Option<El> {
    let shares = &s.server().streaming.sharing.shares;
    let live = shares.iter().any(|share| share.live);
    let note = match shares.as_slice() {
        [] => return None,
        [share] => watching_words(share).to_lowercase(),
        // What runs, as "screen and camera".
        several => {
            let kinds: Vec<&str> = several.iter().map(|share| share_kind(share)).collect();
            let (last, rest) = kinds.split_last().expect("several");
            format!("{} and {last}", rest.join(", "))
        }
    };
    let words = if live { "You're live" } else { "Going live" };
    let line = row()
        .key("own-live")
        .gap(6.0)
        .center_y()
        // Where the line gets too long, who watches gives way first, then the channel's name.
        .shrink_by(1000.0)
        .min_w(text_width(words, 13.0) + 14.0)
        .child(if live { lit_dot(t.live) } else { pulse(t.live) })
        .child(text(words).font(ty::BODY_STRONG).color(t.text))
        .children(live.then(|| {
            text(format!("· {note}"))
                .font(ty::SMALL)
                .color(t.muted)
                .truncate_fade()
        }));
    let help: Vec<String> = shares.iter().map(share_summary_text).collect();
    Some(line.help(help.join("\n")))
}

/// How many watch a share, in a few words.
pub(super) fn watching_words(share: &Status) -> String {
    match share.viewers.len() {
        0 => "No one watching yet".to_owned(),
        count => format!("{count} of {} watching", publishing::MAX_VIEWERS),
    }
}

/// What a share shows, in two words: its picture's and its dialog's title.
pub(super) fn share_title(share: &Status) -> &'static str {
    match share.kind.as_ref().map(SourceGroup::of) {
        Some(SourceGroup::Camera) => "Your camera",
        Some(SourceGroup::Window) => "Your window",
        _ => "Your screen",
    }
}

/// A share in a sentence about it: a window by its name, shortened, and anything else by what
/// it is.
pub fn share_in_words(share: &Status) -> String {
    const LONGEST: usize = 40;
    let name = share.source.trim();
    if share.kind.as_ref().map(SourceGroup::of) != Some(SourceGroup::Window) || name.is_empty() {
        return format!("your {}", share_kind(share));
    }
    if name.chars().count() <= LONGEST {
        return name.to_owned();
    }
    let short: String = name.chars().take(LONGEST).collect();
    format!("{}…", short.trim_end())
}

/// What a share shows, in one word.
fn share_kind(share: &Status) -> &'static str {
    match share.kind.as_ref().map(SourceGroup::of) {
        Some(SourceGroup::Camera) => "camera",
        Some(SourceGroup::Window) => "window",
        _ => "screen",
    }
}

/// Your own share in a few words: how many watch it and who may. Until it is live, what it is
/// waiting for. The encoder and capture details are in the live bar's tooltip.
pub(super) fn share_summary_text(status: &Status) -> String {
    let now = if !status.live && !status.detail.is_empty() {
        status.detail.clone()
    } else {
        format!("{} · {}", watching_words(status), status.access.label())
    };
    if status.source.is_empty() {
        now
    } else {
        format!("{} · {now}", status.source)
    }
}

/// Your shares while they run, for the voice panel. The bar stands where Share stood, as large and
/// in the same box, only lit in `live`: going live moves nothing, and what is live stands apart
/// from the log over it and the voice buttons under it. Its first line says Live, with the + that
/// shares another beside it. The only share has its controls at the end of that line; several have
/// a line each under it, by name, with the controls in the same columns. Whether viewers can draw
/// goes for all of them, so that is on the first line either way.
pub fn live_bar(s: &App, t: &Theme, k: &Kit) -> El {
    let shares = &s.server().streaming.sharing.shares;
    let live = shares.iter().any(|share| share.live);
    let mark = |live: bool| if live { lit_dot(t.live) } else { pulse(t.live) };
    let word = text(if live { "Live" } else { "Starting" })
        .font(ty::BODY_STRONG)
        .color(t.text);
    let first = row().w_full().h(VOICE_BUTTON).px(LIVE_INSET).center_y();
    let bar = col()
        .key("live-bar")
        .w_full()
        .radius(radius::CONTROL)
        .fill(t.live.alpha(0.10));
    let wide = control_width(s);
    let draws = shares.iter().any(|share| share.live && drawn_on(s, share));
    let pencil = draws.then(|| drawing_toggle(s, t).w(wide));
    if let [share] = shares.as_slice() {
        let name = live_words(Some(mark(live)), word.a11y_hidden());
        let line = first
            .child(share_name_button(s, t, k, share, name))
            .children(share_another(s, t, k, wide))
            .child(el().grow(1.0))
            .children(pencil)
            .child(share_controls(t, share, false, wide));
        return bar.child(share_lines(s, t, share, line));
    }
    let mut bar = bar.pb(LIVE_INSET).child(
        first
            .child(live_words(Some(mark(live)), word))
            .children(share_another(s, t, k, wide))
            .child(el().grow(1.0))
            .children(pencil),
    );
    for share in shares {
        let name = text(line_name(share, shares))
            .font(ty::BODY)
            .color(if share.live { t.text } else { t.muted })
            .grow(1.0)
            .min_w(0.0)
            .truncate_fade()
            .a11y_hidden();
        // The first line's dot goes for all of them, except one that is still on its way.
        let mark = (live && !share.live).then(|| mark(false));
        let name = live_words(mark, name).w_full().min_w(0.0);
        let line = row()
            .w_full()
            .px(LIVE_INSET)
            .center_y()
            .child(share_name_button(s, t, k, share, name).grow(1.0).min_w(0.0))
            .child(share_controls(t, share, true, wide));
        bar = bar.child(share_lines(s, t, share, line));
    }
    bar
}

/// What the live bar keeps clear around whatever is pressed in it.
const LIVE_INSET: f32 = (VOICE_BUTTON - size::CONTROL) / 2.0;

/// How a line of the live bar starts: a mark, if it has one, as far from the bar's edge as from the
/// words, which stand under the channels' names.
fn live_words(mark: Option<El>, words: El) -> El {
    row()
        .h(size::CONTROL)
        .pr(6.0)
        .gap(size::LEAD_GAP)
        .center_y()
        .child(
            row()
                .w(size::LEAD - LIVE_INSET)
                .justify_end()
                .children(mark),
        )
        .child(words)
}

/// A share's own line, and under it who asks to watch.
fn share_lines(s: &App, t: &Theme, status: &Status, line: El) -> El {
    let mut lines = col()
        .key(format!("sharing-status-{}", status.key))
        .w_full()
        .transition(Transition::opacity())
        .child(line);
    // One at a time, so that however many ask, the voice buttons stay in the window. The share
    // dialog lists them all.
    if let Some((id, name)) = status.requests.first() {
        let more = more_asking(status.requests.len() - 1);
        lines = lines.child(
            request_row(s, t, status, *id, name)
                .children(more.map(|more| muted(t, more).key("more-asking")))
                .pl(size::LEAD + size::LEAD_GAP)
                .pr(size::LEAD_GAP)
                .pt(2.0)
                .pb(size::LEAD_GAP),
        );
    }
    lines
}

/// How many ask to watch besides the one named: "2 more are asking".
pub fn more_asking(more: usize) -> Option<String> {
    match more {
        0 => None,
        1 => Some("1 more is asking".to_owned()),
        more => Some(format!("{more} more are asking")),
    }
}

/// In Share's place while something a lost connection ended may still go live again by itself: what
/// that waits for, and Stop, which calls it off. As tall as Share, also with its words on two lines.
pub fn live_again(s: &App, t: &Theme) -> Option<El> {
    let id = s.active?;
    let waiting = s.server().live_again()?;
    // Only a channel's name can be too long for the two lines.
    let may_be_cut = matches!(waiting, LiveAgain::Channel(Some(_)));
    let words = match waiting {
        LiveAgain::Connected => "Live again when connected".into(),
        LiveAgain::Window => "Live again when the window is back".into(),
        LiveAgain::Channel(Some(name)) => format!("Live again when you're back in {name}"),
        LiveAgain::Channel(None) => "Live again when you're back in its channel".into(),
    };
    let line = text(words.clone())
        .font(ty::CAPTION)
        .color(t.text)
        .grow(1.0)
        .min_w(0.0)
        .wrap()
        .max_lines(2);
    let bar = row()
        .key("live-again")
        .w_full()
        .h(VOICE_BUTTON)
        .pl(8.0)
        .pr(LIVE_INSET)
        .center_y()
        .radius(radius::CONTROL)
        .fill(t.wash(0.07))
        .child(if may_be_cut { line.help(words) } else { line })
        .child(icon_button_with(
            t,
            "stop-live-again",
            icon(&icons::STOP, 16.0).color(t.muted).a11y_hidden(),
            "Don't go live again",
            Variant::Leave,
            Some(Message::StayOffAir(id)),
        ));
    Some(bar)
}

/// How wide each button for your shares is. With the pencil, which viewers' drawing adds, they
/// move together where the sidebar is as narrow as usual. They do so whatever runs, and before the
/// pencil and the + are there, so that none of them moves when those come.
fn control_width(s: &App) -> f32 {
    if !s.extra_on(Extra::Drawing) {
        return size::ICON_BUTTON;
    }
    let live = size::LEAD + size::LEAD_GAP + text_width("Live", 13.0) + 6.0;
    let room = s.side_width() - 2.0 * size::EDGE - live - LIVE_INSET;
    (room / 5.0).floor().clamp(24.0, size::ICON_BUTTON)
}

/// What you use on a share while it runs, each one press and this `wide`: whether you see it
/// yourself, whether its sound goes along, and Stop at the edge. The dot is the only strong red at
/// rest: Stop turns red under the pointer, as Disconnect does. Among several shares, a camera
/// without sound keeps the speaker's place empty, so they line up.
fn share_controls(t: &Theme, status: &Status, several: bool, wide: f32) -> El {
    let stop = icon(&icons::STOP, 16.0).color(t.muted).a11y_hidden();
    let sound = sound_toggle(t, status, Variant::Lit).or_else(|| several.then(el));
    let stop = icon_button_with(
        t,
        "stop-sharing",
        stop,
        "Stop sharing this",
        Variant::Leave,
        Some(Message::StopSharing(Some(status.key))),
    );
    row()
        .center_y()
        .child(preview_toggle(t, status).w(wide))
        .children(sound.map(|sound| sound.w(wide)))
        .child(stop.w(wide))
}

/// What a share's line calls it when several run: what it sends, in one word unless two would read
/// the same.
fn line_name(status: &Status, shares: &[Status]) -> String {
    let word = |share: &Status| {
        share
            .kind
            .as_ref()
            .map_or(SourceGroup::Screen, SourceGroup::of)
            .label()
    };
    let same = shares
        .iter()
        .filter(|share| word(share) == word(status))
        .count();
    if same > 1 {
        let name = share_name(status);
        // Beside "Screen 2", where the whole of it doesn't fit.
        match name.as_str() {
            "Main screen" => "Main".to_owned(),
            _ => name,
        }
    } else {
        word(status).to_owned()
    }
}

/// The start of a share's line, which opens who watches and the way to the share options. The
/// tooltip has the source's full name and who watches.
fn share_name_button(s: &App, t: &Theme, k: &Kit, status: &Status, name: El) -> El {
    let of = ShareMenu::Share(status.key);
    let mut help = vec![share_name(status)];
    if status.live {
        help.push(viewers_text(status));
    }
    if !status.detail.is_empty() {
        help.push(status.detail.clone());
    }
    let open = s.ui.share_menu == Some(of);
    let button = name
        .key("share-name")
        .role("button")
        .label(format!(
            "{}, {}: who watches, and the share options",
            share_title(status),
            share_viewers_text(status)
        ))
        .help(help.join("\n"))
        .expanded(open)
        .radius(radius::ROW)
        .fill(if open {
            t.wash(0.07)
        } else {
            Color::TRANSPARENT
        })
        .hover(t.wash(0.05))
        .press(t.wash(0.09))
        .focusable(true)
        .focus_ring(2.0, 2.0, t.accent.alpha(0.7))
        .cursor(rune::Cursor::Pointer)
        .on_press(super::super::send(Message::ShareMenu(
            (!open).then_some(of),
        )));
    share_menu_trigger(s, k, of, button)
}

/// The + beside Live, as long as another share can join: what else could go live, a press away. It
/// is needed far less than what runs, so its words are in the tooltip and over its menu.
fn share_another(s: &App, t: &Theme, k: &Kit, wide: f32) -> Option<El> {
    let of = ShareMenu::Another;
    if !has_share_menu(s, of) {
        return None;
    }
    let open = s.ui.share_menu == Some(of);
    let mut button = icon_button_with(
        t,
        "share-another",
        icon(&icons::PLUS, 14.0).color(t.muted).a11y_hidden(),
        "Also share another screen, a window or your camera",
        Variant::Ghost,
        Some(Message::ShareMenu((!open).then_some(of))),
    )
    .w(wide)
    .expanded(open);
    if open {
        button = button.fill(t.wash(0.07));
    }
    Some(share_menu_trigger(s, k, of, button))
}

/// Whether the live bar of the shares on `server` is in view, and with it who asks to watch
/// them.
pub fn live_bar_showing(s: &App, server: crate::hub::SessionId) -> bool {
    s.active == Some(server) && super::super::home::stage_showing(s) && !fullscreen(s)
}

/// The key a share's menu and what it hangs from have in common.
fn share_menu_key(of: ShareMenu) -> String {
    match of {
        ShareMenu::Share(key) => format!("share-menu-{key}"),
        ShareMenu::Another => "share-menu-another".to_owned(),
    }
}

fn share_menu_trigger(s: &App, k: &Kit, of: ShareMenu, button: El) -> El {
    Menu::new(share_menu_key(of))
        .open(s.ui.share_menu == Some(of))
        .trigger(button)
        .build_trigger(k)
}

/// Whether what a menu hangs from is still there. The + comes once something is live, where the
/// longer Starting stood.
pub(super) fn has_share_menu(s: &App, of: ShareMenu) -> bool {
    let sharing = &s.server().streaming.sharing;
    match of {
        ShareMenu::Share(key) => sharing.share(key).is_some(),
        ShareMenu::Another => sharing.shares.iter().any(|share| share.live) && !sharing.full(),
    }
}

/// What can join the shares that run with one press, and what its row says: the screens, a game
/// you are playing, and the cameras. Other windows are too many for a menu, so those are chosen
/// in the share dialog.
pub fn other_sources(s: &App) -> Vec<(String, &ShareSource)> {
    let sharing = &s.server().streaming.sharing;
    let mut found: Vec<&ShareSource> = Vec::new();
    let known = sharing
        .sources
        .iter()
        .filter(|source| !matches!(source.kind, SourceKind::Window(_)));
    for source in s.ui.quick_sources.iter().chain(known) {
        if !sharing.in_use(source) && !found.iter().any(|other| other.kind == source.kind) {
            found.push(source);
        }
    }
    found.sort_by_key(|source| {
        SourceGroup::ALL
            .iter()
            .position(|group| *group == SourceGroup::of(&source.kind))
    });
    let cameras = found
        .iter()
        .filter(|source| source.kind.is_camera())
        .count();
    found
        .into_iter()
        .map(|source| {
            let name = match &source.kind {
                // The system's own picker comes up and asks which.
                SourceKind::Screen(None) => format!("{}…", source.name),
                SourceKind::Camera(_) if cameras == 1 => "Camera".to_owned(),
                SourceKind::Camera(_) => source
                    .name
                    .strip_prefix("Camera · ")
                    .unwrap_or(&source.name)
                    .to_owned(),
                _ => source.name.clone(),
            };
            (name, source)
        })
        .collect()
}

/// The menu that is open at your shares. Whichever line it belongs to, it stands on the live bar
/// and is as wide: opening one moves neither the log nor the channels, and covers none of what you
/// share.
pub fn share_menu(s: &App, t: &Theme, k: &Kit, layer: &mut Vec<El>) {
    let Some(of) = s.ui.share_menu.filter(|of| has_share_menu(s, *of)) else {
        return;
    };
    let pick = |item: MenuItem, messages: Vec<Message>| {
        item.on_select_tx(move |s: &mut App, tx: &mut Tx| {
            s.ui.share_menu = None;
            for message in &messages {
                dispatch(s, tx, message.clone());
            }
        })
    };
    let sharing = &s.server().streaming.sharing;
    // As wide as the bar it stands on, whatever width that has.
    let bar = s.side_width() - 2.0 * size::EDGE;
    let mut menu = Menu::new(share_menu_key(of))
        .open(true)
        .placement(Placement::TopStart)
        .min_width(bar)
        .max_width(bar.max(300.0))
        .on_close(|s: &mut App| s.ui.share_menu = None);
    match of {
        ShareMenu::Share(key) => {
            let Some(status) = sharing.share(key) else {
                return;
            };
            menu = menu.label("Your stream").group_label("Watching");
            if status.viewers.is_empty() {
                menu = menu.custom(viewer_row(t, None));
            }
            for viewer in &status.viewers {
                menu = menu.custom(viewer_row(t, Some(viewer)));
            }
            menu = menu.separator();
            if let Some(canvas) = status.canvas.as_ref().filter(|_| drawn_on(s, status)) {
                menu = menu.item(pick(
                    MenuItem::new("Clear Drawings")
                        .key("clear-drawings")
                        .disabled(!canvas.has_marks()),
                    vec![Message::Drawing(Msg::Clear(key))],
                ));
            }
            menu = menu.item(pick(
                MenuItem::new("Share Options…").key("manage-share"),
                vec![Message::OpenShare(Some(key))],
            ));
        }
        ShareMenu::Another => {
            let access = s.quick_access();
            menu = menu.label("Share another").group_label(match access {
                Access::Public => "Also share",
                Access::Private => "Also share, private",
            });
            let found = other_sources(s);
            let who = who_watches(access);
            if found.is_empty() {
                menu = menu.custom(
                    row().h(size::CONTROL).px(MENU_INSET).center_y().child(
                        text(if sharing.loading {
                            "Looking for screens and cameras…"
                        } else {
                            "No other screen or camera"
                        })
                        .font(ty::BODY)
                        .color(t.faint),
                    ),
                );
            }
            for (index, (name, source)) in found.into_iter().enumerate() {
                menu = menu.item(pick(
                    MenuItem::new(name)
                        .key(format!("share-other-{index}"))
                        .help(format!("Go live with {}. {who}", source.name)),
                    vec![Message::QuickShare(source.clone())],
                ));
            }
            // Where the system's picker chooses windows, the dialog lists none.
            let windows = cfg!(windows)
                || sharing
                    .sources
                    .iter()
                    .any(|source| matches!(source.kind, SourceKind::Window(_)));
            let (name, messages) = if windows {
                (
                    "A Window…",
                    vec![
                        Message::OpenShare(None),
                        Message::ShareGroup(SourceGroup::Window),
                    ],
                )
            } else {
                ("Share Options…", vec![Message::OpenShare(None)])
            };
            menu = menu.separator().item(pick(
                MenuItem::new(name)
                    .key("share-other-options")
                    .help(SHARE_OPTIONS),
                messages,
            ));
        }
    }
    menu.build_overlay(k, layer);
    if let Some(menu) = layer.pop() {
        layer.push(menu.anchored_fit("live-bar", Side::Top, Align::Start, size::GAP));
    }
}

/// How far a menu's words stand from its edge.
const MENU_INSET: f32 = 12.0;

/// One person watching your share, in its menu: a `good` dot once their picture connects, `fair`
/// until then. `None` says that nobody does.
fn viewer_row(t: &Theme, viewer: Option<&(u16, String, bool)>) -> El {
    let line = row().h(size::CONTROL).px(MENU_INSET).gap(8.0).center_y();
    let Some((id, name, ready)) = viewer else {
        return line.child(text("No one yet").font(ty::BODY).color(t.faint));
    };
    line.key(format!("viewer-{id}"))
        .child(
            el().size(6.0, 6.0)
                .radius(3.0)
                .fill(if *ready { t.good } else { t.fair })
                .a11y_hidden(),
        )
        .child(
            text(name.clone())
                .font(ty::BODY)
                .color(t.text)
                .truncate_fade()
                .min_w(0.0),
        )
        .children((!ready).then(|| text("connecting").font(ty::SMALL).color(t.faint)))
}

/// What someone in your channel watches of yours, for the mark on their row in the tree: "Watching
/// your screen and camera".
pub fn watches_you(s: &App, id: u16) -> Option<String> {
    let mut ready = false;
    let mut kinds: Vec<&str> = Vec::new();
    for share in &s.server().streaming.sharing.shares {
        if let Some((_, _, connected)) = share.viewers.iter().find(|viewer| viewer.0 == id) {
            ready |= connected;
            if !kinds.contains(&share_kind(share)) {
                kinds.push(share_kind(share));
            }
        }
    }
    let (last, rest) = kinds.split_last()?;
    let what = if rest.is_empty() {
        (*last).to_owned()
    } else {
        format!("{} and {last}", rest.join(", "))
    };
    Some(if ready {
        format!("Watching your {what}")
    } else {
        format!("Connecting to your {what}")
    })
}

/// What a share sends, by name: the source as the system names it, or its kind.
pub fn share_name(status: &Status) -> String {
    if status.source.is_empty() {
        share_title(status).to_owned()
    } else {
        status.source.clone()
    }
}

/// Who watches, by name while that fits: "Mara watching", "Mara and Ines watching", "3
/// watching".
fn viewers_text(status: &Status) -> String {
    let names: Vec<&str> = status
        .viewers
        .iter()
        .map(|(_, name, _)| name.as_str())
        .collect();
    match names.as_slice() {
        [] => "No one watching yet".to_owned(),
        [one] => format!("{one} watching"),
        [one, two] => format!("{one} and {two} watching"),
        more => format!("{} watching", more.len()),
    }
}

/// Who watches. Private shares say so, since then people have to ask.
pub(super) fn share_viewers_text(status: &Status) -> String {
    let watching = viewers_text(status);
    match status.access {
        Access::Private => format!("{watching} · Private"),
        Access::Public => watching,
    }
}

/// Whether you see the share's own picture on the stage. The eye stays an eye and lights while
/// you do, so an off toggle doesn't read as a warning. Only you see it.
fn preview_toggle(t: &Theme, status: &Status) -> El {
    let on = status.preview;
    icon_button(
        t,
        "share-preview-toggle",
        &icons::EYE,
        if on {
            "Your preview is on the stage. Hide it"
        } else {
            "See what you share on the stage. Only you see it"
        },
        if on { Variant::Lit } else { Variant::Ghost },
        Some(Message::PreviewShare(Some(status.key), !on)),
    )
}

/// Whether viewers draw on this share at all: you have that on, and it is no camera's.
fn drawn_on(s: &App, status: &Status) -> bool {
    s.extra_on(Extra::Drawing) && status.canvas.is_some()
}

/// Whether viewers can draw on what you share, which goes for all of it, lit while they can. The
/// pencil stays a pencil, as the eye beside it stays an eye.
fn drawing_toggle(s: &App, t: &Theme) -> El {
    let on = s.drawing.open;
    let help = if on {
        "Viewers can draw on what you share. Turn it off"
    } else {
        "Viewers can't draw on what you share. Let them"
    };
    icon_button(
        t,
        "share-draw-toggle",
        &icons::PENCIL,
        with_key(help.to_owned(), &s.keybinds.toggle_drawing),
        if on { Variant::Lit } else { Variant::Ghost },
        Some(Message::Drawing(Msg::Let(!on))),
    )
}

/// Whether your share sends your PC's sound, lit while it does and crossed out while it doesn't,
/// as on the Share button before; a press turns it on or off without stopping the share. Until it
/// is known whether the sound can be recorded, it is neither. Crossed out in `fair` it should go
/// out and can't. A camera rarely sends any, so its
/// toggle shows once it does. `lit` is how it looks while on: on the live bar its ink says so, on
/// a stream's bar its box.
pub(super) fn sound_toggle(t: &Theme, status: &Status, lit: Variant) -> Option<El> {
    let asked = status.asks_sound();
    if status.kind.as_ref().is_some_and(SourceKind::is_camera) && !asked {
        return None;
    }
    let help = if status.sound_lost {
        "Your PC's sound can't be recorded right now. It follows as soon as it can. Stop sharing it"
    } else if status.sound_starting {
        "Your PC's sound is about to go out. Stop sharing it"
    } else if !asked {
        "Your PC's sound isn't shared. Share it"
    } else if status.audio_level > 0.01 {
        "Your PC's sound is shared. Stop sharing it"
    } else {
        "Your PC's sound is shared, and nothing is playing right now. Stop sharing it"
    };
    let variant = if status.system_audio {
        lit
    } else {
        Variant::Ghost
    };
    let press = Some(Message::ShareSystemAudio(status.key, !asked));
    let key = "share-audio-toggle";
    if status.sound_lost {
        // On, but not going out: in the colour of what is wrong, unlike sound you left out.
        let glyph = icon(&icons::VOLUME_OFF, 16.0).color(t.fair).a11y_hidden();
        return Some(icon_button_with(t, key, glyph, help, variant, press));
    }
    let glyph = if asked {
        &icons::VOLUME_2
    } else {
        &icons::VOLUME_OFF
    };
    Some(icon_button(t, key, glyph, help, variant, press))
}

/// What stands for Allow once nobody else fits: "4 of 4 are watching".
pub fn full_words(status: &Status) -> Option<String> {
    const MOST: usize = publishing::MAX_VIEWERS;
    (status.viewers.len() >= MOST).then(|| format!("{MOST} of {MOST} are watching"))
}

/// The buttons that answer someone who asks to watch a share of yours on `server`. Once nobody
/// else fits, only Deny.
pub fn request_answers(
    t: &Theme,
    server: crate::hub::SessionId,
    status: &Status,
    viewer: u16,
) -> El {
    let answer = |key, label, variant, allow| {
        let message = Message::DecideViewer(server, status.key, viewer, allow);
        button(t, key, label, None, variant, Some(message))
    };
    let full = full_words(status).is_some();
    let deny = answer("deny", "Deny", Variant::Secondary, false);
    // The first only holds for a minute, and one for want of room doesn't count.
    let last = !full && status.denied.contains(&viewer);
    row()
        .gap(size::GAP)
        .children((!full).then(|| answer("allow", "Allow", Variant::Primary, true)))
        .child(if last {
            deny.help("They can't ask again during this share")
        } else {
            deny
        })
}

/// A request to watch on one line, for the wide share dialog.
pub(super) fn request_inline(s: &App, t: &Theme, status: &Status, id: u16, name: &str) -> El {
    row()
        .key(format!("request-{id}"))
        .w_full()
        .gap(8.0)
        .center_y()
        .transition(Transition::opacity().combined(Transition::scale(0.98)))
        .child(pulse(t.fair))
        .child(
            text(format!("{name} wants to watch"))
                .font(ty::BODY)
                .color(t.text)
                .grow(1.0)
                .min_w(0.0)
                .truncate_fade(),
        )
        .children(full_words(status).map(|words| muted(t, words)))
        .child(request_answers(t, s.server().id, status, id))
}

/// The same in the live bar, which is too narrow for one line.
fn request_row(s: &App, t: &Theme, status: &Status, id: u16, name: &str) -> El {
    col()
        .key(format!("request-{id}"))
        .w_full()
        .gap(6.0)
        .transition(Transition::opacity().combined(Transition::scale(0.98)))
        .child(
            text(format!("{name} wants to watch"))
                .font(ty::BODY_STRONG)
                .color(t.text)
                .truncate_fade(),
        )
        .children(full_words(status).map(|words| muted(t, words).mt(-4.0)))
        .child(request_answers(t, s.server().id, status, id).self_end())
}
