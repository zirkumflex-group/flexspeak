//! The secret Monster page: add a can and get a card, and see what all of them add up to.
//!
//! A card is a stack of rune-fx layers (see `fx::CardFx`) around a can built from more of them.
//! Cards sit on a fixed dark cabinet in every theme, because their glow and fire are light.
//!
//! The page is one column of sections, each in its own file. They stand on the page itself,
//! without boxes, and size themselves to the room the page has rather than to the window.

use std::collections::BTreeMap;

use chrono::{Local, NaiveDate};
use rune::{Color, Cursor, Cx, El, KeyEvent, Transition, Tx, col, el, icon, row, text};
use rune_kit::Kit;

use super::theme::{Theme, motion, radius, rgb, size, ty};
use super::widgets::{
    Variant, button, error_text, faint, field, flush_end, flush_start, muted, scroll_page, title,
    well,
};
use super::{dispatch, icons};
use crate::monster::{self, Action, Board, Gate, PasskeyStep, Rarity, Section, flavours};
use crate::{App, Message, SettingsPage};
pub(super) use caffeine::this_minute;
use figures::ByDay;
use words::local_date;
pub(super) use words::{clock, ordinal};

mod add;
mod caffeine;
pub(super) mod cards;
pub mod collection;
mod figures;
pub mod flavours;
mod people;
mod stage;
pub(super) mod words;
pub mod year;

/// The page is no wider than this, however wide the window.
const MAX_WIDTH: f32 = 1400.0;
/// The room between two sections of the page.
const SECTION_GAP: f32 = 40.0;

/// What of the page lives only in the window: what is picked, filtered and pointed at.
#[derive(Default)]
pub struct Page {
    /// The line of flavours the Add panel lists, instead of the likely ones.
    pub line: Option<&'static str>,
    /// The flavour the pointer is on there, by its place in `flavours()`: the caffeine chart
    /// shows what a can of it now would come to.
    pub offered: Option<usize>,
    /// A can tried out on the caffeine chart, by its moment in Unix seconds.
    pub plan: Option<i64>,
    pub shading: year::Shading,
    /// The flavour whose days are lit in the year, by its id.
    pub lit: Option<&'static str>,
    /// How many comparisons on from the day's own the figures are.
    pub comparison: usize,
    /// The only rarity the collection shows.
    pub rarity: Option<Rarity>,
    pub order: collection::Order,
    /// A card for each can, instead of those alike in a stack.
    pub every: bool,
    /// The card open in the viewer.
    pub viewing: Option<collection::Viewing>,
    pub album: flavours::Album,
    /// What is typed in the album's search.
    pub album_query: String,
    /// The cabinet is to be scrolled into view: a card was just put in it, or is being opened.
    pub show_stage: bool,
}

/// A way of looking at the page, picked on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Look {
    Shading(year::Shading),
    Order(collection::Order),
    Every(bool),
    Album(flavours::Album),
    /// To the next card in the viewer, or back.
    Step(isize),
}

impl Page {
    pub fn look(&mut self, look: Look) {
        match look {
            Look::Shading(shading) => self.shading = shading,
            Look::Order(order) => self.order = order,
            Look::Every(every) => self.every = every,
            Look::Album(album) => self.album = album,
            Look::Step(by) => {
                if let Some(viewing) = &mut self.viewing {
                    viewing.step(by);
                }
            }
        }
    }

    /// A can was picked and added, so the panel goes back to what is likely next, and a can
    /// tried out on the chart makes way for the real one.
    pub fn added(&mut self) {
        self.line = None;
        self.offered = None;
        self.plan = None;
    }

    /// Lets go of what belongs to the part of the page being left.
    pub fn leave(&mut self) {
        self.offered = None;
        self.plan = None;
        self.lit = None;
        self.viewing = None;
    }
}

/// Puts away one thing that was tried or typed on the part of the page on show, for Escape.
/// False once there is nothing left to put away.
pub fn put_away(s: &mut App, tx: &mut Tx) -> bool {
    let tried = s.monster.section == Section::Overview && s.ui.monster.plan.take().is_some();
    tried || clear_search(s, tx)
}

/// Empties the search on the part of the page on show. False when it was empty.
fn clear_search(s: &mut App, tx: &mut Tx) -> bool {
    let cleared = match s.monster.section {
        Section::Overview if !s.monster.query.is_empty() => Message::MonsterSearch(String::new()),
        Section::Flavours if !s.ui.monster.album_query.is_empty() => {
            Message::MonsterAlbumSearch(String::new())
        }
        _ => return false,
    };
    dispatch(s, tx, cleared);
    true
}

