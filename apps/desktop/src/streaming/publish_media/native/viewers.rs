//! One viewer's connection: made, measured, held to what their line carries, and ended.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use anyhow::{anyhow, ensure};
use futures::FutureExt;
use futures::future::LocalBoxFuture;
use futures::stream::FuturesUnordered;
use libwebrtc::MediaType;
use libwebrtc::audio_track::RtcAudioTrack;
use libwebrtc::ice_candidate::IceCandidate;
use libwebrtc::media_stream_track::MediaStreamTrack;
use libwebrtc::peer_connection::{
    BitrateSettings, IceGatheringState, OfferOptions, PeerConnection, PeerConnectionState,
};
use libwebrtc::peer_connection_factory::native::PeerConnectionFactoryExt;
use libwebrtc::peer_connection_factory::{
    ContinualGatheringPolicy, IceServer, PeerConnectionFactory, RtcConfiguration,
};
use libwebrtc::rtp_parameters::{DegradationPreference, RtpCodecCapability};
use libwebrtc::rtp_transceiver::{RtpTransceiverDirection, RtpTransceiverInit};
use libwebrtc::session_description::{SdpType, SessionDescription};
use libwebrtc::video_source::native::NativeVideoSource;

use super::super::super::draw::{Canvas, Channels};
use super::super::super::pace::{Limits, Line, Next, Reading};
use super::super::super::publish_media::*;
use super::super::super::publishing::{Quality, Struggle};
use super::super::super::{MAX_CANDIDATES, sdp};

pub(super) enum Callback {
    Candidate(PeerKey, Value),
    State(PeerKey, PeerConnectionState),
}

pub(super) struct Peer {
    pub(super) pc: PeerConnection,
    /// The share's pictures on their way to this viewer. Each has a source of their own:
    /// WebRTC holds a shared one back to the slowest viewer's frame rate.
    pub(super) video: NativeVideoSource,
    /// How their connection does, and the last reading of it.
    pub(super) line: Line,
    read: Option<Totals>,
    pub(super) reading: Option<Reading>,
    pub(super) answered: bool,
    /// Its answer is being applied; candidates wait for it.
    pub(super) answering: bool,
    pub(super) candidates: Vec<protocol::Input>,
    pub(super) started: Instant,
    candidate_count: usize,
    /// When the connection last dropped to `Disconnected`, which it can recover from.
    pub(super) disconnected: Option<Instant>,
    /// The way for what they draw, where that is offered.
    pub(super) drawing: Option<Channels>,
    /// What the offer calls the section that way has, which it keeps to itself.
    data: Option<String>,
}

impl Peer {
    /// Follows a viewer's connection. What that calls for, and whether the viewer asked for
    /// a whole picture since the last time.
    pub(super) fn read(
        &mut self,
        stats: &[libwebrtc::stats::RtcStats],
        quality: Quality,
        pixels: u32,
        camera: bool,
    ) -> (Next, bool) {
        use libwebrtc::stats::RtcStats;
        let Some(out) = stats.iter().find_map(|stat| match stat {
            RtcStats::OutboundRtp(stat) if stat.stream.kind == "video" => Some(stat),
            _ => None,
        }) else {
            return (Next::default(), false);
        };
        let now = Totals {
            at: Instant::now(),
            bytes: out.sent.bytes_sent,
            asked: out.outbound.pli_count + out.outbound.fir_count,
        };
        let Some(before) = self.read.replace(now) else {
            return (Next::default(), false);
        };
        let remote = stats.iter().find_map(|stat| match stat {
            RtcStats::RemoteInboundRtp(stat) if stat.remote_inbound.local_id == out.rtc.id => {
                Some(&stat.remote_inbound)
            }
            _ => None,
        });
        let vp8 = stats.iter().any(|stat| {
            matches!(stat, RtcStats::Codec(codec) if codec.rtc.id == out.stream.codec_id
                && codec.codec.mime_type.eq_ignore_ascii_case("video/VP8"))
        });
        let time = now.at.saturating_duration_since(before.at).as_secs_f64();
        let reading = Reading {
            target: out.outbound.target_bitrate,
            sent: now.bytes.saturating_sub(before.bytes) as f64 * 8.0 / time.max(0.1),
            lost: remote.map_or(0.0, |remote| remote.fraction_lost),
            round_trip: remote
                .and_then(|remote| Duration::try_from_secs_f64(remote.round_trip_time).ok())
                .unwrap_or_default(),
        };
        self.reading = Some(reading);
        // WebRTC shrinks a camera's VP8 picture by itself, and nothing else.
        let next = self.line.read(reading, quality, pixels, !(camera && vp8));
        (next, now.asked != before.asked)
    }
}

