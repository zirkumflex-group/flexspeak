//! Your microphone and sound, the whisper bar, and the buttons that share the screen.

use rune::{El, col, el, icon, row, text};
use rune_kit::Kit;

use super::super::dispatch::send;
use super::super::theme::{Theme, motion, radius, size, ty};
use super::super::widgets::{
    Variant, blocked_microphone, divider, icon_button, icon_button_with, live_meter, struck,
    vertical_divider,
};
use super::super::{icons, streams};
use super::connecting::needs_connection;
use crate::whisper_app::Msg;
use crate::{App, Message};

/// What is yours, at the very foot of the sidebar: going live or what you share, your
/// microphone, your sound and the way out, then your microphone's level.
pub(super) fn voice_controls(s: &App, t: &Theme, k: &Kit) -> El {
    // All three are about the server on screen alone, as its mark on the rail is.
    let enabled = s.voice_server().is_some();
    let mut controls = row().w_full().gap(6.0).center_y();
    for (key, glyph, label, message) in [
        (
            "mute",
            microphone_glyph(s, t),
            microphone_help(s),
            Message::Mute,
        ),
        ("deafen", sound_glyph(s, t), deafen_help(s), Message::Deafen),
    ] {
        controls = controls.child(voice_button(icon_button_with(
            t,
            key,
            glyph,
            label,
            Variant::Quiet,
            enabled.then_some(message),
        )));
    }
    // The way out stands apart from what you switch while you talk, as on a stream's bar.
    controls = controls
        .child(vertical_divider(t, 18.0).mx(1.0))
        .child(voice_button(icon_button(
            t,
            "disconnect",
            &icons::DISCONNECT,
            if s.rail_sessions().count() > 1 {
                format!("Disconnect from {}", s.server().title())
            } else {
                "Disconnect".to_owned()
            },
            Variant::Hangup,
            (!s.server().stopping).then_some(Message::Stop),
        )));
    // No frames inside, so it reads as one place rather than a stack of boxes. Your
    // microphone's meter runs under the whole row, its track always there so nothing moves when
    // you mute: it fills while you are heard.
    let mut panel = col()
        .key("voice-panel")
        .w_full()
        .px(size::EDGE)
        .pt(10.0)
        .pb(size::EDGE)
        .gap(8.0)
        .children(divider_over(s, t))
        .children(whisper_bar(s, t));
    if s.server().streaming.sharing.active() {
        panel = panel.child(needs_connection(s, streams::live_bar(s, t, k)));
    }
    // In reach while the connection is made again: what it says is about to happen.
    // Beside a share that is live already, another may still wait for its window.
    if let Some(line) = streams::live_again(s, t) {
        panel = panel.child(line);
    } else {
        panel = panel.children(share_row(s, t).map(|share| needs_connection(s, share)));
    }
    panel
        .child(controls)
        .child(live_meter(t, "mic-level", s.microphone_meter(), t.good))
}

/// Over your controls while you whisper: to whom, and who hears it. Laid out as the live bar is,
/// in `private`; in `fair` once nobody hears you, since what you say then goes nowhere at all.
fn whisper_bar(s: &App, t: &Theme) -> Option<El> {
    let status = s.whisper_status()?;
    let ink = if status.reaches { t.private } else { t.fair };
    let words = col()
        .key("whisper-words")
        .grow(1.0)
        .min_w(0.0)
        .py(6.0)
        .gap(1.0)
        .child(
            text(status.name.clone())
                .font(ty::BODY_STRONG)
                .color(t.text)
                .truncate_fade()
                .a11y_hidden(),
        )
        // Who hears you is worth a second line; the end of a long name isn't.
        .child(
            text(status.detail.clone())
                .font(ty::CAPTION)
                .color(if status.reaches { t.muted } else { t.fair })
                .wrap()
                .wrap_anywhere()
                .a11y_hidden(),
        );
    let mut bar = row()
        .key("whisper-bar")
        .w_full()
        .pr(3.0)
        .center_y()
        .radius(radius::CONTROL)
        .fill(ink.alpha(if t.dark { 0.14 } else { 0.10 }))
        .motion(motion::QUICK)
        .live_region(rune::LiveRegion::Polite)
        .label(format!("Whispering to {}. {}", status.name, status.detail))
        .child(
            // The words start where the channels' names do.
            el().w(size::LEAD + size::LEAD_GAP)
                .center()
                .child(icon(&icons::WHISPER, 15.0).color(ink).a11y_hidden()),
        )
        .child(words);
    // One you hold a key for ends as you let go, so there is nothing to press.
    if s.whispering.as_ref().is_some_and(|w| !w.held) {
        bar = bar.child(icon_button_with(
            t,
            "stop-whisper",
            icon(&icons::STOP, 16.0).color(t.muted).a11y_hidden(),
            "Stop whispering",
            Variant::Leave,
            Some(Message::Whisper(Msg::Stop)),
        ));
    }
    Some(bar)
}

