//! Calls to the Flexspeak backend, one async function for each route in the `flexspeak_api`
//! crate. Each answers the contract's type or a [`Problem`]: what the server said
//! went wrong, or one made up here when it couldn't be reached ([`OFFLINE`]).
//!
//! Nothing here decides anything; `monster::Tracker::answer` does, so tests can feed it answers.

// Only the session file, which Windows doesn't keep, needs paths.
#[cfg(not(windows))]
use std::path::{Path, PathBuf};
use std::time::Duration;

use flexspeak_api::monster::Ranking;
pub use flexspeak_api::{
    self as api, AddCan, Can, Cans, Challenge, Collection, Import, Imported, Leaderboard,
    LinkIdentity, LoginFinish, LoginFinished, LoginStart, Me, Polled, Problem, PutSettings,
    SettingsSaved, SyncedSettings, Ticket, UnlinkIdentity, UpdateMe, problem,
};
use flexspeak_api::{
    report::SendReports,
    tracker::Items,
    usage::{AgreeUsage, ReportUsage, Usage, UsageAgreement, UsageReported},
};
use reqwest::{Method, StatusCode, header};
use serde::{Serialize, de::DeserializeOwned};

/// A [`Problem`] code the server never sends: the call didn't reach it, or its answer didn't
/// arrive.
pub const OFFLINE: &str = "offline";

/// Who is asking: the server's address and, once signed in, the session.
#[derive(Debug, Clone)]
pub struct Server {
    base: String,
    session: Option<String>,
}

