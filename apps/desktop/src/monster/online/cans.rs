//! Cans on their way to the account: opened, sent again after no answer, and brought over.

use std::collections::HashSet;

use super::super::{Can, Notice, Tracker, api, flavours};
use super::{CLOCKS_APART, Effect, SAME_CAN, can_key};

/// A can sent to the server that it hasn't answered for. It may have it all the same.
#[derive(Debug, Clone)]
pub struct Unanswered {
    can: api::AddCan,
    /// When it was sent, the first time and the last, in Unix seconds.
    first: i64,
    last: i64,
    /// The number of the newest can before it, if the collection was known.
    newest: Option<i64>,
}

impl Unanswered {
    /// Whether this can from the server is the one that was sent.
    fn is(&self, can: &Can) -> bool {
        can.flavour == self.can.flavour
            && can.at >= self.first - CLOCKS_APART
            && self.newest.is_none_or(|newest| can.id > newest)
    }
}

impl Tracker {
    /// Sends the cans kept on this computer to an account that has none from a computer yet,
    /// unless they are on their way.
    pub(super) fn import(&mut self) -> Option<Effect> {
        let wanted = !self.off && self.me.as_ref().is_some_and(|me| !me.imported);
        if !wanted || self.importing || self.local.is_empty() {
            return None;
        }
        self.importing = true;
        let cans = self.local.iter().map(|can| api::ImportedCan {
            flavour: can.flavour.clone(),
            at: can.at,
            rarity: can.rarity,
            seed: can.seed,
        });
        Some(Effect::Import(api::Import {
            cans: cans.collect(),
        }))
    }

    /// Records a can of this flavour on the server, tapped at `now` (Unix seconds). Taps wait
    /// while a card opens or another can is on its way, so a double tap adds one.
    pub fn add_online(&mut self, flavour: usize, now: i64) -> Vec<Effect> {
        let Some(flavour) = flavours().get(flavour) else {
            return Vec::new();
        };
        if self.session.is_none() || self.adding || self.loading || self.reveal.is_some() {
            return Vec::new();
        }
        self.adding = true;
        vec![Effect::Add(self.can_to_send(flavour.id, now))]
    }

    /// The can a tap on this flavour sends. After one that got no answer it is the same can
    /// again, under its old key, so a server that has it already doesn't count it twice. The
    /// last of `unanswered` is the one on its way.
    fn can_to_send(&mut self, flavour: &str, now: i64) -> api::AddCan {
        let earlier = |sent: &Unanswered| sent.can.flavour == flavour;
        let earlier = self.unanswered.iter().position(earlier);
        let sent = match earlier.map(|n| self.unanswered.remove(n)) {
            Some(sent) if now - sent.last < SAME_CAN => Unanswered { last: now, ..sent },
            _ => Unanswered {
                can: api::AddCan {
                    flavour: flavour.to_owned(),
                    key: can_key(),
                },
                first: now,
                last: now,
                newest: self
                    .cans_known
                    .then(|| self.cans.iter().map(|can| can.id).max().unwrap_or(0)),
            },
        };
        let can = sent.can.clone();
        self.unanswered.push(sent);
        can
    }

    /// Cans that got no answer and are in the collection were added after all. The newest gets
    /// its card opened, unless there is something else to see.
    pub(super) fn find_unanswered(&mut self) {
        let on_its_way = self.adding.then(|| self.unanswered.pop()).flatten();
        let mut found = None;
        self.unanswered.retain(|sent| {
            let can = self.cans.iter().rev().find(|can| sent.is(can));
            found = can.map(Can::identity).or(found.take());
            can.is_none()
        });
        let free = on_its_way.is_none() && self.reveal.is_none();
        self.unanswered.extend(on_its_way);
        if let Some(identity) = found.filter(|_| free) {
            self.added(identity);
        }
    }

    /// This can was just added: it is the one shown, and its card is to be opened.
    pub(super) fn added(&mut self, identity: String) {
        let can = self.cans.iter().find(|can| can.identity() == identity);
        self.notice = can.map(|can| Notice::Added(can.rarity));
        self.selected = Some(identity);
        self.fresh = true;
    }

    pub(super) fn imported(&mut self) {
        if let Some(me) = &mut self.me {
            me.imported = true;
        }
    }

    /// Whether the account has every can kept on this computer, from an import that finished
    /// before or whose answer got lost.
    pub(super) fn has_local(&self) -> bool {
        if self.local.is_empty() {
            return false;
        }
        let card = |can: &Can| (can.at, can.seed, can.rarity.index(), can.flavour.clone());
        let known: HashSet<_> = self.cans.iter().map(card).collect();
        self.local.iter().all(|can| known.contains(&card(can)))
    }
}
