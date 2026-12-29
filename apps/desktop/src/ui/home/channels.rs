//! The channel list: which rows it has, and joining, folding and dropping on them.

use rune::{El, PointerPress, Transition, Tx, col, el, icon, row, text};

use super::super::dispatch::send;
use super::super::sections::{self, Gap, Line, Look, Shown};
use super::super::theme::{Theme, motion, radius, size, ty};
use super::super::{channel_info, icons, members, streams};
use super::headings::{
    DENSE_SECTION, DIGIT, Hall, NUMBER_PAD, channel_run, heading_row, numbered_rooms, plain,
    rule_row, section_heading, space_above, spacer_row, unseen,
};
use super::member_rows::{Place, Whisper, beside, member_row, private_unread, whisper_mark};
use super::sidebar::{WORDS, chevron};
use crate::{App, Message, client, usage};

/// How far a channel's subchannels and its people step in: one level, so both line up below it.
pub(super) const CHANNEL_INDENT: f32 = 14.0;

/// The glyph that leads a name in the tree, and the gap after it: a channel's speaker, or
/// someone's voice dot.
pub(super) const TREE_GLYPH: f32 = 15.0;

pub(super) const TREE_GLYPH_GAP: f32 = 6.0;

/// What a lit row of the tree keeps clear of the sidebar's edges. It reaches past the buttons
/// below on both sides, so what the row holds can stand level with them.
pub const ROW_EDGE: f32 = 6.0;

/// The column before a channel's glyph, for the chevron that folds it. As wide as it can be with
/// the names under the server's, in the title bar.
pub const FOLD: f32 = WORDS - ROW_EDGE - TREE_GLYPH - TREE_GLYPH_GAP;

/// What a row keeps clear inside its right edge, so it ends level with the buttons below.
pub(super) const ROW_END: f32 = size::EDGE - ROW_EDGE;

/// The extra space around a channel whose people show, on top of the tree's own gap, so they
/// sit closer to it than to the channel after them. Empty channels follow one another evenly.
pub(super) const CHANNEL_GAP: f32 = 6.0;

/// The space before a section of a large server's tree, in place of the lines and empty spacers
/// the server parts them with.
pub(super) const SECTION_GAP: f32 = 14.0;

/// A label and an empty channel in such a tree: lower than a row with someone in it, so a
/// hundred of them stay a background to those.
pub(super) const QUIET_ROW: f32 = 24.0;

/// Between two channels of the tree.
pub(super) const TREE_GAP: f32 = 2.0;

/// Where the rows of a tree stand, and how tall they are.
pub(super) struct Grid {
    /// A channel's row, that of one nobody is in, and a person's.
    room: f32,
    pub(super) quiet: f32,
    person: f32,
    /// Between the rows of a channel and its people.
    gap: f32,
    /// Where what a channel's row holds starts.
    start: f32,
    /// How far a channel in another one steps in, and how far its people do.
    step: f32,
    people: f32,
}

const LOOSE: Grid = Grid {
    room: size::TREE_ROW,
    quiet: QUIET_ROW,
    person: size::TREE_ROW,
    gap: 2.0,
    start: FOLD,
    step: CHANNEL_INDENT,
    people: CHANNEL_INDENT,
};

/// A steady tree (`sections::Tree`) has a row for each of its hundreds of channels, so they stand
/// closer, with no column for a speaker. A channel takes 24 points, the tree's own gap with it, as
/// everyone in it does: who comes or goes moves the rest by one row, whatever else is there.
pub(super) const DENSE: Grid = Grid {
    room: 22.0,
    quiet: 22.0,
    person: 24.0,
    gap: 0.0,
    start: 14.0,
    step: 12.0,
    people: 0.0,
};

impl Grid {
    /// Where a channel starts that is so many levels in.
    pub(super) fn at(&self, level: usize) -> f32 {
        self.start + level.min(8) as f32 * self.step
    }
}

/// What all rows of the channel tree are drawn from, beside the app itself.
pub(super) struct Drawing {
    tree: sections::Tree,
    grid: &'static Grid,
    /// The channels and the people a whisper going on reaches.
    pub(super) reach: (Vec<u64>, Vec<u16>),
    /// You are whispering to someone on this server.
    whispering: bool,
    /// A channel whose people the server doesn't show you says so. In a steady tree it doesn't
    /// while you chose to see only your own channel's: hundreds would, and the button beside the
    /// server's name does.
    pub(super) says_unseen: bool,
    /// Stands for all the groups there are. The tooltips name people's, which can come after the
    /// people do.
    groups: u64,
}

