//! The dialog that starts or changes a share: what to show, who may watch, picture and sound.

use rune::{Color, Cx, El, SurfaceFit, Tx, col, el, icon, row, text};
use rune_kit::{Dialog, Kit, Switch};

use super::super::dispatch::dispatch;
use super::super::icons;
use super::super::theme::{Theme, radius, size, ty};
use super::super::widgets::{
    Range, Variant, button, choice, choice_of_words, choice_to_confirm, choice_with_help, divider,
    faint, fold_button, icon_button, lit_dot, meter, muted, picker, pulse, slider,
};
use super::live_bar::{request_inline, share_name, watching_words};
use super::quick_share::{APP_AUDIO_NOTE, INCLUDE_APP_SOUND, INCLUDE_SOUND, SYSTEM_AUDIO_NOTE};
use crate::monster::facts::thousands;
use crate::streaming::publishing::{
    Access, CAMERA_QUALITY, Preset, PreviewState, Resolution, ShareSource, SourceGroup, SourceKind,
    Status, Struggle, Subject,
};
use crate::{App, Message, streaming};

/// What to share, laid out rather than behind a menu: Screen, Window or Camera, then the
/// screens as small pictures to click, or the windows or cameras as rows beside a picture of the
/// chosen one. The main screen starts chosen, so Go Live works at once. `rows` is how many of
/// those rows show at a time.
fn source_picker(s: &App, t: &Theme, k: &Kit, rows: f32) -> El {
    let sharing = &s.server().streaming.sharing;
    let groups: Vec<SourceGroup> = SourceGroup::ALL
        .into_iter()
        .filter(|group| {
            sharing
                .sources
                .iter()
                .any(|source| SourceGroup::of(&source.kind) == *group)
        })
        .collect();
    let current = sharing
        .selected
        .as_ref()
        .map(|source| SourceGroup::of(&source.kind))
        .or(s.ui.share_group)
        .filter(|group| groups.contains(group))
        .or(groups.first().copied());
    let mut header = row().w_full().gap(10.0).center_y();
    header = if groups.is_empty() {
        header.child(muted(
            t,
            if sharing.loading {
                "Looking for screens, windows and cameras…"
            } else {
                "No screen, window or camera found."
            },
        ))
    } else {
        header.child(choice(
            t,
            "share-group",
            "What to share",
            groups
                .iter()
                .map(|group| {
                    (
                        group_icon(*group),
                        group.label(),
                        Message::ShareGroup(*group),
                    )
                })
                .collect(),
            current.and_then(|current| groups.iter().position(|group| *group == current)),
        ))
    };
    header = header.child(el().grow(1.0)).child(icon_button(
        t,
        "find-sources",
        &icons::REFRESH,
        "Refresh screens, windows and cameras",
        Variant::Ghost,
        // Also while it looks, when a press changes nothing: switched off, it would hand the
        // keyboard to the dialog's close button.
        Some(Message::RefreshShareSources),
    ));
    let picker = col().key("share-source").w_full().gap(12.0).child(header);
    match current {
        Some(SourceGroup::Screen) => picker.child(screen_tiles(s, t)),
        Some(group) => picker.child(source_rows(s, t, k, group, rows)),
        None => picker,
    }
}

fn group_icon(group: SourceGroup) -> &'static rune::Icon {
    match group {
        SourceGroup::Screen => &icons::MONITOR,
        SourceGroup::Window => &icons::APP_WINDOW,
        SourceGroup::Camera => &icons::VIDEO,
    }
}

