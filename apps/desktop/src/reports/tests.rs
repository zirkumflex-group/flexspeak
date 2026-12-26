use std::io::Write as _;

use super::*;

const SINCE: i64 = 1_798_099_200; // 2026-12-24 08:00 UTC, 9:00 in the logs below.

/// A folder of its own, gone at the end of the test.
struct Folder(PathBuf);

impl Folder {
    fn new() -> Self {
        use std::sync::atomic::{AtomicU32, Ordering};
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        let name = format!("flexspeak-reports-{}-{number}", std::process::id());
        let path = std::env::temp_dir().join(name);
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Logs, and the file that is otherwise beside the settings.
struct Logs {
    folder: Folder,
    seen: String,
}

fn at(clock: &str) -> String {
    format!("2026-12-24T{clock}.000+01:00")
}

fn line(clock: &str, level: &str, target: &str, src: &str, rest: Value) -> Value {
    let mut line = serde_json::json!({
        "ts": at(clock), "level": level, "target": target, "src": src, "thread": "main",
    });
    line.as_object_mut()
        .unwrap()
        .extend(rest.as_object().unwrap().clone());
    line
}

fn start(clock: &str) -> Value {
    line(
        clock,
        "INFO",
        "flexspeak::session",
        "apps\\desktop\\src\\diagnostics.rs:234",
        serde_json::json!({
            "msg": "session start", "format": 1, "version": "0.1.0", "build": "178",
            "os": "Windows 11 (26300)", "arch": "x86_64", "cpu": "AMD Ryzen 7", "cores": 16,
            "memory_mb": 32000, "exe": "C:\\Users\\Mara\\Flexspeak von Mara.exe", "args": "[]",
            "pid": 4,
        }),
    )
}

fn end(clock: &str) -> Value {
    let said = serde_json::json!({ "msg": "session end", "reason": "quit" });
    line(
        clock,
        "INFO",
        "flexspeak::session",
        "diagnostics.rs:220",
        said,
    )
}

fn problem(clock: &str, source: &str, detail: &str) -> Value {
    line(
        clock,
        "WARN",
        "flexspeak::alerts",
        "apps\\desktop\\src\\alerts.rs:336",
        serde_json::json!({
            "msg": "Marburg: Couldn't watch stream", "source": source, "address": "ts.mara.example",
            "reports": 1, "detail": detail,
        }),
    )
}

impl Logs {
    fn new() -> Self {
        Self {
            folder: Folder::new(),
            seen: String::new(),
        }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.folder.0.join(name)
    }

    fn write(&self, name: &str, lines: &[Value]) {
        let text: String = lines.iter().map(|line| format!("{line}\n")).collect();
        let file = File::create(self.path(name)).unwrap();
        if name.ends_with(".gz") {
            let mut gz = flate2::write::GzEncoder::new(file, flate2::Compression::new(6));
            gz.write_all(text.as_bytes()).unwrap();
            gz.finish().unwrap();
        } else {
            (&file).write_all(text.as_bytes()).unwrap();
        }
    }

    fn job(&self, current: &str) -> Job {
        let state = self.path("reports.json");
        let kept = Kept {
            device: "0123456789abcdef0123456789abcdef".into(),
            since: SINCE,
            seen: self.seen.clone(),
        };
        kept.save(&state).unwrap();
        let (going, go) = watch::channel(());
        // Dropped, it would stop the job.
        std::mem::forget(going);
        Job {
            state,
            logs: self.folder.0.clone(),
            current: Some(self.path(current)),
            go,
        }
    }

    fn look(&self) -> Found {
        self.job("flexspeak-20261224-230000-01.jsonl")
            .look()
            .unwrap()
    }
}

#[test]
fn a_run_without_trouble_isnt_reported() {
    let logs = Logs::new();
    logs.write(
        "flexspeak-20261224-100000-01.jsonl.gz",
        &[
            start("10:00:00"),
            // A library's warning and a stream that ended are part of a normal day.
            line(
                "10:01:00",
                "WARN",
                "libwebrtc",
                "x.rs:1",
                serde_json::json!({"msg": "(srtp_transport.cc:201): no"}),
            ),
            problem("10:02:00", "StreamEnded", "Mara stopped"),
            end("11:00:00"),
        ],
    );
    let found = logs.look();
    assert!(found.send.runs.is_empty());
    assert_eq!(found.seen, "20261224-100000");
    assert!(!found.more);
}

#[test]
fn a_refusal_is_reported_by_the_servers_name_for_it() {
    let refused = |clock, source, error| {
        line(
            clock,
            "INFO",
            "flexspeak::connection",
            "apps\\desktop\\src\\client.rs:1767",
            serde_json::json!({
                "msg": "request refused", "session": 1, "source": source, "error": error,
                "missing_permission": "None",
            }),
        )
    };
    let logs = Logs::new();
    logs.write(
        "flexspeak-20261224-100000-01.jsonl",
        &[
            start("10:00:00"),
            refused("10:01:00", "Move", "ChannelMaxclientsReached"),
            refused("10:01:00", "Move", "Mara"),
            problem("10:01:01", "Join", "The server didn't answer."),
            problem(
                "10:01:01",
                "Move",
                "Theo couldn't be moved: the channel is full.",
            ),
            problem(
                "10:02:00",
                "Move",
                "Theo couldn't be moved: the server didn't answer.",
            ),
            end("11:00:00"),
        ],
    );
    let runs = logs.look().send.runs;
    let [run] = runs.as_slice() else {
        panic!("{runs:?}");
    };
    let trouble = |what: &str, codes: &[&str], times| Trouble {
        what: what.into(),
        codes: codes.iter().map(|code| (*code).to_owned()).collect(),
        times,
    };
    assert_eq!(
        run.problems,
        [
            trouble("Join", &[], 1),
            trouble("Move", &["ChannelMaxclientsReached"], 2),
        ]
    );
}

#[test]
fn a_problem_goes_by_its_kind_and_codes_and_never_by_its_words() {
    let logs = Logs::new();
    logs.write(
        "flexspeak-20261224-100000-01.jsonl",
        &[
            start("10:00:00"),
            problem("10:02:00", "StreamWatch", "Jan didn't answer your request"),
            problem(
                "10:02:30",
                "StreamWatch",
                "0xDEAD didn't answer your request",
            ),
            problem("10:02:40", "StreamWatch", "0xCAFEBABE, 0xC0FFEE left"),
            problem(
                "10:03:00",
                "StreamWatch",
                "Cannot open Mara's Yeti: Zugriff verweigert (os error 5), 0x80070005, \
                 ServerMaxclientsReached",
            ),
            line(
                "10:04:00",
                "WARN",
                "flexspeak::connection",
                "apps\\desktop\\src\\client.rs:2064",
                serde_json::json!({"msg": "lost Marburg", "server": "ts.mara.example"}),
            ),
            end("11:30:00"),
        ],
    );
    let runs = logs.look().send.runs;
    let [run] = runs.as_slice() else {
        panic!("{runs:?}");
    };
    assert_eq!(run.end, End::Quit);
    assert_eq!(run.minutes, 90);
    assert_eq!(run.day.to_string(), "2026-12-24");
    assert_eq!((run.build.as_str(), run.cores), ("178", 16));
    assert_eq!(
        run.problems,
        [Trouble {
            what: "StreamWatch".into(),
            codes: vec![
                "0x80070005".into(),
                "ServerMaxclientsReached".into(),
                "os error 5".into()
            ],
            times: 4,
        }]
    );
    assert_eq!(
        run.warnings,
        [Warning {
            at: "apps/desktop/src/client.rs:2064".into(),
            error: false,
            times: 1,
        }]
    );
    assert!(run.trail.is_empty() && run.crash.is_none());
    let sent = serde_json::to_string(run).unwrap();
    for private in [
        "DEAD", "dead", "cafe", "c0ff", "Mar", "Jan", "ts.", "Yeti", "Zugriff", "Users", "exe",
    ] {
        assert!(!sent.contains(private), "{private} in {sent}");
    }
}

/// Some problems are told in plain words; a line of its own then has what was behind them.
#[test]
fn a_problem_told_in_plain_words_keeps_its_codes() {
    let logs = Logs::new();
    let behind = |clock, source, error| {
        line(
            clock,
            "WARN",
            "flexspeak::stream",
            "apps\\desktop\\src\\streaming\\publishing.rs:2196",
            serde_json::json!({"msg": "sharing trouble", "source": source, "error": error}),
        )
    };
    logs.write(
        "flexspeak-20261224-100000-01.jsonl",
        &[
            start("10:00:00"),
            behind(
                "10:02:00",
                "StreamStart",
                "Mara's camera is gone: 0x80070005",
            ),
            problem("10:02:00", "StreamStart", "Mara's camera is gone."),
            // Never shown, so nothing went wrong for anyone.
            behind("10:03:00", "StreamPublish", "ClientInvalidId"),
            end("11:30:00"),
        ],
    );
    let runs = logs.look().send.runs;
    let [run] = runs.as_slice() else {
        panic!("{runs:?}");
    };
    assert_eq!(
        run.problems,
        [Trouble {
            what: "StreamStart".into(),
            codes: vec!["0x80070005".into()],
            times: 1,
        }]
    );
    assert!(run.warnings.is_empty(), "told once: {:?}", run.warnings);
}

/// What fails on this computer is told without the system's number for it, which a line just
/// before has.
#[test]
fn a_file_problem_keeps_the_systems_number_for_it() {
    let logs = Logs::new();
    let file = |clock, rest| {
        line(
            clock,
            "INFO",
            "flexspeak::file_words",
            "apps\\desktop\\src\\file_words.rs:12",
            rest,
        )
    };
    let failed = "a file couldn't be read or written";
    logs.write(
        "flexspeak-20261224-100000-01.jsonl",
        &[
            start("10:00:00"),
            file("10:01:00", serde_json::json!({"msg": failed, "code": 32})),
            // One that became no problem anybody was shown says nothing about the next.
            problem(
                "10:02:00",
                "Chat",
                "Your permissions here don't allow that.",
            ),
            file("10:03:00", serde_json::json!({"msg": failed, "code": 5})),
            problem("10:03:00", "Autostart", "This computer doesn't allow it."),
            file("10:04:00", serde_json::json!({"msg": failed})),
            problem("10:04:00", "Trace", "The disk is full."),
            end("11:30:00"),
        ],
    );
    let runs = logs.look().send.runs;
    let [run] = runs.as_slice() else {
        panic!("{runs:?}");
    };
    let codes: Vec<_> = (run.problems.iter())
        .map(|problem| (problem.what.as_str(), problem.codes.join(",")))
        .collect();
    let codes: Vec<_> = codes
        .iter()
        .map(|(what, of)| (*what, of.as_str()))
        .collect();
    assert_eq!(
        codes,
        [("Autostart", "os error 5"), ("Chat", ""), ("Trace", "")]
    );
}

#[test]
fn a_native_crash_says_where_and_what_led_to_it() {
    let logs = Logs::new();
    let crash = |rest| {
        line(
            "10:30:00",
            "ERROR",
            "flexspeak::crash",
            "diagnostics.rs:340",
            rest,
        )
    };
    logs.write(
        "flexspeak-20261224-100000-01.jsonl.gz",
        &[start("10:00:00")],
    );
    logs.write(
        "flexspeak-20261224-100000-02.jsonl",
        &[
            line(
                "10:29:00",
                "INFO",
                "flexspeak::memory",
                "memory.rs:1",
                serde_json::json!({
                    "msg": "memory", "commit_mb": 700, "heap_mb": 60, "unseen": false,
                    "watches": "Receiving AV1 1920x1080; Receiving AV1 1280x720", "shares": "",
                }),
            ),
            line(
                "10:29:57",
                "WARN",
                "libwebrtc",
                "C:\\x\\checkouts\\rust-sdks-1\\2e6\\libwebrtc\\src\\factory.rs:67",
                serde_json::json!({"msg": "(connection.cc:468): Conn[Mara]"}),
            ),
            crash(serde_json::json!({
                "msg": "native crash", "code": "0x80000003", "address": "0x7ffc",
                "module": "C:\\Windows\\System32\\KERNELBASE.dll", "offset": "0x113712",
                "crash_thread": "stream-publisher", "system_free_mb": 12,
            })),
            crash(serde_json::json!({
                "msg": "native crash stack",
                "stack": "KERNELBASE.dll+0x113712 Flexspeak von Mara.exe+0x4a4d611",
            })),
        ],
    );
    let runs = logs.look().send.runs;
    let [run] = runs.as_slice() else {
        panic!("{runs:?}");
    };
    assert_eq!(run.end, End::Crashed);
    let crash = run.crash.as_ref().unwrap();
    assert_eq!(crash.code, "0x80000003");
    assert_eq!(crash.thread, "stream-publisher");
    assert_eq!(crash.place, "KERNELBASE.dll+0x113712");
    assert_eq!(
        crash.stack,
        ["KERNELBASE.dll+0x113712", "flexspeak.exe+0x4a4d611"]
    );
    assert_eq!((run.watches, run.shares), (2, 0));
    let memory: Vec<_> = run.memory.iter().map(|(k, v)| (k.as_str(), *v)).collect();
    assert_eq!(
        memory,
        [("commit_mb", 700), ("heap_mb", 60), ("system_free_mb", 12)]
    );
    assert_eq!(run.trail.last().unwrap().at, "connection.cc:468");
    assert_eq!(run.trail.last().unwrap().seconds, 3);
    assert!(!serde_json::to_string(run).unwrap().contains("Mara"));
}

#[test]
fn a_panic_that_the_app_survived_and_a_log_that_just_stops_are_told_apart() {
    let logs = Logs::new();
    let panic = |clock| {
        line(
            clock,
            "ERROR",
            "flexspeak::crash",
            "diagnostics.rs:266",
            serde_json::json!({
                "msg": "panic: index out of bounds: the len is 191 but the index is 450",
                "panic_thread": "main", "stack": "Flexspeak.exe+0x10",
                "location": "C:\\rust\\cargo\\git\\checkouts\\rune-c9\\5a46d97\\crates\\paint\\src\\build.rs:119",
            }),
        )
    };
    let on = line(
        "15:00:00",
        "INFO",
        "flexspeak::ui",
        "a.rs:1",
        serde_json::json!({"msg": "x"}),
    );
    logs.write(
        "flexspeak-20261224-100000-01.jsonl",
        &[start("10:00:00"), panic("10:10:00"), end("11:00:00")],
    );
    logs.write(
        "flexspeak-20261224-120000-01.jsonl",
        &[start("12:00:00"), panic("12:10:00")],
    );
    logs.write(
        "flexspeak-20261224-140000-01.jsonl",
        &[start("14:00:00"), panic("14:10:00"), on],
    );
    let runs = logs.look().send.runs;
    let ends: Vec<End> = runs.iter().map(|run| run.end).collect();
    assert_eq!(ends, [End::Quit, End::Crashed, End::Vanished]);
    let crash = runs[1].crash.as_ref().unwrap();
    assert_eq!(crash.place, "rune-c9/5a46d97/crates/paint/src/build.rs:119");
    assert_eq!(
        crash.message,
        "index out of bounds: the len is 191 but the index is 450"
    );
}

#[test]
fn nothing_from_before_the_yes_goes_in_and_no_run_is_looked_at_twice() {
    let mut logs = Logs::new();
    // Began at eight, with a problem before the yes at nine and one after it.
    logs.write(
        "flexspeak-20261224-080000-01.jsonl",
        &[
            start("08:00:00"),
            problem("08:30:00", "Audio", ""),
            problem("09:30:00", "Join", ""),
            end("10:00:00"),
        ],
    );
    logs.write(
        "flexspeak-20261224-070000-01.jsonl",
        &[start("07:00:00"), problem("07:30:00", "Audio", "")],
    );
    let found = logs.look();
    let kinds: Vec<_> = (found.send.runs.iter())
        .flat_map(|run| &run.problems)
        .map(|problem| problem.what.as_str())
        .collect();
    assert_eq!(kinds, ["Join"]);
    logs.seen = found.seen;
    assert!(logs.look().send.runs.is_empty());
    // This run's own log isn't over, so it waits for the next launch.
    logs.write(
        "flexspeak-20261224-230000-01.jsonl",
        &[start("23:00:00"), problem("23:30:00", "Join", "")],
    );
    assert!(logs.look().send.runs.is_empty());
}

#[test]
fn only_the_last_ten_runs_go_out() {
    let logs = Logs::new();
    for hour in 10..22 {
        logs.write(
            &format!("flexspeak-20261224-{hour}0000-01.jsonl"),
            &[
                start(&format!("{hour}:00:00")),
                problem(&format!("{hour}:01:00"), "Join", ""),
                end(&format!("{hour}:02:00")),
            ],
        );
    }
    let found = logs.look();
    assert_eq!(found.send.runs.len(), REPORT_RUNS);
    assert_eq!(found.seen, "20261224-210000");
    let ids: BTreeSet<_> = found.send.runs.iter().map(|run| &run.id).collect();
    assert_eq!(ids.len(), REPORT_RUNS);
    // The same run has the same number when it is sent again.
    assert_eq!(found.send.runs, logs.look().send.runs);
}

#[cfg(windows)]
#[test]
fn a_log_still_being_written_waits() {
    let logs = Logs::new();
    let name = "flexspeak-20261224-100000-01.jsonl";
    logs.write(name, &[start("10:00:00"), problem("10:01:00", "Join", "")]);
    let open = File::open(logs.path(name)).unwrap();
    let found = logs.look();
    assert!(found.more && found.send.runs.is_empty() && found.seen.is_empty());
    drop(open);
    assert_eq!(logs.look().send.runs.len(), 1);
}

#[test]
fn a_panic_message_loses_everything_that_could_be_a_name() {
    for (said, told) in [
        (
            "called `Result::unwrap()` on an `Err` value: Os { code: 5, kind: PermissionDenied, \
             message: \"Zugriff auf Mara\\\"s Datei\" }",
            "called Result::unwrap() on an Err value: Os { code: 5, kind: PermissionDenied, \
             message: … }",
        ),
        (
            "called `Option::unwrap()` on a `None` value",
            "called Option::unwrap() on a None value",
        ),
        ("no channel `Mara's room` here", "no channel … here"),
        ("it didn't open C:\\Users\\Mara\\x.json", "it didn't open …"),
        ("no C:\\Users\\Mara Muster\\x.json there", "no …"),
        ("in (/home/mara muster/x) or read/write", "in …"),
        ("lost ts.mara.example after 2.5 s", "lost … after 2.5 s"),
        ("mail to mara@web.de failed", "mail to … failed"),
        ("from 192.168.1.4:9987 or [fe80::1%4]:1", "from … or …"),
        ("the name \"Mara and the rest", "the name …"),
        ("hello “Mara” and Jörg", "hello … and …"),
        ("one line\nMara", "one line"),
    ] {
        assert_eq!(nameless(said), told);
    }
}

#[test]
fn turning_it_off_forgets_this_computer_and_stops_what_is_under_way() {
    let folder = Folder::new();
    let settings = folder.0.join("settings.json");
    let state = state_file(&settings);
    let now = Instant::now();
    let mut reports = Reports::default();
    reports.choose(&settings, true);
    let first = Kept::load(&state).unwrap();
    // A yes on top of a yes keeps the number and the day.
    reports.choose(&settings, true);
    assert_eq!(Kept::load(&state).unwrap(), first);

    assert!(reports.due(&settings, now).is_none());
    let job = reports.due(&settings, now + FIRST).unwrap();
    assert!(reports.due(&settings, now + FIRST).is_none());
    reports.choose(&settings, false);
    assert!(stopped(&job.go));
    assert!(!state.exists());
    reports.sent(Outcome::Done, now);

    reports.choose(&settings, true);
    assert_ne!(Kept::load(&state).unwrap().device, first.device);
    assert!(reports.due(&settings, now + FIRST).is_none());
    assert!(reports.due(&settings, now + FIRST * 2).is_some());
    reports.sent(Outcome::Later, now);
    assert!(reports.due(&settings, now + AGAIN).is_some());
    reports.sent(Outcome::Done, now);
    assert!(reports.due(&settings, now + AGAIN * 24).is_none());
}

/// The backend for one request, answering with this; `None` hangs up instead. Gives back what it
/// was sent.
fn server(
    answer: Option<(&str, &str)>,
) -> (
    backend_api::Server,
    std::sync::mpsc::Receiver<(String, Value)>,
) {
    use std::io::{BufRead, BufReader, Read};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let answer = answer.map(|(status, body)| {
        format!(
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\
             Connection: close\r\n\r\n{body}",
            body.len()
        )
    });
    let (heard, sent) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let (mut head, mut length) = (String::new(), 0);
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line).unwrap_or(0) == 0 || line.trim().is_empty() {
                break;
            }
            let line = line.to_ascii_lowercase();
            if let Some(value) = line.strip_prefix("content-length:") {
                length = value.trim().parse().unwrap();
            }
            head += &line;
        }
        let mut body = vec![0; length];
        reader.read_exact(&mut body).unwrap();
        let _ = heard.send((head, serde_json::from_slice(&body).unwrap()));
        if let Some(answer) = answer {
            stream.write_all(answer.as_bytes()).unwrap();
        }
    });
    (backend_api::Server::new(&base, None), sent)
}

