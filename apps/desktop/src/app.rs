//! The app as a whole: what it holds ([`App`]), how it starts, and what it does about everything
//! that happens. Each file below has one topic.

mod account;
mod caffeine;
mod chat_history;
mod chat_panel;
mod chat_transfers;
mod connecting;
pub(crate) mod drawing;
mod keybinds;
mod message;
mod microphone;
mod monster_page;
mod notices;
mod passing_name;
mod people;
mod preferences;
mod resharing;
mod restart;
mod saved_servers;
mod server_events;
mod servers;
mod session;
mod settings_file;
mod sharing;
mod sidebar;
#[cfg(test)]
pub(crate) mod tests;
mod trace;
mod unsent;
mod update;
mod upkeep;
mod watching;
mod window;

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Instant, SystemTime};

use crate::alerts::{Alerts, Source};
use crate::{
    audio, audio_processing, autostart, chat_preview, chat_share, chat_store, client, contacts,
    diagnostics, extras, file_words, hub, identities, install, memory, memory_log, monster, notify,
    omarchy, onboarding, onboarding_app, pacing, permissions, profiler, recap, reports, resume,
    reveal_sound, server_icons, settings, settings_sync, settings_writer, shortcuts, sounds,
    streaming, system_appearance, teamspeak_app, themes, transmission, ui, updater, usage,
    voice_memory, whisper, whisper_app,
};

pub use connecting::ServerPasswordPrompt;
use connecting::StartClient;
pub use keybinds::KeyCapture;
pub use message::Message;
use notices::Missed;
pub use people::{
    AWAY_LENGTH, GroupEditDraft, GroupMark, ModerationDraft, Person, Pick, PokeDraft, listed,
};
pub use preferences::{SettingsPage, Tab};
pub use resharing::{LiveAgain, Reshare, ShareEnd, Shareable};
pub use saved_servers::ServerEditor;
pub use session::{BACK_SOON, Outage, ServerSession};
pub use sharing::{NO_SYSTEM_AUDIO_DEVICE, screen_allowed};
pub use trace::trace_message;
pub use window::CutOff;

