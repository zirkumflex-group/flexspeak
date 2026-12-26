//! First-run setup: a row of steps over one column, with fixed Back / Continue controls.

use rune::{El, Transition, Tx, col, el, icon, row, text};
use rune_kit::Kit;

use super::icons;
use super::settings;
use super::theme::{Theme, motion, size, ty};
use super::widgets::{
    Variant, button, card, error_text, faint, field, form_row, icon_button, muted, scroll_page,
    title,
};
use crate::onboarding::address_key;
use crate::teamspeak_app::{Msg, device_here, talk_here, talking_as};
use crate::transmission::Mode;
use crate::ts6_import::{Bookmark, Device, Imported, Program};
use crate::{App, Message, keyboard, onboarding::Step, shortcuts};

/// The TeamSpeak programs on this computer, the newer one first.
fn installed(s: &App) -> Vec<Program> {
    let mut programs: Vec<_> = (s.identities.teamspeak.iter())
        .map(|database| Program::of(database))
        .collect();
    programs.sort();
    programs.dedup();
    programs
}

/// The offer to bring settings over from the TeamSpeak on this computer, then how that went.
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
    let (headline, detail, again) = match &s.teamspeak.taken {
        Some(taken) if !running => {
            let came = |note: &Option<Result<String, String>>| matches!(note, Some(Ok(_)));
            if *taken == Imported::default()
                && !came(&s.teamspeak.identities)
                && !came(&s.contacts_note)
                && problems.is_empty()
            {
                (
                    format!("{name} has nothing to bring over"),
                    "Set things up here instead.".to_owned(),
                    None,
                )
            } else {
                // Friends and blocked people have no step of their own that shows them.
                let marked = match &s.contacts_note {
                    Some(Ok(marked)) => format!(" {marked}"),
                    _ => String::new(),
                };
                (
                    format!("{name} settings carried over"),
                    format!("The next steps show what came across.{marked}"),
                    (!problems.is_empty()).then_some("Try Again".to_owned()),
                )
            }
        }
        _ => {
            let found = if programs.len() > 1 {
                "TeamSpeak 6 and 3"
            } else {
                name
            };
            let people = if programs.contains(&Program::Three) {
                "audio devices, talk mode, friends and blocked people"
            } else {
                "audio devices and talk mode"
            };
            (
                format!("{found} found on this computer"),
                format!(
                    "Brings over your name, identities, servers, {people}, but no passwords or \
                     shortcuts."
                ),
                Some(if running {
                    "Importing…".to_owned()
                } else if problems.is_empty() {
                    format!("Use {name} Settings")
                } else {
                    "Try Again".to_owned()
                }),
            )
        }
    };
    let words = col()
        .grow(1.0)
        .min_w(0.0)
        .gap(2.0)
        .child(text(headline).font(ty::BODY_STRONG).color(t.text))
        .child(faint(t, detail))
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
            if s.teamspeak.taken.is_some() {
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
                .child(words)
                .children(import),
        ),
    )
}

/// What came over from one program, under its name.
fn from_program(t: &Theme, program: Program, says: &str, rows: Vec<El>) -> Option<El> {
    if rows.is_empty() {
        return None;
    }
    Some(
        col()
            .key(format!("from-{program:?}"))
            .w_full()
            .gap(6.0)
            .child(faint(t, format!("From {}{says}", program.name())))
            .children(rows),
    )
}

/// One value TeamSpeak has that isn't in use here, with what can be done about it.
fn carried(t: &Theme, key: &str, value: impl Into<String>, end: El) -> El {
    row()
        .key(format!("carried-{key}"))
        .w_full()
        .min_h(size::CONTROL)
        .gap(size::GAP)
        .center_y()
        .child(
            text(value.into())
                .font(ty::BODY)
                .color(t.text)
                .wrap()
                .grow(1.0)
                .min_w(0.0),
        )
        .child(end)
}

fn use_button(t: &Theme, key: &str, what: &str, apply: Option<Message>) -> El {
    button(
        t,
        &format!("use-carried-{key}"),
        "Use",
        None,
        Variant::Secondary,
        apply,
    )
    .label(format!("Use {what}"))
}

/// The name TeamSpeak has for you, once another one is typed here.
fn carried_name(s: &App, t: &Theme) -> Option<El> {
    let (program, name) = s.teamspeak.taken.as_ref()?.nickname.as_ref()?;
    if s.nickname.trim() == name {
        return None;
    }
    let apply = use_button(t, "name", name, Some(Message::Nickname(name.clone())));
    from_program(t, *program, "", vec![carried(t, "name", name, apply)])
}

