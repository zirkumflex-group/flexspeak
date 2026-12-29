//! What is written in a line: links, mentions, tags, and TeamSpeak's own formatting taken out.

use std::borrow::Cow;
use std::ops::Range;

use super::{MAX_BYTES, MAX_RECEIVED};

/// Text as people read it: BBCode tags removed, their content kept, TeamSpeak's own and the
/// common forum ones other clients send (`[quote]`, `[code]`, `[table]` …). A link written
/// `[URL=address]label[/URL]` keeps both when they differ. A TeamSpeak link to a person or a
/// channel (`client://…`, `channelid://…`) shows as the name, as TeamSpeak's own clients show
/// it, never as its address. Tabs become spaces ([`untabbed`]), and other control characters
/// than line breaks are dropped.
pub fn plain(text: &str) -> String {
    plain_up_to(text, MAX_RECEIVED)
}

/// The same for a text that may be longer than a message.
pub fn plain_up_to(text: &str, limit: usize) -> String {
    const TAGS: [&str; 26] = [
        "b", "i", "u", "s", "url", "img", "color", "size", "center", "left", "right", "list", "*",
        "hr", "table", "tr", "th", "td", "quote", "code", "font", "ul", "ol", "li", "sub", "sup",
    ];
    let mut out = String::with_capacity(text.len().min(limit));
    // An open `[URL]` or `[URL=…]`: its address, empty when the label is the address, and
    // where the label starts.
    let mut address: Option<(String, usize)> = None;
    let mut rest = text;
    while let Some(open) = rest.find('[') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let Some(close) = after.find(']') else {
            out.push('[');
            rest = after;
            continue;
        };
        let inner = &after[..close];
        let (closing, body) = match inner.strip_prefix('/') {
            Some(body) => (true, body),
            None => (false, inner),
        };
        let (name, value) = body.split_once('=').unwrap_or((body, ""));
        if !TAGS.contains(&name.to_ascii_lowercase().as_str()) || (closing && !value.is_empty()) {
            out.push('[');
            rest = after;
            continue;
        }
        if name.eq_ignore_ascii_case("url") {
            if closing {
                if let Some((url, start)) = address.take() {
                    let label = out[start..].trim().to_owned();
                    let named = teamspeak_link(if url.is_empty() { &label } else { &url });
                    if let Some(named) = named {
                        // Its label, the name it was given, unless that is the address itself.
                        if label.is_empty() || label == url || url.is_empty() {
                            out.truncate(start);
                            out.push_str(&named);
                        }
                    } else if !url.is_empty() && label != url {
                        if !label.is_empty() {
                            out.push_str(" (");
                        }
                        out.push_str(&url);
                        if !label.is_empty() {
                            out.push(')');
                        }
                    }
                }
            } else {
                address = Some((value.trim_matches('"').to_owned(), out.len()));
            }
        }
        rest = &after[close + 1..];
    }
    out.push_str(rest);
    untabbed(&out)
        .chars()
        .filter(|c| *c == '\n' || !c.is_control())
        .take(limit)
        .collect::<String>()
        .trim()
        .to_owned()
}

/// As much of `text` as a message can hold.
pub fn fitting(text: &str) -> &str {
    &text[..text.floor_char_boundary(MAX_BYTES)]
}

/// `text` with each tab as four spaces: a chat line has no tab stops, and without them the
/// cells of a pasted table would run together and code would lose its indentation.
pub fn untabbed(text: &str) -> Cow<'_, str> {
    if text.contains('\t') {
        Cow::Owned(text.replace('\t', "    "))
    } else {
        Cow::Borrowed(text)
    }
}

