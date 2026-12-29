//! First-run setup: a row of steps over one column, with the way on in the same place on each.
//!
//! It asks only for what nothing can be done without, your name, and offers what most people want
//! next: a server, or everything from the TeamSpeak on this computer, then the microphone, and an
//! account. The rest has a default and is in Settings.

use rune::{El, Transition, col, el, icon, row, text};
use rune_kit::Kit;

use super::icons;
use super::settings;
use super::theme::{Theme, motion, size, ty};
use super::widgets::{
    Variant, button, card, display, error_text, faint, field, group, icon_button, muted,
    scroll_page, title,
};
use crate::audio::DeviceChoice;
use crate::onboarding_app::FromAccount;
use crate::teamspeak_app::{Msg, device_here, servers, talk_here};
use crate::transmission::Mode;
use crate::ts6_import::{Device, Program};
use crate::{App, Message, onboarding::Step};

/// The TeamSpeak programs on this computer, the newer one first.
fn installed(s: &App) -> Vec<Program> {
    let mut programs: Vec<_> = (s.identities.teamspeak.iter())
        .map(|database| Program::of(database))
        .collect();
    programs.sort();
    programs.dedup();
    programs
}

/// What has come over from TeamSpeak, one after the other: "3 servers, 1 identity, push to talk".
fn came_over(s: &App) -> String {
    let mut what = Vec::new();
    let Some(taken) = &s.teamspeak.taken else {
        return String::new();
    };
    if taken.nickname.is_some() {
        what.push("your name".to_owned());
    }
    if !taken.bookmarks.is_empty() {
        what.push(servers(taken.bookmarks.len()));
    }
    if matches!(s.teamspeak.identities, Some(Ok(_))) {
        what.push(match s.identities.kept.len() {
            1 => "1 identity".into(),
            n => format!("{n} identities"),
        });
    }
    // Those that aren't connected can't be chosen here.
    let here = |device: &Option<(Program, Device)>, devices: &[DeviceChoice]| {
        (device.as_ref()).is_some_and(|(_, device)| device_here(device, devices).is_some())
    };
    if here(&taken.input, &s.devices.inputs) || here(&taken.output, &s.devices.outputs) {
        what.push("your audio devices".into());
    }
    if let Some((_, talk)) = talk_here(taken) {
        what.push(match talk.mode {
            Mode::PushToTalk => "push-to-talk".into(),
            mode => mode.to_string().to_lowercase(),
        });
    }
    // Friends and blocked people, counted: "2 friends added."
    if let Some(Ok(marked)) = &s.contacts_note
        && let Some(marked) = marked.strip_suffix(" added.")
    {
        what.push(marked.to_owned());
    }
    let mut line = what.join(", ");
    if let Some(first) = line.get(..1).map(str::to_uppercase) {
        line.replace_range(..1, &first);
    }
    line
}

/// The offer to bring everything over from the TeamSpeak on this computer, then how that went.
fn offer(s: &App, t: &Theme) -> Option<El> {
    let programs = installed(s);
    let name = match programs[..] {
        [] => return None,
        [one] => one.name(),
        _ => "TeamSpeak",
    };
    let running = s.taking_over();
    let problems = if running {
        Vec::new()
    } else {
        s.takeover_problems()
    };
    let here = came_over(s);
    let done = s.teamspeak.taken.is_some() && !running;
    let nothing = done && here.is_empty();
    let (headline, detail, again) = if nothing && problems.is_empty() {
        (
            format!("{name} has nothing to bring over"),
            "Fill in your name and server instead.".to_owned(),
            None,
        )
    } else if done {
        (
            format!("Your {name} settings are here"),
            here,
            (!problems.is_empty()).then_some("Try Again"),
        )
    } else {
        let too = if programs.contains(&Program::Three) {
            "Audio devices, talk mode, friends and blocked people"
        } else {
            "Audio devices and talk mode"
        };
        (
            format!("{name} is on this computer"),
            format!(
                "Bring over your name, servers and identities, and your servers know you as \
                 before. {too} come along."
            ),
            Some(if running {
                "Reading TeamSpeak…"
            } else if problems.is_empty() {
                "Use My TeamSpeak Settings"
            } else {
                "Try Again"
            }),
        )
    };
    let came = done && !nothing && again.is_none();
    let mark = came.then(|| icon(&icons::CHECK, 18.0).color(t.good));
    let words = col()
        .grow(1.0)
        .min_w(size::FORM_CONTROL)
        .gap(2.0)
        .child(text(headline).font(ty::BODY_STRONG).color(t.text))
        .children((!detail.is_empty()).then(|| faint(t, detail)))
        .children(
            (!problems.is_empty())
                .then(|| error_text(t, problems.join(" ")).key("teamspeak-problem")),
        );
    let import = again.map(|label| {
        button(
            t,
            "use-teamspeak",
            label,
            Some(&icons::DOWNLOAD),
            if done {
                Variant::Secondary
            } else {
                Variant::Primary
            },
            (!running).then_some(Message::TeamSpeak(Msg::TakeOver)),
        )
    });
    Some(
        card(t).key("teamspeak-offer").child(
            row()
                .w_full()
                .gap(12.0)
                .center_y()
                .flex_wrap()
                .children(mark.map(El::a11y_hidden))
                .child(words)
                .children(import),
        ),
    )
}

