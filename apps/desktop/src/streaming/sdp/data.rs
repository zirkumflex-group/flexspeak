//! The data section of a description, which carries what viewers draw on a share. It stays out
//! of the offer that travels, so an official client is offered what it always was: a line of our
//! own stands for it, which everybody else reads past. A Flexspeak viewer puts it back and
//! answers it, and for a viewer that didn't the publisher adds the refusal itself.

/// Stands for the section on its way, followed by the name (`mid`) the section has.
const MARK: &str = "a=x-flexspeak-draw:";

/// What every line of a transport starts with, which the sections of one connection share.
const TRANSPORT: [&str; 5] = [
    "a=ice-ufrag:",
    "a=ice-pwd:",
    "a=ice-options:",
    "a=fingerprint:",
    "a=setup:",
];

/// The line ending `sdp` uses.
fn ending(sdp: &str) -> &'static str {
    if sdp.contains("\r\n") { "\r\n" } else { "\n" }
}

fn text(lines: &[String], ending: &str) -> String {
    let mut text = lines.join(ending);
    text.push_str(ending);
    text
}

/// Where the section starting at `from` ends.
fn end_of(lines: &[&str], from: usize) -> usize {
    lines[from + 1..]
        .iter()
        .position(|line| line.starts_with("m="))
        .map_or(lines.len(), |next| from + 1 + next)
}

/// A section's name fits a line and a group's list of names.
fn is_name(mid: &str) -> bool {
    !mid.is_empty() && mid.len() <= 16 && mid.bytes().all(|byte| byte.is_ascii_alphanumeric())
}

/// `offer` as it travels, without its data section but saying that it has one, and that
/// section's name. `None` when it has none.
pub fn hidden(offer: &str) -> Option<(String, String)> {
    let lines: Vec<&str> = offer.lines().collect();
    let first = lines.iter().position(|line| line.starts_with("m="))?;
    let from = lines
        .iter()
        .position(|line| line.starts_with("m=application "))?;
    let end = end_of(&lines, from);
    let mid = lines[from..end]
        .iter()
        .find_map(|line| line.strip_prefix("a=mid:"))
        .filter(|mid| is_name(mid))?;
    let kept = lines.iter().enumerate().filter_map(|(n, line)| {
        if (from..end).contains(&n) {
            return None;
        }
        let Some(names) = line.strip_prefix("a=group:BUNDLE ") else {
            return Some((n, (*line).to_owned()));
        };
        let names: Vec<_> = names.split(' ').filter(|name| *name != mid).collect();
        Some((n, format!("a=group:BUNDLE {}", names.join(" "))))
    });
    let mut out = Vec::with_capacity(lines.len());
    for (n, line) in kept {
        // Before the first section, where a line is about the whole description.
        if n == first {
            out.push(format!("{MARK}{mid}"));
        }
        out.push(line);
    }
    // The data section came first, and nothing after it: there is no media to go with it.
    (first != from).then(|| (text(&out, ending(offer)), mid.to_owned()))
}

/// `offer` with the data section it says it has, which goes over the same connection as the
/// rest. `None` when it says nothing of one, or already has it.
pub fn shown(offer: &str) -> Option<String> {
    let mut lines: Vec<&str> = offer.lines().collect();
    let first = lines.iter().position(|line| line.starts_with("m="))?;
    let mark = lines[..first]
        .iter()
        .position(|line| line.starts_with(MARK))?;
    let mid = lines.remove(mark).strip_prefix(MARK).unwrap();
    let first = first - 1;
    if !is_name(mid) || lines.iter().any(|line| line.starts_with("m=application ")) {
        return None;
    }
    let mut section = vec![
        "m=application 9 UDP/DTLS/SCTP webrtc-datachannel".to_owned(),
        "c=IN IP4 0.0.0.0".to_owned(),
    ];
    section.extend(
        lines[first..end_of(&lines, first)]
            .iter()
            .filter(|line| TRANSPORT.iter().any(|kind| line.starts_with(kind)))
            .map(|line| (*line).to_owned()),
    );
    section.push(format!("a=mid:{mid}"));
    section.push("a=sctp-port:5000".to_owned());
    section.push("a=max-message-size:262144".to_owned());
    let mut out: Vec<String> = lines
        .iter()
        .map(|line| {
            if line.starts_with("a=group:BUNDLE ") {
                format!("{line} {mid}")
            } else {
                (*line).to_owned()
            }
        })
        .collect();
    out.append(&mut section);
    Some(text(&out, ending(offer)))
}

