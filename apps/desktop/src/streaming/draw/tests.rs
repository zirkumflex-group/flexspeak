use std::time::Instant;

use super::board::{ME, Next};
use super::sheet::Outgoing;
use super::wire::{MAX_PACKET, MAX_POINTS, Said, news, packets, said};
use super::*;
use crate::streaming::publish_media::PeerKey;

fn at(x: u16, y: u16) -> Point {
    Point { x, y }
}

fn line(id: u16, begins: bool, points: &[Point]) -> Act {
    Act::Line {
        id,
        begins,
        fades: false,
        points: points.to_vec(),
    }
}

fn words(id: u16, text: &str) -> Act {
    Act::Words {
        id,
        at: at(9, 9),
        text: text.into(),
    }
}

fn key(client: u16) -> PeerKey {
    PeerKey { client, serial: 1 }
}

const LETS: Lets = Lets {
    offered: true,
    open: true,
};

/// A viewer's sheet as it is once they were told that they may draw.
fn sheet(terms: Terms) -> Sheet {
    let sheet = Sheet::default();
    sheet.set(true, None);
    sheet.begin(7);
    let mut packet = Vec::new();
    News::Terms(terms).write(&mut packet);
    assert!(sheet.heard(7, &packet).told);
    let _ = sheet.take(7);
    sheet
}

const OPEN: Terms = Terms {
    open: true,
    in_picture: true,
    colour: 2,
};

/// What a sheet has to say, as the other end reads it.
fn acts(out: &Outgoing) -> Vec<Act> {
    said(&out.marks)
        .chain(said(&out.pointer))
        .filter_map(|said| match said {
            Said::Act(act) => Some(act),
            Said::Hello { .. } => None,
        })
        .collect()
}

#[test]
fn everything_said_is_heard_as_it_was() {
    let all = [
        Act::Colour(3),
        Act::Point {
            count: 65_535,
            at: at(1, 65_535),
        },
        Act::Away { count: 4 },
        Act::Ring { at: at(5, 6) },
        Act::Line {
            id: 7,
            begins: true,
            fades: true,
            points: vec![at(1, 2), at(3, 4)],
        },
        line(7, false, &[at(5, 6)]),
        Act::Done { id: 7 },
        words(8, "hier links 👈 rein"),
        Act::Remove { ids: vec![7, 8] },
        Act::Clear,
    ];
    let mut packet = Vec::new();
    wire::hello(&mut packet, true);
    for act in &all {
        act.write(&mut packet);
    }
    let heard: Vec<_> = said(&packet).collect();
    assert_eq!(heard[0], Said::Hello { draws: true });
    assert_eq!(heard[1..], all.clone().map(Said::Act));

    let mut packet = Vec::new();
    let mut all: Vec<_> = all
        .into_iter()
        .map(|act| News::Theirs { who: 3, act })
        .collect();
    all.push(News::Person {
        who: 3,
        name: "Peter".into(),
    });
    all.push(News::Terms(OPEN));
    all.push(News::Cleared);
    for news in &all {
        news.write(&mut packet);
    }
    assert_eq!(news(&packet).collect::<Vec<_>>(), all);
}

#[test]
fn a_long_line_travels_in_pieces_and_a_packet_never_splits_a_message() {
    let points: Vec<_> = (0..5000).map(|n| at(n, n)).collect();
    let mut bytes = Vec::new();
    line(1, true, &points).write(&mut bytes);
    let mut heard = Vec::new();
    let mut count = 0;
    for packet in packets(&bytes) {
        assert!(packet.len() <= MAX_PACKET);
        count += 1;
        for said in said(packet) {
            let Said::Act(Act::Line { begins, points, .. }) = said else {
                panic!("only a line was said");
            };
            assert_eq!(begins, heard.is_empty(), "it begins once");
            assert!(points.len() <= MAX_POINTS);
            heard.extend(points);
        }
    }
    assert_eq!(heard, points);
    assert_eq!(count, 2);
    assert_eq!(packets(&[]).count(), 0);
}

#[test]
fn nonsense_and_a_later_version_are_read_past() {
    let mut packet = Vec::new();
    // A kind this version doesn't know, then one it does.
    packet.extend([200, 3, 0, 1, 2, 3]);
    Act::Clear.write(&mut packet);
    assert_eq!(
        said(&packet).collect::<Vec<_>>(),
        [Said::Act(Act::Clear)],
        "what isn't known is skipped by its length"
    );
    // Cut off anywhere, it says less and nothing wrong.
    let mut whole = Vec::new();
    line(1, true, &[at(1, 1), at(2, 2)]).write(&mut whole);
    for cut in 0..whole.len() {
        assert_eq!(said(&whole[..cut]).count(), 0, "cut at {cut}");
    }
    // Half a place at the end of a line, a line without any, and words that are none.
    assert_eq!(
        said(&[5, 9, 0, 1, 0, 1, 1, 0, 2, 0, 3, 0]).collect::<Vec<_>>(),
        [Said::Act(line(1, true, &[at(1, 2)]))]
    );
    assert_eq!(said(&[5, 3, 0, 1, 0, 1]).count(), 0);
    assert_eq!(said(&[7, 8, 0, 1, 0, 1, 0, 1, 0, 0xff, 0xfe]).count(), 0);
    assert_eq!(said(&vec![9; MAX_PACKET + 1]).count(), 0);
    let mut seed = 1u32;
    for _ in 0..2000 {
        let noise: Vec<u8> = (0..64)
            .map(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (seed >> 24) as u8 % 40
            })
            .collect();
        let _ = said(&noise).count();
        let _ = news(&noise).count();
    }
}

