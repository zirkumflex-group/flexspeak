//! Sharing: the dialog, what runs, and what is said when it ends or fails.

use std::time::Instant;

use super::connected::{connected, connected_quiet};
use super::evening::{evening, evening_fullscreen};
use super::servers::four_servers;
use super::watching::{Drawn, publish_once, watch};
use crate::alerts::Source;
use crate::{App, SettingsPage, client, hub};

scenes! {
    share, share_opened, share_windows, share_camera, share_mac, share_advanced, share_custom,
    share_quick, share_private, share_quick_no_game, share_quick_streams, sharing,
    sharing_stream_options, sharing_options_starting, sharing_options_full, sharing_alone,
    sharing_sound, sharing_audio_off, sharing_audio_no_device, sharing_dialog_audio_no_device,
    sharing_sound_lost, sharing_dialog_sound_lost, sharing_sound_starting, sharing_viewer_trouble,
    sharing_not_started, not_shared_again, sharing_drops, sharing_waits_for_window,
    sharing_waits_for_channel, sharing_broke_off, sharing_requests, share_ended, share_ended_moved,
    sharing_request_full, sharing_request_fullscreen, sharing_request_settings,
    sharing_request_elsewhere, sharing_preview, sharing_preview_hover, sharing_screen_hover,
    sharing_starting, sharing_starting_two, sharing_two, sharing_two_request, sharing_three,
    sharing_two_watching, sharing_two_watching_hover, share_another,
}

pub fn share_sources(s: &mut App) {
    use crate::streaming::publishing::{ShareSource, SourceKind};
    s.server_mut().streaming.sharing.sources = vec![
        ShareSource {
            kind: SourceKind::Screen(Some(1)),
            name: "Built-in Retina Display".into(),
        },
        ShareSource {
            kind: SourceKind::Window(2),
            name: "Code — flexspeak".into(),
        },
        ShareSource {
            kind: SourceKind::Camera("demo-camera".into()),
            name: "Camera · Built-in camera".into(),
        },
    ];
    s.server_mut().streaming.sharing.selected =
        s.server_mut().streaming.sharing.sources.first().cloned();
    let source = s.server().streaming.sharing.selected.clone().unwrap();
    let (width, height) = (320_u32, 180_u32);
    let rgba = (0..height)
        .flat_map(|y| (0..width).map(move |x| (x, y)))
        .flat_map(|(x, y)| {
            let band = ((x + y) / 24).is_multiple_of(2);
            [
                30,
                if band { 70 } else { 90 },
                if band { 130 } else { 160 },
                255_u8,
            ]
        })
        .collect();
    let sharing = &mut s.server_mut().streaming.sharing;
    assert!(sharing.begin_preview(&source));
    sharing.finish_preview(
        &source,
        Some(crate::streaming::publishing::Still {
            width,
            height,
            rgba,
        }),
    );
}

pub fn share_quick_no_game(s: &mut App) {
    use crate::streaming::publishing::{ShareSource, SourceKind};
    connected_quiet(s);
    s.ui.quick_sources = vec![ShareSource {
        kind: SourceKind::Screen(Some(0)),
        name: "Main screen".into(),
    }];
}

pub fn share_quick(s: &mut App) {
    use crate::streaming::publishing::{ShareSource, SourceKind};
    share_quick_no_game(s);
    s.ui.quick_sources.push(ShareSource {
        kind: SourceKind::Window(2),
        name: "Counter-Strike 2".into(),
    });
}

/// Someone else is live, so the pane is theirs and going live moves above the voice buttons.
pub fn share_quick_streams(s: &mut App) {
    use crate::streaming::publishing::{ShareSource, SourceKind};
    connected(s);
    s.ui.quick_sources = vec![
        ShareSource {
            kind: SourceKind::Screen(Some(0)),
            name: "Main screen".into(),
        },
        ShareSource {
            kind: SourceKind::Window(2),
            name: "Counter-Strike 2".into(),
        },
    ];
}