pub struct App {
    pub onboarding: Option<onboarding::Step>,
    pub onboarding_error: Option<String>,
    /// What setup holds beside the fields of its steps, while it is open.
    pub setup: onboarding_app::Setup,
    pub permissions: permissions::Permissions,
    pub saved: Option<settings::Settings>,
    pub shortcuts: Option<shortcuts::Shortcuts>,
    /// The shortcuts another app holds, named on their rows in Settings.
    pub taken_shortcuts: Vec<shortcuts::Binding>,
    /// A card says that nobody hears you, as push-to-talk has no key.
    pub unheard: bool,
    pub keybinds: shortcuts::Keybinds,
    pub keybind_draft: shortcuts::Keybinds,
    /// Settings > Extras: the switches somebody touched, and whether the account has cans.
    pub extras: extras::Chosen,
    pub monster_used: Option<bool>,
    /// Settings > Whisper as saved; changes apply and save straight away.
    pub whisper: whisper::Settings,
    /// What the servers and the audio thread read about whispering without a message.
    pub whisper_shared: Arc<whisper::Shared>,
    pub whisper_editor: Option<whisper_app::Editor>,
    pub whisper_import: Option<whisper_app::Import>,
    /// TeamSpeak's lists are being read, for the import.
    pub whisper_reading: bool,
    /// What the last import brought over.
    pub whisper_note: Option<String>,
    pub whispering: Option<whisper_app::Whispering>,
    pub last_whisper: Option<whisper_app::Whisperer>,
    /// The shortcut being recorded, if Change was pressed.
    pub key_capture: Option<KeyCapture>,
    /// The keys the system was last asked to listen for; tests ask for none.
    #[cfg(test)]
    pub shortcuts_given: shortcuts::Keybinds,
    /// Setup's import from the TeamSpeak on this computer, and the one in Settings.
    pub teamspeak: teamspeak_app::State,
    pub shortcut_error: Option<String>,
    pub settings_path: Option<PathBuf>,
    /// Writes the settings on a thread of its own. Without one, as in tests, saving waits.
    pub settings_writer: Option<Arc<settings_writer::Writer>>,
    /// The last settings didn't reach the disk, and an alert says so until some do.
    pub settings_unwritten: bool,
    /// What is wrong with the settings file, while it couldn't be read: nothing is saved then.
    pub settings_damaged: Option<String>,
    /// The same of a file somebody edited while the app runs, which goes on with what it has.
    pub settings_edit_problem: Option<String>,
    pub alerts: Alerts,
    pub settings_message: Option<String>,
    pub hub: Arc<hub::AudioHub>,
    pub playback_volume: Arc<audio::PlaybackVolume>,
    pub audio_processing: audio_processing::Settings,
    pub transmission: transmission::Settings,
    pub ptt: Arc<AtomicBool>,
    pub channel_health_visible: Arc<AtomicBool>,
    /// Settings > Appearance > Hide system clients, as the connections read it. Saved straight
    /// away when changed.
    pub hide_system_clients: Arc<AtomicBool>,
    /// How tall the sidebar's log stands and whether it is folded; saved when a resize ends or
    /// it opens or folds, not held until the Settings page saves.
    pub log_pane: settings::LogPane,
    /// How tall the chat stands over the stage's corner, in points, once dragged; saved when
    /// a resize ends.
    pub chat_height: Option<u16>,
    /// How wide the sidebar stands on servers with the large chat, once dragged
    /// (`App::side_width`); saved when a resize ends.
    pub sidebar_width: Option<u16>,
    /// Saved straight to settings when changed.
    pub appearance: settings::Appearance,
    pub user_audio: BTreeMap<String, settings::UserAudio>,
    /// Settings > Audio > Even out voices. Saved straight away when changed.
    pub even_out_voices: bool,
    /// Settings > Streaming > Even out streams. Saved straight away when changed; the voice
    /// tick reads it from the stream surfaces.
    pub even_out_streams: bool,
    /// `user_audio` and `even_out_voices` as the voice threads read them.
    pub listening: Arc<client::Listening>,
    /// How loud people were in earlier runs.
    pub voice_memory: voice_memory::VoiceMemory,
    /// Each streamer's stream volume, by identity, as saved: where their streams start. Each
    /// stream then has its own for as long as it runs.
    pub stream_volumes: BTreeMap<String, u16>,
    /// When a stream volume last changed without being saved; saved a moment after a drag.
    pub stream_volumes_changed: Option<Instant>,
    /// The streamers whose stream sound is muted, by identity, as saved.
    pub stream_muted: BTreeSet<String>,
    /// The people whose streams you join by yourself, by identity, as saved.
    pub auto_watch: BTreeSet<String>,
    /// Your friends and blocked people, saved straight away when changed.
    pub contacts: contacts::Settings,
    /// TeamSpeak 3's, while you pick which to bring over.
    pub contacts_import: Option<contacts::Import>,
    /// They are being read.
    pub contacts_reading: bool,
    /// How the last import went, or why it didn't work.
    pub contacts_note: Option<Result<String, String>>,
    /// Whose mark goes, by identity, if the button beside them is pressed again.
    pub contacts_removing: Option<(String, crate::armed::Armed)>,
    pub sound_cues: bool,
    pub sounds: sounds::Settings,
    pub share_defaults: streaming::publishing::ShareDefaults,
    /// The output picked last to take a share's sound from, where it isn't the system's default.
    /// Whether shares started with one press are private, once you picked it in the share dialog.
    pub share_private: Option<bool>,
    pub share_output: Option<audio::DeviceChoice>,
    /// Settings > Streaming, applied when a share starts.
    pub stream_options: settings::Streaming,
    /// Who may draw on what you share, and your colour on what you watch.
    pub drawing: settings::Drawing,
    /// The streams' layout and details toggle, saved straight away and shared by every server.
    pub stream_view: settings::StreamView,
    /// Settings > Chat. Saved straight to settings when changed.
    pub chat_options: settings::Chat,
    /// The chat history on disk, opened the first time it is needed.
    pub chat_store: Option<chat_store::Store>,
    /// It couldn't be opened or written; it is left alone until the app restarts.
    pub chat_store_failed: bool,
    /// TeamSpeak's sounds, once they have been looked for (`Message::FindSounds`).
    pub sound_bank: Arc<sounds::Bank>,
    /// The sound volume moved and hasn't been saved yet.
    pub sounds_unsaved: bool,
    /// The playback volume, threshold or release delay moved and hasn't been saved yet.
    pub audio_unsaved: bool,
    /// Why the nickname typed in Settings wasn't kept, shown under its field.
    pub nickname_error: Option<String>,
    #[cfg(test)]
    pub played_sounds: Vec<sounds::Sound>,
    /// System notifications shown, by title.
    #[cfg(test)]
    pub shown_toasts: Vec<String>,
    #[cfg(test)]
    pub toast_bodies: Vec<String>,
    #[cfg(test)]
    pub toast_links: Vec<String>,
    /// When the last system notification went out, so a burst shows one.
    pub last_toast: Option<Instant>,
    /// What a click on one of them leads to.
    pub notice_links: notify::Links,
    /// Servers, by address, that a notification says you aren't on, until they are back or you
    /// have looked.
    pub losses_told: BTreeSet<String>,
    /// What was in the message box of a server whose connection ended by itself, by its address,
    /// for when it is made again.
    pub unsent: HashMap<String, unsent::Unsent>,
    /// What became of files sent on a server, or downloaded, while their rows were out of sight
    /// and the window wasn't in front.
    pub file_troubles: Vec<chat_transfers::Trouble>,
    /// Messages for you since the window was last in front.
    pub missed: Vec<Missed>,
    /// A notification says who wrote to you while the window is out of sight.
    pub message_notices: bool,
    /// How the microphone starts on a server you connect to.
    pub mic_start: settings::MicStart,
    /// A notice says so when you talk while muted.
    pub muted_notice: bool,
    /// A notice says that your microphone is on when a server connects with it open.
    pub mic_on_notice: bool,
    /// What you share as an update restarts the app, or as the connection drops, goes live again.
    pub share_after_update: bool,
    /// `custom_themes` as written in the settings file.
    pub custom_themes: Vec<serde_json::Value>,
    pub theme_library: themes::Library,
    /// The desktop's theme, on Omarchy.
    pub omarchy: Option<omarchy::Current>,
    /// Whether the system is in dark mode, refreshed with each usage tick.
    pub system_dark: bool,
    pub window_size: (f32, f32),
    pub next_usage_tick: Instant,
    pub handle: Option<rune::AppHandle<App>>,
    pub ui: ui::UiState,
    pub address: String,
    pub nickname: String,
    pub password: String,
    pub devices: audio::Devices,
    /// Reads the device list again; tests swap in a fixed one.
    pub list_devices: fn() -> anyhow::Result<audio::Devices>,
    /// What is wrong with the devices, as the servers last told.
    pub device_trouble: Option<hub::Trouble>,
    /// Starts a connection or the microphone test; a stand-in in tests.
    pub start_client: StartClient,
    /// Whether a window can be captured now; a stand-in in tests.
    pub window_state: fn(u64) -> streaming::WindowState,
    /// The monitor at a screen's place in the list; a stand-in in tests.
    pub monitor: fn(u64) -> Option<String>,
    /// Whether the system lets the screen be recorded; a stand-in in tests.
    pub screen_allowed: fn() -> bool,
    /// The devices chosen in Settings; `None` for the system's default.
    pub input: Option<audio::DeviceChoice>,
    pub output: Option<audio::DeviceChoice>,
    /// Saved servers. Adding, editing or removing one saves the list straight away.
    pub servers: Vec<settings::Server>,
    /// The TeamSpeak identities brought over, for saved servers to connect with.
    pub identities: identities::Identities,
    pub server_icons: server_icons::Icons,
    /// How often a picture was asked for, to tell one choice from the next.
    pub icon_picks: u64,
    /// Server passwords by address, kept until the app quits and never saved.
    pub server_passwords: HashMap<String, String>,
    /// The Add or Edit Server dialog, while it is open.
    pub server_editor: Option<ServerEditor>,
    /// Servers that refused the password they were given, in that order: the dialog asks for the
    /// first one's, and goes on to the next once that is answered.
    pub server_password_prompts: VecDeque<ServerPasswordPrompt>,
    pub loopback: bool,
    pub closing: bool,
    pub level: f32,
    /// Where this release would install, while it runs from somewhere temporary.
    pub install_offer: Option<install::Offer>,
    /// The install dialog shows at launch until answered.
    pub install_prompt: bool,
    /// Its "Don't ask again" is ticked.
    pub install_remember: bool,
    /// It was turned down with that tick, kept for the first save while setup hasn't saved yet.
    pub never_install: bool,
    pub installing: bool,
    /// The close button asked whether to hide or quit; `close_remember` is its "Don't ask
    /// again".
    pub close_prompt: bool,
    pub close_remember: bool,
    /// What that asks about is an update's restart.
    pub close_restarts: bool,
    /// The server to leave once you say yes, since files are still being sent there.
    pub disconnect_prompt: Option<hub::SessionId>,
    /// The window has the system's focus; false while another app is in front or it is minimized.
    pub window_focused: bool,
    /// The window is hidden in the tray.
    pub window_hidden: bool,
    /// The window's last known place, kept from before it hid, for saving at quit.
    pub window_place: Option<settings::WindowPlace>,
    /// When its place was last looked at to be saved.
    pub window_place_checked: Instant,
    /// Start with Windows, as the Run entry says.
    pub autostart: autostart::Autostart,
    /// Setup was opened from Settings over a saved profile, so it can be cancelled.
    pub redoing_setup: bool,
    pub process_monitor: usage::ProcessMonitor,
    pub process_usage: usage::ProcessUsage,
    pub cpu_history: usage::MetricHistory,
    pub ram_history: usage::MetricHistory,
    pub tab: Tab,
    pub monster: monster::Tracker,
    /// The switches under the Monster page's caffeine chart.
    pub caffeine: settings::Caffeine,
    /// The one among them that tells your channel about a card you opened.
    pub announce_cards: bool,
    /// Your weight in kg, if given under the chart: your own half-life goes by it.
    pub caffeine_weight: Option<u32>,
    /// When the people around you drank their recent cans, for the level beside their names.
    pub levels: monster::Levels,
    /// When your level falls under the notice's, in Unix seconds, if it is above it now.
    pub caffeine_low_at: Option<i64>,
    /// The low-caffeine notice is up.
    pub caffeine_low: bool,
    /// The mark was slid and waits to be saved.
    pub caffeine_unsaved: bool,
    /// Your cans were asked for at launch, so the level and the notice don't wait for the page.
    pub monster_warmed: bool,
    /// Counts what you do for a recap, if you said yes.
    pub recap: recap::Recap,
    /// What it asked of the server, for tests, which run nothing.
    #[cfg(test)]
    pub recap_sent: Vec<recap::Effect>,
    /// Whether crashes and problems are reported; `None` until you answered.
    pub problem_reports: Option<bool>,
    pub reports: reports::Reports,
    /// Keeps the travelling settings the same as the collection server account's.
    pub settings_sync: settings_sync::SettingsSync,
    /// What settings sync asked of the server, for tests, which run nothing.
    #[cfg(test)]
    pub settings_sync_sent: Vec<settings_sync::Effect>,
    /// Which TeamSpeak server the backend keeps channel history for.
    pub chat_server: chat_share::Server,
    /// Files sent in chat, on every server: their previews, downloads and the picture open
    /// full size.
    pub previews: chat_preview::Previews,
    /// The public key of Flexspeak's own identity, read once to tell whether the account has it
    /// linked; `Some(None)` when it couldn't be read.
    pub own_key: Option<Option<tsproto_types::crypto::EccKeyPubP256>>,
    /// What shared channel history asked of the backend, for tests, which run nothing.
    #[cfg(test)]
    pub chat_share_sent: Vec<(hub::SessionId, chat_share::Effect)>,
    /// Holds uploads back while they would delay your voice.
    pub pace: Arc<pacing::Pace>,
    /// What files sent in chat asked of the backend and Files, for tests, which run nothing.
    #[cfg(test)]
    pub chat_files_sent: Vec<(hub::SessionId, crate::chat_files::Effect)>,
    /// The card reveal's sound; dropping it fades the sound out.
    pub reveal_sound: Option<reveal_sound::Playing>,
    /// The card just added, told to the channel once its reveal is over.
    pub announce: Option<monster::Unboxed>,
    /// Someone else's card chime, kept so it plays to the end.
    pub unbox_sound: Option<reveal_sound::Playing>,
    /// Whether `Message::UnboxTick` is already on its way.
    pub unbox_ticking: bool,
    /// The open Settings window's category; Settings floats over whichever page is showing.
    pub settings_page: Option<SettingsPage>,
    /// The category Settings reopens on.
    pub settings_recent: SettingsPage,
    /// What the Settings search field holds; empty shows the chosen category.
    pub settings_query: String,
    pub heap_usage: memory::HeapUsage,
    /// Writes the process's memory to the log; see [`memory_log`].
    pub memory_log: memory_log::Watch,
    pub audio_buffer_bytes: usize,
    /// What became of incoming voice, refreshed with the other usage figures.
    pub voice_playback: audio::VoicePlayback,
    pub recording: Option<profiler::Recording>,
    pub trace_summary: Option<profiler::TraceSummary>,
    pub trace_path: Option<PathBuf>,
    pub trace_saving: bool,
    /// The log file gets debug detail too; saved straight away when changed.
    pub debug_logging: bool,
    /// Settings > Appearance > Interface Size, in percent; saved straight away when changed.
    pub interface_size: u16,
    /// A diagnostics bundle is being zipped.
    pub diagnostics_saving: bool,
    /// The last diagnostics bundle saved this run.
    pub diagnostics_path: Option<PathBuf>,
    /// Where the log files are (`diagnostics::folder`).
    pub log_folder: Option<PathBuf>,
    pub updater: updater::Updater,
    /// Where to return after an update's restart, until it has been reached.
    pub resume: Option<resume::Resume>,
    pub resume_started: bool,
    /// The channel, with its password, the next connection asks to arrive in.
    pub arrive_in: Option<(u64, String)>,
    /// Asked for during the microphone test, which is ending for them: one for each server.
    pub after_test: Vec<connecting::AfterTest>,
    /// The next connection wasn't asked for by hand: at sign-in, or after an update's restart.
    /// Nobody may be there to press Connect again, so it keeps trying like a dropped one.
    pub unattended: bool,
    pub auto_connect_checked: bool,
    /// Every server connected or connecting, oldest first.
    pub sessions: Vec<ServerSession>,
    /// The server the window shows. The microphone goes to every one you are unmuted on.
    pub active: Option<hub::SessionId>,
    /// Stands in for the active server while there is none: the saved-server page and setup.
    pub home: ServerSession,
    pub next_session: u64,
    /// How often the server on screen has changed, for [`ServerSession::shown`].
    pub switches: u64,
    /// When a connection last broke off.
    pub dropped_at: Option<Instant>,
    /// Servers connect at launch and you haven't chosen one to look at: one that is up may
    /// take the place of one that can't be reached.
    pub settling: bool,
}

