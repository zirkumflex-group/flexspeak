use super::*;

/// With debug logging off, whatever the server said was logged next to nothing: asking
/// whether to log the message it came in cost the line about it.
#[test]
fn a_message_kept_out_of_the_log_takes_no_line_with_it() {
    use std::sync::{Arc, Mutex};
    struct Note(Arc<Mutex<Vec<String>>>);
    impl<S: Subscriber> Layer<S> for Note {
        fn on_event(&self, event: &Event<'_>, _: Context<'_, S>) {
            let target = event.metadata().target().to_owned();
            self.0.lock().unwrap().push(target);
        }
    }
    let lines = Arc::default();
    let filter = Switchable {
        normal: EnvFilter::new(NORMAL),
        debug: EnvFilter::new(DEBUG),
    };
    let layer = Note(Arc::clone(&lines)).with_filter(filter);
    tracing::subscriber::with_default(tracing_subscriber::registry().with(layer), || {
        for _ in 0..3 {
            crate::trace_message(&crate::Message::UsageTick);
            tracing::info!(target: "flexspeak::connection", "connected");
        }
    });
    assert_eq!(*lines.lock().unwrap(), ["flexspeak::connection"; 3]);
}

/// A native crash leaves its place, the way there and the memory left in the log. The crash
/// happens in a copy of this test program, which runs only this test, with `LOGS` set.
#[cfg(windows)]
#[test]
fn a_native_crash_says_where_it_was() {
    const LOGS: &str = "NATIVE_VOICE_LOGS";
    const CHILD: &str = "FLEXSPEAK_CRASH_TEST";
    if std::env::var_os(CHILD).is_some() {
        use windows_sys::Win32::System::Diagnostics::Debug::{
            DebugBreak, SEM_NOGPFAULTERRORBOX, SetErrorMode,
        };
        init(true, false, false);
        // SAFETY: no report or dump for this one; then the crash that is wanted.
        unsafe {
            SetErrorMode(SEM_NOGPFAULTERRORBOX);
            DebugBreak();
        }
        return;
    }
    let folder = crate::testing::folder("crash");
    let ended = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "diagnostics::tests::a_native_crash_says_where_it_was",
        ])
        .env(CHILD, "1")
        .env(LOGS, &folder)
        .env_remove("RUST_LOG")
        .output()
        .unwrap();
    assert!(!ended.status.success());
    let log = fs::read_dir(&folder).unwrap().next().unwrap().unwrap();
    let lines = fs::read_to_string(log.path())
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
        .filter(|line| line["target"] == "flexspeak::crash")
        .collect::<Vec<_>>();
    fs::remove_dir_all(&folder).unwrap();
    let [crash, stack] = lines.as_slice() else {
        panic!("{lines:?}");
    };
    assert_eq!(crash["code"], "0x80000003");
    assert!(
        crash["system_free_mb"]
            .as_u64()
            .is_some_and(|free| free > 0)
    );
    let exe = std::env::current_exe().unwrap();
    let exe = exe.file_name().unwrap().to_string_lossy().into_owned();
    let stack = stack["stack"]
        .as_str()
        .unwrap()
        .split(' ')
        .collect::<Vec<_>>();
    // From the system's own breakpoint through this test down to where its thread began.
    assert!(
        stack[0].to_lowercase().starts_with("kernelbase.dll+0x"),
        "{stack:?}"
    );
    assert!(
        stack.iter().filter(|at| at.starts_with(&exe)).count() > 3,
        "{stack:?}"
    );
    assert!(
        stack.last().unwrap().starts_with("ntdll.dll+0x"),
        "{stack:?}"
    );
}

#[test]
fn redact_blanks_secrets_and_keeps_the_rest() {
    let mut value = serde_json::json!({
        "nickname": "Jan",
        "backend_session": "sealed",
        "servers": [{"address": "ts.example", "password": "sealed", "name": "A"},
                    {"address": "b", "password": ""}],
        "keybinds": {"toggle_mute": "F1"},
        "caffeine_weight_kg": 82,
        "settings_sync_version": 4
    });
    redact(&mut value);
    assert_eq!(value["nickname"], "Jan");
    assert_eq!(value["backend_session"], "(removed)");
    assert_eq!(value["servers"][0]["password"], "(removed)");
    assert_eq!(value["servers"][0]["address"], "ts.example");
    assert_eq!(value["servers"][1]["password"], "");
    assert_eq!(value["keybinds"]["toggle_mute"], "F1");
    assert_eq!(value["caffeine_weight_kg"], "(removed)");
    assert_eq!(value["settings_sync_version"], 4);
}

