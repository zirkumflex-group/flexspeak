use super::*;
use std::sync::Arc;
use std::time::Instant;

use super::surface::Synced;
use super::view::ANSWERS_BY_ITSELF;

/// Mixes one surface as the voice tick does.
fn mix(surface: &Surface, stereo: &mut [f32]) {
    surface.mix_audio(stereo, &mut |_, _| {});
}

/// Whether anything of this stream is heard in the next 10 ms.
fn audible(surface: &Surface) -> bool {
    let mut stereo = [0.0; 960];
    mix(surface, &mut stereo);
    stereo.iter().any(|sample| *sample != 0.0)
}

#[test]
fn stream_audio_is_scoped_and_deafen_discards_backlog() {
    // Enough to start playing with a block to spare.
    let some = [16384; 4 * 960];
    let surface = Surface::default();
    let first = surface.begin();
    surface.publish_audio(first, &some);
    let mut mixed = vec![0.25; 960];
    mix(&surface, &mut mixed);
    assert!((mixed[958] - 0.75).abs() < 1e-3, "added to what is there");
    surface.set_audio_enabled(false);
    surface.publish_audio(first, &some);
    assert!(audible(&surface), "the last of it dies away");
    assert!(!audible(&surface));
    surface.set_audio_enabled(true);
    assert!(!audible(&surface), "what came while deafened is gone");
    surface.publish_audio(first, &some);
    assert!(audible(&surface));
    let next = surface.begin();
    assert!(audible(&surface));
    surface.publish_audio(first, &some);
    assert!(
        !audible(&surface),
        "an old watch can't be heard in a new one"
    );
    surface.publish_audio(next, &some);
    surface.end(next);
    assert!(!audible(&surface));
    let last = surface.begin();
    surface.publish_audio(last, &some);
    assert!(audible(&surface));
    surface.end(last);
    assert!(audible(&surface), "it dies away after Stop, too");
    assert!(!audible(&surface));
}

#[test]
fn every_stream_is_lowered_while_someone_talks_and_comes_back() {
    let surfaces = Surfaces::default();
    let watched: Vec<_> = [0, 1]
        .into_iter()
        .map(|slot| (slot, surfaces.get(slot).begin()))
        .collect();
    surfaces.get(1).set_volume(0.5);
    // The level 10 ms on, over what it is with nobody talking.
    let hear = |talking: bool| {
        for (slot, generation) in &watched {
            surfaces.get(*slot).publish_audio(*generation, &[8192; 960]);
        }
        let mut stereo = [0.0; 960];
        surfaces.voices(&stereo, talking);
        surfaces.mix_audio(&mut stereo, |_, _, _| {});
        stereo
    };
    let mut before = 0.0;
    for _ in 0..5 {
        before = hear(false)[959];
    }
    assert!((before - 0.375).abs() < 1e-3, "{before}");
    let mut last = before;
    for _ in 0..8 {
        let block = hear(true);
        // No step anywhere: each frame is at most a little quieter than the one before.
        let left: Vec<f32> = block.iter().step_by(2).copied().collect();
        assert!(last >= left[0] && last - left[0] < 0.001);
        assert!(
            left.windows(2)
                .all(|pair| pair[0] >= pair[1] && pair[0] - pair[1] < 0.001)
        );
        last = left[479];
    }
    let down = 20.0 * (last / before).log10();
    assert!((down + 10.0).abs() < 0.1, "{down} dB after 80 ms");
    for _ in 0..200 {
        last = hear(false)[959];
    }
    assert!((last - before).abs() < 1e-3, "{last} after {before}");
}

/// 10 ms of a 1 kHz tone at about −12 dBFS RMS, as a stream's decoder hands it over.
fn tone_block(block: usize) -> Vec<i16> {
    (0..480)
        .flat_map(|frame| {
            let time = (block * 480 + frame) as f32 / 48_000.0;
            let sample = (0.35 * (std::f32::consts::TAU * 1000.0 * time).sin() * 32767.0) as i16;
            [sample, sample]
        })
        .collect()
}