#[test]
fn words_stay_one_short_line() {
    let said_as = |text: &str| {
        let mut packet = Vec::new();
        words(1, text).write(&mut packet);
        match said(&packet).next() {
            Some(Said::Act(Act::Words { text, .. })) => text,
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(said_as("up\nand\tdown\u{202e}!"), "upanddown!");
    assert_eq!(said_as(&"ö".repeat(500)).chars().count(), MAX_WORDS);
    assert_eq!(wire::name("  Peter\u{0} "), "Peter");
}

#[test]
fn marks_that_go_by_themselves_do_and_the_others_stay() {
    let start = Instant::now();
    let mut board = Board::default();
    assert!(board.join(1, "Peter", 0));
    assert_eq!(board.next(start), Next::Never);
    board.act(1, &Act::Ring { at: at(1, 1) }, start);
    board.act(1, &line(1, true, &[at(1, 1), at(2, 2)]), start);
    let fading = Act::Line {
        id: 2,
        begins: true,
        fades: true,
        points: vec![at(3, 3)],
    };
    board.act(1, &fading, start);
    assert_eq!(board.next(start), Next::Now, "a ring moves from the start");
    let marks = |board: &Board| board.person(1).unwrap().marks.len();
    assert_eq!(marks(&board), 3);

    let later = start + time::RING;
    assert!(board.tidy(later));
    assert_eq!(marks(&board), 2, "the ring is gone");
    // Its button is still held, so the line waits.
    let Next::At(goes) = board.next(later) else {
        panic!("the pointer goes next");
    };
    assert_eq!(goes, start + time::POINTER);
    board.act(1, &Act::Done { id: 2 }, later);
    let after = later + time::LINE;
    board.tidy(after);
    assert_eq!(marks(&board), 2);
    assert_eq!(board.next(after), Next::Now);
    let half = after + time::FADE / 2;
    let left = board.person(1).unwrap().marks[1].left(half);
    assert!((0.4..0.6).contains(&left), "{left}");
    assert!(board.tidy(after + time::FADE));
    assert_eq!(marks(&board), 1, "the pen's line stays");
    assert!(board.person(1).unwrap().pointer.is_none());
    assert_eq!(board.next(after + time::FADE), Next::Never);
}

#[test]
fn a_pointer_never_goes_back_to_where_it_was() {
    let now = Instant::now();
    let mut board = Board::default();
    board.join(1, "Peter", 0);
    let mut point = |count, x| {
        board.act(
            1,
            &Act::Point {
                count,
                at: at(x, 0),
            },
            now,
        )
    };
    assert!(point(65_534, 1));
    assert!(point(1, 3), "counts start anew");
    assert!(!point(65_535, 2), "overtaken on the way");
    assert!(!point(1, 9), "the same once more");
    let place = |board: &Board| board.person(1).unwrap().pointer.map(|p| p.at.x);
    assert_eq!(place(&board), Some(3));
    board.act(1, &Act::Away { count: 5 }, now);
    assert_eq!(place(&board), None);
    let mut point = |count, x| {
        board.act(
            1,
            &Act::Point {
                count,
                at: at(x, 0),
            },
            now,
        )
    };
    assert!(!point(4, 4), "it left after that");
    assert!(point(6, 6));
}

#[test]
fn nobody_can_fill_a_picture_without_end() {
    let now = Instant::now();
    let mut board = Board::default();
    board.join(1, "Peter", 0);
    for id in 1..=500 {
        board.act(1, &words(id, "hello"), now);
    }
    let marks = &board.person(1).unwrap().marks;
    assert_eq!(marks.len(), 200);
    assert_eq!(marks[0].id, 301, "the oldest make way");
    board.act(1, &Act::Clear, now);
    let many: Vec<_> = (0..250).map(|n| at(n, n)).collect();
    for id in 1..=12 {
        board.act(1, &line(id, true, &many), now);
        for _ in 0..20 {
            board.act(1, &line(id, false, &many), now);
        }
    }
    let marks = &board.person(1).unwrap().marks;
    let places = |mark: &std::sync::Arc<Mark>| match &mark.kind {
        Kind::Line { points, .. } => points.len(),
        _ => 0,
    };
    assert!(marks.iter().all(|mark| places(mark) <= board::MAX_LINE));
    assert!(marks.iter().map(places).sum::<usize>() <= 20_000);
    // People have a number each, and only so many fit.
    for who in 2..40 {
        board.join(who, "x", 0);
    }
    assert_eq!(board.people().len(), 16);
    assert!(!board.act(39, &Act::Clear, now), "not on the board");
}

#[test]
fn whoever_comes_later_gets_the_same_marks() {
    let now = Instant::now();
    let mut board = Board::default();
    board.join(1, "Peter", 4);
    for act in [
        line(1, true, &[at(1, 1), at(2, 2)]),
        Act::Done { id: 1 },
        Act::Colour(6),
        words(2, "here"),
        Act::Ring { at: at(1, 1) },
        line(3, true, &[at(1, 1)]),
        Act::Colour(1),
    ] {
        assert!(board.act(1, &act, now), "{act:?}");
    }
    let mut other = Board::default();
    other.join(1, "Peter", 0);
    for act in board.person(1).unwrap().acts() {
        other.act(1, &act, now);
    }
    let (person, copy) = (board.person(1).unwrap(), other.person(1).unwrap());
    let still = |mark: &&std::sync::Arc<Mark>| !matches!(mark.kind, Kind::Ring { .. });
    let marks: Vec<_> = person.marks.iter().filter(still).collect();
    assert_eq!(marks, copy.marks.iter().collect::<Vec<_>>());
    assert_eq!(copy.colour, 1);
}

#[test]
fn a_line_goes_out_in_one_piece_however_often_the_mouse_moved() {
    let sheet = sheet(OPEN);
    let size = [1920.0, 1080.0];
    sheet.point(at(5, 5));
    sheet.begin_line(at(0, 0), false);
    for n in 1..100u16 {
        sheet.line_to(at(n * 100, 0), size);
    }
    // Less than a pixel and a half on is no new place.
    sheet.line_to(at(9910, 0), size);
    sheet.end_line();
    let out = sheet.take(7);
    let all = acts(&out);
    assert_eq!(all.len(), 2, "{all:?}");
    let Act::Line {
        id,
        begins: true,
        fades: false,
        points,
    } = &all[0]
    else {
        panic!("{all:?}");
    };
    assert_eq!(points.len(), 100, "3 pixels a step, and not the last");
    assert_eq!(all[1], Act::Done { id: *id });
    assert!(out.pointer.is_empty(), "the line says where the pointer is");
    assert_eq!(sheet.take(7), Outgoing::default());
    // The next piece goes on where it was.
    sheet.begin_line(at(0, 0), false);
    let _ = sheet.take(7);
    sheet.line_to(at(1000, 0), size);
    let all = acts(&sheet.take(7));
    assert_eq!(all, [line(id + 1, false, &[at(1000, 0)])]);
}

#[test]
fn only_the_newest_place_of_a_pointer_goes_out() {
    let sheet = sheet(OPEN);
    for n in 0..50 {
        sheet.point(at(n, n));
    }
    let count = 1;
    let newest = Act::Point {
        count,
        at: at(49, 49),
    };
    assert_eq!(acts(&sheet.take(7)), [newest]);
    sheet.point(at(1, 1));
    sheet.away();
    assert_eq!(acts(&sheet.take(7)), [Act::Away { count }]);
}

#[test]
fn what_you_did_can_be_taken_back_and_done_again() {
    let sheet = sheet(OPEN);
    let size = [1000.0, 1000.0];
    let mine = |sheet: &Sheet| {
        sheet.look(Instant::now(), |board| {
            let marks = &board.person(ME).unwrap().marks;
            marks
                .iter()
                .map(|mark| (mark.id, mark.colour))
                .collect::<Vec<_>>()
        })
    };
    assert_eq!(sheet.steps(), (false, false));
    sheet.begin_line(at(0, 0), false);
    sheet.line_to(at(30_000, 0), size);
    sheet.end_line();
    sheet.set(true, Some(5));
    let words = sheet.words(None, at(0, 40_000), "here");
    assert_eq!(mine(&sheet), [(1, 2), (words, 5)]);
    // Typing on is no step of its own.
    assert_eq!(sheet.words(Some(words), at(0, 40_000), "here!"), words);

    let plate = |at: Point, _: &str| {
        let [x, y] = at.on(size);
        [x, y - 10.0, x + 100.0, y + 10.0]
    };
    assert!(!sheet.erase(at(30_000, 20_000), 5.0, size, plate));
    assert!(sheet.erase(at(15_000, 100), 5.0, size, plate), "the line");
    assert!(
        sheet.erase(at(5_000, 40_000), 5.0, size, plate),
        "the words"
    );
    assert_eq!(mine(&sheet), []);
    assert!(sheet.undo() && sheet.undo());
    assert_eq!(
        mine(&sheet),
        [(words, 5), (1, 2)],
        "in the colours they had"
    );
    assert!(sheet.redo());
    assert_eq!(mine(&sheet), [(words, 5)], "the line is erased again");
    assert!(sheet.undo());
    assert!(sheet.clear());
    assert_eq!(mine(&sheet), []);
    assert!(!sheet.clear(), "nothing left");
    assert!(sheet.undo(), "even clearing");
    assert_eq!(mine(&sheet), [(words, 5), (1, 2)]);
    assert_eq!(sheet.steps(), (true, true));

    // The other end ends up with the same.
    let now = Instant::now();
    let mut board = Board::default();
    board.join(1, "me", 2);
    for act in acts(&sheet.take(7)) {
        board.act(1, &act, now);
    }
    let there = &board.person(1).unwrap().marks;
    let marks: Vec<_> = there.iter().map(|mark| (mark.id, mark.colour)).collect();
    assert_eq!(marks, [(words, 5), (1, 2)]);
    assert!(matches!(&there[0].kind, Kind::Words { text, .. } if text == "here!"));
    assert!(matches!(there[1].kind, Kind::Line { done: true, .. }));
}

#[test]
fn a_line_drawn_with_the_pointer_is_no_step_and_no_mark_of_yours() {
    let sheet = sheet(OPEN);
    sheet.begin_line(at(0, 0), true);
    sheet.line_to(at(30_000, 0), [1000.0, 1000.0]);
    sheet.end_line();
    sheet.ring(at(1, 1));
    assert_eq!(sheet.steps(), (false, false));
    let everywhere = |_: Point, _: &str| [0.0, 0.0, 1000.0, 1000.0];
    assert!(!sheet.erase(at(1, 1), 500.0, [1000.0, 1000.0], everywhere));
    // A press that was none leaves nothing behind.
    sheet.begin_line(at(0, 0), false);
    sheet.drop_line();
    assert_eq!(sheet.steps(), (false, false));
}

#[test]
fn nothing_is_drawn_where_it_isnt_allowed() {
    let closed = Terms {
        open: false,
        ..OPEN
    };
    let sheet = sheet(closed);
    sheet.begin_line(at(0, 0), false);
    sheet.ring(at(0, 0));
    sheet.point(at(0, 0));
    sheet.words(None, at(0, 0), "hello");
    assert_eq!(sheet.take(7), Outgoing::default());
    assert_eq!(sheet.terms(), Some(closed));
    // An earlier watch's thread neither gets nor gives anything here.
    let mut packet = Vec::new();
    News::Terms(OPEN).write(&mut packet);
    assert!(!sheet.heard(6, &packet).told);
    assert!(sheet.heard(7, &packet).told);
    sheet.begin_line(at(0, 0), false);
    assert_eq!(sheet.take(6), Outgoing::default());
    assert!(!sheet.take(7).marks.is_empty());
    // Switched off in the settings, it is as if there were no way to draw.
    sheet.set(false, None);
    assert_eq!(sheet.terms(), None);
    assert!(!sheet.has_mine());
    sheet.end(7);
    assert_eq!(sheet.terms(), None);
}

/// Hands everything both ends have to say over, until neither has more.
fn exchange(canvas: &Canvas, sheets: &[(PeerKey, &Sheet)]) {
    for _ in 0..6 {
        for (key, sheet) in sheets {
            let out = sheet.take(7);
            for packet in packets(&out.marks).chain(packets(&out.pointer)) {
                canvas.heard(*key, packet);
            }
        }
        for out in canvas.take() {
            let Some((_, sheet)) = sheets.iter().find(|(key, _)| *key == out.key) else {
                continue;
            };
            for packet in packets(&out.marks).chain(packets(&out.pointer)) {
                sheet.heard(7, packet);
            }
        }
    }
}

fn watching() -> Sheet {
    let sheet = Sheet::default();
    sheet.set(true, None);
    sheet.begin(7);
    sheet
}

/// Who is on a sheet, each with how many marks.
fn there(sheet: &Sheet) -> Vec<(String, usize)> {
    sheet.look(Instant::now(), |board| {
        let people = board.people().iter().filter(|person| person.who != ME);
        people
            .map(|person| (person.name.to_string(), person.marks.len()))
            .collect()
    })
}

#[test]
fn viewers_of_a_window_see_each_others_marks_and_of_a_screen_they_are_in_the_picture() {
    for in_picture in [false, true] {
        let canvas = Canvas::new(LETS, in_picture);
        canvas.expect(key(1), "Anna");
        canvas.expect(key(2), "Peter");
        let (anna, peter) = (watching(), watching());
        exchange(&canvas, &[(key(1), &anna)]);
        let terms = anna.terms().unwrap();
        assert_eq!((terms.open, terms.in_picture), (true, in_picture));
        anna.begin_line(at(0, 0), false);
        anna.end_line();
        exchange(&canvas, &[(key(1), &anna)]);
        assert!(canvas.has_marks());
        // Peter comes later, in another colour, and sees what is there.
        exchange(&canvas, &[(key(1), &anna), (key(2), &peter)]);
        assert_ne!(anna.colour(), peter.colour());
        let marks = |n| {
            if in_picture {
                vec![]
            } else {
                vec![("Anna".to_owned(), n)]
            }
        };
        assert_eq!(there(&peter), marks(1));
        if !in_picture {
            let theirs = |sheet: &Sheet| {
                sheet.look(Instant::now(), |board| {
                    let mut people = board.people().iter();
                    people
                        .find(|person| person.who != ME)
                        .map(|person| person.colour)
                })
            };
            assert_eq!(theirs(&peter), Some(anna.colour()));
            assert_eq!(
                theirs(&anna),
                Some(peter.colour()),
                "before he does anything"
            );
        }
        peter.point(at(5, 5));
        anna.words(None, at(1, 1), "here");
        exchange(&canvas, &[(key(1), &anna), (key(2), &peter)]);
        assert_eq!(there(&peter), marks(2));
        let shown = canvas.look(Instant::now());
        assert_eq!(shown.marks.len(), 2);
        assert_eq!(shown.pointers.len(), 2, "{:?}", shown.pointers);
        if !in_picture {
            let pointer = |sheet: &Sheet| {
                sheet.look(Instant::now(), |board| board.people()[1].pointer.is_some())
            };
            assert!(pointer(&anna), "Peter's pointer");
        }
        // Another name, then gone, marks and all.
        canvas.rename(key(1), "Anna B");
        exchange(&canvas, &[(key(2), &peter)]);
        if !in_picture {
            assert_eq!(there(&peter)[0].0, "Anna B");
        }
        canvas.leave(key(1));
        exchange(&canvas, &[(key(2), &peter)]);
        assert_eq!(there(&peter), []);
        assert!(!canvas.has_marks());
    }
}

#[test]
fn whoever_shares_says_who_may_draw() {
    let canvas = Canvas::new(LETS, false);
    canvas.expect(key(1), "Anna");
    canvas.expect(key(2), "Blocked");
    canvas.bar(key(2).client, true);
    let (anna, blocked) = (watching(), watching());
    let all = [(key(1), &anna), (key(2), &blocked)];
    exchange(&canvas, &all);
    assert!(anna.terms().unwrap().open);
    assert!(!blocked.terms().unwrap().open);
    // Not even if their app draws all the same.
    let mut packet = Vec::new();
    line(1, true, &[at(1, 1)]).write(&mut packet);
    canvas.heard(key(2), &packet);
    canvas.heard(key(9), &packet);
    assert!(!canvas.has_marks());

    let draw = |sheet: &Sheet| {
        sheet.begin_line(at(0, 0), false);
        sheet.end_line();
    };
    draw(&anna);
    exchange(&canvas, &all);
    assert!(canvas.has_marks());
    canvas.clear();
    exchange(&canvas, &all);
    assert!(!canvas.has_marks());
    assert!(!anna.has_mine(), "gone on their side too");
    assert!(anna.terms().unwrap().open, "and they can go on");

    draw(&anna);
    exchange(&canvas, &all);
    let closed = Lets {
        open: false,
        ..LETS
    };
    canvas.set(closed);
    exchange(&canvas, &all);
    assert!(!anna.terms().unwrap().open);
    assert!(!anna.has_mine() && !canvas.has_marks());
    draw(&anna);
    exchange(&canvas, &all);
    assert!(!canvas.has_marks());
    canvas.set(LETS);
    exchange(&canvas, &all);
    assert!(anna.terms().unwrap().open);
    // Let in again, and shut out in the middle of it.
    canvas.bar(key(2).client, false);
    exchange(&canvas, &all);
    draw(&blocked);
    exchange(&canvas, &all);
    assert_eq!(there(&anna), [("Blocked".to_owned(), 1)]);
    blocked.set(true, Some(6));
    canvas.bar(key(2).client, true);
    exchange(&canvas, &all);
    assert_eq!(there(&anna), []);
    assert!(!blocked.terms().unwrap().open);
    // The colour they picked still goes when they are back.
    canvas.bar(key(2).client, false);
    exchange(&canvas, &all);
    draw(&blocked);
    exchange(&canvas, &all);
    assert_eq!(canvas.look(Instant::now()).marks[0].colour, 6);
}

#[test]
fn what_was_on_its_way_when_the_marks_were_taken_away_goes_too() {
    let clear: fn(&Canvas) = Canvas::clear;
    let off_and_on: fn(&Canvas) = |canvas| {
        canvas.set(Lets::default());
        canvas.set(LETS);
    };
    for (take_away, colour) in [(clear, 5), (off_and_on, 6)] {
        let canvas = Canvas::new(LETS, false);
        canvas.expect(key(1), "Anna");
        canvas.expect(key(2), "Peter");
        let (anna, peter) = (watching(), watching());
        let all = [(key(1), &anna), (key(2), &peter)];
        exchange(&canvas, &all);
        // Neither end has heard yet what the other did.
        anna.begin_line(at(0, 0), false);
        anna.words(None, at(9, 9), "here");
        take_away(&canvas);
        exchange(&canvas, &all);
        assert!(!anna.has_mine());
        assert!(!canvas.has_marks(), "she couldn't rub it out");
        assert_eq!(there(&peter), [("Anna".to_owned(), 0)]);
        // The other way around, what she did hasn't left yet.
        anna.set(true, Some(colour));
        take_away(&canvas);
        for out in canvas.take().iter().filter(|out| out.key == key(1)) {
            anna.heard(7, &out.marks);
        }
        anna.words(None, at(9, 9), "here");
        exchange(&canvas, &all);
        let marks = canvas.look(Instant::now()).marks;
        assert_eq!((marks.len(), marks[0].colour), (1, colour));
    }
}

#[test]
fn a_viewer_who_sends_too_much_is_not_listened_to_for_a_while() {
    let canvas = Canvas::new(LETS, true);
    canvas.expect(key(1), "Anna");
    let mut packet = Vec::new();
    wire::hello(&mut packet, true);
    canvas.heard(key(1), &packet);
    let mut heard = 0;
    for id in 1..=5000u16 {
        let mut packet = Vec::new();
        Act::Clear.write(&mut packet);
        words(id, "spam").write(&mut packet);
        canvas.heard(key(1), &packet);
        heard += u32::from(canvas.look(Instant::now()).marks[0].id == id);
    }
    // What a pause allows at once, and what has come back since.
    assert!((800..1500).contains(&heard), "{heard}");
}

#[test]
fn marks_are_shown_as_soon_as_they_change_and_not_otherwise() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    let canvas = Canvas::new(LETS, true);
    let shown = Arc::new(AtomicUsize::new(0));
    let counted = shown.clone();
    canvas.shown_by(move || {
        counted.fetch_add(1, Ordering::Relaxed);
    });
    canvas.expect(key(1), "Anna");
    let heard = |act: Option<Act>| {
        let mut packet = Vec::new();
        match act {
            Some(act) => act.write(&mut packet),
            None => wire::hello(&mut packet, true),
        }
        canvas.heard(key(1), &packet);
        shown.swap(0, Ordering::Relaxed)
    };
    assert_eq!(heard(None), 0);
    assert_eq!(heard(Some(Act::Colour(3))), 0);
    assert_eq!(heard(Some(Act::Ring { at: at(1, 1) })), 1);
    assert_eq!(heard(Some(Act::Remove { ids: vec![4] })), 0);
}

/// How many pixels of an area a painter covered, and in which colour its middle is.
fn painted(dabs: &[Dab]) -> (f32, u32) {
    let mut pixels = vec![0; 64 * 64];
    let mut area = raster::Area {
        pixels: &mut pixels,
        width: 64,
        origin: [100, 200],
    };
    let whole = area.rect();
    for dab in dabs {
        area.dab(dab, whole);
    }
    let covered: u32 = pixels.iter().map(|pixel| pixel >> 24).sum();
    (covered as f32 / 255.0, pixels[32 * 64 + 32])
}

#[test]
fn the_painter_covers_what_a_shape_is_made_of() {
    let dab = |a, b, ring, reach| Dab {
        a,
        b,
        cuts: shape::WHOLE,
        ring,
        reach,
        colour: [0x10, 0x80, 0xff],
        alpha: 1.0,
    };
    let near = |n: f32, exact: f32| {
        assert!((n - exact).abs() < exact * 0.02, "{n} for {exact}");
    };
    let middle = [132.5, 232.5];
    let (dot, colour) = painted(&[dab(middle, middle, 0.0, 10.0)]);
    near(dot, std::f32::consts::PI * 100.0);
    assert_eq!(
        colour, 0xff10_80ff,
        "blue in the lowest byte, all of it covering"
    );
    let (ring, inside) = painted(&[dab(middle, middle, 20.0, 2.0)]);
    near(ring, std::f32::consts::TAU * 20.0 * 4.0);
    assert_eq!(inside, 0);
    // The same stroke in any direction, also one that begins and ends far outside.
    for (dx, dy) in [(1.0, 0.0), (0.0, 1.0), (0.6, 0.8), (-0.8, 0.6)] {
        let end = |by: f32| [middle[0] + dx * by, middle[1] + dy * by];
        let (stroke, _) = painted(&[dab(end(-15.0), end(15.0), 0.0, 3.0)]);
        near(stroke, 30.0 * 6.0 + std::f32::consts::PI * 9.0);
        let (across, _) = painted(&[dab(end(-9000.0), end(9000.0), 0.0, 3.0)]);
        let length = 64.0 / f32::max(dx.abs(), dy.abs());
        assert!((across - length * 6.0).abs() < 25.0, "{across}");
    }
    // Half see-through over nothing, the colours are multiplied already.
    let mut half = dab(middle, middle, 0.0, 10.0);
    half.alpha = 0.5;
    let (_, colour) = painted(&[half]);
    assert_eq!(colour >> 24, 128);
    assert_eq!(colour & 0xff, 128);
}

#[test]
fn a_line_has_the_same_soft_edge_however_many_strokes_it_is_made_of() {
    let pixels = |path: &[[f32; 2]]| {
        let mut pixels = vec![0; 64 * 64];
        let mut area = raster::Area {
            pixels: &mut pixels,
            width: 64,
            origin: [100, 200],
        };
        let whole = area.rect();
        let cuts = shape::cuts(path);
        for dab in shape::line(path, &cuts, [0xff, 0x9f, 0x2e], 1440.0, 1.0) {
            area.dab(&dab, whole);
        }
        pixels
    };
    let apart = |a: &[u32], b: &[u32]| {
        let differ = |a: u32, b: u32| {
            (0..4).map(move |n| (a >> (n * 8) & 0xff).abs_diff(b >> (n * 8) & 0xff))
        };
        a.iter()
            .zip(b)
            .flat_map(|(a, b)| differ(*a, *b))
            .max()
            .unwrap()
    };
    let (from, to) = ([110.0, 211.3], [155.0, 238.6]);
    let along = |n: usize| -> Vec<[f32; 2]> {
        (0..=n)
            .map(|k| [0, 1].map(|i| from[i] + (to[i] - from[i]) * k as f32 / n as f32))
            .collect()
    };
    let one = pixels(&along(1));
    assert!(
        one.iter().any(|pixel| (1..200).contains(&(pixel >> 24))),
        "soft at all"
    );
    for n in [2, 7, 90] {
        assert!(apart(&one, &pixels(&along(n))) <= 1, "{n} strokes");
    }
    // A sharp corner is painted whole, on its outside too.
    let corner = pixels(&[[110.0, 230.0], [140.0, 210.0], [142.0, 240.0]]);
    let covers = |x: usize, y: usize| corner[(y - 200) * 64 + x - 100] >> 24;
    assert!(covers(140, 209) > 200, "{}", covers(140, 209));
    assert_eq!(covers(130, 217), 255);
}

#[test]
fn a_quick_curve_is_round_and_ends_where_it_was_drawn() {
    let now = Instant::now();
    let mark = |points: Vec<Point>| Mark {
        id: 1,
        colour: 0,
        kind: Kind::Line {
            points,
            fades: false,
            done: true,
            last: now,
        },
    };
    let size = [1000.0, 1000.0];
    // Eight places around a circle, as a mouse gives for a quick one.
    let around: Vec<_> = (0..=8)
        .map(|n| {
            let turn = n as f32 / 8.0 * std::f32::consts::TAU;
            Point::new(0.5 + 0.2 * turn.cos(), 0.5 + 0.2 * turn.sin())
        })
        .collect();
    let mut out = Vec::new();
    dabs(&mut out, &mark(around.clone()), size, now);
    let half = out.len() / 2;
    assert!(half > 30, "{half} pieces");
    let (edge, paint) = out.split_at(half);
    assert!(edge[0].reach > paint[0].reach, "the dark edge lies below");
    assert_eq!(paint[0].a, around[0].on(size));
    assert_eq!(paint.last().unwrap().b, around[8].on(size));
    for pair in paint.windows(2) {
        assert_eq!(pair[0].b, pair[1].a, "in one piece");
        let turn = |dab: &Dab| (dab.b[1] - dab.a[1]).atan2(dab.b[0] - dab.a[0]);
        let bend = (turn(&pair[1]) - turn(&pair[0])).abs();
        assert!(bend.min(std::f32::consts::TAU - bend) < 0.35, "no corner");
    }
    // Where it goes on, only its end changes.
    let mut longer = around.clone();
    longer.push(Point::new(0.9, 0.9));
    let mut more = Vec::new();
    dabs(&mut more, &mark(longer), size, now);
    let more = &more[more.len() / 2..];
    let same = paint.iter().zip(more).take_while(|(a, b)| a == b).count();
    let keeps = around[around.len() - 3].on(size);
    let kept = paint
        .iter()
        .position(|dab| shape::distance(keeps, dab.a, dab.b) < 45.0 && dab.a[0] > keeps[0] - 60.0);
    assert!(same >= kept.unwrap_or(0), "{same} of {}", paint.len());

    let touches = |at, reach| shape::touches(&mark(around.clone()), at, reach, size);
    assert!(touches(around[3].on(size), 1.0));
    assert!(!touches([500.0, 500.0], 50.0));
}

/// A stand-in for a font: every letter is a full box.
fn boxes(text: &str, size: f32) -> painting::Mask {
    let (width, height) = (text.chars().count() * size as usize / 2, size as usize);
    painting::Mask {
        covered: vec![255; width * height],
        width,
        height,
    }
}

#[test]
fn painting_only_what_changed_gives_the_same_picture_as_painting_it_all() {
    use painting::Painting;
    use raster::Area;
    let (w, h) = (320usize, 180usize);
    let picture = [w as f32, h as f32];
    let whole = [0, 0, w as i32, h as i32];
    let start = Instant::now();
    let mut now = start;
    let mut board = Board::default();
    board.join(1, "Peter", 0);
    board.join(2, "Anna", 1);
    let mut painting = Painting::default();
    let mut pixels = vec![0u32; w * h];
    let mut seed = 5u32;
    let mut roll = |most: u32| {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 12) % most
    };
    let mut touched = 0;
    for step in 0..300u32 {
        now += std::time::Duration::from_millis(16);
        let who = 1 + roll(2) as u8;
        let place = Point {
            x: roll(65_536) as u16,
            y: roll(65_536) as u16,
        };
        let id = 1 + roll(12) as u16;
        let act = match roll(12) {
            0 => Act::Ring { at: place },
            1 => Act::Words {
                id,
                at: place,
                text: "x".repeat(1 + roll(9) as usize),
            },
            2 => Act::Remove { ids: vec![id] },
            3 => Act::Done { id },
            4 | 5 => Act::Line {
                id,
                begins: true,
                fades: roll(2) == 0,
                points: vec![place],
            },
            6 if step % 90 == 0 => Act::Clear,
            _ => line(id, false, &[place]),
        };
        board.act(who, &act, now);
        board.tidy(now);
        let marks: Vec<_> = board
            .people()
            .iter()
            .flat_map(|person| person.marks.iter().cloned())
            .collect();
        let parts = painting.update(&marks, picture, now, &mut boxes);
        let mut area = Area {
            pixels: &mut pixels,
            width: w,
            origin: [0, 0],
        };
        for (n, part) in parts.iter().enumerate() {
            for other in &parts[n + 1..] {
                assert!(raster::within(*part, *other).is_none(), "painted twice");
            }
            painting.paint(&mut area, *part);
            touched += (part[2] - part[0]) as usize * (part[3] - part[1]) as usize;
        }
        let mut all = Painting::default();
        all.update(&marks, picture, now, &mut boxes);
        let mut anew = vec![0u32; w * h];
        let mut area = Area {
            pixels: &mut anew,
            width: w,
            origin: [0, 0],
        };
        all.paint(&mut area, whole);
        let wrong = pixels.iter().zip(&anew).position(|(a, b)| a != b);
        assert_eq!(
            wrong.map(|at| (at % w, at / w)),
            None,
            "after step {step}: {act:?}"
        );
        if let Some(bounds) = painting.bounds() {
            assert_eq!(all.bounds(), Some(bounds));
        }
    }
    println!(
        "{touched} pixels in 300 steps, {} for all of it each time",
        w * h * 300
    );
}

