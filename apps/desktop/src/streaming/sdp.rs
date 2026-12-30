//! What Flexspeak changes in the session descriptions libwebrtc writes and reads.
//!
//! libwebrtc plays and sends Opus in stereo only when the description asks for it, and never
//! offers to send lost sound again. Both are lines of text it honours but has no setting for.
//! It also hands out connection candidates one by one after the description, and here each of
//! those is a server command that waits its turn, so the first ones travel inside it.
//!
//! Every edit leaves a description it can't read as it was.
// Linux neither watches nor shares.
#![cfg_attr(
    not(any(target_os = "macos", target_os = "windows", target_os = "ios")),
    allow(dead_code)
)]

use serde_json::Value;
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::sync::Notify;

pub mod data;

/// How long a description waits for the address a router gives this computer. It is normally
/// there within a few tens of milliseconds; without it the description goes as it is.
const GATHER: Duration = Duration::from_millis(150);
/// The most candidates one description carries, so it stays an ordinary command for the
/// server. The rest follow one by one.
const CARRIED: usize = 8;

/// The payload types an audio section uses for Opus (`a=rtpmap:111 opus/48000/2`).
fn opus_payloads<'a>(section: &[&'a str]) -> Vec<&'a str> {
    section
        .iter()
        .filter_map(|line| line.strip_prefix("a=rtpmap:")?.split_once(' '))
        .filter(|(_, codec)| {
            codec
                .get(..11)
                .is_some_and(|name| name.eq_ignore_ascii_case("opus/48000/"))
        })
        .map(|(payload, _)| payload)
        .collect()
}

/// Rewrites every audio section of `sdp`: `edit` gets its lines and the Opus payload types.
fn edit_sound(sdp: &str, edit: impl Fn(&mut Vec<String>, &[&str])) -> String {
    let ending = if sdp.contains("\r\n") { "\r\n" } else { "\n" };
    let lines: Vec<&str> = sdp.lines().collect();
    let mut out: Vec<String> = Vec::with_capacity(lines.len() + 4);
    let mut rest = lines.as_slice();
    while !rest.is_empty() {
        let end = rest[1..]
            .iter()
            .position(|line| line.starts_with("m="))
            .map_or(rest.len(), |next| next + 1);
        let (section, after) = rest.split_at(end);
        let mut kept: Vec<String> = section.iter().map(|line| (*line).to_owned()).collect();
        if section[0].starts_with("m=audio ") {
            edit(&mut kept, &opus_payloads(section));
        }
        out.append(&mut kept);
        rest = after;
    }
    let mut text = out.join(ending);
    if sdp.ends_with('\n') {
        text.push_str(ending);
    }
    text
}

/// Where a line about `payload` belongs: after the last one there is, else at the end.
fn after_payload(section: &[String], payload: &str) -> usize {
    let about = |line: &String| {
        ["a=rtpmap:", "a=rtcp-fb:", "a=fmtp:"].iter().any(|kind| {
            line.strip_prefix(kind)
                .and_then(|rest| rest.strip_prefix(payload))
                .is_some_and(|rest| rest.starts_with(' '))
        })
    };
    section
        .iter()
        .rposition(about)
        .map_or(section.len(), |last| last + 1)
}

/// The answer to a share with its sound asked for in stereo, or in mono. An answer says what
/// its sender wants to hear, and libwebrtc on both ends reads one channel without it: the
/// encoder then also takes the sound for speech and cuts the bass.
pub fn with_stereo(sdp: &str, stereo: bool) -> String {
    edit_sound(sdp, |section, payloads| {
        for payload in payloads {
            let prefix = format!("a=fmtp:{payload} ");
            let line = section
                .iter()
                .position(|line| line.starts_with(prefix.as_str()));
            let mut parameters: Vec<String> = line
                .map(|line| {
                    section[line][prefix.len()..]
                        .split(';')
                        .map(|parameter| parameter.trim().to_owned())
                        .filter(|parameter| {
                            !parameter.is_empty() && !parameter.starts_with("stereo=")
                        })
                        .collect()
                })
                .unwrap_or_default();
            if stereo {
                parameters.push("stereo=1".into());
            }
            let text = format!("{prefix}{}", parameters.join(";"));
            match (line, parameters.is_empty()) {
                (Some(line), true) => {
                    section.remove(line);
                }
                (Some(line), false) => section[line] = text,
                (None, true) => {}
                (None, false) => section.insert(after_payload(section, payload), text),
            }
        }
    })
}

