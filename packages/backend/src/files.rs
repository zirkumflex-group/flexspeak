//! Zirkumflex Files, which keeps the files sent in chat. The backend asks it for room
//! for each one (`POST /api/v1/chat/uploads`, with the chat service key), and the app sends the
//! bytes there itself with the upload token that comes back.

use std::{future::Future, pin::Pin, time::Duration};

use reqwest::{StatusCode, Url};
use serde::{Deserialize, Serialize};

use crate::config;

/// Room for one file, as Files gave it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Room {
    /// Where the app sends the bytes.
    pub upload_url: String,
    /// Sent with each upload request. A secret.
    pub upload_token: String,
    /// The page the chat gets. A secret until it is posted.
    pub link: String,
}

/// Why Files gave no room.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refused {
    /// The room for chat files is taken by files still being sent.
    Full,
    /// Files turned the name or size down, in these words.
    Invalid(String),
    /// Files couldn't be asked, or answered something else. For the log only.
    Unavailable(String),
}

/// Files' answer, once it comes.
pub type Given<'a> = Pin<Box<dyn Future<Output = Result<Room, Refused>> + Send + 'a>>;

/// Where chat files go. [`ZirkumflexFiles`] asks the real one; tests bring their own.
pub trait Files: Send + Sync {
    /// Room for a file of `size` bytes called `name`, for the account `account`.
    fn room(&self, name: &str, size: u64, account: i64) -> Given<'_>;
}

/// Zirkumflex Files over the network, or a Unix socket to a proxy that adds the key.
pub struct ZirkumflexFiles {
    http: reqwest::Client,
    url: String,
    key: Option<String>,
}

impl ZirkumflexFiles {
    pub fn new(config: &config::ChatFiles) -> Result<Self, String> {
        let builder = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(3))
            .timeout(Duration::from_secs(10))
            .no_proxy();
        #[cfg(unix)]
        let builder = match &config.socket {
            Some(socket) => builder.unix_socket(socket.clone()),
            None => builder,
        };
        let http = builder
            .build()
            .map_err(|e| format!("could not set up asking Zirkumflex Files: {e}"))?;
        Ok(Self {
            http,
            url: format!(
                "{}/api/v1/chat/uploads",
                config.url.as_str().trim_end_matches('/')
            ),
            key: config.key.clone(),
        })
    }
}

#[derive(Serialize)]
struct Ask<'a> {
    name: &'a str,
    size: u64,
    account: String,
}

impl Files for ZirkumflexFiles {
    fn room(&self, name: &str, size: u64, account: i64) -> Given<'_> {
        let ask = Ask {
            name,
            size,
            account: account.to_string(),
        };
        let mut request = self.http.post(&self.url).json(&ask);
        if let Some(key) = &self.key {
            request = request.bearer_auth(key);
        }
        Box::pin(async move {
            let response = request.send().await.map_err(|e| {
                Refused::Unavailable(format!("can't be reached: {}", e.without_url()))
            })?;
            let status = response.status();
            let body = response.bytes().await.map_err(|e| {
                Refused::Unavailable(format!("answered {status}, cut short: {}", e.without_url()))
            })?;
            answer(status, &body)
        })
    }
}

#[derive(Deserialize)]
struct Created {
    upload_url: String,
    upload_token: String,
    link: String,
}

#[derive(Deserialize, Default)]
struct Failure {
    #[serde(default)]
    error: FailureDetail,
}

#[derive(Deserialize, Default)]
struct FailureDetail {
    #[serde(default)]
    code: String,
    #[serde(default)]
    message: String,
}

/// What Files' answer means. Its errors come as `{"error": {"code", "message", "retryable"}}`.
fn answer(status: StatusCode, body: &[u8]) -> Result<Room, Refused> {
    if status.is_success() {
        let created: Created = serde_json::from_slice(body).map_err(|e| {
            Refused::Unavailable(format!(
                "answered {status} without the room: {:?} at line {} column {}",
                e.classify(),
                e.line(),
                e.column()
            ))
        })?;
        let web = |url: &str| {
            Url::parse(url)
                .is_ok_and(|url| matches!(url.scheme(), "https" | "http") && url.host().is_some())
        };
        if !web(&created.upload_url) || !web(&created.link) || created.upload_token.is_empty() {
            return Err(Refused::Unavailable(format!(
                "answered {status} with a room that has no upload address, token or link"
            )));
        }
        return Ok(Room {
            upload_url: created.upload_url,
            upload_token: created.upload_token,
            link: created.link,
        });
    }
    let failure: Failure = serde_json::from_slice(body).unwrap_or_default();
    let FailureDetail { code, message } = failure.error;
    match (status, code.as_str()) {
        // Too many uploads still unfinished is the same wait as a pool they fill.
        (StatusCode::INSUFFICIENT_STORAGE, _) | (_, "pool_full" | "upload_capacity") => {
            Err(Refused::Full)
        }
        (StatusCode::BAD_REQUEST | StatusCode::PAYLOAD_TOO_LARGE, _) if !message.is_empty() => {
            Err(Refused::Invalid(message))
        }
        _ => Err(Refused::Unavailable(format!(
            "answered {status}{}",
            if code.is_empty() {
                String::new()
            } else {
                format!(" ({code})")
            }
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_room_comes_back_with_its_address_token_and_link() {
        let room = answer(
            StatusCode::CREATED,
            br#"{"id":"u1","upload_url":"https://files.example/api/v1/chat/uploads/u1",
                "upload_token":"t","link":"https://files.example/share#s",
                "expires_at":"2026-12-15T12:00:00Z"}"#,
        )
        .unwrap();
        assert_eq!(
            room.upload_url,
            "https://files.example/api/v1/chat/uploads/u1"
        );
        assert_eq!(room.upload_token, "t");
        assert_eq!(room.link, "https://files.example/share#s");
        // A room without a usable address isn't one.
        assert!(matches!(
            answer(
                StatusCode::CREATED,
                br#"{"upload_url":"files/u1","upload_token":"t","link":"x"}"#
            ),
            Err(Refused::Unavailable(_))
        ));
    }

    #[test]
    fn a_full_room_and_a_refused_file_are_told_apart_from_an_outage() {
        let error = |code: &str, message: &str| {
            format!(r#"{{"error":{{"code":"{code}","message":"{message}","retryable":false}}}}"#)
        };
        assert_eq!(
            answer(
                StatusCode::INSUFFICIENT_STORAGE,
                error("pool_full", "Full.").as_bytes()
            ),
            Err(Refused::Full)
        );
        assert_eq!(
            answer(
                StatusCode::SERVICE_UNAVAILABLE,
                error("upload_capacity", "Too many chat uploads are unfinished.").as_bytes()
            ),
            Err(Refused::Full)
        );
        assert_eq!(
            answer(
                StatusCode::BAD_REQUEST,
                error("invalid_name", "That name can't be used.").as_bytes()
            ),
            Err(Refused::Invalid("That name can't be used.".into()))
        );
        // A wrong key is the operator's problem, not the caller's: its words stay in the log.
        let Err(Refused::Unavailable(why)) = answer(
            StatusCode::UNAUTHORIZED,
            error("authentication_required", "Authentication is required.").as_bytes(),
        ) else {
            panic!("a refused key reads as an outage");
        };
        assert_eq!(why, "answered 401 Unauthorized (authentication_required)");
        assert!(matches!(
            answer(StatusCode::BAD_GATEWAY, b"<html>"),
            Err(Refused::Unavailable(_))
        ));
    }
}
