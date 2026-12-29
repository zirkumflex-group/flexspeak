//! What stands between channels: section headings, spacers, rules, and rooms told by number.

use rune::{El, Span, col, el, icon, rich, row, text};

use super::super::dispatch::send;
use super::super::sections::{Gap, Head, Line, Shown};
use super::super::theme::{Theme, motion, radius, size, ty};
use super::super::{channel_info, icons, streams};
use super::channels::{
    CHANNEL_GAP, CHANNEL_INDENT, DENSE, Drawing, FOLD, LOCK, QUIET_ROW, ROW_END, SECTION_GAP,
    TREE_GAP, TREE_GLYPH, TREE_GLYPH_GAP, channel_presses, dropping, room_at, steady_rows,
};
use super::sidebar::chevron;
use crate::{App, Message, client};

/// The space above a section of a steady tree, on top of the tree's own gap.
pub(super) const DENSE_SECTION: f32 = 10.0;

/// A heading of a steady tree: what the section is, after whose it is in quieter words.
pub(super) fn section_heading(t: &Theme, shown: &Shown, hall: Hall, whispered_to: bool) -> El {
    let ink = match hall {
        Hall::Yours => t.accent,
        Hall::Used => t.text,
        Hall::Empty => t.muted,
    };
    let lead = Span::new(0, shown.lead).color(t.faint);
    let label = rich(shown.name.clone(), vec![lead])
        .font(ty::SMALL_STRONG)
        .color(ink)
        .truncate_fade()
        .grow(1.0)
        .min_w(0.0)
        .a11y_hidden();
    let mut help = vec![shown.name.clone()];
    if whispered_to {
        help.push("Hears your whisper".into());
    }
    let (line, label) = told(row(), label, &shown.name, &help);
    let line = line
        .key("name")
        .w_full()
        .h(DENSE.quiet)
        .px(ROW_END)
        .gap(TREE_GLYPH_GAP)
        .center_y()
        .radius(radius::ROW)
        .label(shown.name.clone())
        .child(label)
        .children((!shown.note.is_empty()).then(|| {
            text(shown.note.clone())
                .font(ty::CAPTION)
                .color(t.faint)
                .a11y_hidden()
        }));
    if whispered_to {
        return line.fill(t.private.alpha(0.14));
    }
    line
}

/// A line the server draws across a steady tree, and what it says of the sections after it.
pub(super) fn rule_row(t: &Theme, words: &str) -> El {
    let line = || el().grow(1.0).h(1.0).fill(t.hairline);
    let row = row()
        .motion(motion::QUICK)
        .w_full()
        .h(if words.is_empty() { 17.0 } else { 27.0 })
        .px(ROW_END)
        .gap(8.0)
        .center_y()
        .child(line());
    if words.is_empty() {
        return row;
    }
    let label = text(words.to_owned())
        .font(ty::CAPTION)
        .color(t.faint)
        .truncate_fade()
        .help_when_truncated(words);
    row.child(label).child(line())
}

