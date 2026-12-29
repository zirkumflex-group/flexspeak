//! One file on its way to the server: sent in parts, and gone on with after a lost connection.

use std::collections::VecDeque;
use std::fs::File;
use std::future::Future;
use std::io::{Read, Seek, SeekFrom};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll, ready};
use std::time::{Duration, Instant};

use bytes::Bytes;
use flexspeak_api::{CHAT_FILE_CHUNK, ChatFile};
use reqwest::{StatusCode, Url, header};

use super::{
    CANCEL, CHUNK, CHUNK_FOR, CHUNK_TIME, Failure, PROGRESS, RETRIES, RETRY_UNIT, SPEED_OVER,
    Source, cannot_read,
};
use crate::backend_api;
use crate::pacing::{PIECE, Pace};

/// Sends `source` to Files as `room` says, in chunks of [`CHUNK`] bytes and more, from the start
/// or, when `resume`, from where Files has it, as fast as `pace` lets it. `on_progress` hears
/// the bytes handed over so far, corrected by what Files has after each chunk, and the speed.
/// After a request breaks, nothing more is sent until Files says where the file ends
/// ([`where_it_ends`]); the file fails once that has happened five times in a row with nothing
/// more getting there. `cancel` stops it at once and gives the room up.
pub async fn upload(
    room: &ChatFile,
    source: &Source,
    size: u64,
    resume: bool,
    cancel: &AtomicBool,
    pace: &Arc<Pace>,
    on_progress: &dyn Fn(u64, Option<f64>),
) -> Result<(), Failure> {
    if !safe(&room.upload_url) || !safe(&room.link) {
        return Err(Failure::Gone(
            "Zirkumflex Files gave an address that isn't safe to send to.".into(),
        ));
    }
    let client =
        backend_api::sending_client().map_err(|problem| Failure::Broke(problem.message))?;
    let reader = Reader::open(source).map_err(Failure::Broke)?;
    tokio::select! {
        biased;
        () = stopped(cancel) => {
            // The request under way was dropped, which ends it here; Files may take a moment.
            give_up(&client, room).await;
            Err(Failure::Stopped)
        }
        sent = send(&client, room, &reader, size, resume, pace, on_progress) => sent,
    }
}

/// Waits until the file is taken off.
async fn stopped(cancel: &AtomicBool) {
    while !cancel.load(Ordering::SeqCst) {
        tokio::time::sleep(CANCEL).await;
    }
}

/// The sending itself, for as long as [`upload`] lets it.
pub(super) async fn send(
    client: &reqwest::Client,
    room: &ChatFile,
    reader: &Reader,
    size: u64,
    resume: bool,
    pace: &Arc<Pace>,
    on_progress: &dyn Fn(u64, Option<f64>),
) -> Result<(), Failure> {
    let mut offset = 0;
    let mut tries = 0;
    if resume {
        offset = match head(client, room).await {
            Ok(at) if at <= size => at,
            Ok(_) => return Err(Failure::Gone(odd())),
            Err(Broken::Again(why)) => where_it_ends(client, room, size, &mut tries, why).await?,
            Err(Broken::Final(why)) => return Err(Failure::Gone(why)),
        };
        on_progress(offset, None);
    }
    let mut speed = Speed::new(Instant::now());
    let mut chunk = CHUNK;
    let mut tick = tokio::time::interval_at(tokio::time::Instant::now() + PROGRESS, PROGRESS);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    while offset < size {
        let end = size.min(offset + chunk);
        let handed = Arc::new(Handed {
            to: AtomicU64::new(offset),
            unread: Mutex::default(),
        });
        let part = Part {
            reader: reader.clone(),
            at: offset,
            end,
            handed: handed.clone(),
            pace: pace.clone(),
            waiting: None,
        };
        let started = Instant::now();
        let mut answer = std::pin::pin!(patch(client, room, offset, part));
        let answer = loop {
            tokio::select! {
                biased;
                answer = &mut answer => break answer,
                _ = tick.tick() => {
                    let at = handed.to.load(Ordering::Relaxed);
                    on_progress(at, speed.at(at, Instant::now()));
                }
            }
        };
        if let Some(why) = handed.unread().take() {
            return Err(Failure::Broke(why));
        }
        match answer {
            Ok(Some(at)) if at > offset && at <= size => {
                chunk = next_chunk(at - offset, started.elapsed());
                offset = at;
                tries = 0;
                on_progress(offset, speed.at(offset, Instant::now()));
            }
            Ok(_) => return Err(Failure::Gone(odd())),
            Err(Broken::Final(why)) => return Err(Failure::Gone(why)),
            Err(Broken::Again(why)) => {
                let at = where_it_ends(client, room, size, &mut tries, why).await?;
                if at > offset {
                    // Some of it got there: the line is slow, not broken.
                    tries = 0;
                }
                offset = at;
                chunk = CHUNK;
                on_progress(offset, speed.at(offset, Instant::now()));
            }
        }
    }
    Ok(())
}

