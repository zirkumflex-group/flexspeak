//! What the interface itself keeps: menus and pop-ups that are open, drags, fields and notices.

use std::time::{Duration, Instant};

use rune::TextEdit;

use super::hover_list::HoverList;
use super::{can3d, file_lists, home, marks, monster, settings};
use crate::{App, Message, Tab, client};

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
    pub(super) const AFTER_HOVER: Duration = Duration::from_secs(2);
}

/// Which groups the dialog about somebody's shows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum GroupsTab {
    #[default]
    Server,
    Channel,
}

/// Text fields whose keyboard focus an update can request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    ChannelPassword,
    PokeMessage,
    AwayMessage,
    ModerationReason,
    GroupSearch,
    PassingName,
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

/// What you draw with on a picture.
#[derive(Default)]
pub struct Drawing {
    /// The stream you draw on, by its ID on the server on screen. Its bar has the tools
    /// meanwhile.
    pub on: Option<String>,
    pub tool: crate::streaming::draw::Tool,
    /// The colours are open.
    pub colours: bool,
    /// What the button held down on the picture, or on the bar, does.
    pub hold: Option<Hold>,
    /// The mouse is over the picture with the pointer, or over words of yours with the text.
    pub over: bool,
    /// Where on the picture you are typing, and what.
    pub words: Option<Words>,
    pub typed: TextEdit,
    /// How many times words were typed.
    pub fields: u32,
    /// Where the bar was dragged to: from the middle, in parts of the way to either side, and
    /// up, in parts of the way to the top.
    pub place: [f32; 2],
    /// Where the bar is, in window points: left, top, width and height.
    pub bar: [f32; 4],
    /// It steps aside for what you draw or type where it is.
    pub aside: bool,
    /// The stream whose streamer has just turned drawing off, and how long its picture says so.
    pub closed: Option<(String, Instant)>,
}

/// What the mouse button held down does while you draw.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Hold {
    /// Nothing so far: let go here, it is a click.
    Press,
    Line,
    /// Rubs out, from the last place it did on, in points of the picture.
    Erase([f32; 2]),
    /// Moves words of yours, held this far from where they stand. Let go before they have moved,
    /// it is a click on them.
    Words {
        id: u16,
        off: [f32; 2],
        moved: bool,
    },
    /// Moves the bar, which had come this far from its place.
    Bar([f32; 2]),
}

/// Words being typed on a picture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Words {
    pub at: crate::streaming::draw::Point,
    /// What the picture's marks call them, once there are any.
    pub id: Option<u16>,
    /// What they said before, for Escape.
    pub before: String,
    /// Different for each time some are typed, as each has a field of its own.
    pub time: u32,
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
    pub passing_name: TextEdit,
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
    /// The line a search led to, marked for a moment.
    pub chat_found: Option<u64>,
    /// The small chat is open for now though it is kept folded: a stream took the large chat's
    /// place while you were writing.
    pub chat_lent: bool,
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
    /// The dialog asks whether to clear the chat history.
    pub chat_clear_asked: bool,
    /// It couldn't be cleared just now, which the dialog says.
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
    /// The stream whose box or bar Tab went to, which shows its bar as the pointer would.
    pub stream_focus: Option<String>,
    /// The last click on a stream, which the next one may make a double-click.
    pub tile_click: Option<TileClick>,
    /// The tools to draw on a stream with.
    pub drawing: Drawing,
    /// How far in points the bar with those tools is from its place.
    pub(super) bar_moved: rune::Live<[f32; 2]>,
    /// The names beside other people's pointers on the streams.
    pub(super) tags: marks::Tags,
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
            passing_name: TextEdit::new(""),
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
            chat_found: None,
            chat_lent: false,
            chat_toast: None,
            chat_toast_hover: false,
            mic_open: None,
            rail_kept: false,
            muted_talk: None,
            muted_talk_after: None,
            connection_card: HoverList::at_once(),
            // The message box's list opens over what is being read, on the way into the field.
            chat_lists: [HoverList::quick(), HoverList::quick(), HoverList::default()],
            chat_clear_asked: false,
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
            stream_focus: None,
            tile_click: None,
            drawing: Drawing::default(),
            bar_moved: rune::Live::new([0.0, 0.0]),
            tags: marks::Tags::default(),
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
        let passing = self.server().passing_name.as_ref();
        let passing = passing.map_or(String::new(), |draft| draft.name.clone());
        mirror(&mut self.ui.passing_name, &passing);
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