/// Around a search field: Escape empties it before it lets go of the keyboard. The field takes
/// every key it is offered, so this has to see them first.
fn search_box(key: &'static str, field: El) -> El {
    el().key(key)
        .on_key_preview(|s: &mut App, key: &KeyEvent, tx: &mut Tx| {
            key.key == rune::Key::Escape && clear_search(s, tx)
        })
        .child(field)
}

/// A press that changes only the page itself.
fn set(
    change: impl Fn(&mut Page) + Clone + 'static,
) -> impl Fn(&mut App, &mut Tx) + Clone + 'static {
    move |s: &mut App, _: &mut Tx| change(&mut s.ui.monster)
}

pub fn view(s: &App, cx: &mut Cx<App>, t: &Theme, k: &Kit) -> El {
    let reduced = cx.is_reduced_motion();
    if signed_out(s) {
        let content = col()
            .w_full()
            .max_w(1100.0)
            .self_center()
            .padding(size::PAGE)
            .child(needs_account(s, t));
        return scroll_page(k, "monster-scroll-sign-in", content);
    }
    let today = Local::now().date_naive();
    let section = s.monster.section;
    let room = room(s, cx);
    let (key, sections) = match section {
        Section::Overview => (
            "overview".to_owned(),
            overview(s, cx, t, k, room, today, reduced),
        ),
        Section::Flavours => (
            "flavours".to_owned(),
            flavours::album(s, t, k, room, reduced),
        ),
        Section::Flavour(index) => (
            format!("flavour-{index}"),
            flavours::page(s, t, index, room, today, reduced),
        ),
        Section::Leaderboard => ("leaderboard".to_owned(), people::leaderboard(s, t)),
        Section::Person(user) => (
            format!("person-{user}"),
            people::person(s, t, k, user, room, today, reduced),
        ),
    };
    let content = col()
        .w_full()
        .max_w(MAX_WIDTH + size::PAGE * 2.0)
        .self_center()
        .padding(size::PAGE)
        .pb(size::PAGE * 2.0)
        .child(
            col()
                .key(ROOM)
                .w_full()
                .gap(SECTION_GAP)
                .child(col().w_full().gap(20.0).child(tabs(t, section)))
                .children(sections),
        );
    // Keyed by section, so each one opens at its top.
    let page = scroll_page(k, &format!("monster-scroll-{key}"), content);
    col()
        .key("monster-view")
        .grow(1.0)
        .min_h(0.0)
        .w_full()
        .child(page)
        .children(stage::drink(s, reduced))
}

/// What everything on the page is inside, whose width layout decides.
const ROOM: &str = "monster-page";

/// How wide the page is: as laid out last, or on the first frame as the window lets it be.
fn room(s: &App, cx: &mut Cx<App>) -> f32 {
    cx.layout_size(ROOM).map_or_else(
        || (s.window_size.0 - size::PAGE * 2.0).clamp(1.0, MAX_WIDTH),
        |[w, _]| w,
    )
}

fn overview(
    s: &App,
    cx: &mut Cx<App>,
    t: &Theme,
    k: &Kit,
    room: f32,
    today: NaiveDate,
    reduced: bool,
) -> Vec<El> {
    // A card that isn't out of its can yet isn't counted anywhere: the figures go up as it shows.
    let cans = s.monster.counted();
    let board = Board::new(&cans, today, |at| local_date(at).unwrap_or(today));
    let mut by_day: ByDay = BTreeMap::new();
    for can in cans.iter() {
        by_day
            .entry(local_date(can.at).unwrap_or(today))
            .or_default()
            .push(can);
    }
    let beside = if room >= stage::BESIDE {
        room - stage::WIDTH - stage::GAP
    } else {
        room
    };
    let adding = col()
        .gap(28.0)
        .child(add::panel(s, t, k, beside))
        .child(caffeine::panel(s, cx, t, k, beside));
    let unread = s.monster.unread();
    // Of no cans there is nothing to say. The first one has them there before it is counted, so
    // the card it opened stays where it is as they go up.
    let figures = if unread {
        Some(figures::unknown(t, k, room))
    } else {
        (!s.monster.cans.is_empty())
            .then(|| figures::figures(s, t, k, &board, &by_day, true, today, room))
    };
    let (featured, empty) = if unread {
        (None, el())
    } else {
        let first = stage::note("Your first card lands here");
        (s.monster.featured(), first)
    };
    let top = stage::top(s, t, room, featured, empty, adding, reduced);
    // Paired up the figures would fill a small window, with nothing of what the page is for.
    let mut sections = if room >= figures::ACROSS {
        vec![figures, Some(top)]
    } else {
        vec![Some(top), figures]
    };
    if !unread {
        sections.push(Some(year::with_flavours(
            s, t, &board, &by_day, true, today, room,
        )));
        sections.push(Some(collection::collection(
            s, t, &cans, None, room, reduced,
        )));
    }
    sections.into_iter().flatten().collect()
}

