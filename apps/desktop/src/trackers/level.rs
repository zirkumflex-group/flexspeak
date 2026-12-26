//! How much of a substance is in someone's body over time, estimated from when they took it.
//! Every entry counts as one helping: it is taken over some minutes, the body takes it up at a
//! rate of its own, and clears it by half-life all the while.

/// A substance, as it comes in one entry and as the body handles it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Substance {
    /// What one entry holds.
    pub mg: f64,
    /// How long one takes to take, such as a can to drink.
    pub taken_over_minutes: u32,
    /// How fast what was taken gets into the blood, as a rate per hour.
    pub absorbed_per_hour: f64,
    /// How long the body takes to clear half of it.
    pub half_life_hours: f64,
}

impl Substance {
    /// Milligrams in the body at `at`, for entries begun at these times, in Unix seconds. It may
    /// be ahead of now: no further ones are assumed.
    pub fn level(&self, begun: &[i64], at: i64) -> f64 {
        begun
            .iter()
            .map(|begun| self.of_one((at - begun) as f64))
            .sum()
    }

    /// What one entry leaves in the blood `seconds` after it was begun, in mg. It arrives at a
    /// steady rate while it is taken, and is taken up and cleared from the first moment on.
    fn of_one(&self, seconds: f64) -> f64 {
        if seconds <= 0.0 {
            return 0.0;
        }
        let leaving = std::f64::consts::LN_2 / (self.half_life_hours * 3600.0);
        let absorbing = self.absorbed_per_hour / 3600.0;
        let taking = f64::from(self.taken_over_minutes) * 60.0;
        let rate = self.mg / taking;
        // Still to be taken up, and in the blood, at the last of it, or now if it isn't over.
        let taken_for = seconds.min(taking);
        let (gone, taken) = ((-leaving * taken_for).exp(), (-absorbing * taken_for).exp());
        let waiting = rate / absorbing * (1.0 - taken);
        let blood = rate * ((1.0 - gone) / leaving - (taken - gone) / (leaving - absorbing));
        // From there what waits only gets less, on its way into blood that only clears.
        let since = seconds - taken_for;
        let (gone, taken) = ((-leaving * since).exp(), (-absorbing * since).exp());
        blood * gone + waiting * absorbing / (absorbing - leaving) * (gone - taken)
    }

    /// When the level next falls under `mg`, looking on from `from`; `None` if it is under it
    /// and stays there. An entry still being taken or taken up is on its way up, so the fall is
    /// looked for on the far side of the top the entries so far lead to.
    pub fn falls_below(&self, begun: &[i64], mg: f64, from: i64) -> Option<i64> {
        if mg <= 0.0 {
            return None;
        }
        let level = |at| self.level(begun, at);
        let over = i64::from(self.taken_over_minutes) * 60;
        let taken = begun.iter().map(|begun| begun + over).max()?;
        // Once the last one is over the level has one top and falls from it for good. After
        // twelve times the time it is taken up in, nothing waits any more: the top is before.
        let all_in = (12.0 / self.absorbed_per_hour * 3600.0).ceil() as i64;
        let (mut low, mut high) = (taken, taken + all_in);
        while high - low > 2 {
            let (a, b) = (low + (high - low) / 3, high - (high - low) / 3);
            if level(a) < level(b) {
                low = a;
            } else {
                high = b;
            }
        }
        let top = (low..=high).max_by(|a, b| level(*a).total_cmp(&level(*b)))?;
        let start = from.max(top);
        if level(start) < mg {
            return None;
        }
        // The first second under it, between a moment over it and one under it.
        let half_life = (self.half_life_hours * 3600.0).ceil() as i64;
        let (mut over, mut under) = (start, start + half_life);
        while level(under) >= mg {
            (over, under) = (under, under + half_life);
        }
        while under - over > 1 {
            let middle = over + (under - over) / 2;
            if level(middle) >= mg {
                over = middle;
            } else {
                under = middle;
            }
        }
        Some(under)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Quick in, quick out, unlike a can.
    const QUICK: Substance = Substance {
        mg: 1.0,
        taken_over_minutes: 6,
        absorbed_per_hour: 60.0,
        half_life_hours: 2.0,
    };

    #[test]
    fn nothing_is_lost_on_the_way_in() {
        // All that is taken leaves again: the area under the curve is the amount over the rate.
        let leaving = std::f64::consts::LN_2 / (QUICK.half_life_hours * 3600.0);
        let area: f64 = (0..48 * 3600)
            .map(|second| QUICK.of_one(f64::from(second)))
            .sum();
        assert!((area * leaving - QUICK.mg).abs() < 0.001, "{area}");
        assert_eq!(QUICK.of_one(-1.0), 0.0);
    }

    #[test]
    fn a_level_falls_from_its_top_whatever_the_substance() {
        let hour = 3600;
        let top = QUICK.level(&[0], 10 * 60);
        assert!(top > 0.9 && top < 1.0, "{top}");
        let at = QUICK.falls_below(&[0], top / 2.0, 0).unwrap();
        assert!((at - 2 * hour).abs() < 20 * 60, "{at}");
        // Another one before then keeps it up for longer.
        let later = QUICK.falls_below(&[0, hour], top / 2.0, 0).unwrap();
        assert!(later > at + hour, "{later}");
        assert_eq!(QUICK.falls_below(&[0], 2.0, 0), None);
        assert_eq!(QUICK.falls_below(&[], 0.5, 0), None);
    }
}