/// How many rows a server's tree has, with everyone in it.
pub fn tree_rows(server: &crate::ServerSession, tree: &sections::Tree) -> usize {
    let people = |place: usize| {
        let channel = &server.state.channels[place];
        let folded = server.collapsed_channels.contains(&channel.id);
        if folded { 0 } else { channel.members.len() }
    };
    let rows = tree.lines.iter().map(|line| match line {
        // Whoever is in a heading there follows in a line of their own.
        Line::Channel {
            look: Look::Heading(_),
            ..
        } if tree.steady => 1,
        Line::Channel { place, .. } => 1 + people(*place),
        Line::People { place, .. } => people(*place),
        Line::Run { .. } | Line::Rule { .. } => 1,
    });
    rows.sum()
}

/// Everybody whose row the tree shows, in its order.
pub fn people_shown(server: &crate::ServerSession) -> Vec<u16> {
    let channels = &server.state.channels;
    let tree = server.tree(server.sees_everyone());
    let mut shown = Vec::new();
    for line in &tree.lines {
        let place = match line {
            // Whoever is in a heading there follows in a line of their own.
            Line::Channel {
                look: Look::Heading(_),
                ..
            } if tree.steady => continue,
            Line::Channel { place, .. } | Line::People { place, .. } => *place,
            Line::Run { .. } | Line::Rule { .. } => continue,
        };
        let channel = &channels[place];
        let folded = server.collapsed_channels.contains(&channel.id);
        if !folded || channel.spacer().is_some() {
            shown.extend(channel.members.iter().map(|member| member.id));
        }
    }
    shown
}

pub(super) fn channel_tree(s: &App, t: &Theme) -> El {
    let server = s.server();
    let channels = &server.state.channels;
    let tree = server.tree(server.sees_everyone());
    s.ui.tree.drawn(tree_rows(server, &tree));
    let drawing = Drawing {
        grid: if tree.steady { &DENSE } else { &LOOSE },
        reach: s.whisper_reach().unwrap_or_default(),
        whispering: s.whispering_here(),
        says_unseen: !tree.steady || server.sees_everyone(),
        groups: {
            use std::hash::{DefaultHasher, Hash, Hasher};
            let mut hasher = DefaultHasher::new();
            (&server.state.server_groups, &server.state.channel_groups).hash(&mut hasher);
            hasher.finish()
        },
        tree,
    };
    let mut rows = col().key("channels").w_full().gap(TREE_GAP);
    // The rows of a steady tree's section are a column of their own: its heading stays at the top
    // for as long as there is something of that left.
    let mut section: Option<El> = None;
    for line in &drawing.tree.lines {
        let row = match line {
            Line::Channel {
                place,
                look: Look::Heading(_),
                gap,
                ..
            } if drawing.tree.steady => {
                rows = rows.children(section.take());
                let id = channels[*place].id;
                let above = if *gap == Gap::None {
                    0.0
                } else {
                    DENSE_SECTION
                };
                section = Some(steady_rows(format!("section-{id}")).gap(TREE_GAP).mt(above));
                channel_rows(s, t, &drawing, line)
            }
            Line::Channel { .. } | Line::People { .. } => channel_rows(s, t, &drawing, line),
            Line::Run { .. } if drawing.tree.steady => numbered_rooms(s, t, &drawing, line),
            Line::Run {
                name,
                numbers,
                step,
                gap,
            } => channel_run(s, t, name, numbers, *step, *gap, &drawing.reach.0),
            Line::Rule { words } => {
                rows = rows.children(section.take()).child(rule_row(t, words));
                continue;
            }
        };
        match section.take() {
            Some(rows) => section = Some(rows.child(row)),
            None => rows = rows.child(row),
        }
    }
    // One stop for Tab, with the arrow keys from row to row in it: the log and your voice come
    // right after it. A stream you point at still has Up and Down for its sound first.
    rows.children(section)
        .focus_group()
        .focus_group_axis(rune::FocusGroupAxis::Vertical)
        .focus_group_wrap(false)
        .focus_group_memory(true)
        .on_key_preview(|s: &mut App, key: &rune::KeyEvent, tx: &mut Tx| {
            // A name being typed on your row has its letters to itself.
            s.server().passing_name.is_none() && streams::sound_key(s, key, tx)
        })
}