#[test]
fn events_are_written_as_json_lines() {
    use std::sync::{Arc, Mutex};
    struct Capture(Arc<Mutex<Vec<String>>>);
    impl<S: Subscriber + for<'a> LookupSpan<'a>> Layer<S> for Capture {
        fn on_event(&self, event: &Event<'_>, ctx: Context<'_, S>) {
            let level = level_of(event, true).unwrap();
            self.0.lock().unwrap().push(format_line(event, level, &ctx));
        }
    }
    let lines = Arc::new(Mutex::new(Vec::new()));
    let subscriber = tracing_subscriber::registry().with(Capture(lines.clone()));
    tracing::subscriber::with_default(subscriber, || {
        let span = tracing::info_span!("connect");
        let _entered = span.enter();
        tracing::warn!(count = 3, ratio = 0.5, ok = true, who = ?"Jan", level = 7, "hello \"there\"");
    });
    let lines = lines.lock().unwrap();
    assert_eq!(lines.len(), 1);
    assert!(lines[0].ends_with('\n'));
    let value: serde_json::Value = serde_json::from_str(&lines[0]).unwrap();
    assert_eq!(value["level"], "WARN");
    assert_eq!(value["msg"], "hello \"there\"");
    assert_eq!(value["count"], 3);
    assert_eq!(value["ratio"], 0.5);
    assert_eq!(value["ok"], true);
    assert_eq!(value["who"], "\"Jan\"");
    assert_eq!(value["spans"], "connect");
    assert_eq!(value["_level"], 7);
    assert!(value["src"].as_str().unwrap().contains("tests.rs"));
    assert!(lines[0].starts_with("{\"ts\":\""));
}

/// libwebrtc's lines as they are in real logs. What says nothing is wrong isn't a warning,
/// and what may be stays one.
#[test]
fn harmless_webrtc_lines_are_kept_for_debugging_only() {
    for line in [
        "(stun_port.cc:124): Binding request timed out from 192.168.56.x:55707 (1)",
        "(stun_port.cc:560): Port[4f:0:1:0:host:Net[Hyper-V:172.25.16.x/20:Ethernet:id=1]]: \
         UDP send of 20 bytes to host turn.teamspeak.com:3478 (34.79.37.x:3478) failed with \
         error 10051",
        "(connection.cc:935): Conn[4a:1:Net[VirtualBox:192.168.56.x/24:Ethernet:id=2]:a:1:0:\
         host:udp:192.168.56.x:52708->b:1:1685921535:srflx:udp:176.198.77.x:51|C--I|-|0|0|7|-]\
         : Failed to send STUN ping  err=-1 id=67474b6b",
        "(physical_socket_server.cc:790): Socket::OPT_DSCP not supported.",
        "(sctp_data_channel.cc:342): DataChannelObserver - adapter needed",
        "(dcsctp_transport.cc:559): DcSctpTransport3->OnAborted(error=PEER_REPORTED, \
         message=User-Initiated Abort, reason=Close called).",
    ] {
        assert!(harmless("libwebrtc", line), "{line}");
        assert!(!harmless("flexspeak", line));
    }
    for line in [
        "(video_receive_stream2.cc:863): Failed to decode frame. Return code: -1, SSRC: 7",
        "(srtp_transport.cc:201): Failed to unprotect RTP packet: size=1112, seqnum=5",
        "(connection.cc:1021): Failed to parse a STUN message",
        "(dcsctp_transport.cc:559): DcSctpTransport3->OnAborted(error=TOO_MANY_RETRIES, \
         message=Too many retransmissions of DATA).",
        "Binding request timed out",
        "",
    ] {
        assert!(!harmless("libwebrtc", line), "{line}");
    }
    use std::sync::{Arc, Mutex};
    struct Levels(bool, Arc<Mutex<Vec<Option<Level>>>>);
    impl<S: Subscriber> Layer<S> for Levels {
        fn on_event(&self, event: &Event<'_>, _: Context<'_, S>) {
            self.1.lock().unwrap().push(level_of(event, self.0));
        }
    }
    for (debug, expected) in [
        (false, [None, Some(Level::WARN)]),
        (true, [Some(Level::DEBUG), Some(Level::WARN)]),
    ] {
        let levels = Arc::default();
        let layer = Levels(debug, Arc::clone(&levels));
        tracing::subscriber::with_default(tracing_subscriber::registry().with(layer), || {
            let line = "(physical_socket_server.cc:790): Socket::OPT_DSCP not supported.";
            tracing::warn!(target: "libwebrtc", "{}", line);
            tracing::warn!(target: "libwebrtc", "{}", "(a.cc:1): Failed to decode frame");
        });
        assert_eq!(*levels.lock().unwrap(), expected);
    }
}

#[test]
fn compress_replaces_the_log_with_a_gzip_of_it() {
    let dir = crate::testing::folder("log-test");
    let path = dir.join("flexspeak-20260101-000000-01.jsonl");
    fs::write(&path, "{\"msg\":\"a\"}\n".repeat(1000)).unwrap();
    compress(&path).unwrap();
    assert!(!path.exists());
    let gz = dir.join("flexspeak-20260101-000000-01.jsonl.gz");
    let mut text = String::new();
    io::Read::read_to_string(
        &mut flate2::read::GzDecoder::new(File::open(&gz).unwrap()),
        &mut text,
    )
    .unwrap();
    assert_eq!(text.lines().count(), 1000);
    assert!(fs::metadata(&gz).unwrap().len() < 200);
    let listed = logs(&dir);
    assert_eq!(listed.len(), 1);
    fs::remove_dir_all(&dir).unwrap();
}
