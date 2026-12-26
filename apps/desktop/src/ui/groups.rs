//! The dialog for the groups somebody is in, opened from Manage in their menu. A server can have
//! two hundred of them, so those they are in stand first, the rest under the headings the server
//! files them by, and a search finds any of them. A tick applies straight away.

use rune::{El, col, el, icon, row, text};
use rune_kit::{Dialog, Kit};

use super::theme::{Theme, motion, size, ty};
use super::widgets::{
    Variant, button, choice_of_words, dialog_body, error_text, faint, field, muted, scroll_group,
    title_with,
};
use super::{GroupsTab, icons, send, settings};
use crate::client::{Group, Snapshot};
use crate::{App, GroupEditDraft, GroupMark, Message, lyl};

/// With more groups than this there is a field to search them.
const SEARCHED: usize = 12;
const ROW: f32 = 32.0;
const HEADING: f32 = 30.0;
/// The space over the first row and under the last of each part.
const PART: f32 = 4.0;
/// How tall the list gets before it scrolls.
const LIST: f32 = 440.0;

/// Whether these are too many to find one by looking.
pub fn searched(groups: &[Group]) -> bool {
    groups.len() > SEARCHED
}

/// Groups that stand together in the list.
#[derive(Debug, PartialEq, Eq)]
pub struct Part<'a> {
    pub title: Option<String>,
    pub groups: Vec<&'a Group>,
}

fn of(state: &Snapshot, tab: GroupsTab) -> &[Group] {
    match tab {
        GroupsTab::Server => &state.server_groups,
        GroupsTab::Channel => &state.channel_groups,
    }
}

/// The list as `query` narrows it: first the groups they were in as the dialog opened, so that
/// no row moves as it is ticked, then the others in the server's order. A word of the heading a
/// group stands under finds it as well.
pub fn parts<'a>(state: &'a Snapshot, draft: &GroupEditDraft, query: &str) -> Vec<Part<'a>> {
    let groups = of(state, draft.tab);
    let held = match draft.tab {
        GroupsTab::Server => &draft.held,
        GroupsTab::Channel => &draft.held_here,
    };
    // LiveYourLife has roles that are nothing but headings. Elsewhere one that looks like it may
    // be there to be given to people.
    let filed = draft.tab == GroupsTab::Server && lyl::is(state);
    let part = |title: Option<&str>| Part {
        title: title.map(str::to_owned),
        groups: Vec::new(),
    };
    let mut parts = vec![part(Some("Already in")), part(None)];
    for group in groups {
        if held.contains(&group.id) {
            if settings::matches(&group.name, query) {
                parts[0].groups.push(group);
            }
            continue;
        }
        if let Some(title) = lyl::title(&group.name).filter(|_| filed) {
            parts.push(part(Some(title)));
            continue;
        }
        let under = parts.last_mut().expect("two to begin with");
        let words = format!("{} {}", under.title.as_deref().unwrap_or(""), group.name);
        if settings::matches(&words, query) {
            under.groups.push(group);
        }
    }
    if !parts[0].groups.is_empty() {
        parts[1].title = Some("Other groups".into());
    }
    parts.retain(|part| !part.groups.is_empty());
    parts
}

/// The group Enter ticks: the only one the search leaves, or the only one called just that.
pub fn only(state: &Snapshot, draft: &GroupEditDraft) -> Option<u64> {
    let query = settings::plain(draft.query.trim());
    if query.is_empty() {
        return None;
    }
    let parts = parts(state, draft, &query);
    let found: Vec<_> = parts.iter().flat_map(|part| &part.groups).collect();
    if let [one] = found[..] {
        return Some(one.id);
    }
    let mut exact = (found.iter()).filter(|group| settings::plain(group.name.trim()) == query);
    let first = exact.next()?;
    exact.next().is_none().then_some(first.id)
}

/// The box before a group's name, or the ring where only one can be picked.
fn tick(t: &Theme, mark: GroupMark, one: bool) -> El {
    const SIDE: f32 = 16.0;
    let on = mark != GroupMark::Off;
    let inside = match (mark, one) {
        (GroupMark::Off, _) => None,
        (GroupMark::On, true) => Some(el().size(6.0, 6.0).radius(3.0).fill(t.on_accent)),
        (GroupMark::On, false) => Some(icon(&icons::CHECK, 12.0).color(t.on_accent)),
        (GroupMark::Mixed, _) => Some(el().size(8.0, 2.0).radius(1.0).fill(t.on_accent)),
    };
    el().size(SIDE, SIDE)
        .shrink_by(0.0)
        .center()
        .radius(if one { SIDE / 2.0 } else { 4.0 })
        .fill(if on { t.accent } else { t.recess })
        .border(1.0, if on { t.accent } else { t.faint.alpha(0.6) })
        .motion(motion::PRESS)
        .a11y_hidden()
        .children(inside)
}

