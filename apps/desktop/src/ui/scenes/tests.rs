mod account;
mod arrival;
mod caffeine;
mod channels;
mod chat_lines;
mod chat_panel;
mod chat_reach;
mod chat_tabs;
mod chat_window;
mod collection;
mod drawing;
mod extras;
mod fit;
mod flavours;
mod fold_handle;
mod going_live;
mod hover_lists;
mod keyboard;
mod large_chat;
mod leaderboard;
mod notices;
mod offers;
mod openings;
mod passing_name;
mod people;
mod picking;
mod recording_keys;
mod redraws;
mod requests;
mod server_log;
mod server_rail;
mod servers;
mod settings_pages;
mod shortcuts;
mod stage;
mod steady;
mod stream_bars;
mod whispers;

use super::*;

use crate::ui::home::initials;
use crate::ui::theme;
use rune::{Env, Runtime};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use super::super::state::ShareMenu;
use super::account::*;
use super::cans::*;
use super::chat::*;
use super::chat_files::*;
use super::chat_history::*;
use super::connected::*;
use super::dialogs::*;
use super::evening::*;
use super::multiview::*;
use super::people::*;
use super::server_list::*;
use super::servers::*;
use super::settings_pages::*;
use super::setup::*;
use super::sharing::*;
use super::tree::*;
use super::watching::*;
use super::whispering::*;
use crate::alerts::Source;
use crate::updater::Phase;
use crate::{SettingsPage, Tab, chat, client, onboarding, usage};

fn runtime(scene: fn(&mut App), size: (f32, f32)) -> Runtime<App> {
    let mut app = App::with_devices(crate::audio::Devices::default(), None);
    scene(&mut app);
    let mut rt = shown(app, size);
    rt.on_key = Some(crate::ui::keys::on_key);
    rt.step_headless(0.0);
    rt
}

thread_local! {
    /// The text a window before this one had shaped and drawn.
    static TEXT: std::cell::Cell<Option<rune::text::TextSystem>> =
        const { std::cell::Cell::new(None) };
}

/// A window on `app`, with the fonts and glyphs of the last one [`put_away`] on this thread.
fn shown(app: App, size: (f32, f32)) -> Runtime<App> {
    shown_by(crate::ui::view, app, size)
}

/// The same with a view of the test's own around the window's.
fn shown_by(
    view: fn(&App, &mut rune::Cx<App>) -> rune::El,
    app: App,
    size: (f32, f32),
) -> Runtime<App> {
    let env = Env::new(true, 2.0);
    match TEXT.take() {
        Some(text) => Runtime::with_text(app, view, size, env, text),
        None => Runtime::new(app, view, size, env),
    }
}

/// Keeps a window's fonts and glyphs for the next one. The app reads its fonts and draws its
/// glyphs once too, and a test of many scenes took most of its time doing it for each.
fn put_away(mut rt: Runtime<App>) {
    TEXT.set(Some(std::mem::take(rt.split_state_and_text_mut().1)));
}

/// Runs `check` on every scene, spread over every core. Each takes the next one that's left:
/// neighbours in the list are alike, so fixed shares left one thread with all the slow ones.
fn for_every_scene(check: impl Fn(&str, fn(&mut App)) + Sync) {
    let next = AtomicUsize::new(0);
    let take = || SCENES.get(next.fetch_add(1, Ordering::Relaxed));
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                while let Some(&(name, scene)) = take() {
                    check(name, scene);
                }
            });
        }
    });
}

/// `--scene` finds a scene by its name, and in light mode by that with `-light` after it.
#[test]
fn every_scene_has_a_name_of_its_own() {
    let mut names = std::collections::HashSet::new();
    for (name, _) in SCENES.iter() {
        assert!(names.insert(name), "two scenes are called {name}");
        assert!(in_light(name).is_none(), "{name} means another one too");
        assert!(in_light(&format!("{name}-light")).is_some(), "{name}");
    }
    assert!(in_light("nothing-light").is_none());
}