/// Rows of a steady tree. They glide to a new place without swinging past it, as Rune's own
/// spring for that does.
pub(super) fn steady_rows(key: String) -> El {
    col().key(key).w_full().motion(motion::QUICK)
}

/// A channel with the people in it. Of one that is a number or a label further up, the people.
fn channel_rows(s: &App, t: &Theme, drawing: &Drawing, line: &Line) -> El {
    let (index, look, level, gap, number) = match line {
        Line::Channel {
            place,
            look,
            step,
            gap,
        } => (*place, Some(*look), *step, *gap, ""),
        Line::People {
            place,
            number,
            step,
        } => (*place, None, *step, Gap::None, number.as_str()),
        Line::Run { .. } | Line::Rule { .. } => return el(),
    };
    let channels = &s.server().state.channels;
    let (grid, reach, steady) = (drawing.grid, &drawing.reach, drawing.tree.steady);
    let channel = &channels[index];
    // A spacer has nothing to unfold it with, so it never hides what is under it.
    let spacer = channel.spacer();
    let collapsed = spacer.is_none() && s.server().collapsed_channels.contains(&channel.id);
    // Folded, it stands for the channels in it as well, and for the people in those.
    let inner: &[client::Channel] = if collapsed {
        sections::within(channels, index)
    } else {
        &[]
    };
    let held = || std::iter::once(channel).chain(inner);
    let among = |ids: &dyn Fn(u16) -> bool| -> Vec<u16> {
        let people = held().flat_map(|channel| &channel.members);
        people.map(|m| m.id).filter(|id| ids(*id)).collect()
    };
    let whisper = Whisper {
        channel: reach.0.contains(&channel.id),
        hearing: among(&|id| reach.1.contains(&id)),
        to_you: among(&|id| s.server().whisperers.contains(&id)),
        yours: drawing.whispering && channel.members.iter().any(|member| member.is_self),
    };
    // Only a channel with people or subchannels under it has anything to fold away.
    let foldable = !channel.members.is_empty()
        || channels
            .get(index + 1)
            .is_some_and(|next| next.depth > channel.depth);
    let foldable = foldable && spacer.is_none();
    let people = !collapsed && !channel.members.is_empty();
    let yours = s.server().state.current.as_ref().map(|value| value.id);
    let current = yours == Some(channel.id);
    // How many are in it, and whether you are: in the row's own channel, or folded into it.
    let count: usize = held().map(|channel| channel.members.len()).sum();
    let inside = held().any(|channel| yours == Some(channel.id));
    let member_versions: Vec<_> = channel
        .members
        .iter()
        .map(|member| {
            // Elsewhere the reading is one fixed sentence: nothing to compare, or allocate.
            let (health, detail) = if current {
                s.member_health(member, current)
            } else {
                (usage::Health::Unknown, String::new())
            };
            (
                health as u8,
                detail,
                s.server().talking.contains(&member.id),
                s.server().selected_members.contains(&member.id),
                member.is_self && s.ui.found_me,
                s.ui.drag
                    .as_ref()
                    .is_some_and(|drag| drag.ids.contains(&member.id)),
                s.is_streaming(member),
                (
                    s.user_audio(&member.uid).muted,
                    s.contacts.standing(&member.uid),
                ),
                // The row's tooltip names the volume you set.
                s.user_audio(&member.uid).volume_percent,
                private_unread(s, member),
                // The tooltip names the roles, the row has the pictures that are here.
                (
                    s.server().role_icons.of(member).to_vec(),
                    s.server().role_icons.drawn(member).count(),
                ),
                beside(s, member),
            )
        })
        .collect();
    // The field on your row is drawn anew each time: its caret is no part of what is compared.
    let typing = current && s.server().passing_name.is_some();
    let typing = typing.then(|| {
        s.ui.tree
            .typed
            .replace(s.ui.tree.typed.get().wrapping_add(1))
    });
    let can_join = s.server().can_request_join_channel(s.loopback, channel);
    let unseen_here = drawing.says_unseen && !channel.members_visible;
    let shown = drawing.tree.names.get(&channel.id);
    let title = shown.map_or(channel.title(), |shown| &shown.name);
    let note = shown.filter(|_| steady).map_or("", |shown| {
        note_beside(title, &shown.note, room_at(s, level))
    });
    // Its people have a place of their own where they stand apart from its name or number.
    let apart = look.is_none().then(|| format!("people-{}", channel.id));
    let key = format!("channel-{}", channel.id);
    rune::memo(
        // The memo keys what it returns, so its id is the row's own key.
        apart.clone().unwrap_or_else(|| key.clone()),
        (
            channel,
            (collapsed, foldable, look, level, gap, (shown, note), count),
            (current, inside, drawing.groups, steady, number, unseen_here),
            (member_versions, typing),
            t,
            can_join,
            s.server().stopping,
            s.server().connected,
            s.loopback,
            s.server().deafened,
            (
                s.loopback || s.server().microphone_on(),
                s.blocked_here(),
                s.lacking_here(),
            ),
            (
                s.ui.drag.as_ref().and_then(|drag| drag.target),
                whisper.clone(),
            ),
        ),
        || {
            // Every row runs the tree's full width, so its highlight does too; only what it
            // holds steps in.
            let start = grid.at(level);
            let busy = inside || count > 0;
            let mut node = if steady {
                steady_rows(key.clone())
            } else {
                col().key(key.clone()).w_full()
            };
            node = node.gap(grid.gap).mt(space_above(gap));
            if steady && busy {
                // Among a hundred empty rows, one with people is a block with them.
                node = node.radius(radius::ROW).fill(if inside {
                    t.accent.alpha(0.11)
                } else {
                    t.wash(0.045)
                });
            }
            let hint = {
                let below = (inside && !current).then_some("You're in one of its channels");
                channel_info::help(channel, current, below)
            };
            let joinable = (!s.server().stopping && current) || can_join;
            // Where people are reads first: an empty channel steps back, one you can't join
            // further still.
            let ink = if inside {
                t.accent
            } else if !joinable && (spacer.is_none() || count == 0) {
                t.faint
            } else if count == 0 {
                t.muted
            } else {
                t.text
            };
            // Without a row of its own over them, the gap before them comes out of the first.
            let first = if look.is_some() {
                grid.person
            } else {
                grid.person - TREE_GAP
            };
            // Its number has a column of its own before them.
            let column = if number.is_empty() {
                0.0
            } else {
                (number.len() as f32 * DIGIT + 4.0).max(20.0)
            };
            let members = people.then(|| {
                let mut members = col()
                    .key("members")
                    .w_full()
                    .gap(grid.gap)
                    .transition(Transition::opacity());
                for (at, member) in channel.members.iter().enumerate() {
                    let place = Place {
                        glyph: start + grid.people + column,
                        height: if at == 0 { first } else { grid.person },
                        apart: steady && !current,
                    };
                    let row = member_row(s, t, member, current, &place, &whisper);
                    let mut row = if member.is_self && s.server().passing_name.is_some() {
                        row
                    } else {
                        members::interactive(s, t, member, row)
                    };
                    if member.is_self {
                        let id = channel.id;
                        let seen = move |s: &mut App, on, tx: &mut Tx| {
                            s.ui.tree.sees_you(id, on);
                            tx.live_only();
                        };
                        // A row that is gone says nothing more of itself.
                        row = row
                            .on_visible(seen)
                            .on_unmount(move |s, tx| seen(s, false, tx));
                    }
                    members = members.child(row);
                }
                members
            });
            match (look, &spacer) {
                (None, _) => {
                    let number = (!number.is_empty()).then(|| {
                        let cell = row()
                            .key("name")
                            .role("button")
                            .label(channel.title().to_owned())
                            .help(hint)
                            .absolute(start - NUMBER_PAD, 0.0)
                            .size(column + NUMBER_PAD, first)
                            .pl(NUMBER_PAD)
                            .center_y()
                            .radius(radius::ROW)
                            .child(
                                text(number.to_owned())
                                    .font(ty::RUN_NUMBER_STRONG)
                                    .color(ink)
                                    .a11y_hidden(),
                            );
                        // The keyboard has the number itself, further up.
                        channel_presses(s, t, channel, cell, joinable, 0.05).focusable(false)
                    });
                    let people = steady_rows(apart.unwrap_or_default());
                    return people.child(node.children(members).children(number));
                }
                (Some(Look::Spacer), Some(spacer)) => {
                    return node
                        .child(spacer_row(t, channel, spacer, current, whisper.channel))
                        .children(members);
                }
                (Some(Look::Heading(head)), _) => {
                    let hall = match (current, channel.members.is_empty()) {
                        (true, _) => Hall::Yours,
                        (_, false) => Hall::Used,
                        _ => Hall::Empty,
                    };
                    let own = || Shown::from(plain(channel.title()));
                    let shown = shown.cloned().unwrap_or_else(own);
                    if steady {
                        let heading = section_heading(t, &shown, hall, whisper.channel);
                        // On the sidebar's own ground, or what scrolls under it would show. None of
                        // that gets its presses either.
                        return steady_rows(key)
                            .fill(t.canvas)
                            .sticky_top(0.0)
                            .on_press(|_: &mut App| {})
                            .child(heading);
                    }
                    let id = channel.id;
                    let heading = heading_row(t, id, &shown.name, hall, head, whisper.channel);
                    return node.child(heading).children(members);
                }
                _ => {}
            }
            let quiet = if steady {
                !busy
            } else {
                look == Some(Look::Quiet)
            };
            // Weight says the same in a second voice: yours strongest, then one with people
            // in it, then an empty one, so the server above stays the only heading.
            let weight = if quiet {
                ty::BODY
            } else if inside || steady {
                ty::TREE_STRONG
            } else if count == 0 {
                ty::TREE
            } else {
                ty::TREE_MEDIUM
            };
            let height = if quiet { grid.quiet } else { grid.room };
            let lock = |size| icon(&icons::LOCK, size).color(t.faint).a11y_hidden();
            let mut name = row()
                .key("name")
                .role("button")
                .label(channel.title().to_owned())
                .help(hint)
                .w_full()
                .h(height)
                .pl(start)
                .pr(ROW_END)
                .gap(TREE_GLYPH_GAP)
                .center_y()
                .radius(radius::ROW)
                .motion(motion::QUICK);
            if !steady {
                name = name.child(if quiet && !channel.has_password {
                    // A hundred speakers say nothing; the names keep their column.
                    el().w(TREE_GLYPH)
                } else {
                    icon(
                        if channel.has_password {
                            &icons::LOCK
                        } else {
                            &icons::VOLUME
                        },
                        TREE_GLYPH,
                    )
                    .color(if inside { t.accent } else { t.faint })
                    .a11y_hidden()
                });
            }
            name = name.child(
                text(title.to_owned())
                    .font(weight)
                    .color(ink)
                    .truncate_fade()
                    .grow(1.0)
                    .min_w(0.0)
                    .a11y_hidden(),
            );
            if steady {
                name = name
                    .children((!note.is_empty()).then(|| {
                        text(note.to_owned())
                            .font(ty::CAPTION)
                            .color(t.faint)
                            .shrink_by(0.0)
                            .a11y_hidden()
                    }))
                    .children(channel.has_password.then(|| lock(LOCK)));
            }
            if unseen_here {
                name = name.child(unseen(t));
            }
            // Folded, it still says how many people it holds.
            if collapsed && count > 0 {
                let people = if count == 1 { "person" } else { "people" };
                let place = if count == channel.members.len() {
                    "in this channel"
                } else {
                    "in here and its channels"
                };
                name = name.child(
                    text(count.to_string())
                        .font(ty::NUMERIC)
                        .color(if inside { t.accent } else { t.muted })
                        .help(format!("{count} {people} {place}"))
                        .label(format!("{count} {people}")),
                );
            }
            // The people's own marks are folded away with them.
            if whisper.channel || (collapsed && !whisper.hearing.is_empty()) {
                name = name.child(whisper_mark(t, &icons::EAR, "Hears your whisper"));
            }
            if collapsed && !whisper.to_you.is_empty() {
                name = name.child(whisper_mark(
                    t,
                    &icons::WHISPER,
                    "Someone here whispers to you",
                ));
            }
            if dropping(s, channel.id) {
                name = name
                    .fill(t.accent.alpha(0.24))
                    .border(1.0, t.accent.alpha(0.6));
            } else if whisper.channel {
                name = name.fill(t.private.alpha(0.14));
            } else if current && !steady {
                name = name.fill(t.accent.alpha(0.11));
            }
            if spacer.is_none() {
                name = channel_presses(s, t, channel, name, joinable, 0.05);
            }
            // Over the row's leading edge, so the row is one piece; nothing on a channel with
            // nothing to fold. It takes presses from the margin before it as well: a press
            // that misses it joins the channel. A steady tree says only what you folded there:
            // the channel's menu does that.
            let disclosure = (foldable && (collapsed || !steady)).then(|| {
                el().key("disclosure")
                    .role("button")
                    .label(if collapsed {
                        "Expand channel"
                    } else {
                        "Collapse channel"
                    })
                    .expanded(!collapsed)
                    .absolute(start - grid.start - ROW_EDGE, 0.0)
                    .size(ROW_EDGE + grid.start, height)
                    .pl(ROW_EDGE)
                    .center()
                    .radius(6.0)
                    .focusable(true)
                    .cursor(rune::Cursor::Pointer)
                    .on_press(send(Message::ToggleChannel(channel.id)))
                    .child(
                        el().size(grid.start, 20.0)
                            .center()
                            .radius(4.0)
                            .hover(t.wash(0.08))
                            .child(chevron(t, collapsed)),
                    )
            });
            node.child(el().w_full().child(name).children(disclosure))
                .children(members)
        },
    )
}

