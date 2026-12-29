//! The lists of files between the chat's history and its message box: those waiting to go with
//! the message, those on their way out, and those being saved. Between them they take about half
//! of what the panel has left over its field, so some of the conversation stays in view and the
//! field never leaves the panel. A list with too little room for its rows folds to one line,
//! which opens it on a press.

use rune::{Color, El, Icon, ScrollSpec, col, el, icon, row, text};
use rune_kit::Kit;

use super::icons;
use super::theme::{Theme, radius, size, ty};
use super::widgets::divider;
use crate::App;
use crate::chat_files::{Outgoing, State, size_text};
use crate::chat_preview::{Download, Saving};

/// One of the lists. They get room in this order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Files {
    /// In the message box, to go with the message.
    Waiting = 0,
    /// On their way out.
    Sending = 1,
    /// On their way to this computer, or saved there.
    Saving = 2,
}

/// What was done by hand with the lists. Each stays so until it is empty.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Picked {
    /// Opened: one at a time, as it goes first and may take more than half of the room.
    opened: Option<Files>,
    folded: [bool; 3],
}

impl Picked {
    pub fn pick(&mut self, list: Files, open: bool) {
        self.folded[list as usize] = !open;
        if open {
            self.opened = Some(list);
        } else {
            self.opened.take_if(|opened| *opened == list);
        }
    }

    /// Forgets the lists that are empty, of which `there` tells.
    pub fn keep(&mut self, there: [bool; 3]) {
        self.opened.take_if(|list| !there[*list as usize]);
        for (folded, there) in self.folded.iter_mut().zip(there) {
            *folded &= there;
        }
    }
}

/// How a list stands.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Look {
    /// All of its rows: they scroll past this height, should they come out taller than reckoned.
    Whole(f32),
    /// Its rows, which scroll past this height, under the line that folds them.
    Open(f32),
    /// The line alone.
    Folded,
}

/// How tall the line is that a list folds to, the hairline over it included.
const LINE: f32 = 27.0;
/// A row of the files being sent or saved with one line under its name, what each further line
/// adds, and what a meter does.
const ROW: f32 = 38.0;
const MORE: f32 = 14.0;
const METER: f32 = 6.0;
/// A row of the files waiting.
pub const WAITING_ROW: f32 = 40.0;
/// The least that shows of the row a list ends in, and the least of it that doesn't: about a
/// line of text.
const CUT: f32 = 14.0;
/// A list that misses by this little shows whole rather than scroll by a few points.
const SLACK: f32 = 12.0;
/// What a list opened by hand leaves of the conversation, where it can.
const KEPT: f32 = 40.0;

impl Files {
    pub const ALL: [Self; 3] = [Self::Waiting, Self::Sending, Self::Saving];

    pub fn count(self, s: &App) -> usize {
        match self {
            Self::Waiting => s.server().chat.attached.len(),
            Self::Sending => s.server().files.files().len(),
            Self::Saving => s.previews.downloads().count(),
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Waiting => "chat-attached",
            Self::Sending => "chat-files",
            Self::Saving => "chat-downloads",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Waiting => "Files to send",
            Self::Sending => "Files being sent",
            Self::Saving => "Downloads",
        }
    }

    fn glyph(self) -> &'static Icon {
        match self {
            Self::Waiting => &icons::PAPERCLIP,
            Self::Sending => &icons::SEND,
            Self::Saving => &icons::DOWNLOAD,
        }
    }

    fn row(self) -> f32 {
        match self {
            Self::Waiting => WAITING_ROW,
            Self::Sending | Self::Saving => ROW,
        }
    }

    /// About how tall each of its rows is, in a panel `wide` wide: why a file stopped wraps.
    fn rows(self, s: &App, wide: f32) -> Vec<f32> {
        let beside = |why: &str, width: f32| {
            let lines = (why.chars().count() as f32 * 5.6 / width.max(50.0)).ceil();
            ROW + MORE * (lines - 1.0).max(0.0)
        };
        let told = |why: &str| beside(why, wide - 114.0);
        match self {
            Self::Waiting => vec![WAITING_ROW; self.count(s)],
            Self::Sending => (s.server().files.files().iter())
                .map(|file| match &file.state {
                    State::Failed(why) => told(why),
                    // One more button stands beside it, to post it again.
                    State::Held(why) if s.chat_file_reaches(file) => {
                        beside(&held(why, true), wide - 144.0)
                    }
                    State::Held(why) => told(&held(why, false)),
                    State::Waiting => ROW,
                    State::Zipping(_) | State::Asking | State::Sending { .. } => ROW + METER,
                })
                .collect(),
            Self::Saving => (s.previews.downloads())
                .map(|(_, file)| match &file.state {
                    Saving::Failed(why) => told(why),
                    Saving::Running(_) => ROW + METER,
                    Saving::Opening | Saving::Choosing(_) | Saving::Done => ROW,
                })
                .collect(),
        }
    }

    /// What stands with its rows while all of them show: a hairline over them, and in the
    /// message box the line that counts several.
    fn around(self, s: &App) -> f32 {
        match self {
            Self::Waiting if self.count(s) > 1 => LINE + 2.0,
            Self::Waiting => 2.0,
            Self::Sending | Self::Saving => 13.0,
        }
    }
}

