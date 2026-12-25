//! The Flexspeak backend: accounts and sign-in, linked TeamSpeak identities, settings sync, the
//! Monster collection (the cans people add, the cards they roll, the leaderboard), the usage data
//! of those who agreed to it, problem reports, and the saved chat of one TeamSpeak server's
//! channels, with room on Zirkumflex Files for the files sent there. Every call the app makes is
//! specified in the `flexspeak_api` crate, and those only the website makes in [`site`].

mod chat;
pub mod config;
mod db;
mod error;
pub mod files;
mod identity;
mod login;
mod mail;
mod me;
mod passkey;
mod release;
mod reports;
mod secret;
mod settings;
mod shelf;
mod site;
pub mod teamspeak;
mod totals;
mod usage;

use std::{
    collections::HashMap,
    net::SocketAddr,
    ops::Deref,
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicI64, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use axum::{
    Router,
    extract::{ConnectInfo, DefaultBodyLimit, FromRequestParts, Request},
    http::{HeaderValue, StatusCode, header, request::Parts},
    middleware::{self, Next},
    response::Response,
    routing::{delete, get, post},
};
use flexspeak_api::report::REPORT_BYTES;
use rusqlite::Connection;
use webauthn_rs::{Webauthn, WebauthnBuilder};

pub use config::{Config, Mail};
pub use db::{admins, backup, delete_account, reports, set_admin};
use error::ApiError;

/// The server's sense of time, in Unix seconds. Tests set and move it by hand.
#[derive(Clone, Default)]
pub struct Clock(Option<Arc<AtomicI64>>);

impl Clock {
    pub fn system() -> Self {
        Self(None)
    }

    /// A clock that stands at `at` until [`Clock::advance`] moves it.
    pub fn manual(at: i64) -> Self {
        Self(Some(Arc::new(AtomicI64::new(at))))
    }

    pub fn now(&self) -> i64 {
        match &self.0 {
            Some(at) => at.load(Ordering::SeqCst),
            None => SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_secs() as i64),
        }
    }

    /// The same time in Unix milliseconds. A manual clock is on a whole second.
    pub fn now_ms(&self) -> i64 {
        match &self.0 {
            Some(at) => at.load(Ordering::SeqCst) * 1000,
            None => SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_millis() as i64),
        }
    }

    /// Moves a manual clock on by `seconds`; does nothing to the system clock.
    pub fn advance(&self, seconds: i64) {
        if let Some(at) = &self.0 {
            at.fetch_add(seconds, Ordering::SeqCst);
        }
    }
}

/// Everything a request handler needs.
#[derive(Clone)]
pub struct AppState(Arc<Shared>);

pub struct Shared {
    db: Mutex<Connection>,
    config: Config,
    clock: Clock,
    mailer: mail::Mailer,
    webauthn: Webauthn,
    /// Passkey ceremonies the page has started, by ticket hash. Kept in memory: they last a
    /// few minutes, and a restart only means the page asks for a new one.
    ceremonies: Mutex<HashMap<Vec<u8>, passkey::Ceremony>>,
    /// The TeamSpeak server whose channel chat is kept, if one is set.
    presence: Option<teamspeak::Presence>,
    /// Where files sent in that chat go, and how many bytes an account may send in a day.
    files: Option<(Arc<dyn files::Files>, u64)>,
    /// The website, if there is one, and what it shows.
    site: Option<site::Site>,
    releases: release::Releases,
    totals: totals::Cache,
}

impl Deref for AppState {
    type Target = Shared;

    fn deref(&self) -> &Shared {
        &self.0
    }
}

impl AppState {
    /// Opens the database in `config.data_dir`, creating the folder if need be. Channel chat
    /// asks the WebQuery in `config.webquery`, and its files go to `config.chat_files`, if
    /// they are set.
    pub fn new(config: Config, clock: Clock) -> Result<Self, String> {
        let server = match &config.webquery {
            Some(webquery) => Some(Arc::new(teamspeak::WebQuery::new(webquery)?) as _),
            None => None,
        };
        let files = match &config.chat_files {
            Some(files) => Some(Arc::new(files::ZirkumflexFiles::new(files)?) as _),
            None => None,
        };
        Self::build(config, clock, server, files)
    }

