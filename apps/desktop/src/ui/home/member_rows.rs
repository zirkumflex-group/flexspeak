//! One person's row in the channel list: their voice, roles, and what stands beside the name.

use std::time::Instant;

use rune::{El, Transition, col, el, icon, row, text};

use super::super::theme::{Theme, motion, radius, ty};
use super::super::widgets::{blocked_microphone, struck};
use super::super::{chat, icons, members, monster, streams};
use super::channels::{ROW_END, TREE_GLYPH, TREE_GLYPH_GAP};
use super::passing_name::{self, name_field};
use crate::{App, client, usage};

/// What stands beside or under a person's name and changes while nothing about them does: their
/// caffeine as the row shows it, whether they watch you, and the card they just opened, with how
/// strongly it glows in percent.
pub(super) fn beside(s: &App, member: &client::Member) -> impl std::hash::Hash {
    let level = s.caffeine_beside(member, chrono::Utc::now().timestamp());
    let card = s.server().unboxed.get(&member.id).and_then(|lit| {
        let glow = lit.glow(Instant::now() - lit.at)?;
        let card = &lit.card;
        Some((
            card.rarity,
            card.flavour.clone(),
            card.number,
            (glow * 100.0) as u8,
        ))
    });
    (
        level.map(crate::monster::caffeine_text),
        streams::watches_you(s, member.id),
        card,
    )
}

/// The height of the caffeine level's line under a name.
const LEVEL_LINE: f32 = 13.0;

/// Where a person's row stands in the tree.
pub(super) struct Place {
    /// Where the mark of their voice starts.
    pub(super) glyph: f32,
    pub(super) height: f32,
    /// Among many more than you hear, so the marks of those you don't step back.
    pub(super) apart: bool,
}