/// What of the channel tree is in sight, for what stays in place there ([`Watched`]).
#[derive(Default)]
pub struct Sight {
    /// The channel among whose people you see yourself, if you do.
    you: Option<u64>,
    /// Until when it is being scrolled, on the window's clock.
    scrolls: f64,
    /// When to look whether you see yourself in the channel you have just gone to.
    look: Option<f64>,
    /// What is to stay in place the next time it is drawn, which behind a game can be hours away:
    /// it is asked for once, not anew for everyone who comes or goes until then.
    held: std::cell::Cell<Option<Watched>>,
    /// How many rows it had when it was last drawn.
    rows: std::cell::Cell<usize>,
    /// How often your row was drawn with a name being typed on it.
    typed: std::cell::Cell<u64>,
}

impl Sight {
    /// How long a scroll the app began takes, and rows to be where they belong.
    const GLIDE: f64 = 0.5;
    const ROWS: f64 = 0.3;

    /// Your row in this channel came into sight, or is out of it.
    fn sees_you(&mut self, channel: u64, on: bool) {
        // Moved, you are in the new one before the old one is gone.
        if on || self.you == Some(channel) {
            self.you = on.then_some(channel);
        }
    }

    #[cfg(test)]
    pub fn you(&self) -> Option<u64> {
        self.you
    }