/// Every screen as a small picture with its name below; a click picks it.
fn screen_tiles(s: &App, t: &Theme) -> El {
    let sharing = &s.server().streaming.sharing;
    let mut tiles = row()
        .key("share-screens")
        .w_full()
        .gap(SHARE_TILE_GAP)
        .flex_wrap();
    let mut screens: Vec<&ShareSource> = sharing
        .sources
        .iter()
        .filter(|source| SourceGroup::of(&source.kind) == SourceGroup::Screen)
        .collect();
    screens.sort_by_key(|source| !s.ui.quick_sources.iter().any(|q| q.kind == source.kind));
    for (index, source) in screens.into_iter().enumerate() {
        let on = sharing.selected.as_ref() == Some(source);
        let busy = sharing.in_use(source);
        let mut tile = col()
            .key(format!("share-screen-{index}"))
            .role("radio")
            .checked(on)
            .label(source.name.clone())
            .w(SHARE_TILE_WIDTH)
            .gap(6.0)
            .child(source_frame(s, t, Some(source), on))
            .child(
                text(if busy {
                    format!("{} · {IN_USE}", source.name)
                } else {
                    source.name.clone()
                })
                .font(ty::CAPTION)
                .color(if on { t.text } else { t.muted })
                .truncate_fade()
                .a11y_hidden(),
            );
        if busy {
            tile = tile.opacity(0.5).help(IN_USE_HELP);
        } else if on {
            // Still in reach of Tab, which stands here after it was chosen.
            tile =
                tile.focusable(true)
                    .radius(radius::ROW)
                    .focus_ring(2.0, 2.0, t.accent.alpha(0.7));
        } else {
            tile = tile
                .focusable(true)
                .radius(radius::ROW)
                .focus_ring(2.0, 2.0, t.accent.alpha(0.7))
                .cursor(rune::Cursor::Pointer)
                .on_press(super::super::send(Message::ShareSource(source.clone())));
        }
        tiles = tiles.child(tile);
    }
    tiles
}

/// A source's picture at tile size: the still once taken, outlined in the accent while chosen.
fn source_frame(s: &App, t: &Theme, source: Option<&ShareSource>, on: bool) -> El {
    let sharing = &s.server().streaming.sharing;
    let caption = |words: &'static str| {
        text(words)
            .font(ty::CAPTION)
            .color(Color::WHITE.alpha(0.6))
            .align(rune::Align::Center)
            .w_full()
            .wrap()
    };
    let content = match source {
        None => caption("Pick one on the right"),
        // A Mac asks which screen or window once sharing starts, with its own previews.
        Some(source) if source.kind == SourceKind::Screen(None) => col()
            .w_full()
            .gap(6.0)
            .center()
            .px(10.0)
            .child(icon(&icons::MONITOR_UP, 18.0).color(Color::WHITE.alpha(0.6)))
            .child(caption("Your Mac asks which one when you go live")),
        Some(source) => match sharing.preview(source) {
            Some(PreviewState::Ready(pixels)) => {
                el().w_full().h_full().pixels_fit(pixels, SurfaceFit::Fit)
            }
            Some(PreviewState::Unavailable) => caption("No preview"),
            _ => pulse(t.accent),
        },
    };
    // The outline lies over the picture's edge, so every tile starts on the dialog's edge,
    // chosen or not.
    el().w(SHARE_TILE_WIDTH)
        .h(SHARE_TILE_HEIGHT)
        .radius(radius::ROW)
        .clip_rounded(radius::ROW)
        .fill(Color::BLACK)
        .center()
        .child(content)
        .child(
            el().absolute(0.0, 0.0)
                .w_full()
                .h_full()
                .radius(radius::ROW)
                .border(
                    if on { 2.0 } else { 1.0 },
                    if on { t.accent } else { t.hairline },
                )
                .a11y_hidden(),
        )
}