/// Where the web addresses in `text` are, as byte ranges: those that start `http://` or
/// `https://`, and bare ones that start `www.`.
pub fn links(text: &str) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(at) = ["https://", "http://", "www."]
        .iter()
        .filter_map(|scheme| text[from..].find(scheme))
        .min()
    {
        let start = from + at;
        let bare = text[start..].starts_with("www.");
        // `www.` inside a word (`awww.`) or an address is no address of its own.
        if bare
            && text[..start]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_alphanumeric() || matches!(c, '.' | '/' | '@' | '-'))
        {
            from = start + 1;
            continue;
        }
        let mut end = text[start..]
            .find(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '[' | ']'))
            .map_or(text.len(), |length| start + length);
        // A full stop or bracket that ends the sentence isn't part of the address, but one
        // that closes a bracket inside it is (`…/wiki/Rust_(language)`).
        loop {
            let address = &text[start..end];
            let ends = match address.chars().next_back() {
                Some('.' | ',' | ';' | ':' | '!' | '?' | '\'') => true,
                Some(')') => address.matches(')').count() > address.matches('(').count(),
                _ => false,
            };
            if !ends {
                break;
            }
            end -= 1;
        }
        let address = &text[start..end];
        let whole = if bare {
            // A name after `www.` with a dot in it: `www.example.org`.
            address["www.".len()..]
                .split_once('.')
                .is_some_and(|(name, rest)| !name.is_empty() && !rest.is_empty())
        } else {
            address.contains("://") && end - start > "https://".len()
        };
        if whole {
            found.push(start..end);
        }
        from = end.max(start + 1);
    }
    found
}

/// Small words nicknames start with ("The Boss", "Der Kaiser"), which name nobody on their own:
/// articles and the like in the languages TeamSpeak is spoken in most. In lower case and without
/// apostrophes. A word that is as much a first name (Ben, Mia, Per) isn't one of them, but for
/// "don", which every "don't" would name.
#[rustfmt::skip]
const SMALL_WORDS: &[&str] = &[
    // English
    "the", "this", "that", "and", "for", "from", "with", "not", "you", "your", "our", "its",
    "his", "her", "are", "was", "who", "all", "one", "just", "only", "dont", "mrs", "sir",
    // German
    "der", "die", "das", "den", "dem", "des", "ein", "eine", "einer", "eines", "einem", "einen",
    "und", "oder", "von", "vom", "zum", "zur", "mit", "für", "auf", "aus", "ich", "bin", "ist",
    "nicht", "kein", "keine", "nur", "mein", "meine", "dein", "wir", "ihr", "sie", "wer",
    "wie", "herr", "frau",
    // French
    "les", "une", "mon", "mes", "ton", "son", "ses", "qui", "que", "pas", "est", "pour", "avec",
    "dans", "sur", "moi",
    // Spanish and Portuguese
    "los", "las", "una", "uno", "unos", "unas", "del", "con", "por", "para", "sin", "soy", "don",
    "uma", "uns", "umas", "dos", "com", "sem", "não", "nao", "sou", "meu", "minha",
    // Italian
    "gli", "dei", "della", "delle", "dello", "nel", "che", "non", "sono", "mio",
    // Dutch
    "het", "een", "van", "voor", "met", "mijn", "niet", "dit", "dat",
    // Polish
    "nie", "jest", "jak", "dla", "ten", "pan", "pani", "się",
    // Scandinavian
    "det", "ett", "och", "som", "med", "ikke",
];

/// Where `text` names someone called `name`, as byte ranges: the whole name, or its first
/// word when that has three letters or more ("Theo" for "Theo Brandt", "theo" for
/// "[TAG] theo", but "Boss" for "The Boss"), in any case, standing alone rather than inside a
/// longer word. A name with fewer than two letters or digits is never looked for.
pub fn mentions(text: &str, name: &str) -> Vec<Range<usize>> {
    let letters = |word: &str| word.chars().filter(|c| c.is_alphanumeric()).count();
    let name = name.trim();
    let mut wanted = Vec::with_capacity(2);
    if letters(name) >= 2 {
        wanted.push(name);
    }
    let small = |word: &str| {
        let letters = word.chars().filter(|c| c.is_alphanumeric());
        let word: String = letters.flat_map(char::to_lowercase).collect();
        SMALL_WORDS.contains(&word.as_str())
    };
    // A clan tag in brackets, or a word of symbols, is decoration rather than the name.
    let first = name
        .split_whitespace()
        .filter(|word| !word.starts_with(['[', '(', '{', '<', '|']))
        .map(|word| word.trim_matches(|c: char| !c.is_alphanumeric()))
        .find(|word| letters(word) >= 3 && !small(word));
    if let Some(first) = first
        && first != name
    {
        wanted.push(first);
    }
    let alone = |c: Option<char>| c.is_none_or(|c| !c.is_alphanumeric());
    let mut found: Vec<Range<usize>> = Vec::new();
    for word in wanted {
        for (at, _) in text.char_indices() {
            let Some(end) = match_at(text, at, word) else {
                continue;
            };
            if alone(text[..at].chars().next_back()) && alone(text[end..].chars().next()) {
                found.push(at..end);
            }
        }
    }
    found.sort_by_key(|range| (range.start, std::cmp::Reverse(range.end)));
    // The first word inside a whole-name match is the same mention.
    let mut kept: Vec<Range<usize>> = Vec::with_capacity(found.len());
    for range in found {
        if kept.last().is_none_or(|last| range.start >= last.end) {
            kept.push(range);
        }
    }
    kept
}

