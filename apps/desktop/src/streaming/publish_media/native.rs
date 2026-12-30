//! Captures a share's picture and sound and sends them to everyone who watches.

mod pictures;
mod sound;
mod sources;
mod viewers;

#[cfg(not(target_os = "ios"))]
use super::super::camera;
use super::super::pace::{Pictures, SoundClock};
use super::super::publishing::{MAX_VIEWERS, Quality, SourceKind};
use super::super::{MAX_CANDIDATES, room};
use super::*;

use anyhow::{Context, anyhow, ensure};
use futures::StreamExt;
use futures::stream::FuturesUnordered;

use libwebrtc::audio_source::AudioSourceOptions;
use libwebrtc::audio_source::native::NativeAudioSource;
#[cfg(not(target_os = "ios"))]
use libwebrtc::desktop_capturer::DesktopCapturer;
use libwebrtc::peer_connection::PeerConnectionState;
use libwebrtc::peer_connection_factory::PeerConnectionFactory;
use libwebrtc::peer_connection_factory::native::PeerConnectionFactoryExt;
use libwebrtc::video_frame::{VideoFrame, VideoRotation};
use libwebrtc::video_source::VideoResolution;
use libwebrtc::video_source::native::NativeVideoSource;
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use pictures::{Preview, Shared, Sink, fit, rotation};
#[cfg(target_os = "macos")]
pub(super) use sound::request_system_audio_access;
use sound::{BLOCK, Sound, Speakers, block};
#[cfg(target_os = "windows")]
use sources::gone;
#[cfg(target_os = "windows")]
pub use sources::monitor;
#[cfg(not(target_os = "ios"))]
use sources::start_desktop;
#[cfg(not(target_os = "ios"))]
pub use sources::{camera_access, quick_sources, sources, still};
use viewers::{
    Callback, IDLE_FRAME, Negotiation, Peer, RECONNECT_GRACE, Step, VIEWER_STATS, ViewerStats,
    add_candidates, add_peer, emit, leave, limit, log_viewer, measure, signal, step, video_codecs,
    viewer_stats,
};

/// Fast capture failed during a share: the standard capture takes over where it left off,
/// so viewers see a hitch at most, and the sharer is told.
#[cfg(target_os = "windows")]
fn fall_back(
    kind: &SourceKind,
    sink: &Arc<Sink>,
    events: &mpsc::Sender<Output>,
    error: anyhow::Error,
) -> Result<DesktopCapturer> {
    let desktop = start_desktop(kind, sink.clone())
        .with_context(|| format!("Fast capture stopped working ({error:#})"))?;
    emit(events, Output::StandardCapture(error))?;
    Ok(desktop)
}

/// What to say when a source that opened never gave a picture.
fn no_picture(kind: &SourceKind) -> Plain {
    Plain(match kind {
        SourceKind::Camera(_) => "No picture came from the camera. Another app may be using it.",
        SourceKind::Window(_) => {
            "No picture came from the window. If it's minimized, open it and share it again."
        }
        SourceKind::Screen(_) if cfg!(target_os = "macos") => {
            "No picture arrived. Check that macOS lets Flexspeak record the screen."
        }
        SourceKind::Screen(_) => "No picture came from the screen.",
    })
}

/// The tick that checks the share and moves system audio along: often while there is
/// audio to move, otherwise once a second.
fn audio_tick(audio: bool) -> tokio::time::Interval {
    let mut tick = tokio::time::interval(if audio {
        Duration::from_millis(10)
    } else {
        Duration::from_secs(1)
    });
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    tick
}

fn frame_interval(quality: Quality) -> Duration {
    Duration::from_secs_f64(1.0 / f64::from(quality.fps()))
}

fn frame_tick(quality: Quality) -> tokio::time::Interval {
    let mut tick = tokio::time::interval(frame_interval(quality));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    tick
}

/// How soon to look again for a picture that is nearly there.
const LOOK: Duration = Duration::from_millis(2);

/// Waits for the next video tick, or with `nearly` for the next look in between. Whether it
/// was the tick.
async fn next_look(tick: &mut tokio::time::Interval, nearly: bool) -> bool {
    tokio::select! {
        biased;
        _ = tick.tick() => true,
        _ = tokio::time::sleep(LOOK), if nearly => false,
    }
}

/// Packs a largest size into one atomic, so the capture callback reads it without a lock.
fn pack((width, height): (u32, u32)) -> u64 {
    (u64::from(width) << 32) | u64::from(height)
}