/// The most of `room` for a list to scroll in that ends inside one of its `rows`, given how
/// tall each is: cut between two of them, a list looks like all there is.
pub fn cut(room: f32, rows: impl IntoIterator<Item = f32>) -> f32 {
    let (mut tall, mut top) = (CUT, 0.0);
    for row in rows {
        if top + CUT > room {
            break;
        }
        tall = room.min(top + row - CUT);
        top += row;
    }
    tall
}

/// How each list stands in a panel `wide` wide with `room` left over its field, for them and the
/// conversation.
pub fn looks(s: &App, room: f32, wide: f32) -> [Look; 3] {
    share(
        room,
        Files::ALL.map(|list| list.rows(s, wide)),
        Files::ALL.map(|list| list.around(s)),
        s.ui.chat_files,
    )
}

/// What the lists take at the very least: a line each, and a row of the one opened by hand.
pub fn least(s: &App) -> f32 {
    let there = Files::ALL.into_iter().filter(|list| list.count(s) > 0);
    let opened = |list: Files| s.ui.chat_files.opened == Some(list);
    there
        .map(|list| LINE + if opened(list) { list.row() } else { 0.0 })
        .sum()
}

/// Shares half of `room` among the lists, given how tall each one's rows are and what stands
/// `around` them while they all show. One that gets less scrolls under its line, and with no
/// room for a row and a half of them it is that line alone. What was `picked` by hand stays: the
/// opened one goes first, and may take more than half.
fn share(room: f32, rows: [Vec<f32>; 3], around: [f32; 3], picked: Picked) -> [Look; 3] {
    let mut order: Vec<Files> = Files::ALL
        .into_iter()
        .filter(|&list| !rows[list as usize].is_empty())
        .collect();
    order.sort_by_key(|&list| picked.opened != Some(list));
    let mut looks = [Look::Folded; 3];
    let mut left = room / 2.0;
    for (at, &list) in order.iter().enumerate() {
        let (rows, around) = (&rows[list as usize], around[list as usize]);
        let all: f32 = rows.iter().sum();
        // Those after it need a line each.
        let lines = LINE * (order.len() - at - 1) as f32;
        let most = left - lines;
        let look = if picked.folded[list as usize] {
            Look::Folded
        } else if picked.opened == Some(list) {
            let most = room - lines - LINE;
            let most = (most - KEPT).max(list.row()).min(most);
            Look::Open(if all <= most {
                most
            } else {
                cut(most, rows.iter().copied())
            })
        } else if all + around <= most + SLACK {
            Look::Whole(most + SLACK - around)
        } else if most >= LINE + 1.5 * list.row() {
            Look::Open(cut(most - LINE, rows.iter().copied()))
        } else {
            Look::Folded
        };
        left -= match look {
            Look::Whole(_) => all + around,
            Look::Open(most) => LINE + all.min(most),
            Look::Folded => LINE,
        };
        looks[list as usize] = look;
    }
    looks
}

/// Why the line of a file that did get to Files wasn't posted, and what to do about it: `again`
/// where it could be posted now.
pub fn held(why: &str, again: bool) -> String {
    if again {
        format!("{why} Try again, or copy its link.")
    } else {
        format!("{why} Copy its link to share it.")
    }
}

fn counted(files: usize) -> String {
    format!("{files} {}", if files == 1 { "file" } else { "files" })
}

/// How far along these files are, with the unit said once where both sizes have the same.
fn along(files: usize, got: u64, total: u64) -> String {
    let (got, total) = (size_text(got), size_text(total));
    let got = match (got.split_once(' '), total.split_once(' ')) {
        (Some((number, unit)), Some((_, same))) if unit == same => number,
        _ => &got,
    };
    format!("{} · {got} of {total}", counted(files))
}

