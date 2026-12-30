//! Drawing on a stream you watch, by mouse and keyboard, and what whoever shares it does about
//! that.

use super::super::drawing::{Streamer, circle, drawing_typing};
use super::*;
use crate::app::drawing::Msg;
use crate::extras::Extra;
use crate::streaming::draw::{Kind, Lets, ME, Tool};
use crate::streaming::publishing::Status;
use crate::{Message, ui::streams};

const SIZE: (f32, f32) = (1400.0, 900.0);

/// A window on `scene`, where the stream on this slot is somebody's who lets you draw on it.
fn watched(scene: fn(&mut App), slot: usize) -> (Runtime<App>, Streamer) {
    let mut rt = runtime(scene, SIZE);
    let streamer = Streamer::new(&mut rt.state, slot, true);
    rt.invalidate();
    settle(&mut rt);
    (rt, streamer)
}

/// One stream in the window, with this tool in your hand.
fn with_tool(tool: &str) -> (Runtime<App>, Streamer) {
    let (mut rt, streamer) = watched(watching_solo_hover, 0);
    hover(&mut rt, "stage");
    click(&mut rt, "draw");
    click(&mut rt, tool);
    (rt, streamer)
}

/// Where a place on the picture is in the window, given by its parts of the picture.
fn on_picture(rt: &Runtime<App>, (x, y): (f32, f32)) -> (f32, f32) {
    let [left, top, w, h] = rect(rt, "marks-over");
    (left + x * w, top + y * h)
}

/// Goes over these places with the button held.
fn stroke(rt: &mut Runtime<App>, places: &[(f32, f32)]) {
    let places: Vec<_> = places.iter().map(|at| on_picture(rt, *at)).collect();
    let (x, y) = places[0];
    rt.pointer_move(x, y);
    rt.step_headless(1.0 / 60.0);
    rt.pointer_down(x, y);
    for (x, y) in &places[1..] {
        rt.pointer_move(*x, *y);
        rt.step_headless(1.0 / 60.0);
    }
    let (x, y) = places[places.len() - 1];
    rt.pointer_up(x, y);
    settle(rt);
}

fn click_on(rt: &mut Runtime<App>, at: (f32, f32)) {
    stroke(rt, &[at]);
}

/// What you have on the picture of the stream on the first slot.
fn mine(rt: &Runtime<App>) -> Vec<Kind> {
    let surface = rt.state.server().streaming.surfaces.get(0);
    surface.sheet().look(Instant::now(), |board| {
        let me = board.person(ME).into_iter();
        me.flat_map(|me| me.marks.iter().map(|mark| mark.kind.clone()))
            .collect()
    })
}

/// Your words there, each with its place on a picture of one by one.
fn words(rt: &Runtime<App>) -> Vec<(String, [f32; 2])> {
    let marks = mine(rt).into_iter();
    marks
        .filter_map(|kind| match kind {
            Kind::Words { at, text } => Some((text, at.on([1.0, 1.0]))),
            _ => None,
        })
        .collect()
}

/// What about drawing is on disk.
fn saved(root: &std::path::Path) -> crate::settings::Drawing {
    let settings = crate::settings::load(&root.join("settings.json"));
    settings.unwrap().unwrap().drawing
}

fn near([x, y]: [f32; 2], (to_x, to_y): (f32, f32)) -> bool {
    (x - to_x).abs() < 0.01 && (y - to_y).abs() < 0.01
}

fn letter(rt: &mut Runtime<App>, letter: &str) {
    key(rt, rune::Key::Text(letter.into()), false);
}