pub fn share(s: &mut App) {
    connected(s);
    share_sources(s);
    s.server_mut().streaming.share_open = true;
}

/// A stand-in picture of a source, striped in its own colours.
fn fake_still(dark: [u8; 3], light: [u8; 3]) -> crate::streaming::publishing::Still {
    let (width, height) = (320_u32, 180_u32);
    let rgba = (0..height)
        .flat_map(|y| (0..width).map(move |x| (x, y)))
        .flat_map(|(x, y)| {
            let [r, g, b] = if ((x + y) / 24).is_multiple_of(2) {
                dark
            } else {
                light
            };
            [r, g, b, 255_u8]
        })
        .collect();
    crate::streaming::publishing::Still {
        width,
        height,
        rgba,
    }
}

/// Gives every preview the dialog asked for a stand-in picture, as if each capture came back.
fn finish_share_previews(s: &mut App) {
    let colours = [
        ([30, 70, 130], [30, 90, 160]),
        ([60, 40, 90], [80, 55, 120]),
        ([35, 80, 60], [45, 105, 80]),
        ([90, 60, 30], [120, 80, 40]),
    ];
    let sharing = &mut s.server_mut().streaming.sharing;
    let taking: Vec<_> = sharing
        .previews
        .iter()
        .filter(|preview| {
            matches!(
                preview.state,
                crate::streaming::publishing::PreviewState::Taking
            )
        })
        .map(|preview| preview.source.clone())
        .collect();
    for source in taking {
        let index = sharing
            .sources
            .iter()
            .position(|other| *other == source)
            .unwrap_or(0);
        let (dark, light) = colours[index % colours.len()];
        sharing.finish_preview(&source, Some(fake_still(dark, light)));
    }
}

/// The dialog as the voice panel's share button opens it: the screens, windows and cameras
/// were just found and nothing was picked by hand, so the main screen is.
pub fn share_opened(s: &mut App) {
    use crate::streaming::publishing::{ShareSource, SourceKind};
    connected(s);
    s.ui.quick_sources = vec![
        ShareSource {
            kind: SourceKind::Screen(Some(1)),
            name: "Main screen".into(),
        },
        ShareSource {
            kind: SourceKind::Window(2),
            name: "Counter-Strike 2".into(),
        },
    ];
    s.server_mut().streaming.share_open = true;
    s.server_mut().streaming.sharing.loading = true;
    let window = |id, name: &str| ShareSource {
        kind: SourceKind::Window(id),
        name: name.into(),
    };
    let sources = vec![
        ShareSource {
            kind: SourceKind::Screen(Some(0)),
            name: "Screen 2".into(),
        },
        ShareSource {
            kind: SourceKind::Screen(Some(1)),
            name: "Main screen".into(),
        },
        window(3, "flexspeak — Visual Studio Code"),
        window(4, "Spotify Premium"),
        window(2, "Counter-Strike 2"),
        window(5, "Patch notes — Firefox"),
        window(6, "File Explorer"),
        window(7, "Steam"),
        ShareSource {
            kind: SourceKind::Camera("demo-camera".into()),
            name: "Camera · Built-in camera".into(),
        },
    ];
    let _ = s.update(crate::Message::ShareSources(Ok(sources)));
    finish_share_previews(s);
}

/// Window picked: the game being played is chosen and listed first, the others below it.
pub fn share_windows(s: &mut App) {
    use crate::streaming::publishing::SourceGroup;
    share_opened(s);
    let _ = s.update(crate::Message::ShareGroup(SourceGroup::Window));
    finish_share_previews(s);
}

/// Camera picked: it starts with a quality of its own, first among the presets.
pub fn share_camera(s: &mut App) {
    use crate::streaming::publishing::SourceGroup;
    share_opened(s);
    let _ = s.update(crate::Message::ShareGroup(SourceGroup::Camera));
    finish_share_previews(s);
}

