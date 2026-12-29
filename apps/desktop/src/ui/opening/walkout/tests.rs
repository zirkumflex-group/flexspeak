use super::*;

/// The opening of one can, worked out from its start to `t`.
fn seen(reveal: &Reveal, room: f32, t: f32) -> Walkout {
    let mut walkout = Walkout::new(reveal, room, 0.0);
    walkout.advance(t, usize::MAX, |_| {});
    walkout
}

const ROOM: f32 = 1232.0;
/// One flavour of each line.
const LINES: [&str; 8] = [
    "original",
    "ultra-white",
    "mango-loco",
    "java-mean-bean",
    "rehab-peach",
    "reserve-watermelon",
    "espresso-milk",
    "other",
];

/// All that is drawn of an opening at `t`, to compare.
fn shown(walkout: &Walkout, t: f32) -> (Vec<[Vec3; 3]>, String) {
    let drops = walkout.fluid.particles.iter();
    (
        drops
            .map(|drop| [drop.at, [drop.size; 3], drop.colour])
            .collect(),
        format!("{:?} {:?}", walkout.can(t), walkout.light(t)),
    )
}

/// Goes through two openings together and asserts that they are the same until `until`, and
/// that they are not soon after.
fn same_until(one: &Reveal, other: &Reveal, until: f32) {
    let mut both = [one, other].map(|reveal| Walkout::new(reveal, ROOM, 0.0));
    let mut t = 0.0;
    let what = format!("{one:?} and {other:?}");
    while t + STEP < until {
        t += STEP;
        let [a, b] = both.each_mut().map(|walkout| {
            walkout.advance(t, usize::MAX, |_| {});
            shown(walkout, t)
        });
        assert!(a == b, "{what} differ at {t}, before {until}");
    }
    let t = until + 0.3;
    let [a, b] = both.each_mut().map(|walkout| {
        walkout.advance(t, usize::MAX, |_| {});
        shown(walkout, t)
    });
    assert!(a != b, "{what} are still the same at {t}");
}

#[test]
fn nothing_tells_how_rare_a_card_is_before_its_hoops_have_come() {
    // Every line, and every rarity with two of them: all of both takes a minute on CI.
    for (flavour, rarity) in LINES.into_iter().zip(Rarity::ALL[..4].iter().cycle()) {
        let legendary = Reveal::of(flavour, Rarity::Legendary, true);
        let other = Reveal::of(flavour, *rarity, true);
        let holds_still = Walkout::new(&other, ROOM, 0.0).stop;
        // The can calms down over the moment before.
        same_until(&other, &legendary, holds_still - 0.05);
    }
}

#[test]
fn a_flavour_shows_only_its_line_until_its_colours_come() {
    for [one, other] in [
        ["original", "lh44"],
        ["ultra-white", "ultra-black"],
        ["mango-loco", "voodoo-grape"],
        ["java-irish-blend", "java-mean-bean"],
        ["rehab-peach", "rehab-lemonade"],
        ["reserve-pineapple", "reserve-watermelon"],
        ["espresso-milk", "espresso-vanilla"],
    ] {
        let [one, other] = [one, other].map(|id| Reveal::of(id, Rarity::Rare, false));
        same_until(&one, &other, COLOUR_MS as f32 / 1000.0);
    }
}

#[test]
fn a_first_card_shows_it_only_after_the_last_hoop() {
    for rarity in [Rarity::Common, Rarity::Legendary] {
        let [new, known] = [true, false].map(|first| Reveal::of("other", rarity, first));
        let holds_still = Walkout::new(&new, ROOM, 0.0).stop;
        same_until(&new, &known, holds_still);
    }
}

#[test]
fn each_line_moves_the_liquid_in_its_own_way_and_all_of_it_is_in_view() {
    for room in [480.0, 592.0, ROOM] {
        let half = room / 2.0 / POINTS_PER_MM;
        for flavour in LINES {
            let walkout = seen(&Reveal::of(flavour, Rarity::Rare, false), room, 0.55);
            let drops = &walkout.fluid.particles;
            let in_view = drops.iter().filter(|drop| {
                let near = EYE / (EYE - drop.at[2]);
                drop.size > 0.3
                    && (drop.at[0] * near).abs() < half
                    && (FLOOR..160.0).contains(&drop.at[1])
            });
            let share = in_view.count() as f32 / drops.len() as f32;
            assert!(drops.len() > 60, "{flavour} in {room}: {}", drops.len());
            assert!(share > 0.6, "{flavour} in {room}: {share}");
            assert!(drops.iter().all(|drop| drop.colour == INK), "no colour yet");
        }
    }
}

