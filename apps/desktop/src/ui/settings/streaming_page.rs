//! Settings > Streaming: the streams you watch, and those you share.

use rune_kit::Kit;

use super::super::theme::Theme;
use super::super::widgets::{form_row, group_note};
use super::{Row, Section, advanced, found_at, item, switch, title_key};
use crate::{App, Message, SettingsPage};

pub(super) fn sections(s: &App, t: &Theme, k: &Kit) -> Vec<Section> {
    let mut sections = vec![watching_section(s, t, k), sharing_section(s, t, k)];
    // Both are Windows' own.
    if cfg!(windows) {
        sections.push(advanced(
            s,
            t,
            SettingsPage::Streaming,
            capture_rows(s, t, k),
        ));
    }
    sections
}

/// Which streams the stage shows, and how loud.
fn watching_section(s: &App, t: &Theme, k: &Kit) -> Section {
    Section::boxed(
        "watching",
        "Watching",
        "watch streams stage view sound",
        vec![
            item(
                "Hide streams you don't watch",
                "hide streams not watched unwatched joined unjoined others previews also live stage",
                form_row(
                    t,
                    "Hide streams you don't watch",
                    Some("They wait as buttons under the stage."),
                    switch(
                        "hide-unjoined",
                        "Hide streams you don't watch",
                        s.stream_view.hide_unjoined,
                        true,
                        k,
                        |_, on| Message::HideUnjoinedStreams(on),
                    ),
                ),
            ),
            item(
                "Even out streams",
                "even out streams stream sound audio level loudness quiet loud normalize normalise equalize volume",
                form_row(
                    t,
                    "Even out streams",
                    Some("Turns quiet streams up and loud ones down, a little under voices."),
                    switch(
                        "even-out-streams",
                        "Even out streams",
                        s.even_out_streams,
                        true,
                        k,
                        |_, on| Message::EvenOutStreams(on),
                    ),
                ),
            ),
            item(
                "Lower streams while someone talks",
                "lower streams while someone talks voice speech speaking duck ducking quieter turn down stream sound audio volume attenuate",
                form_row(
                    t,
                    "Lower streams while someone talks",
                    Some(
                        "They come back once nobody has spoken for a moment. Music bots don't count.",
                    ),
                    switch(
                        "lower-streams",
                        "Lower streams while someone talks",
                        s.home.streaming.surfaces.lower(),
                        true,
                        k,
                        |_, on| Message::LowerStreams(on),
                    ),
                ),
            ),
        ],
    )
}

/// What you share yourself.
fn sharing_section(s: &App, t: &Theme, k: &Kit) -> Section {
    let name = "Share again by itself";
    let rows = vec![
        item(
            name,
            "share again by itself after an update resume continue stream streaming screen window \
             camera restart connection lost dropped reconnect",
            form_row(
                t,
                name,
                Some(
                    "After an update or a lost connection, what you were sharing goes live again \
                     as it was.",
                ),
                switch(
                    "share-after-update",
                    name,
                    s.share_after_update,
                    true,
                    k,
                    |_, on| Message::ShareAfterUpdate(on),
                ),
            ),
        ),
        Row {
            terms: "frame rate fps resolution bitrate bandwidth 4k 1080p 60".into(),
            ..found_at("Stream quality", title_key("streaming"))
        },
    ];
    Section::boxed(
        "streaming",
        "Sharing",
        "stream share screen video quality bitrate resolution frame rate fps",
        rows,
    )
    .note(group_note(
        t,
        "You choose quality and frame rate when you go live.",
    ))
}

/// How shares are captured and encoded, both Windows only.
fn capture_rows(s: &App, t: &Theme, k: &Kit) -> Vec<Row> {
    let options = s.stream_options;
    vec![
        item(
            "Hardware AV1 encoding",
            "hardware av1 encoding nvidia nvenc gpu graphics card codec vp8 cpu share screen",
            form_row(
                t,
                "Hardware AV1 encoding",
                Some(
                    "Takes the work off the CPU on NVIDIA RTX 40 series cards and newer, from \
                     your next share on.",
                ),
                switch(
                    "hardware-av1",
                    "Hardware AV1 encoding",
                    options.hardware_av1,
                    true,
                    k,
                    |_, on| Message::StreamingHardwareAv1(on),
                ),
            ),
        ),
        item(
            "Fast capture",
            "fast capture gpu game stall screen window standard share black frozen freezes",
            form_row(
                t,
                "Fast capture",
                Some(
                    "Captures on the graphics card, from your next share on. Turn it off if your \
                     picture stays black or freezes.",
                ),
                switch(
                    "fast-capture",
                    "Fast capture",
                    options.fast_capture,
                    true,
                    k,
                    |_, on| Message::StreamingFastCapture(on),
                ),
            ),
        ),
    ]
}
