//! The Rune interface: the window, effects that leave the UI thread, and every view.
//!
//! `App::update` keeps the application's rules. Views turn presses into `Message`s through
//! [`send`]; [`dispatch`] runs the message, carries out the returned [`Task`] with the frame's
//! `Tx`, and mirrors the app's text values into the fields that edit them.

mod can3d;
mod charts;
mod chat;
mod file_card;
mod footer;
mod fx;
mod home;
pub mod icons;
mod members;
mod modals;
mod monster;
pub mod notices;
mod onboarding;
mod scenes;
mod settings;
mod statistics;
mod streams;
mod theme;
mod video;
pub(crate) use theme::rgb;
mod updates;
mod widgets;

use std::time::{Duration, Instant};

use rune::{AppSpec, Cx, Drag, El, Phase, TextEdit, Tx, Waker, col, el};
use tokio::sync::mpsc;

use crate::{App, Message, Tab, client, shortcuts, usage};

pub use chat::{SHOWN as CHAT_LINES, dock_window as chat_dock_window};
pub use streams::fullscreen_allowed;
pub use theme::Theme;

/// A [`Task::Stream`] job: interim messages go to the callback, the result is the last one.
pub type StreamJob = dyn FnOnce(&dyn Fn(Message)) -> Message + Send;

/// What an update asks the window or a worker thread to do after it returns.
/// How often the one-click share suggestions look for a game again.
const QUICK_SOURCE_REFRESH: Duration = Duration::from_secs(15);

/// A list that hangs open while the pointer rests on what opens it, or on the list: the chat's
/// grouped tabs and its To line. Derived from when the pointer last came or went, so views stay
/// pure.
#[derive(Debug, Clone, Copy, Default)]
pub struct HoverList {
    /// The pointer is over what opens it.
    strip: bool,
    /// The pointer is over the open list.
    card: bool,
    /// Opened from the keyboard, so no pointer will close it.
    pinned: bool,
    was_open: bool,
    changed: Option<Instant>,
    /// What the view last drew, so `poll` redraws when a delay runs out.
    drawn: bool,
}

impl HoverList {
    /// Long enough that crossing it on the way somewhere else doesn't open it.
    const OPEN_AFTER: Duration = Duration::from_millis(160);
    /// Forgives the pointer briefly slipping off the list.
    const CLOSE_AFTER: Duration = Duration::from_millis(280);
    /// A wake just past either delay redraws the list in its new state.
    const WAKE: [Duration; 2] = [Duration::from_millis(170), Duration::from_millis(290)];

    fn inside(&self) -> bool {
        self.strip || self.card
    }