/// On a Mac the system asks which screen or window once sharing starts, so the one tile says so.
pub fn share_mac(s: &mut App) {
    use crate::streaming::publishing::{ShareSource, SourceKind};
    connected(s);
    s.server_mut().streaming.share_open = true;
    s.server_mut().streaming.sharing.loading = true;
    let sources = vec![
        ShareSource {
            kind: SourceKind::Screen(None),
            name: "Screen or window".into(),
        },
        ShareSource {
            kind: SourceKind::Camera("demo-camera".into()),
            name: "FaceTime HD Camera".into(),
        },
    ];
    let _ = s.update(crate::Message::ShareSources(Ok(sources)));
}

/// Every value one by one, and what gives way when the connection struggles.
pub fn share_advanced(s: &mut App) {
    share(s);
    s.ui.share_advanced = true;
}

/// A value changed on the Advanced tab: the simple tab picks neither preset and says so.
pub fn share_custom(s: &mut App) {
    share(s);
    s.server_mut().streaming.sharing.quality.frame_rate = 60;
}

/// Sharing with your PC's sound going out: its button is lit.
pub fn sharing_sound(s: &mut App) {
    sharing(s);
    let status = first_share(s);
    status.audio_frames = 1200;
    status.audio_level = 0.45;
}

/// Sharing without your PC's sound: its button is crossed out.
pub fn sharing_audio_off(s: &mut App) {
    sharing(s);
    s.server_mut().streaming.sharing.audio = false;
    first_share(s).system_audio = false;
}

/// The sound button was pressed with no output to take your PC's sound from: it stays off and a
/// notice says why, rather than nothing happening.
pub fn sharing_audio_no_device(s: &mut App) {
    sharing_audio_off(s);
    no_system_audio_device(s);
}

/// The same from the open dialog of the running share: the switch stays off.
pub fn sharing_dialog_audio_no_device(s: &mut App) {
    sharing_stream_options(s);
    s.server_mut().streaming.sharing.audio = false;
    first_share(s).system_audio = false;
    no_system_audio_device(s);
}

/// The headset the sound came from went away and no other output works: the share carries on,
/// its sound button is off, and a notice says so once.
pub fn sharing_sound_lost(s: &mut App) {
    sharing(s);
    lose_sound(s);
}

/// The same from the open dialog: the switch stays on, as the sound is still wanted.
pub fn sharing_dialog_sound_lost(s: &mut App) {
    sharing_stream_options(s);
    s.server_mut().streaming.sharing.audio = true;
    lose_sound(s);
}

fn lose_sound(s: &mut App) {
    let share = first_share(s);
    (share.system_audio, share.sound_lost) = (false, true);
    let id = s.active.expect("connected").0;
    s.alerts.raise_in(
        id,
        None,
        Source::StreamAudio,
        "It can't be recorded right now. Your share goes on, and the sound follows as soon as it can.",
    );
}

/// The sound was switched on a moment ago, and whether it can be recorded isn't known yet: its
/// button is neither lit nor crossed out.
pub fn sharing_sound_starting(s: &mut App) {
    sharing(s);
    let share = first_share(s);
    (share.system_audio, share.sound_starting) = (false, true);
}

/// Theo couldn't be let in: a notice says so for a moment, and the share goes on.
pub fn sharing_viewer_trouble(s: &mut App) {
    sharing(s);
    let id = s.active.expect("connected").0;
    s.alerts.raise_in(
        id,
        None,
        Source::StreamViewer,
        "The connection to Theo couldn't be made. They can try again.",
    );
}

/// A share that never went live.
pub fn sharing_not_started(s: &mut App) {
    connected(s);
    let id = s.active.expect("connected").0;
    s.alerts.raise_in(
        id,
        None,
        Source::StreamStart,
        "No picture came from the window. If it's minimized, open it and share it again.",
    );
}

/// You went to another channel while you shared a game: a card says that nobody sees it any
/// more, and offers it there.
pub fn share_ended(s: &mut App) {
    sharing(s);
    s.server_mut().streaming.catalog.clear();
    let id = s.active.expect("connected");
    leave_shares(s, id, crate::ShareEnd::ChangedChannels);
}

