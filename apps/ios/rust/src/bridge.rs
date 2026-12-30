use crate::{
    alerts::Source,
    audio::{self, PlaybackVolume},
    chat,
    client::{
        self, Activity, ActivityKind, Channel, ChatTarget, Command, Config, Event, Member, Snapshot,
    },
    hub::{AudioHub, SessionId},
    streaming::{
        self, Planes, StreamInfo,
        publishing::{Access, Options, Quality, Resolution, ShareSource, SourceKind},
    },
};
use anyhow::Result;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    ffi::{CStr, CString, c_char, c_void},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};
use tokio::sync::mpsc;

/// Receives each event as JSON, on a background thread. The text is valid only during the call.
pub type Callback = extern "C" fn(*const c_char, *mut c_void);

pub(crate) struct Sink {
    pub(crate) callback: Callback,
    pub(crate) context: *mut c_void,
}

// The Swift side owns the context for the app's lifetime and accepts calls from any thread.
unsafe impl Send for Sink {}

impl Sink {
    pub(crate) fn send(&self, event: &Value) {
        if let Ok(text) = CString::new(event.to_string()) {
            (self.callback)(text.as_ptr(), self.context);
        }
    }
}

pub struct Session {
    commands: mpsc::Sender<Command>,
    #[cfg(target_os = "ios")]
    hub: Arc<AudioHub>,
    surfaces: Arc<streaming::Surfaces>,
    /// The picture last copied out of each slot, as its stream and number.
    copied: Mutex<HashMap<usize, (u64, u64)>>,
    /// Which share is running. A phone has one at a time, so Swift never names it.
    share: Arc<AtomicU64>,
}

pub(crate) unsafe fn text(pointer: *const c_char) -> String {
    if pointer.is_null() {
        return String::new();
    }
    // Swift passes NUL-terminated strings that outlive this call.
    unsafe { CStr::from_ptr(pointer) }
        .to_string_lossy()
        .into_owned()
}

/// Starts a session, or reports why it could not through `callback` and returns null.
/// `channel` is the channel to arrive in, with its password; zero leaves that to the server.
///
/// # Safety
/// The strings must be valid and NUL-terminated, or null. `context` must stay valid for as long
/// as events can arrive.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn flexspeak_connect(
    address: *const c_char,
    nickname: *const c_char,
    password: *const c_char,
    channel: u64,
    channel_password: *const c_char,
    callback: Callback,
    context: *mut c_void,
) -> *mut Session {
    let sink = Sink { callback, context };
    let (address, nickname, password) = unsafe { (text(address), text(nickname), text(password)) };
    let channel = (channel != 0).then(|| (channel, unsafe { text(channel_password) }));
    match start(address, nickname, password, channel) {
        Ok((session, mut events)) => {
            let share = session.share.clone();
            std::thread::spawn(move || {
                while let Some(event) = events.blocking_recv() {
                    if let Event::Streaming(streaming::Event::Publishing(status)) = &event {
                        share.store(status.key, Ordering::Relaxed);
                    }
                    sink.send(&encode(event));
                }
            });
            Box::into_raw(Box::new(session))
        }
        Err(error) => {
            sink.send(&json!({ "type": "stopped", "error": format!("{error:#}") }));
            std::ptr::null_mut()
        }
    }
}

fn start(
    address: String,
    nickname: String,
    password: String,
    channel: Option<(u64, String)>,
) -> Result<(Session, mpsc::Receiver<Event>)> {
    let id = SessionId(1);
    let hub = Arc::new(AudioHub::default());
    hub.set_active(Some(id));
    let surfaces = Arc::new(streaming::Surfaces::default());
    let (commands, events) = client::start(
        Config {
            listening: Default::default(),
            id,
            hub: hub.clone(),
            channel_health_visible: Arc::new(AtomicBool::new(false)),
            subscribe_all: Arc::new(AtomicBool::new(true)),
            hide_system_clients: Arc::new(AtomicBool::new(true)),
            streaming_visible: Arc::new(AtomicBool::new(true)),
            video_surfaces: surfaces.clone(),
            playback_volume: Arc::new(PlaybackVolume::default()),
            audio_processing: Default::default(),
            transmission: Default::default(),
            ptt: Arc::new(AtomicBool::new(false)),
            whisper: Default::default(),
            address,
            nickname,
            password,
            identity: None,
            channel,
            unattended: false,
            // Whichever the phone uses; `AudioRoutes.swift` tells it which microphone that is.
            input: None,
            output: None,
        },
        false,
    )?;
    Ok((
        Session {
            commands,
            #[cfg(target_os = "ios")]
            hub,
            surfaces,
            copied: Mutex::default(),
            share: Arc::default(),
        },
        events,
    ))
}

