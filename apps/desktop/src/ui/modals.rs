//! Dialogs that ask for something: a channel password, a poke, a kick or ban, a volume. They are
//! Rune modals: the window behind them is inert, Tab stays inside, Escape closes them and Return
//! presses the default button. Problems never open one; they go to the notice strip.

use rune::{El, col, el, icon, row, text};
use rune_kit::{Checkbox, Dialog, Kit};

use super::UserVolumeTarget;
use super::icons;
use super::theme::{Theme, size, ty};
use super::widgets::{
    Range, Variant, button, choice_of_words, error_text, faint, field, muted, slider_with_home,
    title_with, with_figure,
};
use crate::client::Moderation;
use crate::hub::SessionId;
use crate::monster::{Flavour, flavours};
use crate::{App, CutOff, Message, ModerationDraft, Poke, PokeDraft, ServerPasswordPrompt};

/// Offers to copy a release that runs from Downloads or a disk image to where apps live.
fn install(s: &App, t: &Theme, k: &Kit, layer: &mut Vec<El>, offer: &crate::install::Offer) {
    let body = col()
        .w_full()
        .px(16.0)
        .pb(16.0)
        .gap(12.0)
        .child(
            text(
                "This copy runs from outside the apps folder. Installing keeps it and its updates in \
                 one place. Your settings stay as they are.",
            )
            .font(ty::BODY)
            .color(t.text)
            .w_full()
            .wrap(),
        )
        .child(path_line(t, "From", &offer.from))
        .child(path_line(t, "To", &offer.to))
        .child(
            row()
                .w_full()
                .gap(size::GAP)
                .center_y()
                .child(
                    Checkbox::new(s.install_remember)
                        .label("Don't ask again")
                        .disabled(s.installing)
                        .on_toggle_tx(|s: &mut App, tx| {
                            let remember = !s.install_remember;
                            super::dispatch(s, tx, Message::InstallRemember(remember));
                        })
                        .build(k)
                        .key("never-install"),
                )
                .child(el().grow(1.0))
                .child(button(
                    t,
                    "not-now",
                    "Not Now",
                    None,
                    Variant::Secondary,
                    (!s.installing).then_some(Message::DeclineInstall(s.install_remember)),
                ))
                .child(
                    button(
                        t,
                        "install",
                        if s.installing {
                            "Installing…"
                        } else {
                            "Install & Reopen"
                        },
                        Some(&icons::DOWNLOAD),
                        Variant::Primary,
                        (!s.installing).then_some(Message::Install),
                    )
                    .default_button(),
                ),
        );
    Dialog::new("install", "Install Flexspeak?")
        .open(true)
        .fit()
        .width(500.0)
        .on_close(|s: &mut App| {
            if !s.installing {
                s.install_prompt = false;
            }
        })
        .child(body)
        .build(k, layer);
}

/// Remember Password, for the server password prompt, the Add/Edit Server dialog and setup. Shown
/// only where `crate::secret` can seal passwords; `None` disables it.
pub(super) fn remember_password(
    k: &Kit,
    on: bool,
    toggle: Option<fn(bool) -> Message>,
    key: &str,
) -> El {
    let mut remember = Checkbox::new(on)
        .label("Remember password")
        .disabled(toggle.is_none());
    if let Some(toggle) = toggle {
        remember = remember.on_toggle_tx(move |s: &mut App, tx| {
            super::dispatch(s, tx, toggle(!on));
        });
    }
    remember
        .build(k)
        .key(key)
        .help("Saved in the settings file, sealed so only your Windows account can read it")
}

