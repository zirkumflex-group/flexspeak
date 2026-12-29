//! The Rune interface: the window, effects that leave the UI thread, and every view.
//!
//! `App::update` keeps the application's rules. Views turn presses into `Message`s through
//! [`send`]; [`dispatch`] runs the message, carries out the returned [`Task`] with the frame's
//! `Tx`, and mirrors the app's text values into the fields that edit them.

mod can3d;
pub mod channel_info;
mod charts;
mod chat;
mod connection;
mod file_card;
mod file_lists;
mod fx;
pub mod groups;
mod home;
pub mod icons;
mod log;
pub mod lyl;
mod members;
mod menus;
mod modals;
pub mod monster;
pub mod notices;
mod onboarding;
mod opening;
mod places;
mod rail;
pub mod scenes;
pub mod sections;
pub mod settings;
mod statistics;
mod streams;
mod theme;
mod video;
pub(crate) use rail::width as rail_width;
pub(crate) use theme::rgb;
pub(crate) use theme::size::SIDEBAR;
mod updates;
mod widgets;

use std::time::{Duration, Instant};

use rune::{AppSpec, Cx, Drag, El, Phase, TextEdit, Tx, Waker, col, el};
use tokio::sync::mpsc;

use crate::{App, Message, Tab, client, shortcuts, usage};

pub use chat::{SHOWN as CHAT_LINES, view as chat_view};
pub use streams::{fullscreen_allowed, others, share_in_words};
pub use theme::Theme;

/// A [`Task::Stream`] job: interim messages go to the callback, the result is the last one.
pub type StreamJob = dyn FnOnce(&dyn Fn(Message)) -> Message + Send;

/// What an update asks the window or a worker thread to do after it returns.
/// How often the one-click share suggestions look for a game again.
const QUICK_SOURCE_REFRESH: Duration = Duration::from_secs(15);
/// How often the devices are read while a page lists them.
pub const DEVICE_REFRESH: Duration = Duration::from_secs(2);
/// How often your voice moves in the voice threshold's slider, as often as the meters do.
const VOICE_REFRESH: Duration = Duration::from_millis(100);

/// A list that hangs open while the pointer rests on what opens it, or on the list: the chat's
/// grouped tabs, its To line and the title bar's connection card. Derived from when the pointer
/// last came or went, so views stay pure.
#[derive(Debug, Clone, Copy, Default)]
pub struct HoverList {
    /// The pointer is over what opens it.
    strip: bool,
    /// The pointer is over the open list.
    card: bool,
    /// Opened from the keyboard, so no pointer will close it.
    pinned: bool,
    pace: Pace,
    was_open: bool,
    changed: Option<Instant>,
    /// What the view last drew, so `poll` redraws when a delay runs out.
    drawn: bool,
}

/// How long the pointer rests on what opens a [`HoverList`] before it opens, and how long the
/// list outlasts the pointer leaving, which forgives a slip and the gap between the two.
#[derive(Debug, Clone, Copy)]
struct Pace {
    open: Duration,
    close: Duration,
}

impl Default for Pace {
    /// For what lies on the pointer's way to something else: crossing it opens nothing.
    fn default() -> Self {
        Self {
            open: Duration::from_millis(160),
            close: Duration::from_millis(280),
        }
    }
}

impl HoverList {
    /// One that opens the moment it is pointed at: a reading you look up, off every path the
    /// pointer usually takes. It is often only crossed, so it goes sooner too.
    pub fn at_once() -> Self {
        Self::paced(0, 150)
    }

    /// One you pick from all the time: open as soon as the pointer stops on it, though not while
    /// it only flies across.
    pub fn quick() -> Self {
        Self::paced(50, 200)
    }

    fn paced(open: u64, close: u64) -> Self {
        Self {
            pace: Pace {
                open: Duration::from_millis(open),
                close: Duration::from_millis(close),
            },
            ..Self::default()
        }
    }

    /// Closes it, wherever the pointer is.
    pub fn close(&mut self) {
        *self = Self {
            pace: self.pace,
            ..Self::default()
        };
    }

    /// The pointer came or went: notes it, and wakes the window just past either delay so the
    /// list is redrawn in its new state.
    fn pointed(&mut self, tx: &mut Tx, change: impl FnOnce(&mut Self)) {
        self.hover(Instant::now(), change);
        for delay in [self.pace.open, self.pace.close] {
            tx.wake_after(delay + Duration::from_millis(10));
        }
    }

    fn inside(&self) -> bool {
        self.strip || self.card
    }

    pub fn open(&self, now: Instant) -> bool {
        let waited = self
            .changed
            .map_or(Duration::ZERO, |at| now.saturating_duration_since(at));
        self.pinned
            || if self.inside() {
                self.was_open || waited >= self.pace.open
            } else {
                self.was_open && waited < self.pace.close
            }
    }

    fn hover(&mut self, now: Instant, change: impl FnOnce(&mut Self)) {
        let (open, inside) = (self.open(now), self.inside());
        change(self);
        if self.inside() != inside {
            self.was_open = open;
            self.changed = Some(now);
        }
    }

    /// A click opens it at once; from the keyboard it stays until it's pressed again.
    fn press(&mut self) {
        if self.inside() {
            self.was_open = true;
        } else {
            self.pinned = !self.pinned;
        }
    }

    /// Whether the list's delay has run out since the last draw.
    fn expired(&mut self, now: Instant) -> bool {
        let open = self.open(now);
        std::mem::replace(&mut self.drawn, open) != open
    }

    fn unpin(&mut self) {
        self.pinned = false;
    }

    /// Closes it for Escape, if it is open. Under the pointer it stays away until that has left
    /// and come back.
    fn put_away(&mut self) -> bool {
        let open = self.open(Instant::now());
        if open {
            self.close();
        }
        open
    }
}

/// What the servers' menu hangs from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServersMenu {
    /// The server's name, in the title bar.
    Name,
    /// The rail's +.
    Rail,
}

/// A message shown while the chat is folded away: over the stage's corner, or on a notice card
/// where the stage isn't in view.
#[derive(Debug, Clone)]
pub struct ChatToast {
    pub entry: crate::chat::Entry,
    /// When it leaves, unless the pointer is holding it.
    pub until: Instant,
}

/// The notice that people hear you, put up as you connected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MicOpen {
    /// The servers whose people do.
    pub servers: Vec<crate::hub::SessionId>,
    pub until: Instant,
}

/// How long a notice about your microphone stays.
pub const MIC_NOTICE: Duration = Duration::from_secs(8);
/// The notice that you're muted comes at most this often,
pub const MUTED_TALK_GAP: Duration = Duration::from_secs(60);
/// and not this soon after you muted yourself.
pub const JUST_MUTED: Duration = Duration::from_secs(10);

impl ChatToast {
    pub const SHOWN: Duration = Duration::from_secs(5);
    /// How long it stays once the pointer lets go of it.
    const AFTER_HOVER: Duration = Duration::from_secs(2);
}

/// Which groups the dialog about somebody's shows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum GroupsTab {
    #[default]
    Server,
    Channel,
}

pub enum Task {
    None,
    Batch(Vec<Task>),
    Exit,
    Copy(String),
    Focus(Field),
    /// The system's file picker, for files to send in chat.
    PickFiles,
    /// The same, for identities TeamSpeak exported.
    PickIdentityFiles,
    /// The same, for a server's picture. The number says which choice the answer belongs to.
    PickServerIcon(u64),
    /// The system's save dialog for a file sent in chat, offering its name; the answer comes
    /// back as `Message::ChatDownloadTo`.
    SaveChatFile {
        token: String,
        name: String,
    },
    /// Opens a web address in the browser.
    OpenUrl(String),
    /// Shows a file selected in its folder.
    Reveal(std::path::PathBuf),
    /// Blocking work for a worker thread; its message returns to the UI thread.
    Perform(Box<dyn FnOnce() -> Message + Send>),
    /// Blocking work for a worker thread that reports along the way: it gets a sender for
    /// interim messages (download progress) and returns its final one.
    Stream(Box<StreamJob>),
    /// A session's backend events, forwarded until the worker closes the channel.
    Events(crate::hub::SessionId, mpsc::Receiver<client::Event>),
    /// The system's open dialog, for TeamSpeak whisper lists to import.
    ChooseWhisperLists,
    /// Brings a row into view in the list that scrolls, both by their keys.
    ScrollTo(&'static str, String),
}

impl Task {
    pub fn none() -> Self {
        Self::None
    }

    pub fn batch(tasks: impl IntoIterator<Item = Task>) -> Self {
        Self::Batch(tasks.into_iter().collect())
    }

    /// Runs `future` to completion on a worker's own current-thread runtime.
    pub fn perform<T: Send + 'static>(
        future: impl Future<Output = T> + Send + 'static,
        map: impl FnOnce(T) -> Message + Send + 'static,
    ) -> Self {
        Self::Perform(Box::new(move || {
            let output = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map(|runtime| runtime.block_on(future));
            match output {
                Ok(value) => map(value),
                // Report through the normal alert path rather than losing the request.
                Err(error) => Message::Alert(crate::alerts::Source::Worker, not_started(&error)),
            }
        }))
    }
}

impl Task {
    pub fn stream(job: impl FnOnce(&dyn Fn(Message)) -> Message + Send + 'static) -> Self {
        Self::Stream(Box::new(job))
    }
}

/// Text fields whose keyboard focus an update can request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    ChannelPassword,
    PokeMessage,
    AwayMessage,
    ModerationReason,
    GroupSearch,
}

/// Members being dragged onto a channel.
#[derive(Debug, Clone, PartialEq)]
pub struct MemberDrag {
    pub ids: Vec<u16>,
    /// The pointer, in window points.
    pub at: (f32, f32),
    /// The channel under the pointer, where a drop would move them.
    pub target: Option<u64>,
}

/// A watched stream being dragged onto another to trade places.
#[derive(Debug, Clone, PartialEq)]
pub struct TileDrag {
    pub id: String,
    /// The pointer, in window points.
    pub at: (f32, f32),
    /// The watched stream under the pointer, which a drop would trade places with.
    pub target: Option<String>,
}