/// Somebody moved you on a server that isn't on screen, where you shared two things.
pub fn share_ended_moved(s: &mut App) {
    let [raid, ..] = four_servers(s);
    let channels = s.server().state.channels.clone();
    let session = s.session_mut(raid).expect("the server");
    session.state.channels = channels;
    for share in [screen_share(1), camera_share(2)] {
        let event = crate::streaming::Event::Publishing(share);
        session.streaming.update(event);
    }
    leave_shares(s, raid, crate::ShareEnd::Moved);
}

/// Your shares on a server end as you turn up in its second channel.
fn leave_shares(s: &mut App, id: hub::SessionId, by: crate::ShareEnd) {
    let session = s.session_mut(id).expect("connected");
    session.changed_channel = Some((by, Instant::now()));
    session.state.current = session.state.channels.get(1).cloned();
    for mut share in session.streaming.sharing.shares.clone() {
        let ending = crate::streaming::publishing::Ending::LeftChannel;
        s.share_ended(id, share.key, ending);
        share.active = false;
        let session = s.session_mut(id).expect("connected");
        session
            .streaming
            .update(crate::streaming::Event::Publishing(share));
    }
}

/// Someone asks to watch while four people do already: only then is there no Allow.
pub fn sharing_request_full(s: &mut App) {
    sharing(s);
    fill_share(s);
}

/// The same in the dialog.
pub fn sharing_options_full(s: &mut App) {
    sharing_stream_options(s);
    fill_share(s);
}

fn fill_share(s: &mut App) {
    let watching = [(2, "Mara"), (3, "Theo"), (5, "Noor"), (6, "Emil")];
    first_share(s).viewers = watching
        .map(|(id, name)| (id, name.into(), id != 6))
        .to_vec();
}

/// The friend whose stream fills the screen asks to watch yours. The live bar isn't there.
pub fn sharing_request_fullscreen(s: &mut App) {
    evening_fullscreen(s);
    let share = crate::streaming::publishing::Status {
        access: crate::streaming::publishing::Access::Private,
        requests: vec![(2, "Mara".into())],
        viewers: Vec::new(),
        ..screen_share(1)
    };
    add_share(s, share);
}

/// The same with Settings over the server.
pub fn sharing_request_settings(s: &mut App) {
    sharing(s);
    s.settings_page = Some(SettingsPage::Notifications);
}

/// Two people ask on a server that isn't on screen: one after the other.
pub fn sharing_request_elsewhere(s: &mut App) {
    let [raid, ..] = four_servers(s);
    let session = s.session_mut(raid).expect("the server");
    let share = crate::streaming::publishing::Status {
        requests: vec![(7, "Lena".into()), (8, "Noor".into())],
        ..screen_share(1)
    };
    session
        .streaming
        .update(crate::streaming::Event::Publishing(share));
}

/// Back after an update: the second screen was unplugged, and the game is still minimized.
pub fn not_shared_again(s: &mut App) {
    use crate::streaming::publishing::{Access, Preset, ShareSource, SourceKind};
    connected(s);
    s.window_state = |_| crate::streaming::WindowState::Hidden;
    s.screen_allowed = || true;
    s.server_mut().state.server_version = "6.0.0".into();
    let share = |kind, name: &str| crate::resume::Share {
        source: ShareSource {
            kind,
            name: name.into(),
        },
        monitor: None,
        access: Access::Public,
        quality: Preset::Smooth.quality(),
        sound: None,
        game: false,
    };
    let saved = crate::resume::Server {
        channel: s.server().state.current.as_ref().map(|channel| channel.id),
        shares: vec![
            share(SourceKind::Screen(Some(1)), "Screen 2"),
            share(SourceKind::Window(7), "Game"),
        ],
        ..Default::default()
    };
    s.server_mut().reshare = crate::Reshare::new(&saved, std::time::SystemTime::now());
    let id = s.active.expect("connected");
    let nothing = crate::Shareable {
        sources: Vec::new(),
        outputs: Vec::new(),
    };
    s.shares_found(id, Ok(nothing));
}