/// Asks for a server's password after the server refused the one it was given.
fn server_password(
    s: &App,
    t: &Theme,
    k: &Kit,
    layer: &mut Vec<El>,
    prompt: &ServerPasswordPrompt,
) {
    let mut body = col().w_full().px(16.0).pb(16.0).gap(10.0).child(field(
        k,
        &s.ui.prompt_password,
        |s| &mut s.ui.prompt_password,
        "Server password",
        Some(Message::PromptPassword),
        Some(Message::SubmitPromptPassword),
    ));
    if let Some(error) = &prompt.error {
        body = body.child(error_text(t, error.clone()).key("server-password-error"));
    }
    if crate::secret::AVAILABLE {
        body = body.child(remember_password(
            k,
            prompt.remember,
            Some(Message::PromptRemember),
            "prompt-remember",
        ));
    }
    body = body.child(
        row()
            .w_full()
            .gap(size::GAP)
            .pt(4.0)
            .child(el().grow(1.0))
            .child(button(
                t,
                "cancel-server-password",
                "Cancel",
                None,
                Variant::Secondary,
                Some(Message::CancelPromptPassword),
            ))
            .child(
                button(
                    t,
                    "submit-server-password",
                    "Connect",
                    Some(&icons::CONNECT),
                    Variant::Primary,
                    Some(Message::SubmitPromptPassword),
                )
                .default_button(),
            ),
    );
    Dialog::new(
        "server-password",
        title_with(&format!("Connect to {}", prompt.title)),
    )
    .open(true)
    .fit()
    .width(400.0)
    .on_close(|s: &mut App| {
        let task = s.update(Message::CancelPromptPassword);
        drop(task);
        s.sync_fields();
    })
    .child(body)
    .build(k, layer);
}

/// Your streams, in the questions asked before leaving.
fn your_streams(count: usize) -> &'static str {
    if count > 1 {
        "your streams"
    } else {
        "your stream"
    }
}

/// What those questions say of files that wouldn't get through, a sentence for each direction.
pub(super) fn files_on_their_way(cut: CutOff) -> impl Iterator<Item = String> {
    [(cut.sending, "sent"), (cut.saving, "downloaded")]
        .into_iter()
        .filter_map(|(count, being)| match count {
            0 => None,
            1 => Some(format!("1 file is still being {being}.")),
            count => Some(format!("{count} files are still being {being}.")),
        })
}

/// What leaving does, a sentence to a line.
fn sentences(t: &Theme, said: impl Iterator<Item = String>) -> El {
    let line = |said| {
        let words = text(said).font(ty::BODY).color(t.text).w_full();
        words.wrap().wrap_anywhere()
    };
    col().w_full().gap(4.0).children(said.map(line))
}

/// What quitting takes you away from, for the question that is asked each time.
fn leaving_everything(s: &App, cut: CutOff) -> (&'static str, String) {
    let staying = s.sessions.iter().filter(|session| !session.stopping);
    let (on, tried): (Vec<_>, Vec<_>) =
        staying.partition(|session| session.connected || session.reconnecting);
    if cut.streams > 0 {
        let streams = your_streams(cut.streams);
        (
            "You're live",
            format!("Quitting disconnects you and ends {streams}."),
        )
    } else if on.is_empty() {
        // One that never got through is nothing you'd be disconnected from.
        let which = match tried.as_slice() {
            [server] => server.title().to_owned(),
            servers => format!("{} servers", servers.len()),
        };
        (
            "Still connecting",
            format!("Quitting stops connecting to {which}."),
        )
    } else {
        let which = match on.as_slice() {
            [server] => server.title().to_owned(),
            servers => format!("all {} servers", servers.len()),
        };
        (
            "Still connected",
            format!("Quitting disconnects you from {which}."),
        )
    }
}

