//! What the server is told by its environment.

use std::path::PathBuf;

use webauthn_rs::prelude::Url;

/// How sign-in codes reach people.
#[derive(Debug, Clone)]
pub enum Mail {
    /// Every code is this one and no mail goes out. For running locally and for tests.
    Dev(String),
    /// Codes are sent through Resend's HTTP API.
    Resend { api_key: String, from: String },
}

/// The TeamSpeak server whose channel chat the backend keeps, asked through its WebQuery.
#[derive(Clone)]
pub struct WebQuery {
    /// The virtual server's WebQuery address, ending in its number, such as
    /// `http://127.0.0.1:10080/1`.
    pub url: Url,
    /// A Unix socket to reach it through instead of the network; the URL's host is then only a
    /// name. Linux and macOS only.
    pub socket: Option<PathBuf>,
    /// Sent as `x-api-key`; left out when a proxy in front adds it.
    pub key: Option<String>,
}

impl std::fmt::Debug for WebQuery {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WebQuery")
            .field("url", &self.url.as_str())
            .field("socket", &self.socket)
            .field("key", &self.key.as_ref().map(|_| "(set)"))
            .finish()
    }
}

#[derive(Debug, Clone)]
pub struct Config {
    pub port: u16,
    /// Where the database (`flexspeak.sqlite`) lives.
    pub data_dir: PathBuf,
    /// The server's own origin. The passkey relying party's id and origin come from it.
    pub public_url: Url,
    /// Whether a sign-in by code must be finished by creating a passkey.
    pub passkeys: bool,
    pub mail: Mail,
    /// Where saved channel chat checks who is in which channel. Without it the chat calls
    /// answer 404 and everything else works.
    pub webquery: Option<WebQuery>,
}

impl Config {
    /// Reads `PORT`, `DATA_DIR`, `PUBLIC_URL`, `PASSKEYS`, `RESEND_API_KEY`, `MAIL_FROM`,
    /// `DEV_CODE` and the `TEAMSPEAK_WEBQUERY_*` three. The error says, in words fit for a log,
    /// what is wrong.
    pub fn from_env() -> Result<Self, String> {
        Self::from_lookup(|name| std::env::var(name).ok().filter(|v| !v.trim().is_empty()))
    }

    /// The same as [`Config::from_env`], with the variables read through `var`.
    pub fn from_lookup(var: impl Fn(&str) -> Option<String>) -> Result<Self, String> {
        let port = match var("PORT") {
            Some(port) => port
                .trim()
                .parse()
                .map_err(|_| format!("PORT must be a port number, not {port:?}"))?,
            None => 8787,
        };
        let data_dir = PathBuf::from(var("DATA_DIR").unwrap_or_else(|| "/data".into()));
        let public_url = var("PUBLIC_URL").unwrap_or_else(|| format!("http://localhost:{port}"));
        let public_url = Url::parse(public_url.trim())
            .map_err(|e| format!("PUBLIC_URL must be a URL such as https://example.com: {e}"))?;
        if public_url.host_str().is_none() {
            return Err("PUBLIC_URL must name a host, such as https://example.com".into());
        }
        let passkeys = match var("PASSKEYS").as_deref().map(str::trim) {
            None | Some("required") => true,
            Some("off") => false,
            Some(other) => return Err(format!("PASSKEYS must be required or off, not {other:?}")),
        };
        let mail = match (var("DEV_CODE"), var("RESEND_API_KEY")) {
            (Some(_), Some(_)) => {
                return Err("DEV_CODE and RESEND_API_KEY are both set; set only one".into());
            }
            (Some(code), None) => {
                let code = code.trim().to_string();
                if code.len() != 6 || !code.bytes().all(|b| b.is_ascii_digit()) {
                    return Err("DEV_CODE must be six digits".into());
                }
                Mail::Dev(code)
            }
            (None, Some(api_key)) => {
                let from = var("MAIL_FROM").ok_or(
                    "MAIL_FROM must be set with RESEND_API_KEY, e.g. Flexspeak <flexspeak@example.com>",
                )?;
                Mail::Resend {
                    api_key: api_key.trim().to_string(),
                    from: from.trim().to_string(),
                }
            }
            (None, None) => {
                return Err(
                    "No way to send sign-in codes: set RESEND_API_KEY and MAIL_FROM, \
                    or DEV_CODE for local use"
                        .into(),
                );
            }
        };
        let webquery = webquery(&var)?;
        Ok(Self {
            port,
            data_dir,
            public_url,
            passkeys,
            mail,
            webquery,
        })
    }
}

