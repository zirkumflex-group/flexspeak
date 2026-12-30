//! The stage: which stream stands where, moving between layouts, and full screen.

use super::*;

/// Rune paints a wake only when the poll asks for something. A decoder's new picture of
/// the same shape changes no view, so the poll has to ask for the frame that shows it.
#[test]
fn a_new_picture_on_screen_asks_for_the_next_frame() {
    let mut rt = runtime(watching, (1400.0, 900.0));
    rt.poll = Some(crate::ui::polling::poll);
    // Only the pictures wake the window here.
    rt.state.next_usage_tick = Instant::now() + Duration::from_secs(3600);
    settle(&mut rt);
    let away = |rt: &Runtime<App>| rt.wake_deadline().map(|at| at - rt.clock());
    assert!(
        away(&rt).is_some_and(|after| after > 60.0),
        "at rest nothing is due: {:?}",
        away(&rt)
    );
    let (slot, generation) = {
        let watch = &rt.state.server().streaming.watching[0];
        (watch.slot, watch.generation)
    };
    let surface = rt.state.server().streaming.surfaces.get(slot).clone();
    publish_demo(&surface, generation, slot);
    rt.step_headless(1.0 / 60.0);
    assert!(
        away(&rt).is_some_and(|after| after <= 0.0),
        "a new picture asks for the next frame: {:?}",
        away(&rt)
    );
    settle(&mut rt);
    assert!(
        away(&rt).is_some_and(|after| after > 60.0),
        "once it is shown, nothing more: {:?}",
        away(&rt)
    );
    // A picture nothing draws asks for no frame.
    surface.set_shown(false);
    publish_demo(&surface, generation, slot);
    rt.step_headless(1.0 / 60.0);
    assert!(
        away(&rt).is_some_and(|after| after > 60.0),
        "an unseen picture waits: {:?}",
        away(&rt)
    );
}

/// The sidebar is as wide whatever is in it, and still leaves a maximised 1440p window a
/// stage that a whole 16:9 picture spans, with only thin bars above and below.
#[test]
fn the_sidebar_keeps_one_width_and_a_lone_picture_spans_the_stage() {
    for scene in [
        evening_watching as fn(&mut App),
        evening_quiet,
        evening_log,
        evening_chat_open,
        evening_chat_log,
        evening_share_open,
    ] {
        let mut rt = runtime(scene, (2560.0, 1392.0));
        settle(&mut rt);
        assert_eq!(rect(&rt, "sidebar")[2], theme::size::SIDEBAR);
        let [_, _, wide, tall] = rect(&rt, "streams");
        assert_eq!(2560.0 - wide, theme::size::SIDEBAR + 1.0);
        assert_eq!(tall, 1392.0 - theme::size::HEADER);
        let bar = (tall - wide * 9.0 / 16.0) / 2.0;
        assert!((0.0..16.0).contains(&bar), "{bar}");
    }
}

/// The card opens with the pointer, not once it has rested.
#[test]
fn the_connection_card_opens_at_once() {
    let mut rt = runtime(evening_watching, (1280.0, 800.0));
    settle(&mut rt);
    assert!(rt.find("connection-card").is_none());
    let (x, y) = rt.find("connection").unwrap();
    rt.pointer_move(x, y);
    rt.step_headless(1.0 / 60.0);
    assert!(rt.find("connection-card").is_some(), "in the next frame");
    // Within a tenth of a second it as good as stands there.
    for _ in 0..6 {
        rt.step_headless(1.0 / 60.0);
    }
    let (_, opacity) = rt.presented("connection-card").unwrap();
    assert!(opacity > 0.85, "{opacity}");
    // Escape puts it away under the pointer too, until that comes back to it.
    key(&mut rt, rune::Key::Escape, false);
    assert!(rt.find("connection-card").is_none());
    assert_eq!(rt.state.tab, Tab::Home);
    rt.pointer_move(x + 1.0, y);
    settle(&mut rt);
    assert!(rt.find("connection-card").is_none());
    rt.pointer_move(x, y + 300.0);
    settle(&mut rt);
    rt.pointer_move(x, y);
    settle(&mut rt);
    assert!(rt.find("connection-card").is_some());
}