/// One person. `current` says that they are in your channel.
pub(super) fn member_row(
    s: &App,
    t: &Theme,
    member: &client::Member,
    current: bool,
    place: &Place,
    whisper: &Whisper,
) -> El {
    let blocked = member.is_self && s.blocked_here();
    let quiet = member.is_self && !s.loopback && !s.server().microphone_on();
    let server = s.server();
    let missing = (server.voiceless()).filter(|_| member.is_self && s.lacking_here());
    let sound = if member.is_self && server.deafened {
        Sound::Muted
    } else if member.is_self && !server.devices.ends.output {
        Sound::Deactivated
    } else if member.sound_muted {
        Sound::Muted
    } else {
        Sound::On
    };
    let talking = server.talking.contains(&member.id);
    let mic = if missing.is_some() {
        Mic::Deactivated
    } else if blocked {
        Mic::Blocked
    } else if member.mic_muted || quiet {
        Mic::Muted
    } else if member.mic_deactivated {
        Mic::Deactivated
    } else {
        Mic::On
    };
    let mut voice = voice_icon(t, talking, mic, sound);
    if let Some(missing) = missing {
        voice = voice.help(missing).label(missing);
    }
    // Whether they are muted is news to those who would hear them.
    if place.apart && !talking {
        voice = voice.opacity(0.55);
    }
    let mut entry = row()
        .w_full()
        .h(place.height)
        .pl(place.glyph)
        .pr(ROW_END)
        .gap(TREE_GLYPH_GAP)
        .center_y()
        .child(voice);
    // Your own row is one of them, with nothing to tell it apart but its tooltip: you know your
    // name, and a note after it cost a long one its end.
    let away = members::away(member);
    // Who is away steps back behind the people who are there.
    let ink = if away.is_some() { t.muted } else { t.text };
    let typing = member.is_self && server.passing_name.is_some();
    let name = if typing {
        name_field(s, place.height)
    } else {
        text(member.name.clone())
            // Someone talking reads in a heavier weight as well as by the ring.
            .font(if talking { ty::TREE_MEDIUM } else { ty::TREE })
            .color(t.name_ink(s.contacts.standing(&member.uid), ink))
            .truncate_fade()
            .grow(1.0)
            // Asks for the room it needs, which the long names of roles make for it.
            .flex_basis(streams::text_width(&member.name, ty::TREE.size))
            // Gives way to the marks after it when the name is long.
            .min_w(0.0)
    };
    entry = entry.child(name);
    // The caffeine estimate is a note about the person too, quieter still, in whole milligrams.
    // It gets a line of its own under the name, so a long name gives up no room for it. The row
    // grows by that line, and what stands beside the name stays level with the name.
    let level = s
        .caffeine_beside(member, chrono::Utc::now().timestamp())
        .map(|mg| {
            let level = crate::monster::caffeine_text(mg);
            let whose = if member.is_self { "your" } else { "their" };
            row()
                .h(LEVEL_LINE)
                .mt(-4.0)
                .mb(4.0)
                .pl(place.glyph + TREE_GLYPH + TREE_GLYPH_GAP)
                .child(
                    text(level.clone())
                        .key(format!("member-caffeine-{}", member.id))
                        .font(ty::NUMERIC)
                        .color(t.faint)
                        .help(format!(
                            "About {level} of caffeine, estimated from {whose} cans"
                        ))
                        .label(format!("about {level} of caffeine")),
                )
        });
    let mut glow = None;
    if let Some(lit) = s.server().unboxed.get(&member.id)
        && let Some(level) = lit.glow(Instant::now() - lit.at)
    {
        glow = Some(monster::unboxed_glow(t, member.id, &lit.card, level));
        entry = entry.child(monster::unboxed_chip(t, &lit.card));
    }
    // Whispers are what you need to know this second, so they stand right after the name.
    if whisper.to_you.contains(&member.id) {
        entry = entry.child(whisper_mark(t, &icons::WHISPER, "Whispers to you"));
    } else if member.is_self && whisper.yours {
        entry = entry.child(whisper_mark(t, &icons::WHISPER, "You're whispering"));
    }
    if whisper.hearing.contains(&member.id) {
        entry = entry.child(whisper_mark(t, &icons::EAR, "Hears your whisper"));
    }
    // Connection health only earns a place on the row when something is wrong; your own is
    // also in the title bar.
    let (health, detail) = s.member_health(member, current);
    let signal = match health {
        usage::Health::Fair => Some((2, t.fair)),
        usage::Health::Poor => Some((1, t.poor)),
        _ => None,
    };
    if let Some((lit, colour)) = signal {
        let help = format!("{} connection\n{detail}", health.label());
        entry = entry.child(signal_bars(t, lit, colour).help(help.clone()).label(help));
    }
    // Who they are on this server comes right after the name; what they are doing after that.
    entry = entry.children(role_marks(s, t, member));
    if let Some(help) = away {
        entry = entry.child(
            el().key(format!("away-{}", member.id))
                .help(help.clone())
                .label(help)
                .child(icon(&icons::MOON, 13.0).color(t.faint)),
        );
    }
    // Who watches you is marked where their names already are, so no list has to unfold for it.
    if let Some(help) = streams::watches_you(s, member.id) {
        entry = entry.child(
            el().key(format!("watches-you-{}", member.id))
                .help(help.clone())
                .label(help)
                .child(icon(&icons::EYE, 13.0).color(t.faint)),
        );
    }
    if s.is_streaming(member) {
        entry = entry.child(
            el().help("Sharing")
                .label("Sharing")
                .child(icon(&icons::SCREEN_SHARE, 13.0).color(t.live)),
        );
    }
    let unread = private_unread(s, member);
    if unread > 0 {
        entry = entry
            .child(chat::badge(t, unread, t.private).help("Private messages you haven't read"));
    }
    // A volume you set for someone stays off the row, in their tooltip only: it changes nothing
    // about them, and a speaker at the end of the row read as a channel's. Muting them does
    // show, since then you hear nothing.
    if !member.is_self && s.user_audio(&member.uid).muted {
        entry = entry.child(
            el().help("Muted by you")
                .label("Muted by you")
                .child(struck(
                    t,
                    &icons::VOLUME_OFF_GLYPH,
                    &icons::VOLUME_OFF_CROSS,
                    13.0,
                )),
        );
    }
    let problem = typing.then(|| {
        let name = place.glyph + TREE_GLYPH + TREE_GLYPH_GAP;
        passing_name::problem(s, t, name)
    });
    let mut line = col()
        .key(format!("member-{}", member.id))
        .w_full()
        .radius(radius::ROW);
    // Find Me brought it into view, and says which one it is.
    if member.is_self {
        line = line
            .fill(t.accent.alpha(if s.ui.found_me { 0.3 } else { 0.0 }))
            .motion(motion::QUICK);
    }
    line.transition(Transition::opacity().combined(Transition::offset(-6.0, 0.0)))
        .children(glow)
        .child(entry)
        .children(problem.flatten())
        .children(level)
}

/// The roles that say who someone is, on a server Flexspeak knows (`lyl`): their pictures, and
/// the names of those the server has no picture of.
const ROLE_ICON: f32 = 16.0;

/// What a long name takes of the row at most, and what it keeps as it makes room for the
/// person's own, which comes first. A short one, like BKA, says nothing unless it is whole.
const ROLE_NAME: std::ops::RangeInclusive<f32> = 30.0..=76.0;

const SHORT_ROLE: usize = 5;

const ROLE_GAP: f32 = 5.0;

fn role_marks(s: &App, t: &Theme, member: &client::Member) -> Option<El> {
    let mut drawn = s.server().role_icons.drawn(member).peekable();
    drawn.peek()?;
    // The row can only get narrower by its long names, down to `least`.
    let mut least = 0.0;
    let mut gives_way = false;
    let mut marks = Vec::new();
    for (role, picture) in drawn {
        let (mark, width) = if let Some(picture) = picture {
            let picture = el()
                .size(ROLE_ICON, ROLE_ICON)
                .pixels_fit(picture, rune::SurfaceFit::Fit);
            (picture, ROLE_ICON)
        } else {
            let name = text(role.name.clone()).font(ty::CAPTION).color(t.muted);
            let letters = role.name.chars().count();
            if letters <= SHORT_ROLE {
                // They are mostly capitals.
                (
                    name.shrink_by(0.0),
                    letters as f32 * ty::CAPTION.size * 0.72,
                )
            } else {
                gives_way = true;
                let (least, most) = ROLE_NAME.into_inner();
                (name.truncate_fade().min_w(least).max_w(most), least)
            }
        };
        least += width + ROLE_GAP;
        marks.push(mark.help(role.name.clone()).label(role.name.clone()));
    }
    let roles = row()
        .key("roles")
        .gap(ROLE_GAP)
        .center_y()
        .justify_end()
        .children(marks);
    Some(if gives_way {
        roles.shrink_by(1000.0).min_w(least - ROLE_GAP)
    } else {
        roles.shrink_by(0.0)
    })
}