    /// The same, with channel chat asking `server` whatever `config` says. For tests.
    pub fn with_teamspeak(
        config: Config,
        clock: Clock,
        server: Arc<dyn teamspeak::TeamSpeak>,
    ) -> Result<Self, String> {
        Self::build(config, clock, Some(server), None)
    }

    /// The same, with chat files going to `files`, allowed as `config.chat_files` says (or
    /// [`config::CHAT_FILES_DAILY_GB`] without it). For tests.
    pub fn with_files(
        config: Config,
        clock: Clock,
        server: Arc<dyn teamspeak::TeamSpeak>,
        files: Arc<dyn files::Files>,
    ) -> Result<Self, String> {
        Self::build(config, clock, Some(server), Some(files))
    }

    fn build(
        config: Config,
        clock: Clock,
        server: Option<Arc<dyn teamspeak::TeamSpeak>>,
        files: Option<Arc<dyn files::Files>>,
    ) -> Result<Self, String> {
        std::fs::create_dir_all(&config.data_dir)
            .map_err(|e| format!("could not create {}: {e}", config.data_dir.display()))?;
        let db =
            db::open(&config.data_dir).map_err(|e| format!("could not open the database: {e}"))?;
        let rp_id = config
            .public_url
            .host_str()
            .ok_or("PUBLIC_URL has no host")?
            .to_string();
        let webauthn = WebauthnBuilder::new(&rp_id, &config.public_url)
            .and_then(|b| {
                let b = b.rp_name("Flexspeak");
                match &config.site_url {
                    Some(site) => b.append_allowed_origin(site),
                    None => b,
                }
                .build()
            })
            .map_err(|e| format!("PUBLIC_URL doesn't work for passkeys: {e}"))?;
        let daily_bytes = config
            .chat_files
            .as_ref()
            .map_or(config::CHAT_FILES_DAILY_GB * 1_000_000_000, |files| {
                files.daily_bytes
            });
        Ok(Self(Arc::new(Shared {
            db: Mutex::new(db),
            mailer: mail::Mailer::new(config.mail.clone()),
            site: config.site_url.as_ref().map(site::Site::new),
            config,
            clock,
            webauthn,
            ceremonies: Mutex::default(),
            presence: server.map(teamspeak::Presence::new),
            files: files.map(|files| (files, daily_bytes)),
            releases: release::Releases::default(),
            totals: totals::Cache::default(),
        })))
    }

    fn db(&self) -> MutexGuard<'_, Connection> {
        // A panic while holding the lock leaves the connection itself usable.
        self.db.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Drops what has run out, now and every ten minutes. Without it, rate-limit rows with a
    /// network address or an email address in them would stay until the next sign-in.
    pub fn sweep_in_background(&self) {
        let state = self.clone();
        tokio::spawn(async move {
            loop {
                {
                    let db = state.db();
                    if let Err(err) = db::sweep(&db, state.now()).and_then(|()| db::tidy(&db)) {
                        tracing::error!("sweeping the database: {err}");
                    }
                }
                tokio::time::sleep(Duration::from_secs(600)).await;
            }
        });
    }

    /// Keeps up with the app's releases for the website, now and every five minutes. Without a
    /// website, nobody asks.
    pub fn follow_releases(&self) {
        if self.site.is_none() {
            return;
        }
        let state = self.clone();
        tokio::spawn(async move {
            let http = match release::client() {
                Ok(http) => http,
                Err(err) => return tracing::error!("{err}"),
            };
            let from = release::Sources::default();
            let mut failing = false;
            loop {
                let looked = state.releases.look(&http, &from).await;
                // Once for each time it starts.
                if let Err(err) = &looked
                    && !failing
                {
                    tracing::warn!("looking for the newest release: {err}");
                }
                failing = looked.is_err();
                tokio::time::sleep(Duration::from_secs(300)).await;
            }
        });
    }

    fn now(&self) -> i64 {
        self.clock.now()
    }

    fn now_ms(&self) -> i64 {
        self.clock.now_ms()
    }
}