/// A small fact: what it is, over what it says.
fn fact(t: &Theme, name: &str, value: String) -> El {
    col()
        .gap(2.0)
        .child(text(name.to_owned()).font(ty::SMALL).color(t.faint))
        .child(text(value).font(ty::BODY_STRONG).color(t.text))
}

/// A quiet button in words, for what only changes the page or leads on from it.
fn act(
    t: &Theme,
    key: &str,
    label: impl Into<String>,
    press: impl Fn(&mut App, &mut Tx) + 'static,
) -> El {
    let label = label.into();
    el().key(key.to_owned())
        .role("button")
        .label(label.clone())
        .h(size::CONTROL - 4.0)
        .px(8.0)
        .center()
        .radius(radius::CONTROL)
        .focusable(true)
        .cursor(Cursor::Pointer)
        .hover(t.wash(0.06))
        .press_scale(0.98)
        .focus_ring(2.0, 0.0, t.accent.alpha(0.7))
        .on_press(press)
        .child(text(label).font(ty::BODY).color(t.muted).a11y_hidden())
}

/// One of a few to pick from, as a pill that is filled while it is picked.
fn chip(t: &Theme, key: String, on: bool) -> El {
    let chip = row()
        .key(key)
        .h(size::CONTROL - 2.0)
        .px(10.0)
        .gap(6.0)
        .center_y()
        .radius(radius::PILL)
        .fill(if on { t.raised } else { Color::TRANSPARENT })
        .border(1.0, if on { t.wash(0.16) } else { Color::TRANSPARENT })
        .focusable(true)
        .cursor(Cursor::Pointer)
        .focus_ring(2.0, 0.0, t.accent.alpha(0.7));
    if on { chip } else { chip.hover(t.wash(0.06)) }
}

/// Whether the collection is waiting for somebody to sign in.
fn signed_out(s: &App) -> bool {
    s.monster.online() && s.monster.session.is_none()
}

/// In the page's place while signed out: the way to the account, which is in Settings.
fn needs_account(s: &App, t: &Theme) -> El {
    let begun = !matches!(s.monster.gate, None | Some(Gate::Email));
    col()
        .key("monster-needs-account")
        .w_full()
        .max_w(460.0)
        .self_center()
        .mt(24.0)
        .padding(24.0)
        .gap(12.0)
        .radius(radius::CARD)
        .fill(t.surface)
        .border(1.0, t.hairline)
        .child(gate_mark(t, &icons::USER))
        .child(title(t, "Sign In to Your Collection"))
        .child(muted(
            t,
            "Log the Monster cans you drink: each opens a card, and you see the caffeine in you.",
        ))
        .children(
            (s.monster.gate_problem.clone())
                .map(|problem| error_text(t, problem).key("monster-gate-problem")),
        )
        .child(gate_buttons([button(
            t,
            "monster-open-account",
            if begun {
                "Continue Signing In"
            } else {
                "Sign In"
            },
            None,
            Variant::Primary,
            Some(Message::OpenSettings(SettingsPage::Account)),
        )]))
}

/// The sign-in steps, as the strip above the form names them.
const GATE_STEPS: [&str; 5] = ["Email", "Code", "Passkey", "Username", "Identity"];