impl App {
    pub(crate) fn new(handle: Option<rune::AppHandle<App>>) -> Self {
        // A connection says in plain words what it can't do without them.
        let devices = audio::devices().unwrap_or_else(|error| {
            tracing::warn!("Audio devices not listed: {error:#}");
            audio::Devices::default()
        });
        let mut app = Self::with_devices(devices, None);
        app.handle = handle;
        app.window_hidden = ui::STARTED_HIDDEN.load(Ordering::Relaxed);
        app.window_focused = !app.window_hidden;
        if !ui::tooling() && install::is_installed() {
            autostart::follow();
        }
        app.autostart = autostart::current();
        app.system_dark = system_appearance::is_dark().unwrap_or(true);
        app.monster.set_server(monster::built_in_server());
        let writer = settings_writer::shared();
        ui::forward_settings_reports(app.handle.clone(), writer.reports());
        app.settings_writer = Some(writer);
        match settings::path() {
            Ok(path) => app.load_settings(path),
            Err(error) => (app.alerts).raise(Source::SettingsLoad, file_words::sentence(&error)),
        }
        app.omarchy = omarchy::poll(&app.theme_library);
        let (mut shortcuts, events) =
            shortcuts::Shortcuts::new(app.ptt.clone(), app.whisper_shared.clone());
        let _ = shortcuts.set_ptt_used(app.transmission.mode == transmission::Mode::PushToTalk);
        if app.onboarding.is_none() {
            app.shortcut_error = shortcuts
                .configure(&app.keybinds, &app.whisper_in_use())
                .err()
                .map(|error| format!("{error:#}"));
            if shortcuts::supported()
                && let Some(error) = &app.shortcut_error
            {
                app.alerts.raise(Source::Shortcuts, error);
            }
        }
        if !shortcuts::supported() {
            app.shortcut_error =
                Some("Global shortcuts require X11; native Wayland is not supported.".into());
        }
        let auto_download = app.updater.auto_download;
        app.updater = updater::Updater::new(
            updater::Build::running(),
            updater::Package::detect(),
            auto_download,
        );
        app.install_offer = install::offer();
        app.install_prompt = app.install_offer.is_some()
            && !app
                .saved
                .as_ref()
                .is_some_and(|saved| saved.skip_install_prompt);
        if app.updater.unsupported().is_none() {
            updater::clean_up();
            updater::forget_installed_later();
            let first = Instant::now() + updater::FIRST_CHECK_DELAY;
            app.updater.next_check = Some(first);
            app.updater.next_listen = Some(first);
        }
        if !ui::tooling() {
            match identities::folder() {
                Ok(folder) => app.identities.open(folder),
                Err(error) => tracing::warn!("No place for TeamSpeak identities: {error:#}"),
            }
            app.server_icons.folder = app.settings_path.as_deref().map(server_icons::folder);
            if let Some(saved) = &app.saved {
                app.server_icons.tidy(&saved.servers);
            }
        }
        if let Some(path) = &app.settings_path {
            audio_processing::GAINS.load(&audio_processing::Gains::path(path));
        }
        if app.onboarding.is_none()
            && let Some(path) = &app.settings_path
        {
            app.resume = resume::take(&resume::path(path), SystemTime::now());
        }
        // Settings sync checks the account at launch, so the session is read now rather than
        // when the Monster page first opens.
        if app.onboarding.is_none() && app.monster.online() {
            app.monster.session = app.read_backend_session();
            app.monster.session_read = true;
        }
        app.monster.used_before = app.monster.session.is_some()
            || (app.settings_path.as_deref()).is_some_and(|path| monster::path(path).exists());
        app.sync_page_visibility();
        app.permissions.refresh();
        app.shortcuts = Some(shortcuts);
        if app.shortcut_error.is_none() {
            let (keys, whisper) = (app.keybinds.clone(), app.whisper_in_use());
            app.report_taken_shortcuts(&keys, &whisper);
        }
        ui::forward_shortcuts(app.handle.clone(), events);
        app.sync_fields();
        app
    }

