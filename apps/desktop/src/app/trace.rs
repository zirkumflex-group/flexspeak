//! What the log file says about messages, events and streams.

use crate::{Message, client, diagnostics, hub, streaming, whisper_app};

/// Writes what you did to the log, by the message's name only, with debug logging on. Typing
/// and chat would say what you wrote, and ticks and backend events say nothing about you, so
/// those stay out; `trace_event` logs backend events.
pub fn trace_message(message: &Message) {
    if !diagnostics::debug_lines() {
        return;
    }
    let quiet = matches!(
        message,
        Message::Backend(..)
            | Message::UsageTick
            | Message::MonsterRevealTick
            | Message::UnboxTick
            | Message::CaffeineAsk(_)
            | Message::CaffeineLevels(_)
            | Message::CaffeineWeight(_)
            | Message::SettingsTargetSeen(_)
            | Message::FoundMeSeen(_)
            | Message::Address(_)
            | Message::Nickname(_)
            | Message::Password(_)
            | Message::ChannelPassword(_)
            | Message::ServerName(_)
            | Message::ServerNickname(_)
            | Message::ServerAddress(_)
            | Message::ServerPassword(_)
            | Message::PromptPassword(_)
            | Message::PokeText(_)
            | Message::PokeReply(_)
            | Message::AwayText(_)
            | Message::PassingName(_)
            | Message::ModerationReason(_)
            | Message::GroupQuery(_)
            | Message::Whisper(whisper_app::Msg::Name(_) | whisper_app::Msg::Query(_))
            | Message::LogQuery(_)
            | Message::MonsterSearch(_)
            | Message::MonsterAlbumSearch(_)
            | Message::SettingsSearch(_)
            | Message::SharePreview(..)
            | Message::Chat(_)
            | Message::ChatOlder(..)
            | Message::ChatServerAnswer(..)
            | Message::ChatShareAnswer(..)
            // What the server said to these is logged where it is taken in.
            | Message::RecapAnswer(..)
            | Message::ReportsSent(_)
            // Paths, pictures, upload addresses and links: none of it belongs in the log.
            | Message::ChatFiles(_)
            | Message::ChatImage(_)
            | Message::ChatStagedPicture(..)
            | Message::ChatFolderCount(..)
            | Message::ChatFolderCounted(..)
            | Message::ChatFolderZipping(..)
            | Message::ChatFolderZipped(..)
            | Message::ChatFileRoom(..)
            | Message::ChatFileProgress(..)
            | Message::ChatFileSent(..)
            | Message::ChatFileRoomReturned
            // Links, file names, paths and contents, of files sent to you.
            | Message::ChatPreviewSeen(_)
            | Message::ChatPreviewFetched(..)
            | Message::ChatPreviewAgain(_)
            | Message::ChatPreviewOpen(_)
            | Message::ChatPreviewFull(..)
            | Message::ChatPreviewExpand(_)
            | Message::ChatPreviewCopy(_)
            | Message::ChatFileLink(_)
            | Message::ChatDownload(_)
            | Message::ChatDownloadOpened(..)
            | Message::ChatDownloadTo(..)
            | Message::ChatDownloadProgress(..)
            | Message::ChatDownloaded(..)
            | Message::ChatDownloadStop(_)
            | Message::ChatDownloadReveal(_)
            | Message::RoleIcons(..)
            // Every two seconds while the share menu is open; a list that fails is worth a line.
            | Message::RefreshQuickSources
            | Message::QuickSources(Ok(_))
            // As often while the devices are listed.
            | Message::ReadDevices
            | Message::DevicesRead(_)
    );
    if quiet {
        return;
    }
    // Only the variant's name and plain values: a name, a number, a switch. Text payloads
    // are cut at the first quote so nothing typed or received is written.
    let text = format!("{message:?}");
    let shown = match text.find('"') {
        Some(quote) => &text[..quote],
        None => &text,
    };
    let shown: String = shown.chars().take(160).collect();
    tracing::debug!(target: "flexspeak::ui", action = shown.as_str(), "ui");
}