/// The strip of steps: those done are ticked, the current one is filled.
fn gate_steps(t: &Theme, current: usize) -> El {
    let mut strip = row().w_full().center_y().gap(8.0).a11y_hidden();
    for (n, name) in GATE_STEPS.into_iter().enumerate() {
        if n > 0 {
            let line = if n <= current { t.accent } else { t.hairline };
            strip = strip.child(el().grow(1.0).h(1.0).fill(line));
        }
        let badge = el().size(22.0, 22.0).radius(11.0).center();
        let badge = if n < current {
            badge
                .border(1.0, t.accent)
                .child(icon(&icons::CHECK, 12.0).color(t.accent))
        } else if n == current {
            badge.fill(t.accent).child(
                text((n + 1).to_string())
                    .font(ty::SMALL_STRONG)
                    .color(t.on_accent),
            )
        } else {
            badge
                .border(1.0, t.hairline)
                .child(text((n + 1).to_string()).font(ty::SMALL).color(t.faint))
        };
        let ink = if n == current { t.text } else { t.faint };
        strip = strip.child(
            row()
                .gap(6.0)
                .center_y()
                .child(badge)
                .child(text(name).font(ty::SMALL_STRONG).color(ink)),
        );
    }
    strip
}

/// The round mark above a step's title.
fn gate_mark(t: &Theme, glyph: &'static rune::Icon) -> El {
    el().size(44.0, 44.0)
        .radius(22.0)
        .fill(t.recess)
        .border(1.0, t.hairline)
        .center()
        .child(icon(glyph, 20.0).color(t.accent))
        .a11y_hidden()
}

fn gate_buttons(buttons: impl IntoIterator<Item = El>) -> El {
    row()
        .w_full()
        .gap(size::GAP)
        .center_y()
        .flex_wrap()
        .mt(4.0)
        .children(buttons)
}

/// The primary button of a step: its label while ready, "Sending…" while its request is out.
fn gate_primary(
    t: &Theme,
    key: &str,
    label: &str,
    glyph: Option<&'static rune::Icon>,
    busy: bool,
    message: Option<Message>,
) -> El {
    button(
        t,
        key,
        if busy { "Sending…" } else { label },
        glyph,
        Variant::Primary,
        message.filter(|_| !busy),
    )
}

/// What a wrong code leaves, in words.
fn wrong_code(tries_left: Option<u32>) -> String {
    match tries_left {
        None => "That code doesn't match.".into(),
        Some(0) => "That code doesn't match, and it can't be tried again. Send a new one.".into(),
        Some(1) => "That code doesn't match. One try left.".into(),
        Some(n) => format!("That code doesn't match. {n} tries left."),
    }
}

