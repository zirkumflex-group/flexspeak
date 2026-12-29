//! Settings > Notifications: what makes a sound, and what tells you something in a corner of the
//! screen.

use std::f32::consts::FRAC_PI_2;

use rune::{El, Tx, el, icon, row, text};
use rune_kit::{Kit, Select, SelectOption};

use super::super::dispatch::dispatch;
use super::super::icons;
use super::super::theme::{Theme, motion, size, ty};
use super::super::widgets::{
    Variant, faint, form_row, icon_button, percent_slider, select_field, with_figure,
};
use super::{Fold, Row, Section, control_width, fold, item, switch, switch_to, trailing, unfolded};
use crate::sounds::{Group, Pack, Sound};
use crate::{App, Message, audio_processing};

pub(super) fn sections(s: &App, t: &Theme, k: &Kit, layer: &mut Vec<El>) -> Vec<Section> {
    vec![
        sounds(s, t, k, layer),
        messages(s, t, k),
        your_microphone(s, t, k),
    ]
}

/// Whether sounds play and how loud, the one pack they all come from, and folded under them
/// which events have one: a switch for each group, opening to a switch for each sound.
fn sounds(s: &App, t: &Theme, k: &Kit, layer: &mut Vec<El>) -> Section {
    let volume = s.sounds.volume;
    // Two packs may go by the same name, so a choice is told by its place.
    let (packs, names): (Vec<Pack>, Vec<&str>) = s.sound_bank.packs().into_iter().unzip();
    let plays = s.sound_bank.shown(&s.sounds.pack);
    let chosen = packs.iter().position(|pack| *pack == plays);
    let options = names.iter().enumerate();
    let pack_picker = Select::options(
        "sound-pack",
        options.map(|(place, name)| SelectOption::new(place.to_string(), *name)),
    )
    .current(chosen.map(|place| place.to_string()).as_deref())
    .label("Sound pack")
    .disabled(!s.sound_cues)
    .on_choose(move |s: &mut App, place: &str, tx: &mut Tx| {
        s.ui.open = None;
        if let Some(pack) = place.parse().ok().and_then(|place: usize| packs.get(place)) {
            dispatch(s, tx, Message::SoundPack(pack.clone()));
        }
    });
    let mut rows = vec![
        item(
            "Play sounds",
            "sound cues beep enable",
            form_row(
                t,
                "Play sounds",
                None,
                switch(
                    "sound-cues",
                    "Play sounds",
                    s.sound_cues,
                    true,
                    k,
                    |_, on| Message::SoundCues(on),
                ),
            ),
        ),
        item(
            "Sound volume",
            "sound cues volume loudness louder quieter",
            form_row(
                t,
                "Sound volume",
                None,
                trailing(
                    s,
                    with_figure(
                        t,
                        percent_slider(
                            t,
                            "sound-volume",
                            "Sound volume",
                            volume,
                            |s| s.sounds.volume,
                            Message::SoundVolume,
                        ),
                        format!("{volume}%"),
                    ),
                ),
            ),
        ),
        item(
            "Sound pack",
            "sound pack cues soft flexspeak teamspeak",
            form_row(
                t,
                "Sound pack",
                s.sound_bank
                    .is_empty()
                    .then_some("Install TeamSpeak to use its sounds too."),
                select_field(k, s, "sound-pack", pack_picker, control_width(s), layer),
            ),
        ),
    ];
    // Nobody is marked, so nothing would ever play those.
    let groups = Group::ALL
        .into_iter()
        .filter(|group| *group != Group::Contacts || s.contacts.on);
    let all: Vec<Sound> = groups.clone().flat_map(Group::sounds).collect();
    let on = all
        .iter()
        .filter(|sound| s.sounds.group_on(sound.group()) && s.sounds.sound_on(**sound))
        .count();
    let events = "What makes a sound";
    rows.push(item(
        events,
        "events sound cues which when join leave",
        fold(
            s,
            t,
            Fold::Events,
            "sound-events-open",
            events,
            None,
            Some(faint(t, format!("{on} of {} on", all.len()))),
        ),
    ));
    let shown = unfolded(s, Fold::Events);
    for group in groups {
        let open = shown && unfolded(s, Fold::Sounds(group));
        let titles: Vec<&str> = group.sounds().map(|sound| sound.title()).collect();
        let events = item(
            group.title(),
            format!("sound cues {} {}", group.title(), titles.join(" ")).to_lowercase(),
            sound_group_row(s, t, k, group, open),
        );
        rows.push(events.inside(Fold::Events, shown));
        // A sound in a closed group is still found by search, which opens the group for it.
        for sound in group.sounds() {
            rows.push(Row {
                el: open.then(|| sound_row(s, t, k, sound)),
                fold: Some(Fold::Sounds(group)),
                ..item(sound.title(), "sound cues", el())
            });
        }
    }
    Section::boxed(
        "sounds",
        "Sounds",
        "audio sound cues notification notify soundpack",
        rows,
    )
}

