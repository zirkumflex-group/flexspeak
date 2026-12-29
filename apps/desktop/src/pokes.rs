//! The pokes that wait for you on one server: who poked you, what they said, and what you are
//! writing back on their card (`ui::notices`).

use std::collections::BTreeMap;
use std::ops::Deref;

/// As many wait at once; the conversation keeps every one.
const MOST: usize = 10;

/// A poke someone sent you.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Poke {
    pub from: String,
    /// What their private conversation is filed under (`client::chat_key`), for a reply.
    pub key: String,
    pub message: String,
}

/// Those that wait, oldest first.
#[derive(Debug, Default)]
pub struct Pokes {
    waiting: Vec<Poke>,
    /// Whose card has the field to reply in, once you have picked it or written there.
    to: Option<String>,
    /// What you have written so far, by whom it is for.
    drafts: BTreeMap<String, String>,
}

impl Deref for Pokes {
    type Target = [Poke];

    fn deref(&self) -> &[Poke] {
        &self.waiting
    }
}

impl Pokes {
    pub fn push(&mut self, poke: Poke) {
        if self.waiting.len() >= MOST {
            // The card you may be writing on goes last.
            let to = self.to();
            let oldest = self.waiting.iter().position(|old| Some(&*old.key) != to);
            self.waiting.remove(oldest.unwrap_or(0));
        }
        self.waiting.push(poke);
    }

    /// Everybody who poked you, by when they first did, each with all their pokes.
    pub fn people(&self) -> Vec<Vec<&Poke>> {
        let mut people: Vec<Vec<&Poke>> = Vec::new();
        for poke in &self.waiting {
            match people.iter_mut().find(|theirs| theirs[0].key == poke.key) {
                Some(theirs) => theirs.push(poke),
                None => people.push(vec![poke]),
            }
        }
        people
    }

    /// Whose card has the field: the first one's until you pick another.
    pub fn to(&self) -> Option<&str> {
        let picked = self.to.as_deref().filter(|key| self.has(key));
        picked.or_else(|| self.waiting.first().map(|poke| &*poke.key))
    }

    pub fn has(&self, key: &str) -> bool {
        self.waiting.iter().any(|poke| poke.key == key)
    }

    /// Moves the field to somebody's card.
    pub fn reply_to(&mut self, key: &str) {
        if self.has(key) {
            self.to = Some(key.to_owned());
        }
    }

    /// Puts somebody's card before the others.
    pub fn bring_forward(&mut self, key: &str) {
        self.waiting.sort_by_key(|poke| poke.key != key);
        self.reply_to(key);
    }

    /// What stands in the field.
    pub fn draft(&self) -> &str {
        let draft = self.to().and_then(|key| self.drafts.get(key));
        draft.map_or("", String::as_str)
    }

    /// What you have written on somebody's card.
    pub fn written(&self, key: &str) -> &str {
        self.drafts.get(key).map_or("", String::as_str)
    }

    /// Changes what stands in the field, which stays on that card from now on.
    pub fn write(&mut self, text: String) {
        if let Some(key) = self.to().map(str::to_owned) {
            self.drafts.insert(key.clone(), text);
            self.to = Some(key);
        }
    }

    /// Takes somebody's card away, and hands back what you had written on it.
    pub fn close(&mut self, key: &str) -> String {
        self.waiting.retain(|poke| poke.key != key);
        self.to.take_if(|to| to == key);
        self.drafts.remove(key).unwrap_or_default()
    }

    #[cfg(test)]
    pub fn rename_all(&mut self, name: &str, said: &str) {
        for poke in &mut self.waiting {
            poke.from = name.into();
            poke.message = said.into();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn poked(by: &[(&str, &str)]) -> Pokes {
        let mut pokes = Pokes::default();
        for (key, message) in by {
            pokes.push(Poke {
                from: (*key).into(),
                key: (*key).into(),
                message: (*message).into(),
            });
        }
        pokes
    }

    #[test]
    fn one_persons_pokes_share_a_card_and_close_together() {
        let mut pokes = poked(&[("mara", "hi"), ("theo", ""), ("mara", "raid?")]);
        let people = pokes.people();
        assert_eq!(people.len(), 2);
        let said: Vec<_> = people[0].iter().map(|poke| &*poke.message).collect();
        assert_eq!(said, ["hi", "raid?"]);
        pokes.close("mara");
        assert_eq!(pokes.len(), 1);
        assert_eq!(pokes.to(), Some("theo"));
    }

    #[test]
    fn what_you_write_stays_with_whom_it_is_for() {
        let mut pokes = poked(&[("mara", ""), ("theo", "")]);
        pokes.write("on my".into());
        pokes.bring_forward("theo");
        assert_eq!((pokes.to(), pokes.draft()), (Some("theo"), ""));
        pokes.write("no".into());
        pokes.reply_to("mara");
        assert_eq!(pokes.draft(), "on my");
        assert_eq!(pokes.close("mara"), "on my");
        assert_eq!(pokes.draft(), "no");
    }

    #[test]
    fn a_flood_of_pokes_never_takes_the_card_you_write_on() {
        let mut pokes = poked(&[("mara", "hi")]);
        pokes.write("yes".into());
        for _ in 0..30 {
            pokes.push(Poke {
                from: "Theo".into(),
                key: "theo".into(),
                message: String::new(),
            });
        }
        assert_eq!(pokes.len(), MOST);
        assert_eq!((pokes.to(), pokes.draft()), (Some("mara"), "yes"));
    }
}
