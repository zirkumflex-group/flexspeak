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

/// Zirkumflex Files, where the files sent in chat go.
#[derive(Clone)]
pub struct ChatFiles {
    /// Files' address, such as `https://files.zirkumflex.io`; with `socket`, only a name.
    pub url: Url,
    /// A Unix socket to reach it through instead of the network, such as a proxy that adds the
    /// key. Linux and macOS only.
    pub socket: Option<PathBuf>,
    /// The chat service key, sent as `Authorization: Bearer`; left out when a proxy adds it.
    pub key: Option<String>,
    /// How many bytes of files one account may send in a day.
    pub daily_bytes: u64,
}

impl std::fmt::Debug for ChatFiles {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ChatFiles")
            .field("url", &self.url.as_str())
            .field("socket", &self.socket)
            .field("key", &self.key.as_ref().map(|_| "(set)"))
            .field("daily_bytes", &self.daily_bytes)
            .finish()
    }
}

/// An account's allowance for chat files in a day, in GB, unless `CHAT_FILES_DAILY_GB` says.
/// Twice the largest file, so anything Files takes can be sent.
pub const CHAT_FILES_DAILY_GB: u64 = 50;

#[derive(Debug, Clone)]
pub struct Config {
    pub port: u16,
    /// Where the database (`flexspeak.sqlite`) lives.
    pub data_dir: PathBuf,
    /// The server's own origin. The passkey relying party's id and origin come from it.
    pub public_url: Url,
    /// The website's origin (`apps/web`), if this server has one. Without it the website's calls
    /// answer 404 and no cookie signs anyone in.
    pub site_url: Option<Url>,
    /// Whether a sign-in by code must be finished by creating a passkey.
    pub passkeys: bool,
    pub mail: Mail,
    /// Where saved channel chat checks who is in which channel. Without it the chat calls
    /// answer 404 and everything else works.
    pub webquery: Option<WebQuery>,
    /// Where files sent in chat go. Without it `chat/files` answers 404.
    pub chat_files: Option<ChatFiles>,
}

impl Config {
    /// Reads `PORT`, `DATA_DIR`, `PUBLIC_URL`, `SITE_URL`, `PASSKEYS`, `RESEND_API_KEY`,
    /// `MAIL_FROM`, `DEV_CODE`, the `TEAMSPEAK_WEBQUERY_*` three and the `CHAT_FILES_*` four. The
    /// error says, in words fit for a log, what is wrong.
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
        let site_url = var("SITE_URL").map(|url| site_url(&url)).transpose()?;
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
        let chat_files = chat_files(&var)?;
        if chat_files.is_some() && webquery.is_none() {
            return Err(
                "CHAT_FILES_URL needs TEAMSPEAK_WEBQUERY_URL too: a file is sent in a \
                channel, and the WebQuery says who is in it"
                    .into(),
            );
        }
        Ok(Self {
            port,
            data_dir,
            public_url,
            site_url,
            passkeys,
            mail,
            webquery,
            chat_files,
        })
    }
}

/// `SITE_URL`: an origin and nothing more. People sign in there with a cookie, so it has to be
/// `https` anywhere but on this computer.
fn site_url(text: &str) -> Result<Url, String> {
    let wrong = "SITE_URL must be the website's address and nothing more, such as \
        https://flexspeak.example.com";
    let url = Url::parse(text.trim()).map_err(|e| format!("{wrong}: {e}"))?;
    let local = matches!(url.host_str(), Some("localhost" | "127.0.0.1"));
    let secure = url.scheme() == "https" || (url.scheme() == "http" && local);
    if !secure {
        return Err("SITE_URL must start with https://, or be http://localhost".into());
    }
    let bare = url.path() == "/" && url.query().is_none() && url.fragment().is_none();
    if !bare || !url.username().is_empty() {
        return Err(wrong.into());
    }
    Ok(url)
}