impl Server {
    pub fn new(base: &str, session: Option<String>) -> Self {
        Self {
            base: base.trim().trim_end_matches('/').to_owned(),
            session,
        }
    }

    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base)
    }

    async fn call<T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        body: Option<&impl Serialize>,
    ) -> Result<T, Problem> {
        let (bytes, _) = self.send(method, path, body).await?;
        parse(path, &bytes)
    }

    /// A call whose answer has no body (204).
    async fn call_empty(
        &self,
        method: Method,
        path: &str,
        body: Option<&impl Serialize>,
    ) -> Result<(), Problem> {
        self.send(method, path, body).await.map(drop)
    }

    /// The answer's body, and the time by the server's clock when it answered, in Unix
    /// milliseconds, if it said.
    async fn send(
        &self,
        method: Method,
        path: &str,
        body: Option<&impl Serialize>,
    ) -> Result<(Vec<u8>, Option<i64>), Problem> {
        let mut request = client()?
            .request(method, self.url(path))
            .header(header::ACCEPT, "application/json")
            .timeout(Duration::from_secs(30));
        if let Some(session) = &self.session {
            request = request.bearer_auth(session);
        }
        if let Some(body) = body {
            let json = serde_json::to_vec(body).map_err(|error| offline(error.to_string()))?;
            request = request
                .header(header::CONTENT_TYPE, "application/json")
                .body(json);
        }
        // Without the address: its query can name a channel and an identity.
        let response = request.send().await.map_err(|error| {
            let error = error.without_url();
            tracing::warn!(
                "The collection server can't be reached for {}: {}",
                route(path),
                describe(&error)
            );
            offline(describe(&error))
        })?;
        let status = response.status();
        let date = response
            .headers()
            .get(header::DATE)
            .and_then(|date| date.to_str().ok())
            .and_then(|date| chrono::DateTime::parse_from_rfc2822(date).ok())
            .map(|date| date.timestamp_millis());
        let bytes = response
            .bytes()
            .await
            .map_err(|error| offline(describe(&error.without_url())))?;
        if status.is_success() {
            Ok((bytes.to_vec(), date))
        } else {
            Err(problem_from(status, &bytes))
        }
    }

    pub async fn login_start(&self, email: &str) -> Result<(), Problem> {
        let body = LoginStart {
            email: email.to_owned(),
        };
        self.call_empty(Method::POST, "/v1/login/start", Some(&body))
            .await
    }

    pub async fn login_finish(&self, email: &str, code: &str) -> Result<LoginFinished, Problem> {
        let body = LoginFinish {
            email: email.to_owned(),
            code: code.to_owned(),
        };
        self.call(Method::POST, "/v1/login/finish", Some(&body))
            .await
    }

    pub async fn login_passkey(&self) -> Result<Ticket, Problem> {
        self.call(Method::POST, "/v1/login/passkey", None::<&()>)
            .await
    }

    pub async fn login_poll(&self, ticket: &str) -> Result<Polled, Problem> {
        let body = Ticket {
            ticket: ticket.to_owned(),
        };
        self.call(Method::POST, "/v1/login/poll", Some(&body)).await
    }

    pub async fn me(&self) -> Result<Me, Problem> {
        self.call(Method::GET, "/v1/me", None::<&()>).await
    }

    pub async fn update_me(&self, change: &UpdateMe) -> Result<Me, Problem> {
        self.call(Method::PATCH, "/v1/me", Some(change)).await
    }

    /// Deletes the account and everything in it.
    pub async fn delete_me(&self) -> Result<(), Problem> {
        self.call_empty(Method::DELETE, "/v1/me", None::<&()>).await
    }

    pub async fn sign_out(&self) -> Result<(), Problem> {
        self.call_empty(Method::DELETE, "/v1/session", None::<&()>)
            .await
    }

    pub async fn challenge(&self) -> Result<Challenge, Problem> {
        self.call(Method::POST, "/v1/identities/challenge", None::<&()>)
            .await
    }

    pub async fn link(&self, link: &LinkIdentity) -> Result<Me, Problem> {
        self.call(Method::POST, "/v1/identities", Some(link)).await
    }

    pub async fn unlink(&self, uid: &str) -> Result<Me, Problem> {
        let body = UnlinkIdentity {
            uid: uid.to_owned(),
        };
        self.call(Method::POST, "/v1/identities/unlink", Some(&body))
            .await
    }

    /// Asks for a challenge, signs it with `identity` and links it, as `source`.
    pub async fn link_identity(
        &self,
        identity: &tsclientlib::Identity,
        source: &str,
    ) -> Result<Me, Problem> {
        let challenge = self.challenge().await?;
        self.link(&link_request(identity, &challenge.challenge, source))
            .await
    }

    /// Whether the server is up, without signing in.
    #[allow(dead_code)]
    pub async fn health(&self) -> Result<(), Problem> {
        self.call_empty(Method::GET, "/health", None::<&()>).await
    }

    pub async fn cans(&self) -> Result<Cans, Problem> {
        self.call(Method::GET, "/v1/cans", None::<&()>).await
    }

    pub async fn add_can(&self, can: &AddCan) -> Result<Can, Problem> {
        self.call(Method::POST, "/v1/cans", Some(can)).await
    }

    pub async fn import(&self, cans: &Import) -> Result<Imported, Problem> {
        self.call(Method::POST, "/v1/cans/import", Some(cans)).await
    }

    pub async fn leaderboard(&self, by: Ranking) -> Result<Leaderboard, Problem> {
        // The query value is the ranking's serde name: its name in lower case.
        let path = format!("/v1/leaderboard?by={}", by.name().to_lowercase());
        self.call(Method::GET, &path, None::<&()>).await
    }

    pub async fn collection(&self, user: i64) -> Result<Collection, Problem> {
        self.call(Method::GET, &format!("/v1/users/{user}/cans"), None::<&()>)
            .await
    }

    /// What can be added to this tracker. A server from before there were lists answers 404.
    pub async fn items(&self, tracker: api::tracker::Tracker) -> Result<Items, Problem> {
        let path = format!("/v1/trackers/{}/items", tracker.id());
        self.call(Method::GET, &path, None::<&()>).await
    }

    /// When the people with these TeamSpeak uids drank their recent cans; whoever is hidden or
    /// has no account is left out.
    pub async fn caffeine(
        &self,
        query: &api::CaffeineQuery,
    ) -> Result<api::CaffeineLevels, Problem> {
        self.call(Method::POST, "/v1/caffeine", Some(query)).await
    }

    /// The TeamSpeak server whose channel history the backend keeps, or `None` when it keeps
    /// none (404).
    pub async fn chat_server(&self) -> Result<Option<api::ChatServer>, Problem> {
        match self.call(Method::GET, "/v1/chat/server", None::<&()>).await {
            Ok(server) => Ok(Some(server)),
            Err(problem) if problem.error == problem::NOT_FOUND => Ok(None),
            Err(problem) => Err(problem),
        }
    }

    /// What the backend keeps of a channel there, oldest first. `identity` is the one you're
    /// connected with, by its uid as the server shows it.
    ///
    /// The lines are dated by this computer's clock, so they compare with lines seen said here:
    /// the backend dates them by its own, and a clock set minutes off would put them out of
    /// order and fail to match.
    pub async fn chat_lines(
        &self,
        channel: u64,
        identity: &str,
    ) -> Result<api::ChatLines, Problem> {
        let path = format!(
            "/v1/chat/lines?channel={channel}&identity={}",
            query_value(identity)
        );
        let (bytes, date) = self.send(Method::GET, &path, None::<&()>).await?;
        let mut lines: api::ChatLines = parse(&path, &bytes)?;
        let ahead = date.map_or(0, |date| {
            clock_ahead(date, chrono::Utc::now().timestamp_millis())
        });
        for line in &mut lines.lines {
            line.at -= ahead;
        }
        Ok(lines)
    }

    /// Lines seen said in a channel there, for the backend to keep.
    pub async fn save_chat_lines(
        &self,
        lines: &api::SaveChatLines,
    ) -> Result<api::ChatSaved, Problem> {
        self.call(Method::POST, "/v1/chat/lines", Some(lines)).await
    }

    /// Room on Zirkumflex Files for a file sent in chat there: where its bytes go, and the
    /// link to post once they're in.
    pub async fn chat_file(&self, file: &api::NewChatFile) -> Result<api::ChatFile, Problem> {
        self.call(Method::POST, "/v1/chat/files", Some(file)).await
    }

    /// Notes that you agreed to usage data being kept in the account.
    pub async fn agree_usage(&self, agree: &AgreeUsage) -> Result<UsageAgreement, Problem> {
        self.call(Method::POST, "/v1/usage/agree", Some(agree))
            .await
    }

    /// Sends days that are over.
    pub async fn report_usage(&self, report: &ReportUsage) -> Result<UsageReported, Problem> {
        self.call(Method::POST, "/v1/usage", Some(report)).await
    }

    /// Everything kept for the account, for the end-to-end test until there is a recap.
    #[cfg_attr(not(test), allow(dead_code))]
    pub async fn usage(&self) -> Result<Usage, Problem> {
        self.call(Method::GET, "/v1/usage", None::<&()>).await
    }

    /// Deletes the usage data and ends the agreement to it.
    pub async fn delete_usage(&self) -> Result<(), Problem> {
        self.call_empty(Method::DELETE, "/v1/usage", None::<&()>)
            .await
    }

    /// Sends what went wrong in earlier runs. Goes without a session: a report isn't tied to an
    /// account.
    pub async fn send_reports(&self, reports: &SendReports) -> Result<(), Problem> {
        self.call_empty(Method::POST, "/v1/reports", Some(reports))
            .await
    }

    /// The account's synced settings, or `None` when none were saved yet (404).
    pub async fn settings(&self) -> Result<Option<SyncedSettings>, Problem> {
        match self.call(Method::GET, "/v1/settings", None::<&()>).await {
            Ok(settings) => Ok(Some(settings)),
            Err(problem) if problem.error == problem::NOT_FOUND => Ok(None),
            Err(problem) => Err(problem),
        }
    }

    /// Saves the settings over version `base`. A 409 here can only mean another computer
    /// saved first, so one without the server's own problem still reads as `conflict`.
    pub async fn put_settings(
        &self,
        base: i64,
        data: serde_json::Value,
    ) -> Result<SettingsSaved, Problem> {
        let body = PutSettings { base, data };
        self.call(Method::PUT, "/v1/settings", Some(&body))
            .await
            .map_err(|problem| {
                if problem.error == problem::TAKEN {
                    Problem {
                        error: problem::CONFLICT.into(),
                        ..problem
                    }
                } else {
                    problem
                }
            })
    }
}