/// How much the next request carries, after `sent` bytes took this long.
pub(super) fn next_chunk(sent: u64, took: Duration) -> u64 {
    let bytes = u128::from(sent) * CHUNK_FOR.as_millis() / took.as_millis().max(1);
    u64::try_from(bytes)
        .unwrap_or(CHAT_FILE_CHUNK)
        .clamp(CHUNK, CHAT_FILE_CHUNK)
}

/// How fast a file goes, over the last [`SPEED_OVER`].
pub(super) struct Speed {
    started: Instant,
    seen: VecDeque<(Instant, u64)>,
}

impl Speed {
    pub(super) fn new(started: Instant) -> Self {
        Self {
            started,
            seen: VecDeque::new(),
        }
    }

    /// Bytes a second now that `bytes` are handed over, once there is enough to go by. The first
    /// second isn't: the system takes the first bytes into its buffer faster than they leave.
    pub(super) fn at(&mut self, bytes: u64, now: Instant) -> Option<f64> {
        if now.saturating_duration_since(self.started) < Duration::from_secs(1) {
            return None;
        }
        if self.seen.back().is_some_and(|(_, last)| *last > bytes) {
            // Files had less than was handed over.
            self.seen.clear();
        }
        self.seen.push_back((now, bytes));
        while self
            .seen
            .get(1)
            .is_some_and(|(at, _)| now.saturating_duration_since(*at) >= SPEED_OVER)
        {
            self.seen.pop_front();
        }
        let (since, from) = self.seen.front()?;
        let seconds = now.saturating_duration_since(*since).as_secs_f64();
        (seconds >= 1.0).then(|| (bytes - from) as f64 / seconds)
    }
}

/// Where Files has the file end, asked after a request broke: all or part of the broken chunk
/// may have arrived. Nothing more is sent until Files answers, because once it holds the whole
/// file it turns a chunk away (404), and while it takes a whole file in, which for a big one
/// can outlast the last chunk's answer, `HEAD` answers 503 until it's done. Waits [`RETRIES`]
/// between askings, counting on from `tries`.
async fn where_it_ends(
    client: &reqwest::Client,
    room: &ChatFile,
    size: u64,
    tries: &mut usize,
    mut why: String,
) -> Result<u64, Failure> {
    loop {
        let Some(wait) = RETRIES.get(*tries) else {
            tracing::warn!(
                target: "flexspeak::chat",
                tries = RETRIES.len(),
                "A chat file stopped on its way to Zirkumflex Files: {why}"
            );
            return Err(Failure::Broke(
                "The connection to Zirkumflex Files keeps breaking. Try again to carry on.".into(),
            ));
        };
        *tries += 1;
        tokio::time::sleep(RETRY_UNIT * *wait).await;
        match head(client, room).await {
            Ok(at) if at <= size => return Ok(at),
            Ok(_) => return Err(Failure::Gone(odd())),
            Err(Broken::Final(gone)) => return Err(Failure::Gone(gone)),
            Err(Broken::Again(again)) => why = again,
        }
    }
}

fn odd() -> String {
    "Zirkumflex Files took the file in a way this app can't follow. Try again.".into()
}

