//! A can being opened: its beats from the can to the card, and how the card is told of.

use std::time::Duration as StdDuration;

use flexspeak_api::monster::Rarity;

#[allow(unused_imports)]
use super::online::TEAMSPEAK_SOURCE;
use super::{PULSE, clues};

/// A card someone opened, as their channel hears it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unboxed {
    pub rarity: Rarity,
    pub flavour: String,
    pub number: u32,
}

/// What opening a card says in the channel. Plain text, so TeamSpeak's own clients read it
/// too; Flexspeak turns it back into a card with [`Unboxed::parse`].
const ANNOUNCE: &str = "\u{1F96B} opened ";

impl Unboxed {
    /// Mythic and Legendary: the row of the person who opened one glows longer, and pulses.
    pub fn rare(&self) -> bool {
        self.rarity >= Rarity::Mythic
    }

    pub fn announcement(&self) -> String {
        let article = if self.rarity == Rarity::Uncommon {
            "an"
        } else {
            "a"
        };
        format!(
            "{ANNOUNCE}{article} {} {} (#{})",
            self.rarity.name(),
            self.flavour,
            self.number
        )
    }

    pub fn parse(text: &str) -> Option<Self> {
        let rest = text.strip_prefix(ANNOUNCE)?;
        let rest = rest
            .strip_prefix("an ")
            .or_else(|| rest.strip_prefix("a "))?;
        let (name, rest) = rest.split_once(' ')?;
        let rarity = Rarity::ALL
            .into_iter()
            .find(|rarity| rarity.name() == name)?;
        let (flavour, number) = rest.strip_suffix(')')?.rsplit_once(" (#")?;
        Some(Self {
            rarity,
            flavour: flavour.to_owned(),
            number: number.parse().ok()?,
        })
    }
}

/// Someone's row lit by the card they just opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lit {
    pub card: Unboxed,
    pub at: std::time::Instant,
}

impl Lit {
    pub fn new(card: Unboxed) -> Self {
        Self {
            card,
            at: std::time::Instant::now(),
        }
    }

    /// How long the row stays lit; the rarer cards a little longer.
    fn life(&self) -> StdDuration {
        StdDuration::from_secs(if self.card.rare() { 10 } else { 7 })
    }

    /// How strongly the row glows `elapsed` after the card was opened, or `None` once it's
    /// over. Mythic and Legendary pulse; every card fades out over its last second.
    pub fn glow(&self, elapsed: StdDuration) -> Option<f32> {
        let life = self.life();
        if elapsed >= life {
            return None;
        }
        if elapsed + StdDuration::from_secs(1) >= life {
            return Some(0.0);
        }
        let beat = elapsed.as_millis() / PULSE.as_millis();
        Some(if self.card.rare() && beat % 2 == 1 {
            0.45
        } else {
            1.0
        })
    }
}

/// One beat of a can being opened. The can walks out of the dark by itself and tells what it is
/// clue by clue (`clues`), opens, and what was in it forms the card.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Beat {
    /// The can stands in the dark without its print and comes closer, a step at each hoop.
    Clues,
    /// It holds still. The first of its card has a drop fall on its lid.
    Hush,
    /// It opens and shows its print, and its drink rises and gathers into the shape of the card.
    Burst,
    /// The drink runs off the card, which shows what it is, with its rarity in liquid letters.
    Card,
}

/// Everything below is in milliseconds, for a Common to a Legendary. `STILL_MS` is how long
/// after its last hoop a can holds still: before one more would have come, so nobody is kept
/// hoping for it.
const STILL_MS: u32 = 280;

const HUSH_MS: [u32; 5] = [230, 440, 480, 540, 640];

/// How long after the mouth gives the drink starts to gather, and how long it takes to form the
/// card from then on.
const GATHER_MS: [u32; 5] = [250, 520, 580, 660, 760];

const FORM_MS: [u32; 5] = [250, 560, 560, 600, 620];

const CARD_MS: [u32; 5] = [1200, 2500, 2500, 2600, 2850];

/// How long before the card is over its letters let go and run down.
pub const DRIP_MS: u32 = 550;

/// How long after the mouth gives the drink starts to gather.
pub fn gather_ms(rarity: Rarity) -> u32 {
    GATHER_MS[rarity.index()]
}

impl Beat {
    pub const ALL: [Self; 4] = [Self::Clues, Self::Hush, Self::Burst, Self::Card];

    /// Whether the card shows what it is.
    pub fn face_up(self) -> bool {
        self >= Self::Card
    }

    /// The beat after this one; `None` once the card is open.
    pub fn next(self) -> Option<Self> {
        Self::ALL.get(self as usize + 1).copied()
    }

    /// How long this beat of a card of `rarity` lasts, in milliseconds.
    pub fn millis(self, rarity: Rarity) -> u32 {
        let n = rarity.index();
        match self {
            Self::Clues => clues::hoops(rarity)[n] + STILL_MS,
            Self::Hush => HUSH_MS[n],
            Self::Burst => GATHER_MS[n] + FORM_MS[n],
            Self::Card => CARD_MS[n],
        }
    }

    /// How long after the opening began this beat begins, in milliseconds.
    pub fn begins(self, rarity: Rarity) -> u32 {
        Self::ALL
            .into_iter()
            .filter(|beat| *beat < self)
            .map(|beat| beat.millis(rarity))
            .sum()
    }
}

/// A card being opened.
#[derive(Debug, Clone, PartialEq)]
pub struct Reveal {
    pub id: u64,
    pub identity: String,
    pub rarity: Rarity,
    /// It has been opened before and is only shown once more, so there is nothing to give away.
    pub again: bool,
    /// Its flavour's place in `flavours()`, and whether it was the first of its card.
    pub flavour: usize,
    pub first: bool,
    pub beat: Beat,
    /// When the beat ends on the window's clock, in seconds; `None` until that clock has seen
    /// it begin.
    pub(super) due: Option<f64>,
}

impl Reveal {
    /// One at its start, for a test.
    #[cfg(test)]
    pub fn of(flavour: &str, rarity: Rarity, first: bool) -> Self {
        Self {
            id: 1,
            identity: "can-1".into(),
            rarity,
            again: false,
            flavour: super::list::flavour_by_id(flavour).expect("a flavour").0,
            first,
            beat: Beat::Clues,
            due: None,
        }
    }

    /// How far the opening is at `clock` on the window's clock, in seconds from its start as it
    /// runs when nobody skips.
    pub fn at(&self, clock: f64) -> f32 {
        let begins = f64::from(self.beat.begins(self.rarity)) / 1000.0;
        let lasts = f64::from(self.beat.millis(self.rarity)) / 1000.0;
        let into = self.due.map_or(0.0, |due| clock - (due - lasts));
        (begins + into.clamp(0.0, lasts)) as f32
    }
}