/// What the line of the files being sent says: how many and how far along, and apart from that
/// how many won't get there by themselves.
pub fn sending(files: &[Outgoing]) -> [String; 2] {
    let (mut going, mut stuck, mut sent, mut total) = (0, 0, 0, 0);
    for file in files {
        match file.state {
            State::Failed(_) | State::Held(_) => {
                stuck += 1;
                continue;
            }
            State::Sending { sent: so_far, .. } => sent += so_far,
            State::Waiting | State::Zipping(_) | State::Asking => {}
        }
        going += 1;
        total += file.size;
    }
    let along = along(going, sent, total);
    match (going, stuck) {
        (_, 0) => [along, String::new()],
        (0, _) => [String::new(), format!("{} not sent", counted(stuck))],
        _ => [along, format!("{stuck} not sent")],
    }
}

/// The same for the files being saved. The saved ones count once nothing else is on its way.
pub fn saving<'a>(files: impl Iterator<Item = &'a Download>) -> [String; 2] {
    let (mut going, mut saved, mut stuck, mut got, mut total) = (0, 0, 0, 0, 0);
    for file in files {
        match file.state {
            Saving::Done => saved += 1,
            Saving::Failed(_) => stuck += 1,
            Saving::Opening | Saving::Choosing(_) | Saving::Running(_) => {
                going += 1;
                got += file.got;
                total += file.total;
            }
        }
    }
    let words = match (going, saved) {
        (0, 0) => String::new(),
        (0, _) => format!("{} saved", counted(saved)),
        _ => along(going, got, total),
    };
    let stuck = match stuck {
        0 => String::new(),
        _ if words.is_empty() => format!("{} not saved", counted(stuck)),
        _ => format!("{stuck} not saved"),
    };
    [words, stuck]
}

/// The line a list folds to, and which heads it while it is open: what is in it, and at its end
/// what went wrong, in the colour for that, `end`, and which way it goes. Pressing it opens the
/// list, or folds it.
pub fn line(
    t: &Theme,
    list: Files,
    open: bool,
    [words, trouble]: [String; 2],
    end: Option<El>,
) -> El {
    let said = |words: String, color: Color| {
        text(words)
            .font(ty::CAPTION.features("'tnum' 1"))
            .color(color)
            .a11y_hidden()
    };
    let label = format!("{}: {words} {trouble}", list.label());
    let first = if words.is_empty() {
        said(trouble.clone(), t.fair)
    } else {
        said(words.clone(), t.muted)
    };
    let more = !words.is_empty() && !trouble.is_empty();
    row()
        .key(format!("{}-line", list.key()))
        .role("button")
        .label(label)
        .help(if open {
            "Fold this list"
        } else {
            "Show these files"
        })
        .expanded(open)
        .w_full()
        .h(LINE - 1.0)
        .pl(6.0)
        // Its chevron stands over the buttons at the end of the rows.
        .pr(if list == Files::Waiting { 2.0 } else { 6.0 })
        .gap(4.0)
        .center_y()
        .radius(radius::CONTROL)
        .focusable(true)
        .cursor(rune::Cursor::Pointer)
        .hover(t.wash(0.05))
        .focus_ring(2.0, -2.0, t.accent.alpha(0.7))
        .on_press(move |s: &mut App| s.ui.chat_files.pick(list, !open))
        .child(
            el().w(16.0)
                .mr(4.0)
                .center()
                .child(icon(list.glyph(), 12.0).color(t.faint))
                .a11y_hidden(),
        )
        .child(first.truncate_fade().grow(1.0).shrink().min_w(0.0))
        .children(more.then(|| said(trouble, t.fair)))
        .children(end)
        .child(
            // As far in as the glyph of an icon button.
            el().w(size::ICON_BUTTON - 8.0)
                .mr(4.0)
                .center()
                .child(
                    icon(
                        if open {
                            &icons::CHEVRON_DOWN
                        } else {
                            &icons::CHEVRON_UP
                        },
                        12.0,
                    )
                    .color(t.faint),
                )
                .a11y_hidden(),
        )
}