/// Why a request broke: worth trying again, or not.
enum Broken {
    Again(String),
    Final(String),
}

/// Whether an address Files gave may be sent to: https, or plain http to this computer for a
/// test server.
pub(super) fn safe(url: &str) -> bool {
    Url::parse(url).is_ok_and(|url| match url.scheme() {
        "https" => url.host().is_some(),
        "http" => matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]")),
        _ => false,
    })
}

/// What an answer's status means for the upload.
fn status_of(status: StatusCode) -> Result<(), Broken> {
    match status {
        status if status.is_success() => Ok(()),
        // Files has a different end than this chunk started from: ask, then carry on there.
        StatusCode::CONFLICT => Err(Broken::Again("the offsets disagree".into())),
        // The request before this one broke, and Files hasn't noticed yet.
        StatusCode::LOCKED => Err(Broken::Again("Files still holds the upload".into())),
        StatusCode::NOT_FOUND | StatusCode::GONE => Err(Broken::Final(
            "Zirkumflex Files no longer holds room for it. Try again.".into(),
        )),
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => Err(Broken::Final(
            "Zirkumflex Files turned the upload down. Try again.".into(),
        )),
        StatusCode::PAYLOAD_TOO_LARGE => Err(Broken::Final(
            "Zirkumflex Files took no more of it. Try again.".into(),
        )),
        status if status.is_server_error() || status == StatusCode::TOO_MANY_REQUESTS => {
            Err(Broken::Again(format!("Files answered {}", status.as_u16())))
        }
        status => Err(Broken::Final(format!(
            "Zirkumflex Files turned the upload down ({}).",
            status.as_u16()
        ))),
    }
}

/// What became of a chunk's body, which the request keeps to itself.
struct Handed {
    /// Where the file ends once all that was handed over is there.
    to: AtomicU64,
    /// Why the file couldn't be read, in words fit to show.
    unread: Mutex<Option<String>>,
}

impl Handed {
    fn unread(&self) -> MutexGuard<'_, Option<String>> {
        self.unread.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// One chunk's body. It is read and handed over a piece at a time, when the connection asks for
/// more and the pace allows it, so a slow line shows how far it is and never has much waiting.
struct Part {
    reader: Reader,
    at: u64,
    end: u64,
    handed: Arc<Handed>,
    pace: Arc<Pace>,
    /// The next piece, and when it goes.
    waiting: Option<(usize, Pin<Box<tokio::time::Sleep>>)>,
}

impl http_body::Body for Part {
    type Data = Bytes;
    type Error = std::io::Error;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        context: &mut Context<'_>,
    ) -> Poll<Option<Result<http_body::Frame<Bytes>, std::io::Error>>> {
        let part = &mut *self;
        if part.at >= part.end {
            return Poll::Ready(None);
        }
        let mut piece = PIECE;
        if part.waiting.is_none() {
            let (size, wait) = part.pace.next(Instant::now());
            piece = size;
            if !wait.is_zero() {
                part.waiting = Some((size, Box::pin(tokio::time::sleep(wait))));
            }
        }
        if let Some((size, wait)) = &mut part.waiting {
            ready!(wait.as_mut().poll(context));
            piece = *size;
            part.waiting = None;
        }
        let length = (part.end - part.at).min(piece as u64);
        Poll::Ready(Some(match part.reader.read(part.at, length) {
            Ok(bytes) => {
                part.at += length;
                part.handed.to.store(part.at, Ordering::Relaxed);
                Ok(http_body::Frame::data(bytes.into()))
            }
            Err(why) => {
                *part.handed.unread() = Some(why);
                Err(std::io::ErrorKind::Other.into())
            }
        }))
    }

    fn is_end_stream(&self) -> bool {
        self.at >= self.end
    }

    /// Known, so the request says how long it is, which Files wants.
    fn size_hint(&self) -> http_body::SizeHint {
        http_body::SizeHint::with_exact(self.end - self.at)
    }
}