/// A click on a watched stream.
#[derive(Debug, Clone)]
pub struct TileClick {
    pub id: String,
    /// Where, in window points.
    pub at: (f32, f32),
    pub when: Instant,
    /// The stage as it was before the click changed it.
    pub before: crate::streaming::Arrangement,
}

/// Who the volume dialog is adjusting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserVolumeTarget {
    pub uid: String,
    pub name: String,
}

/// Interface-only state: field editors and the open picker.
pub struct UiState {
    pub user_volume: Option<UserVolumeTarget>,
    /// The servers' menu is open, and what it hangs from.
    pub servers_menu: Option<ServersMenu>,
    /// The menu open at your shares in the sidebar, and what it belongs to.
    pub share_menu: Option<ShareMenu>,
    pub address: TextEdit,
    pub nickname: TextEdit,
    pub password: TextEdit,
    pub channel_password: TextEdit,
    pub key_capture: TextEdit,
    pub settings_search: TextEdit,
    /// Which Settings search result the arrow keys and the pointer are on.
    pub settings_pick: usize,
    /// The row a search result opened, by its key, marked until that jump's timer clears it.
    pub settings_target: Option<(String, u64)>,
    /// How many search results have been opened, which tells their timers apart.
    pub settings_jumps: u64,
    /// What of the channel tree is in sight, and whether it is being scrolled.
    pub(super) tree: home::Sight,
    /// Find Me was picked: your own row in the channels is marked until its timer clears it.
    pub found_me: bool,
    /// How often it was, which tells those timers apart.
    pub finds: u64,
    pub monster_search: TextEdit,
    pub monster_email: TextEdit,
    pub monster_login_code: TextEdit,
    pub monster_name: TextEdit,
    /// Where dragging has left the large can on the Monster page.
    pub can_spin: can3d::Spin,
    /// The card the pointer is over there, by its key, whose can leans toward it.
    pub can_hover: Option<String>,
    /// The search over the album on its Flavours tab.
    pub monster_album_search: TextEdit,
    /// What is picked and pointed at there.
    pub monster: monster::Page,
    /// The minute the caffeine figures were last drawn for; they follow the clock.
    pub monster_minute: i64,
    /// The moment being read off the caffeine chart, by the pointer or the arrow keys, in
    /// Unix seconds.
    pub caffeine_hover: Option<i64>,
    /// The switches under the caffeine chart are unfolded.
    pub caffeine_options: bool,
    /// The question before your usage data, or your account, is deleted for good.
    pub recap_delete: bool,
    pub account_delete: bool,
    pub server_name: TextEdit,
    pub server_nickname: TextEdit,
    pub whisper_name: TextEdit,
    /// The search for people, channels and groups to whisper to.
    pub whisper_search: TextEdit,
    pub server_address: TextEdit,
    pub server_password: TextEdit,
    /// The password prompt a server's refusal opens.
    pub prompt_password: TextEdit,
    pub poke_message: TextEdit,
    /// What you write back on the card of whoever poked you.
    pub poke_reply: TextEdit,
    /// The search in the dialog with somebody's groups.
    pub group_search: TextEdit,
    pub away_message: TextEdit,
    pub moderation_reason: TextEdit,
    /// The device or source picker whose list is open.
    pub open: Option<&'static str>,
    /// The member a context menu is open for, and where it opened.
    pub member_menu: Option<(u16, rune::PointerPress)>,
    /// The member menu shows its Stats page instead of its actions.
    pub member_stats: bool,
    /// The server in the rail a context menu is open for, and where it opened.
    pub rail_menu: Option<(crate::hub::SessionId, rune::PointerPress)>,
    /// The channel a context menu is open for, and where it opened.
    pub channel_menu: Option<(u64, rune::PointerPress)>,
    /// It shows About Channel instead of its actions.
    pub channel_about: bool,
    /// The context menu's Move submenu is open.
    pub move_menu: bool,
    /// The Whisper submenu of a person's or channel's menu is open.
    pub whisper_menu: bool,
    /// The member menu's Manage submenu is open.
    pub manage_menu: bool,
    pub chat_input: TextEdit,
    /// The search over the chat's lines.
    pub chat_search: TextEdit,
    /// A line to bring into the middle of the chat once it is drawn, by its id.
    pub chat_reveal: Option<u64>,
    /// A message line's menu is open: the line's id, and where it was right-clicked.
    pub chat_line_menu: Option<(u64, rune::PointerPress)>,
    /// The web address in the chat the pointer is on, and the line it is in.
    pub chat_link: Option<(u64, String)>,
    /// The history is scrolled back from its newest line, so new lines stay unread.
    pub chat_back: bool,
    /// What the chat showed when that was last known (`chat::view`).
    pub chat_view: String,
    /// Where the side-by-side bar and its tabs lie, to find tabs scrolled out of sight.
    pub chat_strip: ChatStrip,
    /// When the chat's button opened it, whose second click lands on what is under it by then.
    pub chat_opened: Option<Instant>,
    /// While the chat's top edge is dragged: the height it had before, as settings keep it.
    pub chat_before: Option<Option<u16>>,
    /// The same for the line beside the sidebar, where the large chat lets it be dragged.
    pub side_before: Option<Option<u16>>,
    pub chat_toast: Option<ChatToast>,
    /// The pointer is over the new message, which keeps it up.
    pub chat_toast_hover: bool,
    /// The notice that your microphone came on with a server.
    pub mic_open: Option<MicOpen>,
    /// The rail stays although one server is left, since the other went by itself.
    pub rail_kept: bool,
    /// The notice that you're muted, put up because you talked, and when it goes.
    pub muted_talk: Option<Instant>,
    /// Until then you may talk while muted without being told.
    pub muted_talk_after: Option<Instant>,
    /// The card under the title bar's connection reading.
    pub connection_card: HoverList,
    /// The lists that open under the pointer in the chat: the channel group, the people
    /// group, and the message box's choice of where to send (`chat::List`).
    pub chat_lists: [HoverList; 3],
    /// Clear History was pressed once and waits for the press that confirms it.
    pub chat_clear_armed: bool,
    /// It couldn't clear the history the last time, which its row says.
    pub chat_clear_failed: bool,
    /// Files are being dragged over the chat, to send there.
    pub chat_drop: bool,
    /// The lists of files over the message box that were opened or folded by hand.
    pub chat_files: file_lists::Picked,
    /// What one click can share, refreshed while you could go live.
    pub quick_sources: Vec<crate::streaming::publishing::ShareSource>,
    /// The game windows shared so far. The list above has a game only while its window is open
    /// in front of other games.
    pub shared_games: Vec<crate::streaming::publishing::SourceKind>,
    pub quick_checking: bool,
    pub next_quick_check: Instant,
    /// The devices are being read (`App::read_devices`), and when to do so next while a page
    /// that lists them is on screen.
    pub reading_devices: bool,
    pub next_device_read: Instant,
    /// Whether the page with the sound packs was open when TeamSpeak's were last looked for;
    /// `None` before the first look, at launch.
    pub sounds_listed: Option<bool>,
    pub drag: Option<MemberDrag>,
    pub tile_drag: Option<TileDrag>,
    /// The update notice lists what's new. A press opens it, so nothing moves on the way to its
    /// buttons.
    pub update_notes: bool,
    /// Whether the pointer is over the streams, which shows their toolbar.
    pub streams_hover: bool,
    /// When the pointer last moved over the streams; their overlays hide once it rests.
    pub streams_moved: Instant,
    /// What a touchpad has turned a stream's volume by, short of a whole percent.
    pub wheel_rest: f32,
    /// The pointer has rested over the streams long enough to hide their overlays.
    pub streams_idle: bool,
    /// Where the pointer last was over the streams. Resting, it takes a real movement from here
    /// to bring the overlays back.
    pub streams_at: (f32, f32),
    /// The bar or toolbar over the streams that has the pointer, which keeps the overlays up.
    pub streams_bar_hover: Option<&'static str>,
    /// The menu that is open on the stage: a stream's, by its id, or the stage's own.
    pub stream_menu: Option<StreamMenu>,
    /// Where a right-click opened it, in window points. `None` when its ⋯ button did.
    pub stream_menu_at: Option<rune::PointerPress>,
    /// A bar that stays for a moment wherever the pointer is.
    pub bar_hold: Option<BarHold>,
    /// The stream tile under the pointer, which shows its bar over its picture.
    pub stream_hover: Option<String>,
    /// The last click on a stream, which the next one may make a double-click.
    pub tile_click: Option<TileClick>,
    /// When the handle brought the small streams back, and where on the stage it was pressed,
    /// for as long as a double-click takes.
    pub streams_unfolded: Option<(Instant, (f32, f32))>,
    /// The streams fill the screen: `Some` holds how the stage was arranged before, to put it
    /// back after.
    pub fullscreen: Option<crate::streaming::Arrangement>,
    /// Whether the window was last asked to go full screen, so it is asked only on a change.
    pub window_fullscreen: bool,
    /// The share dialog shows its Advanced tab: resolution, frame rate and bitrates one by one.
    pub share_advanced: bool,
    /// The share dialog's Screen, Window or Camera choice while nothing of that kind is picked.
    pub share_group: Option<crate::streaming::publishing::SourceGroup>,
    /// Whether the pointer is over the window's close button, which turns its glyph white.
    #[cfg(windows)]
    pub close_hover: bool,
    /// While the splitter over the sidebar's log is dragged: how it stood before.
    pub log_before: Option<crate::settings::LogPane>,
    pub log_people: bool,
    pub log_search: TextEdit,
    /// The first frame still has to build the frosted backdrop's pipelines.
    pub warm_blur: bool,
    /// Nobody could see the window at the last poll: hidden in the tray, or minimized.
    pub unseen: bool,
    /// What's New in Settings lists every release, not only the latest.
    pub changelog_open: bool,
    /// The parts of Settings that start folded and are open.
    pub unfolded: std::collections::BTreeSet<settings::Fold>,
    /// Whether More Themes in Settings stands open. Until it is pressed, it does for whoever
    /// uses one of them.
    pub more_themes: Option<bool>,
    /// Statistics shows what the app itself spends its time and memory on.
    pub app_internals: bool,
    /// Where the current press started, in window points.
    pub press_point: (f32, f32),
    /// The window position of the member row or stream last under the pointer, to place drags.
    pub row_origin: (f32, f32),
    /// The interface size `App::window_size` was last laid out at, so the window's own size in
    /// its points is `window_size` times this.
    pub window_zoom: f32,
    /// Animations are off, by the setting here or the system's own, as the view last found it.
    pub reduced_motion: bool,
    /// What the microphone meters show; see `App::microphone_meter` and `App::input_meter`.
    pub microphone_meter: rune::Live<f32>,
    pub input_meter: rune::Live<f32>,
    /// Your voice as the voice gate last compared it, in dBFS, while the voice threshold is on
    /// screen and the devices are open; and where that is in the threshold's slider: under the
    /// handle, and past it.
    pub voice_db: Option<f32>,
    pub voice_meter: [rune::Live<f32>; 2],
}