#[test]
fn a_loud_stream_is_evened_out_only_while_that_is_on() {
    let surfaces = Surfaces::default();
    let generation = surfaces.get(0).begin();
    surfaces.get(0).set_volume(0.5);
    let mut block = 0;
    // Plays `seconds` of the tone; returns the last block's gain over what arrived, and
    // what the log was told.
    let mut play = |surfaces: &Surfaces, seconds: usize| {
        let mut last = (0.0, None);
        for _ in 0..seconds * 100 {
            surfaces
                .get(0)
                .publish_audio(generation, &tone_block(block));
            block += 1;
            let mut stereo = [0.0; 960];
            let mut told = None;
            let mut heard = Vec::new();
            surfaces.mix_audio(&mut stereo, |slot, samples, played| {
                assert_eq!(slot, 0);
                heard.extend_from_slice(samples);
                told = Some(played);
            });
            // The first blocks wait until enough is queued.
            if told.is_none() {
                continue;
            }
            let level = |samples: &[f32]| {
                let energy: f32 = samples.iter().map(|s| s * s).sum();
                (energy / samples.len() as f32).sqrt()
            };
            let arrived = 0.35 * std::f32::consts::FRAC_1_SQRT_2;
            assert!(
                (level(&heard) - arrived).abs() < 1e-3,
                "as it arrived, before any gain"
            );
            last = (level(&stereo) / level(&heard), told);
        }
        last
    };
    let (gain, told) = play(&surfaces, 1);
    assert!(
        (gain - 0.5).abs() < 1e-6,
        "off: only the stream's volume, {gain}"
    );
    assert_eq!(told.unwrap().evened, None);
    assert_eq!(told.unwrap().volume, 0.5);

    surfaces.get(0).set_even_out(true);
    let (gain, told) = play(&surfaces, 3);
    let evened = told.unwrap().evened.unwrap();
    assert!(evened < -6.0, "a loud stream is turned down: {evened} dB");
    let expected = 0.5 * 10f32.powf(evened / 20.0);
    assert!((gain - expected).abs() < 1e-3, "{gain} against {expected}");

    // Off again, it eases back to its own level rather than jumping there.
    surfaces.get(0).set_even_out(false);
    let (gain, told) = play(&surfaces, 1);
    assert!(gain > expected && gain < 0.5, "{gain}");
    assert_eq!(told.unwrap().evened, None);
    let (gain, _) = play(&surfaces, 5);
    assert!((gain - 0.5).abs() < 1e-6, "{gain}");

    // A new watch on the slot learns its level anew.
    surfaces.get(0).set_even_out(true);
    let _ = play(&surfaces, 2);
    let next = surfaces.get(0).begin();
    assert!(next > generation);
    assert_eq!(surfaces.get(0).audio.lock().unwrap().leveler.gain_db(), 0.0);
}

#[test]
fn a_loud_moment_in_a_boosted_stream_stays_under_full_scale() {
    let surfaces = Surfaces::default();
    let generation = surfaces.get(0).begin();
    surfaces.get(0).set_even_out(true);
    let mut peak = 0f32;
    for block in 0..350 {
        // Three seconds 40 dB under the tone, then the tone: 0.35 in each sample.
        let tone = tone_block(block);
        let quiet = tone.iter().map(|sample| sample / 100);
        let pcm: Vec<i16> = if block < 300 { quiet.collect() } else { tone };
        surfaces.get(0).publish_audio(generation, &pcm);
        let mut stereo = [0.0; 960];
        surfaces.mix_audio(&mut stereo, |_, _, _| {});
        if block > 300 {
            peak = stereo
                .iter()
                .fold(peak, |peak, sample| peak.max(sample.abs()));
        }
    }
    let boost = surfaces.get(0).audio().leveler.gain();
    assert!(boost > 5.0, "{boost}");
    assert!((0.6..0.75).contains(&peak), "{peak}");
}