/// Asked before quitting while files are on their way, or each time if the close button is set
/// to: hide to the tray and stay, or leave every server and quit.
fn close_prompt(s: &App, t: &Theme, k: &Kit, layer: &mut Vec<El>) {
    use crate::settings::CloseButton;
    let cut = s.cut_off(None);
    let each_time = s.close_button() == CloseButton::Ask && s.any_server();
    let (title, leaving) = if each_time {
        let (title, leaving) = leaving_everything(s, cut);
        (title, Some(leaving))
    } else {
        let title = match (cut.sending > 0, cut.saving > 0) {
            (true, false) => "Stop sending and quit?",
            (false, true) => "Stop downloading and quit?",
            (true, true) => "Stop the transfers and quit?",
            // They got through while it asks.
            (false, false) => "Quit Flexspeak?",
        };
        (title, None)
    };
    let detail = || leaving.into_iter().chain(files_on_their_way(cut));
    let remember = each_time.then(|| {
        Checkbox::new(s.close_remember)
            .label("Don't ask again")
            .on_toggle_tx(|s: &mut App, tx| {
                let remember = !s.close_remember;
                super::dispatch(s, tx, Message::CloseRemember(remember));
            })
            .build(k)
    });
    let mut actions = row()
        .w_full()
        .gap(size::GAP)
        .center_y()
        .children(remember)
        .child(el().grow(1.0))
        .child(button(
            t,
            "close-cancel",
            "Cancel",
            None,
            Variant::Secondary,
            Some(Message::CloseChoice(None)),
        ));
    let tray = s.tray_available();
    let quit = button(
        t,
        "close-quit",
        "Quit",
        None,
        if tray {
            Variant::Secondary
        } else {
            Variant::Danger
        },
        Some(Message::CloseChoice(Some(CloseButton::Quit))),
    );
    // What Return does stands at the end, as in every dialog.
    actions = if tray {
        actions.child(quit).child(
            button(
                t,
                "close-hide",
                "Hide to Tray",
                None,
                Variant::Primary,
                Some(Message::CloseChoice(Some(CloseButton::HideToTray))),
            )
            .default_button(),
        )
    } else {
        actions.child(quit.default_button())
    };
    let body = col()
        .w_full()
        .px(16.0)
        .pb(16.0)
        .gap(14.0)
        .children((each_time || cut.files()).then(|| sentences(t, detail())))
        .child(actions);
    Dialog::new("close-prompt", title)
        .open(true)
        .fit()
        .width(440.0)
        .on_close(|s: &mut App| s.close_prompt = false)
        .child(body)
        .build(k, layer);
}

/// Disconnect while you share live or files are still being sent: leaving ends the one for
/// everyone watching, and stops the others.
fn disconnect_prompt(s: &App, id: SessionId, t: &Theme, k: &Kit, layer: &mut Vec<El>) {
    let cut = s.cut_off(Some(id));
    let streams = (cut.streams > 0).then(|| {
        let watched = if cut.streams > 1 { "them" } else { "it" };
        let streams = your_streams(cut.streams);
        format!("Disconnecting ends {streams} for everyone watching {watched}.")
    });
    // Both may be over by now, while it still asks.
    let detail = streams.into_iter().chain(files_on_their_way(cut));
    let body = col()
        .w_full()
        .px(16.0)
        .pb(16.0)
        .gap(14.0)
        .children(cut.any().then(|| sentences(t, detail)))
        .child(
            row()
                .w_full()
                .gap(size::GAP)
                .child(el().grow(1.0))
                .child(button(
                    t,
                    "disconnect-cancel",
                    "Cancel",
                    None,
                    Variant::Secondary,
                    Some(Message::ConfirmDisconnect(false)),
                ))
                .child(
                    button(
                        t,
                        "disconnect-confirm",
                        "Disconnect",
                        None,
                        Variant::Danger,
                        Some(Message::ConfirmDisconnect(true)),
                    )
                    .default_button(),
                ),
        );
    let name = (s.session(id)).map_or("the server", crate::ServerSession::title);
    let ending = if cut.streams > 0 {
        Some("sharing")
    } else {
        cut.files().then_some("sending")
    };
    let title = match ending {
        Some(ending) if s.rail_sessions().count() > 1 => {
            format!("Stop {ending} and leave {name}?")
        }
        Some(ending) => format!("Stop {ending} and disconnect?"),
        None => format!("Disconnect from {name}?"),
    };
    Dialog::new("disconnect-prompt", title_with(&title))
        .open(true)
        .fit()
        .width(420.0)
        .on_close(|s: &mut App| s.disconnect_prompt = None)
        .child(body)
        .build(k, layer);
}

