//! Notices: cards stacked in the window's top corner, one per problem, all the same shape as
//! the update card: a glyph in the tint of what it is about, a title, a sentence or two, a close
//! button, and at most one thing to do about it. That is a quiet button: only a card that asks
//! you something has a Primary one. They never cover the window or take the keyboard. A poke is
//! a card too, with what they said and a field to answer in. A problem that is a
//! state (a missing device, a shortcut another app holds) closes itself once it recovers, a
//! one-off failure fades after a few seconds, and any card can be closed. Only someone who asks
//! to watch your share, or poked you, stays until you answer.

use rune::{Color, El, Icon, col, el, icon, row, text};
use rune_kit::Kit;

use super::theme::{Theme, radius, shadow, size, ty};
use super::widgets::{Variant, button, icon_button, pulse};
use super::{icons, streams};
use crate::alerts::{Incident, Severity, Source};
use crate::identity_app::{Card, Msg};
use crate::pokes::Poke;
use crate::shortcuts::Binding;
use crate::{App, Message, ServerSession, SettingsPage, ShareEnd, Tab};

pub const WIDTH: f32 = 340.0;
/// Cards past this many wait behind a count, so the stack can't fill the window.
const SHOWN: usize = 3;
/// Of what one person said in several pokes, the last few show; the chat has them all.
const SAID: usize = 3;
/// Longer details are cut here; the rest is in the log or the settings it points to.
const LIMIT: usize = 200;

/// Where the notices go while Settings is open. Settings hands them over ([`El::portal`]), so
/// they lie on top of it and still take presses.
pub const OVER_SETTINGS: &str = "notices-over-settings";

/// The layer over Settings that holds them.
pub fn over_settings() -> El {
    el().key(OVER_SETTINGS)
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .overlay_target(OVER_SETTINGS)
}

/// Every notice, newest problems last, pinned under the title bar, and under the strip about the
/// connection while there is one. While Settings is open it sits in the bottom corner instead,
/// clear of Settings' own header, and beside the close button of what you share where the window
/// hasn't room for both.
pub fn stack(s: &App, t: &Theme, k: &Kit) -> Option<El> {
    let request = watch_request(s, t);
    let pokes = poked(s, t, k);
    let update = super::updates::notice(s, t, k);
    let message = super::chat::toast(s, t);
    let microphone = microphone_on(s, t).or_else(|| muted_talk(s, t));
    let caffeine = caffeine_low(s, t);
    // One question at a time: two cards would hide what a small window has beside them. First
    // the one about the server in front of you.
    let known = recognition(s, t);
    let data = data_notice(s, t).filter(|_| known.is_none());
    let sync = sync_choice(s, t).filter(|_| known.is_none() && data.is_none());
    let ended: Vec<El> = (s.sessions.iter())
        .filter_map(|session| ended_shares(s, t, session))
        .collect();
    let mut visible = s.alerts.visible();
    visible.retain(|incident| !said_on_the_page(s, incident.source));
    if request.is_none()
        && pokes.is_empty()
        && update.is_none()
        && message.is_none()
        && microphone.is_none()
        && caffeine.is_none()
        && known.is_none()
        && data.is_none()
        && sync.is_none()
        && ended.is_empty()
        && visible.is_empty()
    {
        return None;
    }
    let hidden = visible.len().saturating_sub(SHOWN);
    let mut stack = col()
        .key("notices")
        .w(WIDTH)
        .gap(8.0)
        // Somebody waits for an answer, and not for long.
        .children(request)
        .children(pokes)
        .children(update)
        .children(message)
        .children(microphone)
        .children(known)
        .children(caffeine)
        .children(data)
        .children(sync)
        .children(ended)
        .children(
            visible
                .iter()
                .skip(hidden)
                .map(|incident| alert(s, t, incident)),
        );
    if hidden > 0 {
        stack = stack.child(
            text(format!(
                "{hidden} more {} behind these",
                if hidden == 1 { "problem" } else { "problems" }
            ))
            .font(ty::SMALL)
            .color(t.faint)
            .self_end()
            .mr(4.0),
        );
    }
    // Where the close button of the share dialog starts, in the window's middle.
    let close = (s.window_size.0 + super::streams::SHARE_DIALOG) / 2.0 - 48.0;
    let right = s.window_size.0 - 16.0;
    Some(if s.settings_page.is_some() {
        stack.pin(None, None, Some(16.0), Some(16.0))
    } else if s.server().streaming.share_open && right - WIDTH < close + 48.0 {
        stack.pin(None, Some(8.0), Some(s.window_size.0 - close), None)
    } else {
        let top = size::HEADER + super::home::strip_height(s) + 10.0;
        stack.pin(None, Some(top), Some(16.0), None)
    })
}

