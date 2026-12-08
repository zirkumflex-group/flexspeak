//! The TeamSpeak server whose channel chat the backend keeps, as its WebQuery describes it: who
//! is connected and in which channel, and the server's own uid. [`Presence`] keeps the answers
//! for a moment, so a burst of calls asks the server once.

use std::{collections::HashMap, future::Future, pin::Pin, sync::Arc, time::Duration};

use serde_json::{Map, Value};

use crate::config;

/// Someone connected to the server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Client {
    /// Their uid as the server shows it.
    pub uid: String,
    /// Their name now.
    pub name: String,
    /// The channel they are in.
    pub channel: u64,
}

/// The answer to a question put to the server, once it comes.
pub type Asked<'a, T> = Pin<Box<dyn Future<Output = Result<T, String>> + Send + 'a>>;

/// A TeamSpeak server to ask. [`WebQuery`] asks a real one; tests bring their own.
pub trait TeamSpeak: Send + Sync {
    /// The server's own uid, as TeamSpeak 6 writes it.
    fn server_uid(&self) -> Asked<'_, String>;
    /// Everyone connected now, query clients included.
    fn clients(&self) -> Asked<'_, Vec<Client>>;
}

/// A TeamSpeak 6 server's WebQuery, over the network or a Unix socket. It needs an API key
/// with the read scope (`clientlist` and `whoami`), sent here or added by a proxy.
pub struct WebQuery {
    http: reqwest::Client,
    base: String,
    key: Option<String>,
}

impl WebQuery {
    pub fn new(config: &config::WebQuery) -> Result<Self, String> {
        let builder = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(3))
            .timeout(Duration::from_secs(5))
            .no_proxy();
        #[cfg(unix)]
        let builder = match &config.socket {
            Some(socket) => builder.unix_socket(socket.clone()),
            None => builder,
        };
        let http = builder
            .build()
            .map_err(|e| format!("could not set up asking the WebQuery: {e}"))?;
        Ok(Self {
            http,
            base: config.url.as_str().trim_end_matches('/').to_string(),
            key: config.key.clone(),
        })
    }

    /// One command's rows. A refused command is answered with HTTP 200 too, its own status
    /// code in the body, so that code decides.
    async fn ask(&self, command: &str) -> Result<Vec<Map<String, Value>>, String> {
        let name = command.split('?').next().unwrap_or(command);
        let mut request = self.http.get(format!("{}/{command}", self.base));
        if let Some(key) = &self.key {
            request = request.header("x-api-key", key);
        }
        let response = request
            .send()
            .await
            .map_err(|e| format!("{name}: the WebQuery can't be reached: {e}"))?;
        let status = response.status();
        let body: Value = response
            .json()
            .await
            .map_err(|e| format!("{name}: the WebQuery answered {status} without JSON: {e}"))?;
        match number(&body["status"]["code"]) {
            Some(0) => {}
            // "database empty result set": nothing to list.
            Some(1281) => return Ok(Vec::new()),
            code => {
                return Err(format!(
                    "{name}: the WebQuery answered {status}, code {code:?}: {}",
                    body["status"]["message"].as_str().unwrap_or("no message")
                ));
            }
        }
        Ok(body["body"]
            .as_array()
            .map(|rows| {
                rows.iter()
                    .filter_map(|row| row.as_object().cloned())
                    .collect()
            })
            .unwrap_or_default())
    }
}