/// Windows or cameras as rows, the game being played first, beside a picture of the chosen one.
fn source_rows(s: &App, t: &Theme, k: &Kit, group: SourceGroup, shown: f32) -> El {
    let sharing = &s.server().streaming.sharing;
    let game = |source: &ShareSource| {
        group == SourceGroup::Window && s.ui.quick_sources.iter().any(|q| q.kind == source.kind)
    };
    let mut sources: Vec<&ShareSource> = sharing
        .sources
        .iter()
        .filter(|source| SourceGroup::of(&source.kind) == group)
        .collect();
    sources.sort_by_key(|source| !game(source));
    let mut rows = col().key("share-rows").w_full().gap(2.0);
    for (index, source) in sources.iter().enumerate() {
        let on = sharing.selected.as_ref() == Some(*source);
        let busy = sharing.in_use(source);
        let glyph = if game(source) {
            &icons::GAMEPAD
        } else {
            group_icon(group)
        };
        let mut line = row()
            .key(format!("share-row-{index}"))
            .role("radio")
            .checked(on)
            .label(source.name.clone())
            .w_full()
            .h(SHARE_ROW)
            .px(8.0)
            .gap(8.0)
            .center_y()
            .radius(radius::ROW)
            .child(
                icon(glyph, 14.0)
                    .color(if on { t.accent } else { t.muted })
                    .a11y_hidden(),
            )
            .child(
                text(source.name.clone())
                    .font(ty::BODY)
                    .color(if on { t.text } else { t.muted })
                    .truncate_fade()
                    .grow(1.0)
                    .min_w(0.0)
                    .a11y_hidden(),
            )
            .children(busy.then(|| faint(t, IN_USE)));
        line = if busy {
            line.opacity(0.6).help(IN_USE_HELP)
        } else if on {
            line.fill(t.wash(0.08))
                .focusable(true)
                .focus_ring(2.0, -2.0, t.accent.alpha(0.7))
        } else {
            line.focusable(true)
                .focus_ring(2.0, -2.0, t.accent.alpha(0.7))
                .cursor(rune::Cursor::Pointer)
                .hover(t.wash(0.05))
                .press(t.wash(0.09))
                .on_press(super::super::send(Message::ShareSource((*source).clone())))
        };
        rows = rows.child(line);
    }
    let chosen = sharing
        .selected
        .as_ref()
        .filter(|source| SourceGroup::of(&source.kind) == group);
    row()
        .key("share-pick")
        .w_full()
        .gap(SHARE_TILE_GAP)
        .items_start()
        .child(source_frame(s, t, chosen, chosen.is_some()))
        .child(
            el().grow(1.0).min_w(0.0).child(
                k.scroll_bar(
                    col()
                        .key("share-rows-scroll")
                        .w_full()
                        .max_h(SHARE_ROW * shown + 8.0)
                        .scroll(rune::ScrollSpec {
                            stick_bottom: false,
                        })
                        .scroll_edge_fade(8.0)
                        .child(rows),
                ),
            ),
        )
}

/// What a source already shared says in the picker.
const IN_USE: &str = "Sharing";

const IN_USE_HELP: &str =
    "You share this already. Its line above the voice buttons changes or stops it.";

/// How wide the dialog is that chooses and changes what you share.
pub const SHARE_DIALOG: f32 = 560.0;