/// Writes a server connection's events to the log: what it was told and why it stopped at
/// info, and its measurements with debug logging on. Chat and pokes are noted without text.
pub(super) fn trace_event(id: hub::SessionId, event: &client::Event) {
    use client::Event;
    let session = id.0;
    match event {
        Event::Status(status) => {
            tracing::info!(target: "flexspeak::connection", session, status = status.as_str(), "status")
        }
        Event::Connected(name) => {
            tracing::info!(target: "flexspeak::connection", session, audio = name.as_str(), "connected")
        }
        Event::Warning { source, detail } => tracing::warn!(
            target: "flexspeak::connection", session, ?source, detail = detail.as_str(), "warning"
        ),
        // One line per attempt, about once a minute at most once the server has been away a
        // while; the library's own line before it has the error.
        Event::Reconnecting { wait, cause } => tracing::info!(
            target: "flexspeak::connection", session, wait_s = wait.as_secs_f32(), ?cause,
            "reconnecting"
        ),
        // What it says of them is logged by the alerts.
        Event::Devices(devices) => tracing::info!(
            target: "flexspeak::connection", session, microphone = devices.ends.microphone,
            output = devices.ends.output,
            trouble = ?devices.trouble.as_ref().map(|trouble| trouble.problem), "devices"
        ),
        // Sent whenever something works, whether or not it had failed; what was shown as a
        // problem and is over is logged by the alerts.
        Event::Recovered(source) => {
            tracing::trace!(target: "flexspeak::connection", session, ?source, "recovered")
        }
        Event::Whispers { from, .. } => {
            tracing::debug!(target: "flexspeak::whisper", session, from = from.len(), "whispers to you")
        }
        Event::Limited => {
            tracing::warn!(target: "flexspeak::connection", session, "server is slowing requests")
        }
        Event::ChannelPasswordRequired(channel) => tracing::info!(
            target: "flexspeak::connection", session, channel, "channel password required"
        ),
        Event::Refused(refusal) => {
            // Which one alone: who sent you away, and why, is for the interface.
            let shown = format!("{refusal:?}");
            let refusal = shown.split('(').next().unwrap_or_default();
            tracing::warn!(target: "flexspeak::connection", session, refusal, "refused")
        }
        Event::PermissionDenied => {
            tracing::info!(target: "flexspeak::connection", session, "permission denied")
        }
        Event::Icon(icon, bytes) => tracing::debug!(
            target: "flexspeak::connection", session, icon,
            bytes = bytes.as_ref().map(Vec::len), "role icon"
        ),
        Event::Done(source) => {
            tracing::debug!(target: "flexspeak::connection", session, ?source, "done")
        }
        Event::PokeSent { .. } => {
            tracing::debug!(target: "flexspeak::connection", session, "poke sent")
        }
        Event::GroupsHidden => {
            tracing::info!(target: "flexspeak::connection", session, "the server doesn't show its groups")
        }
        Event::MemberStats { id, stats } => tracing::debug!(
            target: "flexspeak::connection", session, client = id,
            online = stats.online.is_some(), history = stats.connections.is_some(), "member stats"
        ),
        Event::ChannelDescription {
            channel,
            description,
        } => tracing::debug!(
            target: "flexspeak::connection", session, channel, ?description, "channel description"
        ),
        Event::NameRefused { taken, .. } => {
            tracing::info!(target: "flexspeak::connection", session, taken, "name refused")
        }
        Event::Stopped(reason) => match reason {
            Some((source, detail)) => tracing::warn!(
                target: "flexspeak::connection", session, ?source, detail = detail.as_str(), "stopped"
            ),
            None => tracing::info!(target: "flexspeak::connection", session, "stopped"),
        },
        Event::Controls { confirmed, pending } => tracing::debug!(
            target: "flexspeak::connection", session, ?confirmed, pending, "controls"
        ),
        Event::Transmitting(on) => {
            tracing::debug!(target: "flexspeak::connection", session, on, "transmitting")
        }
        Event::Activity(activity) => tracing::debug!(
            target: "flexspeak::connection", session, ?activity, "activity"
        ),
        Event::Usage {
            network,
            connection,
        } => {
            let one = |value: Option<f64>| value.map(|value| (value * 10.0).round() / 10.0);
            let loss = |value: Option<f32>| one(value.map(f64::from));
            let kbit = |bytes: f64| (bytes * 8.0 / 1000.0).round() as u64;
            tracing::debug!(
                target: "flexspeak::connection",
                session,
                ping_ms = one(connection.ping_ms),
                ping_deviation_ms = one(connection.ping_deviation_ms),
                loss_in = loss(connection.packet_loss_in),
                loss_in_voice = loss(connection.loss_in.voice),
                loss_in_keepalive = loss(connection.loss_in.keepalive),
                loss_in_control = loss(connection.loss_in.control),
                loss_out = loss(connection.packet_loss_out),
                silent_s = connection.server_silent_seconds,
                idle_s = connection.idle_seconds,
                up_kbit = kbit(network.upload_per_second),
                down_kbit = kbit(network.download_per_second),
                up_total = network.uploaded,
                down_total = network.downloaded,
                "usage"
            )
        }
        Event::Poked { from, .. } => {
            tracing::info!(target: "flexspeak::connection", session, from = from.as_str(), "poked")
        }
        Event::Chat(_) => tracing::debug!(target: "flexspeak::connection", session, "chat message"),
        Event::ChatRefused(_, detail) => tracing::info!(
            target: "flexspeak::connection", session, detail = detail.as_str(), "chat message refused"
        ),
        Event::Welcome { lines, .. } => tracing::debug!(
            target: "flexspeak::connection", session, lines = lines.len(), "welcome"
        ),
        Event::Streaming(event) => trace_stream(session, event),
        // Many times a second, or the whole channel tree: they say nothing a reader needs.
        Event::State(_)
        | Event::Talking(_)
        | Event::MusicBots(_)
        | Event::Meter { .. }
        | Event::ClientUsage { .. } => {}
    }
}