fn group_row(s: &App, t: &Theme, draft: &GroupEditDraft, ids: &[u16], group: &Group) -> El {
    let id = group.id;
    let one = draft.tab == GroupsTab::Channel;
    let mark = if one {
        let picked = draft.channel_group.or_else(|| s.shared_channel_group(ids));
        if picked == Some(id) {
            GroupMark::On
        } else if picked.is_none() && draft.held_here.contains(&id) {
            GroupMark::Mixed
        } else {
            GroupMark::Off
        }
    } else {
        GroupMark::of(draft.wanted.get(&id).copied(), s.server_group_mark(ids, id))
    };
    let some = mark == GroupMark::Mixed;
    let line = row()
        .key(format!("group-{id}"))
        .role(if one { "radio" } else { "checkbox" })
        .label(if some {
            format!("{}, some of them", group.name)
        } else {
            group.name.clone()
        })
        .checked(mark == GroupMark::On)
        .w_full()
        .h(ROW)
        .px(size::CARD_PAD)
        .gap(10.0)
        .center_y()
        .child(tick(t, mark, one))
        .child(
            text(group.name.clone())
                .font(ty::BODY)
                .color(t.text)
                .truncate_fade()
                .grow(1.0)
                .min_w(0.0)
                .a11y_hidden(),
        )
        .children(some.then(|| faint(t, "Some").a11y_hidden()));
    if group.default && !one {
        return line
            .child(faint(t, "Automatic").a11y_hidden())
            .help("Everyone without another group is in this one")
            .aria_disabled(true)
            .dim(0.6);
    }
    line.focusable(true)
        .cursor(rune::Cursor::Pointer)
        .hover(t.wash(0.05))
        .press(t.wash(0.09))
        .focus_ring(2.0, -2.0, t.accent.alpha(0.7))
        .on_press(send(match draft.tab {
            GroupsTab::Server => Message::ToggleServerGroup(id),
            GroupsTab::Channel => Message::PickChannelGroup(id),
        }))
}

/// Where a channel group counts: one is held in a channel, not on the server.
fn place(s: &App, ids: &[u16]) -> String {
    let mut channels = ids.iter().map(|id| s.member_channel(*id));
    let first = channels.next().flatten();
    let named = first.filter(|first| channels.all(|channel| channel == Some(*first)));
    let mut all = s.server().state.channels.iter();
    match named.and_then(|id| all.find(|channel| channel.id == id)) {
        Some(channel) => format!("For the channel they're in: {}", channel.title()),
        None => "For the channel each of them is in".into(),
    }
}

pub fn dialog(s: &App, t: &Theme, k: &Kit, layer: &mut Vec<El>, draft: &GroupEditDraft) {
    let state = &s.server().state;
    let ids = draft.ids();
    let who = match draft.people.as_slice() {
        [one] => one.name.clone(),
        many => format!("{} people", many.len()),
    };
    let tabs = [
        ("Server Groups", GroupsTab::Server),
        ("Channel Group", GroupsTab::Channel),
    ];
    let shown = tabs.iter().position(|(_, tab)| *tab == draft.tab);
    let options = tabs.map(|(name, tab)| (name.to_owned(), Message::GroupsTab(tab)));
    let mut body = dialog_body();
    // Said by name, so nobody is given anything by surprise.
    if draft.people.len() > 1 {
        let names: Vec<_> = draft.people.iter().map(|one| one.name.as_str()).collect();
        body = body.child(muted(t, names.join(", ")).w_full());
    }
    body = body.child(
        choice_of_words(t, "groups-tab", "Which groups", options.into(), shown)
            .w_full()
            .shrink_by(0.0),
    );
    let groups = of(state, draft.tab);
    if searched(groups) {
        body = body.child(
            field(
                k,
                &s.ui.group_search,
                |s| &mut s.ui.group_search,
                "Search groups",
                Some(Message::GroupQuery),
                Some(Message::GroupSubmit),
            )
            .shrink_by(0.0),
        );
    }
    if draft.tab == GroupsTab::Channel {
        body = body.child(faint(t, place(s, &ids)).shrink_by(0.0));
    }
    let tall = |parts: &[Part]| -> f32 {
        let of = |part: &Part| {
            let heading = if part.title.is_some() { HEADING } else { PART };
            heading + part.groups.len() as f32 * ROW + PART
        };
        parts.iter().map(of).sum::<f32>() + parts.len() as f32
    };
    let found = parts(state, draft, &draft.query);
    // As tall as the whole list would be, so the dialog keeps its size while you type.
    let height = tall(&parts(state, draft, "")).clamp(ROW * 2.0, LIST);
    body =
        if found.is_empty() {
            let why = if !groups.is_empty() {
                "No group matches"
            } else if s.server().groups_hidden {
                "The server doesn't show its groups."
            } else {
                "Waiting for the server…"
            };
            body.child(
                row()
                    .key("groups-none")
                    .w_full()
                    .h(height)
                    .shrink()
                    .center()
                    .child(text(why).font(ty::BODY).color(t.muted)),
            )
        } else {
            let list =
                found.iter().map(|part| {
                    let title = part.title.as_ref().map(|title| {
                        row()
                            .h(HEADING)
                            .px(size::CARD_PAD)
                            .pt(6.0)
                            .center_y()
                            .child(
                                text(title.clone())
                                    .font(ty::SMALL_STRONG)
                                    .color(t.muted)
                                    .truncate(),
                            )
                    });
                    let over = if title.is_some() { 0.0 } else { PART };
                    col().w_full().pt(over).pb(PART).children(title).children(
                        (part.groups.iter()).map(|group| group_row(s, t, draft, &ids, group)),
                    )
                });
            body.child(scroll_group(t, k, "groups-list", list).h(height))
        };
    if let Some(problem) = &draft.problem {
        body = body.child(error_text(t, problem.clone()).w_full().shrink_by(0.0));
    }
    body = body.child(row().w_full().shrink_by(0.0).justify_end().child(button(
        t,
        "groups-done",
        "Done",
        None,
        Variant::Primary,
        Some(Message::CloseGroups),
    )));
    Dialog::new("groups", title_with(&format!("Groups of {who}")))
        .open(true)
        .fit()
        .width(420.0)
        .on_close(|s: &mut App| {
            let _ = s.update(Message::CloseGroups);
            s.sync_fields();
        })
        .child(body)
        .build(k, layer);
}