/// A flavour picked on the Monster page: a can, once added, can't be taken back.
fn add_can_prompt(
    s: &App,
    t: &Theme,
    k: &Kit,
    layer: &mut Vec<El>,
    (index, flavour): (usize, &Flavour),
) {
    // Where this can would put sleep-ready, beside where it is now, as the chart reckons it.
    let now = super::monster::this_minute();
    let sleep = crate::monster::CAFFEINE_SLEEP_MG as f32;
    let own = s.own_caffeine(now);
    let before = own.falls_below(sleep, now);
    let after = own.and_opened(now).falls_below(sleep, now);
    let line = |glyph: &'static rune::Icon, line: String| {
        row()
            .w_full()
            .gap(10.0)
            .items_start()
            .child(
                el().h(18.0)
                    .center()
                    .child(icon(glyph, 14.0).color(t.muted).a11y_hidden()),
            )
            .child(
                text(line)
                    .font(ty::BODY)
                    .color(t.text)
                    .grow(1.0)
                    .min_w(0.0)
                    .wrap(),
            )
    };
    let pushed = after.map(|at| {
        let clock = |at| super::monster::clock(at, now);
        line(
            &icons::MOON,
            match before {
                Some(was) if at - was >= 60 => {
                    format!("Sleep-ready at {} instead of {}.", clock(at), clock(was))
                }
                Some(_) => format!("Sleep-ready at {}, as without it.", clock(at)),
                None => format!("Sleep-ready at {} instead of now.", clock(at)),
            },
        )
        .key("add-can-sleep")
    });
    let had = s
        .monster
        .cans
        .iter()
        .filter(|can| can.flavour_index() == index)
        .count();
    // Which one it is can't be said before the others are known.
    let which = (!s.monster.unread()).then(|| {
        if had == 0 {
            format!("Your first {}.", flavour.name)
        } else {
            format!(
                "Your {} {}.",
                super::monster::ordinal(had + 1),
                flavour.name
            )
        }
    });
    let reduced = s.ui.reduced_motion;
    let can = super::monster::cards::cabinet()
        .size(128.0, 168.0)
        .center()
        .child(super::monster::cards::flavour_can(index, 138.0, !reduced));
    let words = col()
        .grow(1.0)
        .min_w(0.0)
        .gap(10.0)
        .children(which.map(|which| line(&icons::CAN, which).key("add-can-which")))
        .children(pushed)
        .child(line(
            &icons::INFO,
            "It's saved with the time it is now, and can't be removed again.".to_owned(),
        ))
        .child(el().grow(1.0))
        .child(
            row()
                .w_full()
                .gap(size::GAP)
                .justify_end()
                .child(button(
                    t,
                    "add-can-cancel",
                    "Cancel",
                    None,
                    Variant::Secondary,
                    Some(Message::MonsterConfirm(None)),
                ))
                .child(
                    button(
                        t,
                        "add-can-confirm",
                        "Add and Open",
                        None,
                        Variant::Primary,
                        Some(Message::MonsterAdd(index)),
                    )
                    .default_button(),
                ),
        );
    let body = row()
        .w_full()
        .px(16.0)
        .pb(16.0)
        .gap(18.0)
        .child(can)
        .child(words);
    Dialog::new("add-can-prompt", format!("Add a can of {}?", flavour.name))
        .open(true)
        .fit()
        .width(480.0)
        .on_close(|s: &mut App| s.monster.confirming = None)
        .child(body)
        .build(k, layer);
}

fn path_line(t: &Theme, label: &str, path: &std::path::Path) -> El {
    row()
        .w_full()
        .gap(8.0)
        .child(muted(t, label.to_owned()).w(40.0))
        .child(
            text(path.display().to_string())
                .font(ty::NUMERIC)
                .color(t.muted)
                .grow(1.0)
                .min_w(0.0)
                .wrap()
                .selectable(true),
        )
}

/// Writing a poke: an optional short message, sent with Return.
const USER_VOLUME: Range = Range {
    min: 0,
    max: crate::settings::UserAudio::MAX_PERCENT as i32,
    step: 1,
    key_step: 5,
};

