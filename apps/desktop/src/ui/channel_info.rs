//! What there is to know about a channel besides who is in it: the tooltip of its row in the
//! tree, and About Channel, a page in its menu.

use rune::{El, PointerPress, ScrollSpec, col, icon, text};
use rune_kit::{Kit, MenuItem};

use super::menus::INSET;
use super::theme::{Theme, ty};
use super::{icons, members};
use crate::{App, chat, client};

/// About Channel is this wide whatever it says, so nothing moves aside as the description comes.
const PAGE: f32 = 336.0;
/// How much of a description shows before it scrolls.
const DESCRIPTION: f32 = 220.0;
/// How much of a topic a tooltip has.
const TOPIC: usize = 120;

/// Opens a channel's menu where it was right-clicked.
pub(super) fn open_menu(s: &mut App, id: u64, point: PointerPress) {
    s.ui.member_menu = None;
    s.ui.channel_about = false;
    s.ui.channel_menu = Some((id, point));
}

/// A channel's tooltip: the full name, which a long one loses on its row, a `note` of what it is
/// to you now, what it says of itself and how full it is, then what a click does.
pub(super) fn help(channel: &client::Channel, current: bool, note: Option<&str>) -> String {
    let mut lines = vec![channel.title().to_owned()];
    lines.extend(note.map(str::to_owned));
    if !channel.topic.is_empty() {
        lines.push(cut(&channel.topic, TOPIC));
    }
    if let Some(limit) = limit(channel) {
        let people = if limit == 1 { "person" } else { "people" };
        lines.push(if channel.members_visible {
            format!("{} of {limit} {people}", channel.members.len())
        } else {
            format!("Up to {limit} {people}")
        });
    }
    lines.push(hint(channel, current).to_owned());
    lines.join("\n")
}

/// What a click on a channel does, or why it does nothing.
pub(super) fn hint(channel: &client::Channel, current: bool) -> &'static str {
    // A hall everyone arrives in, say, or one so full that it never has room.
    let closed = channel.join_access == client::JoinAccess::Full && limit(channel).is_none();
    match channel.join_access.refusal() {
        _ if current => "Current channel",
        Some(refusal) if !closed => refusal,
        _ if closed || channel.spacer().is_some() => "You can't join this one yourself",
        _ if channel.has_password => "Click to join · a password will be requested",
        _ => "Click to join · right-click for options",
    }
}

/// How many people fit in. One for nobody at all, such as a heading, has nothing to tell.
fn limit(channel: &client::Channel) -> Option<u16> {
    channel.limit.filter(|limit| *limit > 0)
}

/// The start of some words, with "…" where they go on.
fn cut(words: &str, length: usize) -> String {
    match words.char_indices().nth(length) {
        Some((end, _)) => format!("{}…", words[..end].trim_end()),
        None => words.to_owned(),
    }
}

/// About Channel, in place of the channel menu's actions until Back: what the channel says of
/// itself, how full it is, and its description, which the server is asked for as this opens.
pub(super) fn about(
    s: &App,
    t: &Theme,
    k: &Kit,
    layer: &mut Vec<El>,
    channel: &client::Channel,
    point: PointerPress,
) {
    // Back is the page's only entry, and carries the name the menu is headed by.
    let mut k = k.clone();
    k.ty.ui_compact = ty::BODY_STRONG;
    let title = channel.title().to_owned();
    let mut facts = col()
        .key("channel-facts")
        .role("description-list")
        .items_stretch()
        .py(4.0);
    if !channel.topic.is_empty() {
        facts = facts.child(members::fact_words(t, "Topic", &channel.topic));
    }
    let password = if channel.has_password {
        "Needed"
    } else {
        "Not needed"
    };
    let facts = facts
        .child(members::fact_row(t, "People", Some(people(channel))))
        .child(members::fact_row(t, "Password", Some(password.into())));
    let menu = super::menus::at_pointer(s, "channel-menu", point, layer)
        .label(format!("About {title}"))
        .min_width(PAGE)
        .max_width(PAGE)
        .on_close(|s: &mut App| s.ui.channel_menu = None)
        .item(
            MenuItem::new(title)
                .key("channel-about-back")
                .a11y_label("Back")
                // The one place that has room for all of a long name.
                .wrap(true)
                .lead(icon(&icons::ARROW_LEFT, 14.0).color(t.muted))
                .on_select(|s: &mut App| s.ui.channel_about = false),
        )
        .separator()
        .custom(facts)
        .separator()
        .custom(description(s, t, &k, channel.id));
    let _ = menu.build(&k, layer);
}