    pub(crate) fn with_devices(devices: audio::Devices, error: Option<String>) -> Self {
        let mut process_monitor = usage::ProcessMonitor::new();
        let process_usage = process_monitor.sample();
        let mut cpu_history = usage::MetricHistory::new(Instant::now());
        let mut ram_history = usage::MetricHistory::new(Instant::now());
        cpu_history.push(Instant::now(), process_usage.cpu_percent.map(f64::from));
        ram_history.push(
            Instant::now(),
            process_usage.memory_bytes.map(|bytes| bytes as f64),
        );
        let mut alerts = Alerts::default();
        if let Some(error) = error {
            alerts.raise(Source::Audio, error);
        }
        Self {
            onboarding: None,
            onboarding_error: None,
            setup: onboarding_app::Setup::default(),
            permissions: permissions::Permissions::default(),
            saved: None,
            shortcuts: None,
            taken_shortcuts: Vec::new(),
            unheard: false,
            keybinds: shortcuts::Keybinds::default(),
            keybind_draft: shortcuts::Keybinds::default(),
            extras: extras::Chosen::default(),
            monster_used: None,
            whisper: whisper::Settings::default(),
            whisper_shared: Arc::default(),
            whisper_editor: None,
            whisper_import: None,
            whisper_reading: false,
            whisper_note: None,
            whispering: None,
            last_whisper: None,
            key_capture: None,
            #[cfg(test)]
            shortcuts_given: shortcuts::Keybinds::default(),
            teamspeak: teamspeak_app::State::default(),
            shortcut_error: None,
            settings_path: None,
            settings_writer: None,
            settings_unwritten: false,
            settings_damaged: None,
            settings_edit_problem: None,
            alerts,
            settings_message: None,
            hub: Arc::new(hub::AudioHub::default()),
            playback_volume: Arc::new(audio::PlaybackVolume::default()),
            audio_processing: audio_processing::Settings::default(),
            transmission: transmission::Settings::default(),
            ptt: Arc::new(AtomicBool::new(false)),
            channel_health_visible: Arc::new(AtomicBool::new(true)),
            hide_system_clients: Arc::new(AtomicBool::new(true)),
            log_pane: settings::LogPane::default(),
            chat_height: None,
            sidebar_width: None,
            appearance: settings::Appearance::default(),
            user_audio: BTreeMap::new(),
            even_out_voices: false,
            even_out_streams: false,
            listening: Arc::default(),
            voice_memory: Default::default(),
            stream_volumes: BTreeMap::new(),
            stream_volumes_changed: None,
            stream_muted: BTreeSet::new(),
            auto_watch: BTreeSet::new(),
            contacts: contacts::Settings::default(),
            contacts_import: None,
            contacts_reading: false,
            contacts_note: None,
            contacts_removing: None,
            sound_cues: true,
            sounds: sounds::Settings::default(),
            share_defaults: Default::default(),
            share_private: None,
            share_output: None,
            stream_options: settings::Streaming::default(),
            drawing: settings::Drawing::default(),
            stream_view: settings::StreamView::default(),
            chat_options: settings::Chat::default(),
            chat_store: None,
            chat_store_failed: false,
            sound_bank: Arc::default(),
            sounds_unsaved: false,
            audio_unsaved: false,
            nickname_error: None,
            #[cfg(test)]
            played_sounds: Vec::new(),
            #[cfg(test)]
            shown_toasts: Vec::new(),
            #[cfg(test)]
            toast_bodies: Vec::new(),
            #[cfg(test)]
            toast_links: Vec::new(),
            last_toast: None,
            notice_links: notify::Links::default(),
            losses_told: BTreeSet::new(),
            unsent: HashMap::new(),
            file_troubles: Vec::new(),
            missed: Vec::new(),
            message_notices: true,
            mic_start: settings::MicStart::default(),
            muted_notice: true,
            mic_on_notice: true,
            share_after_update: true,
            custom_themes: Vec::new(),
            theme_library: themes::Library::new(&[]),
            omarchy: None,
            system_dark: true,
            // A headless `--size` run lays its first frame out at that size.
            window_size: ui::requested_size().unwrap_or((1180.0, 790.0)),
            next_usage_tick: Instant::now() + usage::REFRESH_INTERVAL,
            handle: None,
            ui: ui::UiState::default(),
            input: None,
            output: None,
            devices,
            device_trouble: None,
            window_state: streaming::window_state,
            monitor: streaming::monitor,
            screen_allowed,
            list_devices: if cfg!(test) {
                || Err(anyhow::anyhow!("Tests read no devices"))
            } else {
                audio::devices
            },
            start_client: if cfg!(test) {
                |_, _| Err(anyhow::anyhow!("Tests connect to nothing"))
            } else {
                client::start
            },
            address: "ts.zirkumflex.io".into(),
            nickname: "Flexspeak".into(),
            password: String::new(),
            servers: Vec::new(),
            identities: identities::Identities::default(),
            server_icons: server_icons::Icons::default(),
            icon_picks: 0,
            server_passwords: HashMap::new(),
            server_password_prompts: VecDeque::new(),
            server_editor: None,
            loopback: false,
            closing: false,
            level: 0.0,
            install_offer: None,
            install_prompt: false,
            install_remember: false,
            never_install: false,
            installing: false,
            close_prompt: false,
            close_remember: false,
            close_restarts: false,
            disconnect_prompt: None,
            switches: 0,
            dropped_at: None,
            settling: false,
            window_focused: true,
            window_hidden: false,
            window_place: None,
            window_place_checked: Instant::now(),
            autostart: autostart::Autostart::default(),
            redoing_setup: false,
            process_monitor,
            process_usage,
            cpu_history,
            ram_history,
            tab: Tab::Home,
            monster: monster::Tracker::default(),
            caffeine: settings::Caffeine::default(),
            announce_cards: true,
            caffeine_weight: None,
            levels: monster::Levels::default(),
            caffeine_low_at: None,
            caffeine_low: false,
            caffeine_unsaved: false,
            monster_warmed: false,
            settings_sync: settings_sync::SettingsSync::new(0),
            recap: recap::Recap::default(),
            #[cfg(test)]
            recap_sent: Vec::new(),
            problem_reports: None,
            reports: reports::Reports::default(),
            #[cfg(test)]
            settings_sync_sent: Vec::new(),
            chat_server: chat_share::Server::default(),
            // Screenshots and tests show what their scene gives them and load nothing.
            previews: chat_preview::Previews::new(cfg!(test) || ui::tooling()),
            own_key: None,
            #[cfg(test)]
            chat_share_sent: Vec::new(),
            #[cfg(test)]
            chat_files_sent: Vec::new(),
            pace: Arc::default(),
            reveal_sound: None,
            announce: None,
            unbox_sound: None,
            unbox_ticking: false,
            settings_page: None,
            settings_recent: SettingsPage::Profile,
            settings_query: String::new(),
            heap_usage: memory::snapshot(),
            memory_log: memory_log::Watch::new(Instant::now()),
            audio_buffer_bytes: 0,
            voice_playback: Default::default(),
            recording: None,
            trace_summary: None,
            trace_path: None,
            trace_saving: false,
            debug_logging: false,
            interface_size: 100,
            diagnostics_saving: false,
            diagnostics_path: None,
            log_folder: diagnostics::folder(),
            // Previews and tests never check; `new` enables real builds.
            updater: updater::Updater::new(None, Err(String::new()), true),
            resume: None,
            resume_started: false,
            arrive_in: None,
            after_test: Vec::new(),
            unattended: false,
            auto_connect_checked: false,
            sessions: Vec::new(),
            active: None,
            next_session: 1,
            home: ServerSession::new(
                hub::SessionId(0),
                String::new(),
                String::new(),
                String::new(),
                Arc::new(streaming::Surfaces::default()),
                Arc::new(AtomicBool::new(false)),
            ),
        }
    }
}

impl Drop for App {
    fn drop(&mut self) {
        for session in &self.sessions {
            if let Some(sender) = &session.session {
                let _ = sender.try_send(client::Command::Stop);
            }
        }
    }
}