/// One person's volume, for you alone. Their voice is amplified above 100%. While voices are
/// evened out, it also leaves this person out of that, for a music bot that wasn't recognised.
fn user_volume(s: &App, t: &Theme, k: &Kit, layer: &mut Vec<El>, target: &UserVolumeTarget) {
    let audio = s.user_audio(&target.uid);
    let percent = audio.volume_percent;
    let even_out = s.even_out_voices.then(|| {
        let on = audio.even_out;
        Checkbox::new(on)
            .label("Even out with everyone else")
            .on_toggle_tx(move |s: &mut App, tx| {
                super::dispatch(s, tx, Message::UserEvenOut(!on));
            })
            .build(k)
            .key("user-even-out")
            .help("Turn off for a music bot, so it stays as quiet as it was set")
    });
    let body = col()
        .w_full()
        .px(16.0)
        .pb(16.0)
        .gap(12.0)
        .child(with_figure(
            t,
            slider_with_home(
                t,
                "user-volume",
                "Volume",
                i32::from(percent),
                format!("{percent}%"),
                USER_VOLUME,
                Some(100),
                |s: &App| {
                    s.ui.user_volume.as_ref().map_or(100, |target| {
                        i32::from(s.user_audio(&target.uid).volume_percent)
                    })
                },
                |value| Message::UserVolume(value.clamp(0, USER_VOLUME.max) as u16),
            ),
            format!("{percent}%"),
        ))
        .children(even_out)
        .child(
            row()
                .w_full()
                .gap(size::GAP)
                .justify_end()
                .child(button(
                    t,
                    "reset-user-volume",
                    "Reset",
                    None,
                    Variant::Secondary,
                    (percent != 100).then_some(Message::UserVolume(100)),
                ))
                .child(
                    button(
                        t,
                        "close-user-volume",
                        "Done",
                        None,
                        Variant::Primary,
                        Some(Message::CloseUserVolume),
                    )
                    .default_button(),
                ),
        );
    Dialog::new(
        "user-volume-dialog",
        title_with(&format!("Volume for {}", target.name)),
    )
    .open(true)
    .fit()
    .width(380.0)
    .on_close(|s: &mut App| {
        let _ = s.update(Message::CloseUserVolume);
        s.sync_fields();
    })
    .child(body)
    .build(k, layer);
}

fn poke(s: &App, t: &Theme, k: &Kit, layer: &mut Vec<El>, draft: &PokeDraft) {
    let length = draft.message.chars().count();
    let body = col()
        .w_full()
        .px(16.0)
        .pb(16.0)
        .gap(12.0)
        .child(field(
            k,
            &s.ui.poke_message,
            |s| &mut s.ui.poke_message,
            "Message (optional)",
            Some(Message::PokeText),
            Some(Message::SubmitPoke),
        ))
        .child(
            row()
                .w_full()
                .gap(size::GAP)
                .center_y()
                .child(faint(t, format!("{length} / 100")).grow(1.0))
                .child(button(
                    t,
                    "cancel-poke",
                    "Cancel",
                    None,
                    Variant::Secondary,
                    Some(Message::CancelPoke),
                ))
                .child(
                    button(
                        t,
                        "send-poke",
                        "Poke",
                        Some(&icons::POKE),
                        Variant::Primary,
                        Some(Message::SubmitPoke),
                    )
                    .default_button(),
                ),
        );
    Dialog::new("poke", title_with(&format!("Poke {}", draft.names())))
        .open(true)
        .fit()
        .width(420.0)
        .on_close(|s: &mut App| {
            let _ = s.update(Message::CancelPoke);
            s.sync_fields();
        })
        .child(body)
        .build(k, layer);
}