impl UiState {
    /// Closes the chat's lists, wherever the pointer is.
    pub fn close_chat_lists(&mut self) {
        self.chat_lists.iter_mut().for_each(HoverList::close);
        self.chat_files = file_lists::Picked::default();
    }
}

impl Default for UiState {
    fn default() -> Self {
        Self {
            servers_menu: None,
            share_menu: None,
            address: TextEdit::new(""),
            nickname: TextEdit::new(""),
            password: TextEdit::new("").secure(),
            channel_password: TextEdit::new("").secure(),
            key_capture: TextEdit::new(""),
            settings_search: TextEdit::new(""),
            settings_pick: 0,
            settings_target: None,
            settings_jumps: 0,
            tree: home::Sight::default(),
            found_me: false,
            finds: 0,
            monster_search: TextEdit::new(""),
            monster_email: TextEdit::new(""),
            monster_login_code: TextEdit::new(""),
            monster_name: TextEdit::new(""),
            can_spin: can3d::Spin::default(),
            can_hover: None,
            monster_album_search: TextEdit::new(""),
            monster: monster::Page::default(),
            monster_minute: 0,
            caffeine_hover: None,
            caffeine_options: false,
            recap_delete: false,
            account_delete: false,
            server_name: TextEdit::new(""),
            server_nickname: TextEdit::new(""),
            whisper_name: TextEdit::new(""),
            whisper_search: TextEdit::new(""),
            server_address: TextEdit::new(""),
            server_password: TextEdit::new("").secure(),
            prompt_password: TextEdit::new("").secure(),
            poke_message: TextEdit::new(""),
            poke_reply: TextEdit::new(""),
            group_search: TextEdit::new(""),
            away_message: TextEdit::new(""),
            moderation_reason: TextEdit::new(""),
            open: None,
            member_menu: None,
            member_stats: false,
            rail_menu: None,
            channel_menu: None,
            channel_about: false,
            move_menu: false,
            whisper_menu: false,
            manage_menu: false,
            chat_input: TextEdit::new(""),
            chat_line_menu: None,
            chat_link: None,
            chat_back: false,
            chat_view: String::new(),
            chat_strip: ChatStrip::default(),
            chat_opened: None,
            streams_unfolded: None,
            chat_before: None,
            side_before: None,
            chat_toast: None,
            chat_toast_hover: false,
            mic_open: None,
            rail_kept: false,
            muted_talk: None,
            muted_talk_after: None,
            connection_card: HoverList::at_once(),
            // The message box's list opens over what is being read, on the way into the field.
            chat_lists: [HoverList::quick(), HoverList::quick(), HoverList::default()],
            chat_clear_armed: false,
            chat_clear_failed: false,
            chat_drop: false,
            chat_files: file_lists::Picked::default(),
            quick_sources: Vec::new(),
            shared_games: Vec::new(),
            quick_checking: false,
            next_quick_check: Instant::now(),
            reading_devices: false,
            next_device_read: Instant::now(),
            sounds_listed: None,
            drag: None,
            tile_drag: None,
            update_notes: false,
            streams_hover: false,
            streams_moved: Instant::now(),
            wheel_rest: 0.0,
            streams_idle: false,
            streams_at: (0.0, 0.0),
            streams_bar_hover: None,
            stream_menu: None,
            stream_menu_at: None,
            bar_hold: None,
            stream_hover: None,
            tile_click: None,
            fullscreen: None,
            window_fullscreen: false,
            share_advanced: false,
            share_group: None,
            #[cfg(windows)]
            close_hover: false,
            log_before: None,
            log_people: false,
            log_search: TextEdit::new(""),
            chat_search: TextEdit::new(""),
            chat_reveal: None,
            warm_blur: true,
            window_zoom: 1.0,
            reduced_motion: false,
            microphone_meter: rune::Live::new(0.0),
            input_meter: rune::Live::new(0.0),
            voice_db: None,
            voice_meter: [rune::Live::new(0.0), rune::Live::new(0.0)],
            unseen: false,
            changelog_open: false,
            unfolded: std::collections::BTreeSet::new(),
            more_themes: None,
            app_internals: false,
            user_volume: None,
            press_point: (0.0, 0.0),
            row_origin: (0.0, 0.0),
        }
    }
}

/// What a menu on the stage belongs to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StreamMenu {
    /// The whole stage: the button in the header over several streams.
    Stage,
    /// One stream you watch, by its id: the button on its bar, or a right-click on it.
    Stream(String),
    /// One you could watch, by its id: a right-click on its box.
    Offer(String),
    /// Those you put away one by one: the button that counts them.
    Hidden,
}

/// What a menu of the live bar in the sidebar belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShareMenu {
    /// One running share, by its key: who watches it, and its settings.
    Share(u64),
    /// The + beside Live: what else can go live with one press.
    Another,
}

/// A stream's bar held up for a moment: as its menu closes, until the pointer is known to be
/// over the picture again, and while the wheel or a key turns its sound.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BarHold {
    pub of: StreamMenu,
    pub until: Instant,
    /// Its sound is being turned, so even a small tile's bar has the figure.
    pub volume: bool,
}

/// The side-by-side chat bar as last laid out: `[x, y, w, h]` in window points.
#[derive(Default)]
pub struct ChatStrip {
    /// The scrolling viewport.
    pub bar: [f32; 4],
    /// The row of tabs inside it, which moves as it scrolls.
    pub content: [f32; 4],
    pub tabs: std::collections::HashMap<String, [f32; 4]>,
    /// The open conversation's tab is kept in view: from when it comes up until the tabs are
    /// scrolled by hand.
    pub follows: bool,
}

impl ChatStrip {
    /// How far the tabs are scrolled, and how far they can go.
    pub fn offset(&self) -> (f32, f32) {
        let offset = self.bar[0] - self.content[0];
        (offset, (self.content[2] - self.bar[2]).max(0.0))
    }

    /// Whether the tab keyed `key` is at least partly out of sight.
    pub fn hides(&self, key: &str) -> bool {
        let [x, _, w, _] = self.bar;
        self.tabs
            .get(key)
            .is_some_and(|tab| tab[0] < x - 1.0 || tab[0] + tab[2] > x + w + 1.0)
    }
}

fn mirror(edit: &mut TextEdit, value: &str) {
    if edit.text != value {
        edit.replace_text(value);
    }
}

impl App {
    /// Where the back button and Escape go from a utility page: up a level, then the server.
    pub(crate) fn back(&self) -> Message {
        match self.monster.section.parent() {
            Some(section) if self.tab == Tab::Monster => Message::MonsterShow(section),
            _ => Message::ShowTab(Tab::Home),
        }
    }

    /// Shows the app's current values in their editors. The app's strings stay authoritative,
    /// so an edit `update` rejects (a locked field while connected) is reverted here.
    pub(crate) fn sync_fields(&mut self) {
        mirror(&mut self.ui.address, &self.address);
        mirror(&mut self.ui.nickname, &self.nickname);
        mirror(&mut self.ui.password, &self.password);
        let channel_password = self.server().channel_password.clone();
        mirror(&mut self.ui.channel_password, &channel_password);
        mirror(&mut self.ui.key_capture, "");
        mirror(&mut self.ui.settings_search, &self.settings_query);
        mirror(&mut self.ui.monster_search, &self.monster.query);
        mirror(
            &mut self.ui.monster_album_search,
            &self.ui.monster.album_query,
        );
        let log_query = self.server().log.query().to_owned();
        mirror(&mut self.ui.log_search, &log_query);
        let chat_query = self.server().chat.query.clone();
        mirror(&mut self.ui.chat_search, &chat_query);
        let editor = self.server_editor.clone().unwrap_or_default();
        mirror(&mut self.ui.server_name, &editor.name);
        mirror(&mut self.ui.server_nickname, &editor.nickname);
        mirror(&mut self.ui.server_address, &editor.address);
        mirror(&mut self.ui.server_password, &editor.password);
        let whisper = self.whisper_editor.as_ref();
        let typed = |editor: &'_ crate::whisper_app::Editor| {
            (editor.list.name.clone(), editor.query.clone())
        };
        let (name, query) = whisper.map(typed).unwrap_or_default();
        mirror(&mut self.ui.whisper_name, &name);
        mirror(&mut self.ui.whisper_search, &query);
        let prompt = self
            .server_password_prompts
            .front()
            .map_or(String::new(), |prompt| prompt.password.clone());
        mirror(&mut self.ui.prompt_password, &prompt);
        let poke = self
            .server()
            .poke
            .as_ref()
            .map_or(String::new(), |draft| draft.message.clone());
        mirror(&mut self.ui.poke_message, &poke);
        let reply = self.server().pokes.draft().to_owned();
        mirror(&mut self.ui.poke_reply, &reply);
        let groups = self.server().group_edit.as_ref();
        let group_query = groups.map_or(String::new(), |draft| draft.query.clone());
        mirror(&mut self.ui.group_search, &group_query);
        let away = self.server().away_draft.clone().unwrap_or_default();
        mirror(&mut self.ui.away_message, &away);
        let reason = self
            .server()
            .moderation
            .as_ref()
            .map_or(String::new(), |draft| draft.reason.clone());
        mirror(&mut self.ui.moderation_reason, &reason);
        let draft = self.server().chat.draft.clone();
        mirror(&mut self.ui.chat_input, &draft);
        let there = file_lists::Files::ALL.map(|list| list.count(self) > 0);
        self.ui.chat_files.keep(there);
    }
}