#[test]
fn two_streams_of_one_publisher_keep_their_own_volumes() {
    let mut view = View::default();
    for (slot, id) in ["a", "b"].into_iter().enumerate() {
        let generation = view.surfaces.get(slot).begin();
        view.update(Event::State {
            generation,
            slot,
            stream: StreamInfo {
                has_audio: true,
                ..info(id, 7)
            },
            phase: Phase::Receiving,
            detail: String::new(),
        });
    }
    view.toggle_mute("b");
    assert_eq!((view.volume("a"), view.volume("b")), (100, 0));
    assert_eq!(view.surfaces.get(0).volume(), 1.0);
    assert_eq!(view.surfaces.get(1).volume(), 0.0);
    view.set_volume("a", 40);
    assert_eq!(view.surfaces.get(0).volume(), 0.4);
    assert_eq!(
        view.surfaces.get(1).volume(),
        0.0,
        "the muted one stays muted"
    );
    let heard: Vec<_> = view
        .heard_from(7)
        .map(|(watch, volume)| (watch.stream.id.as_str(), volume))
        .collect();
    assert_eq!(heard, [("a", 40), ("b", 0)]);
    assert_eq!(view.heard_from(8).count(), 0);

    // A later state of one stream keeps that stream's own volume.
    let generation = view.watching[1].generation;
    view.update(Event::State {
        generation,
        slot: 1,
        stream: info("b", 7),
        phase: Phase::Receiving,
        detail: "again".into(),
    });
    assert_eq!(view.surfaces.get(1).volume(), 0.0);
    view.toggle_mute("b");
    assert_eq!(view.volume("b"), 100);
    assert_eq!(view.surfaces.get(1).volume(), 1.0);
    assert_eq!(view.volume("a"), 40);

    // Starting muted remembers the volume to come back to.
    view.start_muted("a", 60);
    assert_eq!(view.surfaces.get(0).volume(), 0.0);
    view.toggle_mute("a");
    assert_eq!(view.volume("a"), 60);
}

#[test]
fn a_stream_turned_down_to_nothing_comes_back_as_loud_as_before_that() {
    let mut view = View::default();
    let start = Instant::now();
    let turn = |view: &mut View, percent, after: u64| {
        view.turn(
            "a",
            percent,
            start + std::time::Duration::from_millis(after),
        );
    };
    view.set_volume("a", 30);
    for (step, percent) in [20, 10, 0].into_iter().enumerate() {
        turn(&mut view, percent, 5000 + step as u64 * 100);
    }
    assert!(!view.muted("a"), "turned up it climbs from nothing");
    view.toggle_mute("a");
    assert_eq!(view.volume("a"), 30);
    // Up a little from nothing and down again is still that turn's volume to come back to.
    turn(&mut view, 0, 9000);
    turn(&mut view, 5, 12_000);
    turn(&mut view, 0, 12_100);
    view.toggle_mute("a");
    assert_eq!(view.volume("a"), 30);
    // A volume listened at for a while is the one.
    turn(&mut view, 60, 20_000);
    turn(&mut view, 0, 30_000);
    view.toggle_mute("a");
    assert_eq!(view.volume("a"), 60);
}

#[test]
fn each_stream_is_evened_out_on_its_own_until_the_setting_changes() {
    let mut view = View::default();
    let evened = |view: &View| [0, 1].map(|slot| view.surfaces.get(slot).even_out());
    receiving(&mut view, "a", 0);
    receiving(&mut view, "b", 1);
    assert_eq!(evened(&view), [false, false], "the setting is off");

    view.toggle_even_out("b");
    assert!(view.evened("b") && !view.evened("a"));
    assert_eq!(evened(&view), [false, true]);
    // A later state of the stream keeps what its button said.
    let generation = view.watching[1].generation;
    view.update(Event::State {
        generation,
        slot: 1,
        stream: info("b", 7),
        phase: Phase::Receiving,
        detail: "again".into(),
    });
    assert_eq!(evened(&view), [false, true]);

    // Turning the setting on evens out every stream, and a new one starts that way.
    view.surfaces.set_even_out(true);
    view.follow_even_out();
    assert_eq!(evened(&view), [true, true]);
    receiving(&mut view, "c", 2);
    assert!(view.surfaces.get(2).even_out());
    view.toggle_even_out("a");
    assert_eq!(evened(&view), [false, true]);
    assert!(view.evened("c"));

    // Off again, every stream follows, the one switched by its button too.
    view.surfaces.set_even_out(false);
    view.follow_even_out();
    assert_eq!(evened(&view), [false, false]);
    assert!(!view.surfaces.get(2).even_out());
    assert!(!view.evened("a"));
}