/// Asks for the message to go away with on the server on screen.
fn away(s: &App, t: &Theme, k: &Kit, layer: &mut Vec<El>, message: &str) {
    let length = message.chars().count();
    let body = col()
        .w_full()
        .px(16.0)
        .pb(16.0)
        .gap(12.0)
        .child(field(
            k,
            &s.ui.away_message,
            |s| &mut s.ui.away_message,
            "Message (optional)",
            Some(Message::AwayText),
            Some(Message::SubmitAway),
        ))
        .child(
            row()
                .w_full()
                .gap(size::GAP)
                .center_y()
                .child(faint(t, format!("{length} / {}", crate::AWAY_LENGTH)).grow(1.0))
                .child(button(
                    t,
                    "cancel-away",
                    "Cancel",
                    None,
                    Variant::Secondary,
                    Some(Message::CancelAway),
                ))
                .child(
                    button(
                        t,
                        "set-away",
                        "Set Away",
                        Some(&icons::MOON),
                        Variant::Primary,
                        Some(Message::SubmitAway),
                    )
                    .default_button(),
                ),
        );
    Dialog::new(
        "away",
        title_with(&format!("Away on {}", s.server().title())),
    )
    .open(true)
    .fit()
    .width(420.0)
    .on_close(|s: &mut App| {
        let _ = s.update(Message::CancelAway);
        s.sync_fields();
    })
    .child(body)
    .build(k, layer);
}

/// How long a ban lasts unless you pick something else.
pub const DEFAULT_BAN_SECONDS: u64 = 86_400;

const BAN_LENGTHS: [(&str, Option<u64>); 5] = [
    ("1 Hour", Some(3_600)),
    ("1 Day", Some(DEFAULT_BAN_SECONDS)),
    ("1 Week", Some(604_800)),
    ("30 Days", Some(2_592_000)),
    ("Forever", None),
];

/// Confirms a kick or ban and takes its reason. Return never sends it: this needs a real click.
fn moderation(s: &App, t: &Theme, k: &Kit, layer: &mut Vec<El>, draft: &ModerationDraft) {
    let who = match draft.people.as_slice() {
        [one] => one.name.clone(),
        many => format!("{} people", many.len()),
    };
    let (title, description, confirm) = match draft.action {
        Moderation::KickChannel => (
            format!("Kick {who} from the channel"),
            "They go to the server's default channel.",
            "Kick",
        ),
        Moderation::KickServer => (
            format!("Kick {who} from the server"),
            "They're disconnected, and can reconnect right away.",
            "Kick",
        ),
        Moderation::Ban(length) => (
            format!("Ban {who}"),
            if length.is_some() {
                "They're disconnected, and can't return until the ban ends."
            } else {
                "They're disconnected, and can't come back."
            },
            "Ban",
        ),
    };
    let mut body = col().w_full().px(16.0).pb(16.0).gap(12.0);
    // A dialog for several people names them, so nobody is kicked by surprise.
    if draft.people.len() > 1 {
        let names: Vec<_> = draft.people.iter().map(|one| one.name.as_str()).collect();
        body = body.child(muted(t, names.join(", ")).w_full());
    }
    body = body.child(field(
        k,
        &s.ui.moderation_reason,
        |s| &mut s.ui.moderation_reason,
        "Reason (optional)",
        Some(Message::ModerationReason),
        None,
    ));
    if let Moderation::Ban(seconds) = draft.action {
        let selected = BAN_LENGTHS
            .iter()
            .position(|(_, length)| *length == seconds);
        body = body.child(
            choice_of_words(
                t,
                "ban-length",
                "Ban length",
                BAN_LENGTHS
                    .iter()
                    .map(|(label, length)| ((*label).to_owned(), Message::ModerationBan(*length)))
                    .collect(),
                selected,
            )
            .w_full(),
        );
    }
    body = body.child(
        row()
            .w_full()
            .gap(size::GAP)
            .center_y()
            .child(faint(t, format!("{} / 80", draft.reason.chars().count())).grow(1.0))
            .child(button(
                t,
                "cancel-moderation",
                "Cancel",
                None,
                Variant::Secondary,
                Some(Message::CancelModeration),
            ))
            .child(button(
                t,
                "confirm-moderation",
                confirm,
                None,
                Variant::Danger,
                Some(Message::SubmitModeration),
            )),
    );
    Dialog::new("moderation", title_with(&title))
        .description(description)
        .open(true)
        .fit()
        .width(420.0)
        .on_close(|s: &mut App| {
            let _ = s.update(Message::CancelModeration);
            s.sync_fields();
        })
        .child(body)
        .build(k, layer);
}

