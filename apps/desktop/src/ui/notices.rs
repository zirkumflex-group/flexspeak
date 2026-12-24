//! Notices: cards stacked in the window's top corner, one per problem, all the same shape as
//! the update card: a tinted badge, a title, a sentence or two, a close button, and at most one
//! thing to do about it. They never cover the window or take the keyboard. A problem that is a
//! state (a missing device, a shortcut another app holds) closes itself once it recovers, a
//! one-off failure fades after a few seconds, and any card can be closed.

use rune::{Color, El, Icon, col, el, icon, row, text};
use rune_kit::Kit;

use super::icons;
use super::theme::{Theme, radius, shadow, size, ty};
use super::widgets::{Variant, button, icon_button};
use crate::alerts::{Incident, Severity, Source};
use crate::{App, Message, SettingsPage};

pub const WIDTH: f32 = 340.0;
/// Cards past this many wait behind a count, so the stack can't fill the window.
const SHOWN: usize = 3;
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

/// Every notice, newest problems last, pinned under the title bar. While Settings is open it
/// sits in the bottom corner instead, clear of Settings' own header.
pub fn stack(s: &App, t: &Theme, k: &Kit) -> Option<El> {
    let update = super::updates::notice(s, t, k);
    let message = super::chat::toast(s, t);
    let microphone = microphone_on(s, t).or_else(|| muted_talk(s, t));
    let caffeine = caffeine_low(s, t);
    let data = data_notice(s, t);
    let visible = s.alerts.visible();
    if update.is_none()
        && message.is_none()
        && microphone.is_none()
        && caffeine.is_none()
        && data.is_none()
        && visible.is_empty()
    {
        return None;
    }
    let hidden = visible.len().saturating_sub(SHOWN);
    let mut stack = col()
        .key("notices")
        .w(WIDTH)
        .gap(8.0)
        .children(update)
        .children(message)
        .children(microphone)
        .children(caffeine)
        .children(data)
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
    Some(if s.settings_page.is_some() {
        stack.pin(None, None, Some(16.0), Some(16.0))
    } else {
        stack.pin(None, Some(size::HEADER + 10.0), Some(16.0), None)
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
    row()
        .w_full()
        .gap(12.0)
        .items_start()
        .child(badge(glyph, tint))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(3.0)
                .pt(1.0)
                .child(
                    text(title.into())
                        .font(ty::BODY_STRONG)
                        .color(t.text)
                        .wrap()
                        .w_full(),
                )
                .child(
                    text(shorten(&detail.into()))
                        .font(ty::SMALL)
                        .color(t.muted)
                        .wrap()
                        .w_full()
                        .selectable(true),
                ),
        )
        .child(
            icon_button(t, close_key, &icons::CLOSE, "Close", Variant::Ghost, close)
                .mt(-4.0)
                .mr(-6.0),
        )
}

/// Says that usage data and problem reports are on, before anything is counted or sent. It stays
/// until OK, or until both have been switched in Settings: nothing starts without either. Over
/// the page with those switches it would only be in their way.
fn data_notice(s: &App, t: &Theme) -> Option<El> {
    if s.settings_page == Some(SettingsPage::Account) {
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
    let heading = row()
        .w_full()
        .gap(12.0)
        .items_start()
        .child(badge(&icons::ACTIVITY, t.accent))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(4.0)
                .pt(1.0)
                .child(text(title).font(ty::BODY_STRONG).color(t.text).wrap())
                .child(text(about).font(ty::SMALL).color(t.muted).wrap().w_full()),
        );
    let answer = |key, label, variant, message| button(t, key, label, None, variant, Some(message));
    Some(
        card(t, "notice-data", title).child(heading).child(
            row()
                .w_full()
                .gap(size::GAP)
                .center_y()
                .child(el().grow(1.0))
                .child(answer(
                    "notice-data-settings",
                    "Settings",
                    Variant::Secondary,
                    Message::OpenSettings(SettingsPage::Account),
                ))
                .child(answer(
                    "notice-data-ok",
                    "OK",
                    Variant::Primary,
                    Message::DataNoticeOk,
                )),
        ),
    )
}

/// The round mark a card starts with.
fn badge(glyph: &'static Icon, tint: Color) -> El {
    el().size(32.0, 32.0)
        .radius(16.0)
        .center()
        .fill(tint.alpha(0.14))
        .border(1.0, tint.alpha(0.28))
        .child(icon(glyph, 16.0).color(tint).a11y_hidden())
        .a11y_hidden()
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
                        Some(&icons::MIC_OFF),
                        Variant::Primary,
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
                        Some(&icons::MIC),
                        Variant::Primary,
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
                Some(&icons::PLUS),
                Variant::Primary,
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
        Source::Shortcuts => &icons::KEYBOARD,
        Source::SettingsLoad | Source::SettingsSave => &icons::FILE_TEXT,
        Source::Flood => &icons::GAUGE,
        Source::StreamDiscovery
        | Source::StreamWatch
        | Source::StreamEnded
        | Source::StreamFrame
        | Source::StreamPublish
        | Source::StreamResume
        | Source::StreamCapture => &icons::SCREEN_SHARE,
        Source::StreamAudio => &icons::VOLUME_OFF,
        Source::Install => &icons::DOWNLOAD,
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
    if let Some((label, glyph, message)) = action(s, incident) {
        card = card.child(row().w_full().justify_end().child(button(
            t,
            &format!("notice-action-{}", incident.id),
            label,
            Some(glyph),
            Variant::Primary,
            Some(message),
        )));
    }
    card
}

/// The one thing a card can offer to do about its problem, if any.
fn action(s: &App, incident: &Incident) -> Option<(&'static str, &'static Icon, Message)> {
    let settings = |label, page| {
        (s.settings_page != Some(page)).then_some((
            label,
            &icons::SETTINGS,
            Message::OpenSettings(page),
        ))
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
            Some((
                if incident.source == Source::Dropped {
                    "Reconnect"
                } else {
                    "Try Again"
                },
                &icons::CONNECT,
                Message::Connect(index),
            ))
        }
        // Setup has no Settings window to open.
        _ if s.onboarding.is_some() => None,
        Source::Audio | Source::AudioFallback => settings("Audio Settings", SettingsPage::Audio),
        Source::Shortcuts => settings("Change Shortcut", SettingsPage::Shortcuts),
        Source::SettingsLoad | Source::SettingsSave => {
            settings("Open Settings", SettingsPage::General)
        }
        _ => None,
    }
}