/// Every route the server answers.
pub fn router(state: AppState) -> Router {
    let mut v1 = Router::new()
        .route("/login/start", post(login::start))
        .route("/login/finish", post(login::finish))
        .route("/login/passkey", post(login::with_passkey))
        .route("/login/poll", post(login::poll))
        .route(
            "/me",
            get(me::get_me).patch(me::update_me).delete(me::delete_me),
        )
        .route("/session", delete(me::sign_out))
        .route("/identities/challenge", post(identity::challenge))
        .route("/identities", post(identity::link))
        .route("/identities/unlink", post(identity::unlink))
        .route("/cans", get(shelf::list).post(shelf::add))
        .route("/cans/import", post(shelf::import))
        .route("/cans/{id}", delete(shelf::remove))
        .route("/leaderboard", get(shelf::leaderboard))
        .route("/users/{id}/cans", get(shelf::collection))
        .route("/caffeine", post(shelf::caffeine))
        .route("/settings", get(settings::get).put(settings::put))
        .route("/passkeys/options", post(passkey::options))
        .route("/passkeys/finish", post(passkey::finish))
        .route("/chat/server", get(chat::server))
        .route("/chat/lines", get(chat::lines).post(chat::save))
        .route("/chat/files", post(chat::file))
        .route(
            "/usage",
            get(usage::get)
                .post(usage::report)
                .delete(usage::delete)
                .layer(DefaultBodyLimit::max(usage::BYTES)),
        )
        .route("/usage/agree", post(usage::agree))
        .route(
            "/reports",
            post(reports::receive).layer(DefaultBodyLimit::max(REPORT_BYTES)),
        );
    let mut root = Router::new();
    if state.site.is_some() {
        v1 = v1.nest("/site", site::calls());
        root = root
            .route("/download", get(site::download))
            .route("/.well-known/webauthn", get(site::related_origins));
    }
    root.nest("/v1", v1.layer(middleware::map_response(not_kept)))
        .route("/passkey", get(passkey::page))
        .route("/health", get(health))
        .fallback(|| async { ApiError::not_found("There's nothing here.") })
        .layer(middleware::from_fn(log_request))
        .with_state(state)
}

async fn health() -> StatusCode {
    StatusCode::OK
}

/// Answers are somebody's own, so nothing on the way and no browser keeps one that doesn't say it may.
async fn not_kept(mut res: Response) -> Response {
    res.headers_mut()
        .entry(header::CACHE_CONTROL)
        .or_insert(HeaderValue::from_static("no-store"));
    res
}

/// One line for each request: method, path, status and time. Paths never hold a secret:
/// tickets ride in bodies and the page's fragment, sessions in headers.
async fn log_request(req: Request, next: Next) -> Response {
    let method = req.method().clone();
    let path = req.uri().path().to_string();
    let started = Instant::now();
    let res = next.run(req).await;
    tracing::info!(
        "{method} {path} {} {}ms",
        res.status().as_u16(),
        started.elapsed().as_millis()
    );
    res
}

/// The caller's address, for per-address limits. Behind a proxy it is the last address the
/// proxy put in `X-Forwarded-For`, since earlier ones are whatever the caller wrote.
pub(crate) struct ClientIp(Option<String>);

impl<S: Send + Sync> FromRequestParts<S> for ClientIp {
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, Self::Rejection> {
        let forwarded = parts
            .headers
            .get("x-forwarded-for")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.rsplit(',').next())
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty());
        let peer = || {
            parts
                .extensions
                .get::<ConnectInfo<SocketAddr>>()
                .map(|ConnectInfo(addr)| addr.ip().to_string())
        };
        Ok(Self(forwarded.or_else(peer)))
    }
}

/// What a network address is counted as: an IPv6 caller has a whole /64 to pick from.
fn network(ip: &str) -> String {
    match ip.parse() {
        Ok(std::net::IpAddr::V6(ip)) if ip.to_ipv4_mapped().is_none() => {
            let [a, b, c, d, ..] = ip.segments();
            format!("{a:x}:{b:x}:{c:x}:{d:x}::/64")
        }
        _ => ip.to_owned(),
    }
}

/// How many times `bucket` was hit in the last `window` seconds.
fn hits(conn: &Connection, bucket: &str, now: i64, window: i64) -> rusqlite::Result<i64> {
    conn.query_row(
        "SELECT COUNT(*) FROM hits WHERE bucket = ?1 AND at > ?2",
        rusqlite::params![bucket, now - window],
        |row| row.get(0),
    )
}

fn hit(conn: &Connection, bucket: &str, now: i64) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO hits (bucket, at) VALUES (?1, ?2)",
        rusqlite::params![bucket, now],
    )?;
    Ok(())
}