/// `answer` for an offer whose data section is called `mid`: one without a word about it, from
/// a viewer that never saw it, says no to it.
pub fn refused(answer: &str, mid: &str) -> String {
    if answer
        .lines()
        .any(|line| line.starts_with("m=application "))
    {
        return answer.to_owned();
    }
    let mut lines: Vec<String> = answer.lines().map(str::to_owned).collect();
    lines.push("m=application 0 UDP/DTLS/SCTP webrtc-datachannel".to_owned());
    lines.push("c=IN IP4 0.0.0.0".to_owned());
    lines.push(format!("a=mid:{mid}"));
    text(&lines, ending(answer))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An offer as libwebrtc writes it, cut down to what matters here.
    const OFFER: &str = "v=0\r\no=- 5 2 IN IP4 127.0.0.1\r\ns=-\r\nt=0 0\r\n\
        a=group:BUNDLE 0 1 2\r\na=extmap-allow-mixed\r\na=msid-semantic: WMS screen-share\r\n\
        m=video 9 UDP/TLS/RTP/SAVPF 96\r\nc=IN IP4 0.0.0.0\r\na=ice-ufrag:Ab3/\r\n\
        a=ice-pwd:pass+word\r\na=ice-options:trickle\r\na=fingerprint:sha-256 AA:BB\r\n\
        a=setup:actpass\r\na=mid:0\r\na=sendonly\r\na=rtpmap:96 VP8/90000\r\n\
        m=audio 9 UDP/TLS/RTP/SAVPF 111\r\nc=IN IP4 0.0.0.0\r\na=mid:1\r\na=sendonly\r\n\
        m=application 9 UDP/DTLS/SCTP webrtc-datachannel\r\nc=IN IP4 0.0.0.0\r\n\
        a=ice-ufrag:Ab3/\r\na=ice-pwd:pass+word\r\na=ice-options:trickle\r\n\
        a=fingerprint:sha-256 AA:BB\r\na=setup:actpass\r\na=mid:2\r\na=sctp-port:5000\r\n\
        a=max-message-size:262144\r\n";

    #[test]
    fn an_offer_travels_without_its_data_section_and_gets_it_back() {
        let (wire, mid) = hidden(OFFER).unwrap();
        assert_eq!(mid, "2");
        assert!(!wire.contains("application"), "{wire}");
        assert!(wire.contains("a=group:BUNDLE 0 1\r\n"));
        assert!(
            wire.contains("WMS screen-share\r\na=x-flexspeak-draw:2\r\nm=video "),
            "the line is about the whole description: {wire}"
        );
        // One line more and one name fewer is all that changed.
        let plain = OFFER[..OFFER.find("m=application").unwrap()].replace("0 1 2", "0 1");
        assert_eq!(wire.replace("a=x-flexspeak-draw:2\r\n", ""), plain);
        assert_eq!(
            shown(&wire).unwrap(),
            OFFER,
            "as the publisher's end has it"
        );
        assert_eq!(hidden(&wire), None, "nothing left to hide");
    }

    #[test]
    fn a_section_put_back_keeps_the_addresses_the_offer_carries() {
        let (wire, _) = hidden(OFFER).unwrap();
        let wire = wire.replace(
            "a=rtpmap:96 VP8/90000\r\n",
            "a=rtpmap:96 VP8/90000\r\na=candidate:1 1 udp 9 192.0.2.1 5000 typ host\r\n",
        );
        let offer = shown(&wire).unwrap();
        assert_eq!(offer.matches("a=candidate:").count(), 1);
        assert_eq!(offer.matches("a=ice-ufrag:").count(), 2);
    }

    #[test]
    fn a_viewer_that_never_saw_the_section_refuses_it() {
        let answer = "v=0\r\na=group:BUNDLE 0 1\r\nm=video 9 X 96\r\na=mid:0\r\n\
            m=audio 9 X 111\r\na=mid:1\r\n";
        let said = refused(answer, "2");
        assert_eq!(
            said,
            format!(
                "{answer}m=application 0 UDP/DTLS/SCTP webrtc-datachannel\r\n\
                 c=IN IP4 0.0.0.0\r\na=mid:2\r\n"
            )
        );
        assert_eq!(refused(&said, "2"), said, "one that did answers itself");
        // Bare line feeds and no last one, as another client may write it.
        assert_eq!(
            refused("v=0\nm=video 9 X 96", "data"),
            "v=0\nm=video 9 X 96\nm=application 0 UDP/DTLS/SCTP webrtc-datachannel\n\
             c=IN IP4 0.0.0.0\na=mid:data\n"
        );
    }

    #[test]
    fn what_has_no_such_section_stays_as_it_was() {
        let plain = "v=0\r\na=group:BUNDLE 0\r\nm=video 9 X 96\r\na=mid:0\r\n";
        for other in ["", "nonsense", "v=0\r\n", plain] {
            assert_eq!(hidden(other), None, "{other}");
            assert_eq!(shown(other), None, "{other}");
        }
        // A name that could write lines of its own, and one that isn't there.
        for name in ["", "a b", "2\ta=x", &"9".repeat(17)] {
            let marked = plain.replace("m=video", &format!("{MARK}{name}\r\nm=video"));
            assert_eq!(shown(&marked), None, "{name}");
        }
        // The line counts for the whole description only.
        let inside = format!("{plain}{MARK}2\r\n");
        assert_eq!(shown(&inside), None);
        // Data alone is no share.
        let alone = "v=0\r\nm=application 9 UDP/DTLS/SCTP webrtc-datachannel\r\na=mid:0\r\n";
        assert_eq!(hidden(alone), None);
    }
}
