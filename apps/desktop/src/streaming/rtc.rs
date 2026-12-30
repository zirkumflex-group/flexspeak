//! Receives one watched stream: its WebRTC connection, with picture and sound put on a
//! [`Surface`].

use super::Stats;
use super::protocol::Input;
use super::surface::Surface;
use anyhow::Result;
use serde_json::Value;
use std::sync::Arc;
use tokio::sync::{mpsc, watch};

#[cfg_attr(
    not(any(target_os = "macos", target_os = "windows", target_os = "ios")),
    allow(dead_code)
)]
pub enum Output {
    Signal(Value),
    TransportConnected,
    Playing,
    /// What you may do on the picture has changed, or what stands on it in words.
    Drawing,
    /// Once a second; boxed, as it is far larger than the rest.
    Stats(Box<Stats>),
    Failed(String),
}

/// How a watch fails that is told as it is. Whatever else goes wrong is for the log.
pub const INTERRUPTED: &str = "The video connection was interrupted. Watch again to reconnect.";
pub const NO_PICTURE: &str = "No picture arrived within half a minute. Try again.";

pub struct Receiver {
    pub input: mpsc::Sender<Input>,
    pub output: mpsc::Receiver<Output>,
    cancel: watch::Sender<bool>,
}

impl Drop for Receiver {
    fn drop(&mut self) {
        let _ = self.cancel.send(true);
    }
}

#[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "ios")))]
pub fn start(_: String, _: Vec<Input>, _: u64, _: Arc<Surface>) -> Result<Receiver> {
    anyhow::bail!(
        "The experimental native video receiver is currently available on Mac and Windows."
    )
}

#[cfg(any(target_os = "macos", target_os = "windows", target_os = "ios"))]
pub fn start(
    offer: String,
    candidates: Vec<Input>,
    generation: u64,
    surface: Arc<Surface>,
) -> Result<Receiver> {
    start_with_servers(
        offer,
        candidates,
        generation,
        surface,
        vec![
            "stun:turn.teamspeak.com:3478".into(),
            "stun:turn2.teamspeak.com:3478".into(),
        ],
    )
}

#[cfg(any(target_os = "macos", target_os = "windows", target_os = "ios"))]
pub(super) fn start_with_servers(
    offer: String,
    candidates: Vec<Input>,
    generation: u64,
    surface: Arc<Surface>,
    servers: Vec<String>,
) -> Result<Receiver> {
    let (input, commands) = mpsc::channel(32);
    let (events, output) = mpsc::channel(64);
    let (cancel, cancelled) = watch::channel(false);
    std::thread::Builder::new()
        .name("stream-receiver".into())
        .spawn(move || {
            // libwebrtc keeps 100 ms of sound and one picture for this thread. On a busy
            // computer it came too late for them, and the stream stuttered though all of it had
            // arrived. Nothing is decoded here.
            crate::hub::prioritize_audio_thread();
            let result = (|| -> Result<()> {
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()?;
                runtime.block_on(native::receive(
                    (offer, candidates),
                    generation,
                    surface.clone(),
                    commands,
                    cancelled,
                    &events,
                    servers,
                ))
            })();
            surface.end(generation);
            if let Err(error) = result {
                let _ = events.try_send(Output::Failed(error.to_string()));
            }
        })?;
    Ok(Receiver {
        input,
        output,
        cancel,
    })
}

#[cfg(any(target_os = "macos", target_os = "windows", target_os = "ios"))]
mod native {
    use super::*;
    use crate::streaming::{
        MAX_CANDIDATES, PlaneData,
        draw::Channels,
        protocol, sdp,
        sync::{Together, Told},
    };
    use anyhow::{anyhow, bail, ensure};
    use futures::StreamExt;
    use libwebrtc::{
        MediaType,
        audio_stream::native::NativeAudioStream,
        ice_candidate::IceCandidate,
        media_stream_track::MediaStreamTrack,
        peer_connection::{AnswerOptions, IceGatheringState, PeerConnection, PeerConnectionState},
        peer_connection_factory::{
            ContinualGatheringPolicy, IceServer, PeerConnectionFactory, RtcConfiguration,
            native::PeerConnectionFactoryExt,
        },
        rtp_receiver::RtpReceiver,
        rtp_transceiver::{RtpTransceiverDirection, RtpTransceiverInit},
        session_description::{SdpType, SessionDescription},
        stats::{IceCandidatePairState, InboundRtpStats, RtcStats},
        video_frame::{BoxVideoBuffer, BoxVideoFrame},
        video_stream::native::NativeVideoStream,
    };
    use serde_json::json;
    use std::{
        sync::atomic::{AtomicBool, Ordering},
        time::{Duration, Instant},
    };
    use tokio::sync::Notify;