/// The bookmarks TeamSpeak has. All are added unless they are left out here; one of them is the
/// server the fields above are about. Those saved already are only counted.
fn bookmarks(s: &App, t: &Theme) -> Vec<El> {
    let all = s.teamspeak.bookmarks();
    let new = |bookmark: &Bookmark| s.server_before(&bookmark.address).is_none();
    let first = address_key(&s.address);
    let mut groups: Vec<El> = [Program::Six, Program::Three]
        .into_iter()
        .filter_map(|program| {
            let rows: Vec<_> = all
                .iter()
                .filter(|(from, bookmark)| *from == program && new(bookmark))
                .map(|(_, bookmark)| bookmark_row(t, bookmark, bookmark.address == first))
                .collect();
            let says = match rows.len() {
                1 => " · this one is added",
                _ => " · all of these are added",
            };
            from_program(t, program, says, rows)
        })
        .collect();
    let saved = all.iter().filter(|(_, bookmark)| !new(bookmark)).count();
    if saved > 0 {
        // Those left out aren't, so it says how many are, and not that every one is.
        let more = match (groups.is_empty(), saved) {
            (true, 1) => "1 server from TeamSpeak is saved here already.".to_owned(),
            (true, _) => format!("{saved} servers from TeamSpeak are saved here already."),
            (false, 1) => "1 more is saved here already.".to_owned(),
            (false, _) => format!("{saved} more are saved here already."),
        };
        groups.push(faint(t, more).key("bookmarks-saved"));
    }
    groups
}

/// A bookmark's name with its address in `faint` behind it, or only the address without one.
/// A name gets at most `widest`, so that an address has room beside even the longest.
fn bookmark_words(t: &Theme, bookmark: &Bookmark, widest: f32) -> El {
    let named = !bookmark.name.is_empty();
    let title = text(bookmark.title().to_owned())
        .font(ty::BODY)
        .color(t.text)
        .truncate_fade();
    row()
        .grow(1.0)
        .min_w(0.0)
        .gap(size::GAP)
        .center_y()
        .child(if named { title.max_w(widest) } else { title })
        .children(named.then(|| {
            text(bookmark.address.clone())
                .font(ty::SMALL)
                .color(t.faint)
                .truncate_fade()
                .grow(1.0)
                .min_w(0.0)
        }))
}

fn bookmark_row(t: &Theme, bookmark: &Bookmark, first: bool) -> El {
    let address = &bookmark.address;
    let title = bookmark.title();
    let line = row()
        .key(format!("bookmark-{address}"))
        .w_full()
        .h(size::CONTROL)
        .gap(size::GAP)
        .center_y()
        .child(bookmark_words(t, bookmark, 260.0));
    if first {
        // The word ends where the other rows' buttons do.
        return line
            .child(faint(t, "First"))
            .child(el().w(size::ICON_BUTTON));
    }
    line.child(
        button(
            t,
            &format!("first-{address}"),
            "Put First",
            None,
            Variant::Secondary,
            Some(Message::Address(address.clone())),
        )
        .label(format!("Put {title} first")),
    )
    .child(
        icon_button(
            t,
            &format!("leave-out-{address}"),
            &icons::X,
            "Don't add this server",
            Variant::Ghost,
            Some(Message::TeamSpeak(Msg::LeaveOut(address.clone()))),
        )
        .label(format!("Don't add {title}")),
    )
}