    pub fn open(&self, now: Instant) -> bool {
        let waited = self
            .changed
            .map_or(Duration::ZERO, |at| now.saturating_duration_since(at));
        self.pinned
            || if self.inside() {
                self.was_open || waited >= Self::OPEN_AFTER
            } else {
                self.was_open && waited < Self::CLOSE_AFTER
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

    /// A click opens it at once; from the keyboard it stays until it's pressed again or Escape.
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

    fn unpin(&mut self) -> bool {
        std::mem::take(&mut self.pinned)
    }
}

/// What the servers' menu hangs from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServersMenu {
    /// The server's name, at the head of the sidebar.
    Name,
    /// The rail's +.
    Rail,
}

/// A message shown while the chat column is hidden: a line over the corner of the stage, or a
/// notice card where the stage is out of view.
#[derive(Debug, Clone)]
pub struct ChatToast {
    pub entry: crate::chat::Entry,
    /// When it leaves, unless the pointer is holding it.
    pub until: Instant,
}

impl ChatToast {
    pub const SHOWN: Duration = Duration::from_secs(5);
    /// How long it stays once the pointer lets go of it.
    const AFTER_HOVER: Duration = Duration::from_secs(2);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupsMenu {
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
                Err(error) => Message::Alert(
                    crate::alerts::Source::Worker,
                    format!("Could not start a background task: {error}"),
                ),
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
    ModerationReason,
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
    pub monster_search: TextEdit,
    pub monster_email: TextEdit,
    pub monster_login_code: TextEdit,
    /// Where dragging has left the large can on the Monster page.
    pub can_spin: can3d::Spin,
    /// The card the pointer is over there, by its key, whose can leans toward it.
    pub can_hover: Option<String>,
    /// The Add panel lists every flavour, not only the common ones.
    pub monster_all_flavours: bool,
    /// The minute the caffeine figures were last drawn for; they follow the clock.
    pub monster_minute: i64,
    /// The moment being read off the caffeine chart, by the pointer or the arrow keys, in
    /// Unix seconds.
    pub caffeine_hover: Option<i64>,
    /// The switches under the caffeine chart are unfolded.
    pub caffeine_options: bool,
    pub server_name: TextEdit,
    pub server_address: TextEdit,
    pub server_password: TextEdit,
    /// The password prompt a server's refusal opens.
    pub prompt_password: TextEdit,
    pub poke_message: TextEdit,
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
    /// The context menu's Move submenu is open.
    pub move_menu: bool,
    /// The hidden chat's box is open over the stage. It stays until it is closed: a press on
    /// the stream leaves it be.
    pub chat_box: bool,
    /// The box's list of conversations is open (Tabs).
    pub chat_box_menu: bool,
    pub chat_input: TextEdit,
    /// The search over the chat's lines.
    pub chat_search: TextEdit,
    /// A line to bring into the middle of the chat once it is drawn, by its id.
    pub chat_reveal: Option<u64>,
    /// A message line's menu is open: the line's id, and where it was right-clicked.
    pub chat_line_menu: Option<(u64, rune::PointerPress)>,
    /// The history is scrolled back from its newest line, so new lines stay unread.
    pub chat_back: bool,
    /// Where the side-by-side bar and its tabs lie, to find tabs scrolled out of sight.
    pub chat_strip: ChatStrip,
    pub chat_toast: Option<ChatToast>,
    /// The pointer is over the new message, which keeps it up.
    pub chat_toast_hover: bool,
    /// The chat was asked back while "hide while watching" had it hidden; lasts until the
    /// streams end.
    pub chat_over_stream: bool,
    /// The lists that open under the pointer in the chat column: the channel group, the people
    /// group, and the message box's choice of where to send (`chat::List`).
    pub chat_lists: [HoverList; 3],
    /// Clear History was pressed once and waits for the press that confirms it.
    pub chat_clear_armed: bool,
    /// Files are being dragged over the chat, to send there.
    pub chat_drop: bool,
    /// What one click can share, refreshed while you could go live.
    pub quick_sources: Vec<crate::streaming::publishing::ShareSource>,
    pub quick_checking: bool,
    pub next_quick_check: Instant,
    /// Which group submenu of the member menu is open.
    pub groups_menu: Option<GroupsMenu>,
    pub drag: Option<MemberDrag>,
    pub tile_drag: Option<TileDrag>,
    /// The pointer is over the update notice, which then lists what's new.
    pub update_hover: bool,
    /// Whether the pointer is over the streams, which shows their toolbar.
    pub streams_hover: bool,
    /// When the pointer last moved over the streams; their overlays hide once it rests.
    pub streams_moved: Instant,
    /// The pointer has rested over the streams long enough to hide their overlays.
    pub streams_idle: bool,
    /// The pointer is over a stream's bar or the toolbar, which keeps the overlays up.
    pub streams_bar_hover: bool,
    /// The stream tile under the pointer, which shows its bar over its picture.
    pub stream_hover: Option<String>,
    /// The last click on a stream, which the next one may make a double-click.
    pub tile_click: Option<TileClick>,
    /// The streams fill the screen: `Some` holds how the stage was arranged before, to put it
    /// back after.
    pub fullscreen: Option<crate::streaming::Arrangement>,
    /// Whether the window was last asked to go full screen, so it is asked only on a change.
    pub window_fullscreen: bool,
    /// The share dialog shows its Advanced tab: resolution, frame rate and bitrates one by one.
    pub share_advanced: bool,
    /// The share dialog's Screen, Window or Camera choice while nothing of that kind is picked.
    pub share_group: Option<crate::streaming::publishing::SourceGroup>,
    /// Whether the pointer is over the server log, which shows its search button.
    pub log_hover: bool,
    /// Whether the pointer is over the docked chat, which shows its search button.
    pub chat_hover: bool,
    /// Whether the pointer is over the window's close button, which turns its glyph white.
    #[cfg(windows)]
    pub close_hover: bool,
    /// The server log's splitter is being dragged.
    pub log_resizing: bool,
    /// The sidebar's edge is being dragged.
    pub sidebar_resizing: bool,
    pub log_people: bool,
    pub log_search: TextEdit,
    /// The first frame still has to build the frosted backdrop's pipelines.
    pub warm_blur: bool,
    /// Nobody could see the window at the last poll: hidden in the tray, or minimized.
    pub unseen: bool,
    /// Settings → Updates lists every release, not only the latest.
    pub changelog_open: bool,
    /// The groups of sounds opened to their single sounds in Settings → Audio.
    pub sound_groups: std::collections::BTreeSet<crate::sounds::Group>,
    /// Where the current press started, in window points.
    pub press_point: (f32, f32),
    /// The window position of the member row or stream last under the pointer, to place drags.
    pub row_origin: (f32, f32),
    /// The interface size `App::window_size` was last laid out at, so the window's own size in
    /// its points is `window_size` times this.
    pub window_zoom: f32,
}

impl Default for UiState {
    fn default() -> Self {
        Self {
            servers_menu: None,
            address: TextEdit::new(""),
            nickname: TextEdit::new(""),
            password: TextEdit::new("").secure(),
            channel_password: TextEdit::new("").secure(),
            key_capture: TextEdit::new(""),
            settings_search: TextEdit::new(""),
            settings_pick: 0,
            settings_target: None,
            settings_jumps: 0,
            monster_search: TextEdit::new(""),
            monster_email: TextEdit::new(""),
            monster_login_code: TextEdit::new(""),
            can_spin: can3d::Spin::default(),
            can_hover: None,
            monster_all_flavours: false,
            monster_minute: 0,
            caffeine_hover: None,
            caffeine_options: false,
            server_name: TextEdit::new(""),
            server_address: TextEdit::new(""),
            server_password: TextEdit::new("").secure(),
            prompt_password: TextEdit::new("").secure(),
            poke_message: TextEdit::new(""),
            moderation_reason: TextEdit::new(""),
            open: None,
            member_menu: None,
            member_stats: false,
            rail_menu: None,
            channel_menu: None,
            move_menu: false,
            chat_box: false,
            chat_box_menu: false,
            chat_input: TextEdit::new(""),
            chat_line_menu: None,
            chat_back: false,
            chat_strip: ChatStrip::default(),
            chat_toast: None,
            chat_toast_hover: false,
            chat_over_stream: false,
            chat_lists: Default::default(),
            chat_clear_armed: false,
            chat_drop: false,
            quick_sources: Vec::new(),
            quick_checking: false,
            next_quick_check: Instant::now(),
            groups_menu: None,
            drag: None,
            tile_drag: None,
            update_hover: false,
            streams_hover: false,
            streams_moved: Instant::now(),
            streams_idle: false,
            streams_bar_hover: false,
            stream_hover: None,
            tile_click: None,
            fullscreen: None,
            window_fullscreen: false,
            share_advanced: false,
            share_group: None,
            log_hover: false,
            chat_hover: false,
            #[cfg(windows)]
            close_hover: false,
            log_resizing: false,
            sidebar_resizing: false,
            log_people: false,
            log_search: TextEdit::new(""),
            chat_search: TextEdit::new(""),
            chat_reveal: None,
            warm_blur: true,
            window_zoom: 1.0,
            unseen: false,
            changelog_open: false,
            sound_groups: std::collections::BTreeSet::new(),
            user_volume: None,
            press_point: (0.0, 0.0),
            row_origin: (0.0, 0.0),
        }
    }
}

impl UiState {
    /// Whether the hidden chat's box is open over the stage.
    pub fn chat_box_open(&self) -> bool {
        self.chat_box
    }
}

/// The side-by-side chat bar as last laid out: `[x, y, w, h]` in window points.
#[derive(Default)]
pub struct ChatStrip {
    /// The scrolling viewport.
    pub bar: [f32; 4],
    /// The row of tabs inside it, which moves as it scrolls.
    pub content: [f32; 4],
    pub tabs: std::collections::HashMap<String, [f32; 4]>,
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
        let log_query = self.server().log.query().to_owned();
        mirror(&mut self.ui.log_search, &log_query);
        let chat_query = self.server().chat.query.clone();
        mirror(&mut self.ui.chat_search, &chat_query);
        let editor = self.server_editor.clone().unwrap_or_default();
        mirror(&mut self.ui.server_name, &editor.name);
        mirror(&mut self.ui.server_address, &editor.address);
        mirror(&mut self.ui.server_password, &editor.password);
        let prompt = self
            .server_password_prompt
            .as_ref()
            .map_or(String::new(), |prompt| prompt.password.clone());
        mirror(&mut self.ui.prompt_password, &prompt);
        let poke = self
            .server()
            .poke
            .as_ref()
            .map_or(String::new(), |draft| draft.message.clone());
        mirror(&mut self.ui.poke_message, &poke);
        let reason = self
            .server()
            .moderation
            .as_ref()
            .map_or(String::new(), |draft| draft.reason.clone());
        mirror(&mut self.ui.moderation_reason, &reason);
        let draft = self.server().chat.draft.clone();
        mirror(&mut self.ui.chat_input, &draft);
    }
}

/// Runs one message on the UI thread and carries out what it returns.
pub fn dispatch(s: &mut App, tx: &mut Tx, message: Message) {
    if !dispatch_visible(s, tx, message) {
        tx.live_only();
    }
}

/// `dispatch`, saying whether the message changed anything on screen. Backend updates
/// deliver through `update_if` with this, since `live_only` can't stop their commit.
fn dispatch_visible(s: &mut App, tx: &mut Tx, message: Message) -> bool {
    // Exact equality preserves the meter's accessibility value as well as its pixels.
    // Statistics consumes counters and buffer sizes even when the meter is unchanged.
    let invisible = match &message {
        // Nothing a server says can show while the window is in the tray or minimized. The
        // state still changes, and `poll` redraws once when the window is back.
        Message::Backend(..) if s.ui.unseen => true,
        Message::Backend(
            id,
            crate::client::Event::Meter {
                level,
                sent,
                received,
                audio_buffer_bytes,
            },
        ) => s.session(*id).is_none_or(|session| {
            let active = s.active == Some(*id);
            (!active || s.level == *level)
                && (s.tab != Tab::Statistics
                    || (session.sent == *sent
                        && session.received == *received
                        && (!active || s.audio_buffer_bytes == *audio_buffer_bytes)))
        }),
        _ => false,
    };
    let chatting = matches!(message, Message::Chat(_));
    let target = chatting.then(|| s.server().chat.target.clone());
    let place = own_place(s);
    let task = s.update(message);
    // Arriving on a server, or being moved, brings your own row into view in a long tree.
    if let Some((_, me)) = own_place(s).filter(|now| Some(*now) != place) {
        tx.scroll_into_view_in("channel-scroll", format!("member-{me}"));
    }
    // A conversation opened from elsewhere may have its tab scrolled out of the bar.
    if let Some(before) = target
        && s.server().chat.target != before
    {
        tx.scroll_into_view_in("chat-bar-strip", chat::tab_key(&s.server().chat.target));
    }
    if let Some(id) = s.ui.chat_reveal.take() {
        tx.scroll_center(format!("chat-{id}"));
    }
    execute(s, tx, task);
    s.sync_fields();
    sync_tray(s);
    sync_fullscreen(s, tx);
    !invisible
}

/// The channel you are in and your own id there, once the server has said.
fn own_place(s: &App) -> Option<(u64, u16)> {
    let channel = s.server().state.current.as_ref()?;
    let me = channel.members.iter().find(|member| member.is_self)?;
    Some((channel.id, me.id))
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
        s.ui.window_fullscreen = want;
        tx.toggle_full_screen();
    }
}

