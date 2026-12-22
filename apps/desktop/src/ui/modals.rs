//! Dialogs that ask for something: a channel password, a poke, a kick or ban, a volume. They are
//! Rune modals: the window behind them is inert, Tab stays inside, Escape closes them and Return
//! presses the default button. Problems never open one; they go to the notice strip.

use rune::{El, col, el, icon, row, text};
use rune_kit::{Checkbox, Dialog, Kit, SegmentedControl};

use super::UserVolumeTarget;
use super::icons;
use super::theme::{Theme, size, ty};
use super::widgets::{Range, Variant, button, error_text, faint, field, muted, slider_with_home};
use crate::client::Moderation;
use crate::monster::{FLAVOURS, Flavour};
use crate::{App, Message, ModerationDraft, Poke, ServerPasswordPrompt};

/// Offers to copy a release that runs from Downloads or a disk image to where apps live.
fn install(s: &App, t: &Theme, k: &Kit, layer: &mut Vec<El>, offer: &crate::install::Offer) {
    let body = col()
        .w_full()
        .px(16.0)
        .pb(16.0)
        .gap(12.0)
        .child(
            text(
                "This copy of Flexspeak runs from outside the apps folder. Install it to keep it and \
                 its updates in one place, or choose Don’t Ask Again to keep using a copy you put \
                 here on purpose. Your settings stay as they are.",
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
                .child(button(
                    t,
                    "never-install",
                    "Don’t Ask Again",
                    None,
                    Variant::Ghost,
                    (!s.installing).then_some(Message::DeclineInstall(true)),
                ))
                .child(el().grow(1.0))
                .child(button(
                    t,
                    "not-now",
                    "Not Now",
                    None,
                    Variant::Secondary,
                    (!s.installing).then_some(Message::DeclineInstall(false)),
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

/// Remember Password, for the server password prompt and the Add/Edit Server dialog. Shown only
/// where `crate::secret` can seal passwords; `None` disables it.
pub(super) fn remember_password(
    k: &Kit,
    on: bool,
    toggle: Option<fn(bool) -> Message>,
    key: &str,
) -> El {
    let mut remember = Checkbox::new(on)
        .label("Remember Password")
        .disabled(toggle.is_none());
    if let Some(toggle) = toggle {
        remember = remember.on_toggle_tx(move |s: &mut App, tx| {
            super::dispatch(s, tx, toggle(!on));
        });
    }
    remember
        .build(k)
        .key(key)
        .help("Saved in the settings file, sealed so only your Windows account can read it.")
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
    Dialog::new("server-password", format!("Connect to {}", prompt.title))
        .description("This server needs a password.")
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

/// The close button while connected: hide to the tray and stay, or leave every server and quit.
fn close_prompt(s: &App, t: &Theme, k: &Kit, layer: &mut Vec<El>) {
    use crate::settings::CloseButton;
    let servers = s.sessions.len();
    let detail = if servers == 1 {
        "Quitting disconnects you from the server.".to_owned()
    } else {
        format!("Quitting disconnects you from all {servers} servers.")
    };
    let mut actions = row()
        .w_full()
        .gap(size::GAP)
        .center_y()
        .child(
            Checkbox::new(s.close_remember)
                .label("Don’t Ask Again")
                .on_toggle_tx(|s: &mut App, tx| {
                    let remember = !s.close_remember;
                    super::dispatch(s, tx, Message::CloseRemember(remember));
                })
                .build(k),
        )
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
    if tray {
        actions = actions.child(
            button(
                t,
                "close-hide",
                "Hide to Tray",
                None,
                Variant::Primary,
                Some(Message::CloseChoice(Some(CloseButton::HideToTray))),
            )
            .default_button(),
        );
    }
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
    actions = actions.child(if tray { quit } else { quit.default_button() });
    let body = col()
        .w_full()
        .px(16.0)
        .pb(16.0)
        .gap(14.0)
        .child(text(detail).font(ty::BODY).color(t.text).w_full().wrap())
        .child(actions);
    Dialog::new("close-prompt", "Still connected")
        .open(true)
        .fit()
        .width(440.0)
        .on_close(|s: &mut App| s.close_prompt = false)
        .child(body)
        .build(k, layer);
}

/// Disconnect while you share live: leaving ends the stream for everyone watching it.
fn disconnect_prompt(t: &Theme, k: &Kit, layer: &mut Vec<El>) {
    let body = col()
        .w_full()
        .px(16.0)
        .pb(16.0)
        .gap(14.0)
        .child(
            text("Disconnecting ends your stream for everyone watching it.")
                .font(ty::BODY)
                .color(t.text)
                .w_full()
                .wrap(),
        )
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
    Dialog::new("disconnect-prompt", "Stop sharing and disconnect?")
        .open(true)
        .fit()
        .width(420.0)
        .on_close(|s: &mut App| s.disconnect_prompt = false)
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
            .label("Even Out With Everyone Else")
            .on_toggle_tx(move |s: &mut App, tx| {
                super::dispatch(s, tx, Message::UserEvenOut(!on));
            })
            .build(k)
            .key("user-even-out")
            .help("Turn off for a music bot, so it stays as quiet as it was set.")
    });
    let body = col()
        .w_full()
        .px(16.0)
        .pb(16.0)
        .gap(12.0)
        .child(
            row()
                .w_full()
                .gap(12.0)
                .center_y()
                .child(el().grow(1.0).min_w(0.0).child(slider_with_home(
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
                )))
                .child(text(format!("{percent}%")).font(ty::NUMERIC).color(t.text)),
        )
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
    Dialog::new("user-volume-dialog", format!("Volume for {}", target.name))
        .description("Only changes what you hear.")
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

fn poke(s: &App, t: &Theme, k: &Kit, layer: &mut Vec<El>, name: &str) {
    let length = s
        .server()
        .poke
        .as_ref()
        .map_or(0, |draft| draft.message.chars().count());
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
                        Some(&icons::HAND),
                        Variant::Primary,
                        Some(Message::SubmitPoke),
                    )
                    .default_button(),
                ),
        );
    Dialog::new("poke", format!("Poke {name}"))
        .description("They get your message and a sound.")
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
    let who = s.people(&draft.ids);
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
        Moderation::Ban(_) => (
            format!("Ban {who}"),
            "They're disconnected, and can't return until the ban ends.",
            "Ban",
        ),
    };
    let mut body = col().w_full().px(16.0).pb(16.0).gap(12.0);
    // A dialog for several people names them, so nobody is kicked by surprise.
    if draft.ids.len() > 1 {
        let names: Vec<String> = draft
            .ids
            .iter()
            .filter_map(|id| s.find_member(*id).map(|member| member.name.clone()))
            .collect();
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
        let labels = BAN_LENGTHS.map(|(label, _)| label);
        let selected = BAN_LENGTHS
            .iter()
            .position(|(_, length)| *length == seconds);
        body = body.child(
            SegmentedControl::new(&labels, selected)
                .label("Ban length")
                .fit()
                .on_pick(|s: &mut App, index, tx| {
                    super::dispatch(s, tx, Message::ModerationBan(BAN_LENGTHS[index].1));
                })
                .build(k),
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
    Dialog::new("moderation", title)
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
                    .child(rune::icon(&icons::HAND, 18.0).color(t.accent)),
            )
            .child(if poke.message.is_empty() {
                text("(no message)")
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
    if s.server().pokes.len() > 1 {
        body = body.child(faint(
            t,
            format!("{} more pokes waiting", s.server().pokes.len() - 1),
        ));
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
    Dialog::new("poked", format!("{} poked you", poke.from))
        .open(true)
        .fit()
        .width(420.0)
        .on_close(|s: &mut App| {
            let _ = s.update(Message::DismissPoke);
        })
        .child(body)
        .build(k, layer);
}

pub fn build(s: &App, t: &Theme, k: &Kit, layer: &mut Vec<El>) {
    if s.close_prompt {
        close_prompt(s, t, k, layer);
        return;
    }
    if s.disconnect_prompt {
        disconnect_prompt(t, k, layer);
        return;
    }
    if let Some(flavour) = s
        .monster
        .confirming
        .and_then(|index| FLAVOURS.get(index).map(|f| (index, f)))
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
    } else if let Some(prompt) = &s.server_password_prompt {
        server_password(s, t, k, layer, prompt);
    } else if let Some(draft) = &s.server().moderation {
        moderation(s, t, k, layer, draft);
    } else if let Some(draft) = &s.server().poke {
        poke(s, t, k, layer, &draft.name);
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
                        Some(&icons::CHANNEL),
                        Variant::Primary,
                        Some(Message::SubmitChannelPassword),
                    )
                    .default_button(),
                ),
        );
        Dialog::new("channel-password", format!("Join {}", channel.name))
            .description("This channel is password protected.")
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