/// Signing in, on Settings' Account page: an email code, then a passkey, then a username for a
/// new account, then the TeamSpeak identity if the person wants it linked.
/// `in_setup` when it is setup's last step, which says what an account is for itself and has a
/// row of steps already.
pub(super) fn sign_in(s: &App, t: &Theme, k: &Kit, gate: &Gate, in_setup: bool) -> El {
    let tracker = &s.monster;
    let busy = tracker.busy;
    let act = |action: Action| Some(Message::Monster(action));
    let mut form = match gate {
        Gate::Email => {
            let email = s.ui.monster_email.text.trim().to_owned();
            let next = email
                .contains('@')
                .then(|| act(Action::SendCode(email)))
                .flatten();
            vec![
                title(t, "Sign In or Create an Account"),
                muted(t, "We'll email you a six-digit code."),
                field(
                    k,
                    &s.ui.monster_email,
                    |s: &mut App| &mut s.ui.monster_email,
                    "Email address",
                    Some(|_| Message::MonsterSignInTyped),
                    next.clone().filter(|_| !busy),
                ),
                gate_buttons([
                    gate_primary(
                        t,
                        "monster-send-code",
                        "Send Code",
                        Some(&icons::MAIL),
                        busy,
                        next,
                    ),
                    button(
                        t,
                        "monster-passkey-sign-in",
                        "Sign In With a Passkey",
                        Some(&icons::KEY_ROUND),
                        Variant::Ghost,
                        act(Action::PasskeySignIn).filter(|_| !busy),
                    ),
                ]),
            ]
        }
        Gate::Code {
            email,
            wrong,
            tries_left,
            resent,
        } => {
            let code = s.ui.monster_login_code.text.trim().to_owned();
            let whole = code.len() == 6 && code.bytes().all(|b| b.is_ascii_digit());
            let next = whole.then(|| act(Action::CheckCode(code))).flatten();
            let mut form = vec![
                title(t, "Check Your Email"),
                muted(
                    t,
                    format!("We sent a code to {email}. It works for ten minutes."),
                ),
                field(
                    k,
                    &s.ui.monster_login_code,
                    |s: &mut App| &mut s.ui.monster_login_code,
                    "Six-digit code",
                    Some(|_| Message::MonsterSignInTyped),
                    next.clone().filter(|_| !busy),
                ),
            ];
            if *wrong {
                form.push(error_text(t, wrong_code(*tries_left)).key("monster-wrong-code"));
            } else if *resent {
                form.push(faint(t, "New code sent. The old one no longer works."));
            }
            form.push(gate_buttons([
                gate_primary(t, "monster-check-code", "Continue", None, busy, next),
                button(
                    t,
                    "monster-send-again",
                    "Send Again",
                    None,
                    Variant::Ghost,
                    act(Action::SendAgain).filter(|_| !busy),
                ),
                button(
                    t,
                    "monster-other-address",
                    "Use Another Address",
                    None,
                    Variant::Ghost,
                    act(Action::OtherAddress),
                ),
            ]));
            form
        }
        Gate::Passkey { step, waiting, .. } => {
            let (heading, about) = match step {
                PasskeyStep::Create => (
                    "Create a Passkey",
                    "It signs you in with Touch ID, Windows Hello or your password manager instead \
                     of a code.",
                ),
                PasskeyStep::Confirm => (
                    "Use Your Passkey",
                    "Use your account's passkey to finish signing in. If you lost it, the page in \
                     your browser can make a new one.",
                ),
                PasskeyStep::SignIn => (
                    "Sign In With Your Passkey",
                    "Use Touch ID, Windows Hello or your password manager.",
                ),
            };
            let mut form = vec![title(t, heading), muted(t, about)];
            if *waiting {
                form.push(
                    muted(t, "Finish on the page that opened in your browser.")
                        .key("monster-passkey-browser"),
                );
            } else {
                form.push(faint(t, "Opens in your browser."));
            }
            form.push(gate_buttons(if *waiting {
                vec![
                    button(
                        t,
                        "monster-passkey",
                        "Waiting for Your Browser…",
                        Some(&icons::KEY_ROUND),
                        Variant::Primary,
                        None,
                    ),
                    button(
                        t,
                        "monster-passkey-again",
                        "Open Again",
                        None,
                        Variant::Ghost,
                        act(Action::OpenPasskey),
                    ),
                    button(
                        t,
                        "monster-passkey-cancel",
                        "Cancel",
                        None,
                        Variant::Ghost,
                        act(Action::CancelPasskey),
                    ),
                ]
            } else {
                vec![
                    button(
                        t,
                        "monster-passkey",
                        if *step == PasskeyStep::Create {
                            "Create Passkey"
                        } else {
                            "Use Passkey"
                        },
                        Some(&icons::KEY_ROUND),
                        Variant::Primary,
                        act(Action::OpenPasskey),
                    ),
                    button(
                        t,
                        "monster-other-address",
                        if *step == PasskeyStep::SignIn {
                            "Use Email Instead"
                        } else {
                            "Use Another Address"
                        },
                        None,
                        Variant::Ghost,
                        act(Action::OtherAddress),
                    ),
                ]
            }));
            form
        }
        Gate::Name { asked } => {
            let typed = s.ui.monster_name.text.clone();
            let next = (!typed.trim().is_empty())
                .then(|| act(Action::SaveName(typed)))
                .flatten();
            vec![
                title(
                    t,
                    if *asked {
                        "Change Your Username"
                    } else {
                        "Choose a Username"
                    },
                ),
                muted(
                    t,
                    "Others see this on the leaderboard, never your email address.",
                ),
                field(
                    k,
                    &s.ui.monster_name,
                    |s: &mut App| &mut s.ui.monster_name,
                    "Username",
                    Some(|_| Message::MonsterSignInTyped),
                    next.clone().filter(|_| !busy),
                ),
                gate_buttons([
                    button(
                        t,
                        "monster-save-name",
                        match (busy, asked) {
                            (true, _) => "Saving…",
                            (false, true) => "Save",
                            (false, false) => "Continue",
                        },
                        None,
                        Variant::Primary,
                        next.filter(|_| !busy),
                    ),
                    button(
                        t,
                        "monster-keep-name",
                        if *asked { "Cancel" } else { "Skip for Now" },
                        None,
                        Variant::Ghost,
                        act(Action::KeepName).filter(|_| !busy),
                    ),
                ]),
            ]
        }
        Gate::Identity(found) => {
            let mut list = well(t).key("monster-identities");
            if found.is_empty() {
                list = list.child(
                    el().padding(12.0)
                        .child(muted(t, "No TeamSpeak identity found on this computer.")),
                );
            }
            for (n, identity) in found.iter().enumerate() {
                if n > 0 {
                    list = list.child(el().w_full().h(1.0).fill(t.hairline).a11y_hidden());
                }
                // Only the one being linked says so; the others wait for it.
                let working = busy && tracker.linking == identity.uid;
                let state = if identity.linked {
                    let unlink = button(
                        t,
                        &format!("monster-unlink-identity-{n}"),
                        if working { "Unlinking…" } else { "Unlink" },
                        None,
                        Variant::Ghost,
                        act(Action::Unlink(n)).filter(|_| !busy),
                    );
                    row()
                        .key(format!("monster-linked-{n}"))
                        .gap(6.0)
                        .center_y()
                        .child(icon(&icons::CHECK, 14.0).color(t.good).a11y_hidden())
                        .child(text("Linked").font(ty::SMALL_STRONG).color(t.good))
                        .child(flush_end(unlink))
                } else {
                    button(
                        t,
                        &format!("monster-link-identity-{n}"),
                        if working { "Linking…" } else { "Link" },
                        None,
                        Variant::Secondary,
                        act(Action::Link(n)).filter(|_| !busy),
                    )
                };
                let name = if identity.here {
                    text(identity.name.clone())
                        .font(ty::BODY_STRONG)
                        .color(t.text)
                        .help_when_truncated(identity.name.clone())
                } else {
                    text("Not on this computer").font(ty::BODY).color(t.muted)
                };
                let who = row()
                    .w_full()
                    .min_w(0.0)
                    .gap(6.0)
                    .center_y()
                    .child(name.truncate().shrink().min_w(0.0))
                    .child(text(identity.source).font(ty::SMALL).color(t.muted));
                list = list.child(
                    row()
                        .w_full()
                        .padding(12.0)
                        .gap(10.0)
                        .center_y()
                        .child(icon(&icons::USER, 16.0).color(t.muted).a11y_hidden())
                        .child(
                            col().grow(1.0).min_w(0.0).gap(2.0).child(who).child(
                                text(identity.uid.clone())
                                    .font(ty::NUMERIC)
                                    .color(t.faint)
                                    .truncate()
                                    .w_full(),
                            ),
                        )
                        .child(state),
                );
            }
            let open = act(Action::Enter);
            let unlinked = found.iter().filter(|identity| !identity.linked).count();
            let buttons = if unlinked == 0 {
                vec![button(
                    t,
                    "monster-enter",
                    if in_setup { "Continue" } else { "Done" },
                    None,
                    Variant::Primary,
                    open,
                )]
            } else {
                let none_linked = unlinked == found.len();
                let mut buttons = vec![];
                if unlinked > 1 || !none_linked {
                    buttons.push(button(
                        t,
                        "monster-link-all",
                        if none_linked {
                            format!("Link All {unlinked}")
                        } else if unlinked == 1 {
                            "Link the Other One".to_owned()
                        } else {
                            format!("Link the Other {unlinked}")
                        },
                        Some(&icons::LINK),
                        Variant::Primary,
                        act(Action::LinkAll).filter(|_| !busy),
                    ));
                }
                let enter = button(
                    t,
                    "monster-enter",
                    if s.monster.identities_asked {
                        "Done"
                    } else if none_linked {
                        "Skip for Now"
                    } else {
                        "Continue"
                    },
                    None,
                    Variant::Ghost,
                    open,
                );
                buttons.push(if buttons.is_empty() {
                    flush_start(enter)
                } else {
                    enter
                });
                buttons
            };
            vec![
                title(
                    t,
                    if tracker.identities_asked {
                        "Linked Identities"
                    } else if found.len() > 1 {
                        "Link Your TeamSpeak Identities"
                    } else {
                        "Link Your TeamSpeak Identity"
                    },
                ),
                muted(
                    t,
                    if tracker.identities_asked {
                        "Your channel sees your caffeine and new cards under these."
                    } else {
                        "Optional. Your channel then sees your caffeine and new cards."
                    },
                ),
                list,
                gate_buttons(buttons),
            ]
        }
    };
    if let Some(problem) = &tracker.gate_problem {
        // Above the buttons, so it reads before what to do about it.
        let at = form.len().saturating_sub(1);
        form.insert(
            at,
            error_text(t, problem.clone()).key("monster-gate-problem"),
        );
    }
    // Setup has a row of steps of its own, and a small window no room for a second one.
    let mark = (!in_setup).then(|| {
        gate_mark(
            t,
            match gate {
                Gate::Email | Gate::Code { .. } => &icons::MAIL,
                Gate::Passkey { .. } => &icons::KEY_ROUND,
                Gate::Name { .. } => &icons::USER,
                Gate::Identity(_) => &icons::LINK,
            },
        )
    });
    // Opened from the page it stands alone; there is no sign-in to be a step of.
    let alone = tracker.identities_asked || *gate == Gate::Name { asked: true };
    let card = col().key("monster-sign-in").w_full().gap(20.0);
    // In Settings it is as wide as the boxes under it.
    let card = if in_setup { card.max_w(460.0) } else { card };
    card.children((!in_setup && !alone).then(|| gate_steps(t, gate.step())))
        .child(
            col()
                .w_full()
                .padding(24.0)
                .gap(12.0)
                .radius(radius::CARD)
                .fill(t.surface)
                .border(1.0, t.hairline)
                .children(mark)
                .children(form),
        )
        .children((!in_setup && *gate == Gate::Email).then(|| {
            faint(
                t,
                "Optional. Keeps your settings and caffeine tracking on every computer you use.",
            )
        }))
}