impl UiState {
    /// Closes the member menu, with its Stats page and submenus.
    pub fn close_member_menu(&mut self) {
        self.member_menu = None;
        self.member_stats = false;
        self.move_menu = false;
        self.whisper_menu = false;
        self.manage_menu = false;
    }

    /// Closes everything that is about people or channels of the server on screen.
    pub fn close_people(&mut self) {
        self.close_member_menu();
        self.close_channel_menu();
        self.drag = None;
    }

    pub fn close_channel_menu(&mut self) {
        self.channel_menu = None;
        self.channel_about = false;
        self.whisper_menu = false;
    }

    /// Closes what is about somebody or a channel that is no longer in the tree. Left open, it
    /// would come up again by itself with the next one to get that number.
    pub fn close_absent(&mut self, state: &client::Snapshot) {
        let members = state.channels.iter().flat_map(|channel| &channel.members);
        let here = |id: u16| members.clone().any(|member| member.id == id);
        if self.member_menu.is_some_and(|(id, _)| !here(id)) {
            self.close_member_menu();
        }
        // The next move of the pointer picks up whoever is left.
        if (self.drag.as_ref()).is_some_and(|drag| !drag.ids.iter().all(|id| here(*id))) {
            self.drag = None;
        }
        let there = |id: u64| state.channels.iter().any(|channel| channel.id == id);
        if self.channel_menu.is_some_and(|(id, _)| !there(id)) {
            self.close_channel_menu();
        }
    }
}

/// How long a row you were taken to stays marked: a setting you searched for, or your own.
pub const MARKED: Duration = Duration::from_millis(1800);

/// Runs one message on the UI thread and carries out what it returns.
pub fn dispatch(s: &mut App, tx: &mut Tx, message: Message) {
    let closing = matches!(message, Message::DismissPoke(_) | Message::SendPokeReply);
    let waiting = s.server().pokes.len();
    if !dispatch_visible(s, tx, message) {
        tx.live_only();
    }
    // Rune hands the keyboard of a card that goes to what is beside it, the next one's field or
    // close button, and what you type on would answer or close that.
    if closing && s.server().pokes.len() < waiting {
        tx.blur();
    }
}

/// `dispatch`, saying whether the message changed anything on screen. Backend updates
/// deliver through `update_if` with this, since `live_only` can't stop their commit.
fn dispatch_visible(s: &mut App, tx: &mut Tx, message: Message) -> bool {
    let invisible = match &message {
        // Nothing a server says can show while the window is in the tray or minimized. The
        // state still changes, and `poll` redraws once when the window is back.
        Message::Backend(..) if s.ui.unseen => true,
        // The meter moves by itself (`App::microphone_meter`). Statistics shows the counters and
        // buffer sizes that come with it.
        Message::Backend(
            id,
            crate::client::Event::Meter {
                sent,
                received,
                audio_buffer_bytes,
                ..
            },
        ) => s.session(*id).is_none_or(|session| {
            s.tab != Tab::Statistics
                || (session.sent == *sent
                    && session.received == *received
                    && (s.active != Some(*id) || s.audio_buffer_bytes == *audio_buffer_bytes))
        }),
        // Comes once a second, as the tick does that redraws a connected window anyway. Drawing
        // it as well is only worth it where its numbers are on show, or for news (below).
        Message::Backend(_, crate::client::Event::Usage { .. }) => {
            s.tab != Tab::Statistics && !connection::open(s)
        }
        _ => false,
    };
    let connection = connection_shown(s);
    // Which tab is open, and what stands around the bar of tabs: under another page, in full
    // screen or after a search it is a new one, which starts at its first tab.
    let conversation = |s: &App| {
        let chat = &s.server().chat;
        let tab = (!chat.everything).then(|| chat.target.clone());
        let around = (
            (s.chat_folded(), s.chat_fills()),
            chat.searching,
            s.tab,
            s.ui.fullscreen.is_some(),
        );
        (s.active, tab, around)
    };
    let open = conversation(s);
    let fills = s.chat_fills();
    // Nobody who comes or goes moves what you are looking at.
    let people = matches!(&message, Message::Backend(_, client::Event::State(_)));
    let watched = (people && !s.ui.unseen).then(|| home::Watched::now(s, tx));
    let watched = watched.flatten();
    let place = (s.active, s.server().own_place());
    let finds = s.ui.finds;
    let task = s.update(message);
    // The large chat gives its place to a stream and takes it back: what it shows is read.
    if s.chat_fills() != fills {
        s.chat_seen();
    }
    // Arriving on a server, or being moved, brings your own row into view in a long tree, and so
    // does looking for yourself.
    let now = (s.active, s.server().own_place());
    if let (_, Some((_, me))) = now {
        let row = format!("member-{me}");
        if s.ui.finds != finds {
            tx.scroll_center_in("channel-scroll", row);
            s.ui.tree.glides(tx);
        } else if now != place {
            s.ui.tree.shows_you(watched.is_some(), row, tx);
        }
    }
    // It glides to where you are now, unless that waits for what you are looking at.
    let goes = now != place && watched.is_none();
    if let Some(watched) = watched {
        watched.hold(s, tx);
    }
    if people && !s.ui.unseen && !goes {
        home::Sight::closes_up(tx);
    }
    // Its tab may be scrolled out of the bar, however the conversation came up: a poke's Reply,
    // a notification, the chat unfolding.
    if conversation(s) != open {
        s.ui.chat_strip.follows = true;
        chat::show_open_tab(s, tx);
    }
    if let Some(id) = s.ui.chat_reveal.take() {
        tx.scroll_center(format!("chat-{id}"));
    }
    // A card put in the Monster page's cabinet, or opened there, is brought into view.
    if std::mem::take(&mut s.ui.monster.show_stage) {
        tx.scroll_into_view("stage-band");
    }
    execute(s, tx, task);
    // A can being opened runs on the window's clock, which its motion runs on too, so its beats
    // and what they move can't drift apart. `poll` moves it on.
    if let Some(due) = s.monster.reveal_due(tx.clock()) {
        tx.wake_at(due);
    }
    s.sync_fields();
    s.microphone_meter();
    s.input_meter();
    s.sync_push_to_talk();
    sync_tray(s);
    sync_fullscreen(s, tx);
    !invisible || (!s.ui.unseen && connection != connection_shown(s))
}

/// The system has no room for another job beside the window's own.
fn not_started(error: &std::io::Error) -> String {
    format!(
        "Flexspeak can't work in the background: {}.",
        crate::file_words::why(error)
    )
}

/// The system's own dialog for choosing a file.
fn no_dialog(error: &rune::FileDialogError) -> String {
    tracing::warn!(%error, "no file dialog");
    "The dialog for choosing a file didn't open. Try again.".into()
}

/// How the connection looks outside its own card: the header's dot, and the band over a server
/// that stopped answering. A change of either shows at once.
fn connection_shown(s: &App) -> (usage::Health, &'static str, Option<usage::Health>) {
    let (health, label, _) = s.connection_status();
    (health, label, home::unstable(s).map(|(_, health)| health))
}

/// Takes the window full screen while a stream should fill it, and back when it ends: you
/// left, the streams stopped or another page opened.
fn sync_fullscreen(s: &mut App, tx: &mut Tx) {
    if !streams::fullscreen_allowed(s)
        && let Some(before) = s.ui.fullscreen.take()
    {
        s.server_mut().streaming.arrange(before);
    }
    let want = s.ui.fullscreen.is_some();
    if want != s.ui.window_fullscreen {
        // Full screen, the window has no place of its own to measure; what it had is kept.
        if want && let Some(place) = crate::window_place::current() {
            s.window_place = Some(place);
        }
        s.ui.window_fullscreen = want;
        tx.set_full_screen(want);
    }
}

/// Keeps the notification-area icon in step with the servers. Cheap when nothing
/// changed: the icon is redrawn only when its state does.
fn sync_tray(s: &App) {
    let handle = s.handle.clone();
    crate::tray::sync(s.tray_status(), move || {
        let handle = handle?;
        Some(move |action| tray_action(&handle, action))
    });
}

/// Runs on the tray's event handler, so everything but Show goes through the UI thread.
fn tray_action(handle: &rune::AppHandle<App>, action: crate::tray::Action) {
    use crate::tray::Action;
    let message = match action {
        Action::Show => return handle.open(),
        Action::Mute => Message::Mute,
        Action::Deafen => Message::Deafen,
        Action::Disconnect => Message::TrayDisconnect,
        Action::Quit => Message::TrayQuit,
    };
    handle.update(move |s, tx| dispatch(s, tx, message));
}

/// A press handler that sends `message`.
pub fn send(message: Message) -> impl Fn(&mut App, &mut Tx) + Clone + 'static {
    move |s: &mut App, tx: &mut Tx| dispatch(s, tx, message.clone())
}