#[test]
fn the_pencil_turns_the_bar_into_tools_and_nothing_on_it_moves() {
    let mut rt = runtime(watching_solo_hover, SIZE);
    hover(&mut rt, "stage");
    assert!(rt.find("solo-bar").is_some());
    assert!(
        rt.find("draw").is_none(),
        "whoever shares it can't have that"
    );
    let streamer = Streamer::new(&mut rt.state, 0, true);
    rt.invalidate();
    settle(&mut rt);
    let places =
        |rt: &Runtime<App>| ["solo-bar", "draw", "more", "fullscreen"].map(|key| rect(rt, key));
    let before = places(&rt);
    let end = rect(&rt, "stop-watching");
    click(&mut rt, "draw");
    assert!(rt.find("draw-tools").is_some());
    assert_eq!(places(&rt), before);
    for key in ["draw-pointer", "draw-pen", "draw-eraser", "draw-words"] {
        assert!(rt.find(key).is_some(), "{key}");
    }
    // The last button puts the tools away first, so the stream doesn't end by mistake.
    assert!(rt.find("stop-watching").is_none());
    assert_eq!(rect(&rt, "stop-drawing"), end);
    click(&mut rt, "stop-drawing");
    assert!(rt.find("draw-tools").is_none());
    assert_eq!(rt.state.server().streaming.watching.len(), 1);
    assert_eq!(rect(&rt, "stop-watching"), end);
    // The pencil does the same from its own place.
    click(&mut rt, "draw");
    click(&mut rt, "draw");
    assert!(rt.state.ui.drawing.on.is_none());

    // Switched off by whoever shares it, there is no pencil either.
    streamer.canvas.set(Lets {
        offered: true,
        open: false,
    });
    streamer.pass(&rt.state);
    pass(&mut rt, Duration::ZERO);
    assert!(rt.find("solo-bar").is_some() && rt.find("draw").is_none());
}

#[test]
fn the_pointer_is_seen_where_it_is_rings_on_a_click_and_draws_what_goes_by_itself() {
    let (mut rt, streamer) = with_tool("draw-pointer");
    let seen = |rt: &Runtime<App>| {
        streamer.pass(&rt.state);
        let shown = streamer.canvas.look(Instant::now());
        let mut all = shown.pointers.into_iter();
        all.next()
            .map(|p| (p.name.to_string(), p.pointer.at.on([1.0, 1.0])))
    };
    let (x, y) = on_picture(&rt, (0.25, 0.5));
    rt.pointer_move(x, y);
    rt.step_headless(1.0 / 60.0);
    let (name, at) = seen(&rt).expect("a pointer");
    assert!(name == "You" && near(at, (0.25, 0.5)), "{name} {at:?}");
    // On the black over the picture it points at nothing, and draws nothing.
    let [left, top, w, _] = rect(&rt, "marks-over");
    rt.pointer_move(left + w / 2.0, top - 10.0);
    rt.step_headless(1.0 / 60.0);
    assert_eq!(seen(&rt), None);
    rt.pointer_down(left + w / 2.0, top - 10.0);
    rt.pointer_move(left + w / 2.0, top + 60.0);
    rt.pointer_up(left + w / 2.0, top + 60.0);
    settle(&mut rt);
    assert_eq!(mine(&rt), []);

    click_on(&mut rt, (0.5, 0.25));
    let marks = mine(&rt);
    assert!(
        matches!(&marks[..], [Kind::Ring { at, .. }] if near(at.on([1.0, 1.0]), (0.5, 0.25))),
        "{marks:?}"
    );
    stroke(&mut rt, &[(0.2, 0.2), (0.3, 0.2), (0.4, 0.3)]);
    let marks = mine(&rt);
    let Some(Kind::Line {
        points,
        fades: true,
        done: true,
        ..
    }) = marks.last()
    else {
        panic!("{marks:?}");
    };
    assert_eq!(points.len(), 3);
    assert!(
        near(points[0].on([1.0, 1.0]), (0.2, 0.2)),
        "from where it began"
    );
    // Neither can be taken back, as they go on their own.
    assert!(rt.state.drawing_on().unwrap().sheet().steps() == (false, false));
    streamer.pass(&rt.state);
    assert_eq!(
        streamer.canvas.look(Instant::now()).marks.len(),
        marks.len()
    );
}