/// The rooms of a steady tree that differ in a number: what they share, and all their numbers,
/// on one line where that fits. Those with people in them stand out, and the people come after.
pub(super) fn numbered_rooms(s: &App, t: &Theme, drawing: &Drawing, line: &Line) -> El {
    let Line::Run {
        name,
        numbers,
        step: level,
        ..
    } = line
    else {
        return el();
    };
    let server = s.server();
    let yours = server.state.current.as_ref().map(|channel| channel.id);
    let of = |place: usize| &server.state.channels[place];
    let all = |is: &dyn Fn(&client::Channel) -> bool| numbers.iter().all(|(at, _)| is(of(*at)));
    let locked = all(&|channel| channel.has_password);
    let hidden = drawing.says_unseen && all(&|channel| !channel.members_visible);
    let mut open = false;
    let digits = numbers.iter().map(|(_, number)| number.len()).max();
    let width = (digits.unwrap_or(1) as f32 * DIGIT + 6.0).max(DENSE.quiet);
    let cells: Vec<El> = numbers
        .iter()
        .map(|(place, number)| {
            let channel = of(*place);
            let joinable = server.can_request_join_channel(s.loopback, channel);
            open |= joinable;
            let busy = !channel.members.is_empty();
            let (font, ink) = match (yours == Some(channel.id), busy) {
                (true, _) => (ty::RUN_NUMBER_STRONG, t.accent),
                (_, true) => (ty::RUN_NUMBER_STRONG, t.text),
                // The name has the lock where all of them have one.
                _ if joinable && (locked || !channel.has_password) => (ty::RUN_NUMBER, t.muted),
                _ => (ty::RUN_NUMBER, t.faint),
            };
            let number = text(number.clone()).font(font).color(ink);
            let size = (width, DENSE.quiet);
            number_cell(s, t, channel, number, size, &drawing.reach.0)
        })
        .collect();
    let marks = usize::from(locked) + usize::from(hidden);
    let used = numbers.iter().any(|(at, _)| !of(*at).members.is_empty());
    let title = (!name.is_empty()).then(|| {
        // It names the rooms with people in them as well, so it stands out as those do.
        let (font, ink) = match (used, open) {
            (true, _) => (ty::TREE_STRONG, t.text),
            (_, true) => (ty::BODY, t.muted),
            _ => (ty::BODY, t.faint),
        };
        row().grow(1.0).min_w(0.0).h(DENSE.quiet).center_y().child(
            text(name.clone())
                .font(font)
                .color(ink)
                .truncate_fade()
                .grow(1.0)
                .min_w(0.0),
        )
    });
    let marked = |row: El| {
        let lock = || {
            icon(&icons::LOCK, LOCK)
                .color(t.faint)
                .help("These need a password")
        };
        row.children(locked.then(lock))
            .children(hidden.then(|| unseen(t)))
    };
    let (start, room) = (DENSE.at(*level), room_at(s, *level));
    // A digit is narrower than its cell: the first stands under the first letter of a name, the
    // last where a row ends.
    let hang = (width - DIGIT) / 2.0;
    let run = steady_rows(format!("run-{}", of(numbers[0].0).id)).gap(TREE_GAP);
    let long = numbers.len() as f32 * width - 2.0 * hang;
    let after = marks as f32 * (LOCK + TREE_GLYPH_GAP);
    // On one line or two, whoever is in there: as wide as the name gets with people.
    let needed = streams::text_width(name, ty::TREE_STRONG.size) + 12.0 + long + after;
    if let Some(title) = title.clone().filter(|_| needed <= room) {
        let end = if marks == 0 { ROW_END - hang } else { ROW_END };
        let line = row().w_full().pl(start).center_y();
        let line = line.child(title).children(cells);
        return run.child(marked(line.pr(end.max(0.0)).gap(0.0)));
    }
    // As even as they go: ten are two rows of five.
    let most = ((room + 2.0 * hang) / width).floor().max(1.0) as usize;
    let each = numbers.len().div_ceil(numbers.len().div_ceil(most));
    let mut cells = cells.into_iter();
    let rows = (0..numbers.len().div_ceil(each)).map(|_| {
        row()
            .w_full()
            .pl(start - hang)
            .children(cells.by_ref().take(each).collect::<Vec<_>>())
    });
    let title = title.map(|title| {
        let line = row().w_full().pl(start).pr(ROW_END).gap(TREE_GLYPH_GAP);
        marked(line.center_y().child(title))
    });
    run.children(title).children(rows.collect::<Vec<_>>())
}

/// One of the channels of a run by its number: that channel's row in small. A click joins it, a
/// right-click has its menu, and people can be dropped on it.
fn number_cell(
    s: &App,
    t: &Theme,
    channel: &client::Channel,
    number: El,
    (width, height): (f32, f32),
    whispered_to: &[u64],
) -> El {
    let id = channel.id;
    let current = s.server().state.current.as_ref();
    let current = current.is_some_and(|channel| channel.id == id);
    let hears = whispered_to.contains(&id);
    let heard = hears.then_some("Hears your whisper");
    let mut cell = el()
        .key("name")
        .role("button")
        .label(channel.name.clone())
        .help(channel_info::help(channel, current, heard))
        .size(width, height)
        .center()
        .radius(radius::ROW)
        .motion(motion::QUICK)
        .child(number.a11y_hidden());
    if dropping(s, id) {
        cell = cell
            .fill(t.accent.alpha(0.24))
            .border(1.0, t.accent.alpha(0.6));
    } else if hears {
        cell = cell.fill(t.private.alpha(0.14));
    }
    let joinable = s.server().can_request_join_channel(s.loopback, channel);
    // Keyed as the channel's row is, for what looks for it: a drop, a test.
    let cell = channel_presses(s, t, channel, cell, joinable, 0.09);
    el().key(format!("channel-{id}")).child(cell)
}

/// How far a row's contents step in.
pub fn indent(level: usize) -> f32 {
    level.min(8) as f32 * CHANNEL_INDENT
}