/// The card every notice is drawn on.
pub fn card(t: &Theme, key: impl Into<String>, label: impl Into<String>) -> El {
    col()
        .key(key.into())
        .role("status")
        .label(label.into())
        .live_region(rune::LiveRegion::Polite)
        .w_full()
        .padding(size::CARD_PAD)
        .gap(12.0)
        .radius(radius::CARD)
        .fill(t.raised)
        .border_gradient(1.0, t.bevel_top, t.bevel_bottom)
        .box_shadow(shadow(0.0, 12.0, 32.0, Color::BLACK.alpha(0.45)))
        .transition(rune::Transition::opacity())
}

/// A card's top: badge, title and detail, and its close button.
pub fn top(
    t: &Theme,
    glyph: &'static Icon,
    tint: Color,
    title: impl Into<String>,
    detail: impl Into<String>,
    close_key: &str,
    close: Option<Message>,
) -> El {
    heading(t, mark(glyph, tint), title, detail.into()).child(close_button(t, close_key, close))
}

/// Closes a card, in its top corner.
pub fn close_button(t: &Theme, key: &str, close: Option<Message>) -> El {
    icon_button(t, key, &icons::CLOSE, "Close", Variant::Ghost, close)
        .mt(-4.0)
        .mr(-6.0)
}

/// A card's top without a way to close it, led by `mark`, usually a glyph. A title alone stands
/// in the mark's middle.
pub fn heading(
    t: &Theme,
    mark: El,
    title: impl Into<String>,
    detail: impl Into<Option<String>>,
) -> El {
    let detail = detail.into();
    let line = row().w_full().gap(12.0);
    let mut words = col().grow(1.0).min_w(0.0).gap(3.0);
    let line = if detail.is_some() {
        words = words.pt(1.0);
        line.items_start()
    } else {
        line.center_y()
    };
    // A folder or an address can be one word that is longer than the card is wide.
    let words = words
        .child(
            text(title.into())
                .font(ty::BODY_STRONG)
                .color(t.text)
                .wrap()
                .wrap_anywhere()
                .w_full(),
        )
        .children(detail.map(|detail| {
            text(shorten(&detail))
                .font(ty::SMALL)
                .color(t.muted)
                .wrap()
                .wrap_anywhere()
                .w_full()
                .selectable(true)
        }));
    line.child(mark).child(words)
}

/// A title with the server it is about, where that needs saying.
fn on_server(s: &App, session: &ServerSession, title: String) -> String {
    match s.server_to_name(session.id) {
        Some(server) => format!("{server}: {title}"),
        None => title,
    }
}

/// Someone asks to watch a share of yours while the live bar, which has that, isn't in view: in
/// full screen, over Settings, or with another server on screen. One at a time; it goes once you
/// answer or they give up.
fn watch_request(s: &App, t: &Theme) -> Option<El> {
    let mut asking = (s.sessions.iter())
        .filter(|session| !streams::live_bar_showing(s, session.id))
        .flat_map(|session| {
            let shares = session.streaming.sharing.shares.iter();
            shares.flat_map(move |share| {
                let requests = share.requests.iter();
                requests.map(move |(viewer, name)| (session, share, *viewer, name))
            })
        });
    let (session, share, viewer, name) = asking.next()?;
    let mut notes = Vec::new();
    // Which one, where there are several to ask for.
    if session.streaming.sharing.shares.len() > 1 {
        notes.push(streams::share_name(share));
    }
    notes.extend(streams::full_words(share));
    notes.extend(streams::more_asking(asking.count()));
    let title = on_server(s, session, format!("{name} wants to watch"));
    let key = format!("notice-watch-{}-{}-{viewer}", session.id.0, share.key);
    let detail = (!notes.is_empty()).then(|| notes.join(" · "));
    Some(
        card(t, key, title.clone())
            .child(heading(t, mark(&icons::EYE, t.accent), title, detail))
            .child(streams::request_answers(t, session.id, share, viewer).self_end()),
    )
}

