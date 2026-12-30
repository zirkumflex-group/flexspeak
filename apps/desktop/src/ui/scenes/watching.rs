//! Watching a stream: the stage, its controls, and a stream in trouble.

use std::sync::OnceLock;
use std::time::{Duration, Instant};

use super::connected::{connected, member};
use super::multiview::{multiview_three_below, watching_grid};
use super::sharing::{
    add_share, first_share, live_share, share_quick, share_sources, sharing_stream_options,
};
use crate::{App, client, usage};

scenes! {
    watching, watching_second, watching_solo, watching_solo_hover, watching_keyboard,
    watching_solo_wide, watching_fullscreen, watching_others_hidden, watching_others_hidden_hover,
    watching_toolbar, watching_1440p, stream_live_chat, stream_live_relayed, streams_live,
    streams_live_menu, streams_live_hidden, streams_live_one, watching_hide_unjoined,
    watching_hide_unjoined_hover, watching_two_hide_unjoined, sharing_watching, watching_crowded,
    watching_five, watching_five_below, watching_five_beside, watching_five_drag,
    watching_five_beside_drag, watching_asked, watching_left, watching_reconnecting,
    multiview_reconnecting, watching_stats, watching_trouble_yours, watching_trouble_streamer,
    watching_trouble_between, watching_trouble_paused, watching_trouble_computer,
    watching_trouble_fewer, watching_trouble_reconnecting, watching_trouble_streamer_reconnecting,
    watching_trouble_thumbnail, watching_trouble_hover, watching_trouble_chat, watching_loud,
    watching_same_streamer, watching_same_streamer_evened, sharing_live_audio,
}

/// Streams watched side by side, without frames yet: what a fresh view looks like before video
/// arrives.
pub fn watch(s: &mut App, streams: &[(&str, u16, &str, crate::streaming::Phase)]) {
    connected(s);
    for (slot, (id, publisher, name, phase)) in streams.iter().enumerate() {
        let info = crate::streaming::StreamInfo {
            id: (*id).into(),
            publisher: *publisher,
            name: (*name).into(),
            viewers: 2,
            has_audio: true,
            server_relayed: false,
        };
        let surface = s.server_mut().streaming.surfaces.get(slot).clone();
        let generation = surface.begin();
        s.server_mut()
            .streaming
            .update(crate::streaming::Event::State {
                generation,
                slot,
                stream: info,
                phase: *phase,
                detail: String::new(),
            });
        if *phase == crate::streaming::Phase::Receiving {
            publish_demo(&surface, generation, slot);
        }
    }
    if streams.len() > 1 {
        s.server_mut().streaming.show_grid();
    }
    s.server_mut().streaming.sync_frame();
}

/// How many streams have a demo picture of their own.
const DEMO_PICTURES: usize = 5;

/// A stand-in's size and planes, once it was drawn.
pub type Drawn = OnceLock<((u32, u32), std::sync::Arc<dyn crate::streaming::Planes>)>;

/// Shows a stand-in for video, drawn and converted only the first time: many scenes have some,
/// and in the tests that took longer than the rest of the scene.
pub fn publish_once(
    surface: &crate::streaming::Surface,
    generation: u64,
    drawn: &Drawn,
    draw: impl FnOnce() -> crate::streaming::Image,
) {
    let (size, planes) = drawn.get_or_init(|| {
        let picture = draw();
        ((picture.width, picture.height), picture.planes())
    });
    surface.publish_planes(generation, *size, planes.clone(), 0.0);
}

/// Shows a stream's demo picture.
pub fn publish_demo(surface: &crate::streaming::Surface, generation: u64, slot: usize) {
    static DRAWN: [Drawn; DEMO_PICTURES] = [const { Drawn::new() }; DEMO_PICTURES];
    let slot = slot % DEMO_PICTURES;
    publish_once(surface, generation, &DRAWN[slot], || demo_picture(slot));
}

/// A stand-in for decoded video: each stream its own colour, and the fourth a 4:3 source. A light
/// line runs round its very edge, so a render shows whether any of the picture is cut off.
fn demo_picture(slot: usize) -> crate::streaming::Image {
    const COLOURS: [[u8; 3]; DEMO_PICTURES] = [
        [46, 96, 168],
        [168, 72, 60],
        [52, 130, 96],
        [132, 92, 170],
        [176, 132, 48],
    ];
    let [r, g, b] = COLOURS[slot];
    let (width, height) = if slot == 3 { (320, 240) } else { (480, 270) };
    let mut pixels = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            let stripe = ((x + y) / 24) % 2 == 0;
            let shade = 150 + 105 * y / height;
            let tint = if stripe { shade } else { shade * 4 / 5 };
            let edge = x == 0 || y == 0 || x == width - 1 || y == height - 1;
            pixels.extend(if edge {
                [235; 3]
            } else {
                [r, g, b].map(|c| (u32::from(c) * tint / 255) as u8)
            });
            pixels.push(255);
        }
    }
    crate::streaming::Image {
        width,
        height,
        pixels,
    }
}