/// A poke someone sent you, until you close it; later ones queue behind it.
fn poked(s: &App, t: &Theme, k: &Kit, layer: &mut Vec<El>, poke: &Poke) {
    let mut body = col().w_full().px(16.0).pb(16.0).gap(12.0);
    body = body.child(
        row()
            .w_full()
            .gap(12.0)
            .center_y()
            .child(
                el().size(36.0, 36.0)
                    .radius(18.0)
                    .center()
                    .fill(t.accent.alpha(0.16))
                    .child(rune::icon(&icons::POKE, 18.0).color(t.accent)),
            )
            .child(if poke.message.is_empty() {
                text("No message")
                    .font(ty::BODY_STRONG)
                    .color(t.muted)
                    .grow(1.0)
                    .min_w(0.0)
                    .wrap()
            } else {
                // Its web addresses are links, as they are in chat.
                let found = crate::chat::links(&poke.message);
                super::chat::linked(t, poke.message.clone(), found, Vec::new())
                    .font(ty::BODY_STRONG)
                    .color(t.text)
                    .grow(1.0)
                    .min_w(0.0)
                    .wrap()
                    .wrap_anywhere()
                    .selectable(true)
            }),
    );
    match s.server().pokes.len().saturating_sub(1) {
        0 => {}
        1 => body = body.child(faint(t, "1 more poke waiting")),
        more => body = body.child(faint(t, format!("{more} more pokes waiting"))),
    }
    // Reply opens the private chat with them, as a double-click on their row does: also with
    // someone the tree leaves out, such as a server query client.
    let reachable = s.live() && s.private_target(&poke.key).is_some();
    body = body.child(
        row()
            .w_full()
            .gap(size::GAP)
            .child(el().grow(1.0))
            .child(button(
                t,
                "dismiss-poke",
                if s.server().pokes.len() > 1 {
                    "Next"
                } else {
                    "Close"
                },
                None,
                Variant::Secondary,
                Some(Message::DismissPoke),
            ))
            .child(
                button(
                    t,
                    "reply-poke",
                    "Reply",
                    None,
                    Variant::Primary,
                    reachable.then_some(Message::ReplyPoke),
                )
                .default_button(),
            ),
    );
    Dialog::new("poked", title_with(&format!("{} poked you", poke.from)))
        .open(true)
        .fit()
        .width(420.0)
        .on_close(|s: &mut App| {
            let _ = s.update(Message::DismissPoke);
        })
        .child(body)
        .build(k, layer);
}

/// Before something is deleted for good: what goes, and why it didn't work the last time.
#[allow(clippy::too_many_arguments)]
fn delete_prompt(
    t: &Theme,
    k: &Kit,
    layer: &mut Vec<El>,
    key: &str,
    title: &str,
    detail: &str,
    problem: Option<&String>,
    (label, message): (&str, Option<Message>),
    cancel: fn() -> Message,
) {
    let body = col()
        .w_full()
        .px(16.0)
        .pb(16.0)
        .gap(14.0)
        .child(text(detail).font(ty::BODY).color(t.text).w_full().wrap())
        .children(
            problem.map(|problem| error_text(t, problem.clone()).key(format!("{key}-problem"))),
        )
        .child(
            row()
                .w_full()
                .gap(size::GAP)
                .child(el().grow(1.0))
                // Return leaves things as they are.
                .child(
                    button(
                        t,
                        &format!("{key}-cancel"),
                        "Cancel",
                        None,
                        Variant::Secondary,
                        // Under way, it can't be called off.
                        message.is_some().then(cancel),
                    )
                    .default_button(),
                )
                .child(button(
                    t,
                    &format!("{key}-confirm"),
                    label,
                    None,
                    Variant::Danger,
                    message,
                )),
        );
    Dialog::new(key, title)
        .open(true)
        .fit()
        .width(440.0)
        .on_close(move |s: &mut App| {
            let _ = s.update(cancel());
        })
        .child(body)
        .build(k, layer);
}