/// A field of the first step under its name, with what there is to say about it below.
fn named(t: &Theme, name: &str, fields: impl IntoIterator<Item = El>) -> El {
    col()
        .w_full()
        .gap(6.0)
        .child(text(name.to_owned()).font(ty::BODY_STRONG).color(t.text))
        .children(fields)
}

/// What people call you.
fn nickname(s: &App, t: &Theme, k: &Kit, problem: Option<El>) -> El {
    named(
        t,
        "Your nickname",
        std::iter::once(field(
            k,
            &s.ui.nickname,
            |s| &mut s.ui.nickname,
            "What others see",
            Some(Message::Nickname),
            Some(Message::SetupNameEntered),
        ))
        .chain(problem),
    )
}

/// The servers there are going to be: those saved already, those TeamSpeak has bookmarked, which
/// can be left out here, and one more by its address.
fn your_servers(s: &App, t: &Theme, k: &Kit, problem: Option<El>) -> El {
    let saved = (s.setup.servers.iter()).map(|server| {
        let address = &server.address;
        server_row(s, t, server.title(), address, None).key(format!("server-{address}"))
    });
    let new = (s.teamspeak.bookmarks().iter())
        .filter(|(_, bookmark)| s.server_before(&bookmark.address).is_none())
        .map(|(_, bookmark)| {
            let (title, address) = (bookmark.title(), &bookmark.address);
            let leave_out = icon_button(
                t,
                &format!("leave-out-{address}"),
                &icons::X,
                "Don't add this server",
                Variant::Ghost,
                Some(Message::TeamSpeak(Msg::LeaveOut(address.clone()))),
            )
            .label(format!("Don't add {title}"));
            server_row(s, t, title, address, Some(leave_out)).key(format!("bookmark-{address}"))
        });
    let all: Vec<El> = saved.chain(new).collect();
    let first = all.is_empty();
    // What one looks like, until there is one.
    let about = (first && (s.address.trim().is_empty() || problem.is_some()))
        .then(|| faint(t, "Such as voice.example.org. You can also add one later."));
    let address = field(
        k,
        &s.ui.address,
        |s| &mut s.ui.address,
        if first {
            "Address or invitation link"
        } else {
            "Another address or invitation link"
        },
        Some(Message::Address),
        Some(Message::SetupNext),
    );
    // Only one that is known already, as from an invitation: a server that has one asks for it.
    let password = s.setup_knows_password().then(|| {
        let remember = crate::secret::AVAILABLE.then(|| {
            super::modals::remember_password(
                k,
                s.setup_remembers(),
                Some(Message::SetupRemember),
                "setup-remember",
            )
            .pt(4.0)
        });
        named(
            t,
            "Server password",
            std::iter::once(field(
                k,
                &s.ui.password,
                |s| &mut s.ui.password,
                "Server password",
                Some(Message::Password),
                Some(Message::SetupNext),
            ))
            .chain(remember),
        )
        .key("setup-password")
    });
    let list = (!first).then(|| group(t, all).key("setup-servers"));
    let servers = named(
        t,
        if first { "Your server" } else { "Your servers" },
        list.into_iter()
            .chain(std::iter::once(address))
            .chain(problem)
            .chain(about),
    );
    col().w_full().gap(18.0).child(servers).children(password)
}

/// One of the servers there are going to be, and what can be done about that here.
fn server_row(s: &App, t: &Theme, title: &str, address: &str, action: Option<El>) -> El {
    let mut names = col().grow(1.0).min_w(0.0).gap(1.0).child(
        text(title.to_owned())
            .font(ty::BODY)
            .color(t.text)
            .truncate_fade(),
    );
    if title != address {
        names = names.child(
            text(address.to_owned())
                .font(ty::CAPTION)
                .color(t.faint)
                .truncate_fade(),
        );
    }
    row()
        .w_full()
        .min_h(44.0)
        .pl(size::CARD_PAD)
        .pr(size::GAP)
        .py(4.0)
        .gap(12.0)
        .center_y()
        .child(super::home::saved_tile(s, title, address))
        .child(names)
        .children(action)
}