/// Whether the server on screen knows you. As a guest there you may be somebody it knows under
/// another identity, the one TeamSpeak uses: the card asks, brings that over and says what came
/// of it (`crate::identity_app`). In Settings and setup it waits.
fn recognition(s: &App, t: &Theme) -> Option<El> {
    if s.settings_page.is_some() || s.onboarding.is_some() {
        return None;
    }
    let session = s.active.and_then(|id| s.session(id))?;
    let id = session.id;
    let server = session.title();
    let close = |key: &str| (key.to_owned(), Some(Message::Identity(Msg::Close(id))));
    let choose = |label, variant| {
        button(
            t,
            "notice-identity-choose",
            label,
            None,
            variant,
            Some(Message::Identity(Msg::Choose(id))),
        )
    };
    let answers = |answers: Vec<El>| {
        let row = row().w_full().gap(size::GAP).flex_wrap().justify_end();
        row.children(answers)
    };
    let warned = |title: String, detail: String, offered| {
        let (key, close) = close("notice-identity-close");
        let top = top(
            t,
            &icons::KEY_ROUND,
            t.fair,
            title.clone(),
            detail,
            &key,
            close,
        );
        card(t, "notice-identity", title)
            .child(top)
            .child(answers(offered))
    };
    Some(match &session.recognition.card {
        Card::None | Card::Changing => return None,
        Card::Guest | Card::Reading => {
            let reading = session.recognition.card == Card::Reading;
            // With one of TeamSpeak's in use already, which other it is only you can say.
            let other = session.identity.is_some();
            let title = if other {
                "Known here under another identity?"
            } else {
                "Used TeamSpeak here before?"
            };
            let detail = if other {
                format!(
                    "{server} sees you as a guest with your TeamSpeak identity {}.",
                    s.identity_on(session)
                )
            } else {
                format!(
                    "{server} sees you as a guest. Your TeamSpeak identity brings back your \
                     groups and permissions."
                )
            };
            let answer = if other || s.identities.teamspeak.is_empty() {
                choose("Choose Identity…", Variant::Primary)
            } else {
                button(
                    t,
                    "notice-identity-use",
                    if reading {
                        "Reading TeamSpeak…"
                    } else {
                        "Use My Identity"
                    },
                    None,
                    Variant::Primary,
                    (!reading).then_some(Message::Identity(Msg::Use(id))),
                )
                .help("Reads it from TeamSpeak on this computer, which keeps its own")
            };
            let no = button(
                t,
                "notice-identity-no",
                "No",
                None,
                Variant::Secondary,
                (!reading).then_some(Message::Identity(Msg::NewThere(id))),
            )
            .help("Doesn't ask on this server again");
            let (key, close) = close("notice-identity-close");
            let top = top(t, &icons::KEY_ROUND, t.accent, title, detail, &key, close);
            card(t, "notice-identity", title)
                .child(top)
                .child(answers(vec![no, answer]))
        }
        Card::Failed(why) => {
            // Those that came over before can be chosen all the same.
            let others = !s.identities.kept.is_empty();
            let mut offered = Vec::new();
            offered.extend(others.then(|| choose("Choose Identity…", Variant::Secondary)));
            offered.push(button(
                t,
                "notice-identity-use",
                "Try Again",
                None,
                Variant::Primary,
                Some(Message::Identity(Msg::Use(id))),
            ));
            warned(
                "Your identity couldn't be brought over".into(),
                why.clone(),
                offered,
            )
        }
        Card::Known(_) => {
            let title = format!("{server} knows you again");
            let groups = super::members::own_groups(s);
            let detail = match &groups[..] {
                [] => "Your groups and permissions are back.".to_owned(),
                [first, second, third, _, ..] => format!(
                    "You're back in {first}, {second}, {third} and {} more.",
                    groups.len() - 3
                ),
                few => {
                    let few: Vec<&str> = few.iter().map(String::as_str).collect();
                    format!("You're back in {}.", crate::listed(&few))
                }
            };
            let (key, close) = close("notice-identity-close");
            let top = top(t, &icons::CHECK, t.good, title.clone(), detail, &key, close);
            card(t, "notice-identity", title).child(top)
        }
        Card::Stranger => warned(
            format!("Still a guest on {server}"),
            format!(
                "It has no groups for your TeamSpeak identity {} either.",
                s.identity_on(session)
            ),
            vec![choose("Choose Another…", Variant::Primary)],
        ),
    })
}