fn order(rt: &Runtime<App>) -> Vec<&str> {
    let watching = &rt.state.server().streaming.watching;
    watching.iter().map(|w| w.stream.id.as_str()).collect()
}

#[test]
fn five_streams_arrange_themselves_to_the_window() {
    let row_of = |rt: &Runtime<App>, id: &str| rt.find(&format!("tile-{id}")).unwrap().1;
    let mut wide = runtime(watching_five, (1700.0, 900.0));
    settle(&mut wide);
    assert_eq!(row_of(&wide, "s1"), row_of(&wide, "s2"), "two lead");
    assert_eq!(row_of(&wide, "s3"), row_of(&wide, "s5"), "three across");
    assert!(row_of(&wide, "s3") > row_of(&wide, "s1"), "under them");
    let mut normal = runtime(watching_five, (900.0, 790.0));
    settle(&mut normal);
    assert_eq!(row_of(&normal, "s1"), row_of(&normal, "s2"), "two across");
    assert!(row_of(&normal, "s3") > row_of(&normal, "s1"));
    assert!(normal.find("streams-scroll").is_none(), "all five fit");
    // Bars float over the pictures, so all five fit even the smallest window.
    let mut small = runtime(watching_five, crate::MIN_SIZE);
    settle(&mut small);
    assert!(
        small.find("streams-scroll").is_none(),
        "fits the smallest window"
    );
}

#[test]
fn watching_leads_over_sharing_when_one_friend_is_live() {
    let filled = |rt: &Runtime<App>, key: &str| {
        rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("no {key}"))
            .fill
    };
    let mut rt = runtime(streams_live_one, (1400.0, 900.0));
    settle(&mut rt);
    let watch = filled(&rt, "watch-s1");
    assert_ne!(watch, filled(&rt, "go-live-0"));
    let mut alone = runtime(share_quick, (1400.0, 900.0));
    settle(&mut alone);
    assert_eq!(watch, filled(&alone, "go-live-0"), "the pane's main button");
}

#[test]
fn three_streams_in_a_wide_pane_share_it_equally_with_no_bands() {
    let mut rt = runtime(multiview_three, (2000.0, 1100.0));
    settle(&mut rt);
    let [a, b, c] = ["s1", "s2", "s3"].map(|id| rect(&rt, &format!("tile-{id}")));
    for tile in [a, b, c] {
        assert!(
            (tile[2] / tile[3] - 16.0 / 9.0).abs() < 0.02,
            "each box hugs its 16:9 picture: {tile:?}"
        );
        assert!((tile[2] - a[2]).abs() < 1.0, "all one size");
    }
    assert_eq!(a[1], b[1], "two across");
    assert!(c[1] > a[1] + a[3], "the third under them");
    assert!(
        a[2] > 800.0,
        "much larger than a one-over-two lead row allows"
    );
}

#[test]
fn a_four_by_three_camera_keeps_its_shape_in_the_grid() {
    let mut rt = runtime(multiview_four, (2000.0, 1100.0));
    settle(&mut rt);
    let camera = rect(&rt, "tile-s4");
    assert!(
        (camera[2] / camera[3] - 4.0 / 3.0).abs() < 0.02,
        "{camera:?}"
    );
}

#[test]
fn pressing_a_streams_bar_between_its_buttons_acts_on_the_stream() {
    let mut rt = runtime(watching_grid_hover, (1400.0, 900.0));
    settle(&mut rt);
    let (x, y) = rt.find("tile-s2").unwrap();
    rt.pointer_move(x, y);
    settle(&mut rt);
    click(&mut rt, "stream-name");
    assert_eq!(
        rt.state.server().streaming.focused.as_deref(),
        Some("s2"),
        "a press on the name makes the stream large, as one on the picture does"
    );
    hover(&mut rt, "tile-s2");
    click(&mut rt, "more");
    click(&mut rt, "hide-others");
    assert!(
        rt.state.server().streaming.others_hidden,
        "the bar's own buttons still win"
    );
}