thread_local! {
    static VIEWS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The window's view, counting how often it is built.
fn counted_view(s: &App, cx: &mut rune::Cx<App>) -> rune::El {
    VIEWS.set(VIEWS.get() + 1);
    crate::ui::view(s, cx)
}

/// What the client was asked to do since the last look.
fn asked(
    commands: &mut tokio::sync::mpsc::Receiver<crate::client::Command>,
) -> Vec<crate::client::Command> {
    std::iter::from_fn(|| commands.try_recv().ok()).collect()
}

/// The first label that ends in one of `ends`, in the element with this key.
fn label_in(rt: &Runtime<App>, key: &str, ends: &[&str]) -> Option<String> {
    rt.elements()
        .iter()
        .filter(|e| !e.exiting && e.path.split('/').any(|part| part == key))
        .filter_map(|e| e.label.clone())
        .find(|label| ends.iter().any(|end| label.ends_with(end)))
}

/// The tooltip that shows once the pointer has rested on an element.
fn tooltip(rt: &mut Runtime<App>, key: &str) -> String {
    hover(rt, key);
    rt.step_headless(rt.help_delay + 0.2);
    let shown = rt.help_tooltip().map(|(tip, _)| tip.to_owned());
    shown.unwrap_or_else(|| panic!("no tooltip on {key}"))
}

/// The connection of the server on screen, to read what it is told.
fn commands(rt: &mut Runtime<App>) -> tokio::sync::mpsc::Receiver<client::Command> {
    let (sender, commands) = tokio::sync::mpsc::channel(8);
    rt.state.server_mut().session = Some(sender);
    commands
}

/// Hands the app a message from outside the view, as a finished task does, and redraws.
fn deliver(rt: &mut Runtime<App>, message: crate::Message) {
    let _ = rt.state.update(message);
    rt.invalidate();
}

fn settle(rt: &mut Runtime<App>) {
    run(rt, 30, 1.0 / 60.0);
}

/// Scrolls `body` a notch at a time until `key` sits wholly inside it.
fn scroll_into_view(rt: &mut Runtime<App>, body: &str, key: &str) {
    for _ in 0..40 {
        let ([_, top, _, height], _) = rt.presented(body).unwrap_or_else(|| panic!("no {body}"));
        let ([_, y, _, h], _) = rt.presented(key).unwrap_or_else(|| panic!("no {key}"));
        if y >= top && y + h <= top + height {
            return;
        }
        let (x, center) = rt.find(body).unwrap();
        rt.wheel(x, center, if y < top { 60.0 } else { -60.0 });
        settle(rt);
    }
    panic!("{key} never came into view");
}

fn hover(rt: &mut Runtime<App>, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("no {key}"));
    rt.pointer_move(x, y);
    settle(rt);
}

fn click(rt: &mut Runtime<App>, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("no {key}"));
    rt.pointer_move(x, y);
    rt.step_headless(1.0 / 60.0);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    settle(rt);
}

/// A click with these keys held.
fn click_with(rt: &mut Runtime<App>, key: &str, shift: bool, cmd: bool) {
    let mods = rune::Mods {
        shift,
        cmd,
        ctrl: cmd,
        ..Default::default()
    };
    rt.physical_input(rune::PhysicalInput::Modifiers(mods));
    click(rt, key);
    rt.physical_input(rune::PhysicalInput::Modifiers(Default::default()));
}

fn drag(rt: &mut Runtime<App>, from: &str, to: &str) {
    let (x, y) = rt.find(from).unwrap_or_else(|| panic!("no {from}"));
    let (to_x, to_y) = rt.find(to).unwrap_or_else(|| panic!("no {to}"));
    rt.pointer_move(x, y);
    rt.step_headless(1.0 / 60.0);
    rt.pointer_down(x, y);
    rt.pointer_move((x + to_x) / 2.0, (y + to_y) / 2.0);
    rt.step_headless(1.0 / 60.0);
    rt.pointer_move(to_x, to_y);
    rt.step_headless(1.0 / 60.0);
    rt.step_headless(1.0 / 60.0);
    assert_eq!(
        rt.state
            .ui
            .tile_drag
            .as_ref()
            .and_then(|d| d.target.clone()),
        Some(to.trim_start_matches("tile-").to_owned()),
        "dragging {from} over {to} must offer that drop"
    );
    rt.pointer_up(to_x, to_y);
    settle(rt);
    assert!(rt.state.ui.tile_drag.is_none());
}

