//! What an opening tells about a can before its card shows, clue by clue. The clues always come
//! in the same order and each is about one thing of the card:
//!
//! 1. how the liquid moves in the dark: the flavour's line (`Pour`);
//! 2. the colours it takes: the flavour;
//! 3. how many hoops the can throws around itself: the rarity;
//! 4. a drop falling on its lid: the first of its card.
//!
//! No clue ever lies, and until one is due, openings that differ only in it are the same to the
//! last drop. docs/design-system.md has it as a table.

use super::reveal::{Beat, Reveal};
use super::{Rarity, flavours};

/// How the liquid moves, one way for each line of flavours.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pour {
    /// Two fountains shoot up beside the can.
    Fountains,
    /// Bubbles rise slowly all around it.
    Bubbles,
    /// Fat gushes hit it from the left and the right in turn.
    Gushes,
    /// Two arms turn around its foot, as when a cup is stirred.
    Swirl,
    /// Rain falls straight down.
    Rain,
    /// A curtain comes down behind it.
    Curtain,
    /// Two thin threads run down beside it, as from an espresso machine.
    Threads,
    /// One blob circles it, weightless.
    Blob,
}

impl Pour {
    /// The pour of a `Flavour::line`.
    pub fn of(line: &str) -> Self {
        match line {
            "Classic" => Self::Fountains,
            "Ultra" => Self::Bubbles,
            "Juice" => Self::Gushes,
            "Java" => Self::Swirl,
            "Rehab" => Self::Rain,
            "Reserve" => Self::Curtain,
            "Espresso" => Self::Threads,
            _ => Self::Blob,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Fountains => "Fountains",
            Self::Bubbles => "Bubbles",
            Self::Gushes => "Gushes",
            Self::Swirl => "A swirl",
            Self::Rain => "Rain",
            Self::Curtain => "A curtain",
            Self::Threads => "Two threads",
            Self::Blob => "A blob",
        }
    }
}

/// When the liquid takes the flavour's colours, in milliseconds from the start.
pub const COLOUR_MS: u32 = 560;
/// How long one of the `Pour::Gushes` takes, from one side to the next.
pub const GUSH_MS: u32 = 290;
const HOOPS_MS: [u32; 5] = [940, 1360, 1780, 2220, 2700];

/// When each hoop comes, in milliseconds from the start: one for a Common, five for a Legendary.
pub fn hoops(rarity: Rarity) -> &'static [u32] {
    &HOOPS_MS[..=rarity.index()]
}

/// When the drop lands on the lid of the first of its card, in milliseconds from the start: with
/// time to splash before the can opens.
pub fn drop_lands(rarity: Rarity) -> u32 {
    Beat::Burst.begins(rarity) - Beat::Hush.millis(rarity) * 3 / 10
}

/// What the clues of an opening were, said once its card shows. It gives away only what that
/// opening had in it, so the patterns are learned one can at a time.
pub fn told(reveal: &Reveal) -> String {
    let line = flavours().get(reveal.flavour).map_or("Other", |f| f.line);
    let pour = Pour::of(line);
    let line = match line {
        "Other" => "another flavour",
        line => line,
    };
    let hoops = match hoops(reveal.rarity).len() {
        1 => "1 hoop".to_owned(),
        n => format!("{n} hoops"),
    };
    let mut told = format!(
        "{}: {line} · {hoops}: {}",
        pour.name(),
        reveal.rarity.name()
    );
    if reveal.first {
        told.push_str(" · A drop: new card");
    }
    told
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_line_has_a_pour_of_its_own() {
        for flavour in flavours() {
            for other in flavours() {
                let same = Pour::of(flavour.line) == Pour::of(other.line);
                assert_eq!(
                    same,
                    flavour.line == other.line,
                    "{} and {}",
                    flavour.line,
                    other.line
                );
            }
        }
    }

    #[test]
    fn the_hoops_count_the_rarity_and_come_after_the_colour() {
        for rarity in Rarity::ALL {
            let hoops = hoops(rarity);
            assert_eq!(hoops.len(), rarity.index() + 1);
            assert!(hoops[0] > COLOUR_MS + 300);
            let stops = Beat::Hush.begins(rarity);
            assert!(stops > *hoops.last().unwrap());
            // By the time one more would be due, it shows that there is none.
            if let Some(next) = HOOPS_MS.get(hoops.len()) {
                assert!(stops < *next, "{rarity:?} keeps you hoping");
            }
        }
    }

    #[test]
    fn a_card_says_what_its_own_clues_were() {
        let told = |flavour, rarity, first| told(&Reveal::of(flavour, rarity, first));
        assert_eq!(
            told("mango-loco", Rarity::Rare, false),
            "Gushes: Juice · 3 hoops: Rare"
        );
        assert_eq!(
            told("java-mean-bean", Rarity::Common, true),
            "A swirl: Java · 1 hoop: Common · A drop: new card"
        );
        assert_eq!(
            told("other", Rarity::Legendary, false),
            "A blob: another flavour · 5 hoops: Legendary"
        );
    }
}