fn unpack(size: u64) -> (u32, u32) {
    ((size >> 32) as u32, size as u32)
}

pub async fn run(
    options: Options,
    mut input: mpsc::Receiver<Input>,
    mut cancel: watch::Receiver<bool>,
    active: Arc<AtomicBool>,
    canvas: Option<Arc<Canvas>>,
    events: &mpsc::Sender<Output>,
) -> Result<()> {
    if !active.load(Ordering::Acquire) {
        return Ok(());
    }
    let factory = PeerConnectionFactory::default();
    factory.set_adm_recording_enabled(false);
    factory.set_adm_playout_enabled(false);
    let camera = options.source.kind.is_camera();
    let codecs = video_codecs(&factory, options.hardware_av1);
    let hardware_av1 = codecs
        .first()
        .is_some_and(|c| c.mime_type.eq_ignore_ascii_case("video/AV1"));
    tracing::info!(
        codecs = ?codecs.iter().map(|c| c.mime_type.as_str()).collect::<Vec<_>>(),
        hardware_av1,
        asked_hardware_av1 = options.hardware_av1,
        fast_capture = options.fast_capture,
        quality = ?options.quality,
        camera,
        "share starting"
    );
    // The official TS6 client silently drops an offer without an audio section, so a share
    // without system audio still negotiates this track and sends silence on it. No queue:
    // blocks go out as they come, and `SoundClock` says where silence belongs.
    let audio = NativeAudioSource::new(AudioSourceOptions::default(), 48000, 2, 0);
    let audio_track = factory.create_audio_track("system-audio", audio.clone());
    let mut quality = options.quality;
    quality.validate()?;
    let max_size = quality.max_size();
    #[cfg(target_os = "windows")]
    let first_interval = frame_interval(quality);
    // The largest picture, which a quality change can move while the share runs.
    let largest = Arc::new(std::sync::atomic::AtomicU64::new(pack(max_size)));
    let latest = Arc::new(Mutex::new(None));
    let failure = Arc::new(Mutex::new(None));
    // Until someone watches, a camera's frames are converted only now and then.
    let idle = Arc::new(AtomicBool::new(false));
    let sink = Arc::new(Sink {
        running: active.clone(),
        idle: idle.clone(),
        last_conversion: Mutex::new(
            Instant::now()
                .checked_sub(IDLE_FRAME)
                .unwrap_or_else(Instant::now),
        ),
        largest: largest.clone(),
        intermediate: Mutex::new(None),
        latest: latest.clone(),
        failure: failure.clone(),
    });
    #[cfg(not(target_os = "ios"))]
    let mut capture = None;
    #[cfg(not(target_os = "ios"))]
    let mut camera_capture = None;
    #[cfg(target_os = "windows")]
    let mut fast = None;
    #[cfg(target_os = "windows")]
    if options.fast_capture {
        let target = match options.source.kind {
            SourceKind::Screen(Some(id)) => Some(crate::streaming::wgc::Target::Screen(id)),
            SourceKind::Window(id) => Some(crate::streaming::wgc::Target::Window(id)),
            _ => None,
        };
        if let Some(target) = target {
            // NVENC takes NV12 as the GPU made it. Without it, frames stay I420.
            match crate::streaming::wgc::Capture::open(
                target,
                max_size,
                first_interval,
                hardware_av1,
            ) {
                Ok(started) => fast = Some(started),
                Err(error) => {
                    tracing::warn!("Fast capture unavailable, using standard capture: {error:#}")
                }
            }
        }
    }
    #[cfg(target_os = "windows")]
    let fast_started = fast.is_some();
    // The newest picture, and whether it has still to go out. Fast capture's is sent again
    // until a newer one arrives: Windows gives frames only when the picture changes, but
    // encoders expect them steadily, and a viewer who joins needs one to start from.
    let mut picture: Option<VideoFrame<Shared>> = None;
    let mut fresh = false;
    // When it was taken, which its time stamp says so that motion plays as it happened.
    let mut taken = Instant::now();
    #[cfg(target_os = "macos")]
    let fast_started = false;
    #[cfg(not(target_os = "ios"))]
    if let SourceKind::Camera(id) = &options.source.kind {
        tokio::select! {
            biased;
            _ = cancel.changed() => return Ok(()),
            result = camera::request_access() => result.context(Plain(
                "Flexspeak isn't allowed to use the camera. Allow it in your system's privacy settings.",
            ))?,
        }
        if !active.load(Ordering::Acquire) {
            return Ok(());
        }
        let sink = sink.clone();
        #[cfg(target_os = "windows")]
        let opened = camera::Capture::open_planes(id, quality, move |planes| sink.planes(&planes));
        #[cfg(not(target_os = "windows"))]
        let opened = camera::Capture::open(id, quality, move |data, stride, width, height| {
            sink.bgra(data, stride, width, height)
        });
        camera_capture = Some(opened.context(Plain(
            "The camera can't be opened. Another app may be using it.",
        ))?);
    } else if !fast_started {
        capture = Some(start_desktop(&options.source.kind, sink.clone())?);
    }
    // A phone's screen arrives from its broadcast extension, by way of the app.
    #[cfg(target_os = "ios")]
    let _broadcast = {
        ensure!(
            matches!(options.source.kind, SourceKind::Screen(_)),
            "A phone shares its screen"
        );
        let sink = sink.clone();
        super::super::broadcast::attach(Box::new(move |picture| sink.nv12(&picture)))
    };
    // What the sound has to tell the sharer, sent on after each step.
    let mut said: Vec<Output> = Vec::new();
    let mut sound = Sound::new(Speakers(active.clone()), options.voice_output.clone());
    if options.audio.is_some() {
        sound.set(options.audio.clone(), Instant::now(), &mut said);
    }
    let mut sound_clock = SoundClock::default();
    let (callbacks, mut callback_rx) = mpsc::channel(128);
    let overflow = Arc::new(AtomicBool::new(false));
    let mut peers: HashMap<PeerKey, Peer> = HashMap::new();
    // Viewers whose offer is still being made, with the candidates gathered meanwhile.
    let mut adding: HashMap<PeerKey, Vec<Value>> = HashMap::new();
    // Each viewer's signaling runs here, beside the media, so a slow or failing viewer
    // delays and ends only itself.
    let mut negotiating: FuturesUnordered<Negotiation> = FuturesUnordered::new();
    let servers: Vec<String> = vec![
        "stun:turn.teamspeak.com:3478".into(),
        "stun:turn2.teamspeak.com:3478".into(),
    ];
    let start = Instant::now();
    // The last picture's time stamp, in microseconds. They only ever go up.
    let mut stamp = 0_i64;
    let mut last_video = Instant::now();
    let mut last_stats = Instant::now();
    let mut last_viewer_stats = Instant::now();
    let mut reading_viewers: Option<ViewerStats> = None;
    let mut frames = 0;
    let mut audio_frames = 0;
    let mut level = 0.0_f32;
    let mut ticking = sound.capture.is_some();
    let mut tick = audio_tick(ticking);
    let mut video_tick = frame_tick(quality);
    let mut pictures = Pictures::new(frame_interval(quality), start);
    let mut preview: Option<Preview> = None;
    let result = async {
        loop {
            if !active.load(Ordering::Acquire) { return Ok(()); }
            ensure!(!overflow.load(Ordering::Relaxed),"Too many publisher connection events");
            // Your own preview on screen counts as someone watching.
            let previewed = preview.as_ref().is_some_and(|p| p.surface.shown());
            idle.store(peers.is_empty() && adding.is_empty() && frames > 0 && !previewed, Ordering::Relaxed);
            for event in said.drain(..) { emit(events,event)?; }
            // Whoever watches gets sound without a break, be it silence.
            let brisk = sound.capture.is_some() || !peers.is_empty();
            if brisk != ticking { ticking = brisk; tick = audio_tick(brisk); }
            // A picture that is on its way from the GPU, or came right after the last one.
            #[cfg(target_os = "windows")]
            let nearly = fresh || fast.as_ref().is_some_and(crate::streaming::wgc::Capture::waiting);
            #[cfg(not(target_os = "windows"))]
            let nearly = fresh;
            tokio::select! {
                biased;
                _ = cancel.changed() => return Ok(()),
                command = input.recv() => {
                    let Some(command) = command else { return Ok(()); };
                    match command {
                        Input::Add(id) if !peers.contains_key(&id) && !adding.contains_key(&id) => {
                            if peers.len() + adding.len() >= MAX_VIEWERS {
                                leave(&mut peers, id, events, &anyhow!("Too many viewers"))?;
                                continue;
                            }
                            adding.insert(id, Vec::new());
                            let video = NativeVideoSource::new(VideoResolution { width: quality.max_size().0, height: quality.max_size().1 }, !camera);
                            // They start from the picture there is. Until its first one a
                            // source sends black.
                            if let Some(picture) = &picture { video.capture_frame(picture); }
                            pictures.wake(Instant::now());
                            let (factory, audio) = (factory.clone(), audio_track.clone());
                            let (callbacks, overflow, servers, codecs) = (callbacks.clone(), overflow.clone(), servers.clone(), codecs.clone());
                            let canvas = canvas.clone().filter(|canvas| canvas.lets().offered);
                            negotiating.push(step(id, async move {
                                let (peer, offer) = add_peer(&factory,video,&audio,id,callbacks,overflow,servers,quality,&codecs,canvas).await?;
                                Ok(Step::Offered(Box::new(peer), offer))
                            }));
                        },
                        Input::Remove(id) => { peers.remove(&id); adding.remove(&id); },
                        Input::Configure(live) => {
                            let pressed = live.quality == quality;
                            if sound.configure(live.audio, pressed, Instant::now(), &mut said) { level = 0.0; }
                            if live.quality != quality && live.quality.validate().is_ok() {
                                quality = live.quality;
                                largest.store(pack(quality.max_size()), Ordering::Relaxed);
                                video_tick = frame_tick(quality);
                                pictures.set_interval(frame_interval(quality), Instant::now());
                                // A still screen gives no other picture, so the last one is
                                // made to fit and carries the new quality.
                                if let Some(picture) = &mut picture {
                                    let (width, height) = quality.max_size();
                                    if picture.buffer.0.width() > width || picture.buffer.0.height() > height {
                                        picture.buffer = Shared::new(Box::new(fit(picture.buffer.0.to_i420(), (width, height), &mut None)));
                                    }
                                }
                                #[cfg(target_os = "windows")]
                                if let Some(running) = &mut fast
                                    && let Err(error) = running.reconfigure(quality.max_size(), frame_interval(quality))
                                {
                                    fast = None;
                                    capture = Some(fall_back(&options.source.kind, &sink, events, error)?);
                                }
                                for (id, peer) in &peers {
                                    if let Err(error) = limit(&peer.pc, quality, peer.line.limits(quality)) {
                                        tracing::warn!("Could not apply the new quality to viewer {id:?}: {error:#}");
                                    }
                                }
                            }
                        },
                        Input::VoiceOutput(device) => sound.voice_moved(device, Instant::now()),
                        Input::Preview(next) => {
                            preview = next.map(|(surface, generation)| Preview::new(surface, generation));
                        },
                        Input::Signal(id,input) => {
                            if let Some(Err(error)) = peers.get_mut(&id).map(|peer| signal(peer,id,input,quality,&mut negotiating)) {
                                leave(&mut peers, id, events, &error)?;
                            }
                        },
                        Input::Add(_) => {},
                    }
                },
                Some((id,result)) = negotiating.next(), if !negotiating.is_empty() => match result {
                    // A viewer removed meanwhile drops (and closes) its connection here.
                    Ok(Step::Offered(peer,offer)) => if let Some(gathered) = adding.remove(&id) {
                        let sent = emit(events,Output::Offer(id,offer));
                        // Candidates there is no room for are left out, as above.
                        if sent.is_ok() { for value in gathered { let _ = emit(events,Output::Signal(id,value)); } }
                        match sent {
                            Ok(()) => {
                                // The quality may have changed while the offer was made.
                                if let Err(error) = limit(&peer.pc, quality, peer.line.limits(quality)) {
                                    tracing::warn!("Could not apply the quality to viewer {id:?}: {error:#}");
                                }
                                peers.insert(id,*peer);
                            },
                            Err(error) => leave(&mut peers, id, events, &error)?,
                        }
                    },
                    Ok(Step::Answered) => if let Some(peer) = peers.get_mut(&id) {
                        peer.answering = false;
                        peer.answered = true;
                        let early = std::mem::take(&mut peer.candidates);
                        if !early.is_empty() { negotiating.push(step(id, add_candidates(peer.pc.clone(), early))); }
                    },
                    Ok(Step::Candidates) => {},
                    Err(error) => if adding.remove(&id).is_some() || peers.contains_key(&id) {
                        leave(&mut peers, id, events, &error)?;
                    },
                },
                Some(callback) = callback_rx.recv() => match callback {
                    Callback::Candidate(id,value) => if let Some(gathered) = adding.get_mut(&id) {
                        if gathered.len() < MAX_CANDIDATES { gathered.push(value); }
                    } else if peers.contains_key(&id) {
                        let _ = emit(events,Output::Signal(id,value));
                    },
                    Callback::State(id,PeerConnectionState::Connected) => if let Some(peer) = peers.get_mut(&id) {
                        if let Some(since) = peer.disconnected.take() {
                            tracing::info!(target: "flexspeak::stream", viewer = id.client, serial = id.serial, after_ms = since.elapsed().as_millis() as u64, "viewer reached again");
                        }
                        // Their first pictures, at the full rate even of a still screen.
                        pictures.wake(Instant::now());
                        emit(events,Output::Connected(id))?;
                    },
                    // Disconnected can recover by itself; the tick ends it after a grace.
                    Callback::State(id,PeerConnectionState::Disconnected) => if let Some(peer) = peers.get_mut(&id)
                        && peer.disconnected.is_none()
                    {
                        peer.disconnected = Some(Instant::now());
                        tracing::info!(target: "flexspeak::stream", viewer = id.client, serial = id.serial, "viewer out of reach");
                    },
                    Callback::State(id,PeerConnectionState::Failed | PeerConnectionState::Closed) if peers.contains_key(&id) => {
                        leave(&mut peers, id, events, &anyhow!("The connection ended"))?;
                    },
                    _ => {},
                },
                ticked = next_look(&mut video_tick, nearly) => {
                    // Nobody watches yet: an occasional frame keeps the checks and the
                    // first viewer's start, without capturing at full rate for no one.
                    if ticked && idle.load(Ordering::Relaxed) && last_video.elapsed() < IDLE_FRAME { continue; }
                    #[cfg(not(target_os = "ios"))]
                    if ticked && let Some(capture) = &mut capture { capture.capture_frame(); }
                    #[cfg(target_os = "windows")]
                    if let Some(running) = &mut fast {
                        match if ticked { running.poll() } else { running.look() } {
                            Ok(Some(new)) => {
                                picture = Some(VideoFrame::new(VideoRotation::VideoRotation0,Shared::new(new.buffer)));
                                taken = new.taken;
                                fresh = true;
                            },
                            Ok(None) => {},
                            // The screen or window itself is gone: nothing else can capture it.
                            Err(error) if running.closed() => return Err(error.context(gone(&options.source.kind))),
                            Err(error) => {
                                fast = None;
                                capture = Some(fall_back(&options.source.kind, &sink, events, error)?);
                            },
                        }
                    }
                    if let Some(buffer) = latest.lock().unwrap().take() {
                        picture = Some(VideoFrame::new(rotation(),Shared::new(Box::new(buffer))));
                        taken = Instant::now();
                        fresh = true;
                    }
                    #[cfg(target_os = "windows")]
                    let repeats = fast.is_some();
                    #[cfg(not(target_os = "windows"))]
                    let repeats = false;
                    let now = Instant::now();
                    // A viewer who gets it smaller has a copy made of it.
                    if (fresh || repeats) && pictures.due(fresh, now) && let Some(frame) = &mut picture
                        && room::for_picture(frame.buffer.0.width(), frame.buffer.0.height())
                    {
                        let since = if fresh { taken } else { now }.saturating_duration_since(start);
                        stamp = (stamp + 1).max(since.as_micros() as i64);
                        frame.timestamp_us = stamp;
                        for peer in peers.values() { peer.video.capture_frame(frame); }
                        if let Some(preview) = preview.as_mut() {
                            preview.behind |= fresh;
                            if preview.due() { preview.show(&frame.buffer); }
                        }
                        pictures.sent(fresh, now);
                        fresh = false; last_video = now; frames += 1;
                        if frames == 1 { emit(events,Output::Ready { fast_capture: repeats, hardware_av1 })?; }
                    }
                }
                _ = async { match &canvas { Some(canvas) => canvas.waiting().await, None => std::future::pending().await } } => {
                    for out in canvas.iter().flat_map(|canvas| canvas.take()) {
                        if let Some(channels) = peers.get(&out.key).and_then(|peer| peer.drawing.as_ref()) {
                            channels.send(&out.marks, &out.pointer);
                        }
                    }
                }
                _ = tick.tick() => {
                    if let Some(error) = failure.lock().unwrap().take() { return Err(error); }
                    let stalled_camera = camera && frames > 0 && last_video.elapsed() > Duration::from_secs(5);
                    ensure!(!stalled_camera, Plain("The camera stopped sending a picture. Check that it's connected."));
                    ensure!(frames > 0 || last_video.elapsed() < Duration::from_secs(60), no_picture(&options.source.kind));
                    let now = Instant::now();
                    sound.look(now, &mut said);
                    let watched = !peers.is_empty();
                    let mut blocks = Vec::new();
                    // Bounded by what the capture's buffer holds.
                    while let Some(capture) = &mut sound.capture {
                        match capture.next(watched) {
                            Ok(Some((frame,peak))) => {
                                blocks.extend(frame); level = level.max(peak); audio_frames += 1;
                                sound.heard(&mut said);
                            },
                            Ok(None) => break,
                            Err(error) => sound.lose(error, now, &mut said),
                        }
                    }
                    if watched {
                        let silent = if blocks.is_empty() { sound_clock.silence(now) } else { sound_clock.sound(now, blocks.len() as u32) };
                        for frame in std::iter::repeat_with(|| block(vec![0; BLOCK])).take(silent as usize).chain(blocks) {
                            // Without a queue it is taken at once, and refused only if it weren't a whole block.
                            audio.capture_frame(&frame).await?;
                        }
                    } else {
                        sound_clock = SoundClock::default();
                    }
                    let expired: Vec<_> = peers.iter().filter_map(|(id,p)| {
                        let unanswered = !p.answered && p.started.elapsed() > Duration::from_secs(45);
                        let lost = p.disconnected.is_some_and(|at| at.elapsed() > RECONNECT_GRACE);
                        (unanswered || lost).then_some(*id)
                    }).collect();
                    for id in expired { leave(&mut peers, id, events, &anyhow!("It did not answer or reconnect in time"))?; }
                    if last_stats.elapsed() >= Duration::from_secs(1) {
                        let _ = events.try_send(Output::Stats { video:frames,audio:audio_frames,level });
                        level = 0.0; last_stats = Instant::now();
                    }
                    if reading_viewers.is_none() && watched && last_viewer_stats.elapsed() >= VIEWER_STATS {
                        last_viewer_stats = Instant::now();
                        reading_viewers = Some(viewer_stats(peers.iter()));
                    }
                }
                read = async { match &mut reading_viewers { Some(reading) => reading.await, None => std::future::pending().await } } => {
                    reading_viewers = None;
                    let pixels = picture.as_ref().map_or(0, |picture| picture.buffer.0.width() * picture.buffer.0.height());
                    for (id, stats) in read {
                        if crate::diagnostics::debug_lines() { log_viewer(id, &stats); }
                        let Some(peer) = peers.get_mut(&id) else { continue; };
                        let (next, asked) = peer.read(&stats, quality, pixels, camera);
                        // A new whole picture starts out rough, so a still screen sharpens again.
                        if asked { pictures.wake(Instant::now()); }
                        let limits = peer.line.limits(quality);
                        if let Some(rate) = next.measure {
                            tracing::debug!(target: "flexspeak::stream", viewer = id.client, serial = id.serial, kbps = rate / 1000, "measuring a viewer's connection again");
                            if let Err(error) = measure(&peer.pc, limits, rate) { tracing::warn!("Could not measure the connection of viewer {id:?}: {error:#}"); }
                        }
                        if next.changed {
                            let kbps = |bits: f64| (bits / 1000.0).round();
                            let reading = peer.reading;
                            tracing::info!(
                                target: "flexspeak::stream",
                                viewer = id.client,
                                serial = id.serial,
                                max_fps = limits.fps,
                                shrink = limits.shrink,
                                floor_kbps = limits.floor.map(|floor| floor / 1000),
                                target_kbps = reading.map(|reading| kbps(reading.target)),
                                sent_kbps = reading.map(|reading| kbps(reading.sent)),
                                lost_percent = reading.map(|reading| (reading.lost * 100.0).round()),
                                rtt_ms = reading.map(|reading| reading.round_trip.as_millis() as u64),
                                "viewer's limits changed"
                            );
                            if let Err(error) = limit(&peer.pc, quality, limits) { tracing::warn!("Could not change the limits of viewer {id:?}: {error:#}"); }
                        }
                    }
                }
            }
        }
    }.await;
    active.store(false, Ordering::Release);
    audio_track.set_enabled(false);
    peers.clear();
    #[cfg(not(target_os = "ios"))]
    drop(capture);
    #[cfg(not(target_os = "ios"))]
    drop(camera_capture);
    drop(sound);
    result
}

#[cfg(test)]
mod tests;