fn no_system_audio_device(s: &mut App) {
    let id = s.active.expect("connected").0;
    s.alerts
        .raise_in(id, None, Source::StreamAudio, crate::NO_SYSTEM_AUDIO_DEVICE);
}

/// The open dialog of a running share: what it shows and who watches, then what can change.
pub fn sharing_stream_options(s: &mut App) {
    sharing(s);
    let status = first_share(s);
    status.detail = "Public · Hardware AV1 · Fast capture".into();
    status.access = crate::streaming::publishing::Access::Public;
    let sharing = &mut s.server_mut().streaming;
    sharing.share_open = true;
    sharing.sharing.editing = Some(1);
}

/// Its options opened right after Go Live, before anyone can watch.
pub fn sharing_options_starting(s: &mut App) {
    sharing_stream_options(s);
    let share = first_share(s);
    share.live = false;
    share.detail = "Waiting for the server…".into();
    (share.system_audio, share.sound_starting) = (false, true);
    share.viewers.clear();
    share.requests.clear();
}

/// Three people ask to watch at once: the first is asked about, and the others are counted.
pub fn sharing_requests(s: &mut App) {
    sharing(s);
    first_share(s).requests = vec![(4, "Ines".into()), (3, "Theo".into()), (5, "Noor".into())];
}

/// You picked Private in the share dialog, so what goes live with one press is private as well.
pub fn share_private(s: &mut App) {
    share_quick(s);
    s.share_private = Some(true);
}

/// The connection dropped while you were live. Your share goes on air again by itself, and until
/// then a line says so and calls it off.
pub fn sharing_drops(s: &mut App) {
    sharing(s);
    let id = s.active.expect("connected");
    let share = crate::streaming::publishing::Status {
        active: false,
        live: false,
        lost: true,
        ..first_share(s).clone()
    };
    let event = client::Event::Streaming(crate::streaming::Event::Publishing(share));
    let _ = s.update(crate::Message::Backend(id, event));
    let session = s.server_mut();
    session.connected = false;
    session.reconnecting = true;
    session.outage = Some(crate::Outage {
        cause: client::Cause::NoAnswer,
        next_try: Instant::now() + std::time::Duration::from_millis(11_500),
    });
}

/// The connection is back, but the window you shared was minimized meanwhile. Its notice is closed.
pub fn sharing_waits_for_window(s: &mut App) {
    sharing_drops(s);
    back_after_a_drop(s);
    s.window_state = |_| crate::streaming::WindowState::Hidden;
    let id = s.active.expect("connected");
    let nothing = crate::Shareable {
        sources: Vec::new(),
        outputs: Vec::new(),
    };
    let _ = s.update(crate::Message::ShareAgain(id, Ok(nothing)));
}

/// The connection is back, but the server put you in another channel than the one you shared in.
pub fn sharing_waits_for_channel(s: &mut App) {
    sharing_drops(s);
    back_after_a_drop(s);
    let state = &mut s.server_mut().state;
    let raid = |channel: &&client::Channel| channel.name == "Raid night";
    state.current = state.channels.iter().find(raid).cloned();
    s.server_mut().streaming.catalog.clear();
}

fn back_after_a_drop(s: &mut App) {
    let session = s.server_mut();
    (session.connected, session.reconnecting) = (true, false);
    session.outage = None;
}

/// The capture of what you shared broke off, and the notice offers it again.
pub fn sharing_broke_off(s: &mut App) {
    sharing(s);
    let id = s.active.expect("connected");
    let share = crate::streaming::publishing::Status {
        active: false,
        live: false,
        ending: Some(crate::streaming::publishing::Ending::Failed),
        ..first_share(s).clone()
    };
    let event = client::Event::Streaming(crate::streaming::Event::Publishing(share));
    let _ = s.update(crate::Message::Backend(id, event));
    s.alerts.raise_in(
        id.0,
        None,
        Source::StreamPublish,
        "The capture stopped working. You can share it again.",
    );
}

