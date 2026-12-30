//! What goes between a viewer and whoever shares, in as few bytes as it takes. A packet is one
//! message after another, each with its length, so a later version's are read past.

use super::{MAX_WORDS, Point};

/// The version of all this that a viewer says hello with.
pub const VERSION: u8 = 1;
/// The most bytes one packet may have; longer ones aren't read.
pub const MAX_PACKET: usize = 16 * 1024;
/// The most places one message carries of a line. A longer one goes on in the next message.
pub const MAX_POINTS: usize = 256;
/// The longest name beside a pointer, in characters.
const MAX_NAME: usize = 30;

/// What somebody does on a picture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Act {
    /// What they draw from now on has this colour.
    Colour(u8),
    /// Their pointer is here. The count tells which of two came later, as these may overtake
    /// each other and get lost.
    Point { count: u16, at: Point },
    /// Their pointer left the picture, after every `Point` up to this count.
    Away { count: u16 },
    /// They clicked: look here.
    Ring { at: Point },
    /// A line begins, or the one begun goes on.
    Line {
        id: u16,
        begins: bool,
        /// It goes by itself once it's done.
        fades: bool,
        points: Vec<Point>,
    },
    /// That line is whole.
    Done { id: u16 },
    /// Words stand here, or now say this.
    Words { id: u16, at: Point, text: String },
    /// These marks are gone.
    Remove { ids: Vec<u16> },
    /// All of theirs are.
    Clear,
}

/// What a viewer may do on this picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Terms {
    /// Whoever shares lets viewers draw.
    pub open: bool,
    /// The marks are in the picture itself, so everybody sees them there.
    pub in_picture: bool,
    /// A colour nobody else has yet.
    pub colour: u8,
}

/// What whoever shares tells a viewer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum News {
    Terms(Terms),
    /// Somebody else who draws, by the number `Theirs` calls them. Without a name, they left.
    Person {
        who: u8,
        name: String,
    },
    /// What they did.
    Theirs {
        who: u8,
        act: Act,
    },
    /// Every mark is gone.
    Cleared,
}

mod kind {
    pub const HELLO: u8 = 0;
    pub const COLOUR: u8 = 1;
    pub const POINT: u8 = 2;
    pub const AWAY: u8 = 3;
    pub const RING: u8 = 4;
    pub const LINE: u8 = 5;
    pub const DONE: u8 = 6;
    pub const WORDS: u8 = 7;
    pub const REMOVE: u8 = 8;
    pub const CLEAR: u8 = 9;
    pub const TERMS: u8 = 32;
    pub const PERSON: u8 = 33;
    pub const THEIRS: u8 = 34;
    pub const CLEARED: u8 = 35;
}

/// Adds one message: its kind, the length of what `body` writes, and that.
fn message(out: &mut Vec<u8>, kind: u8, body: impl FnOnce(&mut Vec<u8>)) {
    out.push(kind);
    let length = out.len();
    out.extend([0, 0]);
    body(out);
    let written = out.len() - length - 2;
    debug_assert!(written <= usize::from(u16::MAX));
    out[length..length + 2].copy_from_slice(&(written as u16).to_le_bytes());
}

fn number(out: &mut Vec<u8>, n: u16) {
    out.extend(n.to_le_bytes());
}

fn point(out: &mut Vec<u8>, at: Point) {
    number(out, at.x);
    number(out, at.y);
}

/// The first message of a viewer that wants to draw, and of one that no longer does.
pub fn hello(out: &mut Vec<u8>, draws: bool) {
    message(out, kind::HELLO, |out| {
        out.push(if draws { VERSION } else { 0 });
    });
}

impl Act {
    pub fn write(&self, out: &mut Vec<u8>) {
        match self {
            Self::Colour(n) => message(out, kind::COLOUR, |out| out.push(*n)),
            Self::Point { count, at } => message(out, kind::POINT, |out| {
                number(out, *count);
                point(out, *at);
            }),
            Self::Away { count } => message(out, kind::AWAY, |out| number(out, *count)),
            Self::Ring { at } => message(out, kind::RING, |out| point(out, *at)),
            Self::Line {
                id,
                begins,
                fades,
                points,
            } => {
                // One longer than a message goes on in the next.
                let mut begins = *begins;
                let mut rest = points.as_slice();
                loop {
                    let (now, later) = rest.split_at(rest.len().min(MAX_POINTS));
                    message(out, kind::LINE, |out| {
                        number(out, *id);
                        out.push(u8::from(begins) | u8::from(*fades) << 1);
                        for at in now {
                            point(out, *at);
                        }
                    });
                    begins = false;
                    rest = later;
                    if rest.is_empty() {
                        break;
                    }
                }
            }
            Self::Done { id } => message(out, kind::DONE, |out| number(out, *id)),
            Self::Words { id, at, text } => message(out, kind::WORDS, |out| {
                number(out, *id);
                point(out, *at);
                out.extend(text.as_bytes());
            }),
            Self::Remove { ids } => message(out, kind::REMOVE, |out| {
                for id in ids {
                    number(out, *id);
                }
            }),
            Self::Clear => message(out, kind::CLEAR, |_| {}),
        }
    }