/// Whether setup's account step has nothing left to do: signed in, past the identity.
fn signed_in(s: &App) -> bool {
    s.monster.session.is_some() && s.monster.gate.is_none()
}

/// The account's step: signing in, or that it worked.
fn account(s: &App, t: &Theme, k: &Kit) -> El {
    let step = col().w_full().gap(16.0);
    if signed_in(s) {
        let name = s
            .monster
            .me
            .as_ref()
            .map_or_else(String::new, |me| me.name.clone());
        let brought = match s.setup.from_account {
            FromAccount::NotAsked => None,
            FromAccount::Reading => Some("Getting your settings…".to_owned()),
            FromAccount::Came(0) => Some("Your settings are here.".to_owned()),
            FromAccount::Came(n) => Some(format!("Your settings and {} are here.", servers(n))),
            FromAccount::Empty => Some("It has no settings yet, so set things up here.".to_owned()),
            FromAccount::Failed => None,
        };
        let failed = s.setup.from_account == FromAccount::Failed;
        let done = card(t).key("setup-signed-in").max_w(SIGN_IN).child(
            row()
                .w_full()
                .gap(12.0)
                .center_y()
                .child(icon(&icons::CHECK, 18.0).color(t.good).a11y_hidden())
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(2.0)
                        .child(
                            text(format!("You're signed in as {name}"))
                                .font(ty::BODY_STRONG)
                                .color(t.text)
                                .wrap()
                                .wrap_anywhere(),
                        )
                        .children(brought.map(|brought| faint(t, brought)))
                        .children(failed.then(|| {
                            error_text(t, "Your settings couldn't be read.")
                                .key("setup-account-unread")
                        })),
                )
                .children(failed.then(|| {
                    button(
                        t,
                        "setup-read-account",
                        "Try Again",
                        None,
                        Variant::Secondary,
                        Some(Message::SetupReadAccount),
                    )
                    .shrink_by(0.0)
                })),
        );
        let choice = super::monster::sync_choice(s, t).map(|choice| choice.max_w(SIGN_IN));
        return step.child(done).children(choice);
    }
    // Once there is an account, what one is for goes without saying.
    let about = (s.monster.session.is_none() && !s.setup_account_first()).then(|| {
        super::widgets::body(
            t,
            "It keeps your settings, and what you track, on every computer you use.",
        )
    });
    let sign_in =
        (s.monster.gate.as_ref()).map(|gate| super::monster::sign_in(s, t, k, gate, true));
    step.children(about).children(sign_in)
}

/// How wide the account's form is.
const SIGN_IN: f32 = 460.0;

/// Room beside the column for the scroll bar, so what scrolls is as wide as what doesn't.
const GUTTER: f32 = 12.0;

fn stepper(t: &Theme, all: &[Step], step: Step) -> El {
    let at = all.iter().position(|item| *item == step).unwrap_or(0);
    let mut steps = row().w_full().gap(6.0);
    for (index, item) in all.iter().enumerate() {
        let reached = index <= at;
        steps = steps.child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(6.0)
                .label(format!(
                    "Step {} of {}: {}",
                    index + 1,
                    all.len(),
                    item.label()
                ))
                .child(
                    el().w_full()
                        .h(3.0)
                        .radius(1.5)
                        .fill(if reached { t.accent } else { t.wash(0.08) })
                        .motion(motion::SETTLE)
                        .a11y_hidden(),
                )
                .child(
                    text(format!("{}. {}", index + 1, item.label()))
                        .font(ty::CAPTION)
                        .color(if reached { t.accent } else { t.faint })
                        .truncate_fade()
                        .a11y_hidden(),
                ),
        );
    }
    steps
}

/// What the step is about, over its fields.
fn question(s: &App, step: Step) -> &'static str {
    match step {
        Step::Account if s.monster.session.is_some() => "Your Account",
        Step::Account if s.setup_account_first() => "Sign In",
        step => step.title(),
    }
}