/// Choosing what to share, who may watch, its sound and its quality; or, for a running share,
/// who watches, and what of that can change while it is live.
pub fn share_dialog(s: &App, cx: &mut Cx<App>, t: &Theme, k: &Kit, layer: &mut Vec<El>) {
    if !s.server().streaming.share_open {
        return;
    }
    let sharing = &s.server().streaming.sharing;
    let editing = sharing.editing_share();
    let mut menus = Vec::new();
    let height = cx
        .layout_size("window")
        .map_or(s.window_size.1, |size| size[1]);
    let actions;
    let mut body = col().key("share-body").w_full().px(16.0).pb(4.0).gap(14.0);
    if let Some(status) = editing {
        // One line on what runs, then who watches, then the settings that change live.
        body = body.child(running_line(t, status));
        for (id, name, ready) in &status.viewers {
            body = body.child(
                row()
                    .key(format!("viewer-{id}"))
                    .gap(8.0)
                    .center_y()
                    .child(lit_dot(if *ready { t.good } else { t.fair }))
                    .child(
                        text(format!(
                            "{name} · {}",
                            if *ready { "Connected" } else { "Connecting…" }
                        ))
                        .font(ty::BODY)
                        .color(t.text),
                    ),
            );
        }
        for (id, name) in &status.requests {
            body = body.child(request_inline(s, t, status, *id, name));
        }
        // Sound and quality change while live; what is shared and who may watch stay.
        body = body.child(divider(t)).child(audio_field(s, t, k));
        body = quality_fields(s, t, k, body, &mut menus);
        actions = row()
            .w_full()
            .gap(size::GAP)
            .child(el().grow(1.0))
            .child(button(
                t,
                "close-share",
                "Close",
                None,
                Variant::Secondary,
                Some(Message::CloseShare),
            ))
            .child(button(
                t,
                "stop-sharing-dialog",
                "Stop Sharing",
                Some(&icons::STOP),
                Variant::Danger,
                Some(Message::StopSharing(Some(status.key))),
            ));
    } else {
        // What people get to see and who they are comes first, and stays in view in the
        // smallest window.
        let rows = if height < 600.0 { 3.5 } else { 4.5 };
        body = body
            .child(source_picker(s, t, k, rows))
            .child(privacy_field(s, t))
            .child(audio_field(s, t, k));
        // Two windows each send their own app's sound.
        let alone = |kind: Option<&SourceKind>| kind.is_some_and(SourceKind::sounds_alone);
        let window = alone(sharing.shown_kind());
        if sharing.audio
            && (sharing.shares.iter())
                .any(|share| share.asks_sound() && !(window && alone(share.kind.as_ref())))
        {
            body = body.child(faint(
                t,
                "Your other share sends this sound already; whoever watches both hears it twice.",
            ));
        }
        // The keyboard is with the dialog as it opens, not on its close button, so that Return
        // goes live as soon as there is something to share.
        body = quality_fields(s, t, k, body, &mut menus)
            .focusable(true)
            .tab_index(-1)
            .autofocus();
        let ready = sharing
            .selected
            .as_ref()
            .is_some_and(|source| !sharing.in_use(source));
        actions = row()
            .w_full()
            .gap(size::GAP)
            .center_y()
            .child(el().grow(1.0))
            .child(button(
                t,
                "cancel-share",
                "Cancel",
                None,
                Variant::Secondary,
                Some(Message::CloseShare),
            ))
            .child(
                button(
                    t,
                    "start-sharing",
                    "Go Live",
                    Some(&icons::SCREEN_SHARE),
                    Variant::Primary,
                    (ready && !sharing.full()).then_some(Message::StartSharing),
                )
                .default_button(),
            );
    }
    Dialog::new(
        "share",
        if editing.is_some() {
            "Share Options"
        } else if sharing.active() {
            "Share Something Else"
        } else {
            "Share"
        },
    )
    .open(true)
    .fit()
    .width(SHARE_DIALOG)
    .on_close(|s: &mut App| {
        let _ = s.update(Message::CloseShare);
        s.sync_fields();
    })
    .child(
        k.scroll_bar(
            col()
                .key("share-scroll")
                .w_full()
                .min_h(0.0)
                .max_h((height - SHARE_FRAME - 2.0 * SHARE_MARGIN).max(220.0))
                .scroll(rune::ScrollSpec {
                    stick_bottom: false,
                })
                .scroll_edge_fade(12.0)
                .child(body),
        ),
    )
    .child(el().w_full().padding(16.0).child(actions))
    .build(k, layer);
    layer.extend(menus);
}

/// What the share dialog's title and its buttons take of its height.
const SHARE_FRAME: f32 = 110.0;

/// What stays free over and under the centred dialog. On Windows that is where the in-app
/// window buttons are.
const SHARE_MARGIN: f32 = if cfg!(windows) {
    size::HEADER + 4.0
} else {
    16.0
};