#[test]
fn what_the_pen_draws_stays_until_it_is_rubbed_out_or_taken_back() {
    let (mut rt, streamer) = with_tool("draw-pen");
    let lines = |rt: &Runtime<App>| mine(rt).len();
    stroke(&mut rt, &[(0.2, 0.5), (0.4, 0.5), (0.6, 0.5)]);
    stroke(&mut rt, &[(0.2, 0.2), (0.4, 0.2)]);
    assert_eq!(lines(&rt), 2);
    let stays = |kind: &Kind| matches!(kind, Kind::Line { fades: false, .. });
    assert!(mine(&rt).iter().all(stays));
    // The eraser takes a whole line, however quickly it goes across.
    letter(&mut rt, "3");
    assert_eq!(rt.state.ui.drawing.tool, Tool::Eraser);
    stroke(&mut rt, &[(0.5, 0.4), (0.5, 0.6)]);
    assert_eq!(lines(&rt), 1);
    let command = |rt: &mut Runtime<App>, letter| key(rt, rune::Key::Command(letter), true);
    command(&mut rt, 'z');
    assert_eq!(lines(&rt), 2, "back");
    command(&mut rt, 'y');
    assert_eq!(lines(&rt), 1);
    click(&mut rt, "draw-undo");
    assert_eq!(lines(&rt), 2);
    click(&mut rt, "draw-clear");
    assert_eq!(lines(&rt), 0);
    streamer.pass(&rt.state);
    assert!(!streamer.canvas.has_marks());
    // With nothing left, there is nothing to press Clear for.
    click(&mut rt, "draw-clear");
    command(&mut rt, 'z');
    assert_eq!(lines(&rt), 2, "that did nothing that could be taken back");
}

#[test]
fn words_are_typed_where_you_click_and_can_be_changed_and_moved() {
    let (mut rt, streamer) = with_tool("draw-words");
    click_on(&mut rt, (0.3, 0.3));
    // The tools' keys are letters like any other here.
    typed(&mut rt, "d1 here");
    let said = words(&rt);
    assert!(said.len() == 1 && said[0].0 == "d1 here", "{said:?}");
    assert!(near(said[0].1, (0.3, 0.3)));
    assert_eq!(rt.state.ui.drawing.tool, Tool::Words);
    // Whoever shares sees them grow.
    streamer.pass(&rt.state);
    let shown = streamer.canvas.look(Instant::now());
    assert!(matches!(&shown.marks[0].kind, Kind::Words { text, .. } if text == "d1 here"));
    key(&mut rt, rune::Key::Enter, false);
    assert!(rt.state.ui.drawing.words.is_none());

    // A click on them goes on with them, and Escape leaves them as they were.
    click_on(&mut rt, (0.32, 0.3));
    typed(&mut rt, "!!");
    assert_eq!(words(&rt)[0].0, "d1 here!!");
    key(&mut rt, rune::Key::Escape, false);
    assert_eq!(words(&rt)[0].0, "d1 here");
    assert!(rt.state.ui.drawing.on.is_some(), "the tools are still out");

    // They move by the mouse, from wherever it takes them.
    stroke(&mut rt, &[(0.32, 0.3), (0.4, 0.4), (0.52, 0.6)]);
    let said = words(&rt);
    assert!(near(said[0].1, (0.5, 0.6)), "{said:?}");
    assert!(rt.state.ui.drawing.words.is_none(), "moved, not typed on");

    // A click elsewhere starts others and keeps these. Without a letter there are none.
    click_on(&mut rt, (0.2, 0.8));
    typed(&mut rt, "there");
    click_on(&mut rt, (0.7, 0.2));
    settle(&mut rt);
    assert!(rt.state.ui.drawing.words.is_some());
    let texts = |rt: &Runtime<App>| {
        words(rt)
            .into_iter()
            .map(|(text, _)| text)
            .collect::<Vec<_>>()
    };
    assert_eq!(texts(&rt), ["d1 here", "there"]);
    typed(&mut rt, "x");
    assert_eq!(texts(&rt).len(), 3);
    key(&mut rt, rune::Key::Backspace, false);
    assert_eq!(texts(&rt).len(), 2, "gone with their last letter");
    // Another tool ends the typing.
    click(&mut rt, "draw-pen");
    assert!(rt.state.ui.drawing.words.is_none());
    assert_eq!(texts(&rt), ["d1 here", "there"]);
}

