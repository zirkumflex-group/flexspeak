//! Everybody's marks on one picture, and when those that go by themselves do. Whoever shares
//! and every viewer has one, and applies the same [`Act`]s to it in the same order.

use std::sync::Arc;
use std::time::{Duration, Instant};

use super::{Act, Point, time};

/// The most marks one person has on a picture, and the most places in all their lines. Their
/// oldest make way for new ones.
const MAX_MARKS: usize = 200;
const MAX_PLACES: usize = 20_000;
/// The most places in one line. Whoever draws goes on in a new one.
pub const MAX_LINE: usize = 2_000;
/// The most people on one picture, far more than watch a share.
const MAX_PEOPLE: usize = 16;

/// The number of whoever a board belongs to. Whoever shares numbers the others from 1.
pub const ME: u8 = 0;

#[derive(Debug, Clone, PartialEq)]
pub struct Mark {
    /// What its owner calls it. A ring has no name, as it is gone before anybody could.
    pub id: u16,
    pub colour: u8,
    pub kind: Kind,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    Line {
        points: Vec<Point>,
        /// It goes by itself.
        fades: bool,
        done: bool,
        /// When it last grew, or was done.
        last: Instant,
    },
    Words {
        at: Point,
        text: String,
    },
    Ring {
        at: Point,
        since: Instant,
    },
}

impl Mark {
    /// How much of it is left, from 1 to 0.
    pub fn left(&self, now: Instant) -> f32 {
        match self.goes() {
            Some((from, takes)) => {
                1.0 - now.saturating_duration_since(from).as_secs_f32() / takes.as_secs_f32()
            }
            None => 1.0,
        }
        .clamp(0.0, 1.0)
    }

    /// Whether it is there until somebody takes it away.
    pub fn stays(&self) -> bool {
        self.goes().is_none()
    }

    /// When it starts to go, and how long that takes. `None` for what stays.
    fn goes(&self) -> Option<(Instant, Duration)> {
        match self.kind {
            Kind::Line {
                fades: true,
                done,
                last,
                ..
            } => Some((
                last + if done { time::LINE } else { time::HELD },
                time::FADE,
            )),
            Kind::Ring { since, .. } => Some((since, time::RING)),
            _ => None,
        }
    }

    fn places(&self) -> usize {
        match &self.kind {
            Kind::Line { points, .. } => points.len(),
            _ => 1,
        }
    }
}

/// Where somebody's pointer is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pointer {
    pub at: Point,
    moved: Instant,
}

impl Pointer {
    /// How much of it is left, from 1 to 0: it goes once it has stood still for a while.
    pub fn left(&self, now: Instant) -> f32 {
        let gone = now.saturating_duration_since(self.moved + time::POINTER);
        (1.0 - gone.as_secs_f32() / time::FADE.as_secs_f32()).clamp(0.0, 1.0)
    }
}

/// Somebody who draws, and what they have on the picture.
#[derive(Debug, Clone)]
pub struct Person {
    pub who: u8,
    pub name: Arc<str>,
    /// What they draw in from now on.
    pub colour: u8,
    pub pointer: Option<Pointer>,
    /// The count of the newest place their pointer was at.
    count: Option<u16>,
    /// The oldest first, which is the order they lie in. Shared with whoever shows them, who
    /// can tell by that what has changed.
    pub marks: Vec<Arc<Mark>>,
}

/// When a board next looks different without anybody doing anything.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Next {
    /// Something on it moves or fades right now.
    Now,
    At(Instant),
    Never,
}

#[derive(Debug, Default)]
pub struct Board {
    people: Vec<Person>,
}

impl Board {
    /// Somebody who draws from now on, or their new name. Whether there is room for them.
    pub fn join(&mut self, who: u8, name: &str, colour: u8) -> bool {
        if let Some(person) = self.people.iter_mut().find(|person| person.who == who) {
            if &*person.name != name {
                person.name = name.into();
            }
            return true;
        }
        let room = self.people.len() < MAX_PEOPLE;
        if room {
            self.people.push(Person {
                who,
                name: name.into(),
                colour,
                pointer: None,
                count: None,
                marks: Vec::new(),
            });
        }
        room
    }

    /// They left, and their marks with them. Whether they had any.
    pub fn leave(&mut self, who: u8) -> bool {
        let Some(at) = self.people.iter().position(|person| person.who == who) else {
            return false;
        };
        let person = self.people.remove(at);
        !person.marks.is_empty() || person.pointer.is_some()
    }

    pub fn person(&self, who: u8) -> Option<&Person> {
        self.people.iter().find(|person| person.who == who)
    }

    pub fn people(&self) -> &[Person] {
        &self.people
    }

    /// Everybody's marks go. Whether there were any.
    pub fn clear(&mut self) -> bool {
        let mut any = false;
        for person in &mut self.people {
            any |= !person.marks.is_empty() || person.pointer.is_some();
            person.marks.clear();
            person.pointer = None;
        }
        any
    }

    /// What `who` does. Whether it did anything, as what comes too late or is about a mark
    /// that is gone doesn't.
    pub fn act(&mut self, who: u8, act: &Act, now: Instant) -> bool {
        let Some(person) = self.people.iter_mut().find(|person| person.who == who) else {
            return false;
        };
        person.act(act, now)
    }

    /// Lets go of what has faded. Whether anything had.
    pub fn tidy(&mut self, now: Instant) -> bool {
        let mut any = false;
        for person in &mut self.people {
            let before = person.marks.len();
            person.marks.retain(|mark| mark.left(now) > 0.0);
            any |= person.marks.len() != before;
            any |= person
                .pointer
                .take_if(|pointer| pointer.left(now) <= 0.0)
                .is_some();
        }
        any
    }