/// The files being sent or saved, over the message box: under a hairline that keeps them apart
/// from what was said, or under their line. None without any.
pub fn over_box(
    t: &Theme,
    k: &Kit,
    files: Files,
    look: Look,
    words: [String; 2],
    rows: Vec<El>,
) -> Option<El> {
    if rows.is_empty() {
        return None;
    }
    let head = if matches!(look, Look::Whole(_)) {
        divider(t).mt(8.0).mb(4.0)
    } else {
        // Its words stand over the files' names, and its highlight reaches a little past them.
        let line = line(t, files, look != Look::Folded, words, None);
        let line = el().mx(-6.0).child(line);
        col().w_full().child(divider(t)).child(line)
    };
    let body = list(k, files, look, Some(head), rows);
    Some(col().key(files.key()).w_full().px(12.0).child(body))
}

/// A list as it stands: `line` where it has one, over the rows there is room for.
pub fn list(k: &Kit, list: Files, look: Look, line: Option<El>, rows: Vec<El>) -> El {
    let most = match look {
        Look::Whole(most) | Look::Open(most) => Some(most),
        Look::Folded => None,
    };
    col().w_full().children(line).children(most.map(|most| {
        k.scroll_bar(
            col()
                .key(format!("{}-scroll", list.key()))
                .role("list")
                .label(list.label())
                .w_full()
                .max_h(most)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .scroll_edge_fade(8.0)
                .children(rows),
        )
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chat::Scope;
    use crate::chat_files::{Queue, Source};

    /// What stands around several files waiting, around files being sent and around saved ones.
    const AROUND: [f32; 3] = [LINE + 2.0, 13.0, 13.0];
    /// What a panel in the smallest window has over its field.
    const SMALL: f32 = 208.0;

    /// How tall the rows are of this many files waiting, being sent (one of them under way) and
    /// saved.
    fn files(waiting: usize, sending: usize, saving: usize) -> [Vec<f32>; 3] {
        let mut sent = vec![ROW; sending];
        if let Some(first) = sent.first_mut() {
            *first += METER;
        }
        [vec![WAITING_ROW; waiting], sent, vec![ROW; saving]]
    }

    fn many() -> [Vec<f32>; 3] {
        files(8, 30, 4)
    }

    /// How much of the panel the lists take as they stand.
    fn picked(picks: &[(Files, bool)]) -> Picked {
        let mut picked = Picked::default();
        for &(list, open) in picks {
            picked.pick(list, open);
        }
        picked
    }

    fn taken(looks: [Look; 3], rows: &[Vec<f32>; 3]) -> f32 {
        let lists = looks.into_iter().zip(rows).zip(AROUND);
        lists
            .filter(|((_, rows), _)| !rows.is_empty())
            .map(|((look, rows), around)| match look {
                Look::Whole(_) => rows.iter().sum::<f32>() + around,
                Look::Open(most) => LINE + rows.iter().sum::<f32>().min(most),
                Look::Folded => LINE,
            })
            .sum()
    }

    #[test]
    fn a_few_files_all_show_and_more_scroll_in_half_the_room() {
        let looks = share(480.0, files(2, 0, 0), AROUND, Picked::default());
        assert!(matches!(looks[0], Look::Whole(_)));
        let looks = share(480.0, files(0, 30, 0), AROUND, Picked::default());
        assert!(matches!(looks[1], Look::Open(_)), "under their line");
        assert!(taken(looks, &files(0, 30, 0)) <= 240.0);
        // The next list gets what the first leaves.
        let looks = share(480.0, files(2, 30, 0), AROUND, Picked::default());
        assert!(matches!(looks[0], Look::Whole(_)) && matches!(looks[1], Look::Open(_)));
        assert!(taken(looks, &files(2, 30, 0)) <= 240.0);
    }

    #[test]
    fn a_list_that_goes_on_ends_inside_a_row() {
        let told = [ROW + 3.0 * MORE, ROW + METER, ROW + METER, ROW];
        for rows in [&told[..], &[ROW; 30], &[ROW + MORE, ROW + 2.0 * MORE, ROW]] {
            for room in (CUT as usize..160).map(|room| room as f32) {
                let tall = cut(room, rows.iter().copied());
                assert!(tall <= room);
                let mut top = 0.0;
                let row = rows.iter().find(|row| {
                    top += **row;
                    top > tall
                });
                let shown = tall - (top - row.expect("it goes on"));
                assert!(shown >= CUT && top - tall >= CUT, "{tall} of {rows:?}");
                // All it gives up for that is what is too near to where two rows meet.
                assert!(room - tall <= 2.0 * CUT, "{tall} of {room} for {rows:?}");
            }
        }
    }

    #[test]
    fn whatever_there_is_half_of_the_room_stays_the_conversations() {
        for room in (3 * LINE as usize * 2..900)
            .step_by(7)
            .map(|room| room as f32)
        {
            for rows in [
                many(),
                files(8, 0, 0),
                files(0, 30, 4),
                files(1, 1, 1),
                files(0, 0, 11),
            ] {
                let took = taken(share(room, rows.clone(), AROUND, Picked::default()), &rows);
                assert!(took <= room / 2.0 + SLACK, "{took} of {room} for {rows:?}");
            }
        }
    }

    #[test]
    fn in_a_small_window_a_list_is_a_line_until_it_is_opened() {
        assert_eq!(
            share(SMALL, many(), AROUND, Picked::default()),
            [Look::Folded; 3]
        );
        for list in Files::ALL {
            let looks = share(SMALL, many(), AROUND, picked(&[(list, true)]));
            let Look::Open(height) = looks[list as usize] else {
                panic!("{list:?} was opened by hand");
            };
            assert!(height >= list.row());
            let others = looks.iter().filter(|look| **look == Look::Folded);
            assert_eq!(others.count(), 2);
            assert!(taken(looks, &many()) + KEPT <= SMALL, "{list:?}");
        }
        // Folded by hand it stays a line, however much room there is.
        let looks = share(900.0, many(), AROUND, picked(&[(Files::Sending, false)]));
        assert_eq!(looks[Files::Sending as usize], Look::Folded);
        assert!(matches!(looks[Files::Waiting as usize], Look::Whole(_)));
    }

    #[test]
    fn folding_one_list_leaves_another_folded() {
        let mut both = picked(&[(Files::Sending, false), (Files::Waiting, false)]);
        let looks = |picked| share(900.0, many(), AROUND, picked);
        assert_eq!(looks(both)[Files::Sending as usize], Look::Folded);
        assert_eq!(looks(both)[Files::Waiting as usize], Look::Folded);
        // One that has emptied starts again as if nothing had been done to it.
        both.keep([true, false, true]);
        assert_eq!(looks(both)[Files::Waiting as usize], Look::Folded);
        assert_ne!(looks(both)[Files::Sending as usize], Look::Folded);
        // Opened again, it is the one that goes first.
        both.pick(Files::Waiting, true);
        assert!(matches!(
            looks(both)[Files::Waiting as usize],
            Look::Open(_)
        ));
    }

    #[test]
    fn a_lists_line_says_how_far_along_it_is_and_what_went_wrong() {
        let mut files = Queue::default();
        let mut add = |name: &str, size: u64| {
            let source = Source::Path(name.into());
            files
                .add(Scope::Channel, 1, source, name.into(), size)
                .unwrap()
        };
        let going = add("clip.mp4", 4_600_000);
        add("notes.pdf", 2_000_000);
        let turned = add("huge.zip", 9_000_000_000);
        files.next();
        let room = flexspeak_api::ChatFile {
            upload_url: String::new(),
            upload_token: String::new(),
            link: String::new(),
            expires_at: 0,
        };
        files.asked(going, Ok(room));
        files.progress(going, 700_000, None);
        assert_eq!(sending(files.files()), ["3 files · 700 KB of 9.0 GB", ""]);
        // One that stopped is no longer part of what is on its way.
        files.held(turned, "Too large.".into());
        assert_eq!(
            sending(files.files()),
            ["2 files · 700 KB of 6.6 MB", "1 not sent"]
        );
        files.progress(going, 1_200_000, None);
        assert_eq!(sending(files.files())[0], "2 files · 1.2 of 6.6 MB");
        for file in [going, 2] {
            files.held(file, "You left the channel.".into());
        }
        assert_eq!(sending(files.files()), ["", "3 files not sent"]);
    }

    #[test]
    fn saved_files_count_once_nothing_is_on_its_way() {
        let download = |got: u64, state: Saving| Download {
            shared: None,
            name: "notes.pdf".into(),
            path: None,
            got,
            total: 2_000_000,
            state,
        };
        let running = || Saving::Running(Default::default());
        let failed = || Saving::Failed("The download broke off.".into());
        let mut files = vec![download(500_000, running()), download(0, Saving::Done)];
        assert_eq!(saving(files.iter()), ["1 file · 500 KB of 2.0 MB", ""]);
        files.push(download(0, failed()));
        assert_eq!(saving(files.iter())[1], "1 not saved");
        files.remove(0);
        assert_eq!(saving(files.iter()), ["1 file saved", "1 not saved"]);
        files.remove(0);
        assert_eq!(saving(files.iter()), ["", "1 file not saved"]);
    }
}