/// Sends one JSON command to the session. Unknown commands are ignored.
///
/// # Safety
/// `session` must come from `flexspeak_connect` and not have been disconnected.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn flexspeak_command(session: *mut Session, command: *const c_char) {
    let Some(session) = (unsafe { session.as_ref() }) else {
        return;
    };
    let command = unsafe { text(command) };
    let share = session.share.load(Ordering::Relaxed);
    let Ok(value) = serde_json::from_str::<Value>(&command) else {
        return;
    };
    // A watched stream's own volume is kept by its surface, not by the session.
    if value["type"] == "streamVolume" {
        if let (Some(slot), Some(percent)) = (value["slot"].as_u64(), value["percent"].as_f64()) {
            session
                .surfaces
                .get(slot as usize)
                .set_volume(percent as f32 / 100.0);
        }
        return;
    }
    // The devices belong to the hub, connected or not.
    #[cfg(target_os = "ios")]
    if value["type"] == "restartAudio" {
        session.hub.restart();
        return;
    }
    let Some(command) = decode(value, share) else {
        return;
    };
    let _ = session.commands.try_send(command);
}

/// Ends the session and frees it. Events stop after one final `stopped`.
///
/// # Safety
/// `session` must come from `flexspeak_connect`, and must not be used afterwards.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn flexspeak_disconnect(session: *mut Session) {
    if session.is_null() {
        return;
    }
    let session = unsafe { Box::from_raw(session) };
    let _ = session.commands.try_send(Command::Stop);
}

/// Leaves every server before the app is closed, waiting up to a second for it. Without a goodbye
/// a server keeps the connection for half a minute, and may turn the next one away meanwhile.
#[unsafe(no_mangle)]
pub extern "C" fn flexspeak_leave_all() {
    client::stop_all(std::time::Duration::from_secs(1));
}

/// Whether the server refused a connection because an earlier one of ours is still there: the
/// phone lost its network or the app was closed, and the server hasn't noticed yet.
fn lingering(detail: &str) -> bool {
    detail.contains("ClientTooManyClonesConnected")
}

/// Whether a watched stream has a picture newer than the last one copied, and its size and how
/// far it is turned, in degrees.
///
/// # Safety
/// `session` must be live, and the three results valid to write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn flexspeak_frame_peek(
    session: *mut Session,
    slot: usize,
    width: *mut u32,
    height: *mut u32,
    rotation: *mut f32,
) -> bool {
    let Some(session) = (unsafe { session.as_ref() }) else {
        return false;
    };
    if width.is_null() || height.is_null() || rotation.is_null() {
        return false;
    }
    let Some(frame) = session.surfaces.get(slot).latest() else {
        return false;
    };
    if session.copied.lock().unwrap().get(&slot) == Some(&(frame.generation, frame.sequence)) {
        return false;
    }
    unsafe {
        *width = frame.width;
        *height = frame.height;
        *rotation = frame.rotation.to_degrees();
    }
    true
}