#[test]
fn f_takes_every_stream_full_screen_as_laid_out() {
    let mut rt = runtime(multiview_three_below, (1400.0, 900.0));
    settle(&mut rt);
    key(&mut rt, rune::Key::Text("f".into()), false);
    settle(&mut rt);
    assert!(rt.state.ui.fullscreen.is_some());
    assert!(
        !rt.state.server().streaming.others_hidden,
        "nothing tucked away"
    );
    assert!(
        rect(&rt, "tile-s1")[1] > rect(&rt, "tile-s2")[1],
        "the others stay below the large one"
    );
    key(&mut rt, rune::Key::Escape, false);
    settle(&mut rt);
    assert_eq!(rt.state.ui.fullscreen, None);
    assert_eq!(
        rt.state.server().streaming.focused.as_deref(),
        Some("s2"),
        "one Escape leaves full screen and nothing more"
    );
}

/// Watching a second stream keeps the first where it was: only the new one changes.
#[test]
fn a_second_stream_takes_the_place_of_its_offer() {
    let mut offered = runtime(watching, (1280.0, 800.0));
    settle(&mut offered);
    let mut watched = runtime(watching_second, (1280.0, 800.0));
    settle(&mut watched);
    assert_eq!(rect(&offered, "tile-s1"), rect(&watched, "tile-s1"));
    assert_eq!(rect(&offered, "tile-s2"), rect(&watched, "tile-s2"));
}

/// A grid too full to share the pane scrolls in pairs, both columns inside the pane.
#[test]
fn a_scrolling_grid_keeps_both_columns_in_the_pane() {
    let mut rt = runtime(watching_crowded, (900.0, 640.0));
    settle(&mut rt);
    assert!(rt.find("streams-scroll").is_some(), "too many to fit");
    let pane = rect(&rt, "tiles");
    let (left, right) = (rect(&rt, "tile-s1"), rect(&rt, "tile-s2"));
    assert!((left[0] - pane[0]).abs() < 1.0, "{left:?} in {pane:?}");
    let end = |r: [f32; 4]| r[0] + r[2];
    assert!(
        (end(right) - end(pane)).abs() < 1.0,
        "{right:?} in {pane:?}"
    );
    assert!((right[0] - end(left) - 10.0).abs() < 1.0, "one gap apart");
    assert!((left[1] - pane[1]).abs() < 1.0, "from the top");
}

#[test]
fn streams_glide_between_layouts_rather_than_blink() {
    let mut rt = runtime(watching_five, (1400.0, 900.0));
    settle(&mut rt);
    glides(&mut rt, "tile-s3", "tile-s3");
    assert_eq!(rt.state.server().streaming.focused.as_deref(), Some("s3"));
    glides(&mut rt, "layout-beside", "tile-s1");
    glides(&mut rt, "tile-s1", "tile-s3");
    glides(&mut rt, "layout-grid", "tile-s1");
    assert_eq!(rt.state.server().streaming.focused, None);
}

#[test]
fn clicking_a_small_stream_trades_places_and_the_grid_keeps_its_order() {
    let mut rt = runtime(watching_five, (1400.0, 900.0));
    settle(&mut rt);
    let grid = ["s1", "s2", "s3", "s4", "s5"];
    click(&mut rt, "tile-s1");
    let still = ["s2", "s4", "s5"].map(|id| rect(&rt, &format!("tile-{id}")));
    let slot = rect(&rt, "tile-s3");
    click(&mut rt, "tile-s3");
    assert_eq!(rt.state.server().streaming.focused.as_deref(), Some("s3"));
    assert_eq!(rect(&rt, "tile-s1"), slot, "the two trade places");
    assert_eq!(
        ["s2", "s4", "s5"].map(|id| rect(&rt, &format!("tile-{id}"))),
        still,
        "and nothing else moves"
    );
    key(&mut rt, rune::Key::Escape, false);
    settle(&mut rt);
    assert_eq!(
        rt.state.server().streaming.focused,
        None,
        "Escape: the grid"
    );
    assert_eq!(order(&rt), grid, "as it was");
    // Back to one large: the stream that last was.
    click(&mut rt, "layout-below");
    assert_eq!(rt.state.server().streaming.focused.as_deref(), Some("s3"));
}

