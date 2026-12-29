//! The video codecs a share offers.

use super::*;

/// Whether every video codec on the SDP's video line has an RTX payload type pointing
/// at it (`a=fmtp:<rtx> apt=<codec>`), so resends and padding get a stream of their own.
pub(super) fn rtx_for_every_video_codec(sdp: &str) -> bool {
    let Some(payloads) = sdp
        .lines()
        .find(|l| l.starts_with("m=video"))
        .map(|l| l.split(' ').skip(3).collect::<Vec<_>>())
    else {
        return false;
    };
    let codec = |payload: &str| {
        let prefix = format!("a=rtpmap:{payload} ");
        sdp.lines()
            .find_map(|l| l.strip_prefix(prefix.as_str()))
            .and_then(|rtpmap| rtpmap.split('/').next())
            .map(str::to_ascii_lowercase)
    };
    let resent: Vec<&str> = payloads
        .iter()
        .filter(|p| codec(p).as_deref() == Some("rtx"))
        .filter_map(|p| {
            let prefix = format!("a=fmtp:{p} apt=");
            let apt = sdp.lines().find_map(|l| l.strip_prefix(prefix.as_str()))?;
            apt.split(';').next()
        })
        .collect();
    let media: Vec<&str> = payloads
        .iter()
        .copied()
        .filter(|p| {
            codec(p).is_some_and(|c| !matches!(c.as_str(), "rtx" | "red" | "ulpfec" | "flexfec-03"))
        })
        .collect();
    !media.is_empty() && media.iter().all(|p| resent.contains(p))
}

#[test]
fn rtx_for_every_video_codec_needs_one_per_codec() {
    let both = "v=0
m=video 9 UDP/TLS/RTP/SAVPF 45 46 96 97
a=rtpmap:45 AV1/90000
a=rtpmap:46 rtx/90000
a=fmtp:46 apt=45
a=rtpmap:96 VP8/90000
a=rtpmap:97 rtx/90000
a=fmtp:97 apt=96;rtx-time=3000
";
    assert!(rtx_for_every_video_codec(both));
    let vp8_without = "v=0
m=video 9 UDP/TLS/RTP/SAVPF 45 46 96
a=rtpmap:45 AV1/90000
a=rtpmap:46 rtx/90000
a=fmtp:46 apt=45
a=rtpmap:96 VP8/90000
";
    assert!(!rtx_for_every_video_codec(vp8_without));
    let none = "v=0
m=video 9 UDP/TLS/RTP/SAVPF 96
a=rtpmap:96 VP8/90000
";
    assert!(!rtx_for_every_video_codec(none));
    assert!(!rtx_for_every_video_codec("v=0\n"));
}

/// CI runs no native tests, so this guards RTX in the offer: without it, AV1 freezes.
#[test]
fn video_codecs_include_rtx() {
    // As the factory lists them: each name once, RTX without parameters.
    let listed = [
        "video/VP8",
        "video/rtx",
        "video/H264",
        "video/AV1",
        "video/red",
        "video/ulpfec",
    ]
    .map(|mime_type| RtpCodecCapability {
        channels: None,
        clock_rate: Some(90000),
        mime_type: mime_type.into(),
        sdp_fmtp_line: None,
    });
    let picked = |hardware_av1| {
        pick_video_codecs(&listed, hardware_av1)
            .into_iter()
            .map(|codec| codec.mime_type)
            .collect::<Vec<_>>()
    };
    assert_eq!(picked(false), ["video/VP8", "video/rtx"]);
    let with_av1: &[&str] = if cfg!(target_os = "windows") {
        &["video/AV1", "video/VP8", "video/rtx"]
    } else {
        &["video/VP8", "video/rtx"]
    };
    assert_eq!(picked(true), with_av1);
}

#[test]
fn first_video_codec_reads_the_preferred_payload() {
    let sdp = "v=0
m=audio 9 UDP/TLS/RTP/SAVPF 111
m=video 9 UDP/TLS/RTP/SAVPF 45 96
a=rtpmap:96 VP8/90000
a=rtpmap:45 AV1/90000
";
    assert_eq!(first_video_codec(sdp).as_deref(), Some("AV1"));
    assert_eq!(
        first_video_codec(
            "v=0
"
        ),
        None
    );
}

#[tokio::test]
#[ignore = "Native codec integration; builds an offer and an answer, opens no sockets"]
async fn offer_and_answer_carry_rtx_for_every_video_codec() -> Result<()> {
    use libwebrtc::peer_connection::AnswerOptions;
    let factory = PeerConnectionFactory::default();
    factory.set_adm_recording_enabled(false);
    factory.set_adm_playout_enabled(false);
    let source = NativeVideoSource::new(
        VideoResolution {
            width: 320,
            height: 180,
        },
        true,
    );
    let track = factory.create_video_track("test-screen", source);
    let sender = factory.create_peer_connection(RtcConfiguration::default())?;
    let transceiver = sender.add_transceiver(
        MediaStreamTrack::Video(track),
        RtpTransceiverInit {
            direction: RtpTransceiverDirection::SendOnly,
            stream_ids: vec!["screen-share".into()],
            send_encodings: vec![],
        },
    )?;
    transceiver.set_codec_preferences(video_codecs(&factory, true))?;
    // Only offers and answers: the ICE ports open with a local description.
    let offer = sender
        .create_offer(OfferOptions::default())
        .await?
        .to_string();
    ensure!(
        rtx_for_every_video_codec(&offer) && offer.contains("a=ssrc-group:FID"),
        "The offer must pair every video codec with RTX:\n{offer}"
    );
    let viewer = factory.create_peer_connection(RtcConfiguration::default())?;
    viewer.add_transceiver_for_media(
        MediaType::Video,
        RtpTransceiverInit {
            direction: RtpTransceiverDirection::RecvOnly,
            stream_ids: vec![],
            send_encodings: vec![],
        },
    )?;
    viewer
        .set_remote_description(SessionDescription::parse(&offer, SdpType::Offer)?)
        .await?;
    let answer = viewer
        .create_answer(AnswerOptions::default())
        .await?
        .to_string();
    ensure!(
        rtx_for_every_video_codec(&answer),
        "The viewer's answer must keep RTX:\n{answer}"
    );
    let lines = |sdp: &str| {
        sdp.lines()
            .filter(|l| {
                l.starts_with("m=video")
                    || l.contains(" rtx/")
                    || l.contains("apt=")
                    || l.starts_with("a=ssrc-group")
            })
            .collect::<Vec<_>>()
            .join(" | ")
    };
    println!("offer: {}\nanswer: {}", lines(&offer), lines(&answer));
    Ok(())
}
