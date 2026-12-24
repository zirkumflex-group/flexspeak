//! Everything fetched over the network: which release is the latest, what GitHub's API says
//! about it, the files in parallel byte ranges, and the check of each published file through
//! the public address. Only anonymous requests to public addresses; no credentials anywhere.

use std::fs::{self, File};
use std::io::{self, Read};
use std::os::unix::fs::FileExt;
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::Value;
use ureq::Agent;
use ureq::http::Response;

use crate::publish::sha256_file;
use crate::release::{CHECKSUMS, REPOSITORY, tag_key};
use crate::{Error, log};

/// The page that redirects to the release GitHub marks latest.
pub fn latest_url() -> String {
    format!("https://github.com/{REPOSITORY}/releases/latest")
}

/// A file every release has. GitHub sends it on to its CDN once the release is published, and
/// says 404 for a draft or a tag without a release.
pub fn checksums_url(tag: &str) -> String {
    format!("https://github.com/{REPOSITORY}/releases/download/{tag}/{CHECKSUMS}")
}

/// What GitHub's API says about one release.
pub fn release_url(tag: &str) -> String {
    format!("https://api.github.com/repos/{REPOSITORY}/releases/tags/{tag}")
}

/// Files are fetched in parts of this size, several at once: GitHub's release CDN is slow per
/// connection.
pub const PART: u64 = 4 * 1024 * 1024;
const CONNECTIONS: usize = 8;
const ATTEMPTS: u32 = 3;
const USER_AGENT: &str = "flexspeak-update-mirror/1";
/// The longest wait for a connection or for the next bytes of an answer, like a socket
/// timeout: a slow transfer is fine, a stalled one is not.
const TIMEOUT: Duration = Duration::from_secs(60);
const WARM_TIMEOUT: Duration = Duration::from_secs(120);
/// Far more than a checksums file or the release JSON needs; reading stops there, so a runaway
/// answer can't fill the memory the service is allowed.
const TEXT_LIMIT: u64 = 1024 * 1024;
const JSON_LIMIT: u64 = 16 * 1024 * 1024;

/// The HTTP client. Statuses are checked by the callers, so a 304 or a 206 is an answer like
/// any other. Redirects (GitHub's downloads go to its CDN) are followed and keep `Range`.
pub fn agent() -> Agent {
    Agent::config_builder()
        .user_agent(USER_AGENT)
        .http_status_as_error(false)
        .timeout_connect(Some(TIMEOUT))
        .timeout_per_read(Some(TIMEOUT))
        .build()
        .new_agent()
}

fn header<'a>(response: &'a Response<ureq::Body>, name: &str) -> Option<&'a str> {
    response
        .headers()
        .get(name)
        .and_then(|value| value.to_str().ok())
}

/// Reads at most `limit` bytes of an answer.
fn read_limited(response: &mut Response<ureq::Body>, limit: u64) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    response
        .body_mut()
        .as_reader()
        .take(limit)
        .read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// The tag of the release GitHub marks latest, read from where its page redirects to. Not from
/// the API: that allows 60 anonymous requests an hour from one network and counts unchanged
/// (304) answers too, and the apps in the same house share them.
pub fn latest_tag(agent: &Agent, url: &str) -> Result<String, Error> {
    let response = agent.head(url).config().max_redirects(0).build().call()?;
    header(&response, "Location")
        .and_then(|page| page.rsplit_once("/releases/tag/"))
        .map(|(_, tag)| tag.to_owned())
        .filter(|tag| tag_key(tag).is_some())
        .ok_or_else(|| {
            Error::new(format!(
                "GitHub answered {} without naming the latest release.",
                response.status().as_u16()
            ))
        })
}

/// Whether the release whose checksums are at `url` is published. Not from the API either.
pub fn is_out(agent: &Agent, url: &str) -> Result<bool, Error> {
    let response = agent.head(url).config().max_redirects(0).build().call()?;
    Ok(response.status().is_redirection())
}

/// What GitHub's API says about the release at `url`.
pub fn release(agent: &Agent, url: &str) -> Result<Value, Error> {
    let mut response = agent
        .get(url)
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .call()?;
    if !response.status().is_success() {
        return Err(Error::new(format!(
            "GitHub answered {} for the latest release.",
            response.status().as_u16()
        )));
    }
    Ok(serde_json::from_slice(&read_limited(
        &mut response,
        JSON_LIMIT,
    )?)?)
}