    fn read(kind: u8, mut body: Body<'_>) -> Option<Self> {
        Some(match kind {
            kind::COLOUR => Self::Colour(body.byte()?),
            kind::POINT => Self::Point {
                count: body.number()?,
                at: body.point()?,
            },
            kind::AWAY => Self::Away {
                count: body.number()?,
            },
            kind::RING => Self::Ring { at: body.point()? },
            kind::LINE => {
                let id = body.number()?;
                let flags = body.byte()?;
                let points: Vec<_> = std::iter::from_fn(|| body.point())
                    .take(MAX_POINTS)
                    .collect();
                Self::Line {
                    id,
                    begins: flags & 1 != 0,
                    fades: flags & 2 != 0,
                    points: (!points.is_empty()).then_some(points)?,
                }
            }
            kind::DONE => Self::Done { id: body.number()? },
            kind::WORDS => Self::Words {
                id: body.number()?,
                at: body.point()?,
                text: one_line(body.0, MAX_WORDS)?,
            },
            kind::REMOVE => Self::Remove {
                ids: std::iter::from_fn(|| body.number()).collect(),
            },
            kind::CLEAR => Self::Clear,
            _ => return None,
        })
    }
}

impl News {
    pub fn write(&self, out: &mut Vec<u8>) {
        match self {
            Self::Terms(terms) => message(out, kind::TERMS, |out| {
                out.push(u8::from(terms.open) | u8::from(terms.in_picture) << 1);
                out.push(terms.colour);
            }),
            Self::Person { who, name } => message(out, kind::PERSON, |out| {
                out.push(*who);
                out.extend(name.as_bytes());
            }),
            Self::Theirs { who, act } => {
                // One act may be several messages.
                let mut acts = Vec::new();
                act.write(&mut acts);
                for (kind, body) in Messages(&acts) {
                    message(out, kind::THEIRS, |out| {
                        out.extend([*who, kind]);
                        out.extend(body.0);
                    });
                }
            }
            Self::Cleared => message(out, kind::CLEARED, |_| {}),
        }
    }
}

/// What is left of a message.
#[derive(Clone, Copy)]
struct Body<'a>(&'a [u8]);

impl Body<'_> {
    fn byte(&mut self) -> Option<u8> {
        let (first, rest) = self.0.split_first()?;
        self.0 = rest;
        Some(*first)
    }

    fn number(&mut self) -> Option<u16> {
        let (first, rest) = self.0.split_first_chunk()?;
        self.0 = rest;
        Some(u16::from_le_bytes(*first))
    }

    fn point(&mut self) -> Option<Point> {
        // Both or neither, so half a place at the end isn't taken for the start of one.
        let mut next = *self;
        let at = Point {
            x: next.number()?,
            y: next.number()?,
        };
        *self = next;
        Some(at)
    }
}

/// Words from another computer that go on the picture: one line of them, not too long, and
/// nothing in it that would write over its surroundings.
fn one_line(bytes: &[u8], most: usize) -> Option<String> {
    let text = std::str::from_utf8(bytes).ok()?;
    Some(clean(text, most))
}

/// `text` as a line of at most `most` characters that stays where it stands: no line breaks,
/// and none of the signs that turn the direction of writing around.
pub fn clean(text: &str, most: usize) -> String {
    text.chars()
        .filter(|c| !c.is_control())
        .filter(|c| !matches!(c, '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
        .take(most)
        .collect()
}

/// A nickname as it stands beside a pointer.
pub fn name(nickname: &str) -> String {
    clean(nickname.trim(), MAX_NAME)
}

/// The messages in a packet, up to one that is cut off.
struct Messages<'a>(&'a [u8]);

impl<'a> Iterator for Messages<'a> {
    type Item = (u8, Body<'a>);

    fn next(&mut self) -> Option<Self::Item> {
        let mut rest = Body(self.0);
        let kind = rest.byte()?;
        let length = usize::from(rest.number()?);
        let (body, after) = rest.0.split_at_checked(length)?;
        self.0 = after;
        Some((kind, Body(body)))
    }
}

/// `messages` in packets that will be read, each with whole messages in it.
pub fn packets(messages: &[u8]) -> impl Iterator<Item = &[u8]> {
    let mut rest = messages;
    std::iter::from_fn(move || {
        let mut left = Messages(rest);
        let mut taken = 0;
        while left.next().is_some() {
            let now = rest.len() - left.0.len();
            if taken > 0 && now > MAX_PACKET {
                break;
            }
            taken = now;
        }
        let (packet, after) = rest.split_at(taken);
        rest = after;
        (!packet.is_empty()).then_some(packet)
    })
}

/// What a viewer says: whether they draw, or what they do.
#[derive(Debug, PartialEq, Eq)]
pub enum Said {
    Hello { draws: bool },
    Act(Act),
}

/// What a viewer's packet says. What can't be read, or comes from a later version, is left out.
pub fn said(packet: &[u8]) -> impl Iterator<Item = Said> {
    let packet = if packet.len() > MAX_PACKET {
        &[]
    } else {
        packet
    };
    Messages(packet).filter_map(|(kind, mut body)| match kind {
        kind::HELLO => body
            .byte()
            .map(|version| Said::Hello { draws: version > 0 }),
        _ => Act::read(kind, body).map(Said::Act),
    })
}

/// What a packet from whoever shares says.
pub fn news(packet: &[u8]) -> impl Iterator<Item = News> {
    let packet = if packet.len() > MAX_PACKET {
        &[]
    } else {
        packet
    };
    Messages(packet).filter_map(|(kind, mut body)| {
        Some(match kind {
            kind::TERMS => {
                let flags = body.byte()?;
                News::Terms(Terms {
                    open: flags & 1 != 0,
                    in_picture: flags & 2 != 0,
                    colour: body.byte()?,
                })
            }
            kind::PERSON => News::Person {
                who: body.byte()?,
                name: one_line(body.0, MAX_NAME)?,
            },
            kind::THEIRS => {
                let who = body.byte()?;
                let act = Act::read(body.byte()?, body)?;
                News::Theirs { who, act }
            }
            kind::CLEARED => News::Cleared,
            _ => return None,
        })
    })
}
