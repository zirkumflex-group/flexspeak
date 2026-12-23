//! Tells open apps about a release the moment it's on the mirror, so none of them has to keep
//! asking.
//!
//! Caddy passes on two calls:
//!
//! - `GET /flexspeak/live` stays open as server-sent events: the tag of the release that is out,
//!   at once and again whenever it changes. Comments in between keep the connection alive.
//! - `POST /flexspeak/released` comes from the release workflow and means "look now". It carries
//!   nothing and is trusted with nothing: it only makes the next look at GitHub come sooner, so
//!   it needs no secret.
//!
//! One thread for each open app, which spends its time asleep. A tag from here is only a hint:
//! the app asks GitHub what the latest release is before it does anything.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

/// Below the 125 s after which Cloudflare gives up on a silent origin, and the app's own limit
/// (`LIVE_SILENCE` in apps/desktop/src/updater.rs).
const BEAT: Duration = Duration::from_secs(30);
/// An open stream keeps Caddy's old configuration in memory after a reload, so none lasts for
/// good. The app connects again by itself.
const LIFETIME: Duration = Duration::from_secs(30 * 60);
/// Connections at once. Past it new ones are dropped, and those apps find the release with
/// their regular check.
const CONNECTIONS: usize = 512;
/// How long a request may take to arrive, and an answer to be taken.
const TIMEOUT: Duration = Duration::from_secs(10);
/// Far more than the headers Caddy sends.
const REQUEST_LIMIT: u64 = 32 * 1024;

#[derive(Default)]
struct State {
    /// The release that is out, once known.
    tag: Option<String>,
    /// Someone said there is a new one.
    poked: bool,
    connections: usize,
}

/// What the look at GitHub and the open connections share.
#[derive(Default)]
pub struct Live {
    state: Mutex<State>,
    changed: Condvar,
}

impl Live {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Sleeps while `idle` holds, for at most `limit`.
    fn sleep_while(
        &self,
        limit: Duration,
        idle: impl FnMut(&mut State) -> bool,
    ) -> MutexGuard<'_, State> {
        self.changed
            .wait_timeout_while(self.lock(), limit, idle)
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .0
    }

    /// Tells every open connection that `tag` is out, unless they know.
    pub fn announce(&self, tag: &str) {
        let mut state = self.lock();
        if state.tag.as_deref() != Some(tag) {
            state.tag = Some(tag.to_owned());
            self.changed.notify_all();
        }
    }

    fn poke(&self) {
        self.lock().poked = true;
        self.changed.notify_all();
    }

    /// Waits for a poke, for at most `limit`. Whether one came, also since the last call.
    fn poked(&self, limit: Duration) -> bool {
        std::mem::take(&mut self.sleep_while(limit, |state| !state.poked).poked)
    }

    fn stream(&self, out: &mut impl Write, beat: Duration, lifetime: Duration) -> io::Result<()> {
        out.write_all(
            b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\
              Cache-Control: no-store\r\nConnection: close\r\n\r\n:\n\n",
        )?;
        let ends = Instant::now() + lifetime;
        let mut told = None;
        while Instant::now() < ends {
            let tag = self
                .sleep_while(beat, |state| state.tag == told)
                .tag
                .clone();
            match &tag {
                Some(tag) if told.as_ref() != Some(tag) => write!(out, "data: {tag}\n\n")?,
                _ => out.write_all(b":\n\n")?,
            }
            out.flush()?;
            told = tag;
        }
        Ok(())
    }

    fn answer(&self, mut connection: &TcpStream) -> io::Result<()> {
        connection.set_read_timeout(Some(TIMEOUT))?;
        connection.set_write_timeout(Some(TIMEOUT))?;
        connection.set_nodelay(true)?;
        let mut request = BufReader::new(connection.take(REQUEST_LIMIT));
        let mut first = String::new();
        request.read_line(&mut first)?;
        // The headers say nothing that matters here, but closing with some unread would reset
        // the connection under the answer.
        let mut line = String::new();
        while request.read_line(&mut line)? > 2 {
            line.clear();
        }
        let mut words = first.split_whitespace();
        match (words.next(), words.next()) {
            (Some("GET"), Some("/flexspeak/live")) => self.stream(&mut connection, BEAT, LIFETIME),
            (Some("POST"), Some("/flexspeak/released")) => {
                self.poke();
                empty(connection, "202 Accepted")
            }
            _ => empty(connection, "404 Not Found"),
        }
    }
}

fn empty(mut connection: &TcpStream, status: &str) -> io::Result<()> {
    connection.write_all(
        format!("HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").as_bytes(),
    )
}

/// Answers connections for good, each on a thread of its own.
pub fn serve(listener: &TcpListener, live: &Arc<Live>) {
    for connection in listener.incoming() {
        let Ok(connection) = connection else {
            // Out of file handles, most likely: let some close.
            thread::sleep(Duration::from_secs(1));
            continue;
        };
        {
            let mut state = live.lock();
            if state.connections >= CONNECTIONS {
                continue;
            }
            state.connections += 1;
        }
        let one = Counted(live.clone());
        // A thread that can't start drops `one`, and with it the count.
        let _ = thread::Builder::new()
            .name("live".into())
            .stack_size(128 * 1024)
            // An app that went away is not an error.
            .spawn(move || one.0.answer(&connection));
    }
}

/// One of the open connections, for as long as it exists.
struct Counted(Arc<Live>);

impl Drop for Counted {
    fn drop(&mut self) {
        self.0.lock().connections -= 1;
    }
}