/// A small text file, such as the checksums.
pub fn read_text(agent: &Agent, url: &str) -> Result<String, Error> {
    let mut response = agent.get(url).call()?;
    if !response.status().is_success() {
        return Err(Error::new(format!(
            "{url} answered {}.",
            response.status().as_u16()
        )));
    }
    String::from_utf8(read_limited(&mut response, TEXT_LIMIT)?)
        .map_err(|_| Error::new(format!("{url} is not UTF-8 text.")))
}

/// Why one attempt at a part failed: worth another try (the network, a server error), or not
/// (an answer that will be just as wrong next time).
enum Failure {
    Retry(Error),
    Fail(Error),
}

impl<E: Into<Error>> From<E> for Failure {
    fn from(error: E) -> Self {
        Self::Retry(error.into())
    }
}

fn fetch_part_once(
    agent: &Agent,
    url: &str,
    file: &File,
    start: u64,
    end: u64,
) -> Result<(), Failure> {
    let last = end - 1;
    let mut response = agent
        .get(url)
        .header("Range", format!("bytes={start}-{last}"))
        .call()?;
    let status = response.status().as_u16();
    if status >= 400 {
        return Err(Failure::Retry(Error::new(format!("HTTP {status}"))));
    }
    let content_range = header(&response, "Content-Range").unwrap_or("");
    if status != 206 || !content_range.starts_with(&format!("bytes {start}-{last}/")) {
        return Err(Failure::Fail(Error::new(format!(
            "{url} ignored a range request."
        ))));
    }
    // One byte more than asked for, to notice a server that sends too much.
    let data = read_limited(&mut response, end - start + 1)?;
    if data.len() as u64 != end - start {
        return Err(Failure::Fail(Error::new(format!(
            "A part of {url} was {} of {} bytes.",
            data.len(),
            end - start
        ))));
    }
    file.write_all_at(&data, start)?;
    Ok(())
}

/// One part, tried up to three times while the failure is the network's.
fn fetch_part(
    agent: &Agent,
    url: &str,
    file: &File,
    start: u64,
    end: u64,
    backoff: Duration,
) -> Result<(), Error> {
    let mut attempt = 0;
    loop {
        match fetch_part_once(agent, url, file, start, end) {
            Ok(()) => return Ok(()),
            Err(Failure::Fail(error)) => return Err(error),
            Err(Failure::Retry(error)) => {
                attempt += 1;
                if attempt == ATTEMPTS {
                    return Err(Error::new(format!("Cannot download {url}: {error}")));
                }
                thread::sleep(backoff * 2 * attempt);
            }
        }
    }
}

/// Fetches `size` bytes of `url` into `path` in parallel parts.
pub fn download(agent: &Agent, url: &str, size: u64, path: &Path) -> Result<(), Error> {
    download_in_parts(agent, url, size, path, PART, Duration::from_secs(1))
}

