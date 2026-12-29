//! What the server says of one person's connection, asked for in parts and put together.

use std::collections::HashMap;
use std::time::Duration;

use tsclientlib::ClientId;

/// What the server tells about one person when asked (`clientgetvariables` and
/// `getconnectioninfo`), as the member menu's Stats page shows it. Anything the server left out
/// stays `None`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MemberStats {
    /// How long they had been connected when the server answered.
    pub online: Option<Duration>,
    /// How long they had been inactive when the server answered.
    pub idle: Option<Duration>,
    /// When the server first saw their identity, in Unix seconds.
    pub first_seen: Option<i64>,
    /// When they last connected, in Unix seconds: on the servers seen so far, for this visit.
    pub last_connected: Option<i64>,
    pub connections: Option<u32>,
    /// Their client's version without its build, and the system it runs on.
    pub version: Option<String>,
    pub platform: Option<String>,
    /// Two letters, as the server reports them.
    pub country: Option<String>,
    pub month_down: Option<u64>,
    pub month_up: Option<u64>,
    /// Both questions are answered or refused, so what is still `None` stays so.
    pub complete: bool,
    /// One of them came to nothing without a word from the server, so asking again can help.
    pub unanswered: bool,
}

/// One of the two questions a Stats page asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum StatsPart {
    /// `clientgetvariables`: history and client.
    Variables,
    /// `getconnectioninfo`: online and idle time.
    Connection,
}

/// Which answers a Stats request has, and which of them carry data rather than a refusal.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct StatsRequest {
    pub(super) variables: Option<bool>,
    pub(super) connection: Option<bool>,
    /// A question never got to the server or back.
    pub(super) lost: bool,
}

impl StatsRequest {
    fn slot(&mut self, part: StatsPart) -> &mut Option<bool> {
        match part {
            StatsPart::Variables => &mut self.variables,
            StatsPart::Connection => &mut self.connection,
        }
    }
    /// The server answered with data.
    pub(super) fn answer(&mut self, part: StatsPart) {
        *self.slot(part) = Some(true);
    }
    /// The server refused; an answer already in stands.
    pub(super) fn mark(&mut self, part: StatsPart) {
        self.slot(part).get_or_insert(false);
    }
    /// The question couldn't be asked, or had no answer in time.
    pub(super) fn lose(&mut self, part: StatsPart) {
        self.lost |= self.unanswered(part);
        self.mark(part);
    }
    pub(super) fn unanswered(&mut self, part: StatsPart) -> bool {
        self.slot(part).is_none()
    }
    pub(super) fn complete(&self) -> bool {
        self.variables.is_some() && self.connection.is_some()
    }
}

/// A Stats page's figures from the book, taking only what this request has had answered, so a
/// connection reading from an earlier poll doesn't pass for a fresh one.
pub(super) fn member_stats(
    client: &tsclientlib::data::Client,
    asked: &StatsRequest,
) -> MemberStats {
    let span = |time: time::Duration| Duration::try_from(time).ok();
    let unix = |at: time::OffsetDateTime| Some(at.unix_timestamp()).filter(|at| *at > 0);
    let mut stats = MemberStats {
        country: Some(client.country_code.trim().to_owned()).filter(|code| !code.is_empty()),
        complete: asked.complete(),
        unanswered: asked.lost,
        ..MemberStats::default()
    };
    if asked.connection == Some(true)
        && let Some(data) = &client.connection_data
    {
        stats.online = data.connected_time.and_then(span);
        stats.idle = span(data.idle_time);
    }
    if asked.variables == Some(true)
        && let Some(data) = &client.optional_data
    {
        stats.first_seen = unix(data.created);
        stats.last_connected = unix(data.last_connected);
        stats.connections = Some(data.connections_total);
        stats.version = Some(version_name(&data.version)).filter(|version| !version.is_empty());
        stats.platform = Some(data.platform.trim().to_owned()).filter(|name| !name.is_empty());
        stats.month_down = Some(data.bytes_downloaded_month);
        stats.month_up = Some(data.bytes_uploaded_month);
    }
    // The signed version every Flexspeak sends reads "3.?.?"; its own build rides in the metadata.
    if let Some(version) = flexspeak_version(&client.metadata) {
        stats.version = Some(version);
    }
    stats
}

/// Ends the wait for one part of a Stats page the server refused or never answered: the page as
/// it is without it, or `None` when that part is in or nobody waits for it. `refused` is whether
/// the server said no.
pub(super) fn stats_without(
    requests: &mut HashMap<ClientId, StatsRequest>,
    id: ClientId,
    part: StatsPart,
    refused: bool,
    state: &tsclientlib::data::Connection,
) -> Option<MemberStats> {
    let asked = requests.get_mut(&id)?;
    if !asked.unanswered(part) {
        return None;
    }
    if refused {
        asked.mark(part);
    } else {
        asked.lose(part);
    }
    let mut stats = state
        .clients
        .get(&id)
        .map(|client| member_stats(client, asked))
        .unwrap_or_default();
    stats.complete = asked.complete();
    stats.unanswered = asked.lost;
    if stats.complete {
        requests.remove(&id);
    }
    Some(stats)
}

/// What Flexspeak puts in `client_meta_data`, so other Flexspeak clients can name its build:
/// "flexspeak/0.1.0+412", or "flexspeak/0.1.0" for a development build.
pub(super) fn own_metadata() -> String {
    let version = env!("CARGO_PKG_VERSION");
    match crate::stamp::build() {
        Some(build) => format!("{METADATA_PREFIX}{version}+{build}"),
        None => format!("{METADATA_PREFIX}{version}"),
    }
}

pub(super) const METADATA_PREFIX: &str = "flexspeak/";

/// The Flexspeak build another client announced in its metadata, as the Stats page shows it:
/// "Flexspeak build 412". Anything else in the field is someone else's.
pub(super) fn flexspeak_version(metadata: &str) -> Option<String> {
    let rest = metadata.trim().strip_prefix(METADATA_PREFIX)?;
    let token: String = rest
        .split_whitespace()
        .next()?
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '+' | '-'))
        .take(32)
        .collect();
    let (version, build) = match token.split_once('+') {
        Some((version, build)) => (version, Some(build).filter(|build| !build.is_empty())),
        None => (token.as_str(), None),
    };
    if version.is_empty() {
        return None;
    }
    Some(match build {
        Some(build) => format!("Flexspeak build {build}"),
        None => format!("Flexspeak {version}"),
    })
}

/// A client version without its build: "6.0.0-beta3 [Build: 1749...]" reads "6.0.0-beta3".
pub(super) fn version_name(version: &str) -> String {
    version
        .split(" [")
        .next()
        .unwrap_or(version)
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(40)
        .collect()
}