/// Whether the sound may be asked for again when a packet of it is lost.
pub fn resends_sound(sdp: &str) -> bool {
    let mut lines = sdp.lines().skip_while(|line| !line.starts_with("m=audio "));
    let section: Vec<&str> = lines
        .next()
        .into_iter()
        .chain(lines.take_while(|line| !line.starts_with("m=")))
        .collect();
    opus_payloads(&section)
        .iter()
        .any(|payload| section.contains(&format!("a=rtcp-fb:{payload} nack").as_str()))
}

/// A description that lets the other end ask for lost sound again, as video always could. It
/// takes both ends: an answer says so only to an offer that did.
pub fn with_resends(sdp: &str) -> String {
    edit_sound(sdp, |section, payloads| {
        for payload in payloads {
            let line = format!("a=rtcp-fb:{payload} nack");
            if !section.contains(&line) {
                section.insert(after_payload(section, payload), line);
            }
        }
    })
}

/// `sdp` with the likeliest of `candidates` inside it, and the others, which still have to go
/// one by one. Only the first media section's travel along: the sections share one connection
/// with every client that bundles, and TCP helps only where UDP is blocked.
pub fn with_candidates(sdp: &str, candidates: Vec<Value>) -> (String, Vec<Value>) {
    let kind = |value: &Value| -> Option<bool> {
        let args = &value["args"];
        let mut fields = args["sdp"].as_str()?.split_ascii_whitespace();
        let udp = fields.nth(2)?.eq_ignore_ascii_case("udp");
        let host = fields.nth(4)? == "host";
        (args["mLine"].as_i64() == Some(0) && udp).then_some(host)
    };
    let Some(first) = sdp.lines().position(|line| line.starts_with("m=")) else {
        return (sdp.to_owned(), candidates);
    };
    let (mut carried, mut later): (Vec<Value>, Vec<Value>) = candidates
        .into_iter()
        .partition(|value| kind(value).is_some());
    // An address seen from outside goes before a local one, which works on one network only.
    carried.sort_by_key(|value| kind(value) == Some(true));
    if carried.is_empty() {
        return (sdp.to_owned(), later);
    }
    if carried.len() > CARRIED {
        later.splice(0..0, carried.split_off(CARRIED));
    }
    let ending = if sdp.contains("\r\n") { "\r\n" } else { "\n" };
    let mut lines: Vec<String> = sdp.lines().map(str::to_owned).collect();
    let end = lines[first + 1..]
        .iter()
        .position(|line| line.starts_with("m="))
        .map_or(lines.len(), |next| first + 1 + next);
    let added: Vec<String> = carried
        .iter()
        .filter_map(|value| Some(format!("a={}", value["args"]["sdp"].as_str()?)))
        .collect();
    lines.splice(end..end, added);
    let mut text = lines.join(ending);
    text.push_str(ending);
    (text, later)
}

/// Candidates gathered while their description waits to go out with them.
#[derive(Clone, Default)]
pub struct Gathering(Arc<(Mutex<Held>, Notify)>);

#[derive(Default)]
struct Held {
    candidates: Vec<Value>,
    /// One says how this computer is seen from outside, or there are no more to come.
    enough: bool,
    /// The description has gone, so candidates travel by themselves.
    gone: bool,
}