/// Enough of an email address to know it by, for a window others may be watching:
/// `s•••@e•••.com`.
pub(super) fn masked(email: &str) -> String {
    let first = |part: &str| part.chars().next().map_or_else(String::new, String::from);
    let Some((local, domain)) = email.split_once('@') else {
        return String::new();
    };
    let end = domain.rsplit_once('.').map_or("", |(_, end)| end);
    format!("{}•••@{}•••.{end}", first(local), first(domain))
}

/// The header's title for the part of the page on show.
pub fn header_title(s: &App) -> &'static str {
    if signed_out(s) {
        return "Monster Collection";
    }
    match s.monster.section {
        Section::Overview => "Monster Collection",
        Section::Flavours => "Flavours",
        Section::Flavour(index) => flavours().get(index).map_or("Flavours", |f| f.name),
        Section::Leaderboard | Section::Person(_) => "Leaderboard",
    }
}

fn tabs(t: &Theme, section: Section) -> El {
    let tab = |key: &'static str, label: &'static str, active: bool, target: Section| {
        button(
            t,
            key,
            label,
            None,
            if active {
                Variant::Active
            } else {
                Variant::Ghost
            },
            Some(Message::MonsterShow(target)),
        )
    };
    row()
        .key("monster-tabs")
        .w_full()
        .flex_wrap()
        .gap(size::GAP)
        .child(tab(
            "monster-tab-overview",
            "Overview",
            section == Section::Overview,
            Section::Overview,
        ))
        .child(tab(
            "monster-tab-flavours",
            "Flavours",
            matches!(section, Section::Flavours | Section::Flavour(_)),
            Section::Flavours,
        ))
        .child(tab(
            "monster-tab-leaderboard",
            "Leaderboard",
            matches!(section, Section::Leaderboard | Section::Person(_)),
            Section::Leaderboard,
        ))
}