fn people(channel: &client::Channel) -> String {
    let there = channel.members.len();
    match (limit(channel), channel.members_visible) {
        (Some(limit), true) => format!("{there} of {limit}"),
        (Some(limit), false) => format!("Up to {limit}"),
        (None, true) => there.to_string(),
        (None, false) => "You can't see them".to_owned(),
    }
}

/// The channel's description, or what became of asking for it.
fn description(s: &App, t: &Theme, k: &Kit, id: u64) -> El {
    use client::Description::{Denied, Failed, Text};
    let asked = s.server().description.as_ref();
    let note = match asked.filter(|(of, _)| *of == id).map(|(_, came)| came) {
        None => "Loading…",
        Some(Text(words)) if !words.is_empty() => return reading(t, k, words),
        Some(Text(_)) => "No description",
        Some(Denied) => "You don't have permission to see the description",
        Some(Failed) => "The description couldn't be loaded",
    };
    col()
        .key("channel-description")
        .w_full()
        .px(INSET)
        .py(6.0)
        .child(text(note).font(ty::BODY).color(t.muted).w_full().wrap())
}

/// The description itself: its web addresses open in the browser, and a long one scrolls.
fn reading(t: &Theme, k: &Kit, words: &str) -> El {
    let words = super::chat::linked(t, words.to_owned(), chat::links(words), Vec::new())
        .font(ty::BODY)
        .color(t.text)
        .wrap()
        .wrap_anywhere()
        .w_full()
        .selectable(true);
    k.scroll_bar(
        col()
            .key("channel-description")
            .w_full()
            .max_h(DESCRIPTION)
            .scroll(ScrollSpec {
                stick_bottom: false,
            })
            .scroll_edge_fade(12.0)
            .child(col().w_full().px(INSET).py(6.0).child(words)),
    )
}