fn info(id: &str, publisher: u16) -> StreamInfo {
    StreamInfo {
        id: id.into(),
        publisher,
        name: "Window".into(),
        viewers: 1,
        has_audio: false,
        server_relayed: false,
    }
}

fn receiving(view: &mut View, id: &str, slot: usize) -> u64 {
    let generation = view.surfaces.get(slot).begin();
    view.update(Event::State {
        generation,
        slot,
        stream: info(id, 7),
        phase: Phase::Receiving,
        detail: String::new(),
    });
    generation
}

#[test]
fn a_stream_put_away_never_leaves_the_stage_empty() {
    let shown = |view: &View| -> Vec<String> {
        view.shown().map(|watch| watch.stream.id.clone()).collect()
    };
    let mut view = View::default();
    for (slot, id) in ["a", "b", "c"].into_iter().enumerate() {
        receiving(&mut view, id, slot);
    }
    view.focus("a");
    view.hide("a");
    assert_eq!(shown(&view), ["a", "b", "c"], "the large one stays");
    view.hide("b");
    assert_eq!(shown(&view), ["a", "c"]);
    // In the grid too, until one is left, which has the stage to itself.
    view.show_grid();
    assert_eq!(shown(&view), ["a", "c"]);
    view.hide("c");
    assert_eq!(view.stage().map(|w| w.stream.id.as_str()), Some("a"));
    view.hide("a");
    assert_eq!(shown(&view), ["a"]);
    // The last one showing ends: the others come out, and stay out when one joins.
    view.forget("a");
    assert_eq!(shown(&view), ["b", "c"]);
    receiving(&mut view, "d", 0);
    assert_eq!(shown(&view), ["b", "c", "d"]);
    // With one large and one away, its end makes the one that shows large.
    view.focus("b");
    view.hide("c");
    view.forget("b");
    assert_eq!(view.stage().map(|w| w.stream.id.as_str()), Some("d"));
    // Making one large that is away shows it.
    view.focus("c");
    assert!(!view.is_hidden("c"));
}

#[test]
fn a_watch_that_broke_off_keeps_its_place_but_not_its_surface() {
    let mut view = View::default();
    let first = receiving(&mut view, "a", 0);
    receiving(&mut view, "b", 1);
    view.focus("a");
    let failed = |generation| Event::State {
        generation,
        slot: 0,
        stream: info("a", 7),
        phase: Phase::Failed,
        detail: String::new(),
    };
    assert!(view.broke_off(&failed(first)));
    assert!(!view.broke_off(&failed(first + 100)), "some other watch");
    view.hold("a");
    assert_eq!(view.watching("a").unwrap().label(), "Reconnecting");
    assert_eq!(view.focused.as_deref(), Some("a"), "still the large one");
    assert_eq!(view.held().count(), 1);

    // Its slot goes to another stream meanwhile, which its volume must not touch.
    let other = receiving(&mut view, "c", 0);
    view.set_volume("a", 30);
    view.toggle_even_out("a");
    assert_eq!(view.surfaces.get(0).volume(), 1.0);
    assert!(!view.surfaces.get(0).even_out());
    view.surfaces.get(0).publish(
        other,
        Image {
            width: 1,
            height: 1,
            pixels: vec![0; 4],
        },
        0.0,
    );
    view.sync_frame();
    assert!(view.watching("a").unwrap().frame.is_none());

    // The next try takes the place over, with the volume you gave it meanwhile.
    let again = view.surfaces.get(2).begin();
    let state = |phase| Event::State {
        generation: again,
        slot: 2,
        stream: info("a", 7),
        phase,
        detail: String::new(),
    };
    view.update(state(Phase::Requesting));
    assert_eq!(view.held().count(), 0);
    assert_eq!(view.watching("a").unwrap().label(), "Reconnecting");
    assert!((view.surfaces.get(2).volume() - 0.3).abs() < 1e-6);
    assert!(view.surfaces.get(2).even_out());
    view.update(state(Phase::Receiving));
    assert_eq!(
        view.watching("a").unwrap().label(),
        Phase::Receiving.label()
    );
    assert_eq!(view.focused.as_deref(), Some("a"));
}