/// What a new message does while you don't see the chat.
fn messages(s: &App, t: &Theme, k: &Kit) -> Section {
    let options = s.chat_options;
    let rows = vec![
        item(
            "Show while chat is folded",
            "show new messages popup pop-up toast hide hidden fold stream full screen",
            form_row(
                t,
                "Show while chat is folded",
                Some("For 5 seconds in the chat's corner, in full screen too."),
                switch(
                    "chat-popups",
                    "Show while chat is folded",
                    options.popups,
                    true,
                    k,
                    |s, popups| {
                        Message::Chat(crate::chat::Action::Options(crate::settings::Chat {
                            popups,
                            ..s.chat_options
                        }))
                    },
                ),
            ),
        ),
        item(
            "Only private messages",
            "popup pop-up while chat is folded",
            form_row(
                t,
                "Only private messages",
                Some("Others only put a dot on the chat's button."),
                switch(
                    "chat-popups-private",
                    "Only private messages",
                    options.popups_private_only,
                    options.popups,
                    k,
                    |s, popups_private_only| {
                        Message::Chat(crate::chat::Action::Options(crate::settings::Chat {
                            popups_private_only,
                            ..s.chat_options
                        }))
                    },
                ),
            ),
        ),
        item(
            "Notify me in the background",
            "tell me who wrote to me private messages mentions system windows mac notify banner \
             toast minimized tray away",
            form_row(
                t,
                "Notify me in the background",
                Some("Of private messages and mentions: who wrote, never what."),
                switch(
                    "message-notices",
                    "Notify me in the background",
                    s.message_notices,
                    true,
                    k,
                    |_, on| Message::TellOfMessages(on),
                ),
            ),
        ),
    ];
    Section::boxed(
        "messages",
        "Messages",
        "new chat message notification notify",
        rows,
    )
}

/// The notices that your microphone is on, or that you talk while it is muted.
fn your_microphone(s: &App, t: &Theme, k: &Kit) -> Section {
    let mut rows = Vec::new();
    // Without speech detection every noise would count as talking.
    if audio_processing::AVAILABLE {
        rows.push(item(
            "Tell me when I talk while muted",
            "talking while muted notice sound hint reminder warning",
            form_row(
                t,
                "Tell me when I talk while muted",
                Some("Once a minute at most."),
                switch(
                    "muted-notice",
                    "Tell me when I talk while muted",
                    s.muted_notice,
                    true,
                    k,
                    |_, on| Message::MutedNotice(on),
                ),
            ),
        ));
    }
    rows.push(item(
        "Tell me when my microphone is on",
        "microphone is on open live connect notice hint reminder warning",
        form_row(
            t,
            "Tell me when my microphone is on",
            Some("As you connect to a server where people hear you straight away."),
            switch(
                "mic-on-notice",
                "Tell me when my microphone is on",
                s.mic_on_notice,
                true,
                k,
                |_, on| Message::MicOnNotice(on),
            ),
        ),
    ));
    Section::boxed(
        "your-microphone",
        "Your Microphone",
        "microphone mute muted muting reminder",
        rows,
    )
}

/// One group of sounds: pressing its name opens it to the single sounds, and its switch turns
/// them all off at once.
fn sound_group_row(s: &App, t: &Theme, k: &Kit, group: Group, open: bool) -> El {
    let total = group.sounds().count();
    let on = group
        .sounds()
        .filter(|sound| s.sounds.sound_on(*sound))
        .count();
    let group_on = s.sounds.group_on(group);
    let summary = if !group_on {
        "Off".to_owned()
    } else if on == total {
        format!("{total} sounds")
    } else {
        format!("{on} of {total} on")
    };
    let name = row()
        .key(format!("{}-open", group.key()))
        .role("button")
        .label(group.title())
        .expanded(open)
        .grow(1.0)
        .min_w(0.0)
        .min_h(44.0)
        // Set in under the line that opened the groups.
        .pl(size::CARD_PAD + 24.0)
        .gap(10.0)
        .center_y()
        .focusable(true)
        .cursor(rune::Cursor::Pointer)
        .focus_ring(2.0, 0.0, t.accent.alpha(0.7))
        .on_press(move |s: &mut App| {
            let fold = Fold::Sounds(group);
            if !s.ui.unfolded.remove(&fold) {
                s.ui.unfolded.insert(fold);
            }
        })
        .child(
            icon(&icons::CHEVRON_RIGHT, 14.0)
                .color(t.faint)
                .rotate(if open { FRAC_PI_2 } else { 0.0 })
                .motion(motion::QUICK)
                .a11y_hidden(),
        )
        .child(
            text(group.title())
                .font(ty::BODY)
                .color(t.text)
                .grow(1.0)
                .a11y_hidden(),
        )
        .child(faint(t, summary).a11y_hidden());
    row()
        .w_full()
        .gap(16.0)
        .pr(size::CARD_PAD)
        .center_y()
        .child(name)
        .child(switch_to(
            group.key(),
            group.title(),
            group_on,
            s.sound_cues,
            k,
            Message::SoundGroup(group, !group_on),
        ))
}

/// One sound inside an opened group, set in from the group's name.
fn sound_row(s: &App, t: &Theme, k: &Kit, sound: Sound) -> El {
    let on = s.sounds.sound_on(sound);
    let silent = s.sounds.volume == 0;
    let preview = icon_button(
        t,
        &format!("preview-{}", sound.key()),
        &icons::PLAY,
        if silent {
            "Sound volume is at 0%".to_owned()
        } else {
            format!("Play \u{201c}{}\u{201d}", sound.title())
        },
        Variant::Ghost,
        (!silent).then_some(Message::PreviewSound(sound)),
    );
    row()
        .w_full()
        .min_h(40.0)
        .pl(size::CARD_PAD + 48.0)
        .pr(size::CARD_PAD)
        .gap(12.0)
        .center_y()
        .child(
            text(sound.title())
                .font(ty::BODY)
                .color(if s.sounds.plays(sound) {
                    t.text
                } else {
                    t.muted
                })
                .grow(1.0)
                .min_w(0.0)
                .wrap(),
        )
        .child(preview)
        .child(switch_to(
            sound.key(),
            sound.title(),
            on,
            s.sound_cues && s.sounds.group_on(sound.group()),
            k,
            Message::SoundOn(sound, !on),
        ))
}
