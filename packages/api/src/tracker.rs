//! Trackers: what the app keeps count of for people, an entry at a time. Each has a list of what
//! an entry can be, the flavours of a can for Monster. The list is built into the app and the
//! backend, and the backend can add to it and correct it without a new version of either: the
//! app asks for the whole list and keeps it for the next launch.

use serde::{Deserialize, Serialize};

use crate::monster;

/// Something the app keeps count of.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Tracker {
    Monster,
}

impl Tracker {
    pub const ALL: [Self; 1] = [Self::Monster];

    /// Its name in an address, in the database and in a command. Never changes once shipped.
    pub fn id(self) -> &'static str {
        match self {
            Self::Monster => "monster",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|tracker| tracker.id() == id)
    }

    /// The list as this build has it.
    pub fn built_in(self) -> Vec<Item> {
        match self {
            Self::Monster => monster::FLAVOURS.iter().map(Item::from).collect(),
        }
    }
}

/// One thing an entry can be, as the list has it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Item {
    /// What entries are saved under; never changes once someone has one.
    pub id: String,
    pub name: String,
    /// The group it is listed in.
    pub line: String,
    /// Dark base, main colour, highlight, second colour (sRGB).
    pub palette: [u32; 4],
    /// Other names it goes by, which a search finds it by too.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub aliases: Vec<String>,
}

/// The answer to `GET /v1/trackers/{tracker}/items`: everything an entry can be, in the order
/// it is offered.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Items {
    pub items: Vec<Item>,
}

/// The longest an id, a name and a line can be, and how many other names an item can have.
const ID_MAX: usize = 40;
const NAME_MAX: usize = 60;
const ALIASES_MAX: usize = 12;

impl Item {
    /// Whether the item can be shown at all: an id of small letters, digits and dashes, names
    /// that are there and fit, and colours that are ones.
    pub fn check(&self) -> Result<(), String> {
        let plain = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-';
        if self.id.is_empty() || self.id.len() > ID_MAX || !self.id.chars().all(plain) {
            return Err(format!(
                "An id is 1 to {ID_MAX} small letters, digits and dashes, not {:?}.",
                self.id
            ));
        }
        if self.aliases.len() > ALIASES_MAX {
            return Err(format!("An item has at most {ALIASES_MAX} other names."));
        }
        for name in [&self.name, &self.line].into_iter().chain(&self.aliases) {
            let fits = (1..=NAME_MAX).contains(&name.chars().count());
            if !fits || name.trim() != name || name.chars().any(char::is_control) {
                return Err(format!(
                    "A name is 1 to {NAME_MAX} characters without spaces around it, not {name:?}."
                ));
            }
        }
        if let Some(color) = self.palette.iter().find(|color| **color > 0xff_ffff) {
            return Err(format!("{color:#x} isn't a colour."));
        }
        Ok(())
    }

    /// Whether the item can go on this list, in the place of the one with its id if there is
    /// one: it is in a line the list has, and neither its name nor another's is among the names
    /// of the other. Two may share one of their other names.
    pub fn check_on(&self, list: &[Self]) -> Result<(), String> {
        self.check()?;
        let mut lines: Vec<&str> = Vec::new();
        for item in list {
            if !lines.contains(&item.line.as_str()) {
                lines.push(&item.line);
            }
        }
        if !lines.contains(&self.line.as_str()) {
            return Err(format!(
                "There's no line {:?}. There is {}.",
                self.line,
                lines.join(", ")
            ));
        }
        for other in list.iter().filter(|other| other.id != self.id) {
            if self.goes_by(&other.name) || other.goes_by(&self.name) {
                return Err(format!("{} ({}) goes by that name.", other.name, other.id));
            }
        }
        Ok(())
    }

    fn goes_by(&self, name: &str) -> bool {
        std::iter::once(&self.name)
            .chain(&self.aliases)
            .any(|own| own.to_lowercase() == name.to_lowercase())
    }
}

/// The list with these in it: each in the place of the one with its id, or at the end.
/// Everything that was there keeps its place.
pub fn merge(mut list: Vec<Item>, items: impl IntoIterator<Item = Item>) -> Vec<Item> {
    for item in items {
        match list.iter_mut().find(|known| known.id == item.id) {
            Some(known) => *known = item,
            None => list.push(item),
        }
    }
    list
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: &str, name: &str, line: &str) -> Item {
        Item {
            id: id.into(),
            name: name.into(),
            line: line.into(),
            palette: [0, 1, 2, 0xff_ffff],
            aliases: Vec::new(),
        }
    }

    #[test]
    fn every_built_in_item_would_be_taken_and_goes_by_its_own_names() {
        for tracker in Tracker::ALL {
            assert_eq!(Tracker::from_id(tracker.id()), Some(tracker));
            let list = tracker.built_in();
            for item in &list {
                assert_eq!(item.check_on(&list), Ok(()), "{}", item.id);
            }
            let ids: std::collections::HashSet<_> = list.iter().map(|item| &item.id).collect();
            assert_eq!(ids.len(), list.len());
        }
        assert_eq!(Tracker::from_id("Monster"), None);
    }

    #[test]
    fn an_item_that_wouldnt_show_is_refused() {
        let list = Tracker::Monster.built_in();
        assert_eq!(
            item("ultra-teal", "Ultra Teal", "Ultra").check_on(&list),
            Ok(())
        );
        for (wrong, why) in [
            (item("Ultra Teal", "Ultra Teal", "Ultra"), "an id"),
            (item("", "Ultra Teal", "Ultra"), "no id"),
            (item("ultra-teal", " ", "Ultra"), "a blank name"),
            (item("ultra-teal", "Ultra\nTeal", "Ultra"), "a line break"),
            (item("ultra-teal", "Ultra Teal", "Soda"), "an unknown line"),
            (item("ultra-teal", "mango loco", "Ultra"), "a taken name"),
            (
                item("ultra-teal", "Valentino Rossi", "Ultra"),
                "a taken alias",
            ),
        ] {
            assert!(wrong.check_on(&list).is_err(), "{why}");
        }
        let mut loud = item("ultra-teal", "Ultra Teal", "Ultra");
        loud.palette[1] = 0x0100_0000;
        assert!(loud.check().is_err());
        // Correcting one leaves it its own name.
        assert_eq!(
            item("mango-loco", "Mango Loco", "Juice").check_on(&list),
            Ok(())
        );
    }

    #[test]
    fn a_list_grows_at_its_end_and_is_corrected_in_place() {
        let list = vec![item("a", "A", "L"), item("b", "B", "L")];
        let merged = merge(list, [item("c", "C", "L"), item("a", "A again", "L")]);
        let names: Vec<_> = merged.iter().map(|item| item.name.as_str()).collect();
        assert_eq!(names, ["A again", "B", "C"]);
    }
}
