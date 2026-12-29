//! The channel tree and the log below it: what is folded, and what the log is searched for.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::atomic::Ordering;

use crate::{App, settings};

impl App {
    /// Unfolds the channel you are in on the server on screen, and those it is in.
    pub(super) fn unfold_own_channel(&mut self) {
        let session = self.server_mut();
        let Some((own, _)) = session.own_place() else {
            return;
        };
        let mut unfolded = false;
        let mut below = usize::MAX;
        let up = session.state.channels.iter().rev();
        for channel in up.skip_while(|channel| channel.id != own) {
            if channel.depth < below {
                below = channel.depth;
                unfolded |= session.collapsed_channels.remove(&channel.id);
            }
        }
        if unfolded {
            self.save_tree();
        }
    }

    pub(super) fn toggle_section(&mut self, id: u64) {
        let session = self.server_mut();
        if let Some(head) = session.tree(true).heads.get(&id) {
            session.set_section(id, !head.open);
            self.save_tree();
        }
    }

    pub(super) fn show_empty_channels(&mut self, on: bool) {
        let session = self.server_mut();
        for label in session.tree(true).labels {
            if on {
                // Open as they are by themselves: one you can't join a channel of
                // stays as it is.
                session.closed_sections.remove(&label);
            } else {
                session.set_section(label, false);
            }
        }
        self.save_tree();
    }

    /// Whether every channel's people show on the server at `address`, as you left it there.
    pub(super) fn everyone_shows_at(&self, address: &str) -> bool {
        let own_only = |saved: &settings::Settings| saved.own_channel_only.contains(address);
        !self.saved.as_ref().is_some_and(own_only)
    }

    /// Shows every channel's people on the server on screen, or only your own channel's, now and
    /// the next time you connect.
    pub(super) fn toggle_everyone(&mut self) {
        let server = self.server();
        let address = server.address.trim().to_owned();
        let own_only = server.subscribe_all.fetch_xor(true, Ordering::Relaxed);
        if self.loopback || address.is_empty() {
            return;
        }
        self.save_preference(
            move |saved| {
                if own_only {
                    saved.own_channel_only.insert(address);
                } else {
                    saved.own_channel_only.remove(&address);
                }
            },
            "Whose channels show their people applies for now but was not saved",
        );
    }

    /// Stores which channels this server's tree folds away and which of its sections you opened
    /// or closed, for the next time you connect.
    pub(super) fn save_tree(&mut self) {
        if self.loopback {
            return;
        }
        let server = self.server();
        let address = server.address.trim().to_owned();
        // Channels deleted since are dropped as the sets are saved.
        let still = |ids: &HashSet<u64>| -> BTreeSet<u64> {
            let channels = server.state.channels.iter().map(|channel| channel.id);
            channels.filter(|id| ids.contains(id)).collect()
        };
        let folded = still(&server.collapsed_channels);
        let open = still(&server.open_sections);
        let closed = still(&server.closed_sections);
        let as_saved = |sets: &BTreeMap<String, BTreeSet<u64>>, now: &BTreeSet<u64>| {
            sets.get(&address).map_or(now.is_empty(), |set| set == now)
        };
        if address.is_empty()
            || self.saved.as_ref().is_some_and(|saved| {
                as_saved(&saved.collapsed_channels, &folded)
                    && as_saved(&saved.open_sections, &open)
                    && as_saved(&saved.closed_sections, &closed)
            })
        {
            return;
        }
        self.save_preference(
            move |saved| {
                for (sets, now) in [
                    (&mut saved.collapsed_channels, folded),
                    (&mut saved.open_sections, open),
                    (&mut saved.closed_sections, closed),
                ] {
                    if now.is_empty() {
                        sets.remove(&address);
                    } else {
                        sets.insert(address.clone(), now);
                    }
                }
            },
            "The folded channels apply for now but were not saved",
        );
    }

    /// Opens the log at the sidebar's foot or folds it to its line, and keeps that.
    pub(super) fn set_log_open(&mut self, open: bool) {
        if !open {
            self.ui.log_people = false;
            self.ui.log_search.focused = false;
            let log = &mut self.server_mut().log;
            log.searching = false;
            log.clear_filter();
        }
        self.log_pane.collapsed = !open;
        self.save_log();
    }

    pub(super) fn search_log(&mut self, open: bool) {
        let log = &mut self.server_mut().log;
        log.searching = open;
        if !open {
            log.clear_filter();
        }
        self.ui.log_people = false;
        self.ui.log_search.focused = open;
    }

    /// Stores how tall the log stands and whether it is folded, leaving unsaved edits alone.
    pub(super) fn save_log(&mut self) {
        let pane = self.log_pane;
        self.save_preference(
            |saved| saved.log_pane = pane,
            "The log stays so for now but that was not saved",
        );
    }
}