#[test]
fn a_streamer_who_took_time_to_answer_let_you_in_by_hand() {
    let mut view = View::default();
    let generation = view.surfaces.get(0).begin();
    let state = |phase| Event::State {
        generation,
        slot: 0,
        stream: info("a", 7),
        phase,
        detail: String::new(),
    };
    view.update(state(Phase::Requesting));
    view.update(state(Phase::Negotiating));
    assert!(!view.watching[0].comeback.by_hand, "answered at once");
    view.update(state(Phase::Requesting));
    view.watching[0].comeback.asked = Instant::now().checked_sub(ANSWERS_BY_ITSELF);
    view.update(state(Phase::Negotiating));
    // The connection coming up is no second answer.
    view.update(state(Phase::Negotiating));
    assert!(view.watching[0].comeback.by_hand);
}

#[test]
fn the_view_tracks_the_newest_frame_and_wakes_for_every_shown_upload() {
    let mut view = View::default();
    let wakes = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counter = wakes.clone();
    view.surfaces.set_waker(Arc::new(move || {
        counter.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }));
    let generation = receiving(&mut view, "a", 0);
    let surface = view.surfaces.get(0).clone();
    let image = |w: u32, h: u32| Image {
        width: w,
        height: h,
        pixels: vec![255; (w * h * 4) as usize],
    };
    let (reshaped, fresh) = (
        Synced {
            reshaped: true,
            fresh: true,
        },
        Synced {
            reshaped: false,
            fresh: true,
        },
    );
    assert_eq!(
        view.sync_frame(),
        Synced::default(),
        "No picture before the first frame"
    );
    surface.publish(generation, image(4, 2), 0.0);
    assert_eq!(
        view.sync_frame(),
        reshaped,
        "The first frame shows the picture"
    );
    assert_eq!(surface.latest().map(|f| (f.width, f.height)), Some((4, 2)));
    for _ in 0..3 {
        surface.publish(generation, image(4, 2), 0.0);
    }
    assert_eq!(
        view.sync_frame(),
        fresh,
        "Same-shape frames ask for a frame, not the view"
    );
    assert_eq!(
        view.sync_frame(),
        Synced::default(),
        "A picture is painted once"
    );
    assert_eq!(wakes.load(std::sync::atomic::Ordering::Relaxed), 4);
    surface.publish(generation, image(2, 4), 0.0);
    assert_eq!(view.sync_frame(), reshaped);
    assert_eq!(wakes.load(std::sync::atomic::Ordering::Relaxed), 5);
    // Off screen, only a change of shape wakes the window, and nothing asks for a frame.
    surface.set_shown(false);
    surface.publish(generation, image(2, 4), 0.0);
    assert_eq!(wakes.load(std::sync::atomic::Ordering::Relaxed), 5);
    assert_eq!(view.sync_frame(), Synced::default());
    surface.publish(generation, image(4, 2), 0.0);
    assert_eq!(wakes.load(std::sync::atomic::Ordering::Relaxed), 6);
    assert_eq!(
        view.sync_frame(),
        Synced {
            reshaped: true,
            fresh: false,
        }
    );
    surface.set_shown(true);
    // A stale end leaves the session's pictures; its own end frees them.
    surface.end(generation + 1000);
    assert!(surface.latest().is_some());
    view.clear_picture();
    assert!(view.watching.is_empty());
    assert_eq!(surface.latest(), None);
    assert!(surface.state.lock().unwrap().picture.is_none());
    surface.publish(generation, image(4, 2), 0.0);
    assert_eq!(
        view.sync_frame(),
        Synced::default(),
        "A closed session cannot bring the picture back"
    );
}

