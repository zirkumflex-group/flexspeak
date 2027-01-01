//! Going live in one press, from the empty pane and from above the voice buttons.

use rune::{Color, El, col, el, icon, row};

use super::super::icons;
use super::super::theme::{Theme, size};
use super::super::widgets::{Variant, button, icon_button_with, lit_dot, switch_line};
use super::names::short;
use super::supported;
use crate::streaming::publishing::{Access, ShareSource, SourceKind};
use crate::{App, Message, streaming};

/// Your microphone and your sound, for full screen: the sidebar that has them is away.
pub(super) fn voice_buttons(s: &App, t: &Theme) -> El {
    let on = s.voice_server().is_some();
    // The rail is away as well, so a struck microphone here must not read as heard by nobody.
    // The tooltip names those who do hear you.
    let microphone = el()
        .size(16.0, 16.0)
        .child(super::super::home::microphone_glyph(s, t))
        .children(
            s.heard_elsewhere()
                .then(|| lit_dot(t.good).key("heard-elsewhere").absolute(13.0, -4.0)),
        );
    row()
        .key("voice-buttons")
        .gap(4.0)
        .center_y()
        .child(icon_button_with(
            t,
            "mute",
            microphone,
            super::super::home::microphone_help(s),
            Variant::Floating,
            on.then_some(Message::Mute),
        ))
        .child(icon_button_with(
            t,
            "deafen",
            super::super::home::sound_glyph(s, t),
            super::super::home::deafen_help(s),
            Variant::Floating,
            on.then_some(Message::Deafen),
        ))
}

/// Whether you could go live here at all: this computer can, and the server carries streams.
pub fn can_share(s: &App) -> bool {
    supported(s) && streaming::AVAILABLE
}

/// Whether the ways to go live stand in the window: where you can, and where you could until the
/// connection dropped. They are out of reach then, but nothing moves as it goes and comes back.
pub fn offers_share(s: &App) -> bool {
    let session = s.server();
    let dropped = session.coming_back() && !session.stopping;
    can_share(s)
        || (streaming::AVAILABLE && dropped && session.state.server_version.starts_with("6."))
}

/// What can go live with one click right now: your main screen, then the game you're playing.
/// Nothing while you share, or where sharing isn't on offer.
pub fn quick_sources(s: &App) -> &[ShareSource] {
    let sources = if offers_share(s) && !s.server().streaming.sharing.active() {
        s.ui.quick_sources.as_slice()
    } else {
        &[]
    };
    &sources[..sources.len().min(3)]
}

/// What one click on a quick source does, with its full name, which the button may cut short.
/// It takes system audio along when the dialog has it on.
pub fn quick_share_help(s: &App, source: &ShareSource) -> String {
    let mut help = format!(
        "Go live with {}. {}",
        source.name,
        who_watches(s.quick_access())
    );
    if s.share_defaults.audio {
        help.push_str(" With sound: everything your PC plays, except Flexspeak.");
    }
    help
}

/// Who may watch what one press puts on air.
pub(super) fn who_watches(access: Access) -> &'static str {
    match access {
        Access::Public => "Public: anyone in the channel can watch.",
        Access::Private => "Private: people ask to watch, and you let each one in.",
    }
}

/// The small lock on a button that goes live, in `ink`, while who watches has to ask.
pub fn private_mark(s: &App, ink: Color) -> Option<El> {
    (s.quick_access() == Access::Private).then(|| {
        icon(&icons::LOCK, 12.0)
            .key("private")
            .color(ink)
            .a11y_hidden()
    })
}

/// What the way to the share dialog says, wherever it stands.
pub const SHARE_OPTIONS: &str = "Choose a window or camera, its quality and who may watch";

/// The switch for your PC's sound, on the stage and in the share dialog.
pub(super) const INCLUDE_SOUND: &str = "Include your PC's sound";

/// What it sends.
pub(super) const SYSTEM_AUDIO_NOTE: &str = "Everything your PC plays, except Flexspeak.";

/// The same switch for a window, whose app is all that is heard.
pub(super) const INCLUDE_APP_SOUND: &str = "Include this app's sound";

pub(super) const APP_AUDIO_NOTE: &str = "Only what this app plays, nothing else on your PC.";

/// A quick source's icon: a game is a window, the main screen a screen.
pub fn quick_icon(source: &ShareSource) -> &'static rune::Icon {
    if matches!(source.kind, SourceKind::Window(_)) {
        &icons::GAMEPAD
    } else {
        // The mark a live person wears in the tree.
        &icons::SCREEN_SHARE
    }
}

/// The ways to start sharing, on the empty stage: your main screen with one click,
/// a game you are playing, the dialog with every option, and under them the switch for
/// whether your PC's sound goes along. `lead` is whether sharing is the main thing to do here; it isn't while someone's stream
/// waits to be watched.
pub(super) fn go_live(s: &App, t: &Theme, lead: bool) -> El {
    let quick = quick_sources(s);
    let first = if lead {
        Variant::Primary
    } else {
        Variant::Quiet
    };
    let mut actions = row().gap(size::GAP).center().flex_wrap();
    for (index, source) in quick.iter().enumerate() {
        actions = actions.child(
            button(
                t,
                &format!("go-live-{index}"),
                if matches!(source.kind, SourceKind::Screen(_)) {
                    "Share Your Screen".to_owned()
                } else {
                    format!("Share {}", short(&source.name))
                },
                Some(quick_icon(source)),
                if index == 0 || !lead {
                    first
                } else {
                    Variant::Secondary
                },
                Some(Message::QuickShare(source.clone())),
            )
            .h(34.0)
            .px(16.0)
            .children(private_mark(
                s,
                if index == 0 && lead {
                    t.on_accent
                } else {
                    t.muted
                },
            ))
            .help(quick_share_help(s, source)),
        );
    }
    let options = |label: &str, variant: Variant, glyph: &'static rune::Icon| {
        button(
            t,
            "go-live-options",
            label,
            Some(glyph),
            variant,
            Some(Message::OpenShare(None)),
        )
        .h(34.0)
    };
    actions = actions.child(if quick.is_empty() {
        options("Share Your Screen…", first, &icons::SCREEN_SHARE).px(16.0)
    } else {
        options("Share Options…", Variant::Quiet, &icons::SLIDERS)
            .px(14.0)
            .help(SHARE_OPTIONS)
    });
    let sound = s.share_defaults.audio;
    col()
        .key("go-live")
        // Beside a stream to watch, sharing is the other thing to do, not part of it.
        .mt(if lead { 14.0 } else { 34.0 })
        .gap(10.0)
        .center()
        .child(actions)
        // Under the buttons, since it goes for each of them.
        .child(switch_line(
            t,
            "go-live-sound",
            [&icons::VOLUME_2, &icons::VOLUME_OFF],
            INCLUDE_SOUND,
            if sound {
                let window = if quick.iter().any(|source| source.kind.sounds_alone()) {
                    " A game sends only its own."
                } else {
                    ""
                };
                format!("Your PC's sound goes along when you share. {SYSTEM_AUDIO_NOTE}{window}")
            } else {
                "Only the picture goes out when you share.".to_owned()
            },
            sound,
            Message::ShareSound(!sound),
        ))
}