/// What an identity sends to be linked: its public key and its signature over the challenge.
pub fn link_request(
    identity: &tsclientlib::Identity,
    challenge: &str,
    source: &str,
) -> LinkIdentity {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let key = identity.key();
    LinkIdentity {
        challenge: challenge.to_owned(),
        public_key: key.to_pub().to_ts(),
        // `sign` takes the key by value; the clone is dropped with the signature made.
        signature: STANDARD.encode(key.clone().sign(&api::link_message(challenge))),
        source: source.to_owned(),
    }
}

pub(crate) fn client() -> Result<reqwest::Client, Problem> {
    build_client(Some(Duration::from_secs(30)))
}

/// [`client`] without its read timeout, which in reqwest runs from a request's start until
/// the answer begins, the time spent sending included. For chat files (`chat_files`): Files
/// answers a chunk only once all of it is in, so a slow line would outlast it; each request
/// there sets its own timeout instead.
pub(crate) fn sending_client() -> Result<reqwest::Client, Problem> {
    build_client(None)
}

fn build_client(read_timeout: Option<Duration>) -> Result<reqwest::Client, Problem> {
    // As the updater: TLS through ring, installed once; installing twice is harmless. rustls
    // 0.23.48 marks ring's provider deprecated, as ring has no post-quantum key exchange.
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();
    let builder = reqwest::Client::builder()
        .user_agent(concat!("Flexspeak/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(15));
    match read_timeout {
        Some(timeout) => builder.read_timeout(timeout),
        None => builder,
    }
    .build()
    .map_err(|error| {
        tracing::warn!(%error, "no HTTPS client");
        offline("A secure connection can't be set up.".into())
    })
}

/// An answer's body as `T`, or a problem saying it couldn't be read.
fn parse<T: DeserializeOwned>(path: &str, bytes: &[u8]) -> Result<T, Problem> {
    serde_json::from_slice(bytes).map_err(|error| {
        // Where it stopped, not serde's words: those can quote a value, such as a chat line.
        tracing::warn!(
            "The collection server's answer to {} doesn't parse: {:?} at line {} column {}",
            route(path),
            error.classify(),
            error.line(),
            error.column()
        );
        Problem {
            error: problem::SERVER.into(),
            message: "The Flexspeak server sent an answer this version can't read.".into(),
            tries_left: None,
        }
    })
}

/// How far the server's clock is ahead of this computer's (behind when negative), in
/// milliseconds, from the time an answer gave (`date`) and the time here when it came (`now`).
/// An answer's time is to the second and takes a moment to arrive, so a few seconds either way
/// count as none.
fn clock_ahead(date: i64, now: i64) -> i64 {
    let ahead = date - now;
    if ahead.abs() < 5_000 { 0 } else { ahead }
}

/// A path without its query, for the log.
fn route(path: &str) -> &str {
    path.split_once('?').map_or(path, |(route, _)| route)
}

/// A value for a query string: anything but letters, digits and `-._~` percent-encoded, so a
/// base64 uid's `+` doesn't arrive as a space.
fn query_value(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

pub(crate) fn describe(error: &reqwest::Error) -> String {
    let mut text = error.to_string();
    let mut source = std::error::Error::source(error);
    while let Some(cause) = source {
        text.push_str(": ");
        text.push_str(&cause.to_string());
        source = cause.source();
    }
    text
}

/// The server couldn't be reached. The detail goes to the log; the message is for people.
fn offline(detail: String) -> Problem {
    tracing::debug!("Collection server: {detail}");
    Problem {
        error: OFFLINE.into(),
        message: "Can't reach the Flexspeak server. Check your connection.".into(),
        tries_left: None,
    }
}

/// The server's own problem, or one made from the status when the body isn't one (a proxy's
/// error page, say).
fn problem_from(status: StatusCode, body: &[u8]) -> Problem {
    if let Ok(problem) = serde_json::from_slice::<Problem>(body) {
        return problem;
    }
    let error = match status.as_u16() {
        401 => problem::SIGNED_OUT,
        404 => problem::NOT_FOUND,
        409 => problem::TAKEN,
        410 => problem::EXPIRED,
        429 => problem::SLOW_DOWN,
        500.. => problem::SERVER,
        _ => problem::INVALID,
    };
    Problem {
        error: error.into(),
        message: format!(
            "The Flexspeak server answered {}.",
            status.canonical_reason().map_or_else(
                || status.as_u16().to_string(),
                |reason| format!("{} {reason}", status.as_u16())
            )
        ),
        tries_left: None,
    }
}

// ---- the session kept between launches ----

/// Where the session is kept on systems without DPAPI: beside `settings.json`, readable only by
/// the person signed in to the computer. Windows seals it into `settings.json` instead.
#[cfg(not(windows))]
pub fn session_path(settings: &Path) -> PathBuf {
    settings.with_file_name("backend-session")
}

/// Where builds before the backend's rename kept the session. [`load_session`] moves it to
/// [`session_path`]; signing out removes it as well, in case that move failed.
#[cfg(not(windows))]
pub fn legacy_session_path(settings: &Path) -> PathBuf {
    settings.with_file_name("monster-session")
}

/// The session kept beside `settings`, moving one an older build left under the old name.
#[cfg(not(windows))]
pub fn load_session(settings: &Path) -> Option<String> {
    let path = session_path(settings);
    if let Some(token) = read_session(&path) {
        return Some(token);
    }
    let legacy = legacy_session_path(settings);
    let token = read_session(&legacy)?;
    // Renamed, not rewritten, so the file keeps its owner-only permissions. If that fails the
    // token still works for this run, and the next launch tries again.
    if let Err(error) = std::fs::rename(&legacy, &path) {
        tracing::warn!("The session file couldn't take its new name: {error}");
    }
    Some(token)
}

#[cfg(not(windows))]
pub fn read_session(path: &Path) -> Option<String> {
    let token = std::fs::read_to_string(path).ok()?;
    let token = token.trim();
    (!token.is_empty()).then(|| token.to_owned())
}

/// Saves `token`, or removes the file for `None`.
#[cfg(not(windows))]
pub fn write_session(path: &Path, token: Option<&str>) -> std::io::Result<()> {
    use std::{fs, io::Write};
    let Some(token) = token else {
        return match fs::remove_file(path) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        };
    };
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    // Written beside and renamed over, so a crash never leaves half a token; made private
    // before anything is in it.
    let temporary = path.with_extension(format!("{}.tmp", std::process::id()));
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let result = (|| {
        let mut file = options.open(&temporary)?;
        file.write_all(token.as_bytes())?;
        file.sync_all()?;
        fs::rename(&temporary, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

#[cfg(test)]
mod tests {
    use flexspeak_api::usage::{Company, Day, FIRST_DAY, Room, TERMS, UsageDay, Verdict};

    use super::*;

    #[test]
    fn a_backend_clock_minutes_off_is_allowed_for() {
        let date = chrono::DateTime::parse_from_rfc2822("Tue, 08 Dec 2026 16:30:12 GMT")
            .unwrap()
            .timestamp_millis();
        assert_eq!(clock_ahead(date, date - 180_000), 180_000);
        assert_eq!(clock_ahead(date, date + 600_000), -600_000);
        assert_eq!(clock_ahead(date, date + 1_500), 0, "an answer's trip");
    }

    #[test]
    fn the_servers_own_problem_comes_through() {
        let body = br#"{"error":"wrong_code","message":"That code doesn't match.","tries_left":3}"#;
        let problem = problem_from(StatusCode::UNAUTHORIZED, body);
        assert_eq!(problem.error, problem::WRONG_CODE);
        assert_eq!(problem.tries_left, Some(3));
    }

    #[test]
    fn a_status_without_a_problem_still_says_what_kind() {
        let problem = problem_from(StatusCode::UNAUTHORIZED, b"<html>no</html>");
        assert_eq!(problem.error, problem::SIGNED_OUT);
        assert_eq!(
            problem_from(StatusCode::BAD_GATEWAY, b"").error,
            problem::SERVER
        );
        assert!(
            problem_from(StatusCode::BAD_GATEWAY, b"")
                .message
                .contains("502")
        );
    }

    #[test]
    fn a_query_value_keeps_a_base64_uid_whole_and_the_log_drops_the_query() {
        assert_eq!(query_value("a+b/c="), "a%2Bb%2Fc%3D");
        assert_eq!(query_value("Ab-9._~"), "Ab-9._~");
        assert_eq!(query_value("ä &"), "%C3%A4%20%26");
        assert_eq!(
            route("/v1/chat/lines?channel=1&identity=x"),
            "/v1/chat/lines"
        );
        assert_eq!(route("/v1/me"), "/v1/me");
    }

    #[test]
    fn an_address_loses_its_trailing_slash() {
        assert_eq!(
            Server::new(" https://example.com/ ", None).url("/v1/me"),
            "https://example.com/v1/me"
        );
    }

    #[test]
    fn a_server_that_isnt_there_is_offline() {
        // Nothing listens on port 9 of this machine.
        let answer = crate::updater::block_on(async {
            Ok::<_, String>(Server::new("http://127.0.0.1:9", None).me().await)
        })
        .unwrap();
        assert_eq!(answer.unwrap_err().error, OFFLINE);
    }

    #[test]
    fn the_chat_calls_are_offline_when_the_server_isnt_there() {
        let server = Server::new("http://127.0.0.1:9", Some("s".into()));
        let answers = crate::updater::block_on(async {
            let lines = api::SaveChatLines {
                channel: 1,
                identity: "a+b=".into(),
                lines: vec![],
            };
            // At once: Windows takes two seconds to give up on each.
            let (listed, read, saved) = tokio::join!(
                server.chat_server(),
                server.chat_lines(1, "a+b="),
                server.save_chat_lines(&lines),
            );
            Ok::<_, String>((listed.map(drop), read.map(drop), saved.map(drop)))
        })
        .unwrap();
        assert_eq!(answers.0.unwrap_err().error, OFFLINE);
        assert_eq!(answers.1.unwrap_err().error, OFFLINE);
        assert_eq!(answers.2.unwrap_err().error, OFFLINE);
    }

    #[test]
    fn a_linked_identity_signs_the_message_with_its_own_key() {
        let identity = tsclientlib::Identity::create();
        let link = link_request(&identity, "abc", "Flexspeak");
        let key = tsproto_types::crypto::EccKeyPubP256::from_ts(&link.public_key).unwrap();
        assert_eq!(key.get_uid(), identity.key().to_pub().get_uid());
        use base64::{Engine, engine::general_purpose::STANDARD};
        let signature = STANDARD.decode(&link.signature).unwrap();
        assert!(key.verify(&api::link_message("abc"), &signature).is_ok());
        assert!(key.verify(&api::link_message("abd"), &signature).is_err());
    }

    #[cfg(not(windows))]
    #[test]
    fn a_session_under_the_old_name_moves_to_the_new_one() {
        let dir =
            std::env::temp_dir().join(format!("flexspeak-legacy-session-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let settings = dir.join("settings.json");
        assert_eq!(load_session(&settings), None);
        write_session(&legacy_session_path(&settings), Some("token-1")).unwrap();
        assert_eq!(load_session(&settings).as_deref(), Some("token-1"));
        assert!(!legacy_session_path(&settings).exists());
        assert_eq!(
            read_session(&session_path(&settings)).as_deref(),
            Some("token-1")
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(session_path(&settings))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        // The new file wins over an old one left beside it.
        write_session(&legacy_session_path(&settings), Some("token-0")).unwrap();
        assert_eq!(load_session(&settings).as_deref(), Some("token-1"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(not(windows))]
    #[test]
    fn the_session_file_is_private_and_goes_on_sign_out() {
        let dir =
            std::env::temp_dir().join(format!("flexspeak-backend-session-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = session_path(&dir.join("settings.json"));
        assert_eq!(read_session(&path), None);
        write_session(&path, Some("token-1")).unwrap();
        assert_eq!(read_session(&path).as_deref(), Some("token-1"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        write_session(&path, None).unwrap();
        assert_eq!(read_session(&path), None);
        write_session(&path, None).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Against a real server: `MONSTER_TEST_SERVER` is its address, `MONSTER_TEST_CODE` the
    /// fixed sign-in code it runs with, passkeys off. The account it makes is deleted at the end.
    #[test]
    #[ignore = "needs a running collection server"]
    fn end_to_end_against_a_real_server() {
        let base = std::env::var("MONSTER_TEST_SERVER").expect("MONSTER_TEST_SERVER");
        let code = std::env::var("MONSTER_TEST_CODE").expect("MONSTER_TEST_CODE");
        let mut nonce = [0u8; 6];
        getrandom::fill(&mut nonce).unwrap();
        let email = format!(
            "e2e-{}@example.com",
            nonce.iter().map(|b| format!("{b:02x}")).collect::<String>()
        );
        crate::updater::block_on(async move {
            let anonymous = Server::new(&base, None);
            anonymous.login_start(&email).await.map_err(|p| p.message)?;
            let wrong = anonymous.login_finish(&email, "000000").await;
            if code != "000000" {
                let wrong = wrong.expect_err("a wrong code signs nobody in");
                assert_eq!(wrong.error, problem::WRONG_CODE);
            }
            let LoginFinished::SignedIn { session, me } = anonymous
                .login_finish(&email, &code)
                .await
                .map_err(|p| p.message)?
            else {
                panic!("the test server runs with passkeys off");
            };
            assert_eq!(me.email, email);
            let server = Server::new(&base, Some(session));
            assert_eq!(server.me().await.map_err(|p| p.message)?.id, me.id);

            let mut keys = [0u8; 16];
            getrandom::fill(&mut keys).unwrap();
            let keys: String = keys.iter().map(|b| format!("{b:02x}")).collect();
            let first = server
                .add_can(&AddCan {
                    flavour: "original".into(),
                    key: format!("{keys}-1"),
                })
                .await
                .map_err(|p| p.message)?;
            let again = server
                .add_can(&AddCan {
                    flavour: "original".into(),
                    key: format!("{keys}-1"),
                })
                .await
                .map_err(|p| p.message)?;
            assert_eq!(first, again, "the same key adds the can once");
            server
                .add_can(&AddCan {
                    flavour: "mango-loco".into(),
                    key: format!("{keys}-2"),
                })
                .await
                .map_err(|p| p.message)?;
            let cans = server.cans().await.map_err(|p| p.message)?.cans;
            assert_eq!(cans.len(), 2);
            assert_eq!(cans[0].flavour, "original");

            let board = server
                .leaderboard(Ranking::Flavours)
                .await
                .map_err(|p| p.message)?;
            let row = board.rows.iter().find(|row| row.you).expect("on the board");
            assert_eq!(row.standing.flavours, 2);
            let theirs = server.collection(me.id).await.map_err(|p| p.message)?;
            assert_eq!(theirs.cans.len(), 2);

            let identity = tsclientlib::Identity::create();
            let linked = server
                .link_identity(&identity, "Flexspeak")
                .await
                .map_err(|p| p.message)?;
            let uid = identity.key().to_pub().get_uid();
            assert!(linked.identities.iter().any(|linked| linked.uid == uid));

            // Settings sync: nothing at first, then one copy whose version counts saves.
            assert_eq!(server.settings().await.map_err(|p| p.message)?, None);
            let first = serde_json::json!({ "nickname": "Sam" });
            let saved = server
                .put_settings(0, first.clone())
                .await
                .map_err(|p| p.message)?;
            assert_eq!(saved.version, 1);
            let fetched = server
                .settings()
                .await
                .map_err(|p| p.message)?
                .expect("saved a moment ago");
            assert_eq!((fetched.version, fetched.data), (1, first));
            let stale = server
                .put_settings(0, serde_json::json!({ "nickname": "Robin" }))
                .await
                .expect_err("another computer saved first");
            assert_eq!(stale.error, problem::CONFLICT);
            let second = server
                .put_settings(1, serde_json::json!({ "nickname": "Robin" }))
                .await
                .map_err(|p| p.message)?;
            assert_eq!(second.version, 2);

            // Usage data: a yes, a day that counts once, and all of it gone when asked.
            let agreement = server
                .agree_usage(&AgreeUsage { terms: TERMS })
                .await
                .map_err(|p| p.message)?;
            let day = Day::of(chrono::Utc::now().timestamp(), 0).plus(-3);
            let counted = UsageDay {
                day,
                hours: [(
                    20,
                    [("connected".to_owned(), 900), ("together".to_owned(), 600)].into(),
                )]
                .into(),
                people: vec![Company {
                    who: "ann=".into(),
                    name: "Änn 🎵".into(),
                    together: 600,
                    ..Company::default()
                }],
                rooms: vec![Room {
                    server: "home=".into(),
                    server_name: "Home".into(),
                    channel: u64::MAX,
                    name: "Lobby".into(),
                    together: 600,
                }],
            };
            let report = ReportUsage {
                key: agreement.key,
                device: "0123456789abcdef0123456789abcdef".into(),
                days: vec![counted.clone()],
            };
            // Days from before there was any usage data are turned away.
            let expected = if day < FIRST_DAY {
                [Verdict::Refused, Verdict::Refused]
            } else {
                [Verdict::Kept, Verdict::Known]
            };
            for expected in expected {
                let answer = server.report_usage(&report).await.map_err(|p| p.message)?;
                assert_eq!(answer.days, [expected]);
            }
            let usage = server.usage().await.map_err(|p| p.message)?;
            assert!(usage.agreement.is_some());
            assert_eq!(
                usage.days,
                if day < FIRST_DAY {
                    vec![]
                } else {
                    vec![counted]
                }
            );
            server.delete_usage().await.map_err(|p| p.message)?;
            let usage = server.usage().await.map_err(|p| p.message)?;
            assert!(usage.agreement.is_none() && usage.days.is_empty());
            let late = server.report_usage(&report).await.expect_err("withdrawn");
            assert_eq!(late.error, problem::WITHDRAWN);

            server.delete_me().await.map_err(|p| p.message)?;
            let gone = server.me().await.expect_err("the account is gone");
            assert_eq!(gone.error, problem::SIGNED_OUT);
            Ok(())
        })
        .unwrap();
    }
}
