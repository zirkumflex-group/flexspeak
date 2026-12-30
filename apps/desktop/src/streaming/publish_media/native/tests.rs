mod calls;
mod codecs;
mod drawing;
mod pictures;
mod sound;
mod sources;
mod weak_lines;

use super::super::super::surface::Surface;
use super::*;
use crate::streaming::rtc;
use libwebrtc::video_frame::{NV12Buffer, VideoBuffer};
use std::f32::consts::FRAC_1_SQRT_2;
use std::{
    net::{SocketAddr, UdpSocket},
    sync::atomic::AtomicU64,
};

use anyhow::bail;
use crossbeam_queue::ArrayQueue;
use libwebrtc::MediaType;
use libwebrtc::media_stream_track::MediaStreamTrack;
use libwebrtc::peer_connection::OfferOptions;
use libwebrtc::peer_connection_factory::RtcConfiguration;
use libwebrtc::rtp_parameters::RtpCodecCapability;
use libwebrtc::rtp_transceiver::{RtpTransceiverDirection, RtpTransceiverInit};
use libwebrtc::session_description::{SdpType, SessionDescription};
use libwebrtc::video_frame::{BoxVideoBuffer, I420Buffer};

use super::super::super::publishing::Struggle;
use super::super::super::sdp;
use super::super::super::surface::PlaneData;
#[cfg(target_os = "windows")]
use super::pictures::video_buffer_from_planes;
use super::pictures::{PREVIEW_FRAME, video_buffer};
use super::sound::{Outputs, SystemAudio, stereo_sample};
#[cfg(target_os = "windows")]
use super::sources::capturer;
use super::viewers::pick_video_codecs;
use crate::audio;

fn output(id: &str) -> audio::DeviceChoice {
    audio::DeviceChoice {
        id: id.into(),
        name: id.into(),
    }
}

/// A recording without a device: the test puts its sound in and its errors.
type Feed = (Arc<ArrayQueue<[f32; 2]>>, Arc<ArrayQueue<String>>);

fn recording(output: Option<&str>, rate: u32) -> (SystemAudio, Feed) {
    let queue = Arc::new(ArrayQueue::new(rate as usize / 4));
    let errors = Arc::new(ArrayQueue::new(4));
    let feed = (queue.clone(), errors.clone());
    let output = output.map(str::to_owned);
    let capture = SystemAudio::new(None, output, queue, errors, rate).unwrap();
    (capture, feed)
}

/// Outputs that come and go as the test says, and what was opened on them.
#[derive(Clone, Default)]
struct Rack(std::rc::Rc<std::cell::RefCell<RackState>>);

#[derive(Default)]
struct RackState {
    /// Plugged in, the system's default first.
    plugged: Vec<String>,
    /// What was opened: the output, and whether the app's own voices were left out.
    opened: Vec<(String, bool)>,
    feed: Option<Feed>,
    /// Every recording opens and then fails at once.
    broken: bool,
}

impl Rack {
    fn plug(&self, ids: &[&str]) {
        self.0.borrow_mut().plugged = ids.iter().map(|id| (*id).to_owned()).collect();
    }
    /// The device behind the running recording goes away.
    fn pull(&self) {
        let state = self.0.borrow();
        let (_, errors) = state.feed.as_ref().expect("something records");
        errors.push("OS Error -2004287484".into()).unwrap();
    }
    /// Something plays on the output being recorded, for a tenth of a second.
    fn sing(&self) {
        let state = self.0.borrow();
        let (queue, _) = state.feed.as_ref().expect("something records");
        for _ in 0..4800 {
            queue.push([0.25; 2]).unwrap();
        }
    }
    fn opened(&self) -> Vec<(String, bool)> {
        std::mem::take(&mut self.0.borrow_mut().opened)
    }
}