pub fn build(s: &App, t: &Theme, k: &Kit, layer: &mut Vec<El>) {
    if s.close_prompt {
        close_prompt(s, t, k, layer);
        return;
    }
    if s.ui.recap_delete {
        let detail = "Everything counted so far is deleted, here and in your account, and counting \
                      stops.";
        delete_prompt(
            t,
            k,
            layer,
            "recap-delete-prompt",
            "Delete your usage data?",
            detail,
            None,
            ("Delete Data", Some(Message::RecapDelete)),
            || Message::RecapDeleteAsk(false),
        );
        return;
    }
    if s.ui.account_delete && s.monster.session.is_some() {
        let detail = "This deletes your collection, saved settings, linked identities, passkeys \
                      and usage data. It can't be undone.";
        let deleting = s.monster.deleting;
        delete_prompt(
            t,
            k,
            layer,
            "account-delete-prompt",
            "Delete your account?",
            detail,
            s.monster.account_problem.as_ref(),
            (
                if deleting {
                    "Deleting\u{2026}"
                } else {
                    "Delete Account"
                },
                (!deleting).then_some(Message::Monster(crate::monster::Action::DeleteAccount)),
            ),
            || Message::AccountDeleteAsk(false),
        );
        return;
    }
    if let Some(id) = s.disconnect_prompt {
        disconnect_prompt(s, id, t, k, layer);
        return;
    }
    if let Some(flavour) = s
        .monster
        .confirming
        .and_then(|index| flavours().get(index).map(|f| (index, f)))
    {
        add_can_prompt(s, t, k, layer, flavour);
        return;
    }
    if s.tab == crate::Tab::Monster && s.ui.monster.viewing.is_some() {
        super::monster::collection::viewer(s, t, k, layer);
        return;
    }
    if let Some(target) = &s.ui.user_volume {
        user_volume(s, t, k, layer, target);
        return;
    }
    if s.install_prompt
        && let Some(offer) = &s.install_offer
    {
        install(s, t, k, layer, offer);
    } else if let Some(prompt) = s.server_password_prompts.front() {
        server_password(s, t, k, layer, prompt);
    } else if let Some(draft) = &s.server().moderation {
        moderation(s, t, k, layer, draft);
    } else if let Some(draft) = &s.server().poke {
        poke(s, t, k, layer, draft);
    } else if let Some(draft) = &s.server().group_edit {
        super::groups::dialog(s, t, k, layer, draft);
    } else if let Some(message) = &s.server().away_draft {
        away(s, t, k, layer, message);
    } else if let Some(poke) = s.server().pokes.first() {
        poked(s, t, k, layer, poke);
    } else if let Some(channel) = s.server().password_channel.and_then(|id| {
        s.server()
            .state
            .channels
            .iter()
            .find(|channel| channel.id == id)
    }) {
        let mut body = col().w_full().px(16.0).pb(16.0).gap(14.0).child(field(
            k,
            &s.ui.channel_password,
            |s| &mut s.ui.channel_password,
            "Channel password",
            Some(Message::ChannelPassword),
            Some(Message::SubmitChannelPassword),
        ));
        if let Some(error) = &s.server().password_error {
            body = body.child(error_text(t, error.clone()));
        }
        body = body.child(
            row()
                .w_full()
                .gap(size::GAP)
                .child(el().grow(1.0))
                .child(button(
                    t,
                    "cancel",
                    "Cancel",
                    None,
                    Variant::Secondary,
                    Some(Message::CancelChannelPassword),
                ))
                .child(
                    button(
                        t,
                        "join",
                        "Join",
                        None,
                        Variant::Primary,
                        Some(Message::SubmitChannelPassword),
                    )
                    .default_button(),
                ),
        );
        Dialog::new(
            "channel-password",
            title_with(&format!("Join {}", channel.title())),
        )
        .open(true)
        .fit()
        .width(400.0)
        .on_close(|s: &mut App| {
            let task = s.update(Message::CancelChannelPassword);
            drop(task);
            s.sync_fields();
        })
        .child(body)
        .build(k, layer);
    }
}