#[test]
fn several_streams_play_side_by_side_and_one_can_take_the_stage() {
    let mut view = View::default();
    let a = receiving(&mut view, "a", 0);
    let b = receiving(&mut view, "b", 1);
    assert_ne!(a, b, "Generations are unique across surfaces");
    assert_eq!(view.watching.len(), 2);
    assert_eq!(
        view.stage().map(|w| w.generation),
        Some(a),
        "The second starts small"
    );
    view.show_grid();
    assert!(view.stage().is_none(), "Two streams share the stage");
    view.focus("b");
    assert_eq!(view.stage().map(|w| w.generation), Some(b));
    view.surfaces.get(0).publish(
        a,
        Image {
            width: 2,
            height: 2,
            pixels: vec![0; 16],
        },
        0.0,
    );
    assert!(view.sync_frame().reshaped);
    assert!(view.watching[0].frame.is_some() && view.watching[1].frame.is_none());
    view.forget("b");
    assert!(view.focused.is_none());
    assert_eq!(view.stage().map(|w| w.generation), Some(a));
    // A late state from the forgotten stream can't bring it back.
    view.update(Event::State {
        generation: b,
        slot: 1,
        stream: info("b", 7),
        phase: Phase::Receiving,
        detail: String::new(),
    });
    assert_eq!(view.watching.len(), 1);
}

#[test]
fn your_own_pictures_join_the_stage_without_counting_as_watched() {
    let mut view = View::default();
    let watched = view.surfaces.get(0).begin();
    let slot = MAX_WATCHES;
    let own = view.surfaces.get(slot).begin();
    assert!(own > watched);
    let share = |shown: Option<(usize, u64)>| publishing::Status {
        key: 3,
        active: true,
        source: "Camera".into(),
        shown,
        ..Default::default()
    };
    view.update(Event::Publishing(share(Some((slot, own)))));
    assert_eq!(view.watching.len(), 1);
    assert_eq!(view.watched(), 0);
    assert_eq!(
        view.stage().and_then(|w| w.own),
        Some(3),
        "it fills the stage alone"
    );
    // A watch started before it still arrives: hiding or showing it stops nothing.
    view.update(Event::State {
        generation: watched,
        slot: 0,
        stream: info("a", 7),
        phase: Phase::Receiving,
        detail: String::new(),
    });
    assert_eq!(view.watched(), 1);
    view.focused = Some(View::own_id(3));
    view.clear_picture();
    assert_eq!(view.watched(), 0);
    assert_eq!(view.watching.len(), 1, "Stop All leaves your own picture");
    view.update(Event::Publishing(share(None)));
    assert!(view.watching.is_empty());
    assert!(view.focused.is_none());
    view.update(Event::Publishing(share(Some((slot, own)))));
    view.update(Event::Publishing(publishing::Status {
        key: 3,
        ..Default::default()
    }));
    assert!(
        view.watching.is_empty(),
        "an ended share takes its picture along"
    );
    assert!(!view.sharing.active());
}

#[test]
fn a_stream_that_joins_starts_small_unless_you_chose_the_grid() {
    let large = |view: &View| view.stage().map(|w| w.stream.id.clone());
    let mut view = View::default();
    receiving(&mut view, "a", 0);
    view.others_hidden = true;
    receiving(&mut view, "b", 1);
    assert_eq!(large(&view).as_deref(), Some("a"));
    assert!(!view.others_hidden, "the one that joined shows");
    receiving(&mut view, "c", 2);
    assert_eq!(large(&view).as_deref(), Some("a"));
    // The grid, once chosen, outlasts a stream that ends and comes back.
    view.show_grid();
    view.forget("b");
    view.forget("c");
    assert_eq!(large(&view).as_deref(), Some("a"), "alone on the stage");
    receiving(&mut view, "b", 1);
    assert_eq!(large(&view), None, "the grid again");
    // Until one is made large.
    view.focus("b");
    view.forget("a");
    view.forget("b");
    receiving(&mut view, "d", 0);
    receiving(&mut view, "e", 1);
    assert_eq!(large(&view).as_deref(), Some("d"));
}

#[test]
fn the_only_stream_ending_takes_the_fold_with_it() {
    let mut view = View::default();
    receiving(&mut view, "a", 0);
    assert_eq!(view.focused, None, "large without being made so");
    view.others_hidden = true;
    view.forget("a");
    receiving(&mut view, "b", 0);
    assert!(
        !view.others_hidden,
        "nothing was folded away around this one"
    );
}

#[test]
fn a_stream_that_joined_during_full_screen_is_small_after_it() {
    let mut view = View::default();
    receiving(&mut view, "a", 0);
    let before = view.arrangement();
    view.focus("a");
    view.others_hidden = true;
    receiving(&mut view, "b", 1);
    assert!(view.others_hidden, "full screen keeps to its stream");
    view.arrange(before);
    assert_eq!(view.stage().map(|w| w.stream.id.as_str()), Some("a"));
    assert!(!view.others_hidden);
}