impl Outputs for Rack {
    fn stand_in(&self, chosen: &audio::DeviceChoice) -> audio::DeviceChoice {
        let state = self.0.borrow();
        if state.plugged.contains(&chosen.id) {
            return chosen.clone();
        }
        state
            .plugged
            .first()
            .map_or(chosen.clone(), |id| output(id))
    }
    fn open(
        &self,
        device: &audio::DeviceChoice,
        voice_output: Option<&audio::DeviceChoice>,
    ) -> Result<SystemAudio> {
        let mut state = self.0.borrow_mut();
        ensure!(state.plugged.contains(&device.id), "it is gone");
        let others = voice_output.is_none_or(|voice| voice.id == device.id);
        state.opened.push((device.id.clone(), others));
        let (capture, feed) = recording((!others).then_some(device.id.as_str()), 48_000);
        if state.broken {
            feed.1.push("OS Error -2004287484".into()).unwrap();
        }
        state.feed = Some(feed);
        Ok(capture)
    }
}

/// What the sharer is told: "on", "off" or what is behind a warning.
fn told(said: &mut Vec<Output>) -> Vec<String> {
    said.drain(..)
        .map(|event| match event {
            Output::Sound(true) => "on".into(),
            Output::Sound(false) => "off".into(),
            Output::Warning(error) => format!("{error:#}"),
            _ => panic!("the sound says nothing else"),
        })
        .collect()
}

/// The codec name of the first payload type on the SDP's video line.
fn first_video_codec(sdp: &str) -> Option<String> {
    let payload = sdp
        .lines()
        .find(|l| l.starts_with("m=video"))?
        .split(' ')
        .nth(3)?;
    let prefix = format!("a=rtpmap:{payload} ");
    let rtpmap = sdp.lines().find_map(|l| l.strip_prefix(prefix.as_str()))?;
    Some(rtpmap.split('/').next()?.to_owned())
}

/// What a line does to the packets a publisher sends.
#[derive(Default)]
struct Weather {
    delay_ms: AtomicU64,
    loss_percent: AtomicU64,
    /// What it carries, or 0 for anything.
    kbps: AtomicU64,
}

/// Stands between a publisher and a viewer in this process, each of which is told the
/// relay's address in place of the other's.
struct Relay {
    weather: Arc<Weather>,
    /// Where they really are: the publisher, then the viewer.
    ends: Arc<[Mutex<Option<SocketAddr>>; 2]>,
    /// What each of them talks to.
    sockets: Option<[Arc<UdpSocket>; 2]>,
    stop: Arc<AtomicBool>,
}

impl Relay {
    fn new() -> Self {
        Self {
            weather: Arc::default(),
            ends: Arc::default(),
            sockets: None,
            stop: Arc::default(),
        }
    }
    /// `text`, a description or a candidate of end `from`, with one address left in it:
    /// the relay's. `None` when nothing is left.
    fn rewrite(&mut self, text: &str, from: usize) -> Result<Option<String>> {
        let mut kept = Vec::new();
        for line in text.lines() {
            let fields: Vec<&str> = line.split(' ').collect();
            if !line.contains("candidate:") {
                kept.push(line.to_owned());
                continue;
            }
            let address: Option<std::net::Ipv4Addr> = fields.get(4).and_then(|a| a.parse().ok());
            let (Some(address), true) = (address, fields[2] == "udp") else {
                continue;
            };
            let mut end = self.ends[from].lock().unwrap();
            if end.is_some() {
                continue;
            }
            *end = Some(SocketAddr::from((address, fields[5].parse()?)));
            drop(end);
            if self.sockets.is_none() {
                self.start(address)?;
            }
            let faces = &self.sockets.as_ref().expect("started")[1 - from];
            let port = faces.local_addr()?.port().to_string();
            let mut fields = fields;
            fields[5] = &port;
            kept.push(fields.join(" "));
        }
        Ok((!kept.is_empty()).then(|| kept.join("\r\n") + "\r\n"))
    }
    fn start(&mut self, address: std::net::Ipv4Addr) -> Result<()> {
        let socket = || -> Result<Arc<UdpSocket>> {
            let socket = UdpSocket::bind((address, 0))?;
            socket.set_read_timeout(Some(Duration::from_millis(100)))?;
            Ok(Arc::new(socket))
        };
        let sockets = [socket()?, socket()?];
        for from in [0, 1] {
            let (here, there) = (sockets[from].clone(), sockets[1 - from].clone());
            let (weather, stop) = (self.weather.clone(), self.stop.clone());
            let ends = self.ends.clone();
            let (queue, queued) = std::sync::mpsc::channel::<(Instant, Vec<u8>)>();
            std::thread::spawn(move || {
                let mut bytes = [0_u8; 2048];
                let mut free = Instant::now();
                let mut dice = 7_u32;
                while !stop.load(Ordering::Relaxed) {
                    let Ok((size, _)) = here.recv_from(&mut bytes) else {
                        continue;
                    };
                    let now = Instant::now();
                    let mut due = now;
                    // Only what the publisher sends has weather.
                    if from == 0 {
                        dice = dice.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                        if u64::from(dice >> 16) % 100
                            < weather.loss_percent.load(Ordering::Relaxed)
                        {
                            continue;
                        }
                        let kbps = weather.kbps.load(Ordering::Relaxed);
                        free = free.max(now);
                        // A router that holds half a second and drops the rest.
                        if let Some(takes) = (size as u64 * 8000).checked_div(kbps) {
                            if free > now + Duration::from_millis(500) {
                                continue;
                            }
                            free += Duration::from_micros(takes);
                        }
                        due =
                            free + Duration::from_millis(weather.delay_ms.load(Ordering::Relaxed));
                    }
                    if queue.send((due, bytes[..size].to_vec())).is_err() {
                        break;
                    }
                }
            });
            std::thread::spawn(move || {
                for (due, bytes) in queued {
                    std::thread::sleep(due.saturating_duration_since(Instant::now()));
                    let to = *ends[1 - from].lock().unwrap();
                    if let Some(to) = to {
                        let _ = there.send_to(&bytes, to);
                    }
                }
            });
        }
        self.sockets = Some(sockets);
        Ok(())
    }
}

