//! Settings > Extras: a switch for each part of Flexspeak not everyone wants
//! (`crate::extras`), and the way to those that are on; and the servers with the large chat.

use rune::{El, Icon, col, el, icon, row, text};
use rune_kit::Kit;

use super::super::theme::{Theme, radius, size, ty};
use super::super::widgets::{Variant, button, error_text, faint, group_note};
use super::super::{icons, rail};
use super::{Row, Section, item, servers_page, switch_to};
use crate::extras::Extra;
use crate::{App, Message};

/// What the page and the sidebar call them.
fn title(extra: Extra) -> &'static str {
    match extra {
        Extra::Whisper => "Whisper",
        Extra::Friends => "Friends and blocked people",
        Extra::Drawing => "Drawing on streams",
        Extra::Monster => "Monster",
        Extra::Lyl => "LiveYourLife",
    }
}

fn detail(extra: Extra) -> &'static str {
    match extra {
        Extra::Whisper => "Talk to chosen people and channels only.",
        Extra::Friends => "Green and red names, with sounds of their own.",
        Extra::Drawing => "Point, draw and write on a shared screen. Both of you need it on.",
        Extra::Monster => "The cans you drink: your caffeine, and a card for each.",
        Extra::Lyl => "Ranks beside names, highest on top, and the channels in order.",
    }
}

/// What finds it by search, on or off.
fn terms(extra: Extra) -> &'static str {
    match extra {
        Extra::Whisper => {
            "whisper lists whisperlist push to whisper private talk reply back import teamspeak ts3"
        }
        Extra::Friends => {
            "friends friend blocked block foe contacts mark mute colour color green red name import teamspeak ts3"
        }
        Extra::Drawing => {
            "draw drawing on screen share annotate annotation mark pointer pen pencil eraser text \
             write telestrator whiteboard viewers"
        }
        Extra::Monster => {
            "monster cans can energy drink caffeine collection cards tracker tracking leaderboard"
        }
        Extra::Lyl => {
            "liveyourlife lyl ts.lyl.gg altis life ranks roles icons channels sorted order"
        }
    }
}

/// What its button says while it is on: its settings, or its page.
fn leads_to(extra: Extra) -> Option<&'static str> {
    match extra {
        Extra::Whisper | Extra::Friends => Some("Settings"),
        Extra::Monster => Some("Open"),
        Extra::Drawing | Extra::Lyl => None,
    }
}

fn mark(t: &Theme, glyph: &'static Icon) -> El {
    el().size(28.0, 28.0)
        .radius(radius::CONTROL)
        .center()
        .fill(t.wash(0.06))
        .child(icon(glyph, 15.0).color(t.muted).a11y_hidden())
        .a11y_hidden()
}

fn extra_row(t: &Theme, k: &Kit, extra: Extra, on: bool, mark: El) -> Row {
    let (name, key) = (title(extra), format!("extra-{extra:?}").to_lowercase());
    let open = leads_to(extra).filter(|_| on).map(|says| {
        button(
            t,
            &format!("{key}-open"),
            says,
            None,
            Variant::Secondary,
            Some(Message::ExtraOpen(extra)),
        )
        .label(format!("{name}: {says}"))
    });
    let flip = switch_to(&key, name, on, true, k, Message::Extra(extra, !on));
    item(
        name,
        terms(extra),
        line(t, mark, name, Some(detail(extra).to_owned()), open, flip),
    )
}

/// A row: its mark, what it is, and its switch, after the button to it where there is one.
fn line(t: &Theme, mark: El, name: &str, detail: Option<String>, open: Option<El>, flip: El) -> El {
    row()
        .w_full()
        .min_h(if detail.is_some() { 56.0 } else { 44.0 })
        .px(size::CARD_PAD)
        .py(8.0)
        .gap(12.0)
        .center_y()
        .child(mark)
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(
                    text(name.to_owned())
                        .font(ty::BODY)
                        .color(t.text)
                        .wrap()
                        .wrap_anywhere(),
                )
                .children(detail.map(|detail| faint(t, detail))),
        )
        .children(open)
        .child(flip)
}