/// Copies the newest picture of a watched stream into the two planes of an NV12 pixel buffer of
/// `width` by `height`, which a phone's display takes as it is. False when there is none, or
/// its size is no longer the one peeked: peek again.
///
/// # Safety
/// `session` must be live, and `y` and `uv` writable for `y_len` and `uv_len` bytes.
#[unsafe(no_mangle)]
// A C call, so the buffer's two planes arrive as separate arguments.
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn flexspeak_frame_nv12(
    session: *mut Session,
    slot: usize,
    width: u32,
    height: u32,
    y: *mut u8,
    y_stride: u32,
    y_len: usize,
    uv: *mut u8,
    uv_stride: u32,
    uv_len: usize,
) -> bool {
    let Some(session) = (unsafe { session.as_ref() }) else {
        return false;
    };
    if y.is_null() || uv.is_null() {
        return false;
    }
    let Some((frame, picture)) = session.surfaces.get(slot).picture() else {
        return false;
    };
    if (frame.width, frame.height) != (width, height) {
        return false;
    }
    let (y, uv) = unsafe {
        (
            std::slice::from_raw_parts_mut(y, y_len),
            std::slice::from_raw_parts_mut(uv, uv_len),
        )
    };
    if !nv12(
        picture.as_ref(),
        width,
        height,
        (y, y_stride),
        (uv, uv_stride),
    ) {
        return false;
    }
    session
        .copied
        .lock()
        .unwrap()
        .insert(slot, (frame.generation, frame.sequence));
    true
}

/// Writes a picture's planes as NV12. False when a buffer is too small for it.
#[cfg(target_os = "ios")]
fn nv12(
    picture: &dyn Planes,
    width: u32,
    height: u32,
    (to_y, to_y_stride): (&mut [u8], u32),
    (to_uv, to_uv_stride): (&mut [u8], u32),
) -> bool {
    let h = height as usize;
    let chroma = h.div_ceil(2);
    if to_y_stride < width
        || to_uv_stride < width.div_ceil(2) * 2
        || to_y.len() < to_y_stride as usize * h
        || to_uv.len() < to_uv_stride as usize * chroma
    {
        return false;
    }
    let [(y, sy), (u, su), (v, sv)] = match picture.planes() {
        streaming::PlaneData::I420(planes) => planes,
        // Your own share, as the encoder has it.
        streaming::PlaneData::Nv12([(y, sy), (uv, suv)]) => {
            let (row, uv_row) = (width as usize, width.div_ceil(2) as usize * 2);
            if sy < row || suv < uv_row || y.len() < sy * h || uv.len() < suv * chroma {
                return false;
            }
            for (to, from) in (to_y.chunks_mut(to_y_stride as usize)).zip(y.chunks(sy).take(h)) {
                to[..row].copy_from_slice(&from[..row]);
            }
            for (to, from) in
                (to_uv.chunks_mut(to_uv_stride as usize)).zip(uv.chunks(suv).take(chroma))
            {
                to[..uv_row].copy_from_slice(&from[..uv_row]);
            }
            return true;
        }
    };
    // libyuv checks for whole rows, which every decoder's buffer has.
    if y.len() < sy * h || u.len() < su * chroma || v.len() < sv * chroma {
        return false;
    }
    libwebrtc::native::yuv_helper::i420_to_nv12(
        y,
        sy as u32,
        u,
        su as u32,
        v,
        sv as u32,
        to_y,
        to_y_stride,
        to_uv,
        to_uv_stride,
        width as i32,
        height as i32,
    );
    true
}

/// Only a phone watches streams through this library.
#[cfg(not(target_os = "ios"))]
fn nv12(_: &dyn Planes, _: u32, _: u32, _: (&mut [u8], u32), _: (&mut [u8], u32)) -> bool {
    false
}

/// Hands one NV12 screen picture from the broadcast extension to the running share.
///
/// # Safety
/// `y` and `uv` must be readable for `y_len` and `uv_len` bytes during the call.
#[cfg(target_os = "ios")]
#[unsafe(no_mangle)]
// A C call, so the picture's two planes arrive as separate arguments.
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn flexspeak_push_screen(
    y: *const u8,
    y_len: usize,
    y_stride: u32,
    uv: *const u8,
    uv_len: usize,
    uv_stride: u32,
    width: u32,
    height: u32,
    rotation: u32,
) {
    if y.is_null() || uv.is_null() {
        return;
    }
    streaming::broadcast::deliver(
        streaming::broadcast::Picture {
            y: unsafe { std::slice::from_raw_parts(y, y_len) },
            y_stride,
            uv: unsafe { std::slice::from_raw_parts(uv, uv_len) },
            uv_stride,
            width,
            height,
        },
        rotation,
    );
}

