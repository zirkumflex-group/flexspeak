//! Fetching a shared file, or as much of it as is shown: asked for, read within its limits,
//! decoded, and saved whole.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use futures::FutureExt;
use reqwest::{StatusCode, header};

use super::archives::zip;
use super::{
    Body, DECODE_BYTES, FETCH_LIMIT, FULL, Failure, Fetched, Grant, IMAGE_BYTES, Job, Kind, ORIGIN,
    Picture, TEXT_BYTES, THUMBNAIL,
};
use crate::backend_api;

pub(super) fn client() -> Result<reqwest::Client, Failure> {
    // Its read timeout ends a download that stalls, and a stop is seen with the next chunk.
    backend_api::client().map_err(|problem| Failure::Broken(problem.message))
}

/// Opens a link as the browser's page does, for its grant to read the file.
async fn claim(client: &reqwest::Client, token: &str) -> Result<Grant, Failure> {
    let body = serde_json::json!({ "token": token }).to_string();
    let response = client
        .post(format!("{ORIGIN}/api/v1/shares/claim"))
        .header(header::CONTENT_TYPE, "application/json")
        // Files takes a link's claim only as its own page sends it.
        .header(header::ORIGIN, ORIGIN)
        .header("Sec-Fetch-Site", "same-origin")
        .header("Sec-Fetch-Mode", "cors")
        .header("Sec-Fetch-Dest", "empty")
        .body(body)
        .send()
        .await
        .map_err(|error| broken("open", &error))?;
    status(&response)?;
    let cookie = response
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .filter_map(|value| value.split(';').next())
        .map(str::trim)
        .filter(|pair| pair.contains('='))
        .collect::<Vec<_>>()
        .join("; ");
    let bytes = response
        .bytes()
        .await
        .map_err(|error| broken("open", &error))?;
    let odd = || Failure::Broken("Zirkumflex Files answered oddly.".into());
    let answer: serde_json::Value = serde_json::from_slice(&bytes).map_err(|_| odd())?;
    let download = answer["downloadUrl"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    // Only a path on Files itself, so the grant is never sent anywhere else.
    if !download.starts_with("/api/v1/shares/") || download.contains("..") || cookie.is_empty() {
        return Err(odd());
    }
    let expires_at = answer["expiresAt"]
        .as_str()
        .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
        .map_or(0, |at| at.timestamp());
    Ok(Grant {
        name: answer["fileName"].as_str().unwrap_or_default().to_owned(),
        size: answer["sizeBytes"].as_u64().unwrap_or_default(),
        expires_at,
        download,
        cookie,
    })
}

fn status(response: &reqwest::Response) -> Result<(), Failure> {
    let wait = || {
        response
            .headers()
            .get(header::RETRY_AFTER)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.trim().parse().ok())
            .unwrap_or(60)
    };
    let status = response.status();
    if !status.is_success() {
        tracing::debug!(
            target: "flexspeak::chat",
            status = status.as_u16(),
            "chat file request turned away"
        );
    }
    match status {
        status if status.is_success() => Ok(()),
        StatusCode::NOT_FOUND | StatusCode::BAD_REQUEST | StatusCode::GONE => Err(Failure::Gone),
        StatusCode::TOO_MANY_REQUESTS | StatusCode::SERVICE_UNAVAILABLE => {
            Err(Failure::Busy(wait()))
        }
        status => Err(Failure::Broken(format!(
            "Zirkumflex Files answered {}.",
            status.as_u16()
        ))),
    }
}

fn broken(doing: &str, error: &reqwest::Error) -> Failure {
    let why = if error.is_timeout() {
        "Zirkumflex Files took too long."
    } else if error.is_connect() {
        "Zirkumflex Files can't be reached."
    } else {
        "The download broke off."
    };
    tracing::debug!(target: "flexspeak::chat", doing, why, "chat file request failed");
    Failure::Broken(why.into())
}

/// The file's download, `range` of it when given, at most `limit` bytes; with whether the
/// answer is that range (206) rather than the whole file.
pub(super) async fn read(
    client: &reqwest::Client,
    grant: &Grant,
    range: Option<String>,
    limit: u64,
) -> Result<(bool, Vec<u8>), Failure> {
    let mut request = client
        .get(format!("{ORIGIN}{}", grant.download))
        .header(header::COOKIE, &grant.cookie);
    if let Some(range) = range {
        request = request.header(header::RANGE, range);
    }
    let mut response = request
        .send()
        .await
        .map_err(|error| broken("read", &error))?;
    status(&response)?;
    let partial = response.status() == StatusCode::PARTIAL_CONTENT;
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|error| broken("read", &error))?
    {
        bytes.extend_from_slice(&chunk);
        if bytes.len() as u64 >= limit {
            bytes.truncate(limit as usize);
            break;
        }
    }
    Ok((partial, bytes))
}

