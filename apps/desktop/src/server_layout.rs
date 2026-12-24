//! With debug logging on, how a server is laid out: its channel tree and its roles go to the log
//! once you have joined and whenever they change, and the roles' icons into a folder beside the logs.
//! Nobody's name is in either.

use crate::client::Channel;
use crate::icon_downloads::uploaded;
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};
use tsclientlib::data;

pub fn wanted() -> bool {
    crate::diagnostics::debug()
}

#[derive(Default)]
pub struct Recorder {
    channels: String,
    roles: String,
    /// The icons to keep beside the logs once they are here.
    keeping: HashSet<u32>,
}

impl Recorder {
    /// Logs what differs from the last time. Returns the icons not beside the logs yet.
    pub fn record(&mut self, state: &data::Connection, channels: &[Channel]) -> Vec<u32> {
        let tree = tree(channels);
        if tree != self.channels {
            tracing::debug!(target: "flexspeak::layout", server = %state.server.name, count = channels.len(), channels = %tree, "channel tree");
            self.channels = tree;
        }
        let (roles, icons) = roles(state);
        if roles == self.roles {
            return Vec::new();
        }
        let folder = icon_folder(state);
        tracing::debug!(
            target: "flexspeak::layout",
            server = %state.server.name,
            server_roles = state.server_groups.len(),
            channel_roles = state.channel_groups.len(),
            icons = icons.len(),
            folder = ?folder,
            %roles,
            "roles"
        );
        self.roles = roles;
        let Some(folder) = folder else {
            return Vec::new();
        };
        icons
            .into_iter()
            .filter(|icon| uploaded(*icon) && !saved(&folder, *icon) && self.keeping.insert(*icon))
            .collect()
    }

    /// Forgets what was logged and is still to be kept, once debug logging is off. Says whether
    /// there was anything.
    pub fn stop(&mut self) -> bool {
        let any = !self.roles.is_empty() || !self.channels.is_empty();
        *self = Self::default();
        any
    }

    /// Where an icon that has arrived is kept, if it was for the log.
    pub fn keep(&mut self, state: &data::Connection, icon: u32) -> Option<PathBuf> {
        self.keeping
            .remove(&icon)
            .then(|| icon_folder(state))
            .flatten()
    }

    pub fn missing(&mut self, icon: u32, why: &str) {
        if self.keeping.remove(&icon) {
            tracing::debug!(target: "flexspeak::layout", icon, why, "icon not saved");
        }
    }
}

/// Writes an icon beside the logs. For a worker thread.
pub fn save(folder: &Path, icon: u32, bytes: &[u8]) {
    let path = folder.join(format!("icon_{icon}.{}", kind(bytes)));
    match std::fs::create_dir_all(folder).and_then(|()| std::fs::write(&path, bytes)) {
        Ok(()) => {
            tracing::debug!(target: "flexspeak::layout", icon, path = %path.display(), "icon saved");
        }
        Err(error) => {
            tracing::debug!(target: "flexspeak::layout", icon, %error, "icon not saved");
        }
    }
}

/// Every channel in tree order, by its raw name, spacer tag included.
fn tree(channels: &[Channel]) -> String {
    let rows = channels.iter().map(|channel| {
        serde_json::json!({
            "id": channel.id,
            "parent": channel.parent,
            "order": channel.order,
            "depth": channel.depth,
            "name": channel.name,
            "join": format!("{:?}", channel.join_access),
            "password": channel.has_password,
        })
    });
    serde_json::Value::Array(rows.collect()).to_string()
}

/// The server's and the channels' roles in the server's order, and the icons they use.
fn roles(state: &data::Connection) -> (String, Vec<u32>) {
    let mut icons = Vec::new();
    macro_rules! rows {
        ($groups:expr) => {{
            let mut groups: Vec<_> = $groups.values().collect();
            groups.sort_unstable_by_key(|group| (group.sort_id, group.id.0));
            groups
                .into_iter()
                .map(|group| {
                    if group.icon.0 != 0 && !icons.contains(&group.icon.0) {
                        icons.push(group.icon.0);
                    }
                    serde_json::json!({
                        "id": group.id.0,
                        "name": group.name,
                        "type": format!("{:?}", group.group_type),
                        "icon": group.icon.0,
                        "sort": group.sort_id,
                        "name_shown": format!("{:?}", group.naming_mode),
                    })
                })
                .collect::<Vec<_>>()
        }};
    }
    let server = rows!(state.server_groups);
    let channel = rows!(state.channel_groups);
    let roles = serde_json::json!({ "server": server, "channel": channel });
    (roles.to_string(), icons)
}

/// `icons/<server>` in the log folder, the server by its identity.
fn icon_folder(state: &data::Connection) -> Option<PathBuf> {
    Some(
        crate::diagnostics::folder()?
            .join("icons")
            .join(folder_name(&state.server.public_key.get_uid())),
    )
}

/// A uid is base64, whose `/` would be a folder of its own.
pub fn folder_name(uid: &str) -> String {
    uid.trim_end_matches('=')
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect()
}

fn saved(folder: &Path, icon: u32) -> bool {
    KINDS
        .iter()
        .any(|kind| folder.join(format!("icon_{icon}.{kind}")).exists())
}

const KINDS: [&str; 6] = ["png", "gif", "jpg", "svg", "webp", "bin"];

fn kind(bytes: &[u8]) -> &'static str {
    let start = &bytes[..bytes.len().min(512)];
    match start {
        [0x89, b'P', b'N', b'G', ..] => "png",
        [b'G', b'I', b'F', b'8', ..] => "gif",
        [0xff, 0xd8, 0xff, ..] => "jpg",
        [
            b'R',
            b'I',
            b'F',
            b'F',
            _,
            _,
            _,
            _,
            b'W',
            b'E',
            b'B',
            b'P',
            ..,
        ] => "webp",
        _ if start.windows(4).any(|word| word == b"<svg") => "svg",
        _ => "bin",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tree_keeps_raw_names_and_leaves_people_out() {
        let member = crate::client::Member {
            name: "Somebody".into(),
            ..Default::default()
        };
        let text = tree(&[Channel {
            id: 7,
            name: "[cspacer3]Games".into(),
            members: vec![member],
            ..Default::default()
        }]);
        assert!(text.contains("[cspacer3]Games"));
        assert!(!text.contains("Somebody"));
    }

    #[test]
    fn icons_are_named_by_what_they_are() {
        assert_eq!(kind(b"\x89PNG\r\n"), "png");
        assert_eq!(kind(b"GIF89a"), "gif");
        assert_eq!(kind(b"<?xml version=\"1.0\"?><svg>"), "svg");
        assert_eq!(kind(b""), "bin");
        assert_eq!(folder_name("ab/c+d="), "ab_c_d");
    }
}