fn execute(s: &mut App, tx: &mut Tx, task: Task) {
    match task {
        Task::None => {}
        Task::Batch(tasks) => {
            for task in tasks {
                execute(s, tx, task);
            }
        }
        Task::Exit => tx.quit(),
        Task::ChooseWhisperLists => {
            let options = rune::FileDialogOptions {
                title: "Import Whisper Lists".into(),
                ..Default::default()
            }
            .filter("TeamSpeak whisper list", &["whisperlist"]);
            tx.open_file(options, |s: &mut App, result, tx| match result {
                Ok(Some(path)) => dispatch(
                    s,
                    tx,
                    Message::Whisper(crate::whisper_app::Msg::ImportFiles(vec![path])),
                ),
                Ok(None) => {}
                Err(error) => {
                    if let Some(import) = &mut s.whisper_import {
                        import.error = Some(no_dialog(&error));
                    }
                }
            });
        }
        Task::Copy(text) => tx.copy(text),
        Task::ScrollTo(list, row) => tx.scroll_into_view_in(list, row),
        Task::PickFiles => {
            let options = rune::FileDialogOptions {
                title: "Add Files".into(),
                ..Default::default()
            };
            tx.open_files(options, |s: &mut App, picked, tx| match picked {
                Ok(Some(paths)) => dispatch(s, tx, Message::ChatFiles(paths)),
                Ok(None) => {}
                Err(error) => dispatch(
                    s,
                    tx,
                    Message::Alert(crate::alerts::Source::Chat, no_dialog(&error)),
                ),
            });
        }
        Task::PickIdentityFiles => {
            let options = rune::FileDialogOptions {
                title: "Import Identities".into(),
                ..Default::default()
            };
            tx.open_files(options, |s: &mut App, picked, tx| match picked {
                Ok(Some(paths)) => dispatch(s, tx, Message::IdentityFiles(paths)),
                Ok(None) => {}
                Err(error) => {
                    s.identities.note = Some(Err(no_dialog(&error)));
                }
            });
        }
        Task::PickServerIcon(pick) => {
            let options = rune::FileDialogOptions {
                title: "Choose Picture".into(),
                filters: vec![(
                    "Pictures".into(),
                    ["png", "jpg", "jpeg", "webp", "gif", "bmp"]
                        .map(String::from)
                        .into(),
                )],
                ..Default::default()
            };
            tx.open_file(options, move |s: &mut App, picked, tx| match picked {
                Ok(path) => dispatch(s, tx, Message::ServerIconFile(pick, path)),
                Err(error) => {
                    dispatch(s, tx, Message::ServerIconRead(pick, Err(no_dialog(&error))));
                }
            });
        }
        Task::SaveChatFile { token, name } => {
            let options = rune::FileDialogOptions {
                title: "Save File".into(),
                directory: directories::UserDirs::new()
                    .and_then(|dirs| dirs.download_dir().map(std::path::Path::to_path_buf)),
                file_name: Some(name),
                ..Default::default()
            };
            tx.save_file(options, move |s: &mut App, picked, tx| {
                let place = picked.map_err(|error| {
                    tracing::warn!(%error, "no file dialog");
                    "The dialog for saving it didn't open.".to_owned()
                });
                dispatch(s, tx, Message::ChatDownloadTo(token, place));
            });
        }
        Task::OpenUrl(url) => open_link(s, &url, tx),
        Task::Reveal(path) => {
            // The system says nothing of a file that has gone since.
            let detail = if path.exists() {
                tx.reveal_path(&path).err().map(|error| {
                    tracing::warn!(%error, "a folder didn't open");
                    format!("Look for {} yourself.", path.display())
                })
            } else {
                Some("The file isn't there any more.".into())
            };
            if let Some(detail) = detail {
                dispatch(s, tx, Message::Alert(crate::alerts::Source::Folder, detail));
            }
        }
        Task::Focus(Field::ChannelPassword) => s.ui.channel_password.focused = true,
        Task::Focus(Field::PokeMessage) => s.ui.poke_message.focused = true,
        Task::Focus(Field::AwayMessage) => s.ui.away_message.focused = true,
        Task::Focus(Field::ModerationReason) => s.ui.moderation_reason.focused = true,
        Task::Focus(Field::GroupSearch) => s.ui.group_search.focused = true,
        Task::Perform(job) => {
            let handle = s.handle.clone();
            let spawned = std::thread::Builder::new()
                .name("flexspeak-task".into())
                .spawn(move || {
                    let message = job();
                    if let Some(handle) = handle {
                        handle.update(move |s, tx| dispatch(s, tx, message));
                    }
                });
            if let Err(error) = spawned {
                (s.alerts).raise(crate::alerts::Source::Worker, not_started(&error));
            }
        }
        Task::Stream(job) => {
            let handle = s.handle.clone();
            let spawned = std::thread::Builder::new()
                .name("flexspeak-task".into())
                .spawn(move || {
                    let deliver = |message: Message| {
                        if let Some(handle) = &handle {
                            handle.update(move |s, tx| dispatch(s, tx, message));
                        }
                    };
                    let message = job(&deliver);
                    deliver(message);
                });
            if let Err(error) = spawned {
                (s.alerts).raise(crate::alerts::Source::Worker, not_started(&error));
            }
        }
        Task::Events(id, mut events) => {
            let Some(handle) = s.handle.clone() else {
                return;
            };
            let spawned = std::thread::Builder::new()
                .name("flexspeak-events".into())
                .spawn(move || {
                    while let Some(event) = events.blocking_recv() {
                        let mut batch = vec![event];
                        // Bound the drain to the events already queued, so a busy producer
                        // cannot postpone delivery indefinitely.
                        for _ in 0..events.len() {
                            let Ok(event) = events.try_recv() else {
                                break;
                            };
                            batch.push(event);
                        }
                        // One visible event redraws the batch, wherever it falls in it.
                        handle.update_if(move |s, tx| {
                            batch.into_iter().fold(false, |visible, event| {
                                dispatch_visible(s, tx, Message::Backend(id, event)) | visible
                            })
                        });
                    }
                });
            if let Err(error) = spawned {
                (s.alerts).raise(crate::alerts::Source::Worker, not_started(&error));
            }
        }
    }
}

/// Opens a web or mail link, or says why it didn't open. It doesn't say which link: it may come
/// from a chat, and problems are written to the log.
pub(super) fn open_link(s: &mut App, url: &str, tx: &mut Tx) {
    let failed = |s: &mut App, tx: &mut Tx, error: rune::OpenUrlError| {
        let detail = match error {
            rune::OpenUrlError::Failed(why) => format!("The system said: {why}"),
            rune::OpenUrlError::UnsupportedScheme(kind) => {
                format!("Flexspeak opens web and mail links, not {kind}: links.")
            }
            _ => "It isn't a complete link.".into(),
        };
        dispatch(s, tx, Message::Alert(crate::alerts::Source::Link, detail));
    };
    let asked = tx.open_url_then(url, move |s: &mut App, opened, tx| {
        if let Err(error) = opened {
            failed(s, tx, error);
        }
    });
    if let Err(error) = asked {
        failed(s, tx, error);
    }
}

/// Where the pointer is during a drag, in window points. Measured from the press, because the
/// row under it can change or move, and moving over another row updates `row_origin`.
pub(crate) fn drag_point(s: &mut App, d: &Drag) -> (f32, f32) {
    if d.phase == Phase::Down {
        s.ui.press_point = (s.ui.row_origin.0 + d.x, s.ui.row_origin.1 + d.y);
    }
    (s.ui.press_point.0 + d.dx, s.ui.press_point.1 + d.dy)
}

/// Delivers global shortcut presses to the UI thread.
pub fn forward_shortcuts(
    handle: Option<rune::AppHandle<App>>,
    mut events: mpsc::UnboundedReceiver<shortcuts::Action>,
) {
    let Some(handle) = handle else {
        return;
    };
    let _ = std::thread::Builder::new()
        .name("flexspeak-shortcuts".into())
        .spawn(move || {
            while let Some(action) = events.blocking_recv() {
                handle.update(move |s, tx| dispatch(s, tx, Message::Shortcut(action)));
            }
        });
}

/// Delivers what the settings writer has to say to the UI thread.
pub fn forward_settings_reports(
    handle: Option<rune::AppHandle<App>>,
    mut reports: mpsc::UnboundedReceiver<crate::settings_writer::Report>,
) {
    let Some(handle) = handle else {
        return;
    };
    let _ = std::thread::Builder::new()
        .name("flexspeak-settings".into())
        .spawn(move || {
            while let Some(report) = reports.blocking_recv() {
                handle.update(move |s, tx| dispatch(s, tx, Message::SettingsWritten(report)));
            }
        });
}

fn setup(s: &mut App, waker: Waker) {
    s.server().streaming.surfaces.set_waker(waker);
}