impl Drop for Peer {
    fn drop(&mut self) {
        self.pc.close();
    }
}

/// How long one signaling step of a viewer may take.
const NEGOTIATION_TIMEOUT: Duration = Duration::from_secs(10);

/// How long a viewer's connection may stay `Disconnected` before it counts as gone.
pub(super) const RECONNECT_GRACE: Duration = Duration::from_secs(10);

/// The sections of an offer everybody knows: picture and sound.
const SECTIONS: i32 = 2;

/// How often a share nobody watches yet captures, to keep its checks alive.
pub(super) const IDLE_FRAME: Duration = Duration::from_secs(1);

/// How often each viewer's connection is read, for what it gets and for the log.
pub(super) const VIEWER_STATS: Duration = Duration::from_secs(2);

/// Below this sound bitrate one channel sounds better than two.
const STEREO_KBPS: u32 = 48;

/// Each viewer's connection, read together. A viewer whose stats don't come in time is
/// left out of that round.
pub(super) type ViewerStats =
    LocalBoxFuture<'static, Vec<(PeerKey, Vec<libwebrtc::stats::RtcStats>)>>;

pub(super) fn viewer_stats<'a>(
    peers: impl Iterator<Item = (&'a PeerKey, &'a Peer)>,
) -> ViewerStats {
    let asks: Vec<_> = peers
        .filter(|(_, peer)| peer.answered)
        .map(|(id, peer)| {
            let (id, pc) = (*id, peer.pc.clone());
            async move {
                let stats = tokio::time::timeout(Duration::from_secs(2), pc.get_stats()).await;
                (id, stats.ok().and_then(Result::ok).unwrap_or_default())
            }
        })
        .collect();
    futures::future::join_all(asks).boxed_local()
}

/// How a viewer's video goes out, with debug logging on: what the encoder aims for and what
/// the connection is thought to carry, what the viewer asked for again and lost, and how long
/// ago they last said so. Totals since they joined, except the target, that estimate, the
/// frame rate, the round trip and the age of their report.
pub(super) fn log_viewer(id: PeerKey, stats: &[libwebrtc::stats::RtcStats]) {
    use libwebrtc::stats::RtcStats;
    let Some(out) = stats.iter().find_map(|stat| match stat {
        RtcStats::OutboundRtp(stat) if stat.stream.kind == "video" => Some(stat),
        _ => None,
    }) else {
        return;
    };
    let remote = stats.iter().find_map(|stat| match stat {
        RtcStats::RemoteInboundRtp(stat) if stat.remote_inbound.local_id == out.rtc.id => {
            Some(stat)
        }
        _ => None,
    });
    let carries = stats.iter().find_map(|stat| match stat {
        RtcStats::CandidatePair(pair) if pair.candidate_pair.nominated => {
            Some(pair.candidate_pair.available_outgoing_bitrate)
        }
        _ => None,
    });
    tracing::debug!(
        target: "flexspeak::stream",
        viewer = id.client,
        serial = id.serial,
        carries_kbps = carries.map(|bits| (bits / 1000.0).round()),
        target_kbps = (out.outbound.target_bitrate / 1000.0).round(),
        bytes = out.sent.bytes_sent,
        fps = out.outbound.frames_per_second,
        width = out.outbound.frame_width,
        height = out.outbound.frame_height,
        frames_encoded = out.outbound.frames_encoded,
        frames_sent = out.outbound.frames_sent,
        keyframes = out.outbound.key_frames_encoded,
        huge_frames = out.outbound.huge_frames_sent,
        nacks = out.outbound.nack_count,
        keyframe_requests = out.outbound.pli_count + out.outbound.fir_count,
        retransmitted = out.outbound.retransmitted_packets_sent,
        lost = remote.map(|remote| remote.received.packets_lost),
        rtt_ms = remote.map(|remote| (remote.remote_inbound.round_trip_time * 1000.0).round()),
        report_age_ms = remote.map(|remote| (out.rtc.timestamp - remote.rtc.timestamp) / 1000),
        encoder = out.outbound.encoder_implementation.as_str(),
        "viewer stats"
    );
}