fn temp_settings(rt: &mut Runtime<App>, name: &str) -> std::path::PathBuf {
    let root = crate::testing::folder(name);
    rt.state.settings_path = Some(root.join("settings.json"));
    root
}

/// The beat of the can being opened, if one is.
fn beat(rt: &Runtime<App>) -> Option<crate::monster::Beat> {
    rt.state.monster.reveal.as_ref().map(|reveal| reveal.beat)
}

/// The flavours the Add panel offers, by their ids as they read.
fn offered(rt: &Runtime<App>) -> Vec<String> {
    let mut tiles: Vec<([f32; 4], String)> = rt
        .elements()
        .iter()
        .filter(|e| !e.exiting)
        .filter_map(|e| {
            let id = e.key.as_deref()?.strip_prefix("monster-flavour-")?;
            Some((e.rect, id.to_owned()))
        })
        .collect();
    tiles.sort_by(|(a, _), (b, _)| a[1].total_cmp(&b[1]).then(a[0].total_cmp(&b[0])));
    tiles.into_iter().map(|(_, id)| id).collect()
}

fn click_at(rt: &mut Runtime<App>, x: f32, y: f32) {
    rt.pointer_move(x, y);
    rt.step_headless(1.0 / 60.0);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    settle(rt);
}

/// Whether a card is open in the viewer.
fn viewer_open(rt: &Runtime<App>) -> bool {
    let shown = |key: &str| key.starts_with("viewer-can-");
    rt.elements()
        .iter()
        .any(|e| !e.exiting && e.key.as_deref().is_some_and(shown))
}

/// How many cards the page lays out in its grid.
fn cards(rt: &Runtime<App>) -> usize {
    rt.elements()
        .iter()
        .filter(|e| {
            !e.exiting
                && e.key
                    .as_deref()
                    .is_some_and(|key| key.starts_with("card-can"))
        })
        .count()
}

/// Whether some text on screen says `words`.
fn says(rt: &Runtime<App>, words: &str) -> bool {
    rt.elements()
        .iter()
        .any(|e| !e.exiting && e.text.as_deref().is_some_and(|text| text.contains(words)))
}

fn typed(rt: &mut Runtime<App>, text: &str) {
    for c in text.chars() {
        key(rt, rune::Key::Text(c.to_string()), false);
    }
}

/// The scroll viewport of what the chat shows.
fn chat_view(rt: &Runtime<App>) -> String {
    crate::ui::chat_view(&rt.state)
}

/// A keyed element's box: x, y, width, height.
fn rect(rt: &Runtime<App>, key: &str) -> [f32; 4] {
    rt.elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(key) && !e.exiting)
        .unwrap_or_else(|| panic!("no {key}"))
        .target
}

/// Where an element is drawn this frame, part way through its spring, and how many of it
/// there are: an element built anew fades in while its old self fades out.
fn drawn(rt: &Runtime<App>, key: &str) -> ([f32; 4], usize) {
    let count = rt
        .elements()
        .into_iter()
        .filter(|e| e.key.as_deref() == Some(key))
        .count();
    (
        rt.presented(key).unwrap_or_else(|| panic!("no {key}")).0,
        count,
    )
}

/// Presses `key` and follows `tile` for a few frames: it must set off from where it was
/// and be on its way, not there yet and not drawn twice.
fn glides(rt: &mut Runtime<App>, key: &str, tile: &str) {
    let before = rect(rt, tile);
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("no {key}"));
    rt.pointer_move(x, y);
    rt.step_headless(1.0 / 60.0);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    for _ in 0..6 {
        rt.step_headless(1.0 / 60.0);
    }
    let after = rect(rt, tile);
    let (now, count) = drawn(rt, tile);
    assert_eq!(count, 1, "{tile} is one element through the change");
    let part = |side: usize| (now[side] - before[side]) / (after[side] - before[side]);
    let side = (0..4)
        .max_by(|a, b| {
            (after[*a] - before[*a])
                .abs()
                .total_cmp(&(after[*b] - before[*b]).abs())
        })
        .unwrap();
    assert!(
        (0.05..0.97).contains(&part(side)),
        "pressing {key}: {tile} went {:.2} of the way from {before:?} to {after:?}",
        part(side)
    );
    // The picture inside keeps to its box on the way.
    let video = rt
        .elements()
        .into_iter()
        .filter(|e| e.key.as_deref() == Some("video"))
        .any(|e| (0..4).all(|side| (e.target[side] - after[side]).abs() < 2.5));
    assert!(video, "a picture fills {tile}");
    settle(rt);
    settle(rt);
}