    /// The tree is drawn anew, with so many rows.
    fn drawn(&self, rows: usize) {
        self.held.set(None);
        self.rows.set(rows);
    }

    /// Rows glide to their new places, but the tree can't be scrolled past its end, and with fewer
    /// of them that is further up at once: all in view would drop by as much and glide back. Where
    /// it comes to that, the rows are in their places at once too.
    pub fn closes_up(tx: &mut Tx) {
        tx.read_scroll_offset("channel-scroll", |s: &mut App, at, tx| {
            let cut = at.is_some_and(|at| {
                let server = s.server();
                let tree = server.tree(server.sees_everyone());
                let fewer = (s.ui.tree.rows.get()).saturating_sub(tree_rows(server, &tree));
                // Elsewhere the gaps around a room close as well once nobody is in it.
                let row = if tree.steady {
                    DENSE.person
                } else {
                    LOOSE.person + 3.0 * CHANNEL_GAP
                };
                at.offset[1] > (at.max[1] - fewer as f32 * row).max(0.0)
            });
            if cut {
                tx.instant();
            } else {
                tx.live_only();
            }
        });
    }

    /// The tree moved because of the wheel, a finger or its scroll bar.
    pub(super) fn scrolled(&mut self, tx: &Tx) {
        self.scrolls = tx.clock() + 0.05;
    }