/// Sampling timers and video frame bookkeeping. True only when something visible changed.
fn poll(s: &mut App, clock: f64, tx: &mut Tx) -> bool {
    crate::window_icon::apply();
    crate::window_place::apply();
    let mut changed = false;
    let now = Instant::now();
    // In the tray or minimized, nothing below can show: timers still run, so histories have no
    // gaps, but they redraw nothing. Asked of the window once a tick, and every frame while it
    // is away, so its return shows at once.
    let unseen = (s.ui.unseen || now >= s.next_usage_tick) && crate::window_place::unseen();
    let appeared = std::mem::replace(&mut s.ui.unseen, unseen) && !unseen;
    if appeared {
        // The quick-share buttons are checked again at once; they weren't while it was away.
        s.ui.next_quick_check = now;
        // What you were looking at is where you left it, whoever came and went meanwhile.
        if let Some(watched) = home::Watched::now(s, tx) {
            watched.hold(s, tx);
        }
        home::Sight::closes_up(tx);
        // These say so for as long as if you had been there.
        if let Some(open) = &mut s.ui.mic_open {
            open.until = now + MIC_NOTICE;
        }
        s.alerts.seen_again(now);
        // Minimized with nothing to take over, it kept the focus, so none comes back with it.
        if s.window_focused {
            dispatch(s, tx, Message::WindowFocus(true));
        }
    }
    if unseen {
        s.server().streaming.surfaces.set_unseen();
        s.end_recording();
    }
    if now >= s.next_usage_tick {
        let connection = s.connection_status();
        let old_style = style(s);
        // Histories and time-dependent member health remain visible on these pages, and so does
        // the countdown to a server's next try, on whichever of them it is.
        let waits = |session: &crate::ServerSession| session.outage.is_some() && !session.connected;
        let ticking_view = s.tab == Tab::Statistics
            || s.server().connected
            || connection::open(s)
            || (matches!(s.tab, Tab::Home | Tab::Monster) && s.sessions.iter().any(waits))
            || s.onboarding.is_some()
            || s.settings_page.is_some()
            || s.recording.is_some();
        dispatch(s, tx, Message::UsageTick);
        // Following the system's appearance costs one cheap query per tick.
        if s.appearance.scheme == crate::settings::ColorScheme::System
            && let Some(dark) = crate::system_appearance::is_dark()
        {
            s.system_dark = dark;
        }
        // Kept through the moment a theme switch has the folder swapped out.
        if let Some(current) = crate::omarchy::poll(&s.theme_library)
            && s.omarchy.as_ref() != Some(&current)
        {
            s.omarchy = Some(current);
        }
        s.next_usage_tick = now + usage::REFRESH_INTERVAL;
        // The caffeine chart moves on a minute at a time, and only while its page shows; so
        // do the levels beside names, while a server's tree is there to show them.
        let minute = chrono::Utc::now().timestamp() / 60;
        let caffeine_shows = s.monster_on()
            && (s.tab == Tab::Monster || (s.caffeine.beside_names && s.server().connected));
        changed |= std::mem::replace(&mut s.ui.monster_minute, minute) != minute && caffeine_shows;
        for message in s.caffeine_tick(now) {
            dispatch(s, tx, message);
            changed = true;
        }
        changed |= s.watch_muted_talk(now, crate::window_place::behind_full_screen());
        changed |= ticking_view
            || connection != s.connection_status()
            || !std::rc::Rc::ptr_eq(&old_style, &style(s));
    }
    if s.resume.is_some() && !s.resume_started {
        s.resume_started = true;
        dispatch(s, tx, Message::Resume);
        changed = true;
    }
    home::Sight::poll(s, clock, tx);
    // The next beat of a can being opened. Nobody pressed anything for it, so its motion has to
    // be asked for: without that Rune would put every change in place at once.
    if s.monster.reveal_due(clock).is_some_and(|due| clock >= due) {
        dispatch(s, tx, Message::MonsterRevealTick);
        // Until its card shows the page stays as it is, and only `opening` draws something new:
        // building the page again would cost a frame in the middle of it.
        let hidden = |reveal: &crate::monster::Reveal| !reveal.beat.face_up();
        if !s.monster.reveal.as_ref().is_some_and(hidden) {
            tx.animated();
            changed = true;
        }
    }
    // A preview keeps the cans its scene gave it.
    if !std::mem::replace(&mut s.monster_warmed, true) && !snapping() {
        dispatch(s, tx, Message::MonsterWarm);
    }
    // Once, at launch. A restart for an update already returns to where you were, and a run that
    // only draws into files has no business on a server.
    if !std::mem::replace(&mut s.auto_connect_checked, true)
        && !headless()
        && !s.resume_started
        && s.onboarding.is_none()
    {
        dispatch(s, tx, Message::AutoConnect);
        changed = true;
    }
    if s.updater.next_check.is_some_and(|at| now >= at) {
        dispatch(s, tx, Message::Updater(crate::updater::Event::Check));
        changed = true;
    }
    if s.updater.next_listen.is_some_and(|at| now >= at) {
        dispatch(s, tx, Message::Updater(crate::updater::Event::Listen));
    }
    if now >= s.ui.next_quick_check && s.live() && !unseen {
        s.ui.next_quick_check = now + QUICK_SOURCE_REFRESH;
        dispatch(s, tx, Message::RefreshQuickSources);
    }
    // A run that only draws shows the devices its scene gave it.
    if now >= s.ui.next_device_read && s.devices_listed() && !unseen && !headless() {
        s.ui.next_device_read = now + DEVICE_REFRESH;
        dispatch(s, tx, Message::ReadDevices);
    }
    // TeamSpeak's sound packs are looked for at launch, and again as the page opens that lists
    // them, by when there may be another.
    let listed = s.settings_page == Some(crate::SettingsPage::Notifications);
    let before = s.ui.sounds_listed.replace(listed);
    if before.is_none_or(|before| listed && !before) && !headless() && !cfg!(test) {
        dispatch(s, tx, Message::FindSounds);
    }
    // One-off failures fade on their own, once somebody could have read them.
    if !unseen {
        changed |= s.alerts.expire(now);
    }
    // Previews of files sent in chat wait while Files is busy, or its claims are spent.
    let jobs = s.previews.due(now);
    if !jobs.is_empty() {
        let task = s.chat_preview_jobs(jobs);
        execute(s, tx, task);
    }
    // The full-size picture's zoom glides between steps.
    if s.previews.viewer.is_some() && s.previews.zoom.gliding() {
        changed |= s.previews.zoom.poll(clock, tx);
    }
    // So does a chat pop-up, unless the pointer is holding it.
    if !s.ui.chat_toast_hover
        && s.ui
            .chat_toast
            .as_ref()
            .is_some_and(|toast| now >= toast.until)
    {
        s.ui.chat_toast = None;
        changed = true;
    }
    if !unseen {
        if s.ui.mic_open.take_if(|open| now >= open.until).is_some() {
            s.settle_notices();
            changed = true;
        }
        changed |= s.ui.muted_talk.take_if(|until| now >= *until).is_some();
    }
    for list in &mut s.ui.chat_lists {
        changed |= list.expired(now);
    }
    changed |= s.ui.connection_card.expired(now);
    // Your voice moves in the threshold's slider while you are muted as well, when no server has
    // anything to say of it.
    let voice = settings::follow_voice(s).then(|| now + VOICE_REFRESH);
    let (stepped_aside, overlays_until) = streams::tick(s, now);
    changed |= stepped_aside;
    sync_fullscreen(s, tx);
    let taskbar_look = crate::window_place::keep_taskbar_away(s.ui.window_fullscreen);
    let toast_expiry =
        s.ui.chat_toast
            .as_ref()
            .filter(|_| !s.ui.chat_toast_hover)
            .map(|toast| toast.until);
    let wake = [
        s.updater.next_check,
        s.updater.next_listen,
        s.alerts.next_expiry().filter(|_| !unseen),
        toast_expiry,
        overlays_until,
        taskbar_look,
        voice,
    ]
    .into_iter()
    .flatten()
    .fold(s.next_usage_tick, Instant::min);
    tx.wake_after(wake.saturating_duration_since(now));
    if let Some(due) = s.monster.reveal_due(clock) {
        tx.wake_at(due);
    }
    let synced = s.server_mut().streaming.sync_frame();
    // Under Statistics streams keep running unseen; their frames don't redraw the window.
    if synced.reshaped && s.tab == Tab::Home {
        changed = true;
    }
    // A new picture of the same shape changes no view. Rune skips painting a wake whose poll
    // asks for nothing, so ask for the next frame: it uploads the picture without a rebuild.
    if synced.fresh && !unseen {
        tx.wake_after(Duration::ZERO);
    }
    // Back on screen, one frame shows everything that changed meanwhile.
    (changed && !unseen) || appeared
}

/// Alt+F4 and the taskbar's Close do what the title bar's X does. Rune is told to leave the
/// window alone: it would take it off the screen first, with the question it may have.
fn on_close_request(s: &mut App, tx: &mut Tx) -> rune::CloseResponse {
    dispatch(s, tx, Message::Close);
    rune::CloseResponse::Defer
}

/// The app is about to end. Quitting has saved everything by now; Windows signing out or shutting
/// down hasn't asked before.
fn on_quit(s: &mut App, _: &mut Tx) {
    s.save_rest();
    s.previews.give_up();
}

/// Whether AltGr is held, which a key's own modifiers leave out.
fn alt_gr(tx: &Tx) -> bool {
    tx.key_modifier_state().alt_graph()
}

/// On Windows the push-to-talk key reaches the window as well, where it does nothing but talk:
/// it doesn't press the button you used last, as Space would, nor act as a stream's shortcut.
/// In a text field it types.
fn on_key_capture(s: &mut App, key: &rune::KeyEvent, tx: &mut Tx) -> bool {
    let talks = cfg!(windows)
        && s.transmission.mode == crate::transmission::Mode::PushToTalk
        && s.sessions.iter().any(|session| session.connected)
        && s.key_capture.is_none()
        && !tx.text_focused()
        && s.keybinds.talks(key, tx.physical_key(), alt_gr(tx));
    if talks {
        tx.live_only();
    }
    talks
}