pub fn watching_five(s: &mut App) {
    use crate::streaming::Phase;
    watch(
        s,
        &[
            ("s1", 2, "Mara’s screen", Phase::Receiving),
            ("s2", 3, "Theo’s game", Phase::Receiving),
            // An older client's name says only what kind of share it is: Kai's name leads.
            ("s3", 5, "Screen share", Phase::Receiving),
            ("s4", 6, "Noor’s old capture", Phase::Receiving),
            ("s5", 7, "Lin’s second monitor", Phase::Negotiating),
        ],
    );
    joins_you(s, 5, "Kai");
    joins_you(s, 6, "Noor");
    joins_you(s, 7, "Lin");
}

/// Stands somebody in the lobby beside you, as everybody is whose stream you can see, whatever
/// channel the demo has them in.
pub fn joins_you(s: &mut App, id: u16, name: &str) {
    let state = &mut s.server_mut().state;
    for channel in &mut state.channels {
        channel.members.retain(|member| member.id != id);
    }
    let lobby = state.current.as_mut().expect("the demo joins the lobby");
    lobby.members.push(member(id, name, false, false));
    state.channels[0] = lobby.clone();
}

pub fn watching_five_below(s: &mut App) {
    watching_five(s);
    s.server_mut().streaming.focused = Some("s2".into());
}

pub fn watching_five_beside(s: &mut App) {
    watching_five_below(s);
    s.server_mut().streaming.strip = crate::streaming::Strip::Beside;
}

pub fn watching_five_drag(s: &mut App) {
    watching_five(s);
    s.ui.tile_drag = Some(super::super::state::TileDrag {
        id: "s1".into(),
        at: (620.0, 330.0),
        target: Some("s2".into()),
    });
}

pub fn watching_five_beside_drag(s: &mut App) {
    watching_five_beside(s);
    s.ui.tile_drag = Some(super::super::state::TileDrag {
        id: "s3".into(),
        at: (420.0, 330.0),
        target: Some("s2".into()),
    });
}

/// The pointer over the streams, with their toolbar showing.
pub fn watching_toolbar(s: &mut App) {
    watching_grid(s);
    s.ui.streams_hover = true;
}

/// The only stream in the channel: as large as fits, its bar hidden until the pointer is over it.
pub fn watching_solo(s: &mut App) {
    use crate::streaming::Phase;
    watch(s, &[("s1", 2, "Mara’s screen", Phase::Receiving)]);
}

pub fn watching_solo_hover(s: &mut App) {
    watching_solo(s);
    s.ui.streams_hover = true;
}

/// Right after Watch on a private stream, with the chat open: the streamer has to let you in.
pub fn watching_asked(s: &mut App) {
    use crate::streaming::Phase;
    watch(s, &[("s1", 2, "Mara’s screen", Phase::Requesting)]);
    s.chat_options.hidden = false;
}

/// Mara left the channel while you watched her, and isn't back after a few seconds.
pub fn watching_left(s: &mut App) {
    watching_solo(s);
    let mut state = s.server().state.clone();
    let lobby = state.current.as_mut().expect("the demo joins the lobby");
    lobby.members.retain(|member| member.id != 2);
    state.channels[0] = lobby.clone();
    let id = s.active.expect("the demo is connected");
    let mut tell = |event| {
        let _ = s.update(crate::Message::Backend(id, event));
    };
    tell(client::Event::State(state));
    let catalog = crate::streaming::Event::Catalog(Vec::new());
    tell(client::Event::Streaming(catalog));
    s.server_mut().streaming.clear_picture();
    s.tell_of_departures(Instant::now() + crate::BACK_SOON);
}

