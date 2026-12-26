//! The flavours there are: those built in, and what the backend has added or corrected since
//! (`flexspeak_api::tracker`). Its list is asked for once a run and kept beside the settings, so
//! the next launch has it from the start.

use std::path::{Path, PathBuf};

use super::{Flavour, OTHER, Rarity, api};
use api::monster::FLAVOURS;
use api::tracker::{Item, Items, merge};

/// What is known of the flavours. A new list never moves one: cards and their shaders go by
/// places in it.
#[derive(Clone, Copy)]
struct Known {
    all: &'static [Flavour],
    /// Whether the backend takes each of them; empty until it has said so. One that a newer app
    /// knows and the backend doesn't yet isn't offered.
    taken: &'static [bool],
}

const BUILT_IN: Known = Known {
    all: FLAVOURS,
    taken: &[],
};

#[cfg(not(test))]
mod place {
    use super::{BUILT_IN, Known};
    use std::sync::{PoisonError, RwLock};

    static KNOWN: RwLock<Known> = RwLock::new(BUILT_IN);

    pub fn get() -> Known {
        *KNOWN.read().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn set(known: Known) {
        *KNOWN.write().unwrap_or_else(PoisonError::into_inner) = known;
    }
}

/// Each test has a list of its own, as they run beside each other.
#[cfg(test)]
mod place {
    use super::{BUILT_IN, Known};
    use std::cell::Cell;

    thread_local!(static KNOWN: Cell<Known> = const { Cell::new(BUILT_IN) });

    pub fn get() -> Known {
        KNOWN.get()
    }

    pub fn set(known: Known) {
        KNOWN.set(known);
    }
}

/// Every flavour there is.
pub fn flavours() -> &'static [Flavour] {
    place::get().all
}

/// Whether a can of the flavour at this place in `flavours()` can be added.
pub fn offered(index: usize) -> bool {
    place::get().taken.get(index).copied().unwrap_or(true)
}

pub fn flavour_by_id(id: &str) -> Option<(usize, &'static Flavour)> {
    flavours().iter().enumerate().find(|(_, f)| f.id == id)
}

/// The place in `flavours()` of the one a saved can names, or of the catch-all if it isn't known
/// here: the list hasn't come yet, or a later build dropped it.
pub fn flavour_index(id: &str) -> usize {
    let place = |id: &str| flavour_by_id(id).map(|(index, _)| index);
    place(id).or_else(|| place(OTHER)).unwrap_or(0)
}

pub fn flavour_or_other(id: &str) -> &'static Flavour {
    &flavours()[flavour_index(id)]
}

/// How many cards a complete collection has: every flavour at every rarity.
pub fn cards() -> usize {
    flavours().len() * Rarity::ALL.len()
}

/// Takes over the backend's list. What it can't show is left out, and one that is no longer on
/// it stays for the cans there are of it.
pub fn take(list: Items) {
    let items: Vec<Item> = (list.items.into_iter())
        .filter(|item| match item.check() {
            Ok(()) => true,
            Err(problem) => {
                tracing::warn!(target: "flexspeak::monster", "a flavour was left out: {problem}");
                false
            }
        })
        .collect();
    if items.is_empty() {
        return;
    }
    let known = place::get();
    let before: Vec<Item> = known.all.iter().map(Item::from).collect();
    let merged = merge(before.clone(), items.iter().cloned());
    let taken: Vec<bool> = (merged.iter())
        .map(|flavour| items.iter().any(|item| item.id == flavour.id))
        .collect();
    let all = if merged == before {
        known.all
    } else {
        let flavours: Vec<Flavour> = merged.into_iter().map(Flavour::from).collect();
        flavours.leak()
    };
    let taken = if known.taken == taken {
        known.taken
    } else {
        taken.leak()
    };
    place::set(Known { all, taken });
}

fn kept(settings: &Path) -> PathBuf {
    settings.with_file_name("monster-flavours.json")
}

/// Takes over the list kept from an earlier run, if there is one.
#[cfg_attr(test, allow(dead_code))]
pub fn read_kept(settings: &Path) {
    let Ok(json) = std::fs::read(kept(settings)) else {
        return;
    };
    match serde_json::from_slice(&json) {
        Ok(list) => take(list),
        Err(error) => {
            tracing::warn!(target: "flexspeak::monster", "the kept flavours can't be read: {error}");
        }
    }
}

/// Keeps the backend's list for the next launch, unless it is the one kept already.
pub fn keep(settings: &Path, list: &Items) {
    let path = kept(settings);
    let Ok(json) = serde_json::to_vec(list) else {
        return;
    };
    if std::fs::read(&path).is_ok_and(|before| before == json) {
        return;
    }
    if let Err(error) = std::fs::write(&path, json) {
        tracing::warn!(target: "flexspeak::monster", "the flavours can't be kept: {error}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: &str, name: &str) -> Item {
        Item {
            id: id.into(),
            name: name.into(),
            line: "Ultra".into(),
            palette: [0, 1, 2, 3],
            aliases: Vec::new(),
        }
    }

    #[test]
    fn a_new_list_adds_and_corrects_and_moves_nothing() {
        let built_in = flavours();
        let (gold, _) = flavour_by_id("ultra-gold").unwrap();
        let cards_before = cards();
        assert!((0..built_in.len()).all(offered));
        assert_eq!(flavour_or_other("ultra-teal").id, OTHER);

        let mut items: Vec<Item> = built_in.iter().map(Item::from).collect();
        // This backend hasn't heard of the first one yet.
        items.remove(0);
        items[gold - 1].name = "Ultra Golden".into();
        items.push(item("ultra-teal", "Ultra Teal"));
        items.push(item("Not An Id", "Ultra Nothing"));
        take(Items { items });

        assert_eq!(flavours().len(), built_in.len() + 1);
        assert_eq!(cards(), cards_before + 5);
        assert_eq!(flavours()[gold].name, "Ultra Golden");
        assert_eq!(flavours()[0], built_in[0]);
        assert!(!offered(0) && offered(1));
        let (teal, _) = flavour_by_id("ultra-teal").unwrap();
        assert_eq!(teal, built_in.len());
        assert!(offered(teal));
        // One nobody knows is still the catch-all, which isn't the last any more.
        assert_eq!(flavours()[flavour_index("discontinued")].id, OTHER);

        // An answer with nothing in it says nothing.
        take(Items::default());
        assert_eq!(flavours().len(), built_in.len() + 1);
    }

    #[test]
    fn the_list_is_there_again_at_the_next_launch() {
        let folder =
            std::env::temp_dir().join(format!("flexspeak-flavours-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let settings = folder.join("settings.json");
        read_kept(&settings);
        assert_eq!(flavours().len(), FLAVOURS.len());
        let mut items: Vec<Item> = FLAVOURS.iter().map(Item::from).collect();
        items.push(item("ultra-teal", "Ultra Teal"));
        keep(&settings, &Items { items });
        read_kept(&settings);
        assert!(flavour_by_id("ultra-teal").is_some());
        std::fs::write(kept(&settings), b"{").unwrap();
        read_kept(&settings);
        assert!(flavour_by_id("ultra-teal").is_some());
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