impl Drop for Relay {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn test_factory() -> PeerConnectionFactory {
    let factory = PeerConnectionFactory::default();
    factory.set_adm_recording_enabled(false);
    factory.set_adm_playout_enabled(false);
    factory
}

/// A publisher and one viewer in this process, joined as the app joins them.
struct Pair {
    sender: Peer,
    receiver: rtc::Receiver,
    surface: Arc<Surface>,
    offer: String,
    answer: String,
    stats: Box<crate::streaming::Stats>,
    _relay: Option<Relay>,
}

/// A share its viewer may draw on.
#[derive(Clone)]
struct Drawn {
    canvas: Arc<Canvas>,
    /// Their app knows how to. Another reads past what the offer says about it.
    knows: bool,
}

impl Pair {
    /// `asks_stereo` off is a viewer whose app says nothing about stereo.
    async fn join(
        factory: &PeerConnectionFactory,
        audio: &NativeAudioSource,
        quality: Quality,
        hardware_av1: bool,
        asks_stereo: bool,
        relay: Option<Relay>,
    ) -> Result<Self> {
        let av1 = hardware_av1;
        Self::join_drawn(factory, audio, quality, (av1, asks_stereo), relay, None).await
    }
    async fn join_drawn(
        factory: &PeerConnectionFactory,
        audio: &NativeAudioSource,
        quality: Quality,
        (hardware_av1, asks_stereo): (bool, bool),
        mut relay: Option<Relay>,
        drawn: Option<Drawn>,
    ) -> Result<Self> {
        let key = PeerKey {
            client: 7,
            serial: 1,
        };
        let (callbacks, mut callback_rx) = mpsc::channel(128);
        let (width, height) = quality.max_size();
        let video = NativeVideoSource::new(VideoResolution { width, height }, true);
        video.capture_frame(&VideoFrame::new(
            VideoRotation::VideoRotation0,
            noise(64, 64, 0),
        ));
        let track = factory.create_audio_track("test-system-audio", audio.clone());
        let (mut sender, offer) = add_peer(
            factory,
            video,
            &track,
            key,
            callbacks,
            Arc::new(AtomicBool::new(false)),
            vec![],
            quality,
            &video_codecs(factory, hardware_av1),
            drawn.as_ref().map(|drawn| drawn.canvas.clone()),
        )
        .await?;
        let mut passed = |text: &str, from: usize| match &mut relay {
            Some(relay) => relay.rewrite(text, from),
            None => Ok(Some(text.to_owned())),
        };
        let surface = Arc::new(Surface::default());
        let mut given = passed(&offer, 0)?.context("The offer went missing")?;
        if drawn.is_some_and(|drawn| !drawn.knows) {
            let about = |line: &&str| !line.starts_with("a=x-flexspeak");
            given = given
                .lines()
                .filter(about)
                .map(|line| format!("{line}\r\n"))
                .collect();
        }
        let mut receiver =
            rtc::start_with_servers(given, vec![], surface.begin(), surface.clone(), vec![])?;
        let mut answer = String::new();
        let mut negotiating = FuturesUnordered::new();
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                tokio::select! {
                    Some(callback) = callback_rx.recv() => if let Callback::Candidate(_, value) = callback {
                        let text = value["args"]["sdp"].as_str().unwrap_or_default().to_owned();
                        ensure!(!offer.contains(&text), "Sent in the offer and once more: {text}");
                        if let Some(text) = passed(&text, 0)?
                            && let Some(input) = protocol::incoming_signal(&candidate_value(&value, text.trim()).to_string())? {
                            receiver.input.send(input).await?;
                        }
                    },
                    Some((_, result)) = negotiating.next(), if !negotiating.is_empty() => if let Step::Answered = result? {
                        sender.answered = true;
                        let early = std::mem::take(&mut sender.candidates);
                        negotiating.push(step(key, add_candidates(sender.pc.clone(), early)));
                    },
                    event = receiver.output.recv() => match event {
                        Some(rtc::Output::Signal(value)) if value["cmd"] == "answer" => {
                            answer = value["args"]["answer"].as_str().context("Missing answer")?.to_owned();
                            let mut given = passed(&answer, 1)?.context("The answer went missing")?;
                            if !asks_stereo { given = sdp::with_stereo(&given, false); }
                            signal(&mut sender, key, protocol::Input::Answer(given), quality, &mut negotiating)?;
                        },
                        Some(rtc::Output::Signal(value)) => {
                            let text = value["args"]["sdp"].as_str().unwrap_or_default().to_owned();
                            ensure!(!answer.contains(&text), "Sent in the answer and once more: {text}");
                            if let Some(text) = passed(&text, 1)?
                                && let Some(input) = protocol::incoming_signal(&candidate_value(&value, text.trim()).to_string())? {
                                signal(&mut sender, key, input, quality, &mut negotiating)?;
                            }
                        },
                        Some(rtc::Output::TransportConnected) => return Ok(()),
                        Some(rtc::Output::Failed(error)) => bail!(error),
                        Some(_) => {},
                        None => bail!("Receiver stopped"),
                    },
                }
            }
        })
        .await
        .context("The two did not connect")??;
        Ok(Self {
            sender,
            receiver,
            surface,
            offer,
            answer,
            stats: Box::default(),
            _relay: relay,
        })
    }
    /// Takes in what the viewer reports.
    fn drain(&mut self) -> Result<()> {
        while let Ok(event) = self.receiver.output.try_recv() {
            match event {
                rtc::Output::Stats(stats) => self.stats = stats,
                rtc::Output::Failed(error) => bail!(error),
                _ => {}
            }
        }
        Ok(())
    }
    /// What the publisher may send this viewer, and what it did send.
    async fn outbound(&self) -> Result<Outbound> {
        use libwebrtc::stats::RtcStats;
        let mut result = Outbound::default();
        for stat in self.sender.pc.get_stats().await? {
            if let RtcStats::OutboundRtp(stat) = stat {
                if stat.stream.kind == "video" {
                    result.kbps = stat.outbound.target_bitrate / 1000.0;
                    result.pictures = stat.outbound.frames_sent;
                    result.width = stat.outbound.frame_width;
                    result.encoder = stat.outbound.encoder_implementation;
                } else {
                    result.sound_again = stat.outbound.retransmitted_packets_sent;
                }
            }
        }
        Ok(result)
    }
    /// What the share does with the viewer's stats every two seconds.
    async fn follow(&mut self, quality: Quality, pixels: u32) -> Result<()> {
        let stats = self.sender.pc.get_stats().await?;
        let (next, _) = self.sender.read(&stats, quality, pixels, false);
        let limits = self.sender.line.limits(quality);
        if let Some(rate) = next.measure {
            measure(&self.sender.pc, limits, rate)?;
        }
        if next.changed {
            limit(&self.sender.pc, quality, limits)?;
        }
        Ok(())
    }
}