fn frames(rt: &mut Runtime<App>, count: usize) {
    run(rt, count, 1.0 / 60.0);
}

/// Lets `count` frames of `dt` seconds go by. As the window does, it draws none while nothing
/// moves and nothing is due: that time goes by in one frame, up to the next that is due.
fn run(rt: &mut Runtime<App>, count: usize, dt: f64) {
    let mut left = count;
    while left > 0 {
        rt.step_headless(dt);
        left -= 1;
        if rt.animating() || rt.needs_commit() || rt.stale() {
            continue;
        }
        let until_due = rt.wake_deadline().map_or(f64::MAX, |at| at - rt.clock());
        // The frame in which something is due is one of its own, as is the one before it.
        let at_rest = ((until_due / dt).ceil() - 1.0).clamp(0.0, left as f64) as usize;
        if at_rest > 1 {
            rt.step_headless(at_rest as f64 * dt);
            left -= at_rest;
        }
    }
}

fn right_click(rt: &mut Runtime<App>, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("no {key}"));
    rt.pointer_move(x, y);
    rt.step_headless(1.0 / 60.0);
    rt.secondary_down(x, y);
    rt.secondary_up(x, y);
    settle(rt);
}

/// Runs what the poll does to the stage's overlays, `after` from now.
fn pass(rt: &mut Runtime<App>, after: std::time::Duration) {
    crate::ui::streams::tick(&mut rt.state, std::time::Instant::now() + after);
    rt.invalidate();
    frames(rt, 3);
}

/// Everything that stands in a stream's box, whatever its key.
fn in_box(rt: &Runtime<App>, id: &str) -> Vec<rune::runtime::ElementInfo> {
    let elements = rt.elements();
    let tile = format!("tile-{id}");
    let tile = elements
        .iter()
        .find(|e| e.key.as_deref() == Some(&tile) && !e.exiting)
        .unwrap_or_else(|| panic!("no box for {id}"));
    let within = format!("{}/", tile.path);
    let inside = |e: &&rune::runtime::ElementInfo| !e.exiting && e.path.starts_with(&within);
    elements.iter().filter(inside).cloned().collect()
}

/// Where an element of a stream's box is.
fn place_in(rt: &Runtime<App>, id: &str, key: &str) -> [f32; 4] {
    let mut inside = in_box(rt, id).into_iter();
    inside
        .find(|e| e.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("no {key} in the box of {id}"))
        .target
}

/// Whether the open chat leaves this place free.
fn clear_of_the_chat(rt: &Runtime<App>, [x, y, width, height]: [f32; 4]) -> bool {
    let [left, top, _, _] = rect(rt, "chat");
    x + width <= left || y + height <= top
}

/// Windows from the smallest to a large screen.
const WINDOWS: [(f32, f32); 5] = [
    crate::MIN_SIZE,
    (900.0, 640.0),
    (1180.0, 790.0),
    (1400.0, 900.0),
    (1920.0, 1080.0),
];

fn press(rt: &mut Runtime<App>, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("no {key}"));
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    for _ in 0..20 {
        rt.step_headless(1.0 / 60.0);
    }
}

fn key(rt: &mut Runtime<App>, key: rune::Key, cmd: bool) {
    rt.key(rune::KeyEvent {
        key,
        mods: rune::Mods {
            cmd,
            ..Default::default()
        },
    });
    for _ in 0..20 {
        rt.step_headless(1.0 / 60.0);
    }
}