/// What a viewer's video came to since they joined.
#[derive(Clone, Copy)]
struct Totals {
    at: Instant,
    bytes: u64,
    /// How often they asked for a whole picture.
    asked: u32,
}

/// A finished signaling step of one viewer.
pub(super) enum Step {
    Offered(Box<Peer>, String),
    Answered,
    Candidates,
}

pub(super) type Negotiation = LocalBoxFuture<'static, (PeerKey, Result<Step>)>;

/// Runs a viewer's signaling step beside the media, bounded by `NEGOTIATION_TIMEOUT`.
pub(super) fn step(id: PeerKey, work: impl Future<Output = Result<Step>> + 'static) -> Negotiation {
    async move {
        let result = tokio::time::timeout(NEGOTIATION_TIMEOUT, work)
            .await
            .unwrap_or_else(|_| Err(anyhow!("Viewer negotiation timed out")));
        (id, result)
    }
    .boxed_local()
}

pub(super) async fn add_candidates(
    pc: PeerConnection,
    inputs: Vec<protocol::Input>,
) -> Result<Step> {
    for input in inputs {
        add_candidate(&pc, input).await;
    }
    Ok(Step::Candidates)
}

/// One viewer's answer or candidate. An error ends only that viewer.
pub(super) fn signal(
    peer: &mut Peer,
    id: PeerKey,
    signal: protocol::Input,
    quality: Quality,
    negotiating: &mut FuturesUnordered<Negotiation>,
) -> Result<()> {
    match signal {
        protocol::Input::Answer(sdp) if !peer.answered && !peer.answering => {
            // Sound goes out in stereo whether the viewer's app asks for that or not: one
            // that plays a single channel folds the two, and keeps the bass WebRTC cuts
            // from a single one.
            let sdp = match &peer.data {
                Some(mid) => sdp::data::refused(&sdp, mid),
                None => sdp,
            };
            let sound = sdp::with_stereo(&sdp, quality.audio_kbps >= STEREO_KBPS);
            let answer = SessionDescription::parse(&sound, SdpType::Answer)
                .or_else(|_| SessionDescription::parse(&sdp, SdpType::Answer))?;
            let pc = peer.pc.clone();
            peer.answering = true;
            negotiating.push(step(id, async move {
                pc.set_remote_description(answer).await?;
                Ok(Step::Answered)
            }));
        }
        candidate @ protocol::Input::Candidate { .. } => {
            peer.candidate_count += 1;
            ensure!(
                peer.candidate_count <= MAX_CANDIDATES,
                "Too many viewer candidates"
            );
            if peer.answered {
                negotiating.push(step(id, add_candidates(peer.pc.clone(), vec![candidate])));
            } else {
                peer.candidates.push(candidate);
            }
        }
        _ => {}
    }
    Ok(())
}

/// Ends one viewer's connection and tells the publisher it left.
pub(super) fn leave(
    peers: &mut HashMap<PeerKey, Peer>,
    id: PeerKey,
    events: &mpsc::Sender<Output>,
    reason: &anyhow::Error,
) -> Result<()> {
    let peer = peers.remove(&id);
    let away = peer.as_ref().and_then(|peer| peer.disconnected);
    tracing::warn!(
        target: "flexspeak::stream",
        viewer = id.client,
        serial = id.serial,
        watched_s = peer.as_ref().map(|peer| peer.started.elapsed().as_secs()),
        disconnected_s = away.map(|since| since.elapsed().as_secs()),
        reason = format!("{reason:#}"),
        "viewer left the share"
    );
    emit(events, Output::Left(id))
}

pub(super) fn emit(events: &mpsc::Sender<Output>, event: Output) -> Result<()> {
    events
        .try_send(event)
        .map_err(|_| anyhow!("The publisher event queue is unavailable"))
}

async fn add_candidate(pc: &PeerConnection, input: protocol::Input) {
    if let protocol::Input::Candidate { sdp, mid, mline } = input
        && let Ok(candidate) = IceCandidate::parse(&mid, mline, &sdp)
    {
        let _ = pc.add_ice_candidate(candidate).await;
    }
}