/// `CHAT_FILES_URL`, with `CHAT_FILES_SOCKET`, `CHAT_FILES_KEY` and `CHAT_FILES_DAILY_GB` beside
/// it. As with the WebQuery, a socket that isn't there yet is fine.
fn chat_files(var: &impl Fn(&str) -> Option<String>) -> Result<Option<ChatFiles>, String> {
    let socket = var("CHAT_FILES_SOCKET").map(|path| PathBuf::from(path.trim()));
    let key = var("CHAT_FILES_KEY").map(|key| key.trim().to_string());
    let daily = var("CHAT_FILES_DAILY_GB");
    let Some(url) = var("CHAT_FILES_URL") else {
        if socket.is_some() || key.is_some() || daily.is_some() {
            return Err(
                "CHAT_FILES_SOCKET, CHAT_FILES_KEY and CHAT_FILES_DAILY_GB need \
                CHAT_FILES_URL beside them, such as https://files.zirkumflex.io"
                    .into(),
            );
        }
        return Ok(None);
    };
    let url = Url::parse(url.trim()).map_err(|e| {
        format!("CHAT_FILES_URL must be a URL such as https://files.zirkumflex.io: {e}")
    })?;
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
        return Err(
            "CHAT_FILES_URL must be an http or https URL such as https://files.zirkumflex.io"
                .into(),
        );
    }
    if socket.is_some() && !cfg!(unix) {
        return Err("CHAT_FILES_SOCKET works on Linux and macOS only".into());
    }
    let daily_gb = match daily {
        Some(gb) => gb
            .trim()
            .parse::<u64>()
            .ok()
            .filter(|gb| (1..=1_000_000).contains(gb))
            .ok_or_else(|| {
                format!("CHAT_FILES_DAILY_GB must be a whole number of GB, not {gb:?}")
            })?,
        None => CHAT_FILES_DAILY_GB,
    };
    Ok(Some(ChatFiles {
        url,
        socket,
        key,
        daily_bytes: daily_gb * 1_000_000_000,
    }))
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
    fn the_website_is_optional_and_only_an_origin() {
        let site = |url: &str| {
            config(&[("DEV_CODE", "123456"), ("SITE_URL", url)]).map(|config| config.site_url)
        };
        assert!(
            config(&[("DEV_CODE", "123456")])
                .unwrap()
                .site_url
                .is_none()
        );
        for fine in ["https://flexspeak.example.com", "http://localhost:4321/"] {
            assert!(site(fine).unwrap().is_some(), "{fine}");
        }
        for wrong in [
            "flexspeak.example.com",
            "http://flexspeak.example.com",
            "https://flexspeak.example.com/stats",
            "https://flexspeak.example.com/?a=b",
            "https://sam@flexspeak.example.com",
            "ftp://localhost",
        ] {
            assert!(site(wrong).is_err(), "{wrong}");
        }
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

    #[test]
    fn chat_files_need_their_url_and_the_webquery() {
        let webquery = ("TEAMSPEAK_WEBQUERY_URL", "http://127.0.0.1:10080/1");
        let none = config(&[("DEV_CODE", "123456"), webquery]).unwrap();
        assert!(none.chat_files.is_none());
        assert!(config(&[("DEV_CODE", "123456"), ("CHAT_FILES_KEY", "k")]).is_err());
        // Files go in a channel, so without the WebQuery there's no one to check.
        assert!(
            config(&[
                ("DEV_CODE", "123456"),
                ("CHAT_FILES_URL", "https://files.example")
            ])
            .is_err()
        );
        assert!(
            config(&[
                ("DEV_CODE", "123456"),
                webquery,
                ("CHAT_FILES_URL", "https://files.example"),
                ("CHAT_FILES_DAILY_GB", "lots"),
            ])
            .is_err()
        );
        let set = config(&[
            ("DEV_CODE", "123456"),
            webquery,
            ("CHAT_FILES_URL", "https://files.example"),
            ("CHAT_FILES_KEY", "files-secret"),
        ])
        .unwrap();
        let files = set.chat_files.unwrap();
        assert_eq!(files.url.as_str(), "https://files.example/");
        assert_eq!(files.daily_bytes, CHAT_FILES_DAILY_GB * 1_000_000_000);
        assert!(!format!("{files:?}").contains("files-secret"));
        let less = config(&[
            ("DEV_CODE", "123456"),
            webquery,
            ("CHAT_FILES_URL", "https://files.example"),
            ("CHAT_FILES_DAILY_GB", "10"),
        ])
        .unwrap();
        assert_eq!(less.chat_files.unwrap().daily_bytes, 10_000_000_000);
    }
}
