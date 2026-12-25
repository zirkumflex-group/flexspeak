//! The website (`apps/web`): static pages on an address of their own, whose server passes `/v1` and
//! `/download` on to here, so a browser sees one origin. These are the calls it needs beside the
//! ones it shares with the app. The app makes none of them, so like the passkey page's two they
//! aren't in the `flexspeak_api` crate; the website's side is `apps/web/src/lib/api.ts`. There are
//! none of them unless `SITE_URL` is set.
//!
//! | Call | Answer |
//! | --- | --- |
//! | `POST /v1/site/login/finish` | As `/v1/login/finish`, with the session in a cookie instead |
//! | `POST /v1/site/login/poll` | As `/v1/login/poll`, likewise |
//! | `GET /v1/site/me` | The account, and whether it is an admin's; the cookie lasts from now on |
//! | `DELETE /v1/site/session` | 204; signed out |
//! | `GET /v1/site/numbers` | [`Numbers`](crate::totals::Numbers), for anyone |
//! | `GET /v1/site/overview` | [`Overview`](crate::totals::Overview), for admins |
//! | `GET /download` | On to the newest release for Windows |
//! | `GET /.well-known/webauthn` | For browsers, on `PUBLIC_URL`: the website may use its passkeys |
//!
//! # The session
//!
//! It lives in a cookie no script can read. Browsers send cookies along with requests other pages
//! make, and `SameSite` still lets every name under the same domain do that, so the cookie only
//! counts on a request the browser says the website itself made ([`Site::made`]).

use axum::{
    Json, Router,
    extract::{FromRequestParts, State},
    http::{HeaderMap, HeaderValue, Method, StatusCode, header, request::Parts},
    response::{AppendHeaders, IntoResponse},
    routing::{delete, get, post},
};
use flexspeak_api::{LoginFinish, LoginFinished, Me, Polled, Ticket, usage::Day};
use rusqlite::params;
use serde::Serialize;
use serde_json::json;
use webauthn_rs::prelude::Url;

use crate::{
    AppState, ClientIp,
    error::{ApiError, ApiResult, Body},
    hit, hits, login,
    me::{Caller, SESSION_SECONDS, load_me},
    release, secret, totals,
};

/// The website, as `SITE_URL` names it.
pub struct Site {
    origin: String,
    /// The cookie's name. With this prefix browsers take it over `https` only and never from
    /// another name under the domain. A website on this computer has no `https`.
    cookie: &'static str,
}

impl Site {
    pub fn new(url: &Url) -> Self {
        Self {
            origin: url.origin().ascii_serialization(),
            cookie: if url.scheme() == "https" {
                "__Host-flexspeak"
            } else {
                "flexspeak"
            },
        }
    }

    /// Whether the website's own pages made this request. Browsers say so in a header no page can
    /// set; one from before that header names the origin of anything that isn't a plain read.
    fn made(&self, parts: &Parts) -> bool {
        let header = |name| parts.headers.get(name).and_then(|v| v.to_str().ok());
        match (header("sec-fetch-site"), header("origin")) {
            (Some(from), _) => from == "same-origin",
            (None, Some(origin)) => origin == self.origin,
            (None, None) => parts.method.is_safe(),
        }
    }

    fn token<'a>(&self, headers: &'a HeaderMap) -> Option<&'a str> {
        (headers.get_all(header::COOKIE).iter())
            .filter_map(|value| value.to_str().ok())
            .flat_map(|value| value.split(';'))
            .filter_map(|pair| pair.trim().split_once('='))
            .find(|(name, _)| *name == self.cookie)
            .map(|(_, token)| token)
            .filter(|token| !token.is_empty())
    }

    /// Hands the browser a session, or with an empty one takes it away.
    fn set(&self, token: &str) -> AppendHeaders<[(header::HeaderName, String); 1]> {
        let seconds = if token.is_empty() { 0 } else { SESSION_SECONDS };
        let secure = if self.cookie.starts_with("__Host-") {
            "; Secure"
        } else {
            ""
        };
        AppendHeaders([(
            header::SET_COOKIE,
            format!(
                "{}={token}; Path=/; Max-Age={seconds}; HttpOnly; SameSite=Strict{secure}",
                self.cookie
            ),
        )])
    }
}

/// The session in the website's cookie, if the website made this request.
pub fn session<'a>(parts: &'a Parts, state: &AppState) -> Option<&'a str> {
    let site = state.site.as_ref()?;
    site.made(parts)
        .then(|| site.token(&parts.headers))
        .flatten()
}

/// The calls under `/v1/site`.
pub fn calls() -> Router<AppState> {
    Router::new()
        .route("/login/finish", post(finish))
        .route("/login/poll", post(poll))
        .route("/me", get(me))
        .route("/session", delete(sign_out))
        .route("/numbers", get(numbers))
        .route("/overview", get(overview))
}

/// A request the website itself made; anything else is turned away.
struct FromSite<'a>(&'a Site);

impl<'a> FromSite<'a> {
    fn check(parts: &Parts, state: &'a AppState) -> ApiResult<Self> {
        (state.site.as_ref())
            .filter(|site| site.made(parts))
            .map(Self)
            .ok_or_else(|| {
                ApiError::new(
                    StatusCode::FORBIDDEN,
                    "not_the_website",
                    "This only works from Flexspeak's website.",
                )
            })
    }
}

/// An account that may see everyone's totals.
struct Admin;