/// Whether others see any of it. It is the account's, so without one there is nobody to share
/// with. It stays after the page is switched off: what is in the account can still be seen.
fn sharing(s: &App, t: &Theme, k: &Kit) -> Option<Row> {
    if s.monster.session.is_none() || (!s.monster_on() && s.extras.monster.is_none()) {
        return None;
    }
    let name = "Share what you track";
    let detail = "Others can open your board and see your caffeine beside your name.";
    let shared = !s.monster.hidden;
    let flip = Message::MonsterHidden(shared);
    let flip = switch_to("extras-share", name, shared, true, k, flip);
    let share = line(
        t,
        mark(t, &icons::EYE),
        name,
        Some(detail.to_owned()),
        None,
        flip,
    );
    // The switch goes back when the server didn't take it, and this is why.
    let problem = s.monster.hiding_problem.as_ref().map(|problem| {
        let problem = error_text(t, problem.clone()).key("extras-share-problem");
        el().w_full().px(size::CARD_PAD).pb(10.0).child(problem)
    });
    Some(item(
        name,
        "share hide me show visible private others leaderboard board caffeine beside name privacy",
        col().w_full().child(share).children(problem),
    ))
}

/// Whether the cards you open are told in your channel, which only happens with an identity
/// linked.
fn tell_channel(s: &App, t: &Theme, k: &Kit) -> Option<Row> {
    if s.monster.session.is_none() || !s.monster_on() {
        return None;
    }
    let name = "Tell my channel about new cards";
    let linked = (s.monster.me.as_ref()).is_some_and(|me| !me.identities.is_empty());
    let detail = if linked {
        "Writes each card you open in your channel's chat."
    } else {
        "Works once you link an identity under Profile."
    };
    let on = s.announce_cards;
    let flip = Message::AnnounceCards(!on);
    let flip = switch_to("extras-announce", name, on, true, k, flip);
    Some(item(
        name,
        "announce tell channel chat message new card cards opened monster",
        line(
            t,
            mark(t, &icons::MESSAGE),
            name,
            Some(detail.to_owned()),
            None,
            flip,
        ),
    ))
}

/// The saved servers, each with its switch for the large chat (`crate::large_chat`). It has a
/// section of its own: every other extra is on or off once, for the whole app.
fn large_chat(s: &App, t: &Theme, k: &Kit) -> Section {
    let servers = s.servers.iter().enumerate();
    let mut rows: Vec<Row> = servers
        .map(|(index, server)| {
            let (name, on) = (server.title(), server.large_chat);
            let picture = rail::face(s, name, &server.address, 28.0, ty::CAPTION)
                .radius(radius::CONTROL)
                .a11y_hidden();
            let flip = switch_to(
                &format!("large-chat-{index}"),
                &format!("Large chat on {name}"),
                on,
                true,
                k,
                Message::LargeChat(server.address.clone(), !on),
            );
            Row {
                // Two servers can call themselves the same.
                id: Some(server.address.clone()),
                ..item(
                    name,
                    format!("{} {}", server.own_name, server.address),
                    line(t, picture, name, server.subtitle(), None, flip),
                )
            }
        })
        .collect();
    if rows.is_empty() {
        rows.push(item(
            "",
            "",
            line(
                t,
                mark(t, &icons::SERVER),
                "No saved servers yet",
                None,
                None,
                servers_page::add_button(t, "add-server-extras"),
            ),
        ));
    }
    Section::boxed(
        "large-chat",
        "Large Chat",
        "big wide full text messages no streams screen share teamspeak layout channel list tree \
         sidebar left side width resize drag",
        rows,
    )
    .note(group_note(
        t,
        "For servers where nobody shares a screen: the chat fills the window beside the channels, \
         and you can drag the line between the two.",
    ))
}

pub(super) fn sections(s: &App, t: &Theme, k: &Kit) -> Vec<Section> {
    let extra = |extra, glyph| extra_row(t, k, extra, s.extra_on(extra), mark(t, glyph));
    let voice = Section::boxed(
        "extras",
        "Extras",
        "optional features parts turn off hide disable enable",
        vec![
            extra(Extra::Whisper, &icons::EAR),
            extra(Extra::Friends, &icons::USERS),
            extra(Extra::Drawing, &icons::PENCIL),
        ],
    )
    .untitled();
    let mut tracked = vec![extra(Extra::Monster, &icons::CAN)];
    tracked.extend(sharing(s, t, k));
    tracked.extend(tell_channel(s, t, k));
    let mut sections = vec![
        voice,
        large_chat(s, t, k),
        Section::boxed("trackers", "Trackers", "track tracker tracking", tracked),
    ];
    if s.lyl_known() {
        let picture = rail::face(s, "LiveYourLife", "ts.lyl.gg", 28.0, ty::CAPTION)
            .radius(radius::CONTROL)
            .a11y_hidden();
        let row = extra_row(t, k, Extra::Lyl, s.extra_on(Extra::Lyl), picture);
        sections.push(Section::boxed(
            "extras-servers",
            "Servers",
            "community",
            vec![row],
        ));
    }
    let last = sections.pop().expect("there are always some");
    sections.push(last.note(group_note(
        t,
        "An extra that is off shows nowhere. What you saved in it is kept.",
    )));
    sections
}