/// Offered video codecs, most preferred first. With `hardware_av1` (an experimental
/// option) on Windows, AV1 leads when a hardware encoder (NVENC) offers it: the build
/// leaves libaom's software AV1 encoder out, because it is slower than VP8. macOS's
/// VideoToolbox factory can still list a software AV1 encoder, so there AV1 is not
/// offered at all. VP8 always follows, for viewers that cannot decode AV1.
///
/// RTX comes last, so resends and bandwidth-probe padding get a stream of their own.
/// Without it libwebrtc pads on the video stream itself, and an AV1 viewer, which chains
/// frames by sequence number alone, needs every padding packet too: one lost (padding is
/// never resent), or a padding burst outrunning a resend (it keeps 100 sequence numbers of
/// it), freezes the picture until the viewer asks for a keyframe 3 s later.
pub(super) fn video_codecs(
    factory: &PeerConnectionFactory,
    hardware_av1: bool,
) -> Vec<RtpCodecCapability> {
    pick_video_codecs(
        &factory.get_rtp_sender_capabilities(MediaType::Video).codecs,
        hardware_av1,
    )
}

/// [`video_codecs`] out of the codecs the factory can send.
pub(super) fn pick_video_codecs(
    codecs: &[RtpCodecCapability],
    hardware_av1: bool,
) -> Vec<RtpCodecCapability> {
    let named = |name: &'static str| {
        codecs
            .iter()
            .filter(move |c| c.mime_type.eq_ignore_ascii_case(name))
            .cloned()
    };
    named("video/AV1")
        .filter(|_| hardware_av1 && cfg!(target_os = "windows"))
        .chain(named("video/VP8"))
        .chain(named("video/rtx"))
        .collect()
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn add_peer(
    factory: &PeerConnectionFactory,
    video: NativeVideoSource,
    audio: &RtcAudioTrack,
    id: PeerKey,
    callbacks: mpsc::Sender<Callback>,
    overflow: Arc<AtomicBool>,
    servers: Vec<String>,
    quality: Quality,
    codecs: &[RtpCodecCapability],
    canvas: Option<Arc<Canvas>>,
) -> Result<(Peer, String)> {
    let mut config = RtcConfiguration::default();
    config.continual_gathering_policy = ContinualGatheringPolicy::GatherOnce;
    if !servers.is_empty() {
        config.ice_servers = vec![IceServer {
            urls: servers,
            username: String::new(),
            password: String::new(),
        }];
    }
    let pc = factory.create_peer_connection(config)?;
    let track = factory.create_video_track("shared-video", video.clone());
    let mut peer = Peer {
        pc,
        video,
        line: Line::default(),
        read: None,
        reading: None,
        answered: false,
        answering: false,
        candidates: vec![],
        started: Instant::now(),
        candidate_count: 0,
        disconnected: None,
        drawing: None,
        data: None,
    };
    let tx = callbacks.clone();
    // A candidate there is no room for is left out: the connection has others, and a
    // burst from several viewers at once must not end the share. A lost state change
    // would, so only those count as overflow.
    // Nobody can reach a virtual machine's adapter (see `adapters`).
    let adapters = crate::streaming::adapters::VirtualAdapters::current();
    let gathering = sdp::Gathering::default();
    let (held, gathered) = (gathering.clone(), gathering.clone());
    peer.pc
        .on_ice_gathering_state_change(Some(Box::new(move |state| {
            if state == IceGatheringState::Complete {
                gathered.finish();
            }
        })));
    peer.pc.on_ice_candidate(Some(Box::new(move |c| {
        // The way for drawings is the one for picture and sound, and the viewer hasn't heard
        // of a third section.
        if c.sdp_mline_index() >= SECTIONS {
            return;
        }
        let sdp = c.candidate();
        if adapters.hosts(&sdp) {
            tracing::debug!(target: "flexspeak::stream", "candidate on a virtual machine adapter left out");
            return;
        }
        let value = serde_json::json!({"cmd":"iceCandidate","args":{"sdp":sdp,"mid":c.sdp_mid(),"mLine":c.sdp_mline_index()}});
        if let Some(value) = held.hold(value) { let _ = tx.try_send(Callback::Candidate(id,value)); }
    })));
    let tx = callbacks.clone();
    peer.pc
        .on_connection_state_change(Some(Box::new(move |state| {
            if callbacks.try_send(Callback::State(id, state)).is_err() {
                overflow.store(true, Ordering::Relaxed);
            }
        })));
    let init = || RtpTransceiverInit {
        direction: RtpTransceiverDirection::SendOnly,
        stream_ids: vec!["screen-share".into()],
        send_encodings: vec![],
    };
    let transceiver = peer
        .pc
        .add_transceiver(MediaStreamTrack::Video(track), init())?;
    let codecs = codecs.to_vec();
    ensure!(
        codecs
            .iter()
            .any(|c| c.mime_type.eq_ignore_ascii_case("video/VP8")),
        "The native VP8 encoder is unavailable"
    );
    transceiver.set_codec_preferences(codecs)?;
    peer.pc
        .add_transceiver(MediaStreamTrack::Audio(audio.clone()), init())?;
    if let Some(canvas) = canvas {
        peer.drawing = Some(Channels::on(
            &peer.pc,
            move |packet| canvas.heard(id, packet),
            || {},
        )?);
    }
    let offer = peer.pc.create_offer(OfferOptions::default()).await?;
    // Lost sound can be asked for again, as lost video always could.
    let offer = SessionDescription::parse(&sdp::with_resends(&offer.to_string()), SdpType::Offer)
        .unwrap_or(offer);
    let wire = offer.to_string();
    protocol::offer(&wire)?;
    peer.pc.set_local_description(offer).await?;
    limit(&peer.pc, quality, peer.line.limits(quality))?;
    // The way in travels with the offer rather than as commands that wait behind it.
    let candidates = gathering.take().await;
    let (gathered, bytes) = (candidates.len(), wire.len());
    let (mut wire, later) = sdp::with_candidates(&wire, candidates);
    if let Some((without, mid)) = sdp::data::hidden(&wire) {
        (wire, peer.data) = (without, Some(mid));
    }
    tracing::info!(
        target: "flexspeak::stream",
        viewer = id.client,
        serial = id.serial,
        carried = gathered - later.len(),
        later = later.len(),
        bytes,
        bytes_with_candidates = wire.len(),
        "offer ready"
    );
    for candidate in later {
        let _ = tx.try_send(Callback::Candidate(id, candidate));
    }
    Ok((peer, wire))
}