/// What the whispers going on mean for one channel's row and its people.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) struct Whisper {
    /// The channel itself is whispered to, with whoever is in it.
    pub(super) channel: bool,
    /// Its people who hear your whisper.
    pub(super) hearing: Vec<u16>,
    /// Its people who whisper to you.
    pub(super) to_you: Vec<u16>,
    /// You are in it, whispering.
    pub(super) yours: bool,
}

/// A whisper's mark at the end of a row, in the colour of what is private.
pub(super) fn whisper_mark(t: &Theme, glyph: &'static rune::Icon, help: &'static str) -> El {
    el().help(help)
        .label(help)
        .child(icon(glyph, 14.0).color(t.private))
}

/// Private messages from this person you haven't read.
pub(super) fn private_unread(s: &App, member: &client::Member) -> u32 {
    if member.is_self {
        return 0;
    }
    s.server()
        .chat
        .unread(&crate::chat::Scope::Private(client::chat_key(
            &member.uid,
            member.id,
        )))
}

/// Three rising bars, the first `lit` of them in `colour`: a weak signal reads as one.
fn signal_bars(t: &Theme, lit: usize, colour: rune::Color) -> El {
    let mut bars = row().key("signal").h(12.0).gap(2.0).items_end().px(2.0);
    for (index, height) in [5.0, 8.5, 12.0].into_iter().enumerate() {
        bars = bars.child(el().w(3.0).h(height).radius(1.0).fill(if index < lit {
            colour
        } else {
            t.faint.alpha(0.35)
        }));
    }
    bars
}

/// Someone's microphone as the tree shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mic {
    On,
    /// Muted, by them or because their sound is off.
    Muted,
    /// Switched off in their client, or not there at all, so there is nothing to unmute until
    /// that changes.
    Deactivated,
    /// Yours, on in a channel that doesn't let you talk.
    Blocked,
}

/// Someone's sound as the tree shows it, before their microphone: without it nothing they say
/// is heard either.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sound {
    On,
    Muted,
    /// Yours, on with nothing to play it through.
    Deactivated,
}

/// What you'll hear from someone, in one place, where TeamSpeak puts it: headphones struck
/// through when their sound is off, a microphone struck through when muted, either with a cross
/// when it's deactivated, otherwise a dim dot that grows and glows green while they talk.
fn voice_icon(t: &Theme, talking: bool, mic: Mic, sound: Sound) -> El {
    // As wide as a channel's glyph, so it stands under one.
    let slot = el().key("voice").size(TREE_GLYPH, 20.0).center();
    let muted = match sound {
        Sound::Muted => Some((&icons::HEADPHONE_OFF_GLYPH, &icons::STRIKE, "Deafened")),
        Sound::Deactivated => Some((
            &icons::HEADPHONES_DEACTIVATED_GLYPH,
            &icons::MIC_DEACTIVATED_CROSS,
            "Sound deactivated",
        )),
        Sound::On => match mic {
            Mic::Muted => Some((&icons::MIC_OFF_GLYPH, &icons::STRIKE, "Microphone muted")),
            Mic::Deactivated => Some((
                &icons::MIC_DEACTIVATED_GLYPH,
                &icons::MIC_DEACTIVATED_CROSS,
                "Microphone deactivated",
            )),
            Mic::On => None,
            Mic::Blocked => {
                let help = "This channel doesn't let you talk";
                return slot
                    .help(help)
                    .label(help)
                    .child(blocked_microphone(t, 14.0).key("blocked"));
            }
        },
    };
    if let Some((glyph, mark, help)) = muted {
        return slot
            .help(help)
            .label(help)
            .child(struck(t, glyph, mark, 14.0).key("muted"));
    }
    // Quiet, a small dim dot, filled so it reads as a status light (a hollow ring read as a
    // checkbox) and so every name has the same anchor; talking, it grows and glows green.
    let (diameter, fill, glow) = if talking {
        (10.0, t.good, t.good.alpha(0.55))
    } else {
        (8.0, t.faint.alpha(0.7), t.good.alpha(0.0))
    };
    let help = if talking { "Speaking" } else { "Not speaking" };
    slot.help(help).label(help).child(
        el().key("dot")
            .size(diameter, diameter)
            .radius(diameter / 2.0)
            .fill(fill)
            .shadow(0.0, 9.0, glow)
            .motion(motion::QUICK)
            .a11y_hidden(),
    )
}