/// How often to look at GitHub.
#[derive(Clone, Copy)]
pub struct Pace {
    /// Without a word from the release workflow.
    pub every: Duration,
    /// The least time between two looks, however many pokes come in.
    pub apart: Duration,
    /// How long a poke keeps it looking until something new is there, as GitHub may take a
    /// moment to show a release everywhere.
    pub hurry: Duration,
}

/// Calls `look` for good at that pace. It returns the tag that is out, if it found one.
pub fn keep_looking(live: &Live, pace: Pace, mut look: impl FnMut() -> Option<String>) -> ! {
    let mut known = None;
    let mut hurry_until = Instant::now();
    loop {
        let tag = look();
        if tag.is_some() && tag != known {
            known = tag;
            hurry_until = Instant::now();
        }
        thread::sleep(pace.apart);
        let wait = if Instant::now() < hurry_until {
            Duration::ZERO
        } else {
            pace.every
        };
        if live.poked(wait) {
            hurry_until = Instant::now() + pace.hurry;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use super::*;

    const LONG: Duration = Duration::from_secs(20);

    fn started() -> (Arc<Live>, std::net::SocketAddr) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let live = Arc::new(Live::default());
        let served = live.clone();
        thread::spawn(move || serve(&listener, &served));
        (live, address)
    }

    fn ask(address: std::net::SocketAddr, line: &str) -> BufReader<TcpStream> {
        let mut connection = TcpStream::connect(address).unwrap();
        connection.set_read_timeout(Some(LONG)).unwrap();
        write!(
            connection,
            "{line} HTTP/1.1\r\nHost: x\r\nX-Other: y\r\n\r\n"
        )
        .unwrap();
        BufReader::new(connection)
    }

    /// The next tag an open connection is sent.
    fn next_tag(stream: &mut BufReader<TcpStream>) -> String {
        loop {
            let mut line = String::new();
            assert!(stream.read_line(&mut line).unwrap() > 0, "still open");
            if let Some(tag) = line.strip_prefix("data: ") {
                return tag.trim_end().to_owned();
            }
        }
    }

    #[test]
    fn every_open_app_hears_of_a_release_at_once_and_a_late_one_when_it_connects() {
        let (live, address) = started();
        let mut early = ask(address, "GET /flexspeak/live");
        let mut head = String::new();
        early.read_line(&mut head).unwrap();
        assert_eq!(
            head, "HTTP/1.1 200 OK\r\n",
            "answered before any tag is known"
        );
        live.announce("v0.1.0-build.8");
        assert_eq!(next_tag(&mut early), "v0.1.0-build.8");
        let mut late = ask(address, "GET /flexspeak/live");
        assert_eq!(next_tag(&mut late), "v0.1.0-build.8");
        // Said twice, sent once.
        live.announce("v0.1.0-build.8");
        live.announce("v0.1.0-build.9");
        assert_eq!(next_tag(&mut early), "v0.1.0-build.9");
        assert_eq!(next_tag(&mut late), "v0.1.0-build.9");
    }

    #[test]
    fn a_stream_beats_while_nothing_happens_and_ends_after_its_lifetime() {
        let live = Live::default();
        live.announce("v0.1.0-build.8");
        let mut out = Vec::new();
        live.stream(
            &mut out,
            Duration::from_millis(5),
            Duration::from_millis(60),
        )
        .unwrap();
        let text = String::from_utf8(out).unwrap();
        let (head, body) = text.split_once("\r\n\r\n").unwrap();
        assert!(head.contains("Content-Type: text/event-stream"), "{head}");
        assert_eq!(body.matches("data: v0.1.0-build.8\n\n").count(), 1);
        assert!(body.ends_with(":\n\n:\n\n"), "{body:?}");
    }

    #[test]
    fn anything_else_is_not_found_and_closed_connections_are_forgotten() {
        let (live, address) = started();
        for line in [
            "GET /",
            "POST /flexspeak/live",
            "GET /flexspeak/released",
            "",
        ] {
            let mut text = String::new();
            ask(address, line).read_to_string(&mut text).unwrap();
            assert!(text.starts_with("HTTP/1.1 404 "), "{line}: {text}");
        }
        let started = Instant::now();
        while live.lock().connections > 0 {
            assert!(started.elapsed() < LONG, "connections are counted down");
            thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn a_poke_brings_the_next_look_forward_and_keeps_looking_until_something_is_new() {
        let (live, address) = started();
        let (looked, looks) = mpsc::channel();
        let pace = Pace {
            every: Duration::from_secs(3600),
            apart: Duration::from_millis(1),
            hurry: LONG,
        };
        let watched = live.clone();
        thread::spawn(move || {
            let mut count = 0;
            keep_looking(&watched, pace, || {
                count += 1;
                let _ = looked.send(count);
                // GitHub shows the new release only at the third look after the poke.
                Some(if count < 4 { "old" } else { "new" }.to_owned())
            })
        });
        assert_eq!(looks.recv_timeout(LONG), Ok(1));
        assert!(
            looks.recv_timeout(Duration::from_millis(100)).is_err(),
            "nothing to look for until the hour is up"
        );
        let mut text = String::new();
        ask(address, "POST /flexspeak/released")
            .read_to_string(&mut text)
            .unwrap();
        assert!(text.starts_with("HTTP/1.1 202 "), "{text}");
        for look in 2..=4 {
            assert_eq!(looks.recv_timeout(LONG), Ok(look));
        }
        assert!(
            looks.recv_timeout(Duration::from_millis(100)).is_err(),
            "found, so it rests again"
        );
    }
}