fn double_click(rt: &mut Runtime<App>, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("no {key}"));
    rt.pointer_move(x, y);
    rt.step_headless(1.0 / 60.0);
    for _ in 0..2 {
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        // Long enough for another stream to slide under the pointer, in a few long frames:
        // the clicks count as a double-click by the real clock.
        for _ in 0..3 {
            rt.step_headless(1.0 / 18.0);
        }
    }
    settle(rt);
}

#[test]
fn a_double_click_takes_any_stream_full_screen_and_leaving_puts_the_layout_back() {
    for tile in ["s1", "s3", "s5"] {
        let mut rt = runtime(watching_five, (1400.0, 900.0));
        settle(&mut rt);
        double_click(&mut rt, &format!("tile-{tile}"));
        let streaming = &rt.state.server().streaming;
        assert!(rt.state.ui.fullscreen.is_some());
        assert_eq!(streaming.focused.as_deref(), Some(tile), "the one clicked");
        assert!(streaming.others_hidden, "on its own");
        key(&mut rt, rune::Key::Escape, false);
        settle(&mut rt);
        let streaming = &rt.state.server().streaming;
        assert!(rt.state.ui.fullscreen.is_none());
        assert_eq!(streaming.focused, None, "back in the grid it came from");
        assert!(!streaming.others_hidden);
        assert_eq!(order(&rt), ["s1", "s2", "s3", "s4", "s5"]);
    }
    // A small stream beside a large one: the large one is large again after.
    let mut rt = runtime(watching_five_below, (1400.0, 900.0));
    settle(&mut rt);
    double_click(&mut rt, "tile-s4");
    assert_eq!(rt.state.server().streaming.focused.as_deref(), Some("s4"));
    double_click(&mut rt, "tile-s4");
    assert!(rt.state.ui.fullscreen.is_none(), "a second one leaves");
    assert_eq!(rt.state.server().streaming.focused.as_deref(), Some("s2"));
}

#[test]
fn a_layout_picked_in_full_screen_stays_when_leaving_it() {
    let mut rt = runtime(watching_five_below, (1400.0, 900.0));
    settle(&mut rt);
    double_click(&mut rt, "tile-s2");
    assert!(rt.state.server().streaming.others_hidden);
    let (x, y) = rt.find("stage").unwrap();
    rt.pointer_move(x + 5.0, y);
    settle(&mut rt);
    // The handle over the picture's bar brings the others back, and the layouts with them.
    click(&mut rt, "fold-streams");
    click(&mut rt, "layout-grid");
    key(&mut rt, rune::Key::Escape, false);
    settle(&mut rt);
    let streaming = &rt.state.server().streaming;
    assert_eq!(streaming.focused, None);
    assert!(!streaming.others_hidden, "no stream left hidden behind");
}

#[test]
fn a_click_that_wobbles_still_counts() {
    let mut rt = runtime(watching_five, (1400.0, 900.0));
    settle(&mut rt);
    let (x, y) = rt.find("tile-s2").unwrap();
    rt.pointer_move(x, y);
    rt.step_headless(1.0 / 60.0);
    rt.pointer_down(x, y);
    rt.pointer_move(x + 5.0, y + 2.0);
    rt.step_headless(1.0 / 60.0);
    rt.pointer_up(x + 5.0, y + 2.0);
    settle(&mut rt);
    assert_eq!(rt.state.server().streaming.focused.as_deref(), Some("s2"));
}