impl FromRequestParts<AppState> for Admin {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> ApiResult<Self> {
        let caller = Caller::from_request_parts(parts, state).await?;
        is_admin(state, caller.user)?
            .then_some(Self)
            .ok_or_else(|| {
                ApiError::new(
                    StatusCode::FORBIDDEN,
                    "not_an_admin",
                    "Only admins can see this.",
                )
            })
    }
}

fn is_admin(state: &AppState, user: i64) -> rusqlite::Result<bool> {
    state
        .db()
        .query_row("SELECT admin FROM users WHERE id = ?1", [user], |row| {
            row.get(0)
        })
}

/// The account signed in, as the website sees it.
#[derive(Serialize)]
struct SiteMe {
    #[serde(flatten)]
    me: Me,
    /// Whether the overview answers.
    admin: bool,
}

impl SiteMe {
    fn of(state: &AppState, me: Me) -> ApiResult<Self> {
        Ok(Self {
            admin: is_admin(state, me.id)?,
            me,
        })
    }
}

/// [`LoginFinished`] without the session.
#[derive(Serialize)]
#[serde(tag = "next", rename_all = "snake_case")]
enum Finished {
    Passkey { ticket: String, has_passkey: bool },
    SignedIn { me: SiteMe },
}

/// [`Polled`] without the session.
#[derive(Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
enum Waited {
    Pending,
    Done { me: SiteMe },
}

async fn finish(
    State(state): State<AppState>,
    parts: Parts,
    Body(req): Body<LoginFinish>,
) -> ApiResult<impl IntoResponse> {
    let FromSite(site) = FromSite::check(&parts, &state)?;
    let (cookie, answer) = match login::check_code(&state, &req)? {
        LoginFinished::Passkey {
            ticket,
            has_passkey,
        } => (
            None,
            Finished::Passkey {
                ticket,
                has_passkey,
            },
        ),
        LoginFinished::SignedIn { session, me } => (
            Some(site.set(&session)),
            Finished::SignedIn {
                me: SiteMe::of(&state, me)?,
            },
        ),
    };
    Ok((cookie, Json(answer)))
}

async fn poll(
    State(state): State<AppState>,
    parts: Parts,
    Body(req): Body<Ticket>,
) -> ApiResult<impl IntoResponse> {
    let FromSite(site) = FromSite::check(&parts, &state)?;
    let (cookie, answer) = match login::check_ticket(&state, &req)? {
        Polled::Pending => (None, Waited::Pending),
        Polled::Done { session, me } => (
            Some(site.set(&session)),
            Waited::Done {
                me: SiteMe::of(&state, me)?,
            },
        ),
    };
    Ok((cookie, Json(answer)))
}

async fn me(
    State(state): State<AppState>,
    caller: Caller,
    parts: Parts,
) -> ApiResult<impl IntoResponse> {
    let me = load_me(&state.db(), caller.user)?;
    // Using a session renews it here, so the browser has to keep it for as long.
    let cookie = (state.site.as_ref())
        .zip(session(&parts, &state))
        .map(|(site, token)| site.set(token));
    Ok((cookie, Json(SiteMe::of(&state, me)?)))
}

async fn sign_out(State(state): State<AppState>, parts: Parts) -> ApiResult<impl IntoResponse> {
    let FromSite(site) = FromSite::check(&parts, &state)?;
    if let Some(token) = site.token(&parts.headers) {
        state.db().execute(
            "DELETE FROM sessions WHERE token_hash = ?1",
            [secret::sha256(token.as_bytes())],
        )?;
    }
    Ok((StatusCode::NO_CONTENT, site.set("")))
}

async fn numbers(State(state): State<AppState>) -> ApiResult<impl IntoResponse> {
    Ok((
        [(header::CACHE_CONTROL, "public, max-age=300")],
        Json(totals::numbers(&state).await?),
    ))
}

async fn overview(State(state): State<AppState>, _: Admin) -> ApiResult<impl IntoResponse> {
    Ok(Json(totals::overview(&state).await?))
}

/// Lets browsers use the passkeys of `PUBLIC_URL` on the website, which has another name:
/// <https://www.w3.org/TR/webauthn-3/#sctn-related-origins>. Older ones don't ask, and the website
/// sends them to the passkey page here.
pub async fn related_origins(State(state): State<AppState>) -> impl IntoResponse {
    let origin = state.site.as_ref().map(|site| &site.origin);
    Json(json!({ "origins": origin.into_iter().collect::<Vec<_>>() }))
}

/// Sends a browser on to the newest release for Windows, and counts one more for the day unless
/// its network had one in the last hour.
pub async fn download(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    method: Method,
) -> impl IntoResponse {
    if method == Method::GET {
        let bucket = format!("download-ip:{}", crate::network(&ip.unwrap_or_default()));
        if let Err(err) = count(&state, &bucket) {
            tracing::error!("counting a download: {err}");
        }
    }
    let url = HeaderValue::try_from(state.releases.url())
        .unwrap_or(HeaderValue::from_static(release::NEWEST));
    (
        StatusCode::FOUND,
        [
            (header::LOCATION, url),
            (header::CACHE_CONTROL, HeaderValue::from_static("no-store")),
        ],
    )
}

fn count(state: &AppState, bucket: &str) -> rusqlite::Result<()> {
    let now = state.now();
    let mut db = state.db();
    let tx = db.transaction()?;
    if hits(&tx, bucket, now, 3600)? > 0 {
        return Ok(());
    }
    hit(&tx, bucket, now)?;
    tx.execute(
        "INSERT INTO site_downloads (day, count) VALUES (?1, 1)
         ON CONFLICT (day) DO UPDATE SET count = count + 1",
        params![Day::of(now, 0).to_string()],
    )?;
    tx.commit()
}