/// What you shared on a server ended without you stopping it, and can go on where you are now.
/// The card stays until you answer it or share something there.
fn ended_shares(s: &App, t: &Theme, session: &ServerSession) -> Option<El> {
    let ended = (session.ended_shares.as_ref()).filter(|_| session.connected)?;
    // The notice about that has the button.
    if ended.by == ShareEnd::Failed {
        return None;
    }
    let channel = session.state.current.as_ref()?;
    let what = if ended.names.len() > 1 {
        "shares"
    } else {
        "share"
    };
    let title = match ended.by {
        ShareEnd::ChangedChannels => format!("Your {what} ended because you changed channels"),
        ShareEnd::Moved => format!("Your {what} ended because you were moved"),
        ShareEnd::Kicked => format!("Your {what} ended because you were kicked from the channel"),
        ShareEnd::ByServer | ShareEnd::Failed => format!("The server ended your {what}"),
    };
    let title = on_server(s, session, title);
    let mut names: Vec<String> = Vec::new();
    for name in &ended.names {
        let twice = ended.names.iter().filter(|other| *other == name).count() > 1;
        // Two of your screens read as "your screens".
        let name = if twice && name.starts_with("your ") {
            format!("{name}s")
        } else {
            name.clone()
        };
        if !names.contains(&name) {
            names.push(name);
        }
    }
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let id = session.id;
    let key = |part: &str| format!("notice-ended{part}-{}", id.0);
    Some(
        card(t, key(""), title.clone())
            .child(top(
                t,
                &icons::SCREEN_SHARE,
                t.accent,
                title,
                format!(
                    "Share {} again in {}?",
                    crate::listed(&names),
                    channel.title()
                ),
                &key("-close"),
                Some(Message::EndedShares(id, false)),
            ))
            .child(row().w_full().justify_end().child(button(
                t,
                &key("-again"),
                if ended.asks() {
                    "Share Again…"
                } else {
                    "Share Again"
                },
                None,
                Variant::Secondary,
                Some(Message::EndedShares(id, true)),
            ))),
    )
}

/// Says that usage data and problem reports are on, before anything is counted or sent. It stays
/// until OK, or until both have been switched in Settings: nothing starts without either. Over
/// the page with those switches it would only be in their way.
fn data_notice(s: &App, t: &Theme) -> Option<El> {
    if s.settings_page == Some(SettingsPage::Profile) {
        return None;
    }
    let open = s.data_notice()?;
    let (title, about) = match (open.usage, open.reports) {
        (true, true) => (
            "Usage data and crash reports",
            "Flexspeak saves usage statistics, including who you talk with and where, to your \
             account for recaps, and sends crash reports. You can turn both off in Settings.",
        ),
        (true, false) => (
            "Usage data",
            "Flexspeak saves usage statistics, including who you talk with and where, to your \
             account for recaps. You can turn this off in Settings.",
        ),
        (false, _) => (
            "Crash reports",
            "Flexspeak sends crash and problem reports. You can turn this off in Settings.",
        ),
    };
    let heading = asking(t, &icons::ACTIVITY, title, about);
    let answer = |key, label, variant, message| button(t, key, label, None, variant, Some(message));
    // Down the page is where the switches are.
    let settings = answer(
        "notice-data-settings",
        "Settings",
        Variant::Secondary,
        Message::OpenSettings(SettingsPage::Profile),
    )
    .on_press(super::settings::show_privacy);
    Some(
        card(t, "notice-data", title).child(heading).child(
            row()
                .w_full()
                .gap(size::GAP)
                .center_y()
                .child(el().grow(1.0))
                .child(settings)
                .child(answer(
                    "notice-data-ok",
                    "OK",
                    Variant::Primary,
                    Message::DataNoticeOk,
                )),
        ),
    )
}