/// Keeps the notification-area icon in step with the server on screen. Cheap when nothing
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
        Action::Quit => Message::Quit,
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
        Task::Copy(text) => tx.copy(text),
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
                    Message::Alert(
                        crate::alerts::Source::Chat,
                        format!("The file picker didn't open: {error}"),
                    ),
                ),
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
            tx.save_file(options, move |s: &mut App, picked, tx| match picked {
                Ok(path) => dispatch(s, tx, Message::ChatDownloadTo(token, path)),
                Err(error) => {
                    dispatch(s, tx, Message::ChatDownloadTo(token, None));
                    dispatch(
                        s,
                        tx,
                        Message::Alert(
                            crate::alerts::Source::Chat,
                            format!("The save dialog didn't open: {error}"),
                        ),
                    );
                }
            });
        }
        Task::OpenUrl(url) => {
            if let Err(error) = tx.open_url(&url) {
                tracing::info!(target: "flexspeak::ui", %error, "a link didn't open");
            }
        }
        Task::Reveal(path) => {
            if let Err(error) = tx.reveal_path(&path) {
                tracing::info!(target: "flexspeak::ui", %error, "a folder didn't open");
            }
        }
        Task::Focus(Field::ChannelPassword) => s.ui.channel_password.focused = true,
        Task::Focus(Field::PokeMessage) => s.ui.poke_message.focused = true,
        Task::Focus(Field::ModerationReason) => s.ui.moderation_reason.focused = true,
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
                s.alerts.raise(
                    crate::alerts::Source::Worker,
                    format!("Could not start a background task: {error}"),
                );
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
                s.alerts.raise(
                    crate::alerts::Source::Worker,
                    format!("Could not start a background task: {error}"),
                );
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
                s.alerts.raise(
                    crate::alerts::Source::Worker,
                    format!("Could not receive audio worker events: {error}"),
                );
            }
        }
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
    }
    if now >= s.next_usage_tick {
        let resources = footer::resources(s);
        let connection = s.footer_connection_status();
        let old_style = style(s);
        // Histories and time-dependent member health remain visible on these pages, and so does
        // the countdown to a dropped server's next try.
        let ticking_view = s.tab == Tab::Statistics
            || (s.server().connected && (!s.footer_hidden || s.tab == Tab::Home))
            || (s.server().outage.is_some()
                && !s.server().connected
                && matches!(s.tab, Tab::Home | Tab::Monster))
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
        let caffeine_shows =
            s.tab == Tab::Monster || (s.caffeine.beside_names && s.server().connected);
        changed |= std::mem::replace(&mut s.ui.monster_minute, minute) != minute && caffeine_shows;
        for message in s.caffeine_tick(now) {
            dispatch(s, tx, message);
            changed = true;
        }
        changed |= ticking_view
            || connection != s.footer_connection_status()
            || resources != footer::resources(s)
            || !std::rc::Rc::ptr_eq(&old_style, &style(s));
    }
    if s.resume.is_some() && !s.resume_started {
        s.resume_started = true;
        dispatch(s, tx, Message::Resume);
        changed = true;
    }
    // A preview keeps the cans its scene gave it.
    if !std::mem::replace(&mut s.monster_warmed, true) && !snapping() {
        dispatch(s, tx, Message::MonsterWarm);
    }
    // Once, at launch. A restart for an update already returns to where you were.
    if !std::mem::replace(&mut s.auto_connect_checked, true)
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
    if now >= s.ui.next_quick_check && s.live() && !unseen {
        s.ui.next_quick_check = now + QUICK_SOURCE_REFRESH;
        dispatch(s, tx, Message::RefreshQuickSources);
    }
    // One-off failures fade on their own.
    changed |= s.alerts.expire(now);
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
    if !s.server().streaming.active() {
        s.ui.chat_over_stream = false;
    }
    // The box is the hidden chat's: docked, or with nobody to write to, there is none.
    if s.ui.chat_box && (s.chat_docked() || !s.live()) {
        s.ui.chat_box = false;
        changed = true;
    }
    for list in &mut s.ui.chat_lists {
        changed |= list.expired(now);
    }
    // The streams' overlays step aside once the pointer rests on the picture.
    let overlays_until = (s.ui.streams_hover && !s.ui.streams_idle)
        .then(|| s.ui.streams_moved + streams::OVERLAY_IDLE);
    if overlays_until.is_some_and(|until| now >= until) {
        s.ui.streams_idle = true;
        changed = true;
    }
    sync_fullscreen(s, tx);
    let toast_expiry =
        s.ui.chat_toast
            .as_ref()
            .filter(|_| !s.ui.chat_toast_hover)
            .map(|toast| toast.until);
    let wake = [
        s.updater.next_check,
        s.alerts.next_expiry(),
        toast_expiry,
        overlays_until.filter(|until| now < *until),
    ]
    .into_iter()
    .flatten()
    .fold(s.next_usage_tick, Instant::min);
    tx.wake_after(wake.saturating_duration_since(now));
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