/// How settings sync stands, under the account; nothing while signed out or choosing.
pub(super) fn sync_status(s: &App) -> Option<String> {
    use crate::settings_sync::{Status, ago};
    let signed_in = s.monster.online() && s.monster.session.is_some();
    Some(match s.settings_sync.status(signed_in) {
        Status::SignedOut | Status::Choose => return None,
        Status::Syncing => "Syncing settings…".into(),
        Status::UpToDate(Some(at)) => format!("Settings synced {}", ago(at.elapsed())),
        Status::UpToDate(None) => "Settings synced".into(),
        Status::Offline => "Settings sync can't reach the server".into(),
    })
}

/// The question while the account's settings and this computer's differ at their first meeting.
pub(super) const SYNC_QUESTION: &str = "Your account has other settings";

/// What answering it does, with how many servers are at stake; `None` while nothing is asked.
pub(super) fn sync_question(s: &App) -> Option<String> {
    use crate::settings_sync::Status;
    let signed_in = s.monster.online() && s.monster.session.is_some();
    if s.settings_sync.status(signed_in) != Status::Choose {
        return None;
    }
    let mut about = "One set replaces the other, servers included.".to_owned();
    let copy = s.settings_sync.choice.as_ref();
    let theirs = copy.and_then(|copy| copy.data["servers"].as_array());
    if let (Some(theirs), Some(saved)) = (theirs, &s.saved) {
        about.push_str(&format!(
            " Your account has {} {}, this computer {}.",
            theirs.len(),
            if theirs.len() == 1 {
                "server"
            } else {
                "servers"
            },
            saved.servers.len()
        ));
    }
    Some(about)
}