/// A running share in one line: what it shows, how many watch and who may, or that it is on its
/// way and what it waits for.
fn running_line(t: &Theme, status: &Status) -> El {
    let note = if status.live {
        format!("{} · {}", watching_words(status), status.access.label())
    } else {
        format!("Going live · {}", status.detail)
    };
    let part = |words: String| text(words).shrink().min_w(0.0).truncate_fade();
    row()
        .key("share-running")
        .w_full()
        .gap(8.0)
        .center_y()
        .child(if status.live {
            lit_dot(t.live)
        } else {
            pulse(t.live)
        })
        .child(part(share_name(status)).font(ty::BODY_STRONG).color(t.text))
        .child(part(format!("· {note}")).font(ty::SMALL).color(t.muted))
}

/// Who may watch what you are about to share, with what that means beside it.
fn privacy_field(s: &App, t: &Theme) -> El {
    let access = s.server().streaming.sharing.access;
    let options = Access::ALL.iter().map(|access| {
        let glyph = match access {
            Access::Public => &icons::GLOBE,
            Access::Private => &icons::LOCK,
        };
        (glyph, access.label(), Message::ShareAccess(*access))
    });
    col()
        .key("share-privacy-field")
        .w_full()
        .gap(10.0)
        .child(field_label(t, "Privacy"))
        .child(
            row()
                .w_full()
                .gap(12.0)
                .center_y()
                // It starts on Private, so a press on that is a choice as well.
                .child(choice_to_confirm(
                    t,
                    "share-privacy",
                    "Privacy",
                    options.collect(),
                    Access::ALL.iter().position(|a| *a == access),
                ))
                .child(faint(t, access.help()).grow(1.0).min_w(0.0).truncate_fade()),
        )
}

/// Performance or Quality, with one line saying what it sends and a toggle for every value one
/// by one. Editing a value there makes the line read "Custom" until a preset is picked again.
/// For a camera, what one starts with comes first.
fn quality_fields(s: &App, t: &Theme, k: &Kit, body: El, menus: &mut Vec<El>) -> El {
    let sharing = &s.server().streaming.sharing;
    let quality = sharing.quality;
    let camera = (sharing.subject == Subject::Camera).then(|| {
        (
            &icons::VIDEO,
            "Camera",
            "1080p at 30 fps: a smooth picture that leaves room for a screen beside it",
            Message::ShareQuality(CAMERA_QUALITY),
        )
    });
    let preset = if camera.is_some() && quality == CAMERA_QUALITY {
        Some(0)
    } else {
        let place = Preset::ALL
            .iter()
            .position(|p| Some(*p) == quality.preset());
        place.map(|place| place + usize::from(camera.is_some()))
    };
    let advanced = s.ui.share_advanced;
    let choices = row().w_full().gap(16.0).items_end().child(
        col()
            .gap(10.0)
            .child(field_label(t, "Preset"))
            .child(choice_with_help(
                t,
                "share-preset",
                "Preset",
                camera
                    .into_iter()
                    .chain(Preset::ALL.iter().map(|p| {
                        let glyph = match p {
                            Preset::Performance => &icons::GAUGE,
                            Preset::Smooth => &icons::GAMEPAD,
                            Preset::Quality => &icons::SPARKLES,
                        };
                        (
                            glyph,
                            p.label(),
                            p.help(),
                            Message::ShareQuality(p.quality()),
                        )
                    }))
                    .collect(),
                preset,
            )),
    );
    let mut line = format!(
        "{} · {} fps · up to {:.1} Mbit/s per viewer",
        quality.resolution.label(),
        quality.frame_rate,
        quality.upload_mbps(),
    );
    let total = format!(
        "{:.0} Mbit/s of your upload with {} watching",
        quality.upload_mbps() * streaming::publishing::MAX_VIEWERS as f64,
        streaming::publishing::MAX_VIEWERS
    );
    if preset.is_none() {
        line = format!("Custom · {line}");
    }
    let body = body.child(choices).child(
        row()
            .w_full()
            .gap(8.0)
            .center_y()
            .mt(-6.0)
            .child(
                el().grow(1.0)
                    .min_w(0.0)
                    .child(faint(t, line).truncate_fade().help(total)),
            )
            .child(
                fold_button(
                    t,
                    "share-advanced",
                    "Advanced",
                    advanced,
                    super::super::send(Message::ShareAdvanced(!advanced)),
                )
                .mr(-6.0)
                // In a small window they open under the dialog's edge: bring them up.
                .chain_on_press(move |_: &mut App, tx: &mut Tx| {
                    if !advanced {
                        tx.scroll_to_bottom("share-scroll");
                    }
                }),
            ),
    );
    // Right under the toggle that opens them.
    if advanced {
        advanced_fields(s, t, k, body, menus)
    } else {
        body
    }
}

