//! The newest release of the app, for the website's download button. A task asks GitHub for it every
//! few minutes; nobody who visits the website waits for that.
//!
//! Which release is newest is where GitHub's `releases/latest` leads. That doesn't count against
//! the API's 60 requests an hour, which this server's network shares with the update mirror. The
//! API is only asked about a release it hasn't been asked about yet: when it came out, how large it
//! is, and how many there are by now.

use std::{
    sync::{Mutex, MutexGuard},
    time::Duration,
};

use reqwest::{Client, StatusCode, header, redirect};
use serde::{Deserialize, Serialize};

/// The file the website offers.
const FILE: &str = "Flexspeak-windows-x64.zip";
/// Where GitHub has the newest one, whichever that is.
pub const NEWEST: &str = "https://github.com/zirkumflex-group/flexspeak/releases/latest/download/\
                          Flexspeak-windows-x64.zip";

/// Where releases are looked up. Tests have their own.
#[derive(Debug, Clone)]
pub struct Sources {
    /// The repository on GitHub, and in its API.
    pub github: String,
    pub api: String,
    /// The update mirror, which has the newest few releases and sends them faster.
    pub mirror: String,
}

impl Default for Sources {
    fn default() -> Self {
        Self {
            github: "https://github.com/zirkumflex-group/flexspeak".into(),
            api: "https://api.github.com/repos/zirkumflex-group/flexspeak".into(),
            mirror: "https://updates.zirkumflex.io/flexspeak".into(),
        }
    }
}

/// The newest release, as far as it is known.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Release {
    /// Such as `v0.1.0-build.181`.
    pub tag: String,
    /// The number at its end.
    pub build: u64,
    /// When it came out, as GitHub writes it: `2026-12-25T17:03:12Z`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
    /// How large the download is.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bytes: Option<u64>,
    /// How many releases there are.
    #[serde(skip)]
    pub count: Option<u64>,
    #[serde(skip)]
    url: String,
}

/// What was found last.
#[derive(Default)]
pub struct Releases(Mutex<Option<Release>>);

impl Releases {
    fn lock(&self) -> MutexGuard<'_, Option<Release>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn newest(&self) -> Option<Release> {
        self.lock().clone()
    }

    /// Where to download the newest one.
    pub fn url(&self) -> String {
        self.lock()
            .as_ref()
            .map_or_else(|| NEWEST.into(), |release| release.url.clone())
    }

    /// Looks once, and keeps what it finds.
    pub async fn look(&self, http: &Client, from: &Sources) -> Result<(), String> {
        let (tag, build) = newest_tag(http, &from.github).await?;
        let url = url(http, from, &tag).await;
        let release = match self.newest() {
            Some(known) if known.tag == tag && known.at.is_some() => Release { url, ..known },
            before => {
                let details = details(http, &from.api, &tag).await.unwrap_or_default();
                Release {
                    tag,
                    build,
                    at: details.at,
                    bytes: details.bytes,
                    // While the API doesn't say, there are at least as many as before.
                    count: details.count.or(before.and_then(|before| before.count)),
                    url,
                }
            }
        };
        *self.lock() = Some(release);
        Ok(())
    }
}

/// A client that says where a redirect leads instead of following it.
pub fn client() -> Result<Client, String> {
    Client::builder()
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(15))
        .redirect(redirect::Policy::none())
        .user_agent("flexspeak-backend")
        .build()
        .map_err(|e| format!("could not set up asking for releases: {e}"))
}

/// The build number of a tag such as `v0.1.0-build.181`. Nothing else is a release.
fn build(tag: &str) -> Option<u64> {
    let (version, build) = tag.strip_prefix('v')?.split_once("-build.")?;
    let numbers =
        |text: &str| !text.is_empty() && text.split('.').all(|part| part.parse::<u32>().is_ok());
    (numbers(version) && numbers(build)).then(|| build.parse().ok())?
}

async fn newest_tag(http: &Client, github: &str) -> Result<(String, u64), String> {
    let answer = http
        .head(format!("{github}/releases/latest"))
        .send()
        .await
        .map_err(|e| format!("GitHub can't be reached: {}", e.without_url()))?;
    (answer.headers().get(header::LOCATION))
        .and_then(|to| to.to_str().ok())
        .and_then(|to| to.rsplit_once("/releases/tag/"))
        .and_then(|(_, tag)| Some((tag.to_owned(), build(tag)?)))
        .ok_or_else(|| format!("GitHub names no newest release ({})", answer.status()))
}

/// The mirror's copy, or GitHub's while the mirror has none.
async fn url(http: &Client, from: &Sources, tag: &str) -> String {
    let mirrored = format!("{}/{tag}/{FILE}", from.mirror);
    match http.head(&mirrored).send().await {
        Ok(answer) if answer.status() == StatusCode::OK => mirrored,
        _ => format!("{}/releases/download/{tag}/{FILE}", from.github),
    }
}

#[derive(Default)]
struct Details {
    at: Option<String>,
    bytes: Option<u64>,
    count: Option<u64>,
}

#[derive(Deserialize)]
struct Listed {
    tag_name: String,
    published_at: Option<String>,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    size: u64,
}

/// What GitHub's list of releases says about `tag`, one release to a page: its number of pages is
/// the number of releases.
async fn details(http: &Client, api: &str, tag: &str) -> Option<Details> {
    let answer = http
        .get(format!("{api}/releases?per_page=1"))
        .header(header::ACCEPT, "application/vnd.github+json")
        .send()
        .await
        .ok()?
        .error_for_status()
        .ok()?;
    let count = (answer.headers().get(header::LINK))
        .and_then(|links| links.to_str().ok())
        .and_then(last_page);
    let [listed] = answer.json::<[Listed; 1]>().await.ok()?;
    (listed.tag_name == tag).then(|| Details {
        at: listed.published_at,
        bytes: (listed.assets.iter())
            .find(|asset| asset.name == FILE)
            .map(|asset| asset.size),
        count,
    })
}