fn trace_stream(session: u64, event: &streaming::Event) {
    use streaming::Event;
    match event {
        Event::Lost => tracing::info!(
            target: "flexspeak::stream", session, "the lost connection ends its streams"
        ),
        Event::Publishing(status) => trace_publishing(session, status),
        Event::Notice(notice) => {
            tracing::info!(target: "flexspeak::stream", session, notice = notice.as_str(), "notice")
        }
        Event::State {
            generation,
            slot,
            stream,
            phase,
            detail,
        } => tracing::info!(
            target: "flexspeak::stream",
            session,
            generation,
            slot,
            stream = stream.id.as_str(),
            publisher = stream.publisher,
            relayed = stream.server_relayed,
            ?phase,
            detail = detail.as_str(),
            "watch"
        ),
        Event::Stats { generation, stats } => tracing::debug!(
            target: "flexspeak::stream",
            session,
            generation,
            codec = stats.codec.as_str(),
            decoder = stats.decoder.as_str(),
            ice_path = stats.ice_path.as_str(),
            publisher_version = stats.publisher_version.as_str(),
            fps = stats.fps,
            width = stats.width,
            height = stats.height,
            packets = stats.packets,
            bytes = stats.bytes,
            decoded_frames = stats.decoded_frames,
            shown_frames = stats.shown_frames,
            media = ?stats.media,
            resting = stats.resting,
            audio = stats.audio,
            lost = stats.receive.lost,
            nacks = stats.receive.nacks,
            retransmitted = stats.receive.retransmitted,
            keyframe_requests = stats.receive.keyframe_requests,
            keyframes = stats.receive.keyframes,
            frames_dropped = stats.receive.frames_dropped,
            freezes = stats.receive.freezes,
            freeze_seconds = (stats.receive.freeze_seconds * 10.0).round() / 10.0,
            picture_buffer_ms = stats.receive.buffer_ms.round(),
            jitter_ms = stats.receive.jitter_ms.round(),
            rtt_ms = stats.receive.rtt_ms.round(),
            audio_lost = stats.sound.lost,
            audio_concealed_ms = stats.sound.concealed_ms.round(),
            audio_buffer_ms = stats.sound.buffer_ms.round(),
            audio_holes = stats.sound.holes,
            audio_skips = stats.sound.skips,
            audio_queue_ms = stats.sound.queue_ms.round(),
            audio_behind_ms = stats.sound.behind_ms.map(f64::round),
            picture_hold_ms = stats.sound.hold_ms,
            "stats"
        ),
        Event::Catalog(streams) => tracing::debug!(
            target: "flexspeak::stream",
            session,
            streams = ?streams.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(),
            "catalog"
        ),
        Event::Streamers(streamers) => {
            tracing::debug!(target: "flexspeak::stream", session, ?streamers, "streamers")
        }
        // As often as somebody types on a picture.
        Event::Drawing => {}
    }
}

