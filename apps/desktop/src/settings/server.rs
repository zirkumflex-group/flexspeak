//! A saved server.

use serde::{Deserialize, Serialize};

/// A saved server: an optional name to show, and the address to connect to.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct Server {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
    pub address: String,
    /// Connect when Flexspeak opens.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub auto_connect: bool,
    /// The password, when you chose to remember it, sealed by `crate::secret` (DPAPI on
    /// Windows); empty when it isn't remembered.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub password: String,
    /// The channel to join on connecting, instead of the one the server puts you in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_channel: Option<DefaultChannel>,
    /// The id of the identity to connect with (`crate::identities`); empty for Flexspeak's own.
    /// Stays on this computer, as the identity does.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub identity: String,
    /// You said that you haven't used TeamSpeak there, or went back to Flexspeak's own identity,
    /// so it isn't asked again (`crate::identity_app`). Stays on this computer, as the identity
    /// does.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub new_there: bool,
    /// What you are called there; empty for the nickname you have everywhere.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub nickname: String,
    /// What the server called itself when you were last on it, to know it by while you aren't.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub own_name: String,
    /// The picture chosen for it: a file in this computer's `crate::server_icons` folder. Empty
    /// for the one Flexspeak knows it by, or its initials.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub icon: String,
    /// Settings > Extras: the chat takes the place of the stage there (`crate::large_chat`).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub large_chat: bool,
}

/// A saved server's channel to join on connecting: the server's ID for it, and the name it
/// had when it was chosen, to show while disconnected.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct DefaultChannel {
    pub id: u64,
    pub name: String,
}

/// The identity a server that is added starts with: the one more than half of the others use.
/// Where no single one is usual it is Flexspeak's own, which tells the server nothing about you.
pub fn usual_identity(servers: &[Server]) -> String {
    let usual = servers.iter().find(|server| {
        let using = servers
            .iter()
            .filter(|other| other.identity == server.identity);
        using.count() * 2 > servers.len()
    });
    usual
        .map(|server| server.identity.clone())
        .unwrap_or_default()
}

impl Server {
    pub fn new(address: impl Into<String>) -> Self {
        Self {
            name: String::new(),
            address: address.into(),
            auto_connect: false,
            password: String::new(),
            default_channel: None,
            identity: String::new(),
            new_there: false,
            nickname: String::new(),
            own_name: String::new(),
            icon: String::new(),
            large_chat: false,
        }
    }

    /// The nickname that is this server's alone, if it has one.
    pub fn own_nickname(&self) -> Option<&str> {
        Some(self.nickname.trim()).filter(|nickname| !nickname.is_empty())
    }

    /// The name you gave it, else what it calls itself, else its address.
    pub fn title(&self) -> &str {
        [&self.name, &self.own_name]
            .into_iter()
            .map(|name| name.trim())
            .find(|name| !name.is_empty())
            .unwrap_or(&self.address)
    }

    /// What it calls itself, where the name you gave it hides that.
    pub fn also_called(&self) -> Option<&str> {
        also_called(&self.name, &self.own_name)
    }

    /// The line under its title: what else it is known by, down to its address.
    pub fn subtitle(&self) -> Option<String> {
        match self.also_called() {
            Some(own) => Some(format!("{own} · {}", self.address)),
            None => (self.title() != self.address).then(|| self.address.clone()),
        }
    }
}

/// The name a server has for itself, unless the one given to it is empty or the same.
pub fn also_called<'a>(given: &str, own: &'a str) -> Option<&'a str> {
    let (given, own) = (given.trim(), own.trim());
    (!given.is_empty() && !own.is_empty() && !given.eq_ignore_ascii_case(own)).then_some(own)
}