pub(super) fn space_above(gap: Gap) -> f32 {
    match gap {
        Gap::None => 0.0,
        Gap::People => CHANNEL_GAP,
        Gap::Section => SECTION_GAP,
    }
}

/// Empty channels that differ only in their number, on a large server: the name they share, and
/// under it a number for each.
pub(super) fn channel_run(
    s: &App,
    t: &Theme,
    name: &str,
    numbers: &[(usize, String)],
    level: usize,
    gap: Gap,
    whispered_to: &[u64],
) -> El {
    let session = s.server();
    let channels = &session.state.channels;
    let first = &channels[numbers[0].0];
    let step = indent(level);
    // They are alike in whether they are open to you, or they wouldn't share a row (`sections`),
    // but one of them can be full.
    let joinable = |channel| session.can_request_join_channel(s.loopback, channel);
    let ink = |joinable| if joinable { t.muted } else { t.faint };
    let any = (numbers.iter()).any(|(place, _)| joinable(&channels[*place]));
    let mut title = row()
        .w_full()
        .h(QUIET_ROW)
        .pl(step + FOLD)
        .pr(ROW_END)
        .gap(TREE_GLYPH_GAP)
        .center_y()
        .child(if first.has_password {
            icon(&icons::LOCK, TREE_GLYPH)
                .color(t.faint)
                .help("These need a password")
        } else {
            el().w(TREE_GLYPH)
        })
        .child(
            text(name.to_owned())
                .font(ty::BODY)
                .color(ink(any))
                .truncate_fade()
                .grow(1.0)
                .min_w(0.0),
        );
    if !first.members_visible {
        title = title.child(unseen(t));
    }
    // All as wide as the longest number needs, so they stand in columns.
    let digits = numbers.iter().map(|(_, number)| number.len()).max();
    let cell_width = (digits.unwrap_or(1) as f32 * DIGIT + 2.0 * NUMBER_PAD).max(QUIET_ROW);
    let cells = numbers.iter().map(|(place, number)| {
        let channel = &channels[*place];
        let ink = ink(joinable(channel));
        let number = text(number.clone()).font(ty::RUN_NUMBER).color(ink);
        let size = (cell_width, QUIET_ROW);
        number_cell(s, t, channel, number, size, whispered_to)
    });
    col()
        .key(format!("run-{}", first.id))
        .w_full()
        .mt(space_above(gap))
        .child(title)
        .child(
            row()
                .w_full()
                // The first number, short as a rule, stands under the name's first letter.
                .pl(step + FOLD + TREE_GLYPH + TREE_GLYPH_GAP - (cell_width - DIGIT) / 2.0)
                .flex_wrap()
                .children(cells),
        )
}

/// A digit of a number in a run, and the least room beside the number.
pub(super) const DIGIT: f32 = 8.0;

pub(super) const NUMBER_PAD: f32 = 5.0;

/// Marks a channel whose people the server doesn't show you, so it doesn't pass for empty.
pub(super) fn unseen(t: &Theme) -> El {
    el().help("You can't see who is in this channel")
        .label("Members not visible")
        .child(icon(&icons::EYE_OFF, 13.0).color(t.faint))
}

/// A label of a large server's tree: the words alone, level with the log's own heading. It opens
/// and closes the section under it (`sections`). The chevron shows while that is closed, and
/// otherwise under the pointer.
pub(super) fn heading_row(
    t: &Theme,
    id: u64,
    name: &str,
    hall: Hall,
    head: Option<Head>,
    whispered_to: bool,
) -> El {
    let ink = match hall {
        Hall::Yours => t.accent,
        Hall::Used => t.text,
        Hall::Empty => t.faint,
    };
    let mut help = vec![name.to_owned()];
    if hall == Hall::Yours {
        help.push("Current channel".into());
    }
    if whispered_to {
        help.push("Hears your whisper".into());
    }
    if let Some(head) = head {
        let channels = match head.quiet {
            1 => "1 channel".to_owned(),
            more => format!("{more} channels"),
        };
        help.push(match head {
            Head { open: true, .. } => format!("Hide {channels} with nobody to see in them"),
            Head { joinable: true, .. } => {
                format!("Show {channels} more, with nobody to see in them")
            }
            _ => format!("Show {channels} more, which you can't join"),
        });
    }
    let label = text(name.to_owned())
        .font(ty::SMALL_STRONG)
        .color(ink)
        .truncate_fade()
        .grow(1.0)
        .min_w(0.0)
        .a11y_hidden();
    let (line, label) = told(row(), label, name, &help);
    let mut line = line
        .key("name")
        .w_full()
        .h(QUIET_ROW)
        .px(ROW_END)
        .gap(4.0)
        .center_y()
        .radius(radius::ROW)
        .motion(motion::QUICK)
        .label(name.to_owned())
        .child(label);
    if whispered_to {
        line = line.fill(t.private.alpha(0.14));
    } else if hall == Hall::Yours {
        line = line.fill(t.accent.alpha(0.11));
    }
    let Some(head) = head else {
        return line;
    };
    line.role("button")
        .expanded(head.open)
        .hover_group()
        .focusable(true)
        .cursor(rune::Cursor::Pointer)
        .hover(t.wash(0.05))
        .press(t.wash(0.09))
        .on_press(send(Message::ToggleSection(id)))
        .children((!head.open).then(|| {
            text(head.quiet.to_string())
                .font(ty::NUMERIC)
                .color(t.faint)
                .a11y_hidden()
        }))
        .child(chevron(t, !head.open).group_opacity(if head.open { 0.0 } else { 1.0 }, 1.0))
}