/// What a share's log line says. Names and the source's title stay out: a window title can
/// hold private text, and viewers are told apart by client id.
#[derive(Debug, Clone, PartialEq)]
struct PublishingSummary {
    active: bool,
    live: bool,
    lost: bool,
    detail: String,
    access: streaming::publishing::Access,
    kind: Option<streaming::publishing::SourceKind>,
    system_audio: bool,
    quality: streaming::publishing::Quality,
    preview: bool,
    requests: Vec<u16>,
    viewers: Vec<(u16, bool)>,
    ending: Option<streaming::publishing::Ending>,
}

impl PublishingSummary {
    fn of(status: &streaming::publishing::Status) -> Self {
        Self {
            active: status.active,
            live: status.live,
            lost: status.lost,
            detail: status.detail.clone(),
            access: status.access,
            kind: status.kind.clone(),
            system_audio: status.system_audio,
            quality: status.quality,
            preview: status.preview,
            requests: status.requests.iter().map(|(id, _)| *id).collect(),
            viewers: status
                .viewers
                .iter()
                .map(|(id, _, on)| (*id, *on))
                .collect(),
            ending: status.ending,
        }
    }
}

/// A share's status comes about once a second; it is logged only when it changes.
fn trace_publishing(session: u64, status: &streaming::publishing::Status) {
    static LAST: std::sync::Mutex<Vec<((u64, u64), PublishingSummary)>> =
        std::sync::Mutex::new(Vec::new());
    let summary = PublishingSummary::of(status);
    let key = (session, status.key);
    {
        let mut last = LAST.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let index = last.iter().position(|(k, _)| *k == key);
        if index.is_some_and(|i| last[i].1 == summary) {
            return;
        }
        // One entry per share this run; a share that ended keeps its last line, so a repeat
        // of it stays quiet too.
        match index {
            Some(i) => last[i].1 = summary.clone(),
            None => last.push((key, summary.clone())),
        }
    }
    tracing::info!(
        target: "flexspeak::stream",
        session,
        key = status.key,
        active = summary.active,
        live = summary.live,
        lost = summary.lost,
        detail = summary.detail.as_str(),
        access = ?summary.access,
        kind = ?summary.kind,
        system_audio = summary.system_audio,
        quality = ?summary.quality,
        preview = summary.preview,
        requests = ?summary.requests,
        viewers = ?summary.viewers,
        ending = ?summary.ending,
        video_frames = status.video_frames,
        audio_frames = status.audio_frames,
        "publishing"
    );
}