/// The devices and the way of talking TeamSpeak has, where they aren't what is chosen here: a
/// device that isn't connected, or a choice changed since. Push to talk also says which key it
/// has here, as TeamSpeak's own doesn't come over.
fn carried_audio(s: &App, t: &Theme) -> Vec<El> {
    let Some(taken) = &s.teamspeak.taken else {
        return Vec::new();
    };
    let free = s.idle();
    let mut rows: Vec<(Program, El)> = Vec::new();
    type Choose = fn(Option<crate::audio::DeviceChoice>) -> Message;
    let devices = &s.devices;
    let sides: [(&str, &str, _, _, _, Choose); 2] = [
        (
            "input",
            "Microphone",
            &taken.input,
            &devices.inputs,
            &s.input,
            Message::Input,
        ),
        (
            "output",
            "Output",
            &taken.output,
            &devices.outputs,
            &s.output,
            Message::Output,
        ),
    ];
    for (key, label, wanted, devices, chosen, choose) in sides {
        let Some((program, wanted)) = wanted else {
            continue;
        };
        let here = device_here(wanted, devices);
        if here.as_ref() == Some(chosen) {
            continue;
        }
        let name = match wanted {
            Device::Default => "System default",
            Device::Named(name) => name,
        };
        let end = match here {
            Some(device) => use_button(t, key, name, free.then(|| choose(device))),
            None => faint(t, "Not connected"),
        };
        rows.push((*program, carried(t, key, device_line(label, name), end)));
    }
    if let Some((program, talk)) = talk_here(taken) {
        let settings = talking_as(talk, s.transmission);
        let words = match talk.mode {
            Mode::PushToTalk if talk.release_ms == 0 => "Push to talk, no release delay".to_owned(),
            Mode::PushToTalk => format!("Push to talk, {} ms release", talk.release_ms),
            mode => mode.to_string(),
        };
        if settings != s.transmission {
            let apply = free.then_some(Message::Transmission(settings));
            let apply = use_button(t, "talk", &words, apply);
            rows.push((program, carried(t, "talk", words, apply)));
        } else if talk.mode == Mode::PushToTalk && shortcuts::supported() {
            rows.extend(key_row(s, t, words).map(|row| (program, row)));
        }
    }
    [Program::Six, Program::Three]
        .into_iter()
        .filter_map(|program| {
            let (own, others) = std::mem::take(&mut rows)
                .into_iter()
                .partition(|(from, _)| *from == program);
            rows = others;
            let own: Vec<_> = own.into_iter().map(|(_, row)| row).collect();
            from_program(t, program, "", own)
        })
        .collect()
}

/// Says which key push to talk has here, until one is chosen.
fn key_row(s: &App, t: &Theme, words: String) -> Option<El> {
    let key = s.keybind_draft.push_to_talk.trim();
    if !key.is_empty() && key != shortcuts::Keybinds::default().push_to_talk {
        return None;
    }
    let words = if key.is_empty() {
        format!("{words}. It has no key yet.")
    } else {
        format!("{words}. Its key here is {}.", keyboard::in_words(key))
    };
    let binding = shortcuts::Binding::PushToTalk;
    let recording = (s.key_capture.as_ref()).is_some_and(|capture| capture.binding == binding);
    let mut change = button(
        t,
        "change-carried-key",
        "Change",
        None,
        Variant::Secondary,
        (!recording).then_some(Message::RecordShortcut(binding)),
    );
    if !recording {
        // The key's own row takes the new one, and may be out of sight.
        change = change.on_press(move |s: &mut App, tx: &mut Tx| {
            super::dispatch(s, tx, Message::RecordShortcut(binding));
            tx.scroll_into_view("transmission-ptt-key");
        });
    }
    Some(carried(t, "talk", words, change))
}

/// What a device is for and its name. Windows calls most microphones "Microphone (…)", which
/// says it already.
fn device_line(label: &str, name: &str) -> String {
    let start = name.get(..label.len());
    if start.is_some_and(|start| start.eq_ignore_ascii_case(label)) {
        name.to_owned()
    } else {
        format!("{label}: {name}")
    }
}

/// Whether setup's account step has nothing left to do: signed in, past the identity.
fn signed_in(s: &App) -> bool {
    s.monster.session.is_some() && s.monster.gate.is_none()
}

/// The last step: signing in, or that it worked.
fn account(s: &App, t: &Theme, k: &Kit) -> El {
    let step = col().w_full().gap(16.0);
    if signed_in(s) {
        let name = s
            .monster
            .me
            .as_ref()
            .map_or_else(String::new, |me| me.name.clone());
        let done = card(t).key("setup-signed-in").max_w(460.0).child(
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
                        .child(text("You're signed in").font(ty::BODY_STRONG).color(t.text))
                        .child(faint(t, name).truncate_fade()),
                ),
        );
        let choice = super::monster::sync_choice(s, t).map(|choice| choice.max_w(460.0));
        return step.child(done).children(choice);
    }
    // Once there is an account, what one is for goes without saying.
    let about = s.monster.session.is_none().then(|| {
        super::widgets::body(
            t,
            "It keeps your settings and caffeine tracking on every computer you use.",
        )
    });
    let sign_in =
        (s.monster.gate.as_ref()).map(|gate| super::monster::sign_in(s, t, k, gate, true));
    step.children(about).children(sign_in)
}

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

/// What the step asks, over its fields.
fn question(s: &App, step: Step) -> &'static str {
    if step == Step::Account && s.monster.session.is_some() {
        "Your account"
    } else {
        step.title()
    }
}