/// Caps one viewer's video and audio at the share's quality, and at what their connection
/// carries. Also used while the share runs, so a changed bitrate or frame rate reaches
/// viewers already watching. None of it negotiates anything anew.
pub(super) fn limit(pc: &PeerConnection, quality: Quality, limits: Limits) -> Result<()> {
    bitrate(pc, limits, None)?;
    for sender in pc.senders() {
        let video = matches!(sender.track(), Some(MediaStreamTrack::Video(_)));
        let mut params = sender.parameters();
        if video {
            params.set_degradation_preference(match quality.struggle {
                Struggle::Sharpness => DegradationPreference::MaintainResolution,
                Struggle::Smoothness => DegradationPreference::MaintainFramerate,
            });
        }
        for encoding in &mut params.encodings {
            encoding.max_bitrate = Some(if video {
                quality.bitrate()
            } else {
                quality.audio_bitrate()
            });
            if video {
                encoding.max_framerate = Some(limits.fps);
                encoding.scale_resolution_down_by = Some(limits.shrink);
            }
        }
        sender.set_parameters(params)?;
    }
    Ok(())
}

fn bitrate(pc: &PeerConnection, limits: Limits, most: Option<u64>) -> Result<()> {
    Ok(pc.set_bitrate(BitrateSettings {
        min_bitrate_bps: limits.floor,
        max_bitrate_bps: most,
        ..BitrateSettings::default()
    })?)
}

/// Has libwebrtc find out whether a viewer's connection carries `rate` bit/s, with a burst
/// of some hundredths of a second. It sends one whenever the most it may use goes up, except
/// while the line is full.
pub(super) fn measure(pc: &PeerConnection, limits: Limits, rate: u64) -> Result<()> {
    for most in [Some(rate - 1), Some(rate), None] {
        bitrate(pc, limits, most)?;
    }
    Ok(())
}