/// A number, which the WebQuery writes as text.
fn number(value: &Value) -> Option<i64> {
    match value {
        Value::Number(n) => n.as_i64(),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

fn text(row: &Map<String, Value>, field: &str) -> Option<String> {
    match row.get(field)? {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

impl TeamSpeak for WebQuery {
    fn server_uid(&self) -> Asked<'_, String> {
        Box::pin(async move {
            // whoami, not serverinfo: it carries the uid and needs only the read scope.
            let rows = self.ask("whoami").await?;
            rows.first()
                .and_then(|row| text(row, "virtualserver_unique_identifier"))
                .filter(|uid| !uid.is_empty())
                .ok_or_else(|| "whoami: the WebQuery named no server".to_string())
        })
    }

    fn clients(&self) -> Asked<'_, Vec<Client>> {
        Box::pin(async move {
            let rows = self.ask("clientlist?-uid").await?;
            Ok(rows
                .iter()
                .filter_map(|row| {
                    Some(Client {
                        uid: text(row, "client_unique_identifier")?,
                        name: text(row, "client_nickname").unwrap_or_default(),
                        channel: number(row.get("cid")?)?.try_into().ok()?,
                    })
                })
                .collect())
        })
    }
}

/// How long a client list answers for, in seconds.
pub const FRESH: i64 = 2;
/// How long the server's own uid is taken as known before asking again, in seconds.
const UID_FRESH: i64 = 3600;
/// How long someone counts as having been in a channel after the last list that showed them
/// there, in seconds: as long as an app may still send a line said there.
pub const LATELY: i64 = (flexspeak_api::CHAT_SAVE_WITHIN_MS / 1000) as i64;

/// What the server said last, and who it listed where lately.
pub struct Presence {
    server: Arc<dyn TeamSpeak>,
    /// Held while the server is asked, so a call arriving meanwhile waits for that answer
    /// instead of asking again.
    seen: tokio::sync::Mutex<Seen>,
}

#[derive(Default)]
struct Seen {
    uid: Option<(String, i64)>,
    /// When the client list was last asked for.
    listed: Option<i64>,
    /// Who was listed where in the last [`LATELY`] seconds: by uid and channel, their name and
    /// when they were last listed there.
    lately: HashMap<(String, u64), (String, i64)>,
}

impl Presence {
    pub fn new(server: Arc<dyn TeamSpeak>) -> Self {
        Self {
            server,
            seen: tokio::sync::Mutex::default(),
        }
    }

    /// The server's own uid.
    pub async fn server_uid(&self, now: i64) -> Result<String, String> {
        let mut seen = self.seen.lock().await;
        if let Some((uid, at)) = &seen.uid
            && now - at < UID_FRESH
        {
            return Ok(uid.clone());
        }
        let uid = self.server.server_uid().await?;
        seen.uid = Some((uid.clone(), now));
        Ok(uid)
    }

    /// Whether one of `uids` was listed in `channel` within `within` seconds (at least
    /// [`FRESH`]). A list too old to say is asked for again, and so is one that doesn't show
    /// them, unless it was just asked for: an app asks right after joining, when an earlier
    /// list still has it elsewhere.
    pub async fn listed(
        &self,
        uids: &[String],
        channel: u64,
        now: i64,
        within: i64,
    ) -> Result<bool, String> {
        let within = within.max(FRESH);
        let there = |seen: &Seen| {
            uids.iter().any(|uid| {
                seen.lately
                    .get(&(uid.clone(), channel))
                    .is_some_and(|(_, at)| now - at <= within)
            })
        };
        let mut seen = self.seen.lock().await;
        let asked = self.list(&mut seen, now, false).await?;
        if there(&seen) || asked {
            return Ok(there(&seen));
        }
        self.list(&mut seen, now, true).await?;
        Ok(there(&seen))
    }

    /// The writers of lines said in `channel`, each `(uid, name)` as an app saw them: found by
    /// uid, or by name when the app didn't know the uid, among those listed there in the last
    /// [`LATELY`] seconds. Each comes back as the server gives them, or as `None` if they
    /// weren't there.
    pub async fn writers(
        &self,
        wanted: &[(&str, &str)],
        channel: u64,
        now: i64,
    ) -> Result<Vec<Option<(String, String)>>, String> {
        let find = |seen: &Seen| -> Vec<Option<(String, String)>> {
            wanted
                .iter()
                .map(|(uid, name)| {
                    let recent = |at: &i64| now - at <= LATELY;
                    if !uid.is_empty() {
                        return seen
                            .lately
                            .get(&(uid.to_string(), channel))
                            .filter(|(_, at)| recent(at))
                            .map(|(name, _)| (uid.to_string(), name.clone()));
                    }
                    seen.lately
                        .iter()
                        .filter(|((_, listed), (listed_name, at))| {
                            *listed == channel && listed_name == name && recent(at)
                        })
                        .max_by_key(|(_, (_, at))| *at)
                        .map(|((uid, _), (name, _))| (uid.clone(), name.clone()))
                })
                .collect()
        };
        let mut seen = self.seen.lock().await;
        let asked = self.list(&mut seen, now, false).await?;
        let found = find(&seen);
        if asked || found.iter().all(Option::is_some) {
            return Ok(found);
        }
        self.list(&mut seen, now, true).await?;
        Ok(find(&seen))
    }

    /// Asks for the client list if `again`, or if the last one is older than [`FRESH`], and
    /// answers whether it asked.
    async fn list(&self, seen: &mut Seen, now: i64, again: bool) -> Result<bool, String> {
        if !again && seen.listed.is_some_and(|at| now - at < FRESH) {
            return Ok(false);
        }
        let clients = self.server.clients().await?;
        seen.lately.retain(|_, (_, at)| now - *at <= LATELY);
        for client in clients {
            seen.lately
                .insert((client.uid, client.channel), (client.name, now));
        }
        seen.listed = Some(now);
        Ok(true)
    }
}