/// A channel's description as it is read: the words the chat would show of its BBCode, without
/// its pictures, each item of a list and each row of a table on a line of its own.
pub fn readable(source: &str) -> String {
    /// What is in these stands on lines of its own.
    const BLOCKS: [&str; 12] = [
        "hr", "table", "tr", "list", "ul", "ol", "li", "center", "left", "right", "quote", "code",
    ];
    fn end_line(out: &mut String) {
        if !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
    }
    /// The line a tag ends in the source as a rule, which counts once.
    fn next_line(after: &str) -> &str {
        let line = after.strip_prefix("\r\n");
        line.or_else(|| after.strip_prefix('\n')).unwrap_or(after)
    }
    let mut out = String::with_capacity(source.len());
    let mut rest = source;
    while let Some(open) = rest.find('[') {
        out.push_str(&rest[..open]);
        rest = &rest[open..];
        let Some(close) = rest.find(']') else {
            break;
        };
        let (tag, after) = rest.split_at(close + 1);
        let name = tag[1..close].split('=').next().unwrap_or_default();
        let name = name.to_ascii_lowercase();
        rest = after;
        match name.as_str() {
            "img" => {
                let end = after.to_ascii_lowercase().find("[/img]");
                rest = end.map_or(after, |end| &after[end + "[/img]".len()..]);
            }
            "*" | "li" => {
                end_line(&mut out);
                out.push_str("• ");
                rest = after.trim_start_matches(' ');
            }
            "/td" | "/th" => {
                out.push(' ');
                rest = next_line(after);
            }
            name if BLOCKS.contains(&name.trim_start_matches('/')) => {
                end_line(&mut out);
                rest = next_line(after);
            }
            // Any other tag is the chat's to read.
            _ => out.push_str(tag),
        }
    }
    out.push_str(rest);
    let mut lines: Vec<&str> = Vec::new();
    let words = chat::plain_up_to(&out, usize::MAX);
    for line in words.lines().map(str::trim_end) {
        // What a picture or a table leaves behind is no reason for a gap.
        if !line.is_empty() || lines.last().is_some_and(|last| !last.is_empty()) {
            lines.push(line);
        }
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::{Channel, JoinAccess, Typed};

    fn channel(name: &str) -> Channel {
        Channel {
            id: 1,
            name: name.into(),
            join_access: JoinAccess::Allowed,
            members_visible: true,
            ..Channel::default()
        }
    }

    #[test]
    fn a_channels_tooltip_has_its_topic_and_how_full_it_is() {
        let mut raids = channel("Raids");
        assert_eq!(
            help(&raids, false, None),
            "Raids\nClick to join · right-click for options"
        );
        raids.topic = Typed("Wednesdays at 8".into());
        raids.limit = Some(5);
        raids.members = vec![client::Member::default(); 3];
        assert_eq!(
            help(&raids, false, Some("You're in one of its channels")),
            "Raids\nYou're in one of its channels\nWednesdays at 8\n3 of 5 people\n\
             Click to join · right-click for options"
        );
        raids.join_access = JoinAccess::Full;
        assert!(help(&raids, false, None).ends_with("3 of 5 people\nIt's full"));
        // Not who is in it, so not how many.
        raids.members_visible = false;
        raids.members.clear();
        assert!(help(&raids, false, None).contains("\nUp to 5 people\n"));
        raids.topic = Typed("word ".repeat(100));
        let topic = help(&raids, true, None);
        let topic = topic.lines().nth(1).unwrap();
        assert!(topic.ends_with("word…") && topic.chars().count() <= TOPIC + 1);

        // A channel for nobody isn't full of people.
        let mut heading = channel("Games");
        heading.limit = Some(0);
        heading.join_access = JoinAccess::Full;
        assert_eq!(
            help(&heading, false, None),
            "Games\nYou can't join this one yourself"
        );
    }

    #[test]
    fn a_description_reads_as_text_without_its_pictures() {
        assert_eq!(readable(""), "");
        assert_eq!(readable("[img]https://example.org/banner.png[/img]"), "");
        assert_eq!(
            readable(
                "[center][IMG]https://example.org/a.png[/IMG]\n[size=14][b]Raids[/b][/size]\
                 [/center]\n[hr]\nBring food.\r\n\r\n\r\n[list]\n[*]Tank\n[*] Healer\n[/list]\
                 See [url=https://example.org/plan]the plan[/url] or https://example.org"
            ),
            "Raids\nBring food.\n\n• Tank\n• Healer\n\
             See the plan (https://example.org/plan) or https://example.org"
        );
        let table = "[table]\n[tr]\n[td]Mon[/td]\n[td]20:00[/td]\n[/tr]\n[tr][td]Tue[/td]\
                     [td]21:00[/td][/tr]\n[/table]";
        assert_eq!(readable(table), "Mon 20:00\nTue 21:00");
        assert_eq!(
            readable("Healers:\n[ul][li]Kofi[/li]\n[li]Noor[/li][/ul]\n\nSee you"),
            "Healers:\n• Kofi\n• Noor\n\nSee you"
        );
        // Not a tag, and one that never ends.
        assert_eq!(readable("[EU] only, [soon"), "[EU] only, [soon");
        assert_eq!(
            readable("[img]https://example.org/a.png"),
            "https://example.org/a.png"
        );
        // Longer than a message can be.
        let rules = "Be kind. ".repeat(900);
        assert_eq!(readable(&rules), rules.trim_end());
    }
}