impl Gathering {
    /// Keeps a candidate for the description, or gives it back once that has gone.
    pub fn hold(&self, candidate: Value) -> Option<Value> {
        let (held, wake) = &*self.0;
        let mut held = held.lock().unwrap();
        if held.gone {
            return Some(candidate);
        }
        let args = &candidate["args"];
        if args["mLine"].as_i64() == Some(0)
            && args["sdp"]
                .as_str()
                .is_some_and(|sdp| sdp.contains(" typ srflx"))
        {
            held.enough = true;
            wake.notify_one();
        }
        held.candidates.push(candidate);
        None
    }
    /// Every candidate there is has been gathered.
    pub fn finish(&self) {
        let (held, wake) = &*self.0;
        held.lock().unwrap().enough = true;
        wake.notify_one();
    }
    /// The candidates to send with the description, once the useful one is there or it has
    /// waited long enough. Later ones are no longer held.
    pub async fn take(&self) -> Vec<Value> {
        let (held, wake) = &*self.0;
        let _ = tokio::time::timeout(GATHER, async {
            while {
                let held = held.lock().unwrap();
                !held.enough && !held.gone
            } {
                wake.notified().await;
            }
        })
        .await;
        let mut held = held.lock().unwrap();
        held.gone = true;
        std::mem::take(&mut held.candidates)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// An answer as libwebrtc writes it.
    const ANSWER: &str = "v=0\r\no=- 5 2 IN IP4 127.0.0.1\r\ns=-\r\nt=0 0\r\n\
        a=group:BUNDLE 0 1\r\na=msid-semantic: WMS\r\n\
        m=video 9 UDP/TLS/RTP/SAVPF 96 97\r\nc=IN IP4 0.0.0.0\r\na=mid:0\r\na=recvonly\r\n\
        a=rtpmap:96 VP8/90000\r\na=rtcp-fb:96 nack\r\na=rtcp-fb:96 nack pli\r\n\
        a=rtpmap:97 rtx/90000\r\na=fmtp:97 apt=96\r\n\
        m=audio 9 UDP/TLS/RTP/SAVPF 111 63 9 0\r\nc=IN IP4 0.0.0.0\r\na=mid:1\r\na=recvonly\r\n\
        a=rtcp-mux\r\na=rtpmap:111 opus/48000/2\r\na=rtcp-fb:111 transport-cc\r\n\
        a=fmtp:111 minptime=10;useinbandfec=1\r\na=rtpmap:63 red/48000/2\r\n\
        a=fmtp:63 111/111\r\na=rtpmap:9 G722/8000\r\na=rtpmap:0 PCMU/8000\r\n";

    #[test]
    fn stereo_is_asked_for_on_opus_alone_and_the_rest_stays() {
        let edited = with_stereo(ANSWER, true);
        assert_eq!(
            edited,
            ANSWER.replace("useinbandfec=1\r\n", "useinbandfec=1;stereo=1\r\n"),
            "one parameter more and nothing else changed"
        );
        assert_eq!(with_stereo(&edited, true), edited, "asked for once");
        assert_eq!(with_stereo(&edited, false), ANSWER, "and taken back");
    }

    #[test]
    fn stereo_reads_what_other_clients_write() {
        // Firefox: other numbers, its own parameters, mono asked for by name.
        let firefox = "v=0\r\nm=audio 9 UDP/TLS/RTP/SAVPF 109\r\na=recvonly\r\n\
            a=fmtp:109 maxplaybackrate=48000;stereo=0;useinbandfec=1\r\n\
            a=rtpmap:109 opus/48000/2\r\n";
        let edited = with_stereo(firefox, true);
        assert!(
            edited.contains("a=fmtp:109 maxplaybackrate=48000;useinbandfec=1;stereo=1\r\n"),
            "{edited}"
        );
        assert!(!edited.contains("stereo=0"));
        // No parameters at all, bare line feeds, a name in capitals, and the section last.
        let bare = "v=0\nm=audio 9 UDP/TLS/RTP/SAVPF 96 0\na=rtpmap:96 OPUS/48000/2\n\
            a=rtcp-fb:96 transport-cc\na=rtpmap:0 PCMU/8000\n";
        assert_eq!(
            with_stereo(bare, true),
            "v=0\nm=audio 9 UDP/TLS/RTP/SAVPF 96 0\na=rtpmap:96 OPUS/48000/2\n\
             a=rtcp-fb:96 transport-cc\na=fmtp:96 stereo=1\na=rtpmap:0 PCMU/8000\n"
        );
        assert_eq!(with_stereo(bare, false), bare);
        // Two Opus payloads, one a prefix of another payload's number.
        let two = "m=audio 9 RTP 11 111\r\na=rtpmap:11 opus/48000/2\r\n\
            a=fmtp:11 minptime=10\r\na=rtpmap:111 opus/48000/2\r\na=fmtp:111 cbr=1\r\n";
        assert_eq!(
            with_stereo(two, true),
            "m=audio 9 RTP 11 111\r\na=rtpmap:11 opus/48000/2\r\n\
             a=fmtp:11 minptime=10;stereo=1\r\na=rtpmap:111 opus/48000/2\r\n\
             a=fmtp:111 cbr=1;stereo=1\r\n"
        );
        // Nothing to change: no sound, no Opus, or no description.
        for other in [
            "v=0\r\nm=video 9 UDP/TLS/RTP/SAVPF 96\r\na=rtpmap:96 VP8/90000\r\n",
            "v=0\r\nm=audio 9 RTP/AVP 0\r\na=rtpmap:0 PCMU/8000\r\n",
            "v=0\r\nm=video 9 X 111\r\na=rtpmap:111 opus/48000/2\r\n",
            "nonsense",
            "",
        ] {
            assert_eq!(with_stereo(other, true), other);
            assert_eq!(with_resends(other), other);
            assert!(!resends_sound(other));
        }
    }

    #[test]
    fn lost_sound_may_be_asked_for_again_once_both_ends_say_so() {
        assert!(!resends_sound(ANSWER), "the video section doesn't count");
        let edited = with_resends(ANSWER);
        assert_eq!(
            edited,
            ANSWER.replace(
                "a=fmtp:111 minptime=10;useinbandfec=1\r\n",
                "a=fmtp:111 minptime=10;useinbandfec=1\r\na=rtcp-fb:111 nack\r\n"
            )
        );
        assert!(resends_sound(&edited));
        assert_eq!(with_resends(&edited), edited, "said once");
        // `nack pli` is a picture's, not this.
        assert!(!resends_sound(&edited.replace("111 nack", "111 nack pli")));
    }

    fn candidate(transport: &str, address: &str, kind: &str, section: i64) -> Value {
        json!({"cmd":"iceCandidate","args":{
            "sdp": format!("candidate:1 1 {transport} 9 {address} 5000 typ {kind}"),
            "mid": section.to_string(),
            "mLine": section,
        }})
    }

    #[test]
    fn a_description_carries_the_first_sections_addresses_and_the_rest_follow() {
        let (text, later) = with_candidates(
            ANSWER,
            vec![
                candidate("udp", "192.168.1.9", "host", 0),
                candidate("udp", "192.168.1.9", "host", 1),
                candidate("tcp", "192.168.1.9", "host", 0),
                candidate("udp", "203.0.113.7", "srflx", 0),
            ],
        );
        assert_eq!(
            text,
            ANSWER.replace(
                "a=fmtp:97 apt=96\r\n",
                "a=fmtp:97 apt=96\r\n\
                 a=candidate:1 1 udp 9 203.0.113.7 5000 typ srflx\r\n\
                 a=candidate:1 1 udp 9 192.168.1.9 5000 typ host\r\n"
            )
        );
        assert_eq!(
            later,
            [
                candidate("udp", "192.168.1.9", "host", 1),
                candidate("tcp", "192.168.1.9", "host", 0),
            ],
            "what the description carries isn't sent again"
        );
        assert_eq!(with_candidates(ANSWER, vec![]), (ANSWER.into(), vec![]));

        // A computer with dozens of adapters sends a bounded description, the useful ones first.
        let many = (0..30)
            .map(|n| candidate("udp", &format!("10.0.0.{n}"), "host", 0))
            .chain([candidate("udp", "203.0.113.7", "srflx", 0)])
            .collect();
        let (text, later) = with_candidates(ANSWER, many);
        assert_eq!(text.matches("a=candidate:").count(), CARRIED);
        assert!(text.contains("203.0.113.7") && text.len() < ANSWER.len() + 1024);
        assert_eq!(later.len(), 31 - CARRIED);
        // Without a media section there is nowhere to put them.
        let all = vec![candidate("udp", "192.0.2.1", "host", 0)];
        assert_eq!(
            with_candidates("v=0\r\n", all.clone()),
            ("v=0\r\n".into(), all)
        );
    }

    #[tokio::test]
    async fn a_description_waits_for_the_outside_address_but_not_for_long() {
        use futures::FutureExt;
        let local = candidate("udp", "192.168.1.9", "host", 0);
        let outside = candidate("udp", "203.0.113.7", "srflx", 0);

        let gathering = Gathering::default();
        assert!(gathering.hold(local.clone()).is_none());
        assert!(
            gathering.take().now_or_never().is_none(),
            "a local address alone is worth a moment more"
        );
        assert!(gathering.hold(outside.clone()).is_none());
        assert_eq!(
            gathering.take().now_or_never(),
            Some(vec![local.clone(), outside])
        );
        // From then on candidates go by themselves, and a second description waits for none.
        assert_eq!(gathering.hold(local.clone()), Some(local.clone()));
        assert_eq!(gathering.take().now_or_never(), Some(vec![]));

        // A router that doesn't answer costs a moment, no more.
        let gathering = Gathering::default();
        gathering.hold(local.clone());
        let started = std::time::Instant::now();
        assert_eq!(gathering.take().await, [local]);
        assert!(started.elapsed() >= GATHER / 2);

        // Nothing more to come: no wait at all.
        let gathering = Gathering::default();
        gathering.finish();
        assert_eq!(gathering.take().now_or_never(), Some(vec![]));
    }
}
