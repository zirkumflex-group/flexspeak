//! Lists that open under a resting pointer.

use super::*;

fn peek_at(peek: &crate::ui::hover_list::HoverList, base: Instant, ms: u64) -> bool {
    peek.open(base + Duration::from_millis(ms))
}

#[test]
fn a_hover_list_opens_after_a_pause_and_forgives_a_slip() {
    let base = Instant::now();
    let at = |ms| base + Duration::from_millis(ms);
    let mut peek = crate::ui::hover_list::HoverList::default();
    assert!(!peek.open(base));
    peek.hover(at(0), |peek| peek.strip = true);
    assert!(
        !peek_at(&peek, base, 100),
        "crossing what opens it doesn't open it"
    );
    assert!(peek_at(&peek, base, 200));

    peek.hover(at(200), |peek| peek.card = true);
    peek.hover(at(210), |peek| peek.strip = false);
    assert!(
        peek_at(&peek, base, 2000),
        "resting on the open list keeps it"
    );

    peek.hover(at(2000), |peek| peek.card = false);
    assert!(peek_at(&peek, base, 2100), "a brief slip keeps it");
    peek.hover(at(2100), |peek| peek.card = true);
    assert!(peek_at(&peek, base, 2500), "coming back keeps it");
    peek.hover(at(2500), |peek| peek.card = false);
    assert!(!peek_at(&peek, base, 2900));

    peek.hover(at(3000), |peek| peek.strip = true);
    peek.hover(at(3050), |peek| peek.strip = false);
    assert!(
        !peek_at(&peek, base, 3400),
        "leaving before the pause cancels it"
    );

    // The chat's lists are picked from all the time, so they answer sooner.
    let mut quick = crate::ui::hover_list::HoverList::quick();
    quick.hover(at(0), |peek| peek.strip = true);
    assert!(!peek_at(&quick, base, 30), "flying across still opens none");
    assert!(peek_at(&quick, base, 60));
    quick.hover(at(100), |peek| peek.strip = false);
    assert!(peek_at(&quick, base, 250), "a slip is forgiven here too");
    assert!(!peek_at(&quick, base, 320));
}

#[test]
fn the_keyboard_holds_a_hover_list_open_until_pressed_again() {
    let now = Instant::now();
    let mut peek = crate::ui::hover_list::HoverList::default();
    peek.press();
    assert!(peek.open(now));
    assert!(peek.put_away() && !peek.put_away());
    assert!(!peek.open(now));
}