/// `line` and the `label` that names it, with what is told on hovering. The name alone would only
/// repeat the row, so it is told where the row has cut it short.
fn told(line: El, label: El, name: &str, help: &[String]) -> (El, El) {
    if help.iter().any(|told| told != name) {
        (line.help(help.join("\n")), label)
    } else {
        (line, label.help_when_truncated(name))
    }
}

/// Whether anyone is in a label itself, which a server can put people in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Hall {
    Empty,
    Used,
    Yours,
}

/// A label without what was drawn around it to make it stand out: `━━ Games ━━` is `Games`.
pub fn plain(label: &str) -> &str {
    let drawn = |c: char| {
        c.is_whitespace()
            || "-–—=_*~|•·»«>".contains(c)
            // Box drawing, blocks and geometric shapes.
            || ('\u{2500}'..='\u{25ff}').contains(&c)
    };
    let words = label.trim_matches(drawn);
    if words.is_empty() { label } else { words }
}

/// A spacer channel's own row: a section label across the tree, not somewhere to join. Only its
/// look differs from a channel's: a server can put people in one, such as a lobby everyone
/// arrives in, so it is lit while you are there and stands out while anyone is.
pub(super) fn spacer_row(
    t: &Theme,
    channel: &client::Channel,
    spacer: &client::Spacer,
    current: bool,
    whispered_to: bool,
) -> El {
    let name = spacer.text.trim();
    let label = text(match spacer.align {
        // Enough copies to cross the widest sidebar; the row clips the rest.
        client::SpacerAlign::Repeat if !spacer.text.is_empty() => spacer
            .text
            .repeat(160 / spacer.text.chars().count().max(1) + 1),
        // Many are named `[cspacer] Games`, and that space would push the label aside.
        _ => name.to_owned(),
    })
    .font(ty::SMALL_STRONG)
    .color(if current {
        t.accent
    } else if !channel.members.is_empty() {
        t.text
    } else {
        t.faint
    })
    .min_w(0.0)
    .a11y_hidden();
    let mut help = vec![name.to_owned()];
    if current {
        help.push("Current channel".into());
    }
    if whispered_to {
        help.push("Hears your whisper".into());
    }
    help.retain(|line| !line.is_empty());
    let label = match spacer.align {
        client::SpacerAlign::Repeat => label.truncate_fade_width(0.0).grow(1.0),
        _ => label.truncate_fade(),
    };
    let (line, label) = match spacer.align {
        // It crosses the row, cut or not.
        client::SpacerAlign::Repeat if help.len() < 2 => (row(), label),
        _ => told(row(), label, name, &help),
    };
    let mut line = line
        .key("name")
        .w_full()
        .h(size::TREE_ROW)
        // On the column of the channels' glyphs.
        .pl(FOLD)
        .pr(ROW_END)
        .center_y()
        .radius(radius::ROW)
        .motion(motion::QUICK)
        .label(name.to_owned());
    if whispered_to {
        line = line.fill(t.private.alpha(0.14));
    } else if current {
        line = line.fill(t.accent.alpha(0.11));
    }
    match spacer.align {
        client::SpacerAlign::Left | client::SpacerAlign::Repeat => line.child(label),
        client::SpacerAlign::Center => line.justify_center().child(label),
        client::SpacerAlign::Right => line.justify_end().child(label),
    }
}