/// `TEAMSPEAK_WEBQUERY_URL`, with `TEAMSPEAK_WEBQUERY_SOCKET` and `TEAMSPEAK_WEBQUERY_KEY`
/// beside it. A socket that isn't there yet is fine: until it is, the chat calls answer 503.
fn webquery(var: &impl Fn(&str) -> Option<String>) -> Result<Option<WebQuery>, String> {
    let socket = var("TEAMSPEAK_WEBQUERY_SOCKET").map(|path| PathBuf::from(path.trim()));
    let key = var("TEAMSPEAK_WEBQUERY_KEY").map(|key| key.trim().to_string());
    let Some(url) = var("TEAMSPEAK_WEBQUERY_URL") else {
        if socket.is_some() || key.is_some() {
            return Err("TEAMSPEAK_WEBQUERY_SOCKET and TEAMSPEAK_WEBQUERY_KEY need \
                TEAMSPEAK_WEBQUERY_URL beside them, such as http://127.0.0.1:10080/1"
                .into());
        }
        return Ok(None);
    };
    let url = Url::parse(url.trim()).map_err(|e| {
        format!("TEAMSPEAK_WEBQUERY_URL must be a URL such as http://127.0.0.1:10080/1: {e}")
    })?;
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
        return Err(
            "TEAMSPEAK_WEBQUERY_URL must be an http or https URL such as \
            http://127.0.0.1:10080/1"
                .into(),
        );
    }
    if socket.is_some() && !cfg!(unix) {
        return Err("TEAMSPEAK_WEBQUERY_SOCKET works on Linux and macOS only".into());
    }
    Ok(Some(WebQuery { url, socket, key }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(vars: &[(&str, &str)]) -> Result<Config, String> {
        Config::from_lookup(|name| {
            vars.iter()
                .find(|(k, _)| *k == name)
                .map(|(_, v)| v.to_string())
        })
    }

    #[test]
    fn it_needs_exactly_one_way_to_send_codes() {
        assert!(config(&[]).is_err());
        assert!(config(&[("DEV_CODE", "123456"), ("RESEND_API_KEY", "k")]).is_err());
        assert!(config(&[("RESEND_API_KEY", "k")]).is_err());
        assert!(config(&[("DEV_CODE", "12345")]).is_err());
        let ok = config(&[("DEV_CODE", "123456")]).unwrap();
        assert_eq!(ok.port, 8787);
        assert!(ok.passkeys);
        assert_eq!(ok.public_url.as_str(), "http://localhost:8787/");
    }

    #[test]
    fn passkeys_can_be_turned_off() {
        let off = config(&[("DEV_CODE", "123456"), ("PASSKEYS", "off")]).unwrap();
        assert!(!off.passkeys);
        assert!(config(&[("DEV_CODE", "123456"), ("PASSKEYS", "maybe")]).is_err());
    }

    #[test]
    fn the_webquery_is_optional_but_needs_its_url() {
        let none = config(&[("DEV_CODE", "123456")]).unwrap();
        assert!(none.webquery.is_none());
        assert!(config(&[("DEV_CODE", "123456"), ("TEAMSPEAK_WEBQUERY_KEY", "k")]).is_err());
        assert!(config(&[("DEV_CODE", "123456"), ("TEAMSPEAK_WEBQUERY_URL", "10080")]).is_err());
        let set = config(&[
            ("DEV_CODE", "123456"),
            ("TEAMSPEAK_WEBQUERY_URL", "http://127.0.0.1:10080/1"),
            ("TEAMSPEAK_WEBQUERY_KEY", "secret"),
        ])
        .unwrap();
        let webquery = set.webquery.unwrap();
        assert_eq!(webquery.url.as_str(), "http://127.0.0.1:10080/1");
        assert_eq!(webquery.key.as_deref(), Some("secret"));
        // The key never reaches a log line through Debug.
        assert!(!format!("{webquery:?}").contains("secret"));
    }
}
