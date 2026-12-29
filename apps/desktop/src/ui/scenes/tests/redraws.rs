//! How often the view is built, and that no way through the app stops it.

use super::*;

/// The events a quiet call brings in one second, and how often they built the view.
fn a_second_in_a_call(
    rt: &mut Runtime<App>,
    mut level: impl FnMut(u64) -> f32,
    usage: usage::ConnectionUsage,
) -> usize {
    let id = rt.state.active.unwrap();
    let send = |rt: &mut Runtime<App>, message| {
        rt.update(|s, tx| crate::ui::dispatch(s, tx, message));
        rt.frame(0.02);
    };
    VIEWS.set(0);
    for tenth in 0..10 {
        let event = client::Event::Meter {
            level: level(tenth),
            sent: tenth,
            received: tenth,
            audio_buffer_bytes: 0,
        };
        send(rt, crate::Message::Backend(id, event));
    }
    let event = client::Event::Usage {
        network: Default::default(),
        connection: usage,
    };
    send(rt, crate::Message::Backend(id, event));
    send(rt, crate::Message::UsageTick);
    VIEWS.get()
}

#[test]
fn a_call_builds_the_view_once_a_second_and_the_meter_still_moves() {
    let mut app = App::with_devices(crate::audio::Devices::default(), None);
    connected(&mut app);
    let good = app.server().connection_usage;
    let mut rt = Runtime::new(app, counted_view, (1180.0, 790.0), Env::new(true, 1.0));
    run(&mut rt, 60, 1.0 / 30.0);
    // Room noise and speech alike. The tick once a second is what is left.
    let speech = |tenth: u64| 0.1 + 0.05 * tenth as f32;
    assert_eq!(a_second_in_a_call(&mut rt, speech, good), 1);
    assert_eq!(rt.state.level, speech(9), "the reading itself is kept");
    let shown = rt.state.ui.microphone_meter.get();
    assert!((shown - speech(9).sqrt()).abs() <= 1.0 / 64.0, "{shown}");
    assert_eq!(
        a_second_in_a_call(&mut rt, |t| 0.0004 + 0.00005 * t as f32, good),
        1
    );
    assert_eq!(rt.state.ui.microphone_meter.get(), 0.0, "a quiet room");

    // A server that stops answering shows at once, and so does its recovery.
    let silent = |seconds| usage::ConnectionUsage {
        server_silent_seconds: Some(seconds),
        ..good
    };
    assert_eq!(a_second_in_a_call(&mut rt, |_| 0.0, silent(2)), 1);
    assert!(a_second_in_a_call(&mut rt, |_| 0.0, silent(6)) > 1);
    assert_eq!(a_second_in_a_call(&mut rt, |_| 0.0, silent(7)), 1);
    assert!(a_second_in_a_call(&mut rt, |_| 0.0, good) > 1);

    // Statistics shows the counters, so every one of them counts there.
    rt.state.tab = Tab::Statistics;
    assert!(a_second_in_a_call(&mut rt, |_| 0.0, good) >= 10);
}

/// Goes about the app as a person might, only faster and at random: other scenes, Settings
/// and its pages, the tabs, the wheel, Escape, other window sizes, and rests in between.
fn wander(seed: u64, steps: usize) {
    let mut random = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let mut pick = move |n: usize| {
        random ^= random << 13;
        random ^= random >> 7;
        random ^= random << 17;
        (random >> 20) as usize % n
    };
    let mut rt = runtime(SCENES[pick(SCENES.len())].1, (1180.0, 790.0));
    for _ in 0..steps {
        match pick(12) {
            0 | 1 => {
                let scene = SCENES[pick(SCENES.len())].1;
                rt.update(move |s, _| {
                    *s = App::with_devices(crate::audio::Devices::default(), None);
                    scene(s);
                });
            }
            2 | 3 => {
                let page = SettingsPage::ALL[pick(SettingsPage::ALL.len())];
                let _ = rt.state.update(crate::Message::OpenSettings(page));
            }
            4 | 5 => {
                let _ = rt.state.update(crate::Message::CloseSettings);
            }
            6 => {
                let tab = [Tab::Home, Tab::Statistics, Tab::Monster][pick(3)];
                let _ = rt.state.update(crate::Message::ShowTab(tab));
            }
            7 => {
                let (w, h) = rt.viewport();
                let at = (pick(w as usize) as f32, pick(h as usize) as f32);
                rt.pointer_move(at.0, at.1);
                rt.wheel(at.0, at.1, if pick(2) == 0 { 240.0 } else { -240.0 });
            }
            8 => {
                rt.key(rune::KeyEvent {
                    key: rune::Key::Escape,
                    mods: rune::Mods::default(),
                });
            }
            9 => {
                let size = [(900.0, 600.0), (1180.0, 790.0), (1600.0, 1000.0)][pick(3)];
                rt.set_viewport(size, 1.0 + pick(2) as f32);
            }
            _ => rt.rest(),
        }
        if pick(3) == 0 {
            rt.invalidate();
        }
        for _ in 0..1 + pick(40) {
            rt.frame(1.0 / 60.0);
        }
        if pick(4) == 0 {
            rt.rest();
        }
    }
}

/// Rune keeps its tables of what is on screen from frame to frame and packs them once much
/// of the screen has gone. Build 155 stopped the app that way a second after Settings was
/// closed: one table still held the places from before the packing.
#[test]
fn wandering_about_the_app_never_stops_it() {
    let number = |name: &str| {
        std::env::var(name)
            .ok()
            .and_then(|value| value.parse().ok())
    };
    let from: u64 = number("FLEXSPEAK_WANDER_FROM").unwrap_or(1);
    let walks: u64 = number("FLEXSPEAK_WANDER_WALKS").unwrap_or(24);
    let steps = number("FLEXSPEAK_WANDER_STEPS").unwrap_or(40) as usize;
    let next = std::sync::atomic::AtomicU64::new(from);
    let failed = std::sync::Mutex::new(Vec::new());
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                loop {
                    let seed = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    if seed >= from + walks {
                        break;
                    }
                    let walk = std::panic::AssertUnwindSafe(|| wander(seed, steps));
                    if std::panic::catch_unwind(walk).is_err() {
                        failed.lock().unwrap().push(seed);
                    }
                }
            });
        }
    });
    let failed = failed.into_inner().unwrap();
    assert!(failed.is_empty(), "these walks stopped it: {failed:?}");
}