/// The top of a card that stays until it is answered, so it has no close button.
fn asking(t: &Theme, glyph: &'static Icon, title: &'static str, about: impl Into<String>) -> El {
    row()
        .w_full()
        .gap(12.0)
        .items_start()
        .child(mark(glyph, t.accent))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(4.0)
                .pt(1.0)
                .child(text(title).font(ty::BODY_STRONG).color(t.text).wrap())
                .child(
                    text(about.into())
                        .font(ty::SMALL)
                        .color(t.muted)
                        .wrap()
                        .w_full(),
                ),
        )
}

/// The account has other settings than this computer, and nothing syncs until you say which to
/// keep. Setup and the Profile page ask it in place.
fn sync_choice(s: &App, t: &Theme) -> Option<El> {
    if s.onboarding.is_some() || s.settings_page == Some(SettingsPage::Profile) {
        return None;
    }
    let about = super::monster::sync_question(s)?;
    let title = super::monster::SYNC_QUESTION;
    let [account, computer] = super::monster::sync_answers(t);
    Some(
        card(t, "notice-sync", title)
            .child(asking(t, &icons::USER, title, about))
            .child(
                row()
                    .w_full()
                    .gap(size::GAP)
                    .justify_end()
                    .flex_wrap()
                    .child(computer)
                    .child(account),
            ),
    )
}

/// The side of what a card starts with, as tall as its title's line.
pub const MARK: f32 = 18.0;

/// The glyph a card starts with.
fn mark(glyph: &'static Icon, tint: Color) -> El {
    mark_place().child(icon(glyph, 16.0).color(tint))
}

/// In its place while something is under way.
pub fn busy_mark(t: &Theme) -> El {
    mark_place().child(pulse(t.accent))
}

fn mark_place() -> El {
    el().size(MARK, MARK).shrink_by(0.0).center().a11y_hidden()
}

/// Everybody who poked you on the server on screen, a card each until you answer or close it.
fn poked(s: &App, t: &Theme, k: &Kit) -> Vec<El> {
    let pokes = &s.server().pokes;
    let people = pokes.people();
    let more = people.len().saturating_sub(SHOWN);
    // The one with the field is always among them, in the last place where it came later.
    let field = (people.iter()).position(|theirs| Some(&*theirs[0].key) == pokes.to());
    let shown = (0..people.len().min(SHOWN)).map(|at| {
        let last = at + 1 == SHOWN;
        &people[field.filter(|field| last && *field > at).unwrap_or(at)]
    });
    let mut cards: Vec<El> = shown.map(|theirs| poke_card(s, t, k, theirs)).collect();
    cards.extend((more > 0).then(|| {
        let who = if more == 1 { "person" } else { "people" };
        text(format!("{more} more {who} poked you"))
            .font(ty::SMALL)
            .color(t.faint)
            .self_end()
            .mr(4.0)
    }));
    cards
}