/// Your share is the only one in the channel: the pane says so in place of its empty state.
pub fn sharing_alone(s: &mut App) {
    sharing(s);
    s.server_mut().streaming.catalog.clear();
}

pub fn sharing(s: &mut App) {
    connected(s);
    share_sources(s);
    add_share(
        s,
        crate::streaming::publishing::Status {
            key: 1,
            source: "Counter-Strike 2".into(),
            kind: Some(crate::streaming::publishing::SourceKind::Window(7)),
            system_audio: true,
            viewers: vec![(2, "Mara".into(), true)],
            requests: vec![(4, "Ines".into())],
            ..live_share()
        },
    );
}

/// A share that is live, without viewers yet.
pub fn live_share() -> crate::streaming::publishing::Status {
    crate::streaming::publishing::Status {
        active: true,
        live: true,
        kind: Some(crate::streaming::publishing::SourceKind::Screen(Some(0))),
        detail: "Private · Fast capture".into(),
        ..Default::default()
    }
}

/// Runs a share as the publisher reports it, one viewers can draw on where that is possible.
pub fn add_share(s: &mut App, mut status: crate::streaming::publishing::Status) {
    let lets = crate::streaming::draw::Lets {
        offered: true,
        open: true,
    };
    if status.canvas.is_none() {
        let source = status.kind.as_ref();
        status.canvas = source.and_then(|kind| crate::streaming::draw::canvas_for(kind, lets));
    }
    s.server_mut()
        .streaming
        .update(crate::streaming::Event::Publishing(status));
}

/// The first running share, to change what the scene shows.
pub fn first_share(s: &mut App) -> &mut crate::streaming::publishing::Status {
    s.server_mut()
        .streaming
        .sharing
        .shares
        .first_mut()
        .expect("a share runs")
}

/// Your own camera, as your share sends it, on the stage slot after `n` others of yours.
fn show_own(s: &mut App, mut status: crate::streaming::publishing::Status, n: usize) {
    let slot = crate::streaming::MAX_WATCHES + n;
    let surface = s.server().streaming.surfaces.get(slot).clone();
    let generation = surface.begin();
    status.preview = true;
    status.shown = Some((slot, generation));
    add_share(s, status);
    static DRAWN: Drawn = Drawn::new();
    publish_once(&surface, generation, &DRAWN, camera_picture);
    s.server_mut().streaming.sync_frame();
}

/// A stand-in for a webcam: a figure before a soft wall.
fn camera_picture() -> crate::streaming::Image {
    let (width, height) = (640_u32, 360_u32);
    let mut pixels = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            let (fx, fy) = (x as f32 / width as f32, y as f32 / height as f32);
            let head = ((fx - 0.5) * 1.78).hypot(fy - 0.42) < 0.17;
            let shoulders = ((fx - 0.5) * 0.9).hypot((fy - 1.05) * 1.1) < 0.36;
            let [r, g, b] = if head {
                [214, 170, 140]
            } else if shoulders {
                [58, 74, 102]
            } else {
                let shade = 150.0 + 60.0 * (1.0 - fy);
                [shade, shade * 0.86, shade * 0.72].map(|c| c as u8)
            };
            pixels.extend([r, g, b, 255]);
        }
    }
    crate::streaming::Image {
        width,
        height,
        pixels,
    }
}

/// Your camera's share, its preview on.
pub fn camera_share(key: u64) -> crate::streaming::publishing::Status {
    crate::streaming::publishing::Status {
        key,
        source: "Built-in camera".into(),
        kind: Some(crate::streaming::publishing::SourceKind::Camera(
            "demo-camera".into(),
        )),
        viewers: vec![(2, "Mara".into(), true)],
        ..live_share()
    }
}