#[test]
fn a_can_throws_a_hoop_for_each_rarity_and_they_stay_apart_to_be_counted() {
    for rarity in Rarity::ALL {
        let reveal = Reveal::of("original", rarity, false);
        let still = Walkout::new(&reveal, ROOM, 0.0).stop;
        let walkout = seen(&reveal, ROOM, still);
        let can = walkout.can(still);
        let mut heights = vec![Vec::new(); 5];
        for drop in &walkout.fluid.particles {
            if drop.state == State::Hooped {
                let from = [0, 1, 2].map(|n| drop.at[n] - can.at[n]);
                let [_, y, _] = unturned(&can.turn, from).map(|v| v / can.scale);
                heights[drop.delay as usize].push(y);
            }
        }
        heights.retain(|hoop| !hoop.is_empty());
        assert_eq!(heights.len(), rarity.index() + 1);
        for pair in heights.windows(2) {
            let top = pair[0].iter().copied().fold(f32::MIN, f32::max);
            let bottom = pair[1].iter().copied().fold(f32::MAX, f32::min);
            assert!(bottom - top > 6.0, "{rarity:?}: {top} to {bottom}");
        }
    }
}

#[test]
fn the_can_is_black_and_shut_until_it_opens() {
    for rarity in Rarity::ALL {
        let walkout = Walkout::new(&Reveal::of("lh44", rarity, false), ROOM, 0.0);
        let before = walkout.can(walkout.crack - 0.03);
        assert_eq!((before.depth, before.dark), (0.0, 1.0));
        assert_eq!(before.print, [[0.006; 3]; 4]);
        assert!(!walkout.opened(walkout.crack - 0.01));
        let after = walkout.can(walkout.crack + 0.13);
        assert!(after.depth > 12.0 && after.dark == 0.0, "open and lit");
    }
}

#[test]
fn it_opens_with_no_drop_of_the_clues_left_but_the_hoops() {
    for flavour in LINES {
        let reveal = Reveal::of(flavour, Rarity::Rare, false);
        let crack = Walkout::new(&reveal, ROOM, 0.0).crack;
        let walkout = seen(&reveal, ROOM, crack - 0.02);
        let mut drops = walkout.fluid.particles.iter();
        assert!(drops.all(|drop| drop.state == State::Hooped), "{flavour}");
    }
}

#[test]
fn the_drink_forms_the_card_and_its_name_and_then_runs_off() {
    let count = |walkout: &Walkout, place, state| {
        let drops = walkout.fluid.particles.iter();
        drops
            .filter(|drop| drop.place == place && drop.state == state)
            .count()
    };
    // The fewest and the most letters and drops.
    for rarity in [Rarity::Uncommon, Rarity::Legendary] {
        let reveal = Reveal::of("mango-loco", rarity, true);
        let formed = Walkout::new(&reveal, ROOM, 0.0).formed;
        let mut walkout = seen(&reveal, ROOM, formed);
        let covered = count(&walkout, Place::Card, State::Called);
        assert!(
            covered as f32 > card_points().len() as f32 * 0.95,
            "{rarity:?}: {covered}"
        );
        // Not every drop is in its place yet, but no gap shows the card.
        let bare = card_points().into_iter().filter(|[x, y]| {
            let mut drops = walkout.fluid.particles.iter();
            !drops.any(|drop| (drop.at[0] - x).hypot(drop.at[1] - y) < 5.0)
        });
        assert_eq!(bare.count(), 0, "{rarity:?}");
        let named = walkout.letters.points.len() * 9 / 10;
        assert!(count(&walkout, Place::Letter, State::Called) > named);
        walkout.advance(formed + 1.2, usize::MAX, |_| {});
        assert_eq!(count(&walkout, Place::Card, State::Called), 0, "it shows");
        assert!(count(&walkout, Place::Letter, State::Called) > named);
        let end = walkout.end;
        walkout.advance(end, usize::MAX, |_| {});
        assert_eq!(count(&walkout, Place::Letter, State::Called), 0);
    }
}

#[test]
fn one_first_seen_with_its_card_there_is_covered_and_named_too() {
    let reveal = Reveal::of("original", Rarity::Rare, true);
    let formed = Walkout::new(&reveal, ROOM, 0.0).formed;
    let mut walkout = Walkout::new(&reveal, ROOM, formed);
    walkout.advance(formed + 0.1, usize::MAX, |_| {});
    assert!(walkout.fluid.particles.len() > card_points().len());
}

#[test]
fn a_skip_has_the_card_covered_and_named_at_once() {
    // From the pour, from the hoops, while it holds still and once it is open.
    for at in [0.3, 1.5, 2.3, 2.8] {
        let mut walkout = seen(&Reveal::of("other", Rarity::Rare, true), ROOM, at);
        let t = walkout.formed + 0.02;
        walkout.advance(t, 4, |_| {});
        let placed = |place| {
            let drops = walkout.fluid.particles.iter();
            drops.filter(|drop| drop.place == place).count()
        };
        assert_eq!(placed(Place::Card), card_points().len());
        assert_eq!(placed(Place::Letter), walkout.letters.points.len());
        assert_eq!(
            walkout.fluid.particles.len(),
            placed(Place::Card) + placed(Place::Letter)
        );
    }
}

#[test]
fn a_common_makes_no_letters_and_leaves_nothing_behind() {
    let reveal = Reveal::of("original", Rarity::Common, true);
    let mut walkout = seen(&reveal, ROOM, 1.55);
    assert!(walkout.letters.points.is_empty());
    assert!(!walkout.fluid.particles.is_empty());
    let end = walkout.end;
    walkout.advance(end, usize::MAX, |_| {});
    assert!(walkout.fluid.particles.is_empty());
}