/// [`download`] with the part size and the retry delay (doubled per attempt) as parameters.
pub fn download_in_parts(
    agent: &Agent,
    url: &str,
    size: u64,
    path: &Path,
    part: u64,
    backoff: Duration,
) -> Result<(), Error> {
    let file = File::create(path)?;
    file.set_len(size)?;
    let parts: Vec<(u64, u64)> = (0..size)
        .step_by(part as usize)
        .map(|start| (start, (start + part).min(size)))
        .collect();
    let next = AtomicUsize::new(0);
    let stop = AtomicBool::new(false);
    let first_error = Mutex::new(None);
    thread::scope(|scope| {
        for _ in 0..CONNECTIONS.min(parts.len()) {
            scope.spawn(|| {
                while !stop.load(Ordering::Relaxed) {
                    let Some(&(start, end)) = parts.get(next.fetch_add(1, Ordering::Relaxed))
                    else {
                        return;
                    };
                    if let Err(error) = fetch_part(agent, url, &file, start, end, backoff) {
                        stop.store(true, Ordering::Relaxed);
                        first_error
                            .lock()
                            .unwrap_or_else(|poisoned| poisoned.into_inner())
                            .get_or_insert(error);
                    }
                }
            });
        }
    });
    match first_error
        .into_inner()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
    {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

/// Fetches each published file of `tag` through the public address and checks it is the file
/// on disk. This warms Cloudflare's cache and checks the whole path the app will use.
pub fn warm(agent: &Agent, public: &str, root: &Path, tag: &str) -> Result<(), Error> {
    let mut paths: Vec<_> = fs::read_dir(root.join(tag))?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<Result<_, _>>()?;
    paths.sort();
    for path in paths {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let url = format!("{public}/{tag}/{name}");
        let started = Instant::now();
        let mut response = agent
            .get(&url)
            .config()
            .timeout_per_read(Some(WARM_TIMEOUT))
            .build()
            .call()?;
        if !response.status().is_success() {
            return Err(Error::new(format!(
                "{url} answered {}.",
                response.status().as_u16()
            )));
        }
        let cache = header(&response, "CF-Cache-Status")
            .unwrap_or("-")
            .to_owned();
        let mut context = aws_lc_rs::digest::Context::new(&aws_lc_rs::digest::SHA256);
        let mut reader = response.body_mut().as_reader();
        let mut buffer = vec![0; 1024 * 1024];
        loop {
            let read = reader.read(&mut buffer)?;
            if read == 0 {
                break;
            }
            context.update(&buffer[..read]);
        }
        if crate::hex(context.finish().as_ref()) != sha256_file(&path)? {
            return Err(Error::new(format!(
                "{url} does not serve the published file."
            )));
        }
        log(&format!(
            "checked {url} ({:.1} s, cache {cache})",
            started.elapsed().as_secs_f64()
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use std::sync::Arc;
    use std::sync::atomic::AtomicU32;

    use super::*;
    use crate::tests::TestDir;

    struct Request {
        path: String,
        headers: HashMap<String, String>,
    }

    /// A plain-HTTP server on a free local port answering every request with `answer`'s
    /// status, headers and body. It lives until the test process ends.
    fn serve(
        answer: impl Fn(&Request) -> (u16, Vec<(String, String)>, Vec<u8>) + Send + Sync + 'static,
    ) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let answer = Arc::new(answer);
        thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let answer = answer.clone();
                thread::spawn(move || {
                    let mut reader = BufReader::new(stream.try_clone().unwrap());
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap();
                    let path = line.split(' ').nth(1).unwrap_or("/").to_owned();
                    let mut headers = HashMap::new();
                    loop {
                        line.clear();
                        reader.read_line(&mut line).unwrap();
                        let Some((name, value)) = line.trim_end().split_once(':') else {
                            break;
                        };
                        headers.insert(name.to_ascii_lowercase(), value.trim().to_owned());
                    }
                    let (status, extra, body) = answer(&Request { path, headers });
                    let mut head = format!(
                        "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n",
                        body.len()
                    );
                    for (name, value) in extra {
                        head.push_str(&format!("{name}: {value}\r\n"));
                    }
                    head.push_str("\r\n");
                    let _ = stream.write_all(head.as_bytes());
                    let _ = stream.write_all(&body);
                });
            }
        });
        format!("http://{address}")
    }

    /// Answers a `Range` request with that part of `body`.
    fn ranged(body: &[u8], request: &Request) -> (u16, Vec<(String, String)>, Vec<u8>) {
        let range = request
            .headers
            .get("range")
            .and_then(|range| range.strip_prefix("bytes="))
            .unwrap();
        let (start, last) = range.split_once('-').unwrap();
        let (start, last): (usize, usize) = (start.parse().unwrap(), last.parse().unwrap());
        let headers = vec![(
            "Content-Range".to_owned(),
            format!("bytes {start}-{last}/{}", body.len()),
        )];
        (206, headers, body[start..=last].to_vec())
    }

    #[test]
    fn a_file_comes_in_parts_and_a_failed_part_is_tried_again() {
        let body: Vec<u8> = (0..=255).cycle().take(1000).collect();
        let served = body.clone();
        let failures = AtomicU32::new(0);
        let url = serve(move |request| {
            // The part at 70 fails once with a server error.
            if request.headers["range"].starts_with("bytes=70-")
                && failures.fetch_add(1, Ordering::Relaxed) == 0
            {
                return (503, vec![], vec![]);
            }
            ranged(&served, request)
        });
        let dir = TestDir::new();
        let path = dir.path().join("file");
        download_in_parts(
            &agent(),
            &format!("{url}/file"),
            body.len() as u64,
            &path,
            70,
            Duration::ZERO,
        )
        .unwrap();
        assert_eq!(fs::read(&path).unwrap(), body);
    }

    #[test]
    fn a_server_that_ignores_ranges_or_sends_too_much_fails_the_download() {
        let dir = TestDir::new();
        let path = dir.path().join("file");
        let whole = serve(|_| (200, vec![], b"whole file".to_vec()));
        let error = download_in_parts(&agent(), &whole, 10, &path, 4, Duration::ZERO).unwrap_err();
        assert!(
            error.to_string().contains("ignored a range request"),
            "{error}"
        );

        let long = serve(|request| {
            let (status, headers, mut body) = ranged(b"0123456789", request);
            body.push(b'!');
            (status, headers, body)
        });
        // Equal parts, so whichever fails first says the same.
        let error = download_in_parts(&agent(), &long, 10, &path, 5, Duration::ZERO).unwrap_err();
        assert!(error.to_string().contains("was 6 of 5 bytes"), "{error}");
    }

    #[test]
    fn the_latest_tag_is_where_the_release_page_redirects_to() {
        let to = |location: &'static str| {
            serve(move |_| {
                (
                    302,
                    vec![("Location".to_owned(), location.to_owned())],
                    vec![],
                )
            })
        };
        let tagged = to("https://github.com/o/r/releases/tag/v0.1.0-build.9");
        assert_eq!(latest_tag(&agent(), &tagged).unwrap(), "v0.1.0-build.9");
        // No release yet, a tag of another shape, and a page that doesn't redirect.
        for url in [
            to("https://github.com/o/r/releases"),
            to("https://github.com/o/r/releases/tag/v9/../../x"),
            serve(|_| (429, vec![], vec![])),
        ] {
            let error = latest_tag(&agent(), &url).unwrap_err().to_string();
            assert!(error.contains("without naming the latest"), "{error}");
        }
    }

    #[test]
    fn a_release_is_out_once_its_checksums_are_sent_on_to_the_cdn() {
        for (status, out) in [(302, true), (404, false), (429, false)] {
            let url = serve(move |_| {
                let to = ("Location".to_owned(), "https://cdn.example/x".to_owned());
                (status, vec![to], vec![])
            });
            assert_eq!(is_out(&agent(), &url).unwrap(), out, "{status}");
        }
    }

    #[test]
    fn a_release_is_read_from_the_api_and_a_refusal_is_an_error() {
        let url = serve(|_| (200, vec![], br#"{"tag_name": "v0.1.0-build.9"}"#.to_vec()));
        let read = release(&agent(), &url).unwrap();
        assert_eq!(read["tag_name"], "v0.1.0-build.9");
        let failing = serve(|_| (403, vec![], b"rate limited".to_vec()));
        assert_eq!(
            release(&agent(), &failing).unwrap_err().to_string(),
            "GitHub answered 403 for the latest release."
        );
    }

    #[test]
    fn warming_checks_what_the_public_address_serves() {
        let root = TestDir::new();
        fs::create_dir(root.path().join("v0.1.0-build.9")).unwrap();
        fs::write(
            root.path().join("v0.1.0-build.9/Flexspeak-windows-x64.zip"),
            b"zip bytes",
        )
        .unwrap();
        let good = serve(|request| {
            assert_eq!(
                request.path,
                "/flexspeak/v0.1.0-build.9/Flexspeak-windows-x64.zip"
            );
            (
                200,
                vec![("CF-Cache-Status".to_owned(), "MISS".to_owned())],
                b"zip bytes".to_vec(),
            )
        });
        warm(
            &agent(),
            &format!("{good}/flexspeak"),
            root.path(),
            "v0.1.0-build.9",
        )
        .unwrap();

        let stale = serve(|_| (200, vec![], b"old bytes".to_vec()));
        let error = warm(
            &agent(),
            &format!("{stale}/flexspeak"),
            root.path(),
            "v0.1.0-build.9",
        )
        .unwrap_err();
        assert!(
            error
                .to_string()
                .contains("does not serve the published file"),
            "{error}"
        );
    }
}