#[test]
fn d_takes_the_tools_out_and_escape_puts_them_away_before_it_leaves_full_screen() {
    let (mut rt, _streamer) = watched(evening_fullscreen, 0);
    letter(&mut rt, "d");
    assert_eq!(rt.state.ui.drawing.on.as_deref(), Some("s1"));
    assert!(rt.find("draw-tools").is_some(), "and shows them");
    for (digit, tool) in
        ["2", "3", "4", "1"]
            .into_iter()
            .zip([Tool::Pen, Tool::Eraser, Tool::Words, Tool::Pointer])
    {
        letter(&mut rt, digit);
        assert_eq!(rt.state.ui.drawing.tool, tool);
    }
    click(&mut rt, "draw-colour");
    assert!(rt.find("draw-colours").is_some());
    key(&mut rt, rune::Key::Escape, false);
    assert!(!rt.state.ui.drawing.colours && rt.state.ui.drawing.on.is_some());
    key(&mut rt, rune::Key::Escape, false);
    assert!(rt.state.ui.drawing.on.is_none() && rt.state.ui.fullscreen.is_some());
    letter(&mut rt, "D");
    letter(&mut rt, "d");
    assert!(rt.state.ui.drawing.on.is_none());
    key(&mut rt, rune::Key::Escape, false);
    assert!(rt.state.ui.fullscreen.is_none());

    // In the window it only counts over the streams.
    let (mut rt, _streamer) = watched(watching_solo, 0);
    hover(&mut rt, "mute");
    letter(&mut rt, "d");
    assert!(rt.state.ui.drawing.on.is_none());
    hover(&mut rt, "stage");
    letter(&mut rt, "d");
    assert!(rt.state.ui.drawing.on.is_some());
}