/// What somebody said with their pokes, the last in full ink, and on one card the field to
/// answer in. Nothing takes the keyboard until the field is pressed. Pressed elsewhere, the
/// card opens the chat with them.
fn poke_card(s: &App, t: &Theme, k: &Kit, theirs: &[&Poke]) -> El {
    let last = theirs[theirs.len() - 1];
    let (name, key) = (&last.from, &last.key);
    let what = match theirs.len() {
        1 => "poked you".to_owned(),
        count => format!("poked you {count} times"),
    };
    // Also somebody the tree leaves out, such as a server query client.
    let reachable = s.live() && s.private_target(key).is_some();
    let has_field = s.server().pokes.to() == Some(key);
    let reply = (reachable && !has_field).then(|| {
        button(
            t,
            &format!("poke-reply-to-{key}"),
            "Reply",
            None,
            Variant::Ghost,
            Some(Message::PokeReplyTo(key.clone())),
        )
        .my(-5.0)
    });
    let close = icon_button(
        t,
        &format!("poke-close-{key}"),
        &icons::CLOSE,
        "Close",
        Variant::Ghost,
        Some(Message::DismissPoke(key.clone())),
    );
    let top = row()
        .w_full()
        .gap(6.0)
        .center_y()
        .child(mark(&icons::POKE, t.accent))
        .child(
            text(name.clone())
                .font(ty::BODY_STRONG)
                .color(t.text)
                .truncate_fade()
                .min_w(0.0),
        )
        .child(
            text(what.clone())
                .font(ty::BODY)
                .color(t.muted)
                .shrink_by(0.0),
        )
        .child(el().grow(1.0))
        .children(reply)
        .child(close.my(-5.0).mr(-6.0));
    let said: Vec<&String> = (theirs.iter())
        .map(|poke| &poke.message)
        .filter(|message| !message.is_empty())
        .collect();
    let said = &said[said.len().saturating_sub(SAID)..];
    let words = said.iter().enumerate().map(|(at, message)| {
        // Its web addresses are links, as they are in chat.
        let found = crate::chat::links(message);
        let words = super::chat::linked(t, (*message).clone(), found, Vec::new());
        let words = if at + 1 == said.len() {
            words.font(ty::POKE).color(t.text)
        } else {
            words.font(ty::BODY).color(t.muted)
        };
        words.wrap().wrap_anywhere().w_full()
    });
    let words = (!said.is_empty()).then(|| col().w_full().gap(4.0).children(words));
    // What you have begun to write stays where you can copy it, should they leave meanwhile.
    let begun = !s.server().pokes.draft().trim().is_empty();
    let field = (has_field && (reachable || begun)).then(|| {
        let field = super::widgets::field(
            k,
            &s.ui.poke_reply,
            |s| &mut s.ui.poke_reply,
            &format!("Reply to {name}…"),
            Some(Message::PokeReply),
            Some(Message::SendPokeReply),
        );
        let left =
            (s.live() && !reachable).then(|| text("They have left").font(ty::SMALL).color(t.faint));
        col().w_full().gap(6.0).child(field).children(left)
    });
    let label = match said.last() {
        Some(message) => format!("{name} {what}: {message}"),
        None => format!("{name} {what}"),
    };
    let mut card = card(t, format!("poked-{key}"), label)
        .gap(10.0)
        .child(top)
        .children(words)
        .children(field);
    if s.live() {
        card = card
            .cursor(rune::Cursor::Pointer)
            .hover(t.wash(0.04))
            .on_background_press(super::send(Message::OpenPokeChat(key.clone())));
    }
    card
}

/// You connected with the microphone on. In the red of what is live, since people hear you.
fn microphone_on(s: &App, t: &Theme) -> Option<El> {
    let servers = &s.ui.mic_open.as_ref()?.servers;
    let servers = servers.iter().filter(|id| s.microphone_open(**id));
    let names: Vec<_> = servers
        .filter_map(|id| s.session(*id))
        .map(|session| session.title())
        .collect();
    if names.is_empty() {
        return None;
    }
    let title = "Your microphone is on";
    let detail = format!("People on {} can hear you.", crate::listed(&names));
    Some(
        card(t, "notice-mic-on", title)
            .child(top(
                t,
                &icons::MIC,
                t.live,
                title,
                detail,
                "notice-mic-on-close",
                Some(Message::MicNoticeClose),
            ))
            .child(
                row()
                    .w_full()
                    .gap(size::GAP)
                    .justify_end()
                    .child(button(
                        t,
                        "notice-mic-on-never",
                        "Don't Show Again",
                        None,
                        Variant::Ghost,
                        Some(Message::MicOnNotice(false)),
                    ))
                    .child(button(
                        t,
                        "notice-mic-on-mute",
                        "Mute",
                        None,
                        Variant::Secondary,
                        Some(Message::MicNoticeMute),
                    )),
            ),
    )
}