/// A lone stream in a wide window with the chat folded away, its sound turned up and evened out,
/// while streams you don't watch are hidden: render at `--size 2560x1440 --scale 1`.
pub fn watching_solo_wide(s: &mut App) {
    use crate::streaming::Phase;
    watch(s, &[("s1", 2, "Screen share", Phase::Receiving)]);
    let streaming = &mut s.server_mut().streaming;
    streaming.set_volume("s1", 175);
    if !streaming.evened("s1") {
        streaming.toggle_even_out("s1");
    }
    s.stream_view.hide_unjoined = true;
    s.chat_options.hidden = true;
    s.ui.streams_hover = true;
}

/// The stream fills the screen: no header, sidebar, chat or status bar, its bar on hover.
pub fn watching_fullscreen(s: &mut App) {
    watching_solo_hover(s);
    s.ui.fullscreen = Some(s.server().streaming.arrangement());
    s.ui.window_fullscreen = true;
}

/// The other stream tucked away: the watched one fills the pane, a tab brings the other back.
pub fn watching_others_hidden(s: &mut App) {
    watching(s);
    s.server_mut().streaming.others_hidden = true;
}

pub fn watching_others_hidden_hover(s: &mut App) {
    watching_others_hidden(s);
    s.ui.streams_hover = true;
}

pub fn watching(s: &mut App) {
    use crate::streaming::Phase;
    watch(s, &[("s1", 2, "Mara’s screen", Phase::Receiving)]);
    joins_you(s, 4, "Ines");
    s.server_mut()
        .streaming
        .catalog
        .push(crate::streaming::StreamInfo {
            id: "s2".into(),
            publisher: 4,
            name: "Ines’s game".into(),
            viewers: 1,
            has_audio: false,
            server_relayed: false,
        });
}

/// Right after pressing Watch on the second stream: it starts small and the first stays large.
pub fn watching_second(s: &mut App) {
    use crate::streaming::{Event, Phase};
    watching(s);
    let stream = s.server().streaming.catalog.last().unwrap().clone();
    let generation = s.server_mut().streaming.surfaces.get(1).begin();
    s.server_mut().streaming.update(Event::State {
        generation,
        slot: 1,
        stream,
        phase: Phase::Negotiating,
        detail: String::new(),
    });
}

/// Five watched and more on offer than share the pane, so the grid scrolls in pairs.
pub fn watching_crowded(s: &mut App) {
    watching_five(s);
    joins_you(s, 4, "Ines");
    for id in 0..8 {
        s.server_mut()
            .streaming
            .catalog
            .push(crate::streaming::StreamInfo {
                id: format!("extra-{id}"),
                publisher: 4,
                name: format!("Screen {id}"),
                viewers: 1,
                has_audio: false,
                server_relayed: false,
            });
    }
}

/// A 2560x1440 source shrunk into the stage: one-pixel lines show whether downscaling
/// averages them or aliases.
pub fn watching_1440p(s: &mut App) {
    watching(s);
    let surface = s.server().streaming.surfaces.get(0).clone();
    let Some(frame) = surface.latest() else {
        return;
    };
    static DRAWN: Drawn = Drawn::new();
    publish_once(&surface, frame.generation, &DRAWN, sharp_picture);
    s.server_mut().streaming.sync_frame();
}

/// Lines one pixel wide, which show whether a picture is drawn sharp.
fn sharp_picture() -> crate::streaming::Image {
    let (width, height) = (2560_u32, 1440_u32);
    let mut pixels = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            // Alternating one-pixel columns on the left, rows on the right, a grid below.
            let line = if y >= height / 2 {
                x % 8 == 0 || y % 8 == 0
            } else if x < width / 2 {
                x % 2 == 0
            } else {
                y % 2 == 0
            };
            let v = if line { 235 } else { 30 };
            pixels.extend([v, v, v, 255]);
        }
    }
    crate::streaming::Image {
        width,
        height,
        pixels,
    }
}

/// Hide streams you don't watch with one friend live: watching them leads, and going live
/// yourself steps back.
pub fn streams_live_one(s: &mut App) {
    share_quick(s);
    streams_live_hidden(s);
    s.server_mut().streaming.catalog.truncate(1);
}

/// Hide streams you don't watch, watching nothing: the pane names who is live instead.
pub fn streams_live_hidden(s: &mut App) {
    streams_live(s);
    s.stream_view.hide_unjoined = true;
}

/// Hide streams you don't watch, watching one: it fills the pane on its own.
pub fn watching_hide_unjoined(s: &mut App) {
    watching(s);
    s.stream_view.hide_unjoined = true;
}

/// The same with the pointer over it: the others wait above the bar, one click from joining.
pub fn watching_hide_unjoined_hover(s: &mut App) {
    watching_hide_unjoined(s);
    s.ui.streams_hover = true;
}