fn on_close(s: &mut App, tx: &mut Tx) {
    dispatch(s, tx, Message::Close);
}

fn on_key(s: &mut App, key: &rune::KeyEvent, tx: &mut Tx) -> bool {
    // Focus left the recorder, as a click elsewhere does: it's still listening.
    if s.key_capture.is_some() {
        let recorded = shortcuts::record(key, tx.physical_key());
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
    // ⌘, opens Settings, as in every Mac app.
    if key.is_command(',') && s.onboarding.is_none() && s.settings_page.is_none() {
        dispatch(s, tx, Message::OpenSettings(s.settings_recent));
        return true;
    }
    // Escape leaves the log's search, wherever the focus is.
    if key.key == rune::Key::Escape && s.server().log.searching && s.settings_page.is_none() {
        dispatch(s, tx, Message::LogSearch(false));
        return true;
    }
    // Ctrl+F searches the chat, and Escape leaves the search.
    if key.is_command('f')
        && s.settings_page.is_none()
        && s.onboarding.is_none()
        && s.live()
        && s.tab != Tab::Statistics
        && s.chat_docked()
    {
        dispatch(s, tx, Message::Chat(crate::chat::Action::Search(true)));
        return true;
    }
    if key.key == rune::Key::Escape
        && s.server().chat.searching
        && s.chat_docked()
        && s.settings_page.is_none()
    {
        dispatch(s, tx, Message::Chat(crate::chat::Action::Search(false)));
        return true;
    }
    // Escape closes a list of the chat's held open from the keyboard.
    if key.key == rune::Key::Escape
        && s.ui
            .chat_lists
            .iter_mut()
            .fold(false, |any, list| list.unpin() | any)
    {
        return true;
    }
    // Then it puts the chat's box away: it lies over the stream, full screen or not.
    if key.key == rune::Key::Escape
        && s.settings_page.is_none()
        && s.onboarding.is_none()
        && !s.chat_docked()
        && s.ui.chat_box_open()
    {
        dispatch(s, tx, Message::ChatBox(false));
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
        let message = if s.ui.fullscreen.is_none() {
            Message::StreamsFullscreen
        } else {
            Message::LeaveFullscreen
        };
        dispatch(s, tx, message);
        return true;
    }
    // ⇧⌘C hides the chat column or brings it back.
    if key.is_command('c')
        && key.mods.shift
        && s.onboarding.is_none()
        && s.settings_page.is_none()
        && s.live()
    {
        dispatch(s, tx, Message::Chat(crate::chat::Action::Toggle));
        return true;
    }
    // Escape drops a member selection first.
    if key.key == rune::Key::Escape
        && !s.server().selected_members.is_empty()
        && s.settings_page.is_none()
        && s.ui.member_menu.is_none()
        && s.server().moderation.is_none()
    {
        dispatch(s, tx, Message::ClearSelection);
        return true;
    }
    // Escape finishes a card being opened before it means anything else.
    if key.key == rune::Key::Escape && s.tab == Tab::Monster && s.monster.reveal.is_some() {
        dispatch(s, tx, Message::MonsterRevealSkip);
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
/// The connected sidebar's usual width, in points.
pub const SIDEBAR_WIDTH: u16 = theme::size::SIDEBAR as u16;
/// How narrow and how wide its edge can drag it.
const SIDEBAR_MIN: u16 = 220;
const SIDEBAR_MAX: u16 = 420;

/// The sidebar's width from settings, kept within what its edge allows.
pub fn sidebar_width(saved: Option<u16>) -> u16 {
    saved.map_or(SIDEBAR_WIDTH, |width| width.clamp(SIDEBAR_MIN, SIDEBAR_MAX))
}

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
        onboarding::view(s, cx, &t, k, &mut layer, step)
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
    settings::window(s, cx, &t, k, &mut layer);
    // Over Settings, so a problem there shows; under any dialog, whose scrim covers it too.
    layer.extend(notices::stack(s, &t));
    modals::build(s, &t, k, &mut layer);
    // Over everything: a picture from chat, full size.
    layer.extend(file_card::viewer(s, &t, k, reduced));
    let base = el()
        .key("window")
        .w_full()
        .h_full()
        .fill(t.canvas)
        // Settings reads it for its margins. Recording it must not commit: a committing layout
        // handler would re-run layout every frame.
        .on_layout_tx(move |s: &mut App, r: [f32; 4], tx: &mut Tx| {
            // The widths that change the view: where the chat column docks or folds away, and
            // where the status bar has room for its sparklines.
            let at = chat::dock_window(s);
            let band = |width: f32| (width >= at, footer::sparklines_fit(width));
            let crossed = band(s.window_size.0) != band(r[2]);
            s.window_size = (r[2], r[3]);
            s.ui.window_zoom = zoom;
            // Also when the window grew or shrank past what the interface size fits in.
            if !crossed && interface_zoom(s) == zoom {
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
    rune_kit::root(base, layer)
        .hover_motion_within(rune::Spring::new(0.12, 0.0), rune::Spring::new(0.28, 0.0))
        // Messages that arrive while another app is in front wait as unread.
        .on_window_focus(|s: &mut App, focused, tx: &mut Tx| {
            dispatch(s, tx, Message::WindowFocus(focused));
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
        // Wide enough for the chat column beside the stage (`chat::MIN_DOCK_WINDOW`).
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
        .keep_running()
        .on_close(on_close)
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

/// Keep native window actions reachable in setup, Settings and modal dialogs too. They follow
/// Windows 11's caption buttons: 46 pt wide, thin 10 pt glyphs, a soft wash on hover, and the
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