#[test]
fn escape_brings_hidden_streams_back_before_the_grid() {
    let mut rt = runtime(multiview_three_below, (1400.0, 900.0));
    settle(&mut rt);
    hover(&mut rt, "tile-s2");
    click(&mut rt, "more");
    click(&mut rt, "hide-others");
    assert!(rt.find("tile-s1").is_none());
    key(&mut rt, rune::Key::Escape, false);
    settle(&mut rt);
    assert!(rt.find("tile-s1").is_some());
    assert_eq!(rt.state.server().streaming.focused.as_deref(), Some("s2"));
    key(&mut rt, rune::Key::Escape, false);
    settle(&mut rt);
    assert_eq!(rt.state.server().streaming.focused, None);
}

#[test]
fn one_stream_with_others_on_offer_has_the_layout_buttons() {
    let mut rt = runtime(watching, (1400.0, 900.0));
    settle(&mut rt);
    let (main, offer) = (rect(&rt, "tile-s1"), rect(&rt, "tile-s2"));
    assert!(offer[1] >= main[1] + main[3], "below: {main:?} {offer:?}");
    click(&mut rt, "layout-grid");
    assert_eq!(rect(&rt, "tile-s1"), main, "nothing to share a grid with");
    click(&mut rt, "layout-beside");
    let (main, offer) = (rect(&rt, "tile-s1"), rect(&rt, "tile-s2"));
    assert!(offer[0] >= main[0] + main[2], "beside: {main:?} {offer:?}");
}

#[test]
fn the_mouse_switches_layouts_focuses_and_rearranges_streams() {
    let mut rt = runtime(watching_five, (900.0, 790.0));
    settle(&mut rt);
    let (x, y) = rt.find("stage").unwrap();
    rt.pointer_move(x, y);
    settle(&mut rt);

    drag(&mut rt, "tile-s1", "tile-s2");
    assert_eq!(order(&rt), ["s2", "s1", "s3", "s4", "s5"]);

    click(&mut rt, "tile-s3");
    assert_eq!(rt.state.server().streaming.focused.as_deref(), Some("s3"));
    assert_eq!(
        rt.state.server().streaming.strip,
        crate::streaming::Strip::Below
    );

    click(&mut rt, "layout-beside");
    assert_eq!(
        rt.state.server().streaming.strip,
        crate::streaming::Strip::Beside
    );
    assert_eq!(rt.state.server().streaming.focused.as_deref(), Some("s3"));

    // A thumbnail dropped on the stage takes it and hands over its place in the strip.
    drag(&mut rt, "tile-s4", "tile-s3");
    assert_eq!(rt.state.server().streaming.focused.as_deref(), Some("s4"));
    assert_eq!(order(&rt), ["s2", "s1", "s4", "s3", "s5"]);

    // Double-clicking the stage takes it full screen with the others tucked away; leaving
    // brings them back, and the grid button returns to the grid.
    let (x, y) = rt.find("tile-s4").unwrap();
    rt.pointer_move(x, y);
    rt.step_headless(1.0 / 60.0);
    for _ in 0..2 {
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.step_headless(1.0 / 60.0);
    }
    settle(&mut rt);
    assert!(rt.state.ui.fullscreen.is_some());
    assert!(rt.state.server().streaming.others_hidden);
    assert_eq!(rt.state.server().streaming.focused.as_deref(), Some("s4"));
    click(&mut rt, "fullscreen");
    assert_eq!(rt.state.ui.fullscreen, None);
    assert!(!rt.state.server().streaming.others_hidden);
    // A stream's bar floats over it only while the pointer is over that stream.
    hover(&mut rt, "tile-s4");
    click(&mut rt, "more");
    click(&mut rt, "unfocus");
    assert_eq!(rt.state.server().streaming.focused, None);

    click(&mut rt, "layout-below");
    assert_eq!(
        rt.state.server().streaming.focused.as_deref(),
        Some("s4"),
        "the stream that last was large"
    );
    click(&mut rt, "layout-grid");
    assert_eq!(rt.state.server().streaming.focused, None);

    hover(&mut rt, "tile-s1");
    click(&mut rt, "more");
    click(&mut rt, "focus");
    assert!(rt.state.server().streaming.focused.is_some());
}