/// Its two answers.
pub(super) fn sync_answers(t: &Theme) -> [El; 2] {
    use crate::settings_sync::Choice;
    let answer = |key, label, variant, choice| {
        let message = Message::SettingsSyncChoice(choice);
        button(t, key, label, None, variant, Some(message))
    };
    [
        answer(
            "settings-sync-account",
            "Use My Account's",
            Variant::Primary,
            Choice::Account,
        ),
        answer(
            "settings-sync-computer",
            "Keep This Computer's",
            Variant::Secondary,
            Choice::ThisComputer,
        ),
    ]
}

/// Settings sync is on whenever you're signed in. The first time this computer and the account
/// have different settings, nothing changes until you pick which to keep: above the account in
/// Settings, under it in setup, and anywhere else on a notice.
pub(super) fn sync_choice(s: &App, t: &Theme) -> Option<El> {
    let about = sync_question(s)?;
    Some(
        well(t)
            .key("settings-sync-choice")
            .padding(size::GAP * 2.0)
            .gap(size::GAP)
            .child(text(SYNC_QUESTION).font(ty::HEADING).color(t.text))
            .child(muted(t, about))
            .child(row().gap(size::GAP).flex_wrap().children(sync_answers(t))),
    )
}

/// The wash behind a row in the channel tree lit by the card its person just opened: the
/// rarity's colour sweeping in from the left, pulsing for the rare ones, fading out at the end.
pub fn unboxed_glow(t: &Theme, member: u16, unboxed: &monster::Unboxed, level: f32) -> El {
    let ink = rgb(unboxed.rarity.color());
    el().key(format!("unboxed-glow-{member}"))
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .paint_order(-1)
        .radius(radius::ROW)
        .linear_gradient(
            90.0,
            [
                (0.0, ink.alpha(if t.dark { 0.34 } else { 0.24 })),
                (0.65, ink.alpha(0.07)),
                (1.0, ink.alpha(0.0)),
            ],
        )
        .opacity(level)
        .opacity_motion(motion::SETTLE)
        .transition(Transition::opacity().combined(Transition::offset(-40.0, 0.0)))
        .motion(motion::SETTLE)
        .a11y_hidden()
}

/// The card's can at the end of the row, in the rarity's colour; it names the card on hover.
pub fn unboxed_chip(_t: &Theme, unboxed: &monster::Unboxed) -> El {
    let help = format!(
        "Opened a {} card · {} #{}",
        unboxed.rarity.name(),
        unboxed.flavour,
        unboxed.number
    );
    el().key("unboxed-chip")
        .help(help.clone())
        .label(help)
        .child(icon(&icons::CAN, 13.0).color(rgb(unboxed.rarity.color())))
}

/// An opened card as a chat line shows it, in place of the words it was sent as.
pub fn unboxed_card(t: &Theme, unboxed: &monster::Unboxed) -> El {
    let ink = rgb(unboxed.rarity.color());
    row()
        .w_full()
        .mt(3.0)
        .gap(10.0)
        .pl(10.0)
        .pr(12.0)
        .py(8.0)
        .center_y()
        .radius(8.0)
        .linear_gradient(
            90.0,
            [
                (0.0, ink.alpha(if t.dark { 0.20 } else { 0.14 })),
                (1.0, ink.alpha(0.04)),
            ],
        )
        .border(1.0, ink.alpha(0.35))
        .child(
            el().size(30.0, 30.0)
                .center()
                .radius(7.0)
                .fill(ink.alpha(0.22))
                .child(icon(&icons::CAN, 18.0).color(ink).a11y_hidden()),
        )
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(1.0)
                .child(
                    text(format!("Opened a {} card", unboxed.rarity.name()))
                        .font(ty::SMALL_STRONG)
                        .color(ink),
                )
                .child(
                    text(format!("{} · #{}", unboxed.flavour, unboxed.number))
                        .font(ty::BODY)
                        .color(t.text)
                        .truncate_fade(),
                ),
        )
}