/// The page number of `<https://…&page=160>; rel="last"`.
fn last_page(links: &str) -> Option<u64> {
    let last = (links.split(',')).find(|link| link.contains("rel=\"last\""))?;
    let (url, _) = last.trim().strip_prefix('<')?.split_once('>')?;
    let (_, query) = url.split_once('?')?;
    (query.split('&'))
        .find_map(|pair| pair.strip_prefix("page="))?
        .parse()
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        Json, Router,
        extract::Path,
        http::StatusCode,
        response::IntoResponse,
        routing::{get, head},
    };
    use serde_json::json;
    use std::sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    };

    #[test]
    fn only_a_build_is_a_release() {
        assert_eq!(build("v0.1.0-build.181"), Some(181));
        for wrong in [
            "",
            "v1",
            "0.1.0-build.1",
            "v0.1.0-build.",
            "v0.1.0-build.x",
            "v0.1.0-build.1/../../evil",
            "v..-build.1",
        ] {
            assert_eq!(build(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn the_last_page_is_the_number_of_releases() {
        let links = "<https://api.github.com/repositories/1/releases?per_page=1&page=2>; \
                     rel=\"next\", <https://api.github.com/repositories/1/releases?per_page=1&\
                     page=160>; rel=\"last\"";
        assert_eq!(last_page(links), Some(160));
        assert_eq!(
            last_page("<https://a/?page=7&per_page=1>; rel=\"last\""),
            Some(7)
        );
        assert_eq!(last_page("<https://a/?page=2>; rel=\"next\""), None);
    }

    /// GitHub, its API and the mirror as one server, whose newest build is `newest`.
    async fn pretend(newest: Arc<AtomicU64>, asked: Arc<AtomicU64>) -> Sources {
        let tag = |newest: &AtomicU64| format!("v0.1.0-build.{}", newest.load(Ordering::SeqCst));
        let latest = {
            let newest = newest.clone();
            move || async move {
                let to = format!("https://github.com/o/r/releases/tag/{}", tag(&newest));
                (StatusCode::FOUND, [("location", to)]).into_response()
            }
        };
        let list = move || async move {
            asked.fetch_add(1, Ordering::SeqCst);
            let body = json!([{
                "tag_name": tag(&newest),
                "published_at": "2026-12-25T17:03:12Z",
                "assets": [{ "name": "Flexspeak-windows-x64.zip", "size": 43_000_000 }],
            }]);
            let link = "<http://x/releases?per_page=1&page=160>; rel=\"last\"";
            ([("link", link)], Json(body)).into_response()
        };
        // It has the first build only.
        let mirrored = |Path((tag, _)): Path<(String, String)>| async move {
            if tag.ends_with(".181") {
                StatusCode::OK
            } else {
                StatusCode::NOT_FOUND
            }
        };
        let app = Router::new()
            .route("/github/releases/latest", get(latest))
            .route("/api/releases", get(list))
            .route("/mirror/{tag}/{file}", head(mirrored));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let at = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(axum::serve(listener, app).into_future());
        Sources {
            github: format!("{at}/github"),
            api: format!("{at}/api"),
            mirror: format!("{at}/mirror"),
        }
    }

    #[tokio::test]
    async fn the_newest_release_comes_from_the_mirror_once_it_has_it() {
        let (newest, asked) = (
            Arc::new(AtomicU64::new(181)),
            Arc::new(AtomicU64::default()),
        );
        let from = pretend(newest.clone(), asked.clone()).await;
        let releases = Releases::default();
        assert_eq!(releases.url(), NEWEST);
        let http = client().unwrap();
        releases.look(&http, &from).await.unwrap();
        let found = releases.newest().unwrap();
        assert_eq!((found.build, found.count), (181, Some(160)));
        assert_eq!(found.at.as_deref(), Some("2026-12-25T17:03:12Z"));
        assert_eq!(found.bytes, Some(43_000_000));
        assert_eq!(
            releases.url(),
            format!("{}/v0.1.0-build.181/Flexspeak-windows-x64.zip", from.mirror)
        );

        // The same one again asks nothing of the API.
        releases.look(&http, &from).await.unwrap();
        assert_eq!(asked.load(Ordering::SeqCst), 1);

        newest.store(182, Ordering::SeqCst);
        releases.look(&http, &from).await.unwrap();
        assert_eq!(asked.load(Ordering::SeqCst), 2);
        assert_eq!(
            releases.url(),
            format!(
                "{}/releases/download/v0.1.0-build.182/Flexspeak-windows-x64.zip",
                from.github
            )
        );
    }

    #[tokio::test]
    async fn what_was_found_stays_while_github_is_away() {
        let newest = Arc::new(AtomicU64::new(181));
        let mut from = pretend(newest, Arc::default()).await;
        let releases = Releases::default();
        let http = client().unwrap();
        // Without the API the release still counts; only what it knew is missing.
        let api = std::mem::replace(&mut from.api, "http://127.0.0.1:1".into());
        releases.look(&http, &from).await.unwrap();
        assert_eq!(releases.newest().unwrap().count, None);
        from.api = api;
        releases.look(&http, &from).await.unwrap();
        let found = releases.newest();
        assert_eq!(found.as_ref().unwrap().count, Some(160));
        from.github = "http://127.0.0.1:1".into();
        assert!(releases.look(&http, &from).await.is_err());
        assert_eq!(releases.newest(), found);
    }
}