/// Your screen's share, without its preview.
pub fn screen_share(key: u64) -> crate::streaming::publishing::Status {
    crate::streaming::publishing::Status {
        key,
        source: "Built-in Retina Display".into(),
        kind: Some(crate::streaming::publishing::SourceKind::Screen(Some(1))),
        system_audio: true,
        viewers: vec![(2, "Mara".into(), true), (3, "Theo".into(), false)],
        ..live_share()
    }
}

/// Only your camera runs, and you see it: it fills the stage as a lone stream does.
pub fn sharing_preview(s: &mut App) {
    connected(s);
    share_sources(s);
    s.server_mut().streaming.catalog.clear();
    show_own(s, camera_share(1), 0);
}

/// The same with the pointer over it: its bar says it is yours, and hides it.
pub fn sharing_preview_hover(s: &mut App) {
    sharing_preview(s);
    s.ui.streams_hover = true;
}

/// Your screen alone on the stage, its sound along and nobody watching yet, with the pointer over
/// it.
pub fn sharing_screen_hover(s: &mut App) {
    connected(s);
    share_sources(s);
    s.server_mut().streaming.catalog.clear();
    let status = crate::streaming::publishing::Status {
        viewers: Vec::new(),
        ..screen_share(1)
    };
    show_own(s, status, 0);
    s.ui.streams_hover = true;
}

/// Your screen on its way: capture starts, and nobody can watch yet.
pub fn sharing_starting(s: &mut App) {
    evening(s);
    let status = first_share(s);
    status.live = false;
    status.detail = "Waiting for the server…".into();
    status.viewers.clear();
}

/// Two on their way at once, before anyone can watch either.
pub fn sharing_starting_two(s: &mut App) {
    connected(s);
    share_sources(s);
    s.server_mut().streaming.catalog.clear();
    for share in [screen_share(1), camera_share(2)] {
        let status = crate::streaming::publishing::Status {
            live: false,
            detail: "Waiting for the server…".into(),
            viewers: Vec::new(),
            system_audio: false,
            sound_starting: share.system_audio,
            ..share
        };
        add_share(s, status);
    }
}

/// Your screen and camera at once, each on its line; the camera's picture is on the stage.
pub fn sharing_two(s: &mut App) {
    connected(s);
    share_sources(s);
    s.server_mut().streaming.catalog.clear();
    add_share(s, screen_share(1));
    show_own(s, camera_share(2), 0);
}

/// Someone asks to watch the first of two: it shows under that one's line.
pub fn sharing_two_request(s: &mut App) {
    sharing_two(s);
    first_share(s).requests = vec![(4, "Ines".into())];
}

/// As many as can run: two screens, which go by their full names, and the camera on its way.
pub fn sharing_three(s: &mut App) {
    use crate::streaming::publishing::{SourceKind, Status};
    sharing_two(s);
    first_share(s).source = "Main screen".into();
    add_share(
        s,
        Status {
            source: "Screen 2".into(),
            kind: Some(SourceKind::Screen(Some(2))),
            system_audio: false,
            ..screen_share(3)
        },
    );
    let shares = &mut s.server_mut().streaming.sharing.shares;
    shares[1].live = false;
    shares[1].preview = false;
    shares[1].viewers.clear();
}

/// Two shares of yours beside a stream you watch: your camera sits in the grid with theirs.
pub fn sharing_two_watching(s: &mut App) {
    use crate::streaming::Phase;
    watch(s, &[("s1", 2, "Mara’s screen", Phase::Receiving)]);
    share_sources(s);
    add_share(s, screen_share(1));
    show_own(s, camera_share(2), 0);
}

/// The same with the pointer over your own camera: its bar beside theirs in the grid.
pub fn sharing_two_watching_hover(s: &mut App) {
    sharing_two_watching(s);
    s.ui.streams_hover = true;
    s.ui.stream_hover = Some("own-2".into());
}

/// Starting another share while your screen runs: the camera is picked, the screen marked.
pub fn share_another(s: &mut App) {
    connected(s);
    share_sources(s);
    s.server_mut().streaming.catalog.clear();
    add_share(s, screen_share(1));
    let _ = s.update(crate::Message::OpenShare(None));
}