    /// When it looks different by itself.
    pub fn next(&self, now: Instant) -> Next {
        let begins = |at: Instant| if at <= now { Next::Now } else { Next::At(at) };
        self.people
            .iter()
            .flat_map(|person| {
                let marks = person.marks.iter().filter_map(|mark| mark.goes());
                let pointer = person.pointer.map(|pointer| pointer.moved + time::POINTER);
                marks.map(|(from, _)| from).chain(pointer)
            })
            .map(begins)
            .min()
            .unwrap_or(Next::Never)
    }
}

impl Person {
    fn mark(&mut self, id: u16) -> Option<&mut Arc<Mark>> {
        self.marks
            .iter_mut()
            .rev()
            .find(|mark| mark.id == id && !matches!(mark.kind, Kind::Ring { .. }))
    }

    fn add(&mut self, id: u16, kind: Kind) {
        self.marks.push(Arc::new(Mark {
            id,
            colour: self.colour,
            kind,
        }));
        self.make_room();
    }

    /// The oldest marks go when there are too many, or too much of them.
    fn make_room(&mut self) {
        let mut places: usize = self.marks.iter().map(|mark| mark.places()).sum();
        let mut gone = 0;
        while self.marks.len() - gone > MAX_MARKS
            || (places > MAX_PLACES && self.marks.len() - gone > 1)
        {
            places -= self.marks[gone].places();
            gone += 1;
        }
        self.marks.drain(..gone);
    }

    fn act(&mut self, act: &Act, now: Instant) -> bool {
        match act {
            Act::Colour(colour) => {
                let new = self.colour != *colour;
                self.colour = *colour;
                new
            }
            Act::Point { count, at } => {
                // Half of all counts are later than any one of them, so they may start anew.
                let late = |last: u16| (count.wrapping_sub(last) as i16) <= 0;
                if self.count.is_some_and(late) {
                    return false;
                }
                self.count = Some(*count);
                self.point(*at, now);
                true
            }
            Act::Away { count } => {
                self.count = Some(*count);
                self.pointer.take().is_some()
            }
            Act::Ring { at } => {
                self.add(
                    0,
                    Kind::Ring {
                        at: *at,
                        since: now,
                    },
                );
                self.point(*at, now);
                true
            }
            Act::Line {
                id,
                begins,
                fades,
                points,
            } => {
                let Some(end) = points.last().copied() else {
                    return false;
                };
                if *begins {
                    self.marks
                        .retain(|mark| mark.id != *id || matches!(mark.kind, Kind::Ring { .. }));
                    self.add(
                        *id,
                        Kind::Line {
                            points: points[..points.len().min(MAX_LINE)].to_vec(),
                            fades: *fades,
                            done: false,
                            last: now,
                        },
                    );
                } else {
                    let Some(mark) = self.mark(*id) else {
                        return false;
                    };
                    let Kind::Line {
                        points: line,
                        last,
                        done: false,
                        ..
                    } = &mut Arc::make_mut(mark).kind
                    else {
                        return false;
                    };
                    let room = MAX_LINE - line.len();
                    line.extend(points.iter().take(room));
                    *last = now;
                    self.make_room();
                }
                self.point(end, now);
                true
            }
            Act::Done { id } => {
                let Some(mark) = self.mark(*id) else {
                    return false;
                };
                let Kind::Line {
                    done: done @ false,
                    last,
                    ..
                } = &mut Arc::make_mut(mark).kind
                else {
                    return false;
                };
                *done = true;
                *last = now;
                true
            }
            Act::Words { id, at, text } => {
                let kind = Kind::Words {
                    at: *at,
                    text: text.clone(),
                };
                match self.mark(*id) {
                    Some(mark) if mark.kind == kind => return false,
                    Some(mark) => Arc::make_mut(mark).kind = kind,
                    None => self.add(*id, kind),
                }
                true
            }
            Act::Remove { ids } => {
                let before = self.marks.len();
                self.marks.retain(|mark| {
                    matches!(mark.kind, Kind::Ring { .. }) || !ids.contains(&mark.id)
                });
                self.marks.len() != before
            }
            Act::Clear => {
                let any = !self.marks.is_empty();
                self.marks.clear();
                any
            }
        }
    }

    fn point(&mut self, at: Point, now: Instant) {
        self.pointer = Some(Pointer { at, moved: now });
    }

    /// What somebody who comes later has to be told for them to have the same marks. Rings and
    /// a pointer aren't worth it: they are about to go.
    pub fn acts(&self) -> Vec<Act> {
        let mut colour = None;
        let mut acts = Vec::new();
        for mark in &self.marks {
            let mut said = match &mark.kind {
                Kind::Ring { .. } => continue,
                Kind::Line {
                    points,
                    fades,
                    done,
                    ..
                } => {
                    let line = Act::Line {
                        id: mark.id,
                        begins: true,
                        fades: *fades,
                        points: points.clone(),
                    };
                    let done = done.then_some(Act::Done { id: mark.id });
                    std::iter::once(line).chain(done).collect()
                }
                Kind::Words { at, text } => vec![Act::Words {
                    id: mark.id,
                    at: *at,
                    text: text.clone(),
                }],
            };
            if colour != Some(mark.colour) {
                colour = Some(mark.colour);
                acts.push(Act::Colour(mark.colour));
            }
            acts.append(&mut said);
        }
        if colour != Some(self.colour) {
            acts.push(Act::Colour(self.colour));
        }
        acts
    }
}