/// Runs a load to its end: a panic in a decoder becomes a failure, and a load that takes too
/// long stops, so every preview reports back.
async fn guarded<T>(load: impl Future<Output = Result<T, Failure>>) -> Result<T, Failure> {
    let load = std::panic::AssertUnwindSafe(tokio::time::timeout(FETCH_LIMIT, load));
    match load.catch_unwind().await {
        Ok(Ok(result)) => result,
        Ok(Err(_)) => Err(Failure::Broken("Zirkumflex Files took too long.".into())),
        Err(_) => Err(Failure::Broken("The file couldn't be shown.".into())),
    }
}

/// Loads one file's preview. Runs on a worker: pictures are decoded here.
pub async fn fetch(job: Job) -> Result<Fetched, Failure> {
    guarded(async move {
        let client = client()?;
        let grant = claim(&client, &job.token).await?;
        let body = match job.kind {
            _ if grant.size == 0 => Body::None,
            Kind::Image if grant.size <= IMAGE_BYTES => {
                let (_, bytes) = read(&client, &grant, None, IMAGE_BYTES).await?;
                match decode(&bytes, THUMBNAIL) {
                    Some((thumbnail, natural)) => Body::Image { thumbnail, natural },
                    None => Body::None,
                }
            }
            Kind::Text(_) | Kind::Markdown => {
                let range = format!("bytes=0-{}", TEXT_BYTES - 1);
                let (_, bytes) = read(&client, &grant, Some(range), TEXT_BYTES).await?;
                text(&bytes, grant.size > bytes.len() as u64)
            }
            Kind::Zip => zip(&client, &grant).await?,
            _ => Body::None,
        };
        tracing::debug!(
            target: "flexspeak::chat",
            kind = job.kind.word(),
            size = grant.size,
            "chat file previewed"
        );
        Ok(Fetched {
            name: grant.name,
            size: grant.size,
            expires_at: grant.expires_at,
            body,
        })
    })
    .await
}

/// Opens a link for a download: the file's own name and size, and the grant to read it.
pub async fn open(token: String) -> Result<Grant, Failure> {
    guarded(async move { claim(&client()?, &token).await }).await
}

/// Loads a picture again and decodes it at full size, for the viewer.
pub async fn fetch_full(token: String) -> Result<Picture, Failure> {
    guarded(async move {
        let client = client()?;
        let grant = claim(&client, &token).await?;
        if grant.size > IMAGE_BYTES {
            return Err(Failure::Broken(
                "The picture is too big to show here.".into(),
            ));
        }
        let (_, bytes) = read(&client, &grant, None, IMAGE_BYTES).await?;
        decode(&bytes, FULL)
            .map(|(picture, _)| picture)
            .ok_or_else(|| Failure::Broken("The picture didn't open.".into()))
    })
    .await
}

/// One picture decodes at a time, so two big ones never need their memory at once.
static DECODING: Mutex<()> = Mutex::new(());

/// Decodes a picture, turned as its camera says, no larger than `longest` pixels on its longer
/// side, with its own size (as shown, turned). Refuses a picture that would take more than
/// [`DECODE_BYTES`] to decode.
pub fn decode(bytes: &[u8], longest: u32) -> Option<(Picture, (u32, u32))> {
    use image::{DynamicImage, ImageDecoder, ImageReader, Limits, metadata::Orientation};
    let _one = DECODING
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut reader = ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(16_384);
    limits.max_image_height = Some(16_384);
    limits.max_alloc = Some(DECODE_BYTES);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().ok()?;
    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let mut picture = DynamicImage::from_decoder(decoder).ok()?;
    picture.apply_orientation(orientation);
    let natural = (picture.width(), picture.height());
    let picture = if natural.0.max(natural.1) <= longest {
        picture
    } else if natural.0.max(natural.1) >= longest * 2 {
        // Each pixel counted once: fast, and smooth enough at half the size or less.
        picture.thumbnail(longest, longest)
    } else {
        picture.resize(longest, longest, image::imageops::FilterType::Triangle)
    };
    let rgba = picture.into_rgba8();
    Some((
        Picture {
            width: rgba.width(),
            height: rgba.height(),
            rgba: rgba.into_raw(),
        },
        natural,
    ))
}