    /// How long the connection may stay `Disconnected` before the watch ends.
    const RECONNECT_GRACE: Duration = Duration::from_secs(10);
    /// How long nobody sees a picture before its frames stop being decoded: long enough that a
    /// look at another page or window comes back to a picture that never stopped.
    const REST_AFTER: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 10 });
    /// The least time between two sends of what you draw. A mouse says where it is up to a
    /// thousand times a second, which nobody could see.
    const DRAWING: Duration = Duration::from_millis(8);

    enum Callback {
        Candidate(Value),
        State(PeerConnectionState),
        Track(MediaStreamTrack, RtpReceiver),
    }

    fn send(output: &mpsc::Sender<Output>, event: Output) -> Result<()> {
        output
            .try_send(event)
            .map_err(|_| anyhow!("The video event queue is unavailable"))
    }

    /// The answer with the share's sound asked for in stereo, and to be sent again when it is
    /// lost where the publisher offers that. Text that doesn't read back leaves it as it was.
    fn with_full_sound(answer: SessionDescription, offer: &str) -> SessionDescription {
        let mut text = sdp::with_stereo(&answer.to_string(), true);
        if sdp::resends_sound(offer) {
            text = sdp::with_resends(&text);
        }
        SessionDescription::parse(&text, SdpType::Answer).unwrap_or(answer)
    }

    /// The way for drawings, if whoever shares offers one. The iPhone app doesn't draw.
    fn draws_on(
        pc: &PeerConnection,
        offer: &str,
        generation: u64,
        surface: &Arc<Surface>,
        told: &Arc<Notify>,
    ) -> Option<Channels> {
        if cfg!(target_os = "ios") || sdp::data::shown(offer).is_none() {
            return None;
        }
        let (heard, opened, told) = (surface.clone(), surface.clone(), told.clone());
        Channels::on(
            pc,
            move |packet| {
                let came = heard.sheet().heard(generation, packet);
                if came.drawn {
                    heard.wake();
                }
                if came.told {
                    told.notify_one();
                }
            },
            move || opened.sheet().ready(),
        )
        .inspect_err(|error| {
            tracing::warn!(target: "flexspeak::stream", "nothing can be drawn on this stream: {error:#}");
        })
        .ok()
    }

    async fn accept_offer(
        pc: &PeerConnection,
        sdp: &str,
        draws: bool,
        candidates: &mut Vec<Input>,
        gathering: &sdp::Gathering,
        output: &mpsc::Sender<Output>,
    ) -> Result<()> {
        protocol::offer(sdp)?;
        ensure!(
            sdp.lines().any(|line| line.starts_with("m=video ")),
            "The streamer did not offer video"
        );
        let offer = draws
            .then(|| SessionDescription::parse(&sdp::data::shown(sdp)?, SdpType::Offer).ok())
            .flatten()
            .map_or_else(|| SessionDescription::parse(sdp, SdpType::Offer), Ok)
            .map_err(|_| anyhow!("The video offer could not be parsed"))?;
        pc.set_remote_description(offer)
            .await
            .map_err(|_| anyhow!("The video offer could not be accepted"))?;
        for candidate in candidates.drain(..) {
            add_candidate(pc, candidate).await;
        }
        let answer = pc
            .create_answer(AnswerOptions::default())
            .await
            .map_err(|_| anyhow!("Could not create a video answer"))?;
        let answer = with_full_sound(answer, sdp);
        let wire = answer.to_string();
        // This binding cannot safely inspect an empty sender track; validate the generated SDP.
        ensure!(
            !wire
                .lines()
                .any(|line| matches!(line, "a=sendrecv" | "a=sendonly")),
            "A stream receiver must not send local media"
        );
        pc.set_local_description(answer)
            .await
            .map_err(|_| anyhow!("Could not apply the video answer"))?;
        // The way in travels with the answer rather than as commands that wait behind it.
        let (wire, later) = sdp::with_candidates(&wire, gathering.take().await);
        send(output, Output::Signal(protocol::answer(wire)))?;
        for candidate in later {
            // One there is no room for is left out: the answer has the likeliest.
            let _ = output.try_send(Output::Signal(candidate));
        }
        Ok(())
    }

    async fn add_candidate(pc: &PeerConnection, candidate: Input) {
        if let Input::Candidate { sdp, mid, mline } = candidate
            && let Ok(candidate) = IceCandidate::parse(&mid, mline, &sdp)
        {
            // Unusable candidates are normal; ICE only needs one working pair.
            let _ = pc.add_ice_candidate(candidate).await;
        }
    }

    pub(super) async fn receive(
        (offer, mut pending): (String, Vec<Input>),
        generation: u64,
        surface: Arc<Surface>,
        mut input: mpsc::Receiver<Input>,
        mut cancel: watch::Receiver<bool>,
        output: &mpsc::Sender<Output>,
        servers: Vec<String>,
    ) -> Result<()> {
        let factory = PeerConnectionFactory::default();
        factory.set_adm_recording_enabled(false);
        factory.set_adm_playout_enabled(false);
        let mut config = RtcConfiguration::default();
        config.continual_gathering_policy = ContinualGatheringPolicy::GatherOnce;
        config.ice_servers = if servers.is_empty() {
            vec![]
        } else {
            vec![IceServer {
                urls: servers,
                username: String::new(),
                password: String::new(),
            }]
        };
        let pc = factory
            .create_peer_connection(config)
            .map_err(|_| anyhow!("Could not initialize the native video receiver"))?;
        let (callbacks, mut callback_rx) = mpsc::channel(64);
        let overflow = Arc::new(AtomicBool::new(false));
        let gathering = sdp::Gathering::default();
        {
            let gathering = gathering.clone();
            pc.on_ice_gathering_state_change(Some(Box::new(move |state| {
                if state == IceGatheringState::Complete {
                    gathering.finish();
                }
            })));
        }
        {
            let tx = callbacks.clone();
            let full = overflow.clone();
            let gathering = gathering.clone();
            let adapters = crate::streaming::adapters::VirtualAdapters::current();
            pc.on_ice_candidate(Some(Box::new(move |candidate| {
                let sdp = candidate.candidate();
                // Nobody can reach a virtual machine's adapter (see `adapters`).
                if adapters.hosts(&sdp) {
                    tracing::debug!(target: "flexspeak::stream", "candidate on a virtual machine adapter left out");
                    return;
                }
                let value = json!({"cmd":"iceCandidate", "args":{"sdp":sdp, "mid":candidate.sdp_mid(), "mLine":candidate.sdp_mline_index()}});
                let Some(value) = gathering.hold(value) else { return; };
                if tx.try_send(Callback::Candidate(value)).is_err() { full.store(true, Ordering::Relaxed); }
            })));
        }
        {
            let tx = callbacks.clone();
            let full = overflow.clone();
            pc.on_connection_state_change(Some(Box::new(move |state| {
                if tx.try_send(Callback::State(state)).is_err() {
                    full.store(true, Ordering::Relaxed);
                }
            })));
        }
        {
            let tx = callbacks;
            let full = overflow.clone();
            pc.on_track(Some(Box::new(move |event| {
                if tx
                    .try_send(Callback::Track(event.track, event.receiver))
                    .is_err()
                {
                    full.store(true, Ordering::Relaxed);
                }
            })));
        }
        let mut video: Option<NativeVideoStream> = None;
        let mut pictures: Option<RtpReceiver> = None;
        let mut audio: Option<NativeAudioStream> = None;
        let mut drawing: Option<Channels> = None;
        let told_drawing = Arc::new(Notify::new());
        let result = async {
            for media in [MediaType::Video, MediaType::Audio] {
                pc.add_transceiver_for_media(media, RtpTransceiverInit { direction: RtpTransceiverDirection::RecvOnly, stream_ids: vec![], send_encodings: vec![] })
                    .map_err(|_| anyhow!("Could not create a receive-only media track"))?;
            }
            drawing = draws_on(&pc, &offer, generation, &surface, &told_drawing);
            let accept = tokio::time::timeout(Duration::from_secs(15), accept_offer(&pc, &offer, drawing.is_some(), &mut pending, &gathering, output));
            tokio::select! {
                _ = cancel.changed() => return Ok(()),
                result = accept => result.map_err(|_| anyhow!("Video negotiation timed out"))??,
            }
            let started = Instant::now();
            let mut first_frame = false;
            // When the connection dropped to `Disconnected`, which it can recover from.
            let mut disconnected: Option<Instant> = None;
            let mut candidate_count = 0;
            let mut stats_request = None;
            let mut health = crate::streaming::health::Tracker::default();
            let mut still = crate::streaming::health::Stillness::default();
            let mut heard = Heard::default();
            let mut seen = Waited::default();
            // The picture is kept with the sound, by telling libwebrtc this.
            let mut together = Together::default();
            let mut told = Told::default();
            // Since when nobody sees the picture, and whether decoding rests for that. The
            // sound plays on, and the connection stays as it is.
            let mut unseen: Option<Instant> = None;
            let mut resting = false;
            let mut stats_tick = tokio::time::interval(Duration::from_secs(1));
            stats_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            // Something you drew waits to go out, and when it next may.
            let mut drawn = false;
            let mut send_drawn = tokio::time::Instant::now();
            loop {
                if *cancel.borrow() { break; }
                ensure!(!overflow.load(Ordering::Relaxed), "Native video signaling overflowed its queue");
                tokio::select! {
                    _ = cancel.changed() => break,
                    message = input.recv() => match message {
                        Some(Input::Offer(sdp)) => {
                            let negotiation = tokio::time::timeout(Duration::from_secs(15), accept_offer(&pc, &sdp, drawing.is_some(), &mut pending, &gathering, output));
                            tokio::select! { _ = cancel.changed() => break, result = negotiation => result.map_err(|_| anyhow!("Video renegotiation timed out"))?? }
                        },
                        Some(candidate) => {
                            candidate_count += 1;
                            ensure!(candidate_count <= MAX_CANDIDATES, "Too many video connection candidates");
                            add_candidate(&pc, candidate).await;
                        },
                        None => break,
                    },
                    event = callback_rx.recv() => match event {
                        Some(Callback::Candidate(value)) => send(output, Output::Signal(value))?,
                        Some(Callback::State(PeerConnectionState::Connected)) => {
                            // A recovered connection keeps playing; only the first one is news.
                            if !first_frame && disconnected.is_none() { send(output, Output::TransportConnected)?; }
                            disconnected = None;
                        },
                        Some(Callback::State(PeerConnectionState::Disconnected)) => { disconnected.get_or_insert_with(Instant::now); },
                        Some(Callback::State(PeerConnectionState::Failed | PeerConnectionState::Closed)) => bail!(INTERRUPTED),
                        Some(Callback::Track(MediaStreamTrack::Video(track), receiver)) => {
                            if let Some(stream) = &mut video { stream.close(); }
                            video = Some(NativeVideoStream::new(track));
                            pictures = Some(receiver);
                            told = Default::default();
                        },
                        Some(Callback::Track(MediaStreamTrack::Audio(track), _)) => {
                            if let Some(stream) = &mut audio { stream.close(); }
                            audio = Some(NativeAudioStream::new(track,48000,2));
                        },
                        Some(Callback::State(_)) => {},
                        None => break,
                    },
                    frame = async { match &mut video { Some(stream) => stream.next().await, None => std::future::pending().await } } => {
                        let Some(frame) = frame else { bail!("The video track ended"); };
                        // Every decoded frame, at its decoded size: the picture keeps the source's
                        // resolution and frame rate. Rune shows the newest one each time it draws.
                        present_frame(frame, generation, &surface)?;
                        still.frame(Instant::now());
                        if !first_frame { first_frame = true; send(output, Output::Playing)?; }
                    },
                    frame = async { match &mut audio { Some(stream) => stream.next().await, None => std::future::pending().await } } => {
                        let Some(frame) = frame else { audio = None; continue; };
                        ensure!(frame.sample_rate == 48000 && frame.num_channels == 2,"Unexpected stream audio format");
                        if surface.publish_audio(generation, &frame.data) {
                            // The first sound is worth a look at once, or its first second is late.
                            if together.heard(Instant::now()) { stats_tick.reset_immediately(); }
                        }
                    },
                    _ = surface.sheet().waiting(), if drawing.is_some() && !drawn => drawn = true,
                    _ = tokio::time::sleep_until(send_drawn), if drawn => {
                        drawn = false;
                        // Before that it waits, and `ready` says when it's time.
                        if let Some(channels) = &drawing && channels.are_open() {
                            let out = surface.sheet().take(generation);
                            channels.send(&out.marks, &out.pointer);
                            send_drawn = tokio::time::Instant::now() + DRAWING;
                        }
                    },
                    _ = told_drawing.notified() => { let _ = output.try_send(Output::Drawing); },
                    _ = surface.seen() => {
                        unseen = None;
                        if resting {
                            resting = false;
                            tracing::debug!(target: "flexspeak::stream", generation, "seen again, decoding goes on");
                            // Asks the publisher for a keyframe; the last picture stays until then.
                            factory.set_video_decoding(true);
                            health = Default::default();
                        }
                    },
                    _ = stats_tick.tick() => {
                        if surface.shown() {
                            unseen = None;
                        } else if unseen.get_or_insert_with(Instant::now).elapsed() >= REST_AFTER && first_frame && !resting {
                            resting = true;
                            tracing::debug!(target: "flexspeak::stream", generation, "nobody sees it, decoding rests");
                            factory.set_video_decoding(false);
                            still.rest();
                        }
                        ensure!(first_frame || started.elapsed() < Duration::from_secs(30), NO_PICTURE);
                        ensure!(disconnected.is_none_or(|at| at.elapsed() < RECONNECT_GRACE), INTERRUPTED);
                        if stats_request.is_none() {
                            stats_request = Some(Box::pin(tokio::time::timeout(Duration::from_secs(2), pc.get_stats())));
                        }
                    },
                    result = async { match &mut stats_request { Some(request) => request.await, None => std::future::pending().await } } => {
                        stats_request = None;
                        if let Ok(Ok(stats)) = result {
                            let (mut summary, mut counters) = summarize_stats(&stats);
                            summary.resting = resting;
                            if resting {
                                // What isn't decoded on purpose is no trouble; what goes missing is.
                                counters.frames_decoded = counters.frames_received;
                                counters.frames_dropped = 0;
                            }
                            // Judged only once the picture plays: before that the phase says it.
                            if first_frame {
                                summary.media = health.update(Instant::now(), counters, disconnected.is_some());
                            }
                            summary.receive.freeze_seconds = still.seconds(Instant::now());
                            summary.audio = summary.sound.packets > heard.packets;
                            summary.sound.buffer_ms = heard.buffer_ms(&stats, summary.sound.packets);
                            summary.receive.buffer_ms = seen.lately_ms(&stats, "video").0;
                            let to_ear = surface.to_ear_ms();
                            summary.sound.behind_ms = summary.sound.behind_ms
                                .filter(|_| told.hold.is_some())
                                .map(|ms| together.behind(ms, to_ear));
                            // Nothing is shown while decoding rests, so nothing waits either.
                            if first_frame && !resting {
                                let next = together.next(Instant::now(), summary.sound.buffer_ms - heard.for_picture_ms, to_ear);
                                if next.way != told.way { factory.set_playout_delay(next.way); }
                                if next.hold != told.hold && let Some(pictures) = &pictures {
                                    pictures.set_minimum_delay(next.hold);
                                }
                                told = next;
                            }
                            summary.sound.hold_ms = told.hold.unwrap_or_default().as_millis() as f64;
                            let playout = surface.playout();
                            summary.sound.holes = playout.holes;
                            summary.sound.skips = playout.skips;
                            summary.sound.queue_ms = playout.queue_ms;
                            summary.shown_frames = surface.presented();
                            let _ = output.try_send(Output::Stats(Box::new(summary)));
                        }
                    }
                }
            }
            Ok(())
        }.await;
        if let Some(mut stream) = video {
            stream.close();
        }
        if let Some(mut stream) = audio {
            stream.close();
        }
        drop(drawing);
        pc.on_track(None);
        pc.on_ice_candidate(None);
        pc.on_connection_state_change(None);
        pc.close();
        drop(pc);
        drop(factory);
        result
    }

    fn present_frame(frame: BoxVideoFrame, generation: u64, surface: &Surface) -> Result<()> {
        let width = frame.buffer.width();
        let height = frame.buffer.height();
        ensure!(
            width >= 2 && height >= 2 && width <= 7680 && height <= 4320,
            "Unsupported video frame dimensions"
        );
        let rotation = (frame.rotation as i32 as f32).to_radians();
        // The decoded size, every frame: the GPU scales and converts it where it is drawn.
        surface.publish_planes(
            generation,
            (width, height),
            Arc::new(Decoded::new(frame.buffer)),
            rotation,
        );
        Ok(())
    }

    /// A decoded picture, held as the decoder made it until a newer one replaces it and the
    /// painter is done uploading it. Always I420: other formats are converted once here.
    struct Decoded(BoxVideoBuffer);

    impl Decoded {
        fn new(buffer: BoxVideoBuffer) -> Self {
            if buffer.as_i420().is_some() {
                Self(buffer)
            } else {
                Self(Box::new(buffer.to_i420()))
            }
        }
    }

    impl crate::streaming::Planes for Decoded {
        fn planes(&self) -> PlaneData<'_> {
            let buffer = self.0.as_i420().expect("Decoded holds an I420 buffer");
            let (y, u, v) = buffer.data();
            let (sy, su, sv) = buffer.strides();
            PlaneData::I420([(y, sy as usize), (u, su as usize), (v, sv as usize)])
        }
    }

    #[test]
    fn gpu_i601_math_matches_libyuv() {
        use libwebrtc::video_frame::{I420Buffer, VideoFormatType, native::VideoFrameBufferExt};
        let mut maximum = 0u8;
        for (w, h) in [(2, 2), (7, 5), (64, 32)] {
            for seed in [0usize, 17, 93, 255] {
                let mut source = I420Buffer::new(w, h);
                let (y, u, v) = source.data_mut();
                for (n, plane) in [y, u, v].into_iter().enumerate() {
                    for (i, p) in plane.iter_mut().enumerate() {
                        *p = (i * 73 + seed + n * 41) as u8;
                    }
                }
                let mut expected = vec![0; (w * h * 4) as usize];
                source.to_argb(
                    VideoFormatType::ABGR,
                    &mut expected,
                    w * 4,
                    w as i32,
                    h as i32,
                );
                let (y, u, v) = source.data();
                let (sy, su, sv) = source.strides();
                for row in 0..h as usize {
                    for x in 0..w as usize {
                        let actual = crate::streaming::surface::i601_pixel(
                            y[row * sy as usize + x],
                            u[(row / 2) * su as usize + x / 2],
                            v[(row / 2) * sv as usize + x / 2],
                        );
                        for c in 0..4 {
                            maximum = maximum
                                .max(actual[c].abs_diff(expected[(row * w as usize + x) * 4 + c]));
                        }
                    }
                }
            }
        }
        assert!(maximum <= 1, "maximum channel difference {maximum}");
    }

    /// The entry for the `kind` of media this connection receives, "audio" or "video".
    fn inbound<'a>(stats: &'a [RtcStats], kind: &str) -> Option<&'a InboundRtpStats> {
        stats.iter().find_map(|stat| match stat {
            RtcStats::InboundRtp(stat) if stat.stream.kind == kind => Some(stat),
            _ => None,
        })
    }

    /// What waited in one of the receiver's buffers, up to the last report.
    #[derive(Default)]
    struct Waited {
        /// Seconds every picture or sample waited, added up, and how many did.
        waited: f64,
        count: u64,
    }

    impl Waited {
        /// How long the `kind` of media waited since the last report, on average, and how much of
        /// it there was.
        fn lately_ms(&mut self, stats: &[RtcStats], kind: &str) -> (f64, u64) {
            let Some(media) = inbound(stats, kind) else {
                return (0.0, 0);
            };
            let waited = media.inbound.jitter_buffer_delay;
            let count = media.inbound.jitter_buffer_emitted_count;
            let since = (waited - self.waited, count.saturating_sub(self.count));
            *self = Self { waited, count };
            (since.0 * 1000.0 / since.1.max(1) as f64, since.1)
        }
    }

    /// The sound's running totals at the last report.
    #[derive(Default)]
    struct Heard {
        packets: u64,
        samples: Waited,
        /// The same for how long they were to wait, and were to if only the line counted.
        target: f64,
        least: f64,
        /// How long sound lately waited in that buffer only so that the picture can keep up.
        for_picture_ms: f64,
    }

    impl Heard {
        /// How long sound waited in the receiver's buffer since the last report, on average.
        fn buffer_ms(&mut self, stats: &[RtcStats], packets: u64) -> f64 {
            self.packets = packets;
            let Some(audio) = inbound(stats, "audio") else {
                return 0.0;
            };
            let (waited, samples) = self.samples.lately_ms(stats, "audio");
            let target = audio.inbound.jitter_buffer_target_delay;
            let least = audio.inbound.jitter_buffer_minimum_delay;
            let more = (target - self.target) - (least - self.least);
            (self.target, self.least) = (target, least);
            self.for_picture_ms = more.max(0.0) * 1000.0 / samples.max(1) as f64;
            if samples == 0 { 0.0 } else { waited }
        }
    }

    /// What the view shows, and the counters [`health::Tracker`] reads.
    ///
    /// [`health::Tracker`]: crate::streaming::health::Tracker
    fn summarize_stats(stats: &[RtcStats]) -> (Stats, crate::streaming::health::Counters) {
        let mut summary = Stats::default();
        let mut counters = crate::streaming::health::Counters::default();
        if let Some(audio) = inbound(stats, "audio") {
            let made_up = audio.inbound.concealed_samples;
            summary.sound = crate::streaming::Sound {
                packets: audio.received.packets_received,
                lost: audio.received.packets_lost,
                // Counted at 48 kHz, as Opus is decoded.
                concealed_ms: made_up.saturating_sub(audio.inbound.silent_concealed_samples) as f64
                    / 48.0,
                ..Default::default()
            };
        }
        // When what plays now was recorded, by the publisher's clock. Both are worked out for
        // the same moment, and are 0 until the publisher has said how its two clocks relate.
        let playing = |kind| {
            inbound(stats, kind)
                .map(|stat| stat.inbound.estimated_playout_timestamp)
                .filter(|at| *at > 0.0)
        };
        if let (Some(sound), Some(picture)) = (playing("audio"), playing("video")) {
            summary.sound.behind_ms = Some(picture - sound);
        }
        if let Some(inbound) = inbound(stats, "video") {
            counters.video_packets = inbound.received.packets_received;
            counters.packets_lost = inbound.received.packets_lost;
            counters.frames_received = inbound.inbound.frames_received;
            counters.frames_decoded = u64::from(inbound.inbound.frames_decoded);
            counters.frames_dropped = u64::from(inbound.inbound.frames_dropped);
            counters.freezes = inbound.inbound.freeze_count;
            counters.nacks = inbound.inbound.nack_count;
            counters.keyframe_requests = inbound.inbound.pli_count + inbound.inbound.fir_count;
            counters.decode_seconds = inbound.inbound.total_decode_time;
            summary.receive = crate::streaming::Receive {
                lost: inbound.received.packets_lost,
                nacks: inbound.inbound.nack_count,
                retransmitted: inbound.inbound.retransmitted_packets_received,
                keyframe_requests: counters.keyframe_requests,
                keyframes: inbound.inbound.key_frames_decoded,
                frames_dropped: inbound.inbound.frames_dropped,
                freezes: inbound.inbound.freeze_count,
                // The binding looks for this one under a name libwebrtc doesn't use, so it is
                // measured here instead.
                freeze_seconds: 0.0,
                buffer_ms: 0.0,
                jitter_ms: inbound.received.jitter * 1000.0,
                rtt_ms: 0.0,
            };
            summary.packets = inbound.received.packets_received;
            summary.bytes = inbound.inbound.bytes_received;
            summary.decoded_frames = inbound.inbound.frames_decoded as u64;
            summary.fps = inbound.inbound.frames_per_second;
            summary.width = inbound.inbound.frame_width;
            summary.height = inbound.inbound.frame_height;
            summary.decoder = inbound
                .inbound
                .decoder_implementation
                .chars()
                .take(128)
                .collect();
            if let Some(codec) = stats.iter().find_map(|stat| match stat {
                RtcStats::Codec(codec) if codec.rtc.id == inbound.stream.codec_id => Some(codec),
                _ => None,
            }) {
                summary.codec = codec.codec.mime_type.clone();
                summary.codec_parameters = codec.codec.sdp_fmtp_line.chars().take(256).collect();
            }
        }
        let pair = stats.iter().find_map(|stat| match stat {
            RtcStats::CandidatePair(pair)
                if pair.candidate_pair.nominated
                    && pair.candidate_pair.state == Some(IceCandidatePairState::Succeeded) =>
            {
                Some(&pair.candidate_pair)
            }
            _ => None,
        });
        if let Some(pair) = pair {
            // Media, control reports and the keepalive checks both ways all count as signs of life.
            counters.link_packets = pair
                .packets_received
                .saturating_add(pair.responses_received)
                .saturating_add(pair.requests_received);
            summary.receive.rtt_ms = pair.current_round_trip_time * 1000.0;
            let local = stats.iter().find_map(|stat| match stat {
                RtcStats::LocalCandidate(c) if c.rtc.id == pair.local_candidate_id => {
                    Some(&c.local_candidate)
                }
                _ => None,
            });
            let remote = stats.iter().find_map(|stat| match stat {
                RtcStats::RemoteCandidate(c) if c.rtc.id == pair.remote_candidate_id => {
                    Some(&c.remote_candidate)
                }
                _ => None,
            });
            if let (Some(local), Some(remote)) = (local, remote) {
                let label = |kind: Option<libwebrtc::stats::IceCandidateType>| {
                    kind.map_or_else(|| "Unknown".into(), |kind| format!("{kind:?}"))
                };
                summary.ice_path = format!(
                    "{} ↔ {} · {}",
                    label(local.candidate_type),
                    label(remote.candidate_type),
                    local.protocol.to_uppercase()
                );
            }
        }
        (summary, counters)
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use libwebrtc::{
            peer_connection::OfferOptions,
            video_frame::{I420Buffer, VideoFrame, VideoRotation},
            video_source::{VideoResolution, native::NativeVideoSource},
        };

        struct ClosePeer(PeerConnection);
        impl Drop for ClosePeer {
            fn drop(&mut self) {
                self.0.close();
            }
        }

        #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
        #[ignore = "Native codec/UDP integration; synthetic frames only, no capture devices or external STUN"]
        async fn native_receiver_decodes_synthetic_video_and_stops() -> Result<()> {
            let factory = PeerConnectionFactory::default();
            factory.set_adm_recording_enabled(false);
            factory.set_adm_playout_enabled(false);
            let pc = factory.create_peer_connection(RtcConfiguration::default())?;
            let _close = ClosePeer(pc.clone());
            let source = NativeVideoSource::new(
                VideoResolution {
                    width: 320,
                    height: 180,
                },
                true,
            );
            let track = factory.create_video_track("synthetic-video", source.clone());
            pc.add_transceiver(
                MediaStreamTrack::Video(track),
                RtpTransceiverInit {
                    direction: RtpTransceiverDirection::SendOnly,
                    stream_ids: vec!["synthetic".into()],
                    send_encodings: vec![],
                },
            )?;
            let (candidates, mut candidate_rx) = mpsc::channel(32);
            pc.on_ice_candidate(Some(Box::new(move |candidate| {
                let _ = candidates.try_send(Input::Candidate {
                    sdp: candidate.candidate(),
                    mid: candidate.sdp_mid(),
                    mline: candidate.sdp_mline_index(),
                });
            })));
            let offer = pc.create_offer(OfferOptions::default()).await?;
            let sdp = offer.to_string();
            pc.set_local_description(offer).await?;
            let surface = Arc::new(Surface::default());
            let generation = surface.begin();
            let mut receiver =
                super::super::start_with_servers(sdp, vec![], generation, surface.clone(), vec![])?;
            let start = Instant::now();
            let mut tick = tokio::time::interval(Duration::from_millis(67));
            let mut answered = false;
            let mut pending = Vec::new();
            let mut colors = std::collections::HashSet::new();
            let mut delivered = 0;
            let mut decoded = 0;
            let mut final_stats = Stats::default();
            tokio::time::timeout(Duration::from_secs(20), async {
                loop {
                    tokio::select! {
                        candidate = candidate_rx.recv() => if let Some(candidate) = candidate { receiver.input.send(candidate).await?; },
                        event = receiver.output.recv() => match event {
                            Some(Output::Signal(value)) if value["cmd"] == "answer" => {
                                let sdp = value["args"]["answer"].as_str().unwrap();
                                ensure!(sdp.contains("a=recvonly"), "Receiver did not negotiate receive-only video");
                                pc.set_remote_description(SessionDescription::parse(sdp, SdpType::Answer)?).await?;
                                answered = true;
                                for candidate in pending.drain(..) { add_candidate(&pc, candidate).await; }
                            },
                            Some(Output::Signal(value)) => {
                                if let Some(candidate) = protocol::incoming_signal(&value.to_string())? {
                                    if answered { add_candidate(&pc, candidate).await; } else { pending.push(candidate); }
                                }
                            },
                            Some(Output::Stats(stats)) => { decoded = stats.decoded_frames; final_stats = *stats; },
                            Some(Output::Failed(error)) => bail!("{error}"),
                            Some(_) => {},
                            None => bail!("Receiver exited before video was validated"),
                        },
                        _ = tick.tick() => {
                            let mut buffer = I420Buffer::new(320, 180);
                            let (y, u, v) = buffer.data_mut();
                            y.fill(50 + (start.elapsed().as_millis() / 100 % 120) as u8);
                            u.fill(90); v.fill(240);
                            let mut frame = VideoFrame::new(VideoRotation::VideoRotation0, buffer);
                            frame.timestamp_us = start.elapsed().as_micros() as i64;
                            source.capture_frame(&frame);
                            if let Some(crate::streaming::Image { width, height, pixels }) = surface.take() {
                                ensure!((width, height) == (320, 180), "Unexpected decoded dimensions");
                                let offset = ((height / 2 * width + width / 2) * 4) as usize;
                                let data: &[u8] = pixels.as_ref();
                                if data[offset] > data[offset + 2].saturating_add(40) {
                                    ensure!(data[offset + 3] == 255, "Incorrect RGBA alpha/channel order");
                                    colors.insert(data[offset]); delivered += 1;
                                }
                            }
                        }
                    }
                    if delivered >= 5 && decoded >= 5 && colors.len() >= 2 { break; }
                }
                Ok::<_, anyhow::Error>(())
            }).await.map_err(|_| anyhow!("Synthetic native receiver timed out"))??;
            println!(
                "Native video proof: {} · {}x{} · {} RTP packets · {} decoded frames · {} RGBA frames · {} distinct red levels · ICE {}",
                final_stats.codec,
                final_stats.width,
                final_stats.height,
                final_stats.packets,
                decoded,
                delivered,
                colors.len(),
                final_stats.ice_path
            );
            println!("Receive: {:?}", final_stats.receive);
            // Out of sight, decoding rests after a moment; seen again, the picture goes on.
            let shown = |value: u8| {
                let mut buffer = I420Buffer::new(320, 180);
                let (y, u, v) = buffer.data_mut();
                y.fill(value);
                u.fill(90);
                v.fill(240);
                let mut frame = VideoFrame::new(VideoRotation::VideoRotation0, buffer);
                frame.timestamp_us = start.elapsed().as_micros() as i64;
                source.capture_frame(&frame);
            };
            surface.set_shown(false);
            let (mut rested, mut again) = (None::<Instant>, None::<Instant>);
            tokio::time::timeout(Duration::from_secs(20), async {
                for n in 0u64.. {
                    tick.tick().await;
                    shown(60 + (n % 100) as u8);
                    while let Ok(event) = receiver.output.try_recv() {
                        if let Output::Stats(stats) = event
                            && stats.resting
                        {
                            ensure!(stats.media == crate::streaming::health::Media::Good);
                            rested.get_or_insert_with(Instant::now);
                        }
                    }
                    let picture = surface.take().is_some();
                    match (rested, again) {
                        // The frame on its way when it began may still come.
                        (Some(at), None) if at.elapsed() > Duration::from_secs(2) => {
                            surface.set_shown(true);
                            again = Some(Instant::now());
                        }
                        (Some(at), None) if at.elapsed() > Duration::from_millis(500) => {
                            ensure!(!picture, "Decoded while nobody sees it");
                        }
                        (_, Some(at)) if picture => {
                            println!("Picture again after {:?}", at.elapsed());
                            break;
                        }
                        _ => {}
                    }
                }
                Ok(())
            })
            .await
            .map_err(|_| anyhow!("The picture didn't come back"))??;
            // A clean local link: nothing lost, and the first keyframe was decoded.
            assert_eq!(final_stats.receive.lost, 0);
            assert!(final_stats.receive.keyframes >= 1);
            assert!(final_stats.receive.rtt_ms >= 0.0);
            receiver.cancel.send(true)?;
            tokio::time::timeout(Duration::from_secs(5), async {
                while receiver.output.recv().await.is_some() {}
            })
            .await?;
            assert!(surface.take().is_none());
            pc.close();
            Ok(())
        }
    }
}
