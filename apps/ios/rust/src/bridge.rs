use crate::{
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
use anyhow::{Context, Result};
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
///
/// # Safety
/// The strings must be valid and NUL-terminated, or null. `context` must stay valid for as long
/// as events can arrive.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn flexspeak_connect(
    address: *const c_char,
    nickname: *const c_char,
    password: *const c_char,
    callback: Callback,
    context: *mut c_void,
) -> *mut Session {
    let sink = Sink { callback, context };
    let (address, nickname, password) = unsafe { (text(address), text(nickname), text(password)) };
    match start(address, nickname, password) {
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
) -> Result<(Session, mpsc::Receiver<Event>)> {
    let devices = audio::devices().context("Cannot list audio devices")?;
    let id = SessionId(1);
    let hub = Arc::new(AudioHub::default());
    hub.set_active(Some(id));
    let surfaces = Arc::new(streaming::Surfaces::default());
    let (commands, events) = client::start(
        Config {
            listening: Default::default(),
            id,
            hub,
            channel_health_visible: Arc::new(AtomicBool::new(false)),
            subscribe_all: Arc::new(AtomicBool::new(true)),
            hide_system_clients: Arc::new(AtomicBool::new(true)),
            streaming_visible: Arc::new(AtomicBool::new(true)),
            video_surfaces: surfaces.clone(),
            playback_volume: Arc::new(PlaybackVolume::default()),
            audio_processing: Default::default(),
            transmission: Default::default(),
            ptt: Arc::new(AtomicBool::new(false)),
            address,
            nickname,
            password,
            channel: None,
            input: devices.input.context("This device has no microphone")?,
            output: devices.output.context("This device has no audio output")?,
        },
        false,
    )?;
    Ok((
        Session {
            commands,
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
    let Some(command) = serde_json::from_str(&command)
        .ok()
        .and_then(|value| decode(value, share))
    else {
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

/// Copies the newest picture of a watched stream into `buffer` as RGBA. Returns false when no
/// new picture arrived since the last call, or when the picture needs a larger buffer: the two
/// sizes are then set to what it needs, and it is offered again.
///
/// # Safety
/// `session` must be live, `buffer` must hold `capacity` writable bytes, and the two sizes must
/// be valid to write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn flexspeak_frame(
    session: *mut Session,
    slot: usize,
    buffer: *mut u8,
    capacity: usize,
    width: *mut u32,
    height: *mut u32,
) -> bool {
    let Some(session) = (unsafe { session.as_ref() }) else {
        return false;
    };
    if buffer.is_null() || width.is_null() || height.is_null() {
        return false;
    }
    let Some((frame, picture)) = session.surfaces.get(slot).picture() else {
        return false;
    };
    let newest = (frame.generation, frame.sequence);
    if session.copied.lock().unwrap().get(&slot) == Some(&newest) {
        return false;
    }
    unsafe {
        *width = frame.width;
        *height = frame.height;
    }
    let target = unsafe { std::slice::from_raw_parts_mut(buffer, capacity) };
    if !rgba(picture.as_ref(), frame.width, frame.height, target) {
        return false;
    }
    session.copied.lock().unwrap().insert(slot, newest);
    true
}

/// Writes a picture into `target` as RGBA, rows top first. False when it doesn't fit.
#[cfg(target_os = "ios")]
fn rgba(picture: &dyn Planes, width: u32, height: u32, target: &mut [u8]) -> bool {
    let (w, h) = (width as usize, height as usize);
    let Some(target) = target.get_mut(..w * h * 4) else {
        return false;
    };
    let [(y, sy), (u, su), (v, sv)] = picture.planes();
    // libyuv checks for whole rows, which every decoder's buffer has.
    if y.len() < sy * h || u.len() < su * h.div_ceil(2) || v.len() < sv * h.div_ceil(2) {
        return false;
    }
    // libyuv names formats by their 32-bit value, so its ABGR is R, G, B, A in memory.
    libwebrtc::native::yuv_helper::i420_to_abgr(
        y,
        sy as u32,
        u,
        su as u32,
        v,
        sv as u32,
        target,
        width * 4,
        width as i32,
        height as i32,
    );
    true
}

/// Only a phone watches streams through this library.
#[cfg(not(target_os = "ios"))]
fn rgba(_: &dyn Planes, _: u32, _: u32, _: &mut [u8]) -> bool {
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
        "poke" => Command::Poke(u16::try_from(id("client")?).ok()?, text("message")?),
        "chat" => Command::Chat(
            match text("to")?.as_str() {
                "channel" => ChatTarget::Channel,
                "server" => ChatTarget::Server,
                "client" => ChatTarget::Client(u16::try_from(id("client")?).ok()?),
                _ => return None,
            },
            text("message")?,
        ),
        "move" => Command::Move(vec![u16::try_from(id("client")?).ok()?], id("channel")?),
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
        "canTalk": state.can_talk,
    })
}

fn activity(activity: &Activity) -> Option<String> {
    use ActivityKind::*;
    let name = &activity.name;
    let place = &activity.channel;
    let own = activity.is_self;
    Some(match activity.kind {
        Connected => format!("{name} connected"),
        Disconnected => format!("{name} disconnected"),
        LostConnection => format!("{name} lost connection"),
        Switched if own => format!("You joined {place}"),
        Moved if own => format!("You were moved to {place}"),
        Moved | Switched if activity.entered_yours => format!("{name} joined your channel"),
        Moved | Switched if activity.left_yours => format!("{name} left your channel"),
        Moved | Switched => return None,
        KickedFromChannel if own => "You were kicked from the channel".to_owned(),
        KickedFromChannel => format!("{name} was kicked from the channel"),
        KickedFromServer if own => "You were kicked from the server".to_owned(),
        KickedFromServer => format!("{name} was kicked from the server"),
        Banned if own => "You were banned".to_owned(),
        Banned => format!("{name} was banned"),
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

fn encode(event: Event) -> Value {
    match event {
        Event::Status(text) => json!({ "type": "status", "text": text }),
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
        }),
        Event::Warning { source, detail } => json!({
            "type": "warning",
            "source": format!("{source:?}"),
            "text": detail,
        }),
        Event::Recovered(source) => json!({ "type": "recovered", "source": format!("{source:?}") }),
        Event::Controls { confirmed, pending } => json!({
            "type": "controls",
            "muted": confirmed.map(|state| state.muted),
            "deafened": confirmed.map(|state| state.deafened),
            "pending": pending,
        }),
        Event::ChannelPasswordRequired(id) => json!({ "type": "password", "channel": id }),
        Event::Poked { from, key, message } => {
            json!({ "type": "poked", "from": from, "key": key, "text": message })
        }
        Event::Chat(incoming) => message(incoming),
        Event::Limited => json!({ "type": "limited" }),
        Event::PermissionDenied => json!({ "type": "denied" }),
        Event::Refused(refusal) => json!({ "type": "refused", "text": refusal.sentence() }),
        Event::Done(source) => json!({ "type": "done", "source": format!("{source:?}") }),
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
        }),
        Event::Streaming(streaming::Event::Streamers(ids)) => {
            json!({ "type": "streamers", "ids": ids })
        }
        Event::ClientUsage { .. } | Event::MemberStats { .. } => json!({ "type": "ignored" }),
        Event::Stopped(error) => json!({
            "type": "stopped",
            "error": error.map(|(_, detail)| detail),
        }),
    }
}