#[derive(Default)]
struct Outbound {
    /// What the encoder may use.
    kbps: f64,
    /// How many pictures went out so far, and how wide the last one was.
    pictures: u32,
    width: u32,
    encoder: String,
    /// How many packets of sound went out again.
    sound_again: u64,
}

fn candidate_value(value: &Value, sdp: &str) -> Value {
    let mut value = value.clone();
    value["args"]["sdp"] = sdp.into();
    value
}

/// A picture of soft tiles moved along by `shift` rows, about as hard to encode as a game.
fn noise(width: u32, height: u32, shift: usize) -> Shared {
    let mut buffer = I420Buffer::new(width, height);
    let (sy, _, _) = buffer.strides();
    let (y, u, v) = buffer.data_mut();
    for (row, line) in y.chunks_mut(sy as usize).enumerate() {
        let row = row + shift;
        for (column, pixels) in line.chunks_mut(16).enumerate() {
            let tile = ((row / 16 * 131 + column) as u32).wrapping_mul(2_654_435_761);
            pixels.fill(80 + (tile >> 26) as u8 + (row % 16) as u8);
        }
    }
    u.fill(110);
    v.fill(140);
    Shared::new(Box::new(buffer))
}

/// How strong `frequency` is in every `channels`th sample of `samples`, 0 to 1.
fn tone(samples: &[f32], channel: usize, frequency: f64) -> f64 {
    let mut at = [0.0_f64; 2];
    let count = samples.len() / 2;
    for (n, frame) in samples.as_chunks::<2>().0.iter().enumerate() {
        let angle = n as f64 * frequency * std::f64::consts::TAU / 48000.0;
        at[0] += f64::from(frame[channel]) * angle.cos();
        at[1] += f64::from(frame[channel]) * angle.sin();
    }
    at[0].hypot(at[1]) * 2.0 / count as f64
}