fn send(job: Job, server: backend_api::Server) -> Outcome {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(run(job, server))
}

/// One run with a problem in it, to send.
fn trouble() -> Logs {
    let logs = Logs::new();
    logs.write(
        "flexspeak-20261224-100000-1.jsonl",
        &[
            start("10:00:00"),
            problem("10:01:00", "Watch(3)", "timed out"),
            end("10:02:00"),
        ],
    );
    logs
}

const CURRENT: &str = "flexspeak-20261224-120000-1.jsonl";

fn seen(logs: &Logs) -> String {
    Kept::load(&logs.path("reports.json")).unwrap().seen
}

#[test]
fn a_report_goes_out_once_and_without_a_session() {
    let logs = trouble();
    let (backend, sent) = server(Some(("204 No Content", "")));
    assert_eq!(send(logs.job(CURRENT), backend), Outcome::Done);
    let (head, body) = sent.recv().unwrap();
    assert!(head.starts_with("post /v1/reports "), "{head}");
    assert!(!head.contains("authorization"), "{head}");
    assert_eq!(body["runs"].as_array().unwrap().len(), 1);
    assert_eq!(seen(&logs), "20261224-100000");
}

#[test]
fn what_the_server_says_decides_whether_it_goes_again() {
    let not_found = r#"{"error":"not_found","message":"There's nothing here."}"#;
    let invalid = r#"{"error":"invalid","message":"That isn't a report."}"#;
    let broken = r#"{"error":"server","message":"Something went wrong."}"#;
    for (answer, outcome, looked) in [
        (
            Some(("404 Not Found", not_found)),
            Outcome::NotOffered,
            false,
        ),
        (
            Some(("500 Internal Server Error", broken)),
            Outcome::Later,
            false,
        ),
        (None, Outcome::Later, false),
        (Some(("400 Bad Request", invalid)), Outcome::Done, true),
    ] {
        let logs = trouble();
        let (backend, _sent) = server(answer);
        assert_eq!(send(logs.job(CURRENT), backend), outcome, "{answer:?}");
        assert_eq!(!seen(&logs).is_empty(), looked, "{answer:?}");
    }

    // Turned off while the logs were read: nothing goes out, and no file comes back.
    let logs = trouble();
    let job = Job {
        go: watch::channel(()).1,
        ..logs.job(CURRENT)
    };
    let (backend, sent) = server(Some(("204 No Content", "")));
    assert_eq!(send(job, backend), Outcome::Done);
    assert!(sent.try_recv().is_err());
    assert_eq!(seen(&logs), "");

    // Turned off while the server takes its time: nobody waits for it, and no file comes back.
    let logs = trouble();
    let (going, go) = watch::channel(());
    let job = Job {
        go,
        ..logs.job(CURRENT)
    };
    let slow = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", slow.local_addr().unwrap());
    let state = logs.path("reports.json");
    let off = std::thread::spawn(move || {
        let _held = slow.accept().unwrap();
        std::fs::remove_file(state).unwrap();
        drop(going);
        std::thread::sleep(Duration::from_secs(5));
    });
    let began = Instant::now();
    assert_eq!(
        send(job, backend_api::Server::new(&base, None)),
        Outcome::Done
    );
    assert!(began.elapsed() < Duration::from_secs(4));
    assert!(!logs.path("reports.json").exists());
    drop(off);
}