pub fn view(s: &App, t: &Theme, k: &Kit, layer: &mut Vec<El>, step: Step) -> El {
    let steps = s.setup_steps();
    // The first step shows a problem right under the field it is with; the others above the
    // buttons.
    let start = step == Step::Start;
    let at_name = s.setup_name_refused();
    let problem = |here: bool| {
        s.onboarding_error
            .clone()
            .filter(|_| start && here)
            .map(|error| error_text(t, error).key("setup-error"))
    };
    let fields = match step {
        Step::Start => col()
            .w_full()
            .gap(18.0)
            .children(offer(s, t))
            .child(nickname(s, t, k, problem(at_name)))
            .child(your_servers(s, t, k, problem(!at_name))),
        Step::Permissions => settings::permissions(s, t),
        Step::Audio => settings::audio(s, t, k, layer),
        Step::Account => account(s, t, k),
    };
    let name = step.label();
    // Said once, to somebody new here.
    let heading = if start && !s.redoing_setup && !s.setup_account_first() {
        display(t, "Welcome to Flexspeak")
    } else {
        title(t, question(s, step))
    };
    let mut content = col()
        .w_full()
        .h_full()
        .gap(16.0)
        .child(
            col()
                .w_full()
                .px(GUTTER)
                .gap(16.0)
                .child(stepper(t, &steps, step))
                .child(
                    heading
                        .key(format!("step-title-{name}"))
                        .pt(8.0)
                        .transition(Transition::opacity().combined(Transition::offset(12.0, 0.0))),
                ),
        )
        .child(scroll_page(
            k,
            "setup-scroll",
            col()
                .key(format!("step-{name}"))
                .w_full()
                .px(GUTTER)
                .transition(Transition::opacity().combined(Transition::offset(16.0, 0.0)))
                .child(fields),
        ));
    if let Some(error) = s.onboarding_error.as_ref().filter(|_| !start) {
        content = content.child(
            error_text(t, error.clone())
                .key("setup-error")
                .px(GUTTER)
                .transition(Transition::opacity()),
        );
    }
    content = content.child(footer(s, t, &steps, step));
    // A setup assistant: the steps sit on the window itself, not on a floating card.
    col().w_full().h_full().padding(24.0).center().child(
        col()
            .key("setup")
            .w_full()
            .max_w(720.0 + 2.0 * GUTTER)
            .h_full()
            .max_h(680.0)
            .child(content),
    )
}

/// The way on: the same place on every step. On the account's it is only the main thing to do
/// once there is nothing left to do there, and somebody who came to sign in goes back instead.
fn way_on(s: &App, t: &Theme, last: bool, step: Step, message: Option<Message>) -> Option<El> {
    if s.setup_signing_in_first() {
        return None;
    }
    let on = if last { "Finish Setup" } else { "Continue" };
    let quiet = |key: &str, label: &str, help: &str| {
        button(t, key, label, None, Variant::Secondary, message.clone()).help(help.to_owned())
    };
    if step == Step::Account && signed_in(s) && super::monster::sync_question(s).is_some() {
        // Which settings to keep is asked above, and an answer to it is the way on.
        return Some(quiet("continue", on, "You can choose later in Settings"));
    }
    if step == Step::Account && !signed_in(s) {
        return Some(if s.monster.session.is_some() {
            // What is left of signing in has its own way on, which is the main one.
            quiet("continue", on, "You're signed in. The rest is in Settings")
        } else {
            quiet(
                "skip-account",
                "Skip",
                "You can add an account later in Settings",
            )
        });
    }
    // With TeamSpeak here, bringing it all over is the first thing to try.
    let offered = step == Step::Start
        && !installed(s).is_empty()
        && s.teamspeak.taken.is_none()
        && s.teamspeak.unread.is_empty()
        && s.nickname.trim().is_empty();
    let variant = if offered {
        Variant::Secondary
    } else {
        Variant::Primary
    };
    Some(button(t, "continue", on, None, variant, message).default_button())
}

/// Back, or on the first step the way to an account there is already, and the way on.
fn footer(s: &App, t: &Theme, steps: &[Step], step: Step) -> El {
    let busy = !s.idle()
        || s.permissions.pending.is_some()
        || s.taking_over()
        || s.setup.from_account == FromAccount::Reading;
    let press = |message: Message| (!busy).then_some(message);
    let before = if step.previous(steps).is_some() || s.setup_signing_in_first() {
        Some(button(
            t,
            "back",
            "Back",
            None,
            Variant::Secondary,
            press(Message::SetupBack),
        ))
    } else if s.setup_offers_sign_in() {
        Some(super::widgets::flush_start(
            button(
                t,
                "setup-sign-in",
                "Have an Account? Sign In",
                None,
                Variant::Ghost,
                press(Message::SetupSignIn),
            )
            .help("Your settings and servers come with it"),
        ))
    } else {
        None
    };
    row()
        .w_full()
        .px(GUTTER)
        .gap(12.0)
        .center_y()
        .children(before)
        // Why Back and Continue are greyed out, beside them.
        .children(
            s.loopback
                .then(|| muted(t, "Stop the microphone test to continue.").key("setup-busy")),
        )
        .child(el().grow(1.0))
        // Setup is saved by the account step, and what there is to do about that is on it.
        .children((s.redoing_setup && step != Step::Account).then(|| {
            button(
                t,
                "cancel-setup",
                "Cancel",
                None,
                Variant::Ghost,
                press(Message::CancelSetup),
            )
            .help("Keep your saved settings as they were")
        }))
        .children(way_on(
            s,
            t,
            steps.last() == Some(&step),
            step,
            press(Message::SetupNext),
        ))
}