/// You talked while muted.
fn muted_talk(s: &App, t: &Theme) -> Option<El> {
    s.ui.muted_talk.filter(|_| s.muted_everywhere())?;
    let title = "You're muted";
    Some(
        card(t, "notice-muted-talk", title)
            .child(top(
                t,
                &icons::MIC_OFF,
                t.accent,
                title,
                "Nobody hears what you say.",
                "notice-muted-talk-close",
                Some(Message::MicNoticeClose),
            ))
            .child(
                row()
                    .w_full()
                    .gap(size::GAP)
                    .justify_end()
                    .child(button(
                        t,
                        "notice-muted-talk-never",
                        "Don't Show Again",
                        None,
                        Variant::Ghost,
                        Some(Message::MutedNotice(false)),
                    ))
                    .child(button(
                        t,
                        "notice-muted-talk-unmute",
                        "Unmute",
                        None,
                        Variant::Secondary,
                        Some(Message::Mute),
                    )),
            ),
    )
}

/// Your caffeine has fallen under the level set on the Monster page. Not a problem of the
/// app's, so it takes the accent rather than a health colour, and stays out of the Error Log.
fn caffeine_low(s: &App, t: &Theme) -> Option<El> {
    if !s.caffeine_low {
        return None;
    }
    let title = "Caffeine running dangerously low";
    let now = chrono::Utc::now().timestamp();
    let detail = format!(
        "You're down to about {}, under your {} mg mark.",
        crate::monster::caffeine_text(s.own_caffeine(now).mg(now)),
        s.caffeine.low()
    );
    Some(
        card(t, "notice-caffeine", title)
            .child(top(
                t,
                &icons::CAN,
                t.accent,
                title,
                detail,
                "notice-caffeine-close",
                Some(Message::CaffeineLowClose(false)),
            ))
            .child(row().w_full().justify_end().child(button(
                t,
                "notice-caffeine-add",
                "Add a Can",
                None,
                Variant::Secondary,
                Some(Message::CaffeineLowClose(true)),
            ))),
    )
}

fn shorten(detail: &str) -> String {
    if detail.chars().count() <= LIMIT {
        detail.to_owned()
    } else {
        let cut: String = detail.chars().take(LIMIT).collect();
        format!("{}…", cut.trim_end())
    }
}

pub fn tint(t: &Theme, severity: Severity) -> Color {
    match severity {
        Severity::Notice => t.accent,
        Severity::Warning => t.fair,
        Severity::Error => t.poor,
    }
}

pub fn glyph(source: Source) -> &'static Icon {
    match source {
        Source::Connection | Source::Dropped => &icons::DISCONNECT,
        Source::Audio => &icons::HEADPHONE_OFF,
        Source::AudioFallback => &icons::HEADPHONES,
        Source::Microphone => &icons::MIC_OFF,
        Source::MicrophoneFallback => &icons::MIC,
        Source::Shortcuts => &icons::KEYBOARD,
        Source::PushToTalk => &icons::MIC_OFF,
        Source::SettingsLoad | Source::SettingsSave => &icons::FILE_TEXT,
        Source::Flood => &icons::GAUGE,
        Source::StreamDiscovery
        | Source::StreamWatch
        | Source::StreamEnded
        | Source::StreamFrame
        | Source::StreamStart
        | Source::StreamPublish
        | Source::StreamViewer
        | Source::StreamResume => &icons::SCREEN_SHARE,
        Source::StreamAudio => &icons::VOLUME_OFF,
        Source::Install | Source::Installed => &icons::DOWNLOAD,
        Source::Link => &icons::LINK,
        Source::Folder => &icons::FOLDER,
        Source::Account => &icons::USER,
        _ => &icons::TRIANGLE_ALERT,
    }
}