/// Resolution, frame rate, bitrates, what gives way, and the audio output, one by one.
fn advanced_fields(s: &App, t: &Theme, k: &Kit, body: El, menus: &mut Vec<El>) -> El {
    let sharing = &s.server().streaming.sharing;
    let quality = sharing.quality;
    let mut body = body
        .child(
            row()
                .w_full()
                .gap(16.0)
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(10.0)
                        .child(field_label(t, "Resolution"))
                        .child(resolution_picker(s, k, menus)),
                )
                .child(col().grow(1.0).min_w(0.0).child(quality_slider(
                    t,
                    "share-fps",
                    "Frame rate",
                    quality.frame_rate as i32,
                    format!("{} fps", quality.frame_rate),
                    Range {
                        min: 5,
                        max: 60,
                        step: 1,
                        key_step: 1,
                    },
                    |s: &App| s.server().streaming.sharing.quality.frame_rate as i32,
                    |value| Message::ShareFrameRate(value as u32),
                ))),
        )
        .child(quality_slider(
            t,
            "share-video-bitrate",
            "Video bitrate per viewer",
            quality.video_kbps as i32,
            format!("{} kbit/s", thousands(quality.video_kbps)),
            Range {
                min: 250,
                max: 20_000,
                step: 50,
                key_step: 50,
            },
            |s: &App| s.server().streaming.sharing.quality.video_kbps as i32,
            |value| Message::ShareVideoBitrate(value as u32),
        ))
        .child(field_label(t, "When the connection struggles"))
        .child(
            row().child(choice_of_words(
                t,
                "share-struggle",
                "When the connection struggles",
                Struggle::ALL
                    .iter()
                    .map(|way| (way.label().to_owned(), Message::ShareStruggle(*way)))
                    .collect(),
                Struggle::ALL.iter().position(|s| *s == quality.struggle),
            )),
        );
    if sharing.audio {
        let outputs: Vec<String> = s.devices.outputs.iter().map(|d| d.name.clone()).collect();
        // A chosen output that's unplugged stays chosen, and says so.
        let current = s.share_sound_output().map(|device| {
            if s.devices.outputs.contains(&device) {
                device.name
            } else {
                format!("{} (not connected)", device.name)
            }
        });
        // An app is recorded on whichever output it plays.
        if !sharing.shown_kind().is_some_and(SourceKind::sounds_alone) {
            body = body
                .child(field_label(t, "Take the sound from"))
                .child(picker(
                    k,
                    s,
                    "share-output",
                    outputs,
                    current.as_deref(),
                    "Headphones or speakers",
                    true,
                    SHARE_WIDTH,
                    {
                        let outputs = s.devices.outputs.clone();
                        move |index| Message::ShareAudioOutput(outputs[index].clone())
                    },
                    menus,
                ));
        }
        body = body.child(quality_slider(
            t,
            "share-audio-bitrate",
            "Sound bitrate per viewer",
            quality.audio_kbps as i32,
            format!("{} kbit/s", quality.audio_kbps),
            Range {
                min: 32,
                max: 320,
                step: 16,
                key_step: 16,
            },
            |s: &App| s.server().streaming.sharing.quality.audio_kbps as i32,
            |value| Message::ShareAudioBitrate(value as u32),
        ));
    }
    body
}