/// The start of a text file, when it is text: no NUL bytes, and UTF-8 apart from a character
/// the read cut in half.
pub(super) fn text(bytes: &[u8], cut: bool) -> Body {
    if bytes.contains(&0) {
        return Body::None;
    }
    let text = match std::str::from_utf8(bytes) {
        Ok(text) => text,
        // A character cut in half at the end of the read is fine; anything else isn't text.
        Err(error) if cut && error.error_len().is_none() => {
            std::str::from_utf8(&bytes[..error.valid_up_to()]).unwrap_or_default()
        }
        Err(_) => return Body::None,
    };
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    // A file read in part ends at its last whole line.
    let text = match (cut, text.rfind('\n')) {
        (true, Some(end)) => text[..end].strip_suffix('\r').unwrap_or(&text[..end]),
        _ => text,
    };
    let text = text.replace("\r\n", "\n");
    if text.trim().is_empty() {
        return Body::None;
    }
    Body::Text { text, cut }
}

/// Saves a file to `path` on the grant its link opened with, reporting the bytes in so far
/// and the whole size. Written beside it under a temporary name first, so a broken download
/// never leaves a file that looks whole.
pub async fn save(
    token: &str,
    grant: Grant,
    path: &Path,
    stop: &AtomicBool,
    progress: &dyn Fn(u64, u64),
) -> Result<(), Failure> {
    let client = client()?;
    let mut grant = grant;
    let mut tries = 0;
    let mut response = loop {
        tries += 1;
        let response = client
            .get(format!("{ORIGIN}{}", grant.download))
            .header(header::COOKIE, &grant.cookie)
            .send()
            .await
            .map_err(|error| broken("save", &error))?;
        match status(&response) {
            Ok(()) => break response,
            // A grant starts a download only for a few minutes after the link opened, and the
            // save dialog may have been open longer: the link is opened again, once.
            Err(Failure::Gone) if tries == 1 => grant = claim(&client, token).await?,
            // Files is busy for a moment: three of this address's downloads are running.
            Err(Failure::Busy(wait)) if tries <= 5 && wait <= 10 => {
                tokio::time::sleep(Duration::from_secs(wait.max(1))).await;
            }
            Err(failure) => return Err(failure),
        }
        if stop.load(Ordering::Relaxed) {
            return Err(Failure::Broken("Stopped.".into()));
        }
    };
    let cannot_write = |error: std::io::Error| {
        tracing::info!(target: "flexspeak::chat", kind = ?error.kind(), "a chat file couldn't be written");
        let why = crate::file_words::why(&error);
        Failure::Broken(format!("The file can't be saved there: {why}."))
    };
    let partial = partial_path(path);
    let mut file = std::fs::File::create(&partial).map_err(cannot_write)?;
    let written = async {
        let mut got = 0;
        let mut told = Instant::now();
        progress(0, grant.size);
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|error| broken("save", &error))?
        {
            if stop.load(Ordering::Relaxed) {
                return Err(Failure::Broken("Stopped.".into()));
            }
            file.write_all(&chunk).map_err(cannot_write)?;
            got += chunk.len() as u64;
            if told.elapsed() >= Duration::from_millis(250) {
                told = Instant::now();
                progress(got, grant.size);
            }
        }
        if got != grant.size {
            return Err(Failure::Broken("The download broke off.".into()));
        }
        file.flush().map_err(cannot_write)?;
        Ok(())
    }
    .await;
    drop(file);
    let result = written.and_then(|()| std::fs::rename(&partial, path).map_err(cannot_write));
    match &result {
        Ok(()) => tracing::info!(target: "flexspeak::chat", size = grant.size, "chat file saved"),
        Err(_) => {
            let _ = std::fs::remove_file(&partial);
        }
    }
    result
}

/// `report.pdf` is written as `report.pdf.part` until it is whole.
pub(super) fn partial_path(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".part");
    path.with_file_name(name)
}

/// The name to offer in the save dialog: the file's own, safe for any file system.
pub fn save_name(name: &str) -> String {
    let name: String = name
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    let name = name.trim().trim_matches('.');
    if name.is_empty() {
        "file".into()
    } else {
        name.to_owned()
    }
}