/// `share` is the running share, for the commands about it.
fn decode(value: Value, share: u64) -> Option<Command> {
    let text = |key: &str| value[key].as_str().map(str::to_owned);
    let flag = |key: &str| value[key].as_bool();
    let id = |key: &str| value[key].as_u64();
    Some(match value["type"].as_str()? {
        "mute" => Command::Mute(flag("value")?),
        "deafen" => Command::Deafen(flag("value")?),
        "join" => Command::Join(id("channel")?, text("password").unwrap_or_default()),
        "poke" => Command::Poke(vec![u16::try_from(id("client")?).ok()?], text("message")?),
        "chat" => Command::Chat(
            match text("to")?.as_str() {
                "channel" => ChatTarget::Channel,
                "server" => ChatTarget::Server,
                "client" => ChatTarget::Client(u16::try_from(id("client")?).ok()?),
                _ => return None,
            },
            text("message")?,
            None,
        ),
        "move" => Command::Move(vec![u16::try_from(id("client")?).ok()?], id("channel")?),
        "reconnect" => Command::Reconnect,
        "refreshStreams" => Command::RefreshStreams,
        "watch" => Command::WatchStream(text("stream")?),
        "stopWatching" => Command::StopWatching(text("stream")),
        "startSharing" => Command::StartSharing(Options {
            source: ShareSource {
                kind: SourceKind::Screen(None),
                name: "iPhone screen".into(),
            },
            audio: None,
            voice_output: None,
            quality: phone_quality(text("quality").as_deref()),
            access: if text("access").as_deref() == Some("public") {
                Access::Public
            } else {
                Access::Private
            },
            fast_capture: false,
            hardware_av1: false,
            drawing: Default::default(),
        }),
        "stopSharing" => Command::StopSharing(None),
        "decideViewer" => {
            Command::DecideViewer(share, u16::try_from(id("client")?).ok()?, flag("allow")?)
        }
        _ => return None,
    })
}

/// Phones encode in software, so they share at a lower frame rate than the desktop presets.
fn phone_quality(name: Option<&str>) -> Quality {
    let (resolution, video_kbps) = if name == Some("saver") {
        (Resolution::P480, 800)
    } else {
        (Resolution::P720, 2000)
    };
    Quality {
        resolution,
        frame_rate: 15,
        video_kbps,
        audio_kbps: 64,
        struggle: Default::default(),
    }
}

fn member(member: &Member) -> Value {
    json!({
        "id": member.id,
        "uid": member.uid,
        "name": member.name,
        "isSelf": member.is_self,
        "micMuted": member.mic_muted,
        "micDeactivated": member.mic_deactivated,
        "soundMuted": member.sound_muted,
        "canPoke": member.can_poke,
        "canMove": member.can_move,
    })
}

fn channel(channel: &Channel) -> Value {
    json!({
        "id": channel.id,
        "name": channel.name,
        "depth": channel.depth,
        "hasPassword": channel.has_password,
        "canJoin": channel.join_access.can_request(),
        "members": channel.members.iter().map(member).collect::<Vec<_>>(),
    })
}

fn snapshot(state: &Snapshot) -> Value {
    json!({
        "type": "state",
        "server": state.server,
        "serverVersion": state.server_version,
        "channels": state.channels.iter().map(channel).collect::<Vec<_>>(),
        "current": state.current.as_ref().map(|channel| channel.id),
        "canTalk": !state.silenced,
    })
}