    /// The app scrolls it.
    pub fn glides(&mut self, tx: &Tx) {
        self.scrolls = tx.clock() + Self::GLIDE;
    }

    /// Brings your `row` in the channel you have gone to into view. With something `held` for you,
    /// such as the channel you have just clicked, only once that has its place, and only if you
    /// aren't in view with it.
    pub fn shows_you(&mut self, held: bool, row: String, tx: &mut Tx) {
        if held {
            let look = tx.clock() + Self::ROWS;
            self.look = Some(look);
            tx.wake_at(look);
            return;
        }
        self.look = None;
        tx.scroll_into_view_in("channel-scroll", row);
        self.glides(tx);
    }

    /// Looks whether you are in view, once that is due.
    pub fn poll(s: &mut App, clock: f64, tx: &mut Tx) {
        if s.ui.tree.look.take_if(|look| clock >= *look).is_some()
            && let Some((_, me)) = s.server().own_place()
        {
            s.ui.tree.shows_you(false, format!("member-{me}"), tx);
        }
    }
}

/// What you are looking at in the channel tree: what is under the pointer, or else your own
/// channel for as long as you see yourself in it. It stays where it is while people come and go
/// around it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Watched {
    channel: u64,
    /// Its people rather than its number, where they stand apart (`numbered_rooms`).
    people: bool,
    person: Option<u16>,
}

