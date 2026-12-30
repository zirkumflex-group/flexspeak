//! What viewers draw on a share comes and goes with them, and with the share.

use super::*;
use crate::streaming::draw::{Lets, Point, Sheet};

/// A viewer whose connection has this key writes something and points at it. Whose pointers
/// there are then.
fn draws(canvas: &Canvas, key: PeerKey) -> Vec<String> {
    let sheet = Sheet::default();
    sheet.set(true, None);
    sheet.begin(1);
    // They say that they draw, hear that they may, and do.
    for _ in 0..2 {
        let said = sheet.take(1);
        canvas.heard(key, &said.marks);
        canvas.heard(key, &said.pointer);
        for out in canvas.take().iter().filter(|out| out.key == key) {
            sheet.heard(1, &out.marks);
        }
        sheet.words(None, Point::new(0.5, 0.5), "here");
        sheet.point(Point::new(0.5, 0.5));
    }
    pointing(canvas)
}

fn pointing(canvas: &Canvas) -> Vec<String> {
    let pointers = canvas.look(Instant::now()).pointers;
    pointers.iter().map(|one| one.name.to_string()).collect()
}

#[test]
fn a_viewer_draws_under_their_name_from_when_they_are_let_in_until_they_leave() {
    let (mut publisher, mut commands, _output) = fixture();
    let canvas = share(&publisher).canvas().unwrap().clone();
    canvas.set(Lets {
        offered: true,
        open: true,
    });
    let named = |name: &str| HashMap::from([(2, name.to_owned())]);
    let first = admitted(&mut publisher, &mut commands);
    assert_eq!(draws(&canvas, first), ["Viewer"]);
    assert!(canvas.has_marks());
    publisher.sync(ClientId(1), named("Mara"));
    assert_eq!(pointing(&canvas), ["Mara"]);
    // Out of the channel, they take their marks along.
    publisher.sync(ClientId(1), HashMap::new());
    assert!(!canvas.has_marks() && pointing(&canvas).is_empty());

    // Back again, only their new connection counts.
    publisher.sync(ClientId(1), named("Mara"));
    while commands.try_recv().is_ok() {}
    let second = admitted(&mut publisher, &mut commands);
    assert!(draws(&canvas, first).is_empty() && !canvas.has_marks());
    assert_eq!(draws(&canvas, second), ["Mara"]);
    // The window still has the marks' place when the share ends, and nothing is left on it.
    publisher.stop(None, "Stopped");
    assert_eq!(canvas.lets(), Lets::default());
    assert!(!canvas.has_marks() && draws(&canvas, second).is_empty());
}