fn activity(activity: &Activity) -> Option<String> {
    use ActivityKind::*;
    let name = &activity.name;
    let place = &activity.channel;
    let own = activity.is_self;
    let by = activity.by.words();
    Some(match activity.kind {
        Connected => format!("{name} connected"),
        Disconnected => format!("{name} disconnected"),
        LostConnection => format!("{name} lost connection"),
        Switched if own => format!("You joined {place}"),
        Moved if own => format!("You were moved to {place}{by}"),
        Switched if activity.entered_yours => format!("{name} joined your channel"),
        Switched | SwitchedAway if activity.left_yours => format!("{name} left your channel"),
        Moved if activity.entered_yours => format!("{name} was moved to your channel{by}"),
        Moved | MovedAway if activity.left_yours => {
            format!("{name} was moved out of your channel{by}")
        }
        Moved | Switched | MovedAway | SwitchedAway => return None,
        KickedFromChannel if own => format!("You were kicked from the channel{by}"),
        KickedFromChannel => format!("{name} was kicked from the channel{by}"),
        KickedFromServer if own => format!("You were kicked from the server{by}"),
        KickedFromServer => format!("{name} was kicked from the server{by}"),
        Banned if own => format!("You were banned{by}"),
        Banned => format!("{name} was banned{by}"),
        RecordingStarted => format!("{name} started recording"),
        RecordingStopped => format!("{name} stopped recording"),
        TalkPowerGranted => format!("{name} got talk power"),
        TalkPowerRevoked => format!("{name} lost talk power"),
        Whispered => format!("{name} whispered to you"),
        ServerGroupAssigned => format!("You were added to {place}"),
        ServerGroupRevoked => format!("You were removed from {place}"),
        ChannelGroupChanged => format!("You are now in {place}"),
    })
}

fn message(message: chat::Incoming) -> Value {
    let (scope, key) = match message.scope {
        chat::Scope::Channel => ("channel", String::new()),
        chat::Scope::Server => ("server", String::new()),
        chat::Scope::Private(key) => ("private", key),
        chat::Scope::Past(channel) => ("past", channel.to_string()),
    };
    json!({
        "type": "chat",
        "scope": scope,
        "key": key,
        "own": message.own,
        "sender": message.sender,
        "from": message.from,
        "peer": message.peer,
        "text": message.text,
    })
}

/// The size of the newest playback callback; only a phone reports it.
fn callback_frames() -> u64 {
    #[cfg(target_os = "ios")]
    return audio::PLAYBACK_CALLBACK_FRAMES.load(Ordering::Relaxed);
    #[cfg(not(target_os = "ios"))]
    0
}

fn stream(stream: &StreamInfo) -> Value {
    json!({
        "id": stream.id,
        "publisher": stream.publisher,
        "name": stream.name,
        "viewers": stream.viewers,
        "hasAudio": stream.has_audio,
    })
}

/// A problem as the strip over the voice controls says it. The desktop app has these words under
/// a heading that names what didn't work, and some of them don't say it themselves.
fn problem(source: Source, detail: String) -> String {
    match source {
        Source::Join | Source::Chat | Source::Controls => format!("{}. {detail}", source.title()),
        _ => detail,
    }
}