/// The hairline over your controls, while the log stands open above them.
fn divider_over(s: &App, t: &Theme) -> Option<El> {
    (!s.log_pane.collapsed).then(|| divider(t).mt(-10.0).mb(2.0))
}

/// Your microphone on its button, for the server on screen. Off is drawn as the tree and the rail
/// draw it: the glyph plain, only its strike red. The button itself stays plain, so red beside it
/// can mean one thing, a live share. Where the channel doesn't let you talk, it has a lock, and
/// with no device to talk through the cross that others see beside your name.
pub fn microphone_glyph(s: &App, t: &Theme) -> El {
    match s.microphone_icon() {
        crate::icons::Icon::MicOff if s.lacking_here() => struck(
            t,
            &icons::MIC_DEACTIVATED_GLYPH,
            &icons::MIC_DEACTIVATED_CROSS,
            16.0,
        ),
        crate::icons::Icon::MicOff if s.blocked_here() => blocked_microphone(t, 16.0),
        crate::icons::Icon::MicOff => struck(t, &icons::MIC_OFF_GLYPH, &icons::STRIKE, 16.0),
        open => icon(open.glyph(), 16.0).color(t.text).a11y_hidden(),
    }
}

/// Your sound on its button, drawn the same way: with nothing to play it through, it has the
/// cross.
pub fn sound_glyph(s: &App, t: &Theme) -> El {
    let nowhere =
        (s.voice_server()).is_some_and(|server| server.connected && !server.devices.ends.output);
    match s.playback_icon() {
        crate::icons::Icon::HeadphoneOff => {
            struck(t, &icons::HEADPHONE_OFF_GLYPH, &icons::STRIKE, 16.0)
        }
        _ if nowhere => struck(
            t,
            &icons::HEADPHONES_DEACTIVATED_GLYPH,
            &icons::MIC_DEACTIVATED_CROSS,
            16.0,
        ),
        on => icon(on.glyph(), 16.0).color(t.text).a11y_hidden(),
    }
}

/// The microphone button's tooltip: why it is on or off, what a click does with its global
/// key, and how you talk in push-to-talk or voice activation. With several servers it names
/// those that hear you, and the one a click is about.
pub fn microphone_help(s: &App) -> String {
    let session = s.server();
    let servers = s.switchable();
    let (state, what, there) = if servers.len() > 1 {
        let heard = servers.iter().filter(|session| session.hears_you());
        let heard: Vec<_> = heard.map(|session| session.id).collect();
        let blocked = format!("Your channel on {} doesn't let you talk", session.title());
        (
            match (s.blocked_here(), heard.is_empty()) {
                (true, true) => blocked,
                (true, false) => format!("{blocked}\nHeard on {}", s.named(&heard)),
                (false, true) => "Nobody hears you".to_owned(),
                (false, false) => format!("Heard on {}", s.named(&heard)),
            },
            format!("on {}", session.title()),
            " there",
        )
    } else {
        (
            if s.blocked_here() {
                "Your channel doesn't let you talk".to_owned()
            } else if session.coming_back() {
                "Nobody hears you until the connection is back".to_owned()
            } else {
                format!("Microphone: {}", s.microphone_status())
            },
            "microphone".to_owned(),
            "",
        )
    };
    // Without a device nobody hears you anywhere, whatever else is on or off.
    let state = session.voiceless().map_or(state, str::to_owned);
    // Deafening keeps the microphone off, but the button still changes your own mute, which is
    // what you get back once you undeafen.
    let action = if session.muted {
        format!("Unmute {what}")
    } else if session.deafened && !session.state.silenced {
        format!("Mute {what} · it stays off{there} while you're deafened")
    } else {
        format!("Mute {what}")
    };
    let action = with_key(action, &s.keybinds.toggle_mute);
    let mut help = format!("{state}\n{action}");
    match s.transmission.mode {
        crate::transmission::Mode::PushToTalk => {
            let key = crate::keyboard::label(&s.keybinds.push_to_talk);
            help.push_str(if key.is_empty() {
                "\nPush-to-talk · no key set"
            } else {
                "\nPush-to-talk · hold "
            });
            help.push_str(&key);
        }
        crate::transmission::Mode::VoiceActivation => help.push_str("\nVoice activation"),
        crate::transmission::Mode::Continuous => {}
    }
    help
}

/// The sound button's tooltip: what a click does, with its global key, and over it that there is
/// nothing to hear people through.
pub fn deafen_help(s: &App) -> String {
    let session = s.server();
    let mut action = if session.deafened {
        "Undeafen".to_owned()
    } else {
        "Deafen".to_owned()
    };
    if s.switchable().len() > 1 {
        action.push_str(&format!(" on {}", session.title()));
    }
    let action = with_key(action, &s.keybinds.toggle_deafen);
    match session.voiceless() {
        Some(missing) if !session.devices.ends.output => format!("{missing}\n{action}"),
        _ => action,
    }
}