/// What a share does with its pictures on each video tick, without a capture.
struct Show {
    pair: Pair,
    audio: NativeAudioSource,
    quality: Quality,
    reel: Vec<Shared>,
    pictures: Pictures,
    start: Instant,
    tick: usize,
    /// For a picture of how many pixels the viewer's stats are followed, and when they last
    /// were.
    follows: Option<u32>,
    read: Instant,
}

impl Show {
    async fn run(&mut self, seconds: f64, moving: bool, mut each: impl FnMut(f64)) -> Result<()> {
        let interval = frame_interval(self.quality);
        let begun = Instant::now();
        let mut next = begun;
        let mut ticks = tokio::time::interval(Duration::from_millis(10));
        ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        while begun.elapsed().as_secs_f64() < seconds {
            ticks.tick().await;
            self.pair.drain()?;
            each(begun.elapsed().as_secs_f64());
            self.audio.capture_frame(&block(vec![0; BLOCK])).await?;
            let now = Instant::now();
            if let Some(pixels) = self.follows
                && now - self.read >= VIEWER_STATS
            {
                self.read = now;
                self.pair.follow(self.quality, pixels).await?;
            }
            if now < next {
                continue;
            }
            next += interval;
            self.tick += usize::from(moving);
            if self.pictures.due(moving, now) {
                let mut picture = VideoFrame::new(
                    VideoRotation::VideoRotation0,
                    self.reel[self.tick % self.reel.len()].clone(),
                );
                picture.timestamp_us = self.start.elapsed().as_micros() as i64;
                self.pair.sender.video.capture_frame(&picture);
                self.pictures.sent(moving, now);
            }
        }
        Ok(())
    }
}

/// The same for a line with only the usual floor and for one with the higher, at once.
fn both<F: Future<Output = Result<Vec<(u64, f64)>>>>(
    run: impl Fn(bool) -> F + Copy + Send + 'static,
) -> Result<[Vec<(u64, f64)>; 2]> {
    let [usual, higher] = [false, true].map(|higher| {
        std::thread::spawn(move || {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()?
                .block_on(run(higher))
        })
    });
    Ok([usual, higher].map(|run| run.join().unwrap()))
        .and_then(|[usual, higher]| Ok([usual?, higher?]))
}