#[test]
fn a_colour_is_kept_and_goes_for_what_you_draw_next() {
    let (mut rt, streamer) = with_tool("draw-pen");
    let root = temp_settings(&mut rt, "drawing-colour");
    stroke(&mut rt, &[(0.2, 0.5), (0.4, 0.5)]);
    click(&mut rt, "draw-colour");
    click(&mut rt, "draw-colour-3");
    assert!(rt.find("draw-colours").is_none(), "closed by the choice");
    stroke(&mut rt, &[(0.2, 0.7), (0.4, 0.7)]);
    streamer.pass(&rt.state);
    let shown = streamer.canvas.look(Instant::now());
    let colours: Vec<_> = shown.marks.iter().map(|mark| mark.colour).collect();
    assert_eq!(colours, [0, 3]);
    assert_eq!(saved(&root).colour, Some(3));
    // A click on the picture closes the colours as well.
    click(&mut rt, "draw-colour");
    click_on(&mut rt, (0.8, 0.2));
    assert!(rt.find("draw-colours").is_none());
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn the_bar_steps_aside_for_what_you_draw_and_can_be_dragged_away() {
    let (mut rt, _streamer) = with_tool("draw-pen");
    let [x, y, w, h] = rect(&rt, "solo-bar");
    let (left, middle) = (x + 60.0, y - 60.0);
    rt.pointer_move(left, middle);
    rt.step_headless(1.0 / 60.0);
    rt.pointer_down(left, middle);
    frames(&mut rt, 3);
    assert!(!rt.state.ui.drawing.aside);
    rt.pointer_move(left, y + h / 2.0);
    settle(&mut rt);
    assert!(rt.find("solo-bar").is_none(), "out of the way of the line");
    rt.pointer_move(left, middle);
    settle(&mut rt);
    assert!(rt.find("solo-bar").is_none(), "until the line is done");
    rt.pointer_up(left, middle);
    settle(&mut rt);
    assert!(rt.find("solo-bar").is_some());

    // Taken by a free place it goes along, and no further than the stream's box.
    let taken = (x + w * 0.62, y + h / 2.0);
    let go = |rt: &mut Runtime<App>, (from_x, from_y): (f32, f32), (to_x, to_y): (f32, f32)| {
        rt.pointer_move(from_x, from_y);
        rt.step_headless(1.0 / 60.0);
        rt.pointer_down(from_x, from_y);
        rt.pointer_move((from_x + to_x) / 2.0, (from_y + to_y) / 2.0);
        rt.step_headless(1.0 / 60.0);
        rt.pointer_move(to_x, to_y);
        rt.step_headless(1.0 / 60.0);
        rt.pointer_up(to_x, to_y);
        settle(rt);
    };
    go(&mut rt, taken, (taken.0 - 100.0, taken.1 - 200.0));
    let [now_x, now_y, ..] = rt.state.ui.drawing.bar;
    assert!((now_x - (x - 100.0)).abs() < 1.5, "{now_x} from {x}");
    assert!((now_y - (y - 200.0)).abs() < 1.5, "{now_y} from {y}");
    assert!(rt.state.ui.drawing.on.is_some() && mine(&rt).len() == 1);
    // Its buttons work there.
    let [eraser_x, eraser_y, ew, eh] = rect(&rt, "draw-eraser");
    let (eraser_x, eraser_y) = (eraser_x + ew / 2.0, eraser_y + eh / 2.0);
    click_at(&mut rt, eraser_x - 100.0, eraser_y - 200.0);
    assert_eq!(rt.state.ui.drawing.tool, Tool::Eraser);
    go(
        &mut rt,
        (taken.0 - 100.0, taken.1 - 200.0),
        (taken.0 - 3000.0, taken.1 - 3000.0),
    );
    let [stage_x, stage_y, ..] = rect(&rt, "stage");
    let [now_x, now_y, ..] = rt.state.ui.drawing.bar;
    assert!(now_x >= stage_x && now_y >= stage_y, "{now_x}, {now_y}");
    assert!(
        now_x < stage_x + 40.0 && now_y < stage_y + 40.0,
        "{now_x}, {now_y}"
    );
    // Without the tools it is where it always was, and with them where you left it.
    letter(&mut rt, "d");
    hover(&mut rt, "stage");
    click(&mut rt, "draw");
    assert!(rt.find("draw-tools").is_some());
    let [again_x, again_y, ..] = rt.state.ui.drawing.bar;
    assert!((again_x - now_x).abs() < 1.5 && (again_y - now_y).abs() < 1.5);
}

#[test]
fn turned_off_by_whoever_shares_the_tools_go_and_the_stream_says_so() {
    let (mut rt, streamer) = with_tool("draw-pen");
    stroke(&mut rt, &[(0.2, 0.5), (0.4, 0.5)]);
    streamer.pass(&rt.state);
    let mut lets = streamer.canvas.lets();
    lets.open = false;
    streamer.canvas.set(lets);
    streamer.pass(&rt.state);
    pass(&mut rt, Duration::ZERO);
    assert!(rt.state.ui.drawing.on.is_none());
    assert_eq!(mine(&rt), []);
    assert!(says(&rt, "Mara turned drawing off"));
    pass(&mut rt, Duration::from_secs(4));
    settle(&mut rt);
    assert!(!says(&rt, "turned drawing off"));
    lets.open = true;
    streamer.canvas.set(lets);
    streamer.pass(&rt.state);
    pass(&mut rt, Duration::ZERO);
    hover(&mut rt, "stage");
    assert!(rt.find("draw").is_some(), "back when it is back on");
    // Cleared while you type, the words are gone and the field with them.
    click(&mut rt, "draw");
    letter(&mut rt, "4");
    click_on(&mut rt, (0.3, 0.3));
    typed(&mut rt, "hello");
    streamer.pass(&rt.state);
    streamer.canvas.clear();
    streamer.pass(&rt.state);
    pass(&mut rt, Duration::ZERO);
    assert!(rt.state.ui.drawing.words.is_none() && words(&rt).is_empty());
    assert!(rt.state.ui.drawing.on.is_some(), "you can go on");
}

#[test]
fn a_stream_that_ends_or_gets_small_takes_the_tools_with_it() {
    let (mut rt, _streamer) = with_tool("draw-pen");
    let _commands = commands(&mut rt);
    deliver(&mut rt, Message::StopWatching(Some("s1".into())));
    pass(&mut rt, Duration::ZERO);
    assert!(rt.state.ui.drawing.on.is_none());
    assert!(!says(&rt, "turned drawing off"), "that isn't what happened");

    // In the grid each stream has its own pencil, and only the one you draw on changes.
    let (mut rt, _streamer) = watched(watching_grid_live, 0);
    hover(&mut rt, "tile-s2");
    assert!(rt.find("draw").is_none());
    hover(&mut rt, "tile-s1");
    click(&mut rt, "draw");
    letter(&mut rt, "2");
    stroke(&mut rt, &[(0.2, 0.5), (0.6, 0.5)]);
    assert_eq!(mine(&rt).len(), 1);
    assert!(rt.state.ui.tile_drag.is_none(), "not a drag of the stream");
    // Another one made large leaves it as one of the small ones, which nobody can draw on.
    deliver(&mut rt, Message::FocusStream("s2".into()));
    pass(&mut rt, Duration::ZERO);
    assert!(rt.state.ui.drawing.on.is_none());
    assert_eq!(mine(&rt).len(), 1, "what you drew stays");
}

#[test]
fn others_marks_are_there_where_the_picture_doesnt_have_them() {
    let mut rt = runtime(drawing_typing, SIZE);
    settle(&mut rt);
    assert!(says(&rt, "here?") && says(&rt, "Theo"));
    // Theirs are nobody else's to change.
    letter(&mut rt, "x");
    let field = rt
        .state
        .ui
        .drawing
        .words
        .as_ref()
        .and_then(|words| words.id);
    assert!(field.is_some());
    key(&mut rt, rune::Key::Enter, false);
    click_on(&mut rt, (0.41, 0.2));
    let words = rt.state.ui.drawing.words.as_ref().expect("new ones");
    assert!(words.id.is_none() && words.before.is_empty());
}

/// Puts a circle of Mara's on your first share.
fn drawn_on(rt: &mut Runtime<App>) -> Streamer {
    let canvas = first_share(&mut rt.state).canvas.clone().expect("a screen");
    let mut streamer = Streamer::of(canvas);
    streamer.also(&rt.state, "Mara", |sheet| circle(sheet, (0.5, 0.5), 0.1));
    rt.invalidate();
    settle(rt);
    streamer
}

#[test]
fn while_you_share_one_press_stops_viewers_from_drawing_and_clears_what_they_drew() {
    let mut rt = runtime(evening, (1180.0, 790.0));
    let root = temp_settings(&mut rt, "drawing-toggle");
    settle(&mut rt);
    let streamer = drawn_on(&mut rt);
    assert!(streamer.canvas.has_marks());
    let places = |rt: &Runtime<App>| {
        [
            "share-draw-toggle",
            "share-another",
            "stop-sharing",
            "live-bar",
        ]
        .map(|key| rect(rt, key))
    };
    let before = places(&rt);
    let [_, _, stop, bar] = before;
    assert!(stop[0] + stop[2] <= bar[0] + bar[2], "all of it fits");
    // Clearing them is in the share's menu, for when they may go on.
    click(&mut rt, "share-name");
    click(&mut rt, "clear-drawings");
    assert!(!streamer.canvas.has_marks() && streamer.canvas.lets().open);

    let streamer = drawn_on(&mut rt);
    click(&mut rt, "share-draw-toggle");
    assert!(!rt.state.drawing.open && !streamer.canvas.lets().open);
    assert!(!streamer.canvas.has_marks());
    assert_eq!(places(&rt), before);
    assert!(!saved(&root).open);
    // The shortcut does the same, and goes for a share that starts later as well.
    deliver(&mut rt, Message::Drawing(Msg::Toggle));
    assert!(streamer.canvas.lets().open && saved(&root).open);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn several_shares_have_one_pencil_and_a_camera_has_none() {
    let count = |rt: &Runtime<App>| {
        let all = rt.elements().into_iter();
        all.filter(|e| e.key.as_deref() == Some("share-draw-toggle") && !e.exiting)
            .count()
    };
    let mut rt = runtime(sharing_three, (1180.0, 790.0));
    settle(&mut rt);
    assert_eq!(count(&rt), 1);
    let mut rt = runtime(sharing_starting, (1180.0, 790.0));
    settle(&mut rt);
    assert_eq!(count(&rt), 0, "nobody watches yet");
    fn camera(s: &mut App) {
        connected(s);
        add_share(
            s,
            Status {
                live: true,
                ..camera_share(1)
            },
        );
    }
    let mut rt = runtime(camera, (1180.0, 790.0));
    settle(&mut rt);
    assert!(rt.find("stop-sharing").is_some());
    assert_eq!(count(&rt), 0);
}

#[test]
fn without_the_extra_none_of_it_shows() {
    let (mut rt, streamer) = with_tool("draw-pen");
    stroke(&mut rt, &[(0.2, 0.5), (0.4, 0.5)]);
    deliver(&mut rt, Message::Extra(Extra::Drawing, false));
    settle(&mut rt);
    assert!(rt.state.ui.drawing.on.is_none());
    streamer.pass(&rt.state);
    assert!(!streamer.canvas.has_marks(), "what you drew goes with it");
    hover(&mut rt, "stage");
    assert!(rt.find("solo-bar").is_some() && rt.find("draw").is_none());
    letter(&mut rt, "d");
    assert!(rt.state.ui.drawing.on.is_none());
    right_click(&mut rt, "stage");
    assert!(rt.find("stream-fullscreen").is_some() && rt.find("stream-draw").is_none());

    let mut rt = runtime(evening, (1180.0, 790.0));
    settle(&mut rt);
    let canvas = first_share(&mut rt.state).canvas.clone().unwrap();
    deliver(&mut rt, Message::Extra(Extra::Drawing, false));
    settle(&mut rt);
    assert!(rt.find("share-draw-toggle").is_none());
    assert!(!canvas.lets().offered);
    click(&mut rt, "share-name");
    assert!(rt.find("manage-share").is_some() && rt.find("clear-drawings").is_none());
    // Back on, it is all there again.
    deliver(&mut rt, Message::Extra(Extra::Drawing, true));
    settle(&mut rt);
    assert!(rt.find("share-draw-toggle").is_some() && canvas.lets().open);
}

#[test]
fn a_right_click_offers_the_tools_too() {
    let (mut rt, _streamer) = watched(watching_solo_hover, 0);
    right_click(&mut rt, "stage");
    click(&mut rt, "stream-draw");
    assert_eq!(rt.state.ui.drawing.on.as_deref(), Some("s1"));
    right_click(&mut rt, "stage");
    click(&mut rt, "stream-draw");
    assert!(rt.state.ui.drawing.on.is_none());
}

/// The marks go to the GPU by themselves, so a hand that moves costs the window no more than one
/// that moves over any other stream.
#[test]
fn drawing_builds_the_window_only_where_a_line_begins_and_ends() {
    let mut app = App::with_devices(crate::audio::Devices::default(), None);
    watching_solo_hover(&mut app);
    let mut rt = shown_by(counted_view, app, SIZE);
    rt.on_key = Some(crate::ui::keys::on_key);
    let _streamer = Streamer::new(&mut rt.state, 0, true);
    settle(&mut rt);
    hover(&mut rt, "stage");
    let built = |rt: &mut Runtime<App>, held: bool| {
        let (x, y) = on_picture(rt, (0.2, 0.5));
        rt.pointer_move(x, y);
        settle(rt);
        if held {
            rt.pointer_down(x, y);
            rt.pointer_move(x + 9.0, y);
            frames(rt, 2);
        }
        VIEWS.set(0);
        for n in 1..=200 {
            rt.pointer_move(x + 9.0 + n as f32 * 2.0, y + (n % 9) as f32);
            rt.step_headless(1.0 / 240.0);
        }
        let views = VIEWS.get();
        rt.pointer_up(x + 409.0, y);
        settle(rt);
        views
    };
    let any = built(&mut rt, false);
    assert!(any <= 4, "{any} over any stream");
    deliver(&mut rt, Message::Drawing(Msg::On(Some("s1".into()))));
    for (tool, held) in [
        (Tool::Pointer, false),
        (Tool::Pointer, true),
        (Tool::Pen, true),
        (Tool::Words, false),
        (Tool::Eraser, false),
        // Its first line gone, there is nothing to clear any more, which shows once.
        (Tool::Eraser, true),
    ] {
        deliver(&mut rt, Message::Drawing(Msg::Tool(tool)));
        let views = built(&mut rt, held);
        let most = any + usize::from(held && tool == Tool::Eraser);
        assert!(views <= most, "{views} for {tool:?}, held: {held}");
    }
}

#[test]
fn turning_the_sound_shows_it_over_the_tools_for_a_moment() {
    let (mut rt, _streamer) = with_tool("draw-pen");
    assert!(rt.find("draw-tools").is_some());
    let (x, y) = on_picture(&rt, (0.5, 0.5));
    rt.pointer_move(x, y);
    frames(&mut rt, 3);
    rt.wheel_event(rune::WheelEvent::new(0.0, -120.0).at(x, y));
    settle(&mut rt);
    assert_eq!(rt.state.server().streaming.volume("s1"), 95);
    assert!(rt.find("draw-tools").is_none());
    assert!(
        rt.find("stop-drawing").is_some(),
        "which still ends only the drawing"
    );
    streams::tick(&mut rt.state, Instant::now() + Duration::from_secs(2));
    rt.invalidate();
    settle(&mut rt);
    assert!(rt.find("draw-tools").is_some());
}