fn alert(s: &App, t: &Theme, incident: &Incident) -> El {
    let mut title = incident.heading();
    if incident.reports > 1 {
        title.push_str(&format!(" (×{})", incident.reports));
    }
    let mut card = card(t, format!("notice-{}", incident.id), incident.heading()).child(top(
        t,
        glyph(incident.source),
        tint(t, incident.source.severity()),
        title,
        incident.detail.as_str(),
        &format!("notice-close-{}", incident.id),
        Some(Message::DismissAlert(incident.id)),
    ));
    if let Some((label, message)) = action(s, incident) {
        card = card.child(row().w_full().justify_end().child(button(
            t,
            &format!("notice-action-{}", incident.id),
            label,
            None,
            Variant::Secondary,
            Some(message),
        )));
    }
    card
}

/// Where the shortcuts a card is about are changed.
fn shortcuts_page(s: &App) -> SettingsPage {
    let whisper = |binding: &Binding| matches!(binding, Binding::Whisper(_));
    if !s.taken_shortcuts.is_empty() && s.taken_shortcuts.iter().all(whisper) {
        SettingsPage::Whisper
    } else {
        SettingsPage::Shortcuts
    }
}

/// Whether the page that is open says this itself, with what to do about it: a settings file that
/// can't be read, on General, and an account you were signed out of, on Profile and in the
/// collection's place.
fn said_on_the_page(s: &App, source: Source) -> bool {
    match source {
        Source::SettingsLoad => {
            s.settings_page == Some(SettingsPage::General)
                && (s.settings_damaged.is_some() || s.settings_edit_problem.is_some())
        }
        Source::Account => match s.settings_page {
            Some(page) => page == SettingsPage::Profile,
            None => s.tab == Tab::Monster,
        },
        _ => false,
    }
}

/// The one thing a card can offer to do about its problem, if any.
fn action(s: &App, incident: &Incident) -> Option<(&'static str, Message)> {
    let settings = |label, page| {
        (s.settings_page != Some(page)).then_some((label, Message::OpenSettings(page)))
    };
    match incident.source {
        Source::Connection | Source::Dropped => {
            let address = incident.address.as_deref()?;
            if s.session_at(address).is_some() || s.loopback || s.onboarding.is_some() {
                return None;
            }
            let index = s
                .servers
                .iter()
                .position(|server| server.address.trim() == address)?;
            // Trying again changes nothing while who you are there isn't on this computer.
            if s.identities.name(&s.servers[index].identity).is_none() {
                return Some(("Choose Identity…", Message::EditIdentity(index)));
            }
            Some((
                if incident.source == Source::Dropped {
                    "Reconnect"
                } else {
                    "Try Again"
                },
                Message::Connect(index),
            ))
        }
        Source::Install => {
            (s.install_offer.is_some() && !s.installing).then_some(("Try Again", Message::Install))
        }
        // As when it reopens by itself: the installed copy takes you back where you are.
        Source::Installed => Some(("Quit", Message::Installed(Ok(())))),
        // Where what you shared is still there.
        Source::StreamPublish => {
            let id = crate::hub::SessionId(s.alerts.session_of(incident.id)?);
            let session = s.session(id).filter(|session| session.connected)?;
            let ended = session.ended_shares.as_ref()?;
            let label = if ended.asks() {
                "Share Again…"
            } else {
                "Share Again"
            };
            (ended.by == ShareEnd::Failed).then_some((label, Message::EndedShares(id, true)))
        }
        // Setup has no Settings window to open.
        _ if s.onboarding.is_some() => None,
        Source::Audio | Source::AudioFallback => settings("Choose Headphones", SettingsPage::Audio),
        Source::Microphone | Source::MicrophoneFallback => {
            settings("Choose Microphone", SettingsPage::Audio)
        }
        Source::Shortcuts => settings("Change Shortcut", shortcuts_page(s)),
        Source::PushToTalk if crate::shortcuts::supported() => {
            settings("Choose Key", SettingsPage::Shortcuts)
        }
        Source::PushToTalk => settings("Audio Settings", SettingsPage::Audio),
        Source::SettingsLoad => settings("Open Settings", SettingsPage::General),
        // General has nothing to say about a save that failed, only about a damaged file.
        Source::SettingsSave if s.settings_damaged.is_some() => {
            settings("Open Settings", SettingsPage::General)
        }
        Source::Account => Some(("Sign In", Message::OpenSignIn)),
        _ => None,
    }
}