#[cfg(test)]
mod tests {
    use super::*;

    const LYL: &str = "434vwrnukODFTcJmqk7utCDpPdQ=";

    fn state(server_uid: &str) -> Snapshot {
        let group = |id: u64, name: &str| Group {
            id,
            name: name.into(),
            ..Default::default()
        };
        Snapshot {
            server_uid: server_uid.into(),
            server_groups: vec![
                group(1, "TS Bot"),
                group(2, "- - Polizei - -"),
                group(3, "Polizeirat"),
                group(4, "BKA"),
                group(5, "- -  Events  - -"),
                group(6, "BKA Veteran"),
            ],
            channel_groups: vec![group(7, "Leitung"), group(8, "Gast")],
            ..Default::default()
        }
    }

    fn shown(state: &Snapshot, draft: &GroupEditDraft, query: &str) -> Vec<(String, Vec<u64>)> {
        let ids = |part: &Part| part.groups.iter().map(|group| group.id).collect();
        (parts(state, draft, query).iter())
            .map(|part| (part.title.clone().unwrap_or_default(), ids(part)))
            .collect()
    }

    fn part(title: &str, ids: &[u64]) -> (String, Vec<u64>) {
        (title.into(), ids.to_vec())
    }

    #[test]
    fn what_they_are_in_comes_first_and_the_rest_under_its_headings() {
        let state = state(LYL);
        let mut draft = GroupEditDraft::default();
        let all = [
            part("", &[1]),
            part("Polizei", &[3, 4]),
            part("Events", &[6]),
        ];
        assert_eq!(shown(&state, &draft, ""), all, "no heading is a group");
        draft.held = [4, 6].into();
        let first = [
            part("Already in", &[4, 6]),
            part("Other groups", &[1]),
            part("Polizei", &[3]),
        ];
        assert_eq!(shown(&state, &draft, ""), first);
        // One who has a heading can lose it.
        draft.held = [2].into();
        assert_eq!(shown(&state, &draft, "")[0], part("Already in", &[2]));

        draft.tab = GroupsTab::Channel;
        draft.held_here = [8].into();
        let here = [part("Already in", &[8]), part("Other groups", &[7])];
        assert_eq!(shown(&state, &draft, ""), here);
    }

    /// Another server's groups may look like headings and mean something.
    #[test]
    fn only_a_server_known_for_them_has_headings() {
        let draft = GroupEditDraft::default();
        let all = [part("", &[1, 2, 3, 4, 5, 6])];
        assert_eq!(shown(&state("another"), &draft, ""), all);
    }

    #[test]
    fn a_search_finds_a_group_by_its_name_or_its_heading() {
        let state = state(LYL);
        let mut draft = GroupEditDraft::default();
        assert_eq!(
            shown(&state, &draft, "bka"),
            [part("Polizei", &[4]), part("Events", &[6])]
        );
        assert_eq!(shown(&state, &draft, "POLIZEI"), [part("Polizei", &[3, 4])]);
        assert_eq!(shown(&state, &draft, "feuerwehr"), []);
        // Enter takes the one that is meant, and none where it isn't clear.
        for (query, group) in [
            ("", None),
            ("  ", None),
            ("vet", Some(6)),
            ("bka", Some(4)),
            (" BKA ", Some(4)),
            ("polizei", None),
            ("feuerwehr", None),
        ] {
            draft.query = query.into();
            assert_eq!(only(&state, &draft), group, "{query:?}");
        }
    }
}
