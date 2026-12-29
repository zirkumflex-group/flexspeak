//! What a stream is called, which ones are on offer or hidden, and why one can't be watched.

use rune::{El, row, text};

use super::super::theme::{Theme, ty};
use crate::App;
use crate::streaming::{self, publishing};

/// The channel you are in, and beside it on its baseline how many streams or people are there.
pub(super) fn channel_title(s: &App, t: &Theme, count: Option<String>) -> El {
    let mut title = row().key("stage-title").gap(10.0).min_w(0.0).shrink();
    if let Some(channel) = s.server().state.current.as_ref() {
        title = title.child(
            text(channel.title().to_owned())
                .font(ty::TITLE)
                .color(t.text)
                .truncate_fade()
                .min_w(0.0),
        );
    }
    title.children(count.map(|count| {
        text(count)
            .font(ty::SMALL)
            .color(t.muted)
            // On the name's baseline, not centred against its taller line.
            .self_end()
            .pb(2.0)
    }))
}

/// Streams in the channel that you aren't watching yet.
pub(super) fn unwatched(s: &App) -> Vec<&streaming::StreamInfo> {
    s.server()
        .streaming
        .catalog
        .iter()
        .filter(|stream| s.server().streaming.watching(&stream.id).is_none())
        .collect()
}

/// The streams you don't watch that get a box of their own: all you haven't put away, or none
/// while Hide streams you don't watch is on.
pub(super) fn offered(s: &App) -> Vec<&streaming::StreamInfo> {
    if s.stream_view.hide_unjoined {
        return Vec::new();
    }
    let mut offered = unwatched(s);
    offered.retain(|stream| !s.server().streaming.is_hidden(&stream.id));
    offered
}

/// The streams you put away one by one, those you watch first.
pub(super) fn hidden(s: &App) -> Vec<&streaming::StreamInfo> {
    let streaming = &s.server().streaming;
    let watched = streaming.watching.iter().map(|watch| &watch.stream);
    let mut hidden: Vec<_> = watched.collect();
    if !s.stream_view.hide_unjoined {
        hidden.extend(unwatched(s));
    }
    hidden.retain(|stream| streaming.is_hidden(&stream.id));
    hidden
}

/// The streams you don't watch that are hidden, each down to a button in the "Also live" row.
pub(super) fn tucked(s: &App) -> Vec<&streaming::StreamInfo> {
    if s.stream_view.hide_unjoined {
        unwatched(s)
    } else {
        Vec::new()
    }
}

/// What a stream calls itself where that says more than whose screen it is: not "Screen share",
/// and not "Mara's screen" beside Mara's name. Of "Mara's game" it is the "Game"; any other name
/// stays as it is written ("osu!"). A camera is worth a word, as somebody may run one beside their
/// screen.
fn own_name(stream: &streaming::StreamInfo, who: &str) -> Option<String> {
    let name = stream.name.trim();
    let theirs = name
        .strip_prefix(who)
        .and_then(|rest| rest.strip_prefix("'s ").or(rest.strip_prefix("\u{2019}s ")));
    let rest = theirs.unwrap_or(name).trim();
    let camera = rest.eq_ignore_ascii_case("camera");
    if (publishing::generic_name(rest) && !camera) || rest == who {
        return None;
    }
    if theirs.is_none() && !camera {
        return Some(rest.to_owned());
    }
    let mut letters = rest.chars();
    let first = letters.next()?;
    Some(first.to_uppercase().chain(letters).collect())
}

/// Whose stream it is, which is what it goes by everywhere, and what it calls itself where that
/// adds something.
pub(super) fn names(s: &App, stream: &streaming::StreamInfo) -> (String, Option<String>) {
    let who = publisher_name(s, stream.publisher);
    let own = own_name(stream, &who);
    (who, own)
}

/// A name and what adds to it, where both share a line.
pub(super) fn in_one_line((name, more): (String, Option<String>)) -> String {
    match more {
        Some(more) => format!("{name} · {more}"),
        None => name,
    }
}

pub(super) fn publisher_name(s: &App, id: u16) -> String {
    s.server()
        .state
        .current_members()
        .iter()
        .find(|member| member.id == id)
        .map_or_else(|| "Someone".to_owned(), |member| member.name.clone())
}

/// Why a stream can't be watched now.
pub(super) struct Blocked {
    /// In a few words, for where Watch would be.
    pub(super) words: String,
    pub(super) why: String,
}

/// Why Watch is unavailable for this stream, if it is.
pub(super) fn watch_blocked(
    s: &App,
    supported: bool,
    stream: &streaming::StreamInfo,
) -> Option<Blocked> {
    let (words, why) = if !supported || !streaming::AVAILABLE {
        let words = "Unavailable here".to_owned();
        (words.clone(), words)
    } else if stream.server_relayed {
        (
            "Can't be played yet".to_owned(),
            streaming::THROUGH_THE_SERVER.to_owned(),
        )
    } else if s.server().streaming.watched() >= streaming::MAX_WATCHES {
        (
            format!("{} streams at most", streaming::MAX_WATCHES),
            streaming::watching_the_most(),
        )
    } else {
        return None;
    };
    Some(Blocked { words, why })
}

/// A stream's or source's name, cut short so that what it stands on stays small.
pub(super) fn short(name: &str) -> String {
    const MAX: usize = 28;
    if name.chars().count() <= MAX {
        return name.to_owned();
    }
    let cut: String = name.chars().take(MAX - 1).collect();
    format!("{}…", cut.trim_end())
}