fn on_key(s: &mut App, key: &rune::KeyEvent, tx: &mut Tx) -> bool {
    // Focus left the recorder, as a click elsewhere does: it's still listening.
    if s.key_capture.is_some() {
        let recorded = shortcuts::record(key, tx.physical_key(), alt_gr(tx));
        dispatch(s, tx, Message::Recorded(recorded));
        return true;
    }
    // Ctrl and + or − change the interface size, and Ctrl+0 resets it, as in a browser.
    let step = if key.is_command('=') || key.is_command('+') {
        Some(1)
    } else if key.is_command('-') {
        Some(-1)
    } else if key.is_command('0') {
        Some(0)
    } else {
        None
    };
    if let Some(step) = step
        && s.key_capture.is_none()
    {
        let size = step_interface_size(s.interface_size, step);
        dispatch(s, tx, Message::InterfaceSize(size));
        return true;
    }
    // Every other key means something to what is under the dialog for a server or a whisper list,
    // which takes its own.
    if (s.server_editor.is_some() || s.whisper_editor.is_some()) && s.settings_page.is_none() {
        return false;
    }
    // Ctrl and a number shows the server on that place of the rail, in full screen too.
    if s.onboarding.is_none()
        && s.settings_page.is_none()
        && let Some(server) = (0..rail::KEYS)
            .find(|place| key.is_command(char::from(b'1' + *place as u8)))
            .and_then(|place| rail::at(s, place))
    {
        dispatch(s, tx, Message::SwitchServer(server));
        tx.scroll_into_view_in("rail-scroll", format!("rail-{}", server.0));
        return true;
    }
    // ⌘, opens Settings, as in every Mac app.
    if key.is_command(',') && s.onboarding.is_none() && s.settings_page.is_none() {
        dispatch(s, tx, Message::OpenSettings(s.settings_recent));
        return true;
    }
    // Escape leaves the log's search, wherever the focus is.
    if key.key == rune::Key::Escape
        && s.server().log.searching
        && !s.log_pane.collapsed
        && s.ui.fullscreen.is_none()
        && s.settings_page.is_none()
    {
        dispatch(s, tx, Message::LogSearch(false));
        return true;
    }
    // Ctrl+F searches the chat, open or folded, and Escape leaves the search.
    if key.is_command('f')
        && s.settings_page.is_none()
        && s.onboarding.is_none()
        && s.live()
        && s.tab != Tab::Statistics
    {
        if s.chat_folded() {
            dispatch(s, tx, Message::ChatOpen(true));
        }
        dispatch(s, tx, Message::Chat(crate::chat::Action::Search(true)));
        return true;
    }
    if key.key == rune::Key::Escape
        && s.server().chat.searching
        && !s.chat_folded()
        && s.settings_page.is_none()
    {
        dispatch(s, tx, Message::Chat(crate::chat::Action::Search(false)));
        return true;
    }
    // Escape closes a list or the connection's card, however it was opened.
    if key.key == rune::Key::Escape
        && s.ui
            .chat_lists
            .iter_mut()
            .chain([&mut s.ui.connection_card])
            .fold(false, |any, list| list.put_away() | any)
    {
        return true;
    }
    // Escape brings a full-screen stream back into the window before anything else.
    if key.key == rune::Key::Escape && s.ui.fullscreen.is_some() && s.settings_page.is_none() {
        dispatch(s, tx, Message::LeaveFullscreen);
        return true;
    }
    // F takes the streams full screen as they are laid out, or brings them back, as video
    // players do.
    if matches!(&key.key, rune::Key::Text(typed) if typed.eq_ignore_ascii_case("f"))
        && !key.mods.cmd
        && !key.mods.alt
        && s.onboarding.is_none()
        && s.settings_page.is_none()
        && streams::fullscreen_allowed(s)
    {
        // Held down, it is still one press.
        if tx.key_repeat() {
            return true;
        }
        let message = if s.ui.fullscreen.is_none() {
            Message::StreamsFullscreen
        } else {
            Message::LeaveFullscreen
        };
        dispatch(s, tx, message);
        return true;
    }
    // Up, Down and M turn and mute the stream under the pointer, or the large one in full
    // screen, as video players do too.
    if s.onboarding.is_none() && s.settings_page.is_none() && streams::sound_key(s, key, tx) {
        return true;
    }
    // ⇧⌘C opens the chat or folds it away.
    if key.is_command('c')
        && key.mods.shift
        && s.onboarding.is_none()
        && s.settings_page.is_none()
        && s.live()
    {
        dispatch(s, tx, Message::Chat(crate::chat::Action::Toggle));
        return true;
    }
    // Escape drops a member selection first, unless a dialog about those people is open.
    if key.key == rune::Key::Escape
        && !s.server().selected_members.is_empty()
        && s.settings_page.is_none()
        && s.ui.member_menu.is_none()
        && s.server().moderation.is_none()
        && s.server().poke.is_none()
        && s.server().group_edit.is_none()
    {
        dispatch(s, tx, Message::ClearSelection);
        return true;
    }
    // The arrow keys turn to the card before or after the one open in the viewer.
    if s.tab == Tab::Monster && s.ui.monster.viewing.is_some() {
        let by = match key.key {
            rune::Key::Left => -1,
            rune::Key::Right => 1,
            _ => 0,
        };
        if by != 0 {
            dispatch(s, tx, Message::MonsterLook(monster::Look::Step(by)));
            return true;
        }
    }
    // Escape finishes a card being opened before it means anything else.
    if key.key == rune::Key::Escape && s.tab == Tab::Monster && s.monster.reveal.is_some() {
        dispatch(s, tx, Message::MonsterRevealSkip);
        return true;
    }
    // Then it puts away what was typed or tried on the Monster page, before it leaves it.
    if key.key == rune::Key::Escape
        && s.tab == Tab::Monster
        && s.onboarding.is_none()
        && s.settings_page.is_none()
        && monster::put_away(s, tx)
    {
        return true;
    }
    // Escape returns from a utility page to the server, as the back button does.
    if key.key == rune::Key::Escape
        && s.onboarding.is_none()
        && s.settings_page.is_none()
        && s.tab != Tab::Home
        && s.server().password_channel.is_none()
    {
        let back = s.back();
        dispatch(s, tx, back);
        return true;
    }
    // On the stage it climbs one level too: hidden streams come back, then the grid does.
    if key.key == rune::Key::Escape
        && s.onboarding.is_none()
        && s.settings_page.is_none()
        && !s.ui.chat_input.focused
        && let Some(message) = streams::step_back(s)
    {
        dispatch(s, tx, message);
        return true;
    }
    false
}

/// The palette for the chosen scheme and theme.
pub fn theme(s: &App) -> Theme {
    if !s.appearance.ignore_omarchy
        && let Some(current) = &s.omarchy
    {
        return Theme::extra(&current.colors, current.dark);
    }
    let dark = s.appearance.is_dark(s.system_dark);
    s.appearance
        .extra_theme(dark)
        .and_then(|id| s.theme_library.find(id)?.colors(dark))
        .map_or_else(
            || Theme::new(s.appearance.theme(dark), dark),
            |colors| Theme::extra(colors, dark),
        )
}

type CachedStyle = (
    crate::settings::Appearance,
    bool,
    Option<crate::themes::Colors>,
    std::rc::Rc<(Theme, rune_kit::Kit)>,
);

fn style(s: &App) -> std::rc::Rc<(Theme, rune_kit::Kit)> {
    thread_local! {
        static STYLE: std::cell::RefCell<Option<CachedStyle>> = const { std::cell::RefCell::new(None) };
    }
    let dark = s.appearance.is_dark(s.system_dark);
    let (dark, colors) = if !s.appearance.ignore_omarchy
        && let Some(current) = &s.omarchy
    {
        (current.dark, Some(current.colors))
    } else {
        (
            dark,
            s.appearance
                .extra_theme(dark)
                .and_then(|id| s.theme_library.find(id)?.colors(dark))
                .copied(),
        )
    };
    STYLE.with_borrow_mut(|cache| {
        if let Some((appearance, cached_dark, cached_colors, value)) = cache
            && appearance == &s.appearance
            && *cached_dark == dark
            && *cached_colors == colors
        {
            return value.clone();
        }
        let t = theme(s);
        let value = std::rc::Rc::new((t, t.kit()));
        *cache = Some((s.appearance.clone(), dark, colors, value.clone()));
        value
    })
}

/// The zoom Settings > Appearance > Interface Size asks for, held back while the window is too
/// small for it, so the view never lays out below the window's minimum size.
pub fn interface_zoom(s: &App) -> f32 {
    let wanted = f32::from(s.interface_size) / 100.0;
    if wanted <= 1.0 {
        return 1.0;
    }
    let (width, height) = (
        s.window_size.0 * s.ui.window_zoom,
        s.window_size.1 * s.ui.window_zoom,
    );
    if width <= 0.0 || height <= 0.0 {
        return wanted;
    }
    let fits = (width / crate::MIN_SIZE.0).min(height / crate::MIN_SIZE.1);
    // In whole percent, so a window dragged a point at a time doesn't zoom by fractions.
    (wanted.min(fits).max(1.0) * 100.0).floor() / 100.0
}

/// The next interface size up or down from the current one, or the usual size.
fn step_interface_size(current: u16, step: i32) -> u16 {
    let sizes = crate::settings::INTERFACE_SIZES;
    if step == 0 {
        return sizes[0];
    }
    let at = sizes
        .iter()
        .position(|size| *size >= current)
        .unwrap_or(sizes.len() - 1) as i32;
    sizes[(at + step).clamp(0, sizes.len() as i32 - 1) as usize]
}

fn view(s: &App, cx: &mut Cx<App>) -> El {
    let _trace = crate::profiler::scope(crate::profiler::Category::Ui, "ui.view");
    // Left off, the system's own Reduce Motion setting still applies.
    let reduced = s.appearance.disable_animations || cx.system_reduced_motion();
    cx.reduced_motion(reduced);
    let zoom = interface_zoom(s);
    cx.zoom(zoom);
    let style = style(s);
    let t = style.0;
    let k = &style.1;
    let mut layer = Vec::new();
    let content = if let Some(step) = s.onboarding {
        onboarding::view(s, &t, k, &mut layer, step)
    } else {
        home::normal(s, cx, &t, k, &mut layer)
    };
    #[cfg(windows)]
    let content = if s.onboarding.is_some() {
        col()
            .w_full()
            .h_full()
            .child(rune::row().w_full().h(theme::size::HEADER).window_drag())
            .child(rune::el().grow(1.0).min_h(0.0).w_full().child(content))
    } else {
        content
    };
    // Over Settings, so a problem there shows; under any dialog, whose scrim covers it too.
    let notices = notices::stack(s, &t, k);
    if s.settings_page.is_some() {
        settings::window(s, &t, k, notices, &mut layer);
        layer.push(notices::over_settings());
    } else {
        layer.extend(notices);
    }
    settings::page_dialogs(s, &t, k, &mut layer);
    // Over everything but a dialog, which may be about closing: a picture from chat, full size.
    layer.extend(file_card::viewer(s, &t, k, reduced));
    modals::build(s, &t, k, &mut layer);
    let base = el()
        .key("window")
        .w_full()
        .h_full()
        .fill(t.canvas)
        // Settings reads it for its margins. Recording it must not commit: a committing layout
        // handler would re-run layout every frame.
        .on_layout_tx(move |s: &mut App, r: [f32; 4], tx: &mut Tx| {
            s.window_size = (r[2], r[3]);
            s.ui.window_zoom = zoom;
            s.ui.reduced_motion = reduced;
            // Views that follow the window's size read its layout themselves; only growing or
            // shrinking past what the interface size fits in changes the rest.
            if interface_zoom(s) == zoom {
                tx.live_only();
            }
        });
    let base = base.child(
        col()
            .key("content")
            .absolute(0.0, 0.0)
            .w_full()
            .h_full()
            .child(content),
    );
    #[cfg(windows)]
    if !streams::fullscreen(s) {
        layer.push(window_controls(s, &t));
    }
    if s.ui.warm_blur {
        layer.push(blur_warm_up(&t));
    }
    take_buttons(s, rune_kit::root(base, layer))
        .hover_motion_within(rune::Spring::new(0.12, 0.0), rune::Spring::new(0.28, 0.0))
        // Messages that arrive while another app is in front wait as unread.
        .on_window_focus(|s: &mut App, focused, tx: &mut Tx| {
            dispatch(s, tx, Message::WindowFocus(focused));
        })
}