/// Hide streams you don't watch, watching two: they share the stage, the third is a button.
pub fn watching_two_hide_unjoined(s: &mut App) {
    use crate::streaming::Phase;
    watch(
        s,
        &[
            ("s1", 2, "Mara’s screen", Phase::Receiving),
            ("s3", 3, "Theo’s window", Phase::Receiving),
        ],
    );
    joins_you(s, 4, "Ines");
    s.server_mut()
        .streaming
        .catalog
        .push(crate::streaming::StreamInfo {
            id: "s2".into(),
            publisher: 4,
            name: "Ines’s game".into(),
            viewers: 1,
            has_audio: false,
            server_relayed: false,
        });
    s.stream_view.hide_unjoined = true;
}

/// Streams running in the channel, none of which you watch yet.
pub fn streams_live(s: &mut App) {
    connected(s);
    joins_you(s, 4, "Ines");
    for (id, publisher, name, viewers, has_audio) in [
        ("s2", 4, "Ines’s game", 1, false),
        ("s3", 3, "Theo’s window", 0, true),
    ] {
        s.server_mut()
            .streaming
            .catalog
            .push(crate::streaming::StreamInfo {
                id: id.into(),
                publisher,
                name: name.into(),
                viewers,
                has_audio,
                server_relayed: false,
            });
    }
}

/// The ⋯ menu for all of them, before you watch any.
pub fn streams_live_menu(s: &mut App) {
    streams_live(s);
    s.ui.stream_menu = Some(super::super::StreamMenu::Stage);
}

/// One stream on offer beside the open chat, which leaves its Watch button free. The pane is
/// this stream's before you watch it as after: compare with `watching-asked`.
pub fn stream_live_chat(s: &mut App) {
    connected(s);
    s.chat_options.hidden = false;
}

/// The same stream when it goes through the server, which Flexspeak can't play.
pub fn stream_live_relayed(s: &mut App) {
    connected(s);
    s.server_mut().streaming.catalog[0].server_relayed = true;
}

/// Your own share running while you watch someone else's.
pub fn sharing_watching(s: &mut App) {
    watching(s);
    share_sources(s);
    add_share(
        s,
        crate::streaming::publishing::Status {
            key: 1,
            viewers: vec![(2, "Mara".into(), true)],
            ..live_share()
        },
    );
}

/// One watched stream's picture reads as `media`.
fn stream_media(s: &mut App, slot: usize, media: crate::streaming::health::Media) {
    if let Some(watch) = s
        .server_mut()
        .streaming
        .watching
        .iter_mut()
        .find(|watch| watch.slot == slot)
    {
        watch.stats.media = media;
    }
}

/// A poor reading that has lasted past the hold, so it shows.
fn poor_reading() -> usage::ConnectionUsage {
    usage::ConnectionUsage {
        ping_ms: Some(240.0),
        ping_deviation_ms: Some(60.0),
        packet_loss_in: Some(6.0),
        packet_loss_out: Some(4.0),
        ..Default::default()
    }
}

pub fn steady(health: usage::Health) -> usage::SteadyHealth {
    let mut steady = usage::SteadyHealth::default();
    let now = Instant::now();
    steady.update(health, now - Duration::from_secs(10));
    steady.update(health, now);
    steady
}

/// Your own connection struggles too: the stream's trouble is put on your side.
pub fn watching_trouble_yours(s: &mut App) {
    watching_solo(s);
    s.server_mut().connection_usage = poor_reading();
    s.server_mut().connection_health = steady(usage::Health::Poor);
    stream_media(s, 0, crate::streaming::health::Media::Choppy);
}

/// Mara's connection to the server struggles: the trouble is put on the streamer's side.
pub fn watching_trouble_streamer(s: &mut App) {
    watching_solo(s);
    s.server_mut().client_usage.insert(
        2,
        Ok(usage::ServerUsage::preview(poor_reading(), Instant::now())),
    );
    s.server_mut()
        .client_health
        .insert(2, steady(usage::Health::Poor));
    stream_media(s, 0, crate::streaming::health::Media::Choppy);
}

/// Both server connections are fine, yet the stream stutters.
pub fn watching_trouble_between(s: &mut App) {
    watching_solo(s);
    stream_media(s, 0, crate::streaming::health::Media::Choppy);
}