fn encode(event: Event) -> Value {
    match event {
        Event::Status(text) => json!({ "type": "status", "text": text }),
        Event::Reconnecting { wait, cause } => json!({
            "type": "reconnecting",
            "waitMs": u64::try_from(wait.as_millis()).unwrap_or(u64::MAX),
            "text": cause.sentence(),
        }),
        Event::Connected(audio) => json!({ "type": "connected", "text": audio }),
        Event::State(state) => snapshot(&state),
        Event::Activity(list) => json!({
            "type": "activity",
            "lines": list.iter().filter_map(activity).collect::<Vec<_>>(),
        }),
        Event::Talking(ids) => json!({ "type": "talking", "ids": ids }),
        Event::Transmitting(on) => json!({ "type": "transmitting", "value": on }),
        Event::Meter {
            level,
            sent,
            received,
            ..
        } => json!({
            "type": "meter",
            "level": level,
            "sent": sent,
            "received": received,
            "gaps": audio::playback_gaps(),
            "callbackFrames": callback_frames(),
        }),
        Event::Usage {
            network,
            connection,
        } => json!({
            "type": "usage",
            "upload": network.upload_per_second,
            "download": network.download_per_second,
            "uploaded": network.uploaded,
            "downloaded": network.downloaded,
            "ping": connection.ping_ms,
            "pingDeviation": connection.ping_deviation_ms,
            "lossIn": connection.packet_loss_in,
            "lossOut": connection.packet_loss_out,
            "health": connection.health().label(),
            "silent": connection.server_silent_seconds,
        }),
        Event::Warning { source, detail } => json!({
            "type": "warning",
            "source": format!("{source:?}"),
            "text": problem(source, detail),
        }),
        Event::Recovered(source) => json!({ "type": "recovered", "source": format!("{source:?}") }),
        // One source for all of it, so each takes the last one's place and nothing missing ends it.
        Event::Devices(devices) => match devices.trouble {
            Some(trouble) => json!({
                "type": "warning",
                "source": "Audio",
                "text": trouble.text(),
            }),
            None => json!({ "type": "recovered", "source": "Audio" }),
        },
        Event::Controls { confirmed, pending } => json!({
            "type": "controls",
            "muted": confirmed.map(|state| state.muted),
            "deafened": confirmed.map(|state| state.deafened),
            "pending": pending,
        }),
        Event::ChannelPasswordRequired(id) => json!({ "type": "password", "channel": id }),
        Event::Poked {
            from, key, message, ..
        } => {
            json!({ "type": "poked", "from": from, "key": key, "text": message })
        }
        Event::Chat(incoming) => message(incoming),
        // A refused message reads as it did before refusals named the message.
        Event::ChatRefused(_, detail) => json!({
            "type": "warning",
            "source": "Chat",
            "text": problem(Source::Chat, detail),
        }),
        Event::Welcome { .. }
        | Event::Whispers { .. }
        | Event::MusicBots(_)
        | Event::ChannelDescription { .. }
        | Event::NameRefused { .. } => json!({ "type": "ignored" }),
        Event::Limited => json!({ "type": "limited" }),
        Event::PermissionDenied => json!({ "type": "denied" }),
        Event::Refused(refusal) => json!({ "type": "refused", "text": refusal.sentence() }),
        Event::Done(source) => json!({ "type": "done", "source": format!("{source:?}") }),
        Event::PokeSent { .. } | Event::GroupsHidden => json!({ "type": "ignored" }),
        Event::Streaming(streaming::Event::Lost) => json!({ "type": "ignored" }),
        Event::Streaming(streaming::Event::Catalog(list)) => json!({
            "type": "catalog",
            "streams": list.iter().map(stream).collect::<Vec<_>>(),
        }),
        Event::Streaming(streaming::Event::Notice(text)) => {
            json!({ "type": "notice", "text": text })
        }
        Event::Streaming(streaming::Event::State {
            slot,
            stream: info,
            phase,
            detail,
            ..
        }) => json!({
            "type": "watch",
            "slot": slot,
            "stream": stream(&info),
            "active": phase.active(),
            "phase": phase.label(),
            "detail": detail,
        }),
        Event::Streaming(streaming::Event::Publishing(status)) => json!({
            "type": "sharing",
            "active": status.active,
            "live": status.live,
            "detail": status.detail,
            "videoFrames": status.video_frames,
            "requests": status.requests.iter()
                .map(|(id, name)| json!({ "id": id, "name": name }))
                .collect::<Vec<_>>(),
            "viewers": status.viewers.iter()
                .map(|(id, name, ready)| json!({ "id": id, "name": name, "ready": ready }))
                .collect::<Vec<_>>(),
        }),
        Event::Streaming(streaming::Event::Stats { stats, .. }) => json!({
            "type": "streamStats",
            "codec": stats.codec,
            "decoder": stats.decoder,
            "path": stats.ice_path,
            "fps": stats.fps,
            "width": stats.width,
            "height": stats.height,
            "decodedFrames": stats.decoded_frames,
            "bytes": stats.bytes,
            "audio": stats.audio,
        }),
        Event::Streaming(streaming::Event::Streamers(ids)) => {
            json!({ "type": "streamers", "ids": ids })
        }
        Event::Streaming(streaming::Event::Drawing)
        | Event::ClientUsage { .. }
        | Event::MemberStats { .. }
        | Event::Icon(..) => {
            json!({ "type": "ignored" })
        }
        Event::Stopped(error) => json!({
            "type": "stopped",
            "lingering": error.as_ref().is_some_and(|(_, detail)| lingering(detail)),
            "error": error.map(|(_, detail)| detail),
        }),
    }
}