#[test]
fn a_line_that_goes_on_costs_only_its_new_end() {
    let picture = [2560.0, 1440.0];
    let now = Instant::now();
    let mut board = Board::default();
    board.join(1, "Peter", 0);
    let place = |n: u16| at(n * 100, 20_000 + (n % 7) * 300);
    board.act(1, &line(1, true, &[place(0)]), now);
    let mut painting = painting::Painting::default();
    let marks = |board: &Board| board.person(1).unwrap().marks.clone();
    painting.update(&marks(&board), picture, now, &mut boxes);
    assert!(
        painting
            .update(&marks(&board), picture, now, &mut boxes)
            .is_empty()
    );
    for n in 1..300 {
        board.act(1, &line(1, false, &[place(n)]), now);
        let parts = painting.update(&marks(&board), picture, now, &mut boxes);
        let area: i32 = parts.iter().map(|p| (p[2] - p[0]) * (p[3] - p[1])).sum();
        assert!(area < 3000, "{area} at {n}");
    }
}

#[test]
fn words_and_names_stay_on_the_picture() {
    let picture = [1000.0, 500.0];
    let words = [120.0, 24.0];
    for at in [[0.0, 0.0], [1000.0, 500.0], [500.0, 250.0], [999.0, 0.0]] {
        for [left, top, right, bottom] in [
            plate(at, words, 24.0, picture),
            tag(at, words, 24.0, picture),
        ] {
            assert!(left >= 0.0 && top >= 0.0, "{at:?}");
            assert!(right <= picture[0] && bottom <= picture[1], "{at:?}");
        }
        // A name never covers what is pointed at.
        let [left, top, right, bottom] = tag(at, words, 24.0, picture);
        assert!(at[0] < left || at[0] > right || at[1] < top || at[1] > bottom);
    }
    // Words begin where they were put.
    let [left, top, _, bottom] = plate([500.0, 250.0], words, 24.0, picture);
    assert_eq!(left + size::around(24.0)[0], 500.0);
    assert_eq!((top + bottom) / 2.0, 250.0);
}