/// The connection is alive but no new picture arrives.
pub fn watching_trouble_paused(s: &mut App) {
    watching_solo(s);
    stream_media(s, 0, crate::streaming::health::Media::Paused);
}

/// Frames arrive but this computer drops them.
pub fn watching_trouble_computer(s: &mut App) {
    watching_solo(s);
    stream_media(s, 0, crate::streaming::health::Media::Decoding);
}

/// The picture stutters because far fewer pictures than usual are sent, though both
/// connections are fine.
pub fn watching_trouble_fewer(s: &mut App) {
    watching_solo(s);
    stream_media(s, 0, crate::streaming::health::Media::Sparse);
}

/// A stream that broke off by itself and is about to be tried again.
pub fn watching_reconnecting(s: &mut App) {
    watching_solo(s);
    s.server_mut().streaming.hold("s1");
}

/// The same for the large one of three, which keeps its place.
pub fn multiview_reconnecting(s: &mut App) {
    multiview_three_below(s);
    s.server_mut().streaming.hold("s2");
}

/// The connection dropped and is trying to recover; neither side's server link explains it.
pub fn watching_trouble_reconnecting(s: &mut App) {
    watching_solo(s);
    stream_media(s, 0, crate::streaming::health::Media::Reconnecting);
}

pub fn watching_trouble_streamer_reconnecting(s: &mut App) {
    watching_trouble_streamer(s);
    stream_media(s, 0, crate::streaming::health::Media::Reconnecting);
}

/// With the pointer over the streams, the sign steps below the floating toolbar.
pub fn watching_trouble_hover(s: &mut App) {
    watching_trouble_yours(s);
    s.ui.streams_hover = true;
}

/// The chat open as tall as it goes: the sign stands beside it.
pub fn watching_trouble_chat(s: &mut App) {
    watching_trouble_yours(s);
    s.chat_options.hidden = false;
    s.chat_height = Some(5000);
}

/// Tab went to the stream, whose bar shows as if the pointer were there.
pub fn watching_keyboard(s: &mut App) {
    watching_solo(s);
    s.ui.stream_focus = Some("s1".into());
}

/// Trouble on a small tile under the stage shows the sign alone.
pub fn watching_trouble_thumbnail(s: &mut App) {
    watching_five_below(s);
    stream_media(s, 2, crate::streaming::health::Media::Paused);
    stream_media(s, 1, crate::streaming::health::Media::Choppy);
}

/// A quiet streamer turned up past 100%, with the bar showing.
pub fn watching_loud(s: &mut App) {
    watching_solo_hover(s);
    s.server_mut().streaming.set_volume("s1", 250);
}

/// Two windows Mara shares, both with her computer's sound: one muted, the pointer over it,
/// while the other plays at full volume, evened out by its own button.
pub fn watching_same_streamer(s: &mut App) {
    use crate::streaming::Phase;
    watch(
        s,
        &[
            ("s1", 2, "Screen share", Phase::Receiving),
            ("s2", 2, "Screen share", Phase::Receiving),
        ],
    );
    s.server_mut().streaming.toggle_mute("s2");
    s.server_mut().streaming.toggle_even_out("s1");
    s.ui.streams_hover = true;
    s.ui.stream_hover = Some("s2".into());
}

/// The same two streams, the pointer over the one still playing and evened out.
pub fn watching_same_streamer_evened(s: &mut App) {
    watching_same_streamer(s);
    s.ui.stream_hover = Some("s1".into());
}

/// The dialog of a running share with your PC's sound on: how loud it is shows under the switch.
pub fn sharing_live_audio(s: &mut App) {
    sharing_stream_options(s);
    s.server_mut().streaming.sharing.audio = true;
    let status = first_share(s);
    status.audio_frames = 1200;
    status.audio_level = 0.4;
}

pub fn watching_stats(s: &mut App) {
    watching(s);
    s.server_mut().streaming.show_stats = true;
    if let Some(watch) = s.server_mut().streaming.watching.first_mut() {
        watch.stats = crate::streaming::Stats {
            codec: "VP8".into(),
            width: 1280,
            height: 720,
            fps: 29.8,
            packets: 18_204,
            decoded_frames: 1_790,
            bytes: 21_000_000,
            decoder: "libvpx".into(),
            ice_path: "host → srflx (UDP)".into(),
            ..Default::default()
        };
    }
    // A few decoded frames were replaced by newer ones before a draw showed them.
    let surface = s.server().streaming.surfaces.get(0).clone();
    for _ in 0..1_786 {
        surface.note_presented();
    }
}