/// The server's address and password, who you are there, and the servers that came over.
fn server(s: &App, t: &Theme, k: &Kit, layer: &mut Vec<El>, problem: Option<El>) -> El {
    let password = col()
        .w_full()
        .gap(10.0)
        .child(field(
            k,
            &s.ui.password,
            |s| &mut s.ui.password,
            "Server password, if it has one",
            Some(Message::Password),
            Some(Message::SetupNext),
        ))
        .children(crate::secret::AVAILABLE.then(|| {
            super::modals::remember_password(
                k,
                s.setup_remembers(),
                Some(Message::SetupRemember),
                "setup-remember",
            )
        }));
    let identity = settings::identity_field(
        s,
        t,
        k,
        &s.identity_in_setup(),
        true,
        size::FORM_CONTROL,
        layer,
    );
    col()
        .w_full()
        .gap(14.0)
        .child(field(
            k,
            &s.ui.address,
            |s| &mut s.ui.address,
            "voice.example.org:9987",
            Some(Message::Address),
            Some(Message::SetupNext),
        ))
        .children(problem)
        .child(password)
        .children(
            identity
                .map(|field| form_row(t, "Identity", Some(settings::IDENTITY_HELP), field).px(0.0)),
        )
        .children(bookmarks(s, t))
}

pub fn view(s: &App, t: &Theme, k: &Kit, layer: &mut Vec<El>, step: Step) -> El {
    let steps = s.setup_steps();
    let busy = !s.idle() || s.permissions.pending.is_some() || s.taking_over();
    // A step with a field shows its problem right under it; the others above the buttons.
    let fielded = matches!(step, Step::Username | Step::Server);
    let field_error = || {
        s.onboarding_error
            .clone()
            .filter(|_| fielded)
            .map(|error| error_text(t, error).key("setup-error"))
    };
    let fields = match step {
        Step::Username => col()
            .w_full()
            .gap(14.0)
            .child(field(
                k,
                &s.ui.nickname,
                |s| &mut s.ui.nickname,
                "Nickname",
                Some(Message::Nickname),
                Some(Message::SetupNext),
            ))
            .children(field_error())
            .children(carried_name(s, t)),
        Step::Server => server(s, t, k, layer, field_error()),
        Step::Permissions => settings::permissions(s, t),
        Step::Devices => col()
            .w_full()
            .gap(16.0)
            .children(carried_audio(s, t))
            .child(settings::audio(s, t, k, layer)),
        Step::Chat => super::chat::layout_choice(s, t, k),
        Step::Hotkeys => settings::shortcut_settings(s, t, k),
        Step::Account => account(s, t, k),
    };
    // Said once, to somebody new here.
    let welcome = step == Step::Username && !s.redoing_setup;
    let name = step.label();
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
                .children(
                    welcome.then(|| super::widgets::display(t, "Welcome to Flexspeak").pt(8.0)),
                )
                .children(offer(s, t).filter(|_| step == Step::Username))
                .child(
                    title(t, question(s, step))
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
    if let Some(error) = s.onboarding_error.as_ref().filter(|_| !fielded) {
        content = content.child(
            error_text(t, error.clone())
                .key("setup-error")
                .px(GUTTER)
                .transition(Transition::opacity()),
        );
    }
    content = content.child(footer(s, t, &steps, step, busy));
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

/// Back, and the way on: the same place on every step.
fn footer(s: &App, t: &Theme, steps: &[Step], step: Step, busy: bool) -> El {
    let press = |message: Message| (!busy).then_some(message);
    let on = if step == Step::Account && signed_in(s) && super::monster::sync_question(s).is_some()
    {
        // Which settings to keep is asked above, and an answer to it is the way on.
        button(
            t,
            "continue",
            "Finish Setup",
            None,
            Variant::Secondary,
            press(Message::SetupNext),
        )
        .help("You can choose later in Settings")
    } else if step != Step::Account || signed_in(s) {
        let last = steps.last() == Some(&step);
        button(
            t,
            "continue",
            if last { "Finish Setup" } else { "Continue" },
            None,
            Variant::Primary,
            press(Message::SetupNext),
        )
        .default_button()
    } else if s.monster.session.is_some() {
        // What is left of signing in has its own way on, which is the main one.
        button(
            t,
            "continue",
            "Finish Setup",
            None,
            Variant::Secondary,
            press(Message::SetupNext),
        )
        .help("You're signed in. The rest is in Settings")
    } else {
        button(
            t,
            "skip-account",
            "Skip",
            None,
            Variant::Secondary,
            press(Message::SetupNext),
        )
        .help("You can add an account later in Settings")
    };
    row()
        .w_full()
        .px(GUTTER)
        .gap(12.0)
        .center_y()
        .child(button(
            t,
            "back",
            "Back",
            None,
            Variant::Secondary,
            press(Message::SetupBack).filter(|_| step.previous(steps).is_some()),
        ))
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
        .child(on)
}