/// Takes a press of a mouse button anywhere in `el` as the new shortcut, while one is being
/// recorded. Only Windows tells the app about the mouse while it's in another window.
pub(super) fn take_buttons(s: &App, el: El) -> El {
    if !cfg!(windows) || s.key_capture.is_none() {
        return el;
    }
    el.on_button(|s: &mut App, button, tx: &mut Tx| {
        let recorded = shortcuts::record_button(button, tx.mods(), alt_gr(tx));
        let taken = recorded != shortcuts::Recorded::Ignored;
        dispatch(s, tx, Message::Recorded(recorded));
        taken
    })
}

/// A one-point speck of frosted glass in the canvas colour, for the first frame only. The
/// renderer builds its blur pipelines the first time it draws one, which froze the window for
/// a moment when Settings first opened; drawn here, launch absorbs that wait instead. The fade
/// makes it a layer, as Settings is while it opens, which has a pipeline of its own.
fn blur_warm_up(t: &Theme) -> El {
    el().key("blur-warm-up")
        .absolute(0.0, 0.0)
        .size(1.0, 1.0)
        .opacity(0.5)
        .fill(t.canvas)
        .a11y_hidden()
        .child(el().size(1.0, 1.0).backdrop_blur(1.0).fill(t.canvas))
}

/// How this launch opens the window.
pub struct Launch {
    /// Open where the window was when it last closed; previews keep their own size.
    pub restore_place: bool,
    /// Start in the notification area, as Start Minimized asks at sign-in.
    pub minimized: bool,
}

/// The window starts hidden in the tray; read once by `App::new`.
pub static STARTED_HIDDEN: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// Opens the window and runs until the app quits.
pub fn run(launch: Launch) {
    rune::prewarm_gpu();
    // Wayland app id and X11 class: desktops match it to flexspeak.desktop and its icon.
    rune::set_app_id("flexspeak");
    let spec = AppSpec::<App> {
        min_size: Some(crate::MIN_SIZE),
        setup: Some(setup),
        poll: Some(poll),
        on_key: Some(on_key),
        scenes: scenes::SCENES,
        ..AppSpec::new("Flexspeak", (1180.0, 790.0), placeholder, view)
    };
    let saved = launch
        .restore_place
        .then(crate::settings::path)
        .and_then(Result::ok)
        .and_then(|path| crate::settings::load(&path).ok().flatten());
    let place = saved
        .as_ref()
        .and_then(|saved| saved.window)
        .filter(|place| {
            crate::window_place::usable(place) && crate::window_place::on_screen(place)
        });
    if place.is_some_and(|place| place.maximized) {
        crate::window_place::maximize_when_shown();
    }
    // Hidden only with a tray icon to come back from.
    let hidden = launch.minimized
        && crate::tray::SUPPORTED
        && !saved.is_some_and(|saved| saved.appearance.hide_tray_icon);
    STARTED_HIDDEN.store(hidden, std::sync::atomic::Ordering::Relaxed);
    let app = rune::App::new(spec);
    let handle = app.handle();
    app.init(move || App::new(Some(handle)))
        // macOS: the header is the titlebar. The traffic lights sit centred in its 52 pt band
        // and only `window_drag` regions move the window, so header controls stay clickable.
        .chrome(rune::Chrome {
            full_size_content: true,
            traffic_lights: Some((20.0, 19.0)),
            drag_regions: true,
        })
        .window_options({
            let mut options = rune::WindowOptions::default()
                .borderless(cfg!(windows))
                .visible(!hidden);
            options.position = place.map(|place| (place.x, place.y));
            options.physical_size = place.map(|place| (place.width, place.height));
            options
        })
        .compositor(fx::Effects::default())
        // A clicked notification: the window comes forward as it does from the tray.
        .on_open_url(|s, link, tx| {
            if let Some(handle) = &s.handle {
                handle.open();
            }
            dispatch(s, tx, Message::OpenNotice(link.to_owned()));
        })
        .keep_running()
        .on_key_capture(on_key_capture)
        .on_close_request(on_close_request)
        .on_quit(on_quit)
        .run();
}

/// `AppSpec` needs an `init`; the real state comes from `App::init`, which has the handle.
fn placeholder() -> App {
    App::with_devices(crate::audio::Devices::default(), None)
}

/// This run renders a still with `--snap`, so entrance animations start settled.
pub fn snapping() -> bool {
    static SNAP: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *SNAP.get_or_init(|| std::env::args().any(|arg| arg == "--snap"))
}

/// This run is Rune's tooling (`--snap`, `--scene`, `--tree`, …), beside the real client. Its
/// state is often a made-up scene, so it writes none of the client's files and fetches no
/// file a scene's made-up link names.
pub fn tooling() -> bool {
    static TOOLING: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *TOOLING.get_or_init(|| std::env::args().skip(1).any(|arg| is_tool_flag(&arg)))
}

/// This run draws into files (`--snap`, `--strip`, …), and no window shows. It makes no sound,
/// and waits for what a window would fill in a moment later.
pub fn headless() -> bool {
    static HEADLESS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *HEADLESS.get_or_init(|| std::env::args().skip(1).any(|arg| opens_no_window(&arg)))
}

/// `--scene` opens its scene in a window, which `--size` and the like only describe.
fn opens_no_window(arg: &str) -> bool {
    is_tool_flag(arg) && !matches!(arg, "--scene" | "--size" | "--scale" | "--at")
}

/// The window size a headless run asks for with `--size WxH`, so a single frame lays out
/// against it before any layout has reported the real size.
pub fn requested_size() -> Option<(f32, f32)> {
    let args: Vec<String> = std::env::args().collect();
    let at = args.iter().position(|arg| arg == "--size")?;
    parse_size(args.get(at + 1)?)
}

fn parse_size(value: &str) -> Option<(f32, f32)> {
    let (w, h) = value.split_once(['x', 'X'])?;
    let size = (w.trim().parse().ok()?, h.trim().parse().ok()?);
    (size.0 > 0.0 && size.1 > 0.0).then_some(size)
}

#[cfg(test)]
#[test]
fn a_scene_by_itself_opens_a_window() {
    for arg in ["--scene", "--size", "--scale", "monster-usual"] {
        assert!(!opens_no_window(arg), "{arg}");
    }
    for arg in ["--snap", "--strip", "--script", "--tree", "--list-scenes"] {
        assert!(opens_no_window(arg), "{arg}");
    }
}

#[cfg(test)]
#[test]
fn a_requested_size_is_read_as_width_by_height() {
    assert_eq!(parse_size("760x560"), Some((760.0, 560.0)));
    assert_eq!(parse_size("760"), None);
    assert_eq!(parse_size("0x5"), None);
}

/// Flags handled by Rune's headless tooling rather than the app.
pub fn is_tool_flag(arg: &str) -> bool {
    matches!(
        arg,
        "--snap"
            | "--scene"
            | "--list-scenes"
            | "--tree"
            | "--script"
            | "--trace"
            | "--frames"
            | "--video"
            | "--size"
            | "--scale"
            | "--at"
            | "--out"
            | "--strip"
    )
}

/// Keep native window actions reachable in setup, Settings and modal dialogs too, where a press
/// outside only closes what is open. They follow Windows 11's caption buttons: 46 pt wide, thin 10 pt glyphs, a soft wash on hover, and the
/// system's red under a white glyph on Close. Maximize turns into Restore while maximized.
#[cfg(windows)]
fn window_controls(s: &App, t: &Theme) -> El {
    use rune::{Color, icon, row};
    let control = |key: &str, label: &str| {
        el().key(key.to_owned())
            .role("button")
            .label(label.to_owned())
            .help(label.to_owned())
            .size(46.0, theme::size::HEADER)
            .center()
            .focusable(true)
            .cursor(rune::Cursor::Pointer)
            .hover(t.wash(if t.dark { 0.06 } else { 0.05 }))
            .press(t.wash(if t.dark { 0.04 } else { 0.03 }))
    };
    let maximized = crate::window_icon::is_maximized();
    let glyph = if s.ui.close_hover {
        Color::WHITE
    } else {
        t.text
    };
    row()
        .key("window-controls")
        .modal_exempt(true)
        .pin(None, Some(0.0), Some(0.0), None)
        .child(
            control("window-minimize", "Minimize")
                .child(
                    icon(&icons::CAPTION_MINIMIZE, 10.0)
                        .color(t.text)
                        .a11y_hidden(),
                )
                .on_press(|_: &mut App| crate::window_icon::minimize()),
        )
        .child(
            control(
                "window-maximize",
                if maximized {
                    "Restore down"
                } else {
                    "Maximize"
                },
            )
            .child(
                icon(
                    if maximized {
                        &icons::CAPTION_RESTORE
                    } else {
                        &icons::CAPTION_MAXIMIZE
                    },
                    10.0,
                )
                .color(t.text)
                .a11y_hidden(),
            )
            .on_press(|_: &mut App| crate::window_icon::toggle_maximized()),
        )
        .child(
            control("window-close", "Close Flexspeak")
                .hover(theme::rgb(0xc42b1c))
                .press(theme::rgb(0xc42b1c).alpha(0.9))
                .on_hover_change(|s: &mut App, hovering, _| s.ui.close_hover = hovering)
                .child(icon(&icons::CAPTION_CLOSE, 10.0).color(glyph).a11y_hidden())
                .on_press(send(Message::Close)),
        )
}
