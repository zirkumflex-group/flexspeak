//! A button that asks before it deletes by changing its own words: the first press asks, a second
//! one deletes.

use std::time::{Duration, Instant};

/// How soon after the first press another one still belongs to it: the second half of a
/// double-click answers nothing.
const DOUBLE: Duration = Duration::from_millis(500);

/// Whether it was pressed once, and when.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Armed(Option<Instant>);

impl Armed {
    /// It was pressed once and asks.
    pub fn on(self) -> bool {
        self.0.is_some()
    }

    /// A press. True when it is the answer.
    pub fn press(&mut self, now: Instant) -> bool {
        match self.0 {
            Some(at) => now.saturating_duration_since(at) >= DOUBLE,
            None => {
                self.0 = Some(now);
                false
            }
        }
    }

    /// Asked long enough ago to be answered.
    #[cfg(test)]
    pub fn asked() -> Self {
        Self(Instant::now().checked_sub(DOUBLE))
    }
}

/// A press on the button of one of many, `id`. True when it is the answer; another one's button
/// asks anew.
pub fn press_for(asked: &mut Option<(String, Armed)>, id: &str, now: Instant) -> bool {
    match asked {
        Some((of, armed)) if of == id => armed.press(now),
        other => {
            let mut armed = Armed::default();
            armed.press(now);
            *other = Some((id.to_owned(), armed));
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_second_half_of_a_double_click_is_no_answer() {
        let mut armed = Armed::default();
        let now = Instant::now();
        assert!(!armed.press(now) && armed.on());
        assert!(!armed.press(now + DOUBLE / 2));
        assert!(armed.press(now + DOUBLE));
    }
}