/// Where `word` ends if `text` holds it at byte `at`, ignoring case.
fn match_at(text: &str, at: usize, word: &str) -> Option<usize> {
    let mut rest = text[at..].char_indices();
    let mut end = at;
    for expected in word.chars() {
        let (offset, found) = rest.next()?;
        if !found.to_lowercase().eq(expected.to_lowercase()) {
            return None;
        }
        end = at + offset + found.len_utf8();
    }
    Some(end)
}

/// What a TeamSpeak link to a person or a channel reads as where it has no label: a person's
/// `client://<number>/<uid>~<name>` as the name in it, a channel's `channelid://<number>` as
/// "a channel". `None` for any other address.
fn teamspeak_link(address: &str) -> Option<String> {
    let (scheme, rest) = address.trim().split_once("://")?;
    if scheme.eq_ignore_ascii_case("channelid") {
        return Some("a channel".to_owned());
    }
    if !scheme.eq_ignore_ascii_case("client") {
        return None;
    }
    let name = rest
        .split_once('~')
        .map(|(_, name)| unescape(name))
        .unwrap_or_default();
    Some(match name.trim() {
        "" => "someone".to_owned(),
        name => name.to_owned(),
    })
}

/// `%XX` escapes in a link turned back into what they stand for, when that is text.
pub(crate) fn unescape(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let hex = (bytes[at] == b'%')
            .then(|| text.get(at + 1..at + 3))
            .flatten()
            .filter(|hex| hex.bytes().all(|byte| byte.is_ascii_hexdigit()))
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        match hex {
            Some(byte) => {
                out.push(byte);
                at += 3;
            }
            None => {
                out.push(bytes[at]);
                at += 1;
            }
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| text.to_owned())
}

/// What a link found by `links` opens: a bare `www.` address over https.
pub fn address(link: &str) -> String {
    if link.starts_with("www.") {
        format!("https://{link}")
    } else {
        link.to_owned()
    }
}

/// A message as it is sent: trimmed, cut to what a server takes, and its web addresses wrapped
/// in `[URL]` so TeamSpeak's own clients show them as links. `None` when nothing is left.
pub fn outgoing(text: &str) -> Option<String> {
    let text: String = untabbed(text)
        .chars()
        .filter(|c| *c == '\n' || !c.is_control())
        .collect();
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let mut out = String::with_capacity(text.len() + 16);
    let mut at = 0;
    for link in links(text)
        .into_iter()
        .filter(|link| !tagged(text, link.start))
    {
        out.push_str(&text[at..link.start]);
        out.push_str("[URL]");
        out.push_str(&text[link.clone()]);
        out.push_str("[/URL]");
        at = link.end;
    }
    out.push_str(&text[at..]);
    // Too long with the tags: send it plain, cut on a character boundary.
    if out.len() > MAX_BYTES {
        let mut end = MAX_BYTES.min(text.len());
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        out = text[..end].to_owned();
    }
    Some(out)
}

/// Whether an address at `start` is already written as BBCode: inside a tag (`[url=…]`), or
/// right after an opening `[url]` or `[img]`. Wrapping it again would break the tag.
pub(super) fn tagged(text: &str, start: usize) -> bool {
    let before = &text[..start];
    let tag = |piece: Option<&str>, name: &str| {
        piece.is_some_and(|piece| piece.eq_ignore_ascii_case(name))
    };
    if let Some(open) = before.rfind('[')
        && !before[open..].contains(']')
        && tag(before[open..].get(..4), "[url")
    {
        return true;
    }
    let tail = before.get(before.len().saturating_sub(5)..);
    tag(tail, "[url]") || tag(tail, "[img]")
}