/// A control's help with the global key bound to it, as "Settings · Ctrl+," reads.
pub fn with_key(mut help: String, key: &str) -> String {
    let key = crate::keyboard::label(key);
    if !key.is_empty() {
        help.push_str(" · ");
        help.push_str(&key);
    }
    help
}

/// Going live, always over the voice buttons: your main screen with one click, whether its sound
/// goes along, and the dialog that chooses everything about a share. The three are one control,
/// since the two small ones say how the large one goes live. A game you are playing gets a line
/// of its own. Once you share, the live bar takes this one's place. Plain until then; the live
/// colour belongs to streams that are running.
fn share_row(s: &App, t: &Theme) -> Option<El> {
    if !streams::offers_share(s) || s.server().streaming.sharing.active() {
        return None;
    }
    let sources = streams::quick_sources(s);
    let mut lines = col().key("share").w_full().gap(6.0);
    for (index, source) in sources.iter().enumerate().skip(1) {
        lines = lines.child(
            share_button(
                t,
                &format!("share-{index}"),
                streams::quick_icon(source),
                &source.name,
                streams::quick_share_help(s, source),
                Message::QuickShare(source.clone()),
            )
            .children(streams::private_mark(s, t.muted)),
        );
    }
    let main = match sources.first() {
        Some(source) => share_button(
            t,
            "share-screen",
            streams::quick_icon(source),
            if crate::streaming::publishing::SourceGroup::of(&source.kind)
                == crate::streaming::publishing::SourceGroup::Screen
            {
                "Share"
            } else {
                &source.name
            },
            streams::quick_share_help(s, source),
            Message::QuickShare(source.clone()),
        )
        .children(streams::private_mark(s, t.muted)),
        None => share_button(
            t,
            "share-screen",
            &icons::SCREEN_SHARE,
            "Share",
            "Choose what to share".to_owned(),
            Message::OpenShare(None),
        ),
    };
    let sound = s.share_defaults.audio;
    let rule = || vertical_divider(t, 16.0);
    Some(
        lines.child(
            row()
                .key("share-bar")
                .w_full()
                .center_y()
                .radius(radius::CONTROL)
                .fill(t.wash(0.07))
                .child(main.fill(rune::Color::TRANSPARENT).grow(1.0).min_w(0.0))
                .child(rule())
                .child(share_side(icon_button(
                    t,
                    "share-sound",
                    if sound {
                        &icons::VOLUME_2
                    } else {
                        &icons::VOLUME_OFF
                    },
                    if sound {
                        "Your PC's sound goes along when you share · leave it out"
                    } else {
                        "Only the picture goes out when you share · send your PC's sound along"
                    },
                    if sound {
                        Variant::Active
                    } else {
                        Variant::Ghost
                    },
                    Some(Message::ShareSound(!sound)),
                )))
                .child(rule())
                .child(share_side(icon_button(
                    t,
                    "share-options",
                    &icons::SLIDERS,
                    streams::SHARE_OPTIONS,
                    Variant::Ghost,
                    Some(Message::OpenShare(None)),
                ))),
        ),
    )
}

/// The height of what you press at the sidebar's foot, a little taller than the rest.
pub const VOICE_BUTTON: f32 = 34.0;

/// One thing to go live with, as wide as it can be.
fn share_button(
    t: &Theme,
    key: &str,
    glyph: &'static rune::Icon,
    label: &str,
    help: String,
    message: Message,
) -> El {
    row()
        .key(key.to_owned())
        .role("button")
        .label(help.clone())
        .help(help)
        .h(VOICE_BUTTON)
        .px(8.0)
        .gap(7.0)
        .center()
        .radius(radius::CONTROL)
        .fill(t.wash(0.07))
        .hover(t.wash(0.05))
        .press(t.wash(0.09))
        .focusable(true)
        .focus_ring(2.0, 2.0, t.accent.alpha(0.7))
        .cursor(rune::Cursor::Pointer)
        .on_press(send(message))
        .child(icon(glyph, 15.0).color(t.text).a11y_hidden())
        .child(
            text(label.to_owned())
                .font(ty::BODY_STRONG)
                .color(t.text)
                .truncate_fade()
                .min_w(0.0)
                .a11y_hidden(),
        )
}

/// What belongs to the share button beside it.
fn share_side(button: El) -> El {
    button.w(32.0).h(VOICE_BUTTON)
}

/// The voice buttons share the sidebar's width evenly.
fn voice_button(button: El) -> El {
    button.grow(1.0).h(VOICE_BUTTON)
}