/// One chunk at `offset`; Files answers where the file now ends.
async fn patch(
    client: &reqwest::Client,
    room: &ChatFile,
    offset: u64,
    part: Part,
) -> Result<Option<u64>, Broken> {
    let response = client
        .patch(&room.upload_url)
        .bearer_auth(&room.upload_token)
        .header("Tus-Resumable", "1.0.0")
        .header("Upload-Offset", offset.to_string())
        .header(header::CONTENT_TYPE, "application/offset+octet-stream")
        .timeout(CHUNK_TIME)
        .body(reqwest::Body::wrap(part))
        .send()
        .await
        .map_err(|error| Broken::Again(backend_api::describe(&error.without_url())))?;
    status_of(response.status())?;
    Ok(offset_of(&response))
}

/// How much of the file Files holds.
async fn head(client: &reqwest::Client, room: &ChatFile) -> Result<u64, Broken> {
    let response = client
        .head(&room.upload_url)
        .bearer_auth(&room.upload_token)
        .header("Tus-Resumable", "1.0.0")
        .timeout(Duration::from_secs(30))
        .send()
        .await
        .map_err(|error| Broken::Again(backend_api::describe(&error.without_url())))?;
    status_of(response.status())?;
    offset_of(&response).ok_or_else(|| Broken::Final(odd()))
}

/// Gives back the room of an upload taken off while it wasn't on its way.
pub async fn give_up_room(room: &ChatFile) {
    if !safe(&room.upload_url) {
        return;
    }
    if let Ok(client) = backend_api::client() {
        give_up(&client, room).await;
    }
}

/// A stopped upload's room goes back; if Files can't be told, it lets the room go in a day.
async fn give_up(client: &reqwest::Client, room: &ChatFile) {
    for wait in [0, 1, 4] {
        tokio::time::sleep(RETRY_UNIT * wait).await;
        let answer = client
            .delete(&room.upload_url)
            .bearer_auth(&room.upload_token)
            .header("Tus-Resumable", "1.0.0")
            .timeout(Duration::from_secs(10))
            .send()
            .await;
        let again =
            |answer: reqwest::Response| matches!(status_of(answer.status()), Err(Broken::Again(_)));
        if !answer.map_or(true, again) {
            break;
        }
    }
}

fn offset_of(response: &reqwest::Response) -> Option<u64> {
    response
        .headers()
        .get("Upload-Offset")?
        .to_str()
        .ok()?
        .trim()
        .parse()
        .ok()
}

/// Reads a file's pieces where they fall, so a broken chunk can be read again.
#[derive(Clone)]
pub(super) enum Reader {
    File(Arc<File>),
    Bytes(Arc<[u8]>),
}

impl Reader {
    pub(super) fn open(source: &Source) -> Result<Self, String> {
        let file = match source {
            Source::Bytes(bytes) => return Ok(Reader::Bytes(bytes.clone())),
            Source::Path(path) => File::open(path).map(Arc::new),
            // The same open file: it has no name to open it by, and one upload at a time reads it.
            Source::Zip(zip) => Ok(zip.clone()),
            Source::Folder(_) => Err(std::io::ErrorKind::IsADirectory.into()),
        };
        file.map(Reader::File).map_err(|error| cannot_read(&error))
    }

    pub(super) fn read(&self, offset: u64, length: u64) -> Result<Vec<u8>, String> {
        let changed = || "The file changed while it was being sent.".to_owned();
        match self {
            Reader::File(file) => {
                let mut chunk = vec![0; usize::try_from(length).map_err(|_| changed())?];
                let mut file = &**file;
                file.seek(SeekFrom::Start(offset))
                    .and_then(|_| file.read_exact(&mut chunk))
                    .map_err(|error| match error.kind() {
                        std::io::ErrorKind::UnexpectedEof => changed(),
                        _ => cannot_read(&error),
                    })?;
                Ok(chunk)
            }
            Reader::Bytes(bytes) => {
                let start = usize::try_from(offset).map_err(|_| changed())?;
                let end = start + usize::try_from(length).map_err(|_| changed())?;
                bytes
                    .get(start..end)
                    .map(<[u8]>::to_vec)
                    .ok_or_else(changed)
            }
        }
    }
}