/// Whether your PC's sound goes along, in the words the stage's switch has, or for a window
/// its app's. While a share runs with it, how loud it is shows right under, or that it can't be
/// had at the moment.
fn audio_field(s: &App, t: &Theme, k: &Kit) -> El {
    let sharing = &s.server().streaming.sharing;
    let now = sharing.editing_share().and_then(|share| {
        if share.sound_lost {
            let words = "It can't be recorded right now. It follows as soon as it can.";
            Some(faint(t, words))
        } else {
            let level = share.audio_level.min(1.0);
            (share.system_audio).then(|| meter(t, "share-audio-level", level, t.live))
        }
    });
    let (label, note) = if sharing.shown_kind().is_some_and(SourceKind::sounds_alone) {
        (INCLUDE_APP_SOUND, APP_AUDIO_NOTE)
    } else {
        (INCLUDE_SOUND, SYSTEM_AUDIO_NOTE)
    };
    let line = row()
        .w_full()
        .gap(16.0)
        .center_y()
        .help(note)
        .child(
            text(label)
                .font(ty::BODY)
                .color(t.text)
                .grow(1.0)
                .min_w(0.0),
        )
        .child(
            Switch::new(sharing.audio)
                .label(label)
                .hide_label()
                .on_toggle_tx(move |s: &mut App, tx| {
                    let next = !s.server().streaming.sharing.audio;
                    dispatch(s, tx, Message::ShareAudio(next));
                })
                .build(k)
                .key("share-audio")
                .no_press_on_return(),
        );
    col()
        .key("share-audio-field")
        .w_full()
        .gap(8.0)
        .child(line)
        .children(now)
}

fn resolution_picker(s: &App, k: &Kit, menus: &mut Vec<El>) -> El {
    picker(
        k,
        s,
        "share-resolution",
        Resolution::ALL
            .iter()
            .map(|resolution| resolution.label().to_owned())
            .collect(),
        Some(s.server().streaming.sharing.quality.resolution.label()),
        "Resolution",
        true,
        (SHARE_WIDTH - 16.0) / 2.0,
        |index| Message::ShareResolution(Resolution::ALL[index]),
        menus,
    )
}

/// The width inside the share dialog's edges, which its pickers span.
const SHARE_WIDTH: f32 = SHARE_DIALOG - 32.0;

/// Three source pictures fill the dialog's width, 16:9 like most screens.
const SHARE_TILE_GAP: f32 = 12.0;

const SHARE_TILE_WIDTH: f32 = (SHARE_WIDTH - 2.0 * SHARE_TILE_GAP) / 3.0;

const SHARE_TILE_HEIGHT: f32 = SHARE_TILE_WIDTH * 9.0 / 16.0;

const SHARE_ROW: f32 = 28.0;

fn field_label(t: &Theme, label: &str) -> El {
    text(label.to_owned())
        .font(ty::LABEL)
        .color(t.muted)
        .mb(-6.0)
}

#[allow(clippy::too_many_arguments)]
fn quality_slider(
    t: &Theme,
    key: &str,
    label: &str,
    value: i32,
    spoken: String,
    range: Range,
    current: fn(&App) -> i32,
    on_change: fn(i32) -> Message,
) -> El {
    col()
        .w_full()
        .gap(8.0)
        .child(
            row()
                .w_full()
                .center_y()
                .child(text(label.to_owned()).font(ty::LABEL).color(t.muted))
                .child(el().grow(1.0))
                .child(text(spoken.clone()).font(ty::NUMERIC).color(t.text)),
        )
        .child(slider(
            t, key, label, value, spoken, range, current, on_change,
        ))
}