impl Watched {
    /// Nothing while the tree is being scrolled, which holding something would put an end to.
    pub fn now(s: &App, tx: &Tx) -> Option<Self> {
        if tx.clock() < s.ui.tree.scrolls {
            return None;
        }
        let over = |key: &str, id: u64| tx.is_hovered(&format!("{key}-{id}"));
        let mut channels = s.server().state.channels.iter();
        if tx.is_hovered("channel-scroll")
            && let Some(channel) = channels.find(|channel| over("channel", channel.id))
            // Stuck to the top, a heading stays there wherever the rows go.
            && !tx.is_hovered(&format!("section-{0}/channel-{0}", channel.id))
        {
            let mut people = channel.members.iter().map(|member| member.id);
            return Some(Self {
                channel: channel.id,
                people: over("people", channel.id),
                person: people.find(|id| over("member", (*id).into())),
            });
        }
        let (own, _) = s.server().own_place()?;
        (s.ui.tree.you == Some(own)).then_some(Self {
            channel: own,
            people: true,
            person: None,
        })
    }

    /// Holds as much of it as is still there where it is.
    pub fn hold(self, s: &App, tx: &mut Tx) {
        if s.ui.tree.held.replace(Some(self)) == Some(self) {
            return;
        }
        let mut channels = s.server().state.channels.iter();
        let Some(channel) = channels.find(|channel| channel.id == self.channel) else {
            return;
        };
        // The last of these that the tree has is the one that holds.
        tx.keep_on_screen(format!("channel-{}", channel.id));
        if self.people && !channel.members.is_empty() {
            tx.keep_on_screen(format!("people-{}", channel.id));
        }
        let mut people = channel.members.iter().map(|member| member.id);
        if let Some(id) = people.find(|id| self.person == Some(*id)) {
            tx.keep_on_screen(format!("member-{id}"));
        }
    }
}

/// A click on a channel joins it, and so does Return where it has the focus; a right-click has
/// its menu. `wash` is how much it lights up under the pointer.
pub(super) fn channel_presses(
    s: &App,
    t: &Theme,
    channel: &client::Channel,
    mut row: El,
    joinable: bool,
    wash: f32,
) -> El {
    let id = channel.id;
    if joinable {
        row = row
            .focusable(true)
            .cursor(rune::Cursor::Pointer)
            .hover(t.wash(wash))
            .press(t.wash(wash + 0.04))
            .on_press(send(Message::Join(id)))
            .press_on_return();
    }
    if s.server().connected && !s.loopback && !s.server().stopping {
        row = row.on_secondary_press(move |s: &mut App, point: PointerPress, _: &mut Tx| {
            channel_info::open_menu(s, id, point);
        });
    }
    row
}

/// People are being dragged, and would go into this channel if let go now.
pub(super) fn dropping(s: &App, channel: u64) -> bool {
    let drag = s.ui.drag.as_ref();
    drag.is_some_and(|drag| drag.target == Some(channel))
}

/// The lock after a name in a steady tree.
pub(super) const LOCK: f32 = 12.0;

/// What of a room's note has a place on its row in a steady tree: all of it where the name needs
/// no less room for it, and otherwise a floor or a day. The tooltip has the rest.
fn note_beside<'a>(name: &str, note: &'a str, room: f32) -> &'a str {
    // As wide as the name gets while people are in there, or the note would come and go with them.
    let name = streams::text_width(name, ty::TREE_STRONG.size);
    let width = streams::text_width(note, ty::CAPTION.size);
    if note.chars().count() <= 5 || name + TREE_GLYPH_GAP + width <= room {
        return note;
    }
    let first = note.split(' ').next().unwrap_or_default();
    let dated = first.starts_with(|c: char| c.is_ascii_digit()) && first.ends_with('.');
    if dated { first } else { "" }
}

/// The width a row of a steady tree has for what it holds.
pub(super) fn room_at(s: &App, level: usize) -> f32 {
    s.side_width() - 2.0 * ROW_EDGE - DENSE.at(level) - ROW_END
}