#[test]
fn the_large_stream_ending_hands_the_stage_to_the_next() {
    let mut view = View::default();
    for (slot, id) in ["a", "b", "c"].into_iter().enumerate() {
        receiving(&mut view, id, slot);
    }
    view.focus("b");
    view.others_hidden = true;
    view.forget("b");
    assert_eq!(view.stage().map(|w| w.stream.id.as_str()), Some("a"));
    assert!(
        !view.others_hidden,
        "they were hidden for the one that ended"
    );
    view.forget("a");
    assert_eq!(view.focused, None, "one left needs no focus");
    assert_eq!(view.stage().map(|w| w.stream.id.as_str()), Some("c"));
}

#[test]
fn an_arrangement_comes_back_unless_its_large_stream_ended() {
    let mut view = View::default();
    for (slot, id) in ["a", "b", "c"].into_iter().enumerate() {
        receiving(&mut view, id, slot);
    }
    view.show_grid();
    let grid = view.arrangement();
    view.focus("c");
    view.focus("a");
    view.others_hidden = true;
    view.arrange(grid.clone());
    assert_eq!(view.arrangement(), grid);
    view.focus("b");
    view.others_hidden = true;
    let alone = view.arrangement();
    view.forget("b");
    view.arrange(alone);
    assert_eq!(view.focused.as_deref(), Some("a"), "still one large");
    assert!(!view.others_hidden);
}

#[test]
fn each_stream_mixes_at_its_own_volume() {
    let surfaces = Surfaces::default();
    let a = surfaces.get(0).begin();
    let b = surfaces.get(1).begin();
    surfaces.get(0).publish_audio(a, &[16384; 4 * 960]);
    surfaces.get(1).publish_audio(b, &[16384; 4 * 960]);
    surfaces.get(1).set_volume(0.5);
    let mut mixed = [0.0; 960];
    surfaces.mix_audio(&mut mixed, |_, _, _| {});
    // The block fades in, so its last frame is at full volume.
    assert!(mixed[958..].iter().all(|s| (s - 0.75).abs() < 1e-3));
}

#[test]
fn latest_frame_replaces_backlog_and_rejects_closed_or_old_sessions() {
    let surface = Surface::default();
    let frame = || Image {
        width: 1,
        height: 1,
        pixels: vec![0, 0, 0, 255],
    };
    let first = surface.begin();
    surface.publish(first, frame(), 0.0);
    surface.publish(first, frame(), 0.0);
    assert_eq!(surface.latest().unwrap().sequence, 2);
    assert!(surface.take().is_some());
    assert!(surface.take().is_none());
    let second = surface.begin();
    surface.publish(first, frame(), 0.0);
    surface.end(first);
    surface.publish(second, frame(), 0.0);
    assert_eq!(surface.latest().unwrap().generation, second);
    surface.end(second);
    surface.publish(second, frame(), 0.0);
    assert!(surface.latest().is_none());
}

#[test]
fn stopped_and_previous_receivers_cannot_replace_the_current_picture_or_stats() {
    let mut view = View::default();
    view.update(Event::State {
        generation: 20,
        slot: 0,
        stream: info("stream", 7),
        phase: Phase::Receiving,
        detail: String::new(),
    });
    view.update(Event::Stats {
        generation: 10,
        stats: Stats {
            packets: 99,
            ..Default::default()
        },
    });
    view.update(Event::State {
        generation: 10,
        slot: 0,
        stream: info("stream", 7),
        phase: Phase::Failed,
        detail: "Old session".into(),
    });
    assert_eq!(view.watching[0].phase, Phase::Receiving);
    assert_eq!(view.watching[0].stats.packets, 0);
    view.update(Event::State {
        generation: 20,
        slot: 0,
        stream: info("stream", 7),
        phase: Phase::Stopped,
        detail: "Stopped".into(),
    });
    view.update(Event::Stats {
        generation: 20,
        stats: Stats {
            packets: 99,
            ..Default::default()
        },
    });
    assert!(!view.active());
}
