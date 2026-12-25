#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod alerts;
mod audio;
mod audio_processing;
mod autostart;
mod backend_api;
mod changelog;
mod chat;
mod chat_files;
mod chat_preview;
mod chat_share;
mod chat_store;
mod client;
mod command_flow;
mod connection_charts;
mod contacts;
mod contacts_app;
mod diagnostics;
mod folder_zip;
mod hub;
mod icon_downloads;
mod icons;
mod identities;
mod install;
mod keyboard;
mod leveler;
mod lyl;
mod memory;
mod memory_log;
mod monster;
#[cfg(any(target_os = "macos", target_os = "windows"))]
mod native_audio;
mod network;
mod notify;
mod omarchy;
mod onboarding;
mod pacing;
mod permissions;
mod profiler;
#[cfg(windows)]
mod push_to_talk;
mod recap;
mod recap_app;
mod reports;
mod resume;
mod reveal_sound;
mod role_icons;
mod secret;
mod server_icons;
mod server_layout;
mod server_log;
mod session_end;
mod settings;
mod settings_sync;
mod settings_writer;
mod shortcuts;
mod sounds;
mod stamp;
mod streaming;
mod system_appearance;
mod themes;
mod transmission;
mod tray;
mod ts3_import;
mod ts6_import;
mod ui;
mod updater;
mod usage;
mod voice_levels;
mod voice_memory;
mod whisper;
mod whisper_app;
mod window_icon;
mod window_place;

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    path::{Path, PathBuf},
    process::Command,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Instant, SystemTime},
};

use tokio::sync::mpsc;

use alerts::{Alerts, Source};
use connection_charts::ConnectionHistory;
use flexspeak_api::usage::Metric;
use icons::Icon;
use ui::Task;

const MIN_SIZE: (f32, f32) = (760.0, 560.0);
/// Where the project lists what is counted and sent, one by one.
const WHAT_IS_SENT: &str =
    "https://github.com/zirkumflex-group/flexspeak#usage-data-and-problem-reports";
/// How long a closed window's servers get to acknowledge the goodbye before the app quits
/// regardless: each session waits up to 2 s for its server, after stopping its streams.
const QUIT_DEADLINE: std::time::Duration = std::time::Duration::from_secs(4);
/// How long a connection waits for the channel it should go to to show up in the list.
const RESUME_CHANNEL_WAIT: std::time::Duration = std::time::Duration::from_secs(10);
/// At most one system notification this often; the rest of a burst only flashes the taskbar.
const TOAST_GAP: std::time::Duration = std::time::Duration::from_secs(10);
/// Why system audio stayed off on a running share.
const NO_SYSTEM_AUDIO_DEVICE: &str =
    "No output device was found to take it from. Your share carries on without sound.";
/// How long after an update's restart or a lost connection your shares may still go live again.
/// Later you may be doing something else, and don't expect your screen to be seen.
const RESHARE_WAIT: std::time::Duration = std::time::Duration::from_secs(2 * 60);
/// How long after one look for the sources to share again the next one waits.
const RESHARE_LOOK: std::time::Duration = std::time::Duration::from_secs(5);

fn main() -> anyhow::Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    // The client and `--probe` keep a log file; previews and the other tools only print.
    let logged = match args.first().map(String::as_str) {
        None | Some("--probe") => true,
        Some(first) => first == autostart::MINIMIZED || notify::is_link(first),
    } && !args.iter().any(|arg| ui::is_tool_flag(arg));
    let terminal = !logged || args.first().is_some_and(|arg| arg == "--probe");
    diagnostics::init(logged, logged && settings::debug_logging_saved(), terminal);
    match args.first().map(String::as_str) {
        Some("--list-devices") => {
            let devices = audio::devices()?;
            println!("Microphones:");
            for device in &devices.inputs {
                println!(
                    "  {}{}",
                    device.name,
                    if Some(device) == devices.input.as_ref() {
                        " [default]"
                    } else {
                        ""
                    }
                );
            }
            println!("Playback devices:");
            for device in &devices.outputs {
                println!(
                    "  {}{}",
                    device.name,
                    if Some(device) == devices.output.as_ref() {
                        " [default]"
                    } else {
                        ""
                    }
                );
            }
            return Ok(());
        }
        Some("--probe") => {
            let probed = client::probe(
                args.get(1)
                    .map(String::as_str)
                    .unwrap_or("ts.zirkumflex.io"),
            );
            if let Err(error) = &probed {
                tracing::error!("Probe failed: {error:#}");
            }
            diagnostics::session_end();
            return probed;
        }
        Some("--help" | "-h") => {
            println!(
                "Flexspeak\n\nNo arguments       Open the client\n--list-devices     List audio inputs and outputs\n--probe ADDRESS    Connect muted, report server state, disconnect\n--identity-path    Print the local identity file path\n--settings-path    Print the portable settings JSON path\n--uninstall        Remove the installed Windows copy (settings stay)\n--version          Print the build and the newest change it lists"
            );
            return Ok(());
        }
        // A release is asked this before it goes out (`check_stamp` in scripts/release.py).
        Some("--version") => {
            match updater::Build::running() {
                Some(build) => println!("Flexspeak {}", build.label()),
                None => println!("Flexspeak {} · development", env!("CARGO_PKG_VERSION")),
            }
            if let Some(newest) = changelog::entries().first() {
                println!("Changes up to build {}", newest.build.number);
            }
            return Ok(());
        }
        Some("--identity-path") => {
            println!("{}", client::identity_path()?.display());
            return Ok(());
        }
        Some("--settings-path") => {
            println!("{}", settings::path()?.display());
            return Ok(());
        }
        Some("--uninstall") => return install::uninstall(),
        // Start with Windows, with Start Minimized: the window waits in the notification area.
        Some(autostart::MINIMIZED) => {}
        // A click on a notification. The window goes to what it was about (`ui::run`).
        Some(link) if notify::is_link(link) => {}
        // Rune's headless preview tooling (`--snap`, `--scene`, `--tree`, …) reads the rest.
        Some(other) if ui::is_tool_flag(other) => {}
        Some(other) => anyhow::bail!("Unknown argument '{other}'. Use --help."),
        None => {}
    }
    // Previews and other tools run beside the real client, so only the client itself is single.
    let tool = ui::tooling();
    if !tool {
        rune::url_schemes([notify::SCHEME]);
        // A second launch brings the running window forward, from the tray too, and ends.
        if !rune::single_instance("io.venator.flexspeak") {
            diagnostics::discard();
            return Ok(());
        }
        diagnostics::tidy_later();
        session_end::install();
        tray::allow();
        // Rune ends the process once the app has quit and never returns from `run`, so the
        // last settings and the log's last line are written from its last step.
        rune::fast_exit(last_step);
    }
    ui::run(ui::Launch {
        restore_place: !tool,
        minimized: !tool && args.iter().any(|arg| arg == autostart::MINIMIZED),
    });
    last_step();
    Ok(())
}

fn last_step() {
    settings_writer::finish();
    diagnostics::session_end();
}

struct App {
    onboarding: Option<onboarding::Step>,
    onboarding_error: Option<String>,
    permissions: permissions::Permissions,
    saved: Option<settings::Settings>,
    shortcuts: Option<shortcuts::Shortcuts>,
    /// The shortcuts another app holds, named on their rows in Settings.
    taken_shortcuts: Vec<shortcuts::Binding>,
    keybinds: shortcuts::Keybinds,
    keybind_draft: shortcuts::Keybinds,
    /// Settings > Whisper as saved; changes apply and save straight away.
    whisper: whisper::Settings,
    /// What the servers and the audio thread read about whispering without a message.
    whisper_shared: Arc<whisper::Shared>,
    whisper_editor: Option<whisper_app::Editor>,
    whisper_import: Option<whisper_app::Import>,
    whispering: Option<whisper_app::Whispering>,
    last_whisper: Option<whisper_app::Whisperer>,
    /// The shortcut being recorded, if Change was pressed.
    key_capture: Option<KeyCapture>,
    /// TeamSpeak 6's settings file, if setup found one to offer.
    ts6_path: Option<PathBuf>,
    /// What was read from it, once the user chose to.
    ts6: Option<ts6_import::Imported>,
    shortcut_error: Option<String>,
    settings_path: Option<PathBuf>,
    /// Writes the settings on a thread of its own. Without one, as in tests, saving waits.
    settings_writer: Option<Arc<settings_writer::Writer>>,
    /// The last settings didn't reach the disk, and an alert says so until some do.
    settings_unwritten: bool,
    alerts: Alerts,
    settings_message: Option<String>,
    hub: Arc<hub::AudioHub>,
    playback_volume: Arc<audio::PlaybackVolume>,
    audio_processing: audio_processing::Settings,
    transmission: transmission::Settings,
    ptt: Arc<AtomicBool>,
    channel_health_visible: Arc<AtomicBool>,
    subscribe_all: Arc<AtomicBool>,
    /// Settings > Server > Hide system clients, as the connections read it. Saved straight
    /// away when changed.
    hide_system_clients: Arc<AtomicBool>,
    /// How tall the sidebar's log stands and whether it is folded; saved when a resize ends or
    /// it opens or folds, not held until the Settings page saves.
    log_pane: settings::LogPane,
    /// How tall the chat stands over the stage's corner, in points, once dragged; saved when
    /// a resize ends.
    chat_height: Option<u16>,
    /// Saved straight to settings when changed.
    appearance: settings::Appearance,
    user_audio: BTreeMap<String, settings::UserAudio>,
    /// Settings > Audio > Even out voices. Saved straight away when changed.
    even_out_voices: bool,
    /// Settings > Streaming > Even out streams. Saved straight away when changed; the voice
    /// tick reads it from the stream surfaces.
    even_out_streams: bool,
    /// `user_audio` and `even_out_voices` as the voice threads read them.
    listening: Arc<client::Listening>,
    /// How loud people were in earlier runs.
    voice_memory: voice_memory::VoiceMemory,
    /// Each streamer's stream volume, by identity, as saved: where their streams start. Each
    /// stream then has its own for as long as it runs.
    stream_volumes: BTreeMap<String, u16>,
    /// When a stream volume last changed without being saved; saved a moment after a drag.
    stream_volumes_changed: Option<Instant>,
    /// The streamers whose stream sound is muted, by identity, as saved.
    stream_muted: BTreeSet<String>,
    /// The people whose streams you join by yourself, by identity, as saved.
    auto_watch: BTreeSet<String>,
    /// Your friends and blocked people, saved straight away when changed.
    contacts: contacts::Settings,
    /// TeamSpeak 3's, while you pick which to bring over.
    contacts_import: Option<contacts::Import>,
    /// They are being read.
    contacts_reading: bool,
    /// How the last import went, or why it didn't work.
    contacts_note: Option<Result<String, String>>,
    sound_cues: bool,
    sounds: sounds::Settings,
    share_defaults: streaming::publishing::ShareDefaults,
    /// Settings > Streaming, applied when a share starts.
    stream_options: settings::Streaming,
    /// The streams' layout and details toggle, saved straight away and shared by every server.
    stream_view: settings::StreamView,
    /// Settings > Chat. Saved straight to settings when changed.
    chat_options: settings::Chat,
    /// The chat history on disk, opened the first time it is needed.
    chat_store: Option<chat_store::Store>,
    /// It couldn't be opened or written; it is left alone until the app restarts.
    chat_store_failed: bool,
    /// TeamSpeak's sounds, from its install on this computer if there is one.
    sound_bank: sounds::Bank,
    /// The sound volume moved and hasn't been saved yet.
    sounds_unsaved: bool,
    /// The playback volume, threshold or release delay moved and hasn't been saved yet.
    audio_unsaved: bool,
    /// Why the nickname typed in Settings wasn't kept, shown under its field.
    nickname_error: Option<String>,
    #[cfg(test)]
    played_sounds: Vec<sounds::Sound>,
    /// System notifications shown, by title.
    #[cfg(test)]
    shown_toasts: Vec<String>,
    #[cfg(test)]
    toast_links: Vec<String>,
    /// When the last system notification went out, so a burst shows one.
    last_toast: Option<Instant>,
    /// What a click on one of them leads to.
    notice_links: notify::Links,
    /// Messages for you since the window was last in front.
    missed: Vec<Missed>,
    /// A notification says who wrote to you while the window is out of sight.
    message_notices: bool,
    /// How the microphone starts on a server you connect to.
    mic_start: settings::MicStart,
    /// A notice says so when you talk while muted.
    muted_notice: bool,
    /// A notice says that your microphone is on when a server connects with it open.
    mic_on_notice: bool,
    /// What you share as an update restarts the app, or as the connection drops, goes live again.
    share_after_update: bool,
    /// `custom_themes` as written in the settings file.
    custom_themes: Vec<serde_json::Value>,
    theme_library: themes::Library,
    /// The desktop's theme, on Omarchy.
    omarchy: Option<omarchy::Current>,
    /// Whether the system is in dark mode, refreshed with each usage tick.
    system_dark: bool,
    window_size: (f32, f32),
    next_usage_tick: Instant,
    handle: Option<rune::AppHandle<App>>,
    ui: ui::UiState,
    address: String,
    nickname: String,
    password: String,
    devices: audio::Devices,
    /// Reads the device list again; tests swap in a fixed one.
    list_devices: fn() -> anyhow::Result<audio::Devices>,
    /// Whether a window can be captured now; a stand-in in tests.
    window_state: fn(u64) -> streaming::WindowState,
    /// The monitor at a screen's place in the list; a stand-in in tests.
    monitor: fn(u64) -> Option<String>,
    /// Whether the system lets the screen be recorded; a stand-in in tests.
    screen_allowed: fn() -> bool,
    input: Option<audio::DeviceChoice>,
    output: Option<audio::DeviceChoice>,
    /// Saved servers. Adding, editing or removing one saves the list straight away.
    servers: Vec<settings::Server>,
    /// The TeamSpeak identities brought over, for saved servers to connect with.
    identities: identities::Identities,
    server_icons: server_icons::Icons,
    /// How often a picture was asked for, to tell one choice from the next.
    icon_picks: u64,
    /// The one chosen on setup's Server step: for which saved server, or `None` for one that is
    /// new, and which identity.
    setup_identity: Option<(Option<String>, String)>,
    /// The one TeamSpeak uses where no other is chosen, after an import in setup: for the
    /// servers setup adds.
    setup_usual: Option<String>,
    /// Server passwords by address, kept until the app quits and never saved.
    server_passwords: HashMap<String, String>,
    /// The Add or Edit Server dialog, while it is open.
    server_editor: Option<ServerEditor>,
    /// Asks for a server's password after the server refused the one it was given.
    server_password_prompt: Option<ServerPasswordPrompt>,
    loopback: bool,
    closing: bool,
    level: f32,
    /// Where this release would install, while it runs from somewhere temporary.
    install_offer: Option<install::Offer>,
    /// The install dialog shows at launch until answered.
    install_prompt: bool,
    /// Don't Ask Again was chosen, kept for the first save while setup hasn't saved yet.
    never_install: bool,
    installing: bool,
    /// The close button asked whether to hide or quit; `close_remember` is its Don't Ask Again.
    close_prompt: bool,
    close_remember: bool,
    /// Disconnect asked first, because you were sharing live.
    /// The server to leave once you say yes, since you share there.
    disconnect_prompt: Option<hub::SessionId>,
    /// The window has the system's focus; false while another app is in front or it is minimized.
    window_focused: bool,
    /// The window is hidden in the tray.
    window_hidden: bool,
    /// The window's last known place, kept from before it hid, for saving at quit.
    window_place: Option<settings::WindowPlace>,
    /// Start with Windows, as the Run entry says.
    autostart: autostart::Autostart,
    /// Setup was opened from Settings over a saved profile, so it can be cancelled.
    redoing_setup: bool,
    process_monitor: usage::ProcessMonitor,
    process_usage: usage::ProcessUsage,
    cpu_history: usage::MetricHistory,
    ram_history: usage::MetricHistory,
    tab: Tab,
    monster: monster::Tracker,
    /// The switches under the Monster page's caffeine chart.
    caffeine: settings::Caffeine,
    /// Your weight in kg, if given under the chart: your own half-life goes by it.
    caffeine_weight: Option<u32>,
    /// When the people around you drank their recent cans, for the level beside their names.
    levels: monster::Levels,
    /// When your level falls under the notice's, in Unix seconds, if it is above it now.
    caffeine_low_at: Option<i64>,
    /// The low-caffeine notice is up.
    caffeine_low: bool,
    /// The mark was slid and waits to be saved.
    caffeine_unsaved: bool,
    /// Your cans were asked for at launch, so the level and the notice don't wait for the page.
    monster_warmed: bool,
    /// Counts what you do for a recap, if you said yes.
    recap: recap::Recap,
    /// What it asked of the server, for tests, which run nothing.
    #[cfg(test)]
    recap_sent: Vec<recap::Effect>,
    /// Whether crashes and problems are reported; `None` until you answered.
    problem_reports: Option<bool>,
    reports: reports::Reports,
    /// Keeps the travelling settings the same as the collection server account's.
    settings_sync: settings_sync::SettingsSync,
    /// What settings sync asked of the server, for tests, which run nothing.
    #[cfg(test)]
    settings_sync_sent: Vec<settings_sync::Effect>,
    /// Which TeamSpeak server the backend keeps channel history for.
    chat_server: chat_share::Server,
    /// Files sent in chat, on every server: their previews, downloads and the picture open
    /// full size.
    previews: chat_preview::Previews,
    /// The public key of Flexspeak's own identity, read once to tell whether the account has it
    /// linked; `Some(None)` when it couldn't be read.
    own_key: Option<Option<tsproto_types::crypto::EccKeyPubP256>>,
    /// What shared channel history asked of the backend, for tests, which run nothing.
    #[cfg(test)]
    chat_share_sent: Vec<(hub::SessionId, chat_share::Effect)>,
    /// Holds uploads back while they would delay your voice.
    pace: Arc<pacing::Pace>,
    /// What files sent in chat asked of the backend and Files, for tests, which run nothing.
    #[cfg(test)]
    chat_files_sent: Vec<(hub::SessionId, chat_files::Effect)>,
    /// The card reveal's sound; dropping it fades the sound out.
    reveal_sound: Option<reveal_sound::Playing>,
    /// The card just added, told to the channel once its reveal is over.
    announce: Option<monster::Unboxed>,
    /// Someone else's card chime, kept so it plays to the end.
    unbox_sound: Option<reveal_sound::Playing>,
    /// Whether `Message::UnboxTick` is already on its way.
    unbox_ticking: bool,
    /// The open Settings window's category; Settings floats over whichever page is showing.
    settings_page: Option<SettingsPage>,
    /// The category Settings reopens on.
    settings_recent: SettingsPage,
    /// What the Settings search field holds; empty shows the chosen category.
    settings_query: String,
    heap_usage: memory::HeapUsage,
    /// Writes the process's memory to the log; see [`memory_log`].
    memory_log: memory_log::Watch,
    audio_buffer_bytes: usize,
    /// What became of incoming voice, refreshed with the other usage figures.
    voice_playback: audio::VoicePlayback,
    recording: Option<profiler::Recording>,
    trace_summary: Option<profiler::TraceSummary>,
    trace_path: Option<PathBuf>,
    trace_saving: bool,
    /// The log file gets debug detail too; saved straight away when changed.
    debug_logging: bool,
    /// Settings > Appearance > Interface Size, in percent; saved straight away when changed.
    interface_size: u16,
    /// A diagnostics bundle is being zipped.
    diagnostics_saving: bool,
    /// The last diagnostics bundle saved this run.
    diagnostics_path: Option<PathBuf>,
    /// Where the log files are (`diagnostics::folder`).
    log_folder: Option<PathBuf>,
    updater: updater::Updater,
    /// Where to return after an update's restart, until it has been reached.
    resume: Option<resume::Resume>,
    resume_started: bool,
    /// The channel, with its password, the next connection asks to arrive in.
    arrive_in: Option<(u64, String)>,
    /// The next connection wasn't asked for by hand: at sign-in, or after an update's restart.
    /// Nobody may be there to press Connect again, so it keeps trying like a dropped one.
    unattended: bool,
    auto_connect_checked: bool,
    /// Every server connected or connecting, oldest first.
    sessions: Vec<ServerSession>,
    /// The server the window shows. The microphone goes to every one you are unmuted on.
    active: Option<hub::SessionId>,
    /// Stands in for the active server while there is none: the saved-server page and setup.
    home: ServerSession,
    next_session: u64,
    /// How often the server on screen has changed, for [`ServerSession::shown`].
    switches: u64,
    /// When a connection last broke off.
    dropped_at: Option<Instant>,
    /// Servers connect at launch and you haven't chosen one to look at: one that is up may
    /// take the place of one that can't be reached.
    settling: bool,
}

/// One server you're connected to, or connecting to, and what the window shows for it.
struct ServerSession {
    log: server_log::Log,
    /// The public key of the identity you are here with; `None` for Flexspeak's own.
    identity: Option<tsproto_types::crypto::EccKeyPubP256>,
    /// The connection dropped and is coming back.
    reconnecting: bool,
    /// Why it isn't back yet and when it is next tried, once the client has said.
    outage: Option<Outage>,
    /// Why the connection is ending, as the client read it from the server's answer.
    refusal: Option<client::Refusal>,
    /// The first list of streams after joining shows who was already live, not who just went live.
    catalog_seen: bool,
    /// Until then the list is still filling up, as it does over a moment once you have arrived
    /// on the server, in the channel or from another server: what it adds was live before.
    catalog_quiet: Option<Instant>,
    /// What to watch again once it is in the list of streams: what you watched when the
    /// connection dropped or you went to another server, and those you always watch who went
    /// live meanwhile.
    rewatch: Vec<Again>,
    /// When whatever isn't live by then is no longer waited for. Set once this server is the one
    /// shown and connected.
    rewatch_until: Option<Instant>,
    /// How long after that first list they may still come back.
    rewatch_wait: std::time::Duration,
    /// Streams of people you auto-watch whose watch failed, by stream, to be tried again.
    watch_retries: HashMap<String, WatchRetry>,
    /// The channel you asked to join, to tell that apart from being moved.
    expected_channel: Option<u64>,
    quiet_channel_change: bool,
    /// You were just kicked out of your channel, which has its own sound: the change of channel
    /// that follows isn't heard as being moved as well.
    kicked: bool,
    id: hub::SessionId,
    /// The name it's saved under, if it has one.
    name: String,
    /// The nickname you connected with.
    nickname: String,
    address: String,
    password: String,
    session: Option<mpsc::Sender<client::Command>>,
    connected: bool,
    stopping: bool,
    muted: bool,
    deafened: bool,
    server_controls: Option<command_flow::AudioState>,
    controls_pending: bool,
    status: String,
    detail: String,
    sent: u64,
    received: u64,
    state: client::Snapshot,
    collapsed_channels: HashSet<u64>,
    /// The labels of a large server's tree whose sections were opened or closed by hand
    /// (`ui::sections`).
    open_sections: HashSet<u64>,
    closed_sections: HashSet<u64>,
    /// Who people are by their roles, on a server Flexspeak knows.
    role_icons: role_icons::RoleIcons,
    /// What the server called itself last time, until it says so again.
    known_as: String,
    /// Members picked with ⌘/Ctrl-click, to move several at once.
    selected_members: BTreeSet<u16>,
    /// The poke being written.
    poke: Option<PokeDraft>,
    /// The kick or ban awaiting confirmation.
    moderation: Option<ModerationDraft>,
    /// The group ticks in the open member menu, shown until the server confirms them.
    group_edit: Option<GroupEditDraft>,
    /// Pokes received and not yet read, oldest first.
    pokes: Vec<Poke>,
    /// Pokes that arrived while another server was active, for the marker on the rail.
    unseen_pokes: u32,
    /// Channel and server lines that named you while another server was active.
    unseen_mentions: u32,
    /// When this server was last the one shown, counted in switches: the last one you looked
    /// at comes forward when the one on screen goes.
    shown: u64,
    /// Text messages and pokes since connecting.
    chat: chat::Chat,
    /// This connection still has to bring the saved conversations back, which its first tree
    /// does: one try, as History allows then, so turning History on later doesn't load the
    /// disk under what was said meanwhile.
    history_due: bool,
    /// This connection's share of the channel history the backend keeps.
    share: chat_share::Share,
    /// Whether sharing was on, or why not, as last written to the log.
    share_logged: &'static str,
    /// Files on their way to Zirkumflex Files from this server's chat.
    files: chat_files::Queue,
    /// Files waiting in this server's message boxes to go with the next message.
    staged: chat_files::Tray,
    /// Files can be sent here just now: it's the backend's server, and you're signed in with
    /// the identity in use linked.
    files_ready: bool,
    expanded_client: Option<u16>,
    /// Clients heard right now, including yourself while you transmit.
    talking: BTreeSet<u16>,
    /// Who turned out to be a music bot, since connecting.
    music_bots: BTreeSet<u16>,
    /// Who whispers to you there right now.
    whisperers: BTreeSet<u16>,
    /// Your microphone is open here just now: on, and by the key or your voice if it needs one.
    transmitting: bool,
    /// Who just opened a Monster card, shown on their row for a few seconds.
    unboxed: BTreeMap<u16, monster::Lit>,
    client_usage: BTreeMap<u16, Result<usage::ServerUsage, &'static str>>,
    /// What the server said about each person whose Stats page was opened, and when it said it.
    member_stats: BTreeMap<u16, (Instant, client::MemberStats)>,
    /// Each sampled peer's health as their globe shows it.
    client_health: BTreeMap<u16, usage::SteadyHealth>,
    /// Your own health as the footer shows it.
    connection_health: usage::SteadyHealth,
    /// The server is refusing commands as flooding; Flexspeak resends what it must later.
    limited: bool,
    connection_history: ConnectionHistory,
    client_history: ConnectionHistory,
    network_usage: usage::NetworkUsage,
    connection_usage: usage::ConnectionUsage,
    channel_password: String,
    password_channel: Option<u64>,
    password_error: Option<String>,
    /// The password last used to join a channel, so an update's restart can rejoin it.
    channel_secret: Option<(u64, String)>,
    streaming: streaming::View,
    /// Bring this server to the front once it connects, since you just asked for it.
    activate_on_connect: bool,
    /// Where to go once connected: the saved server's default channel, or where this server
    /// was before an update's restart.
    resume: Option<resume::Server>,
    /// The microphone and the sound as they are to be once connected, after an update's restart.
    mic: Option<MicBack>,
    /// Until when `resume` waits for its channel: the server sends the channel list in parts,
    /// and can place you in the lobby before the rest of the list has arrived.
    resume_until: Option<Instant>,
    /// What you shared here before an update's restart, until it is live again or given up on.
    reshare: Option<Reshare>,
}

/// How the microphone and the sound were on a server before an update's restart.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct MicBack {
    muted: bool,
    deafened: bool,
}

impl MicBack {
    fn new(saved: &resume::Server) -> Option<Self> {
        (!saved.untouched).then_some(Self {
            muted: saved.muted,
            deafened: saved.deafened,
        })
    }
}

/// What ended the shares that are to go live again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Interruption {
    Update,
    LostConnection,
}

impl Interruption {
    /// When they ran, as a notice says it.
    fn before(self) -> &'static str {
        match self {
            Self::Update => "before the update",
            Self::LostConnection => "before the connection dropped",
        }
    }
}

/// Shares to take up again after an update's restart or a lost connection, once back in the
/// channel they ran in. Starting or stopping a share by hand, leaving the channel and switching
/// the setting off all end it: from then on only you put something on air.
#[derive(Debug)]
struct Reshare {
    after: Interruption,
    channel: u64,
    /// Whether you have been back in it: from then on, going to another one ends it.
    reached: bool,
    shares: Vec<resume::Share>,
    /// When to look for them next, and whether a look is under way.
    look: Instant,
    looking: bool,
    /// When they are given up on. By the clock on the wall, which goes on while the computer
    /// sleeps: a lid opened again hours later must not put anything on air.
    until: SystemTime,
    /// What is to be said of the ones that can't come back.
    gone: Vec<String>,
    /// What you were told, of those and of the ones waited for.
    said: String,
}

impl Reshare {
    fn new(saved: &resume::Server, restarted: SystemTime) -> Option<Self> {
        let mut reshare = Self::none(Interruption::Update, saved.channel?, restarted);
        reshare.shares = Some(saved.shares.clone()).filter(|shares| !shares.is_empty())?;
        Some(reshare)
    }

    /// Nothing yet to share again in this channel, after an interruption `at` this time.
    fn none(after: Interruption, channel: u64, at: SystemTime) -> Self {
        Self {
            after,
            channel,
            reached: false,
            shares: Vec::new(),
            look: Instant::now(),
            looking: false,
            until: at + RESHARE_WAIT,
            gone: Vec::new(),
            said: String::new(),
        }
    }
}

/// What one look for the sources to share again found.
#[derive(Debug, Clone)]
struct Shareable {
    sources: Vec<streaming::publishing::ShareSource>,
    /// The outputs there now, if one of the shares had sound.
    outputs: Vec<audio::DeviceChoice>,
}

/// What can be shared again: the share dialog's list and, on a Mac, the quick share's, which
/// has the game's window. The dialog's has the system's picker there instead of windows.
fn what_can_be_shared(sound: bool) -> Result<Shareable, String> {
    let mut sources = streaming::share_sources().map_err(|error| error.to_string())?;
    // Asked for without leave, macOS puts its own question up.
    if cfg!(target_os = "macos") && screen_allowed() {
        sources.extend(streaming::quick_share_sources().map_err(|error| error.to_string())?);
    }
    let mut outputs = Vec::new();
    if sound {
        match audio::devices() {
            Ok(devices) => outputs = devices.outputs,
            Err(error) => tracing::warn!("Could not read the audio devices: {error:#}"),
        }
    }
    Ok(Shareable { sources, outputs })
}

/// Whether the system lets the screen be recorded; only macOS asks for leave.
fn screen_allowed() -> bool {
    !cfg!(target_os = "macos")
        || permissions::status(permissions::Kind::Screen) == permissions::Status::Granted
}

impl ServerSession {
    fn new(
        id: hub::SessionId,
        name: String,
        address: String,
        password: String,
        surfaces: Arc<streaming::Surfaces>,
        visible: Arc<AtomicBool>,
    ) -> Self {
        Self {
            expected_channel: None,
            quiet_channel_change: false,
            kicked: false,
            log: server_log::Log::default(),
            identity: None,
            reconnecting: false,
            outage: None,
            refusal: None,
            catalog_seen: false,
            catalog_quiet: None,
            rewatch: Vec::new(),
            rewatch_until: None,
            rewatch_wait: REWATCH_WAIT,
            shown: 0,
            watch_retries: HashMap::new(),
            resume_until: None,
            reshare: None,
            id,
            name,
            nickname: String::new(),
            address,
            password,
            session: None,
            connected: false,
            stopping: false,
            muted: true,
            deafened: false,
            server_controls: None,
            controls_pending: false,
            status: "Ready to connect".into(),
            detail: String::new(),
            sent: 0,
            received: 0,
            state: client::Snapshot::default(),
            collapsed_channels: HashSet::new(),
            open_sections: HashSet::new(),
            closed_sections: HashSet::new(),
            role_icons: role_icons::RoleIcons::default(),
            known_as: String::new(),
            selected_members: BTreeSet::new(),
            poke: None,
            moderation: None,
            group_edit: None,
            pokes: Vec::new(),
            unseen_pokes: 0,
            unseen_mentions: 0,
            chat: chat::Chat::default(),
            history_due: false,
            share: chat_share::Share::default(),
            share_logged: "",
            files: chat_files::Queue::default(),
            staged: chat_files::Tray::default(),
            files_ready: false,
            expanded_client: None,
            talking: BTreeSet::new(),
            music_bots: BTreeSet::new(),
            whisperers: BTreeSet::new(),
            unboxed: BTreeMap::new(),
            client_usage: BTreeMap::new(),
            member_stats: BTreeMap::new(),
            client_health: BTreeMap::new(),
            connection_health: usage::SteadyHealth::default(),
            limited: false,
            connection_history: ConnectionHistory::new(),
            client_history: ConnectionHistory::new(),
            network_usage: usage::NetworkUsage::default(),
            connection_usage: usage::ConnectionUsage::default(),
            channel_password: String::new(),
            password_channel: None,
            password_error: None,
            channel_secret: None,
            streaming: streaming::View::sharing(surfaces, visible),
            activate_on_connect: false,
            transmitting: false,
            resume: None,
            mic: None,
        }
    }

    /// What the rail calls this server: its saved name, else what the server calls itself.
    fn title(&self) -> &str {
        if !self.name.trim().is_empty() {
            self.name.trim()
        } else if !self.state.server.is_empty() {
            &self.state.server
        } else if !self.known_as.is_empty() {
            &self.known_as
        } else {
            self.address.trim()
        }
    }

    /// What the server calls itself, where the name you gave it hides that.
    fn also_called(&self) -> Option<&str> {
        settings::also_called(&self.name, &self.state.server)
    }

    /// What the channel tree shows. Not `everyone` while you see only your own channel's people.
    fn tree(&self, everyone: bool) -> ui::sections::Tree {
        let channels = &self.state.channels;
        let current = self.state.current.as_ref().map(|channel| channel.id);
        let set = ui::sections::Set {
            folded: &self.collapsed_channels,
            open: &self.open_sections,
            closed: &self.closed_sections,
        };
        if lyl::is(&self.state) {
            let standing = self.role_icons.standing;
            return ui::lyl::tree(channels, current, set, everyone, standing);
        }
        ui::sections::of(channels, current, set, everyone)
    }

    /// Keeps the section under this label of a large server's tree open or closed.
    fn set_section(&mut self, label: u64, open: bool) {
        let (to, from) = if open {
            (&mut self.open_sections, &mut self.closed_sections)
        } else {
            (&mut self.closed_sections, &mut self.open_sections)
        };
        from.remove(&label);
        to.insert(label);
    }

    /// Notes what you watch, to watch it again once you are back from another server, laid out
    /// as it was. Not what somebody let you in to by hand: they would be asked again each time.
    fn leave_streams(&mut self) {
        let watches = self.streaming.watches();
        let again = watches.filter(|watch| !watch.comeback.by_hand);
        let again: Vec<_> = again
            .map(|watch| Again::Stream(watch.stream.id.clone()))
            .collect();
        self.expect(again, REWATCH_WAIT);
        self.streaming.leave(|watch| !watch.comeback.by_hand);
        self.streaming.clear_picture();
    }

    /// Notes whom you watch as the connection drops, and how the stage is laid out: as it was
    /// `before` one stream took the whole screen, if one did. By the time you are back they may
    /// be on a new stream: a server that restarts throws everybody out.
    fn lose_streams(&mut self, before: Option<streaming::Arrangement>) {
        if let Some(before) = before {
            self.streaming.arrange(before);
        }
        let members = || self.state.channels.iter().flat_map(|c| &c.members);
        let watched: Vec<_> = self
            .streaming
            .watches()
            .filter_map(|watch| members().find(|member| member.id == watch.stream.publisher))
            .filter(|member| !member.uid.is_empty())
            .map(|member| Again::Person(member.uid.clone()))
            .collect();
        if !watched.is_empty() {
            tracing::info!(
                target: "flexspeak::stream",
                session = self.id.0,
                streams = watched.len(),
                "to be watched again once the connection is back"
            );
        }
        self.expect(watched, REWATCH_WAIT_LOST);
        self.streaming.leave(|_| true);
    }

    /// Adds to what is watched again, each thing once, and how long it is waited for at least.
    fn expect(&mut self, streams: Vec<Again>, wait: std::time::Duration) {
        self.rewatch_wait = if self.rewatch.is_empty() {
            wait
        } else {
            self.rewatch_wait.max(wait)
        };
        for again in streams {
            if !self.rewatch.contains(&again) {
                self.rewatch.push(again);
            }
        }
        self.rewatch_until = None;
    }

    /// Whether nothing you watched before is expected any more.
    fn rewatch_over(&self, now: Instant) -> bool {
        match self.rewatch_until {
            Some(until) => now >= until,
            None => self.rewatch.is_empty(),
        }
    }

    /// The streams in the new list that are to be watched again. Whoever isn't back in time is
    /// let go: a stream doesn't open by itself long after.
    fn watch_again(&mut self, catalog: &[streaming::StreamInfo], now: Instant) -> Vec<String> {
        if self.rewatch_over(now) {
            self.rewatch.clear();
            self.streaming.settle();
        }
        if self.rewatch.is_empty() {
            return Vec::new();
        }
        let until = *self.rewatch_until.get_or_insert(now + self.rewatch_wait);
        let members = self.state.channels.iter().flat_map(|c| &c.members);
        let uids: BTreeMap<u16, &String> = members.map(|member| (member.id, &member.uid)).collect();
        let mut due = Vec::new();
        let mut waiting = Vec::new();
        for again in std::mem::take(&mut self.rewatch) {
            let mut there = catalog
                .iter()
                .filter(|stream| match &again {
                    Again::Stream(id) => stream.id == *id,
                    Again::Person(uid) => uids.get(&stream.publisher) == Some(&uid),
                })
                .peekable();
            if there.peek().is_none() && now < until {
                waiting.push(again.clone());
            }
            for stream in there {
                if self.streaming.watching(&stream.id).is_none() && !due.contains(&stream.id) {
                    due.push(stream.id.clone());
                }
            }
        }
        if waiting.is_empty() && due.is_empty() {
            self.streaming.settle();
        }
        for stream in &due {
            self.show_what_opens(stream);
        }
        self.rewatch = waiting;
        due
    }

    /// Before a stream opens by itself: put away while it was only on offer, it would be heard
    /// and not seen. One you watched and put away stays away.
    fn show_what_opens(&mut self, stream: &str) {
        if !self.streaming.had_a_place(stream) {
            self.streaming.unhide(stream);
        }
    }

    /// How long until a connection that dropped, or one made at sign-in that hasn't got through
    /// yet, is tried again; `None` while an attempt is under way.
    fn retry_in(&self, now: Instant) -> Option<std::time::Duration> {
        self.outage
            .filter(|_| !self.connected)
            .map(|outage| outage.next_try.saturating_duration_since(now))
            .filter(|wait| !wait.is_zero())
    }

    /// Goes to `channel` once connected.
    fn join_on_connect(&mut self, channel: u64) {
        self.resume = Some(resume::Server {
            channel: Some(channel),
            ..resume::Server::default()
        });
    }

    fn clear_client_details(&mut self) {
        self.expanded_client = None;
        self.client_history = ConnectionHistory::new();
    }

    fn can_request_join(&self, loopback: bool, id: u64) -> bool {
        self.connected
            && !loopback
            && !self.stopping
            && self
                .state
                .current
                .as_ref()
                .is_none_or(|current| current.id != id)
            && self.state.channels.iter().any(|channel| {
                channel.id == id && channel.join_access.can_request() && channel.spacer().is_none()
            })
    }

    /// Connected to a TeamSpeak 6 server and in `channel`, where a share can go live.
    fn can_share_in(&self, channel: u64) -> bool {
        self.connected
            && !self.stopping
            && self.state.server_version.starts_with("6.")
            && self.state.current.as_ref().map(|current| current.id) == Some(channel)
    }

    /// `can_request_join` for a channel of this server already in hand, as the tree has for
    /// every row: the same answer without looking the channel up again.
    fn can_request_join_channel(&self, loopback: bool, channel: &client::Channel) -> bool {
        self.connected
            && !loopback
            && !self.stopping
            && self
                .state
                .current
                .as_ref()
                .is_none_or(|current| current.id != channel.id)
            && channel.join_access.can_request()
            && channel.spacer().is_none()
    }

    /// Whether what you say goes to this server, as soon as you say it or hold the key.
    fn hears_you(&self) -> bool {
        self.connected && !self.stopping && !self.muted && !self.deafened && !self.state.silenced
    }

    /// Whether the microphone and sound can be switched: while connected, and while a dropped
    /// connection comes back, when the change waits and applies once it's back.
    fn controls_reachable(&self) -> bool {
        (self.connected || self.reconnecting) && !self.stopping
    }

    /// Your microphone is on here, but the channel you are in doesn't let you talk.
    fn blocks_you(&self) -> bool {
        self.connected && !self.muted && !self.deafened && self.state.silenced
    }

    fn own_id(&self) -> Option<u16> {
        let mut members = self.state.channels.iter().flat_map(|c| &c.members);
        members
            .find(|member| member.is_self)
            .map(|member| member.id)
    }

    /// The channel you are in and your own id there, once the server has said.
    fn own_place(&self) -> Option<(u64, u16)> {
        let channel = self.state.current.as_ref()?;
        let me = channel.members.iter().find(|member| member.is_self)?;
        Some((channel.id, me.id))
    }

    /// Whether your voice is going out here right now.
    fn hearing_you(&self) -> bool {
        self.own_id().is_some_and(|id| self.talking.contains(&id))
    }

    /// Whether someone else is talking here.
    fn others_talking(&self) -> bool {
        let own = self.own_id();
        self.talking.iter().any(|id| Some(*id) != own)
    }
}

/// Names as a sentence lists them: “A”, “A and B”, “A, B and C”.
fn listed(names: &[&str]) -> String {
    match names {
        [] => String::new(),
        [only] => (*only).to_owned(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    }
}

/// A poke being written to one client.
#[derive(Debug, Clone, Default)]
struct PokeDraft {
    id: u16,
    name: String,
    message: String,
}

/// A kick or ban, waiting for its reason and confirmation.
#[derive(Debug, Clone)]
struct ModerationDraft {
    ids: Vec<u16>,
    action: client::Moderation,
    reason: String,
}

/// Group ticks in the open member menu; each one applies to everyone in `ids` at once.
#[derive(Debug, Clone, Default)]
struct GroupEditDraft {
    ids: Vec<u16>,
    /// The server groups touched so far: added when true, removed when false.
    wanted: BTreeMap<u64, bool>,
    channel_group: Option<u64>,
}

/// Whether the people being edited hold a server group.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GroupMark {
    On,
    Off,
    Mixed,
}

impl GroupMark {
    fn of(wanted: Option<bool>, held: GroupMark) -> GroupMark {
        match wanted {
            Some(true) => GroupMark::On,
            Some(false) => GroupMark::Off,
            None => held,
        }
    }
}

/// A poke someone sent you.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Poke {
    from: String,
    /// What their private conversation is filed under (`chat_key`), for Reply.
    key: String,
    message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
    Home,
    Statistics,
    Monster,
}

/// The Add or Edit Server dialog's drafts. `index` is the server being edited; `None` adds one.
#[derive(Debug, Clone, Default)]
struct ServerEditor {
    index: Option<usize>,
    name: String,
    address: String,
    password: String,
    /// Keep the password in the settings file, sealed for this user (Windows only).
    remember: bool,
    /// The id of the identity to connect with; empty for Flexspeak's own.
    identity: String,
    /// What you are called there; empty for your usual nickname.
    nickname: String,
    /// The picture it has, as saved; empty for the usual one.
    icon: String,
    /// One chosen in this dialog, to be saved with it.
    picture: Option<server_icons::Tile>,
    /// The choice this dialog waits for. The answer to any other is too late: it was asked for
    /// in a dialog closed since, or before Remove.
    pick: u64,
    /// The system's file picker is open for it. A second one wouldn't open.
    picking: bool,
    /// The file chosen is still being read, and saving waits for it.
    reading: bool,
    error: Option<String>,
    /// Remove was pressed once; the second press removes the server.
    remove_armed: bool,
    /// Settings opened only to hold this dialog, from Home or the rail, and closes with it.
    alone: bool,
    /// Saving also connects: the dialog is Add and Connect.
    connect: bool,
}

/// The prompt for a server's password, after the server refused the one it was given.
#[derive(Debug, Clone, Default)]
struct ServerPasswordPrompt {
    /// The saved server's index.
    index: usize,
    /// The server's name or address, for the title.
    title: String,
    password: String,
    remember: bool,
    error: Option<String>,
}

/// A category of the Settings window, in sidebar order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SettingsPage {
    Server,
    Appearance,
    Chat,
    Streaming,
    Audio,
    Sounds,
    Shortcuts,
    Whisper,
    Permissions,
    Account,
    General,
    Updates,
    Errors,
}

impl SettingsPage {
    const ALL: [Self; 13] = [
        Self::Server,
        Self::Appearance,
        Self::Chat,
        Self::Streaming,
        Self::Audio,
        Self::Sounds,
        Self::Shortcuts,
        Self::Whisper,
        Self::Permissions,
        Self::Account,
        Self::General,
        Self::Updates,
        Self::Errors,
    ];

    fn title(self) -> &'static str {
        match self {
            Self::Server => "Server",
            Self::Appearance => "Appearance",
            Self::Chat => "Chat",
            Self::Streaming => "Streaming",
            Self::Audio => "Audio",
            Self::Sounds => "Sounds",
            Self::Shortcuts => "Shortcuts",
            Self::Whisper => "Whisper",
            Self::Permissions => "Permissions",
            Self::Account => "Account",
            Self::General => "General",
            Self::Updates => "Updates",
            Self::Errors => "Diagnostics",
        }
    }
}

/// Writes what you did to the log, by the message's name only, with debug logging on. Typing
/// and chat would say what you wrote, and ticks and backend events say nothing about you, so
/// those stay out; `trace_event` logs backend events.
fn trace_message(message: &Message) {
    if !diagnostics::debug_lines() {
        return;
    }
    let quiet = matches!(
        message,
        Message::Backend(..)
            | Message::UsageTick
            | Message::MonsterRevealTick
            | Message::UnboxTick
            | Message::CaffeineAsk(_)
            | Message::CaffeineLevels(_)
            | Message::CaffeineWeight(_)
            | Message::SettingsTargetSeen(_)
            | Message::FoundMeSeen(_)
            | Message::Address(_)
            | Message::Nickname(_)
            | Message::Password(_)
            | Message::ChannelPassword(_)
            | Message::ServerName(_)
            | Message::ServerNickname(_)
            | Message::ServerAddress(_)
            | Message::ServerPassword(_)
            | Message::PromptPassword(_)
            | Message::PokeText(_)
            | Message::ModerationReason(_)
            | Message::LogQuery(_)
            | Message::MonsterSearch(_)
            | Message::MonsterAlbumSearch(_)
            | Message::SettingsSearch(_)
            | Message::SharePreview(..)
            | Message::Chat(_)
            | Message::ChatServerAnswer(..)
            | Message::ChatShareAnswer(..)
            // What the server said to these is logged where it is taken in.
            | Message::RecapAnswer(..)
            | Message::ReportsSent(_)
            // Paths, pictures, upload addresses and links: none of it belongs in the log.
            | Message::ChatFiles(_)
            | Message::ChatImage(_)
            | Message::ChatStagedPicture(..)
            | Message::ChatFolderCount(..)
            | Message::ChatFolderCounted(..)
            | Message::ChatFolderZipping(..)
            | Message::ChatFolderZipped(..)
            | Message::ChatFileRoom(..)
            | Message::ChatFileProgress(..)
            | Message::ChatFileSent(..)
            | Message::ChatFileRoomReturned
            // Links, file names, paths and contents, of files sent to you.
            | Message::ChatPreviewSeen(_)
            | Message::ChatPreviewFetched(..)
            | Message::ChatPreviewOpen(_)
            | Message::ChatPreviewFull(..)
            | Message::ChatPreviewExpand(_)
            | Message::ChatPreviewCopy(_)
            | Message::ChatFileLink(_)
            | Message::ChatDownload(_)
            | Message::ChatDownloadOpened(..)
            | Message::ChatDownloadTo(..)
            | Message::ChatDownloadProgress(..)
            | Message::ChatDownloaded(..)
            | Message::ChatDownloadStop(_)
            | Message::ChatDownloadReveal(_)
            | Message::RoleIcons(..)
            // Every two seconds while the share menu is open; a list that fails is worth a line.
            | Message::RefreshQuickSources
            | Message::QuickSources(Ok(_))
    );
    if quiet {
        return;
    }
    // Only the variant's name and plain values: a name, a number, a switch. Text payloads
    // are cut at the first quote so nothing typed or received is written.
    let text = format!("{message:?}");
    let shown = match text.find('"') {
        Some(quote) => &text[..quote],
        None => &text,
    };
    let shown: String = shown.chars().take(160).collect();
    tracing::debug!(target: "flexspeak::ui", action = shown.as_str(), "ui");
}

/// Writes a server connection's events to the log: what it was told and why it stopped at
/// info, and its measurements with debug logging on. Chat and pokes are noted without text.
fn trace_event(id: hub::SessionId, event: &client::Event) {
    use client::Event;
    let session = id.0;
    match event {
        Event::Status(status) => {
            tracing::info!(target: "flexspeak::connection", session, status = status.as_str(), "status")
        }
        Event::Connected(name) => {
            tracing::info!(target: "flexspeak::connection", session, audio = name.as_str(), "connected")
        }
        Event::Warning { source, detail } => tracing::warn!(
            target: "flexspeak::connection", session, ?source, detail = detail.as_str(), "warning"
        ),
        // One line per attempt, about once a minute at most once the server has been away a
        // while; the library's own line before it has the error.
        Event::Reconnecting { wait, cause } => tracing::info!(
            target: "flexspeak::connection", session, wait_s = wait.as_secs_f32(), ?cause,
            "reconnecting"
        ),
        // Sent whenever something works, whether or not it had failed; what was shown as a
        // problem and is over is logged by the alerts.
        Event::Recovered(source) => {
            tracing::trace!(target: "flexspeak::connection", session, ?source, "recovered")
        }
        Event::Whispers { from, .. } => {
            tracing::debug!(target: "flexspeak::whisper", session, from = from.len(), "whispers to you")
        }
        Event::Limited => {
            tracing::warn!(target: "flexspeak::connection", session, "server is slowing requests")
        }
        Event::ChannelPasswordRequired(channel) => tracing::info!(
            target: "flexspeak::connection", session, channel, "channel password required"
        ),
        Event::Refused(refusal) => {
            tracing::warn!(target: "flexspeak::connection", session, ?refusal, "refused")
        }
        Event::PermissionDenied => {
            tracing::info!(target: "flexspeak::connection", session, "permission denied")
        }
        Event::Icon(icon, bytes) => tracing::debug!(
            target: "flexspeak::connection", session, icon,
            bytes = bytes.as_ref().map(Vec::len), "role icon"
        ),
        Event::Done(source) => {
            tracing::debug!(target: "flexspeak::connection", session, ?source, "done")
        }
        Event::MemberStats { id, stats } => tracing::debug!(
            target: "flexspeak::connection", session, client = id,
            online = stats.online.is_some(), history = stats.connections.is_some(), "member stats"
        ),
        Event::Stopped(reason) => match reason {
            Some((source, detail)) => tracing::warn!(
                target: "flexspeak::connection", session, ?source, detail = detail.as_str(), "stopped"
            ),
            None => tracing::info!(target: "flexspeak::connection", session, "stopped"),
        },
        Event::Controls { confirmed, pending } => tracing::debug!(
            target: "flexspeak::connection", session, ?confirmed, pending, "controls"
        ),
        Event::Transmitting(on) => {
            tracing::debug!(target: "flexspeak::connection", session, on, "transmitting")
        }
        Event::Activity(activity) => tracing::debug!(
            target: "flexspeak::connection", session, ?activity, "activity"
        ),
        Event::Usage {
            network,
            connection,
        } => {
            let one = |value: Option<f64>| value.map(|value| (value * 10.0).round() / 10.0);
            let loss = |value: Option<f32>| one(value.map(f64::from));
            let kbit = |bytes: f64| (bytes * 8.0 / 1000.0).round() as u64;
            tracing::debug!(
                target: "flexspeak::connection",
                session,
                ping_ms = one(connection.ping_ms),
                ping_deviation_ms = one(connection.ping_deviation_ms),
                loss_in = loss(connection.packet_loss_in),
                loss_in_voice = loss(connection.loss_in.voice),
                loss_in_keepalive = loss(connection.loss_in.keepalive),
                loss_in_control = loss(connection.loss_in.control),
                loss_out = loss(connection.packet_loss_out),
                silent_s = connection.server_silent_seconds,
                idle_s = connection.idle_seconds,
                up_kbit = kbit(network.upload_per_second),
                down_kbit = kbit(network.download_per_second),
                up_total = network.uploaded,
                down_total = network.downloaded,
                "usage"
            )
        }
        Event::Poked { from, .. } => {
            tracing::info!(target: "flexspeak::connection", session, from = from.as_str(), "poked")
        }
        Event::Chat(_) => tracing::debug!(target: "flexspeak::connection", session, "chat message"),
        Event::ChatRefused(_, detail) => tracing::info!(
            target: "flexspeak::connection", session, detail = detail.as_str(), "chat message refused"
        ),
        Event::Welcome { lines, .. } => tracing::debug!(
            target: "flexspeak::connection", session, lines = lines.len(), "welcome"
        ),
        Event::Streaming(event) => trace_stream(session, event),
        // Many times a second, or the whole channel tree: they say nothing a reader needs.
        Event::State(_)
        | Event::Talking(_)
        | Event::MusicBots(_)
        | Event::Meter { .. }
        | Event::ClientUsage { .. } => {}
    }
}

fn trace_stream(session: u64, event: &streaming::Event) {
    use streaming::Event;
    match event {
        Event::Lost => tracing::info!(
            target: "flexspeak::stream", session, "the lost connection ends its streams"
        ),
        Event::Publishing(status) => trace_publishing(session, status),
        Event::Notice(notice) => {
            tracing::info!(target: "flexspeak::stream", session, notice = notice.as_str(), "notice")
        }
        Event::State {
            generation,
            slot,
            stream,
            phase,
            detail,
        } => tracing::info!(
            target: "flexspeak::stream",
            session,
            generation,
            slot,
            stream = stream.id.as_str(),
            publisher = stream.publisher,
            relayed = stream.server_relayed,
            ?phase,
            detail = detail.as_str(),
            "watch"
        ),
        Event::Stats { generation, stats } => tracing::debug!(
            target: "flexspeak::stream",
            session,
            generation,
            codec = stats.codec.as_str(),
            decoder = stats.decoder.as_str(),
            ice_path = stats.ice_path.as_str(),
            publisher_version = stats.publisher_version.as_str(),
            fps = stats.fps,
            width = stats.width,
            height = stats.height,
            packets = stats.packets,
            bytes = stats.bytes,
            decoded_frames = stats.decoded_frames,
            shown_frames = stats.shown_frames,
            media = ?stats.media,
            resting = stats.resting,
            audio = stats.audio,
            lost = stats.receive.lost,
            nacks = stats.receive.nacks,
            retransmitted = stats.receive.retransmitted,
            keyframe_requests = stats.receive.keyframe_requests,
            keyframes = stats.receive.keyframes,
            frames_dropped = stats.receive.frames_dropped,
            freezes = stats.receive.freezes,
            freeze_seconds = (stats.receive.freeze_seconds * 10.0).round() / 10.0,
            picture_buffer_ms = stats.receive.buffer_ms.round(),
            jitter_ms = stats.receive.jitter_ms.round(),
            rtt_ms = stats.receive.rtt_ms.round(),
            audio_lost = stats.sound.lost,
            audio_concealed_ms = stats.sound.concealed_ms.round(),
            audio_buffer_ms = stats.sound.buffer_ms.round(),
            audio_holes = stats.sound.holes,
            audio_skips = stats.sound.skips,
            audio_queue_ms = stats.sound.queue_ms.round(),
            audio_behind_ms = stats.sound.behind_ms.map(f64::round),
            picture_hold_ms = stats.sound.hold_ms,
            "stats"
        ),
        Event::Catalog(streams) => tracing::debug!(
            target: "flexspeak::stream",
            session,
            streams = ?streams.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(),
            "catalog"
        ),
        Event::Streamers(streamers) => {
            tracing::debug!(target: "flexspeak::stream", session, ?streamers, "streamers")
        }
    }
}

/// What a share's log line says. Names and the source's title stay out: a window title can
/// hold private text, and viewers are told apart by client id.
#[derive(Debug, Clone, PartialEq)]
struct PublishingSummary {
    active: bool,
    live: bool,
    lost: bool,
    detail: String,
    access: streaming::publishing::Access,
    kind: Option<streaming::publishing::SourceKind>,
    system_audio: bool,
    quality: streaming::publishing::Quality,
    preview: bool,
    requests: Vec<u16>,
    viewers: Vec<(u16, bool)>,
}

impl PublishingSummary {
    fn of(status: &streaming::publishing::Status) -> Self {
        Self {
            active: status.active,
            live: status.live,
            lost: status.lost,
            detail: status.detail.clone(),
            access: status.access,
            kind: status.kind.clone(),
            system_audio: status.system_audio,
            quality: status.quality,
            preview: status.preview,
            requests: status.requests.iter().map(|(id, _)| *id).collect(),
            viewers: status
                .viewers
                .iter()
                .map(|(id, _, on)| (*id, *on))
                .collect(),
        }
    }
}

/// A share's status comes about once a second; it is logged only when it changes.
fn trace_publishing(session: u64, status: &streaming::publishing::Status) {
    static LAST: std::sync::Mutex<Vec<((u64, u64), PublishingSummary)>> =
        std::sync::Mutex::new(Vec::new());
    let summary = PublishingSummary::of(status);
    let key = (session, status.key);
    {
        let mut last = LAST.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let index = last.iter().position(|(k, _)| *k == key);
        if index.is_some_and(|i| last[i].1 == summary) {
            return;
        }
        // One entry per share this run; a share that ended keeps its last line, so a repeat
        // of it stays quiet too.
        match index {
            Some(i) => last[i].1 = summary.clone(),
            None => last.push((key, summary.clone())),
        }
    }
    tracing::info!(
        target: "flexspeak::stream",
        session,
        key = status.key,
        active = summary.active,
        live = summary.live,
        lost = summary.lost,
        detail = summary.detail.as_str(),
        access = ?summary.access,
        kind = ?summary.kind,
        system_audio = summary.system_audio,
        quality = ?summary.quality,
        preview = summary.preview,
        requests = ?summary.requests,
        viewers = ?summary.viewers,
        video_frames = status.video_frames,
        audio_frames = status.audio_frames,
        "publishing"
    );
}

/// Which sound a channel change deserves. Connecting isn't a change, and neither is losing it.
fn channel_sound(session: &mut ServerSession, next: &client::Snapshot) -> Option<sounds::Sound> {
    let kicked = std::mem::take(&mut session.kicked);
    let before = session.state.current.as_ref().map(|channel| channel.id);
    let after = next.current.as_ref().map(|channel| channel.id);
    let (Some(before), Some(after)) = (before, after) else {
        return None;
    };
    if before == after {
        return None;
    }
    let expected = session.expected_channel.take();
    if std::mem::take(&mut session.quiet_channel_change) || kicked {
        return None;
    }
    Some(if expected == Some(after) {
        sounds::Sound::JoinedChannel
    } else {
        sounds::Sound::MovedChannel
    })
}

/// The sound for what someone did. Your own moves already have their channel sounds.
fn activity_sound(activity: &client::Activity) -> Option<sounds::Sound> {
    use client::ActivityKind::{
        Banned, ChannelGroupChanged, Connected, Disconnected, KickedFromChannel, KickedFromServer,
        LostConnection, Moved, MovedAway, RecordingStarted, RecordingStopped, ServerGroupAssigned,
        ServerGroupRevoked, TalkPowerGranted, TalkPowerRevoked, Whispered,
    };
    use sounds::Sound;
    if activity.is_self {
        return match activity.kind {
            KickedFromChannel => Some(Sound::KickedFromChannel),
            KickedFromServer => Some(Sound::Kicked),
            Banned => Some(Sound::Banned),
            TalkPowerGranted => Some(Sound::TalkPowerGranted),
            TalkPowerRevoked => Some(Sound::TalkPowerRevoked),
            ServerGroupAssigned => Some(Sound::ServerGroupAssigned),
            ServerGroupRevoked => Some(Sound::ServerGroupRevoked),
            ChannelGroupChanged => Some(Sound::ChannelGroupChanged),
            _ => None,
        };
    }
    if activity.entered_yours {
        return Some(match activity.kind {
            Connected => Sound::PersonConnected,
            Moved => Sound::PersonMovedIn,
            KickedFromChannel => Sound::PersonKickedIntoChannel,
            RecordingStarted => Sound::PersonRecordingStarted,
            RecordingStopped => Sound::PersonRecordingStopped,
            Whispered => Sound::WhisperReceived,
            _ => Sound::PersonJoinedChannel,
        });
    }
    activity.left_yours.then_some(match activity.kind {
        Disconnected => Sound::PersonDisconnected,
        LostConnection => Sound::PersonLostConnection,
        Moved | MovedAway => Sound::PersonMovedOut,
        KickedFromChannel => Sound::PersonKickedFromChannel,
        KickedFromServer => Sound::PersonKickedFromServer,
        Banned => Sound::PersonBanned,
        _ => Sound::PersonLeftChannel,
    })
}

fn log_activity(log: &mut server_log::Log, activity: &client::Activity) {
    use client::ActivityKind::{
        Banned, ChannelGroupChanged, Connected, Disconnected, KickedFromChannel, KickedFromServer,
        LostConnection, Moved, MovedAway, RecordingStarted, RecordingStopped, ServerGroupAssigned,
        ServerGroupRevoked, Switched, SwitchedAway, TalkPowerGranted, TalkPowerRevoked, Whispered,
    };
    use server_log::Tone;
    let tone = match activity.kind {
        Connected => Tone::Arrived,
        Moved | Switched | RecordingStarted | RecordingStopped | TalkPowerGranted
        | TalkPowerRevoked | Whispered | ServerGroupAssigned | ServerGroupRevoked
        | ChannelGroupChanged => Tone::Moved,
        _ => Tone::Left,
    };
    let action = match (activity.kind, activity.is_self) {
        (Switched, true) => format!("joined {}", activity.channel),
        // They went themselves, or someone put them there.
        (Switched, false) => format!("joined {}", activity.channel),
        (Moved, true) => format!("were moved to {}", activity.channel),
        (Moved, false) => format!("was moved to {}", activity.channel),
        (SwitchedAway, _) => format!("left {}", activity.channel),
        (MovedAway, true) => format!("were moved out of {}", activity.channel),
        (MovedAway, false) => format!("was moved out of {}", activity.channel),
        (Connected, _) => "connected".to_owned(),
        (Disconnected, _) => "disconnected".to_owned(),
        (LostConnection, _) => "lost connection".to_owned(),
        (KickedFromChannel, true) => "were kicked from the channel".to_owned(),
        (KickedFromChannel, false) => "was kicked from the channel".to_owned(),
        (KickedFromServer, true) => "were kicked".to_owned(),
        (KickedFromServer, false) => "was kicked".to_owned(),
        (Banned, true) => "were banned".to_owned(),
        (Banned, false) => "was banned".to_owned(),
        (RecordingStarted, _) => "started recording".to_owned(),
        (RecordingStopped, _) => "stopped recording".to_owned(),
        (TalkPowerGranted, _) => "got talk power".to_owned(),
        (TalkPowerRevoked, _) => "lost talk power".to_owned(),
        (Whispered, _) => "whispered to you".to_owned(),
        (ServerGroupAssigned, _) => format!("were added to {}", activity.channel),
        (ServerGroupRevoked, _) => format!("were removed from {}", activity.channel),
        (ChannelGroupChanged, _) => format!("are now in {}", activity.channel),
    };
    let name = if activity.is_self {
        "You"
    } else {
        activity.name.as_str()
    };
    log.add(tone, name, action);
}

/// Something to watch again.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Again {
    /// This very stream, by ID: somebody may run a screen and a camera, and you watched one.
    Stream(String),
    /// Whatever this person streams, by identity.
    Person(String),
}

/// How long the list of streams takes to fill up once you have arrived somewhere.
const ALREADY_LIVE: std::time::Duration = std::time::Duration::from_secs(3);
/// How long somebody you watched is waited for once you are back.
const REWATCH_WAIT: std::time::Duration = std::time::Duration::from_secs(10);
/// The same after a lost connection. What cut you off may have cut them off as well, and their
/// app takes half a minute to notice and then has to share again.
const REWATCH_WAIT_LOST: std::time::Duration = std::time::Duration::from_secs(60);

/// Who else in your channel went live or stopped, from its list of streams: logged, and
/// returned as the sounds for it.
fn stream_changes(
    session: &mut ServerSession,
    catalog: &[streaming::StreamInfo],
) -> Vec<sounds::Sound> {
    const STARTED: &str = "started sharing";
    let first = !std::mem::replace(&mut session.catalog_seen, true);
    if first
        || session
            .catalog_quiet
            .is_some_and(|until| Instant::now() < until)
    {
        return Vec::new();
    }
    let member = |publisher: u16| {
        let members = session.state.current_members();
        members
            .iter()
            .find(|member| member.id == publisher)
            .cloned()
    };
    let before = &session.streaming.catalog;
    let changes: Vec<_> = catalog
        .iter()
        .filter(|stream| !before.iter().any(|old| old.id == stream.id))
        .map(|stream| (stream.publisher, STARTED))
        .chain(
            before
                .iter()
                .filter(|old| !catalog.iter().any(|stream| stream.id == old.id))
                .map(|old| (old.publisher, "stopped sharing")),
        )
        .filter_map(|(publisher, action)| {
            let person = member(publisher);
            (!person.as_ref().is_some_and(|person| person.is_self)).then(|| {
                (
                    person.map_or_else(|| "Someone".to_owned(), |person| person.name),
                    action,
                )
            })
        })
        .collect();
    changes
        .into_iter()
        .map(|(name, action)| {
            session.log.add(server_log::Tone::Stream, name, action);
            if action == STARTED {
                sounds::Sound::PersonStreamStarted
            } else {
                sounds::Sound::PersonStreamStopped
            }
        })
        .collect()
}

/// The streams among `streams` that can be joined without being asked: not watched yet, not
/// relayed by the server, and within the most watched at once, counted in `watched`.
fn auto_watchable(
    view: &streaming::View,
    streams: &[streaming::StreamInfo],
    watched: &mut usize,
) -> Vec<String> {
    if !streaming::AVAILABLE {
        return Vec::new();
    }
    streams
        .iter()
        .filter(|stream| !stream.server_relayed && view.watching(&stream.id).is_none())
        .filter(|_| {
            let room = *watched < streaming::MAX_WATCHES;
            *watched += usize::from(room);
            room
        })
        .map(|stream| stream.id.clone())
        .collect()
}

/// The streams in a channel's new list to join by yourself: those that just appeared, or all
/// of them in the first list of a channel, from the people picked for it.
fn auto_watch_streams(
    session: &ServerSession,
    catalog: &[streaming::StreamInfo],
    people: &BTreeSet<String>,
) -> Vec<String> {
    if people.is_empty() || !session.connected {
        return Vec::new();
    }
    let before = &session.streaming.catalog;
    let members = session.state.current_members();
    let new: Vec<_> = catalog
        .iter()
        .filter(|stream| !session.catalog_seen || !before.iter().any(|old| old.id == stream.id))
        .filter(|stream| {
            members.iter().any(|member| {
                member.id == stream.publisher && !member.is_self && people.contains(&member.uid)
            })
        })
        .cloned()
        .collect();
    let mut watched = session.streaming.watched();
    auto_watchable(&session.streaming, &new, &mut watched)
}

/// Whether whoever shares as `publisher` is someone in `people`, the ones picked for auto-watch.
fn picked_for_auto_watch(
    channels: &[client::Channel],
    publisher: u16,
    people: &BTreeSet<String>,
) -> bool {
    channels
        .iter()
        .flat_map(|channel| &channel.members)
        .any(|member| member.id == publisher && !member.is_self && people.contains(&member.uid))
}

/// When a watch that broke off by itself is tried again, or a failed one of someone you
/// auto-watch: soon at first, then less often. After the last try it waits for you, as any
/// failed watch does.
const WATCH_RETRIES: [std::time::Duration; 3] = [
    std::time::Duration::from_secs(3),
    std::time::Duration::from_secs(10),
    std::time::Duration::from_secs(30),
];
/// How long a stream must go without failing for its tries to start over.
const WATCH_RETRY_RESET: std::time::Duration = std::time::Duration::from_secs(300);

/// A connection on its way back, or one made at sign-in on its way, as the client last
/// described it. The client tries again by itself, less often the longer the server stays away.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Outage {
    /// Why it isn't back yet.
    cause: client::Cause,
    /// When the next attempt starts; one is under way once this has passed.
    next_try: Instant,
}

/// The tries at a stream since its watch broke off or failed.
#[derive(Debug, Clone, Copy)]
struct WatchRetry {
    tries: usize,
    failed: Instant,
    /// When to try next: none once the tries are used up or the last one went out.
    due: Option<Instant>,
}

/// Notes that the watch of `stream` failed, and returns how long until it is tried again if
/// it still may be. A streamer who has to let you in `by_hand` is asked only once more.
fn retry_watch(
    retries: &mut HashMap<String, WatchRetry>,
    stream: &str,
    by_hand: bool,
    now: Instant,
) -> Option<std::time::Duration> {
    let retry = retries.entry(stream.to_owned()).or_insert(WatchRetry {
        tries: 0,
        failed: now,
        due: None,
    });
    if now.saturating_duration_since(retry.failed) >= WATCH_RETRY_RESET {
        retry.tries = 0;
    }
    retry.failed = now;
    let most = if by_hand { 1 } else { WATCH_RETRIES.len() };
    let delay = WATCH_RETRIES[..most].get(retry.tries).copied();
    retry.tries += usize::from(delay.is_some());
    retry.due = delay.map(|delay| now + delay);
    delay
}

/// The identities to offer for linking to the collection: Flexspeak's own, under the nickname in
/// use, and those brought over from TeamSpeak. One that can't be read is left out.
fn linkable(nickname: &str, kept: &[identities::Kept]) -> Vec<monster::FoundIdentity> {
    let own = client::load_identity()
        .map_err(|error| {
            tracing::warn!("Flexspeak's identity can't be offered for linking: {error:#}");
        })
        .ok()
        .map(|identity| monster::FoundIdentity {
            source: monster::OWN_SOURCE,
            name: nickname.trim().to_owned(),
            uid: identity.key().to_pub().get_uid(),
            linked: false,
        });
    let names = identities::names(kept);
    own.into_iter()
        .chain(
            kept.iter()
                .zip(names)
                .map(|(kept, name)| monster::FoundIdentity {
                    source: monster::TEAMSPEAK_SOURCE,
                    name,
                    uid: kept.uid.clone(),
                    linked: false,
                }),
        )
        .collect()
}

/// Where your cans are kept: beside the settings. A tooling run (`--scene`, …) has no such
/// place. Its collection is made up and lasts as long as its window, so it neither reads yours
/// nor adds to it.
fn collection_home(settings: Option<&Path>) -> Option<&Path> {
    settings.filter(|_| !ui::tooling())
}

/// Lays a server's streams out as saved: where the others go and whether details show.
fn apply_stream_view(streaming: &mut streaming::View, view: settings::StreamView) {
    streaming.strip = if view.beside {
        streaming::Strip::Beside
    } else {
        streaming::Strip::Below
    };
    streaming.show_stats = view.details;
}

/// A share going live or ending, then one sound for each viewer who arrived or left.
fn viewer_sounds(
    shares: &[streaming::publishing::Status],
    event: &streaming::Event,
) -> Vec<sounds::Sound> {
    let streaming::Event::Publishing(after) = event else {
        return Vec::new();
    };
    let idle = streaming::publishing::Status::default();
    let before = shares
        .iter()
        .find(|share| share.key == after.key)
        .unwrap_or(&idle);
    if !before.live || !after.live {
        return match (before.live, after.live) {
            (false, true) => vec![sounds::Sound::StreamStarted],
            (true, false) => vec![sounds::Sound::StreamStopped],
            _ => Vec::new(),
        };
    }
    let has = |status: &streaming::publishing::Status, id: u16| {
        status.viewers.iter().any(|viewer| viewer.0 == id)
    };
    let joined = after.viewers.iter().filter(|v| !has(before, v.0));
    let left = before.viewers.iter().filter(|v| !has(after, v.0));
    joined
        .map(|_| sounds::Sound::ViewerJoined)
        .chain(left.map(|_| sounds::Sound::ViewerLeft))
        .chain(
            asked_to_watch(shares, event)
                .into_iter()
                .map(|_| sounds::Sound::WatchRequested),
        )
        .collect()
}

/// The names of people newly asking to watch one of your private shares.
fn asked_to_watch(
    shares: &[streaming::publishing::Status],
    event: &streaming::Event,
) -> Vec<String> {
    let streaming::Event::Publishing(after) = event else {
        return Vec::new();
    };
    let idle = streaming::publishing::Status::default();
    let before = shares
        .iter()
        .find(|share| share.key == after.key)
        .unwrap_or(&idle);
    after
        .requests
        .iter()
        .filter(|(id, _)| !before.requests.iter().any(|(old, _)| old == id))
        .map(|(_, name)| name.clone())
        .collect()
}

/// A system notification, and what a click on it leads to.
struct Toast {
    title: String,
    body: String,
    about: notify::About,
}

/// Private messages and lines that name you, in one conversation, that came while another
/// window was in front.
struct Missed {
    session: hub::SessionId,
    scope: chat::Scope,
    count: u32,
    /// A notification said so: one for each conversation until you come back.
    told: bool,
}

/// A shortcut being recorded, and why the last key press wasn't accepted.
pub struct KeyCapture {
    binding: shortcuts::Binding,
    error: Option<String>,
}

#[derive(Debug, Clone)]
enum Message {
    SetupNext,
    SetupBack,
    RequestPermission(permissions::Kind),
    PermissionDone(permissions::Kind, Result<String, String>),
    OpenPermissionSettings(permissions::Kind),
    /// Closes one row of the notice strip.
    DismissAlert(u64),
    Shortcut(shortcuts::Action),
    /// Fills in setup from the TeamSpeak 6 install it found.
    ImportTs6,
    /// Leaves a server found in TeamSpeak 6 out of the saved list.
    DropTs6Server(String),
    /// Starts listening for the next key press as this shortcut.
    RecordShortcut(shortcuts::Binding),
    /// `Keybinds::extra_modifiers`.
    ExtraModifiers(bool),
    Whisper(whisper_app::Msg),
    CancelRecording,
    Recorded(shortcuts::Recorded),
    ReloadSettings,
    /// How the last settings fared on disk; heard only when that is news.
    SettingsWritten(settings_writer::Report),
    CopySettingsPath,
    /// Copies the error log as text, for a bug report.
    CopyErrorLog,
    ClearErrorLog,
    PlaybackVolume(u8),
    AudioProcessing(audio_processing::Settings),
    Transmission(transmission::Settings),
    Address(String),
    Nickname(String),
    /// Enter in the nickname field, or the field losing the keyboard: keeps what was typed.
    CommitNickname,
    Password(String),
    ChannelPassword(String),
    SubmitChannelPassword,
    CancelChannelPassword,
    Input(audio::DeviceChoice),
    Output(audio::DeviceChoice),
    Refresh,
    /// Connects to the saved server at this index, alongside any others.
    Connect(usize),
    /// Shows this server: its channels, streams and voice panel, and sends your microphone there.
    SwitchServer(hub::SessionId),
    /// Ends one server's connection, or cancels it while it's still connecting.
    StopServer(hub::SessionId),
    AddServer,
    EditServer(usize),
    ServerAutoConnect(usize, bool),
    /// Connects to the servers set to connect at launch.
    AutoConnect,
    /// Sets the channel the server on screen joins on connecting, or clears it.
    DefaultChannel(Option<u64>),
    ServerName(String),
    /// Your nickname on the server in Add/Edit Server; empty for the usual one.
    ServerNickname(String),
    ServerAddress(String),
    ServerPassword(String),
    /// Add/Edit Server's Remember Password.
    ServerRemember(bool),
    /// The identity to connect with, by its id, in Add/Edit Server or setup's Server step;
    /// empty for Flexspeak's own.
    ServerIdentity(String),
    /// Choose a picture for the server in Add/Edit Server; the file, if one was; the tile made of it,
    /// or why it can't be; and back to the usual one.
    PickServerIcon,
    ServerIconFile(u64, Option<PathBuf>),
    ServerIconRead(u64, Result<server_icons::Tile, String>),
    /// Pictures of a server's roles that are here now, and those still to be fetched from it.
    RoleIcons(hub::SessionId, Vec<(u32, rune::Pixels)>, Vec<u32>),
    ClearServerIcon,
    /// Bring over the identities TeamSpeak has on this computer.
    ImportIdentities,
    /// Choose files TeamSpeak exported identities to, and bring over what they hold.
    PickIdentityFiles,
    IdentityFiles(Vec<PathBuf>),
    /// What an import did or why it failed, and the identities here now.
    IdentitiesImported(Result<identities::Imported, String>, Vec<identities::Kept>),
    /// The first press asks, the second removes it.
    RemoveIdentity(String),
    /// The server password prompt's field, its Remember Password, Connect and Cancel.
    PromptPassword(String),
    PromptRemember(bool),
    SubmitPromptPassword,
    CancelPromptPassword,
    SubmitServer,
    CancelServer,
    RemoveServer,
    TestAudio,
    Stop,
    /// Connect again now, from the unstable connection banner.
    Reconnect,
    /// The mute and deafen buttons in the window, their keys and the tray's items: the server on
    /// screen, and no other.
    Mute,
    Deafen,
    Join(u64),
    ToggleChannel(u64),
    /// Opens or closes the section under this spacer of a large server's tree.
    ToggleSection(u64),
    /// Opens or closes every section of the server on screen.
    ShowEmptyChannels(bool),
    ToggleSubscribeAll,
    Appearance(settings::Appearance),
    OpenSettingsFolder,
    /// Opens the volume dialog for a person in the channel tree.
    OpenUserVolume(u16),
    UserVolume(u16),
    /// Whether "Even out voices" applies to the person the volume dialog is open for.
    UserEvenOut(bool),
    EvenOutVoices(bool),
    EvenOutStreams(bool),
    LowerStreams(bool),
    CloseUserVolume,
    /// Silences or restores a person for you alone.
    ToggleUserMute(u16),
    /// Starts or stops joining a person's streams as soon as they go live in your channel.
    ToggleAutoWatch(u16),
    /// Friends and blocked people (`contacts_app`).
    Contacts(contacts_app::Msg),
    SoundCues(bool),
    HideSystemClients(bool),
    /// Settings > Streaming > Hide streams you haven't joined, or the stage's eye button.
    HideUnjoinedStreams(bool),
    SoundVolume(u8),
    SoundPack(sounds::Pack),
    SoundGroup(sounds::Group, bool),
    SoundOn(sounds::Sound, bool),
    LogSearch(bool),
    LogQuery(String),
    LogPerson(Option<String>),
    LogPeople,
    LogClear,
    /// Opens the log at the sidebar's foot, or folds it to its line.
    LogOpen(bool),
    /// A resize of the log ended: keep how it was left.
    SaveLog,
    /// Opens the chat over the stage's corner, or folds it away.
    ChatOpen(bool),
    /// A resize of the chat ended: keep its height.
    SaveChatHeight,
    SharePreview(
        streaming::publishing::ShareSource,
        Option<streaming::publishing::Still>,
    ),
    PreviewSound(sounds::Sound),
    ToggleClient(u16),
    /// A server's connection reporting; once it has ended, these are dropped.
    Backend(hub::SessionId, client::Event),
    /// A background task failed before it could report anywhere else.
    Alert(Source, String),
    /// The window's close button, or the system asking the window to close.
    Close,
    /// Leaves every server and quits.
    Quit,
    /// The close dialog's answer; `None` stays as you were.
    CloseChoice(Option<settings::CloseButton>),
    CloseRemember(bool),
    /// Settings: what the close button does while connected.
    SetCloseButton(settings::CloseButton),
    /// Settings: say who wrote to you while the window is out of sight.
    TellOfMessages(bool),
    /// Settings: how the microphone starts on a server you connect to.
    MicStart(settings::MicStart),
    /// Settings: say so when you talk while muted. The notice's own Don't Show Again too.
    MutedNotice(bool),
    /// Settings: say so when a server connects with the microphone on. The notice's own Don't
    /// Show Again too.
    MicOnNotice(bool),
    /// Settings: what you share as an update restarts the app goes live again afterwards.
    ShareAfterUpdate(bool),
    /// Closes the notice that your microphone is on, or that it is muted.
    MicNoticeClose,
    /// Settings: start with Windows, and whether in the tray.
    SetAutostart(autostart::Autostart),
    /// The tray's Disconnect: leaves the server on screen without asking.
    TrayDisconnect,
    /// Mutes or unmutes you on one server, on screen or not.
    MuteOn(hub::SessionId),
    DeafenOn(hub::SessionId),
    /// Unmutes you on this server and mutes you on the others.
    TalkOnlyOn(hub::SessionId),
    /// Shows this server and where you are in its channels.
    FindMe(hub::SessionId),
    /// The mark on your row has been there long enough, unless you looked again since.
    FoundMeSeen(u64),
    /// Ends every stream of yours on this server.
    StopSharingOn(hub::SessionId),
    /// Mutes you where the notice says that people hear you.
    MicNoticeMute,
    /// The answer to Disconnect while sharing live: `true` disconnects.
    ConfirmDisconnect(bool),
    /// The window gained or lost the system's focus.
    WindowFocus(bool),
    /// A notification was clicked; its link says which.
    OpenNotice(String),
    UsageTick,
    ShowTab(Tab),
    OpenSettings(SettingsPage),
    /// Asks before adding a can of this flavour; `None` closes the question.
    MonsterConfirm(Option<usize>),
    /// Records a can of this flavour, by its place in `FLAVOURS`, drunk just now.
    MonsterAdd(usize),
    MonsterSearch(String),
    /// Looks through the flavours on the Flavours tab.
    MonsterAlbumSearch(String),
    /// Another way of looking at what the page shows.
    MonsterLook(ui::monster::Look),
    /// The card being opened moves on to its next beat.
    MonsterRevealTick,
    /// Moves lit rows on through their pulse and puts out the ones that are over.
    UnboxTick,
    /// Cuts an opening short: straight to the card turning over, or its end once it has.
    MonsterRevealSkip,
    /// Shows a card's opening once more, by its can's identity.
    MonsterReplay(String),
    MonsterSelect(String),
    MonsterMore,
    MonsterShow(monster::Section),
    /// A sign-in step's button, or Sign Out.
    Monster(monster::Action),
    /// The collection server answered.
    MonsterAnswer(monster::Answer),
    MonsterRanking(monster::Ranking),
    MonsterHidden(bool),
    /// Once at launch: read your cans, so your caffeine is known before the page opens.
    MonsterWarm,
    /// The gear on the caffeine chart: unfold or fold its switches.
    CaffeineOptionsOpen(bool),
    /// A switch or the level under the caffeine chart.
    CaffeineOptions(settings::Caffeine),
    /// Your weight in kg for the estimate, from the row under the chart; `None` puts it away.
    CaffeineWeight(Option<u32>),
    /// Your level has fallen under the notice's.
    CaffeineLow,
    /// The low-caffeine notice was closed; `true` goes on to the Monster page to add a can.
    CaffeineLowClose(bool),
    /// Time to ask the collection server about the people in view.
    CaffeineAsk(backend_api::api::CaffeineQuery),
    CaffeineLevels(Result<backend_api::api::CaffeineLevels, backend_api::Problem>),
    /// A sign-in field was typed in; the field itself holds the text.
    MonsterSignInTyped,
    /// Which copy to keep when this computer's settings and the account's first differ.
    SettingsSyncChoice(settings_sync::Choice),
    /// The collection server answered settings sync.
    SettingsSyncAnswer(settings_sync::Answer),
    /// OK on the card about usage data and problem reports.
    DataNoticeOk,
    /// Show the list of what is counted and sent.
    WhatIsSent,
    /// Settings > Account: count for the recap, or stop.
    RecapCount(bool),
    /// Ask before deleting the usage data, or put that question away.
    RecapDeleteAsk(bool),
    RecapDelete,
    RecapAnswer(u64, recap::Answer),
    /// Settings > Diagnostics: report crashes and problems.
    ProblemReports(bool),
    ReportsSent(reports::Outcome),
    /// Ask before deleting the account, or put that question away.
    AccountDeleteAsk(bool),
    /// The backend said which TeamSpeak server it keeps channel history for, answering the
    /// question asked in this `chat_share::Server` generation.
    ChatServerAnswer(
        u64,
        Result<Option<backend_api::api::ChatServer>, backend_api::Problem>,
    ),
    /// The backend answered a server's shared channel history, a request sent in this
    /// `chat_share::Share` generation.
    ChatShareAnswer(hub::SessionId, u64, chat_share::Answer),
    /// Files dropped on the chat, pasted or picked: they wait in the message box until the
    /// message is sent.
    ChatFiles(Vec<PathBuf>),
    /// A picture pasted into the message box, as PNG; it waits there as files do.
    ChatImage(Arc<[u8]>),
    /// The paperclip: pick files to add to the message.
    ChatPickFiles,
    /// A waiting picture's thumbnail was decoded, or couldn't be.
    ChatStagedPicture(hub::SessionId, u64, Option<chat_preview::Picture>),
    /// What a waiting folder holds, as far as it is counted.
    ChatFolderCount(hub::SessionId, u64, folder_zip::Count),
    /// A waiting folder is counted, or couldn't be.
    ChatFolderCounted(
        hub::SessionId,
        u64,
        Result<folder_zip::Count, folder_zip::Failure>,
    ),
    /// How many of a sent folder's bytes are zipped.
    ChatFolderZipping(hub::SessionId, u64, u64),
    /// A sent folder's zip is done, or couldn't be made.
    ChatFolderZipped(
        hub::SessionId,
        u64,
        Result<folder_zip::Zipped, folder_zip::Failure>,
    ),
    /// Takes a file out of the message box before it is sent.
    ChatUnstage(u64),
    /// Takes every file out of the message box.
    ChatUnstageAll,
    /// The backend answered a server's ask for room on Zirkumflex Files for one of its files.
    ChatFileRoom(
        hub::SessionId,
        u64,
        Result<backend_api::api::ChatFile, backend_api::Problem>,
    ),
    /// How far a file's upload got: the bytes in so far, and bytes a second.
    ChatFileProgress(hub::SessionId, u64, u64, Option<f64>),
    /// A file's upload ended.
    ChatFileSent(hub::SessionId, u64, Result<(), chat_files::Failure>),
    /// Takes a file off the active server's list, stopping its upload.
    ChatFileCancel(u64),
    /// A file's room on Files was given back, or couldn't be: Files lets it go in a day.
    ChatFileRoomReturned,
    /// Sends a file that failed again, from where it stopped.
    ChatFileRetry(u64),
    /// Copies the link of a file whose line couldn't be posted.
    ChatFileCopy(u64),
    /// A file's line in chat came on screen: its preview loads, unless it has.
    ChatPreviewSeen(chat_preview::Shared),
    /// A file's preview loaded, or didn't.
    ChatPreviewFetched(String, Result<chat_preview::Fetched, chat_preview::Failure>),
    /// Shows a picture sent in chat full size over the window.
    ChatPreviewOpen(String),
    /// The full-size picture loaded, or didn't.
    ChatPreviewFull(String, Result<chat_preview::Picture, chat_preview::Failure>),
    ChatPreviewClose,
    /// Shows a text file's preview whole, or folds it again.
    ChatPreviewExpand(String),
    /// Copies the text a file's preview holds.
    ChatPreviewCopy(String),
    /// Opens a file's page on Zirkumflex Files in the browser.
    ChatFileLink(String),
    /// Download pressed on a file sent in chat: its link opens, for its name.
    ChatDownload(chat_preview::Shared),
    /// The link opened for a download, or didn't.
    ChatDownloadOpened(String, Result<chat_preview::Grant, chat_preview::Failure>),
    /// The save dialog answered: where to save the file, or nothing.
    ChatDownloadTo(String, Option<PathBuf>),
    /// How far a download got: bytes in so far, of the whole.
    ChatDownloadProgress(String, u64, u64),
    /// A download ended.
    ChatDownloaded(String, Result<(), chat_preview::Failure>),
    /// Stops a download, or takes a finished one off the list.
    ChatDownloadStop(String),
    /// Shows a saved file in its folder.
    ChatDownloadReveal(String),
    CloseSettings,
    SettingsSearch(String),
    /// The mark on the row a search result opened has been up long enough.
    SettingsTargetSeen(u64),
    RefreshStreams,
    WatchStream(String),
    /// Stops one stream by ID, or all of them.
    StopWatching(Option<String>),
    /// Puts one stream on the stage; one already there trades places with it.
    FocusStream(String),
    /// The grid for `None`, or a stream on the stage with the others in this strip.
    StreamLayout(Option<streaming::Strip>),
    /// Tuck the streams around the stage away, or bring them back.
    HideOtherStreams(bool),
    /// Brings back the streams around the one that has the stage to itself.
    ShowOthers,
    /// Puts one of the small streams away.
    HideStream(String),
    /// Brings back a stream that was put away, or all of them.
    ShowStream(Option<String>),
    /// One stream fills the screen on its own.
    StreamAlone(String),
    /// Every stream fills the screen as the stage lays them out now.
    StreamsFullscreen,
    /// Full screen ends, and the stage goes back to how it was before.
    LeaveFullscreen,
    /// Trades two watched streams' places.
    SwapStreams(String, String),
    /// One watched stream's volume, by stream ID, in percent, up to `streaming::MAX_VOLUME`.
    StreamVolume(String, u16),
    /// Mutes one watched stream, by stream ID, or brings back the volume it had.
    ToggleStreamMute(String),
    /// Evens out one watched stream's sound, by stream ID, or stops, whatever the setting.
    ToggleStreamEvenOut(String),
    ToggleStreamStats,
    /// Opens a ⋯ menu on the stage, or closes the one that is open.
    StreamMore(Option<ui::StreamMenu>),
    /// Opens a menu of the live bar in the sidebar, or closes the one that is open.
    ShareMenu(Option<ui::ShareMenu>),
    /// The share dialog for one running share, or with `None` for starting another.
    OpenShare(Option<u64>),
    CloseShare,
    ShareQuality(streaming::publishing::Quality),
    ShareResolution(streaming::publishing::Resolution),
    ShareFrameRate(u32),
    ShareVideoBitrate(u32),
    ShareAudioBitrate(u32),
    ShareAccess(streaming::publishing::Access),
    /// What gives way when a share's connection or computer can't keep up.
    ShareStruggle(streaming::publishing::Struggle),
    /// The share dialog's Advanced tab, or its simple one.
    ShareAdvanced(bool),
    ShareGroup(streaming::publishing::SourceGroup),
    RefreshShareSources,
    ShareSources(Result<Vec<streaming::publishing::ShareSource>, String>),
    ShareSource(streaming::publishing::ShareSource),
    ShareAudio(bool),
    /// Whether the next share takes this computer's sound along, beside the button that starts it.
    ShareSound(bool),
    StreamingHardwareAv1(bool),
    StreamingFastCapture(bool),
    ShareAudioOutput(audio::DeviceChoice),
    StartSharing,
    /// Goes live with this source straight away, publicly.
    QuickShare(streaming::publishing::ShareSource),
    RefreshQuickSources,
    QuickSources(Result<Vec<streaming::publishing::ShareSource>, String>),
    /// What can be shared now, for the shares to take up again on this server.
    ShareAgain(hub::SessionId, Result<Shareable, String>),
    /// Stops one share, or with `None` every one.
    StopSharing(Option<u64>),
    DecideViewer(u64, u16, bool),
    /// Turns one running share's system audio on or off.
    ShareSystemAudio(u64, bool),
    /// Shows or hides your own picture of one share, or of every one.
    PreviewShare(Option<u64>, bool),
    RecordTrace,
    StopTrace,
    TraceSaved(Result<PathBuf, String>),
    CopyTracePath,
    /// Settings > Error Log: debug detail in the log file.
    DebugLogging(bool),
    /// Settings > Appearance > Interface Size, in percent.
    InterfaceSize(u16),
    OpenLogFolder,
    /// Zips the logs, settings without secrets and the app's state for a bug report.
    SaveDiagnostics,
    DiagnosticsSaved(Result<PathBuf, String>),
    Updater(updater::Event),
    /// Returns to where the app was before an update's restart.
    Resume,
    /// A plain click on a member selects it alone; with ⌘/Ctrl it joins or leaves the selection.
    SelectMember(u16, bool),
    ClearSelection,
    /// Moves clients into a channel; your own client joins it instead.
    MoveMembers(Vec<u16>, u64),
    OpenPoke(u16),
    /// Switches the member menu to someone's Stats page and asks the server for them.
    MemberStats(u16),
    PokeText(String),
    SubmitPoke,
    CancelPoke,
    DismissPoke,
    /// Closes the poke on top and opens the private chat with whoever sent it.
    ReplyPoke,
    /// Asks to kick or ban these clients; nothing happens until it's confirmed.
    OpenModeration(Vec<u16>, client::Moderation),
    ModerationReason(String),
    ModerationBan(Option<u64>),
    SubmitModeration,
    CancelModeration,
    OpenGroups(Vec<u16>),
    ToggleServerGroup(u64),
    PickChannelGroup(u64),
    Install,
    Installed(Result<(), String>),
    /// Closes the install dialog; `true` also stops it asking at launch.
    DeclineInstall(bool),
    RedoSetup,
    CancelSetup,
    /// Text chat: writing, sending, and what the chat shows.
    Chat(chat::Action),
}

/// "a", "a and b", "a, b and c".
fn spoken_list(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// What the microphone meter shows for a reading from 0 to 1: one of 32 steps, as smaller moves
/// can't be told apart on its bar, and nothing below -60 dB. So a quiet room draws nothing.
fn meter_step(reading: f32) -> f32 {
    const STEPS: f32 = 32.0;
    const FLOOR: f32 = 0.031_6;
    if reading < FLOOR {
        0.0
    } else {
        (reading * STEPS).round() / STEPS
    }
}

impl App {
    fn new(handle: Option<rune::AppHandle<App>>) -> Self {
        let (devices, error) = match audio::devices() {
            Ok(devices) => (devices, None),
            Err(error) => (
                audio::Devices::default(),
                Some(format!("Audio device detection failed: {error:#}")),
            ),
        };
        let mut app = Self::with_devices(devices, error);
        app.handle = handle;
        app.window_hidden = ui::STARTED_HIDDEN.load(Ordering::Relaxed);
        app.window_focused = !app.window_hidden;
        app.autostart = autostart::current();
        app.system_dark = system_appearance::is_dark().unwrap_or(true);
        app.monster.set_server(monster::built_in_server());
        let writer = settings_writer::shared();
        ui::forward_settings_reports(app.handle.clone(), writer.reports());
        app.settings_writer = Some(writer);
        match settings::path() {
            Ok(path) => app.load_settings(path),
            Err(error) => app.alerts.raise(Source::SettingsLoad, format!("{error:#}")),
        }
        app.omarchy = omarchy::poll(&app.theme_library);
        let (mut shortcuts, events) =
            shortcuts::Shortcuts::new(app.ptt.clone(), app.whisper_shared.clone());
        let _ = shortcuts.set_ptt_used(app.transmission.mode == transmission::Mode::PushToTalk);
        if app.onboarding.is_none() {
            app.shortcut_error = shortcuts
                .configure(&app.keybinds, &app.whisper)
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
            let keys = app.keybinds.clone();
            app.report_taken_shortcuts(&keys);
        }
        ui::forward_shortcuts(app.handle.clone(), events);
        app.sync_fields();
        app
    }

    fn with_devices(devices: audio::Devices, error: Option<String>) -> Self {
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
            permissions: permissions::Permissions::default(),
            saved: None,
            shortcuts: None,
            taken_shortcuts: Vec::new(),
            keybinds: shortcuts::Keybinds::default(),
            keybind_draft: shortcuts::Keybinds::default(),
            whisper: whisper::Settings::default(),
            whisper_shared: Arc::default(),
            whisper_editor: None,
            whisper_import: None,
            whispering: None,
            last_whisper: None,
            key_capture: None,
            ts6_path: None,
            ts6: None,
            shortcut_error: None,
            settings_path: None,
            settings_writer: None,
            settings_unwritten: false,
            alerts,
            settings_message: None,
            hub: Arc::new(hub::AudioHub::default()),
            playback_volume: Arc::new(audio::PlaybackVolume::default()),
            audio_processing: audio_processing::Settings::default(),
            transmission: transmission::Settings::default(),
            ptt: Arc::new(AtomicBool::new(false)),
            channel_health_visible: Arc::new(AtomicBool::new(true)),
            subscribe_all: Arc::new(AtomicBool::new(true)),
            hide_system_clients: Arc::new(AtomicBool::new(true)),
            log_pane: settings::LogPane::default(),
            chat_height: None,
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
            sound_cues: true,
            sounds: sounds::Settings::default(),
            share_defaults: Default::default(),
            stream_options: settings::Streaming::default(),
            stream_view: settings::StreamView::default(),
            chat_options: settings::Chat::default(),
            chat_store: None,
            chat_store_failed: false,
            sound_bank: if cfg!(test) {
                sounds::Bank::default()
            } else {
                sounds::Bank::installed()
            },
            sounds_unsaved: false,
            audio_unsaved: false,
            nickname_error: None,
            #[cfg(test)]
            played_sounds: Vec::new(),
            #[cfg(test)]
            shown_toasts: Vec::new(),
            #[cfg(test)]
            toast_links: Vec::new(),
            last_toast: None,
            notice_links: notify::Links::default(),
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
            input: devices.input.clone(),
            output: devices.output.clone(),
            devices,
            window_state: streaming::window_state,
            monitor: streaming::monitor,
            screen_allowed,
            list_devices: if cfg!(test) {
                || Ok(audio::Devices::default())
            } else {
                audio::devices
            },
            address: "ts.zirkumflex.io".into(),
            nickname: "Flexspeak".into(),
            password: String::new(),
            servers: Vec::new(),
            identities: identities::Identities::default(),
            server_icons: server_icons::Icons::default(),
            icon_picks: 0,
            setup_identity: None,
            setup_usual: None,
            server_passwords: HashMap::new(),
            server_password_prompt: None,
            server_editor: None,
            loopback: false,
            closing: false,
            level: 0.0,
            install_offer: None,
            install_prompt: false,
            never_install: false,
            installing: false,
            close_prompt: false,
            close_remember: false,
            disconnect_prompt: None,
            switches: 0,
            dropped_at: None,
            settling: false,
            window_focused: true,
            window_hidden: false,
            window_place: None,
            autostart: autostart::Autostart::default(),
            redoing_setup: false,
            process_monitor,
            process_usage,
            cpu_history,
            ram_history,
            tab: Tab::Home,
            monster: monster::Tracker::default(),
            caffeine: settings::Caffeine::default(),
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
            settings_recent: SettingsPage::Server,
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

    /// What the notification-area icon shows, or `None` for no icon: switched off, or quitting.
    fn tray_status(&self) -> Option<tray::Status> {
        if self.closing || self.appearance.hide_tray_icon || !tray::SUPPORTED {
            return None;
        }
        let servers: Vec<_> = self
            .rail_sessions()
            .filter(|session| session.connected && !session.stopping)
            .collect();
        let deafened = servers.iter().all(|session| session.deafened);
        // Of the servers whose microphone is on: a server that hears you is never hidden
        // behind another one that doesn't.
        let open: Vec<_> = servers
            .iter()
            .filter(|session| !session.muted && !session.deafened)
            .copied()
            .collect();
        let state = if servers.is_empty() {
            tray::State::Offline
        } else if open.iter().any(|session| session.hearing_you()) {
            tray::State::Talking
        } else if !open.is_empty() {
            tray::State::Open
        } else if deafened {
            tray::State::Deafened
        } else {
            tray::State::Muted
        };
        let about = if open.is_empty() { &servers } else { &open };
        let names: Vec<_> = about.iter().map(|session| session.title()).collect();
        let shown = self.server();
        Some(tray::Status {
            state,
            server: listed(&names),
            // Which one the menu is about, where that isn't plain.
            shown: (self.rail_sessions().count() > 1).then(|| shown.title().to_owned()),
            switchable: self.voice_server().is_some(),
            muted: shown.muted,
            deafened: shown.deafened,
            unread: self.missed.iter().map(|missed| missed.count).sum(),
        })
    }

    /// The server the window is showing, or a blank one on the saved-server page and in setup.
    fn server(&self) -> &ServerSession {
        self.active
            .and_then(|id| self.session(id))
            .unwrap_or(&self.home)
    }

    fn server_mut(&mut self) -> &mut ServerSession {
        let active = self.active;
        match self.sessions.iter_mut().find(|s| Some(s.id) == active) {
            Some(session) => session,
            None => &mut self.home,
        }
    }

    fn session(&self, id: hub::SessionId) -> Option<&ServerSession> {
        self.sessions.iter().find(|session| session.id == id)
    }

    fn session_mut(&mut self, id: hub::SessionId) -> Option<&mut ServerSession> {
        self.sessions.iter_mut().find(|session| session.id == id)
    }

    /// No server connected or connecting, and no microphone test running.
    fn idle(&self) -> bool {
        self.sessions.is_empty()
    }

    /// What the window's close button does while connected.
    fn close_button(&self) -> settings::CloseButton {
        self.saved
            .as_ref()
            .map(|saved| saved.close_button)
            .unwrap_or_default()
    }

    /// Whether the notification-area icon is there to bring a hidden window back.
    fn tray_available(&self) -> bool {
        tray::SUPPORTED && !self.appearance.hide_tray_icon
    }

    /// Hides the window and stays connected. Without a tray icon to come back from, the window
    /// is minimized instead.
    fn hide_window(&mut self) {
        self.window_focused = false;
        // Hidden, the window can't be measured; its place is kept for saving at quit.
        if let Some(place) = window_place::current() {
            self.window_place = Some(place);
        }
        let Some(handle) = &self.handle else {
            self.window_hidden = self.tray_available();
            return;
        };
        if self.tray_available() {
            self.window_hidden = true;
            handle.hide();
        } else {
            #[cfg(windows)]
            window_icon::minimize();
            #[cfg(not(windows))]
            handle.minimize();
        }
    }

    /// Remembers where the window is, for the next launch to open there.
    fn save_window_place(&mut self) {
        let Some(place) = window_place::current().or(self.window_place) else {
            return;
        };
        if self
            .saved
            .as_ref()
            .is_some_and(|saved| saved.window != Some(place))
        {
            self.save_preference(
                |saved| saved.window = Some(place),
                "The window's size and place were not saved",
            );
        }
    }

    /// What the memory line says the app is doing: watches and shares on every server, by kind
    /// and format only.
    fn memory_activity(&self) -> memory_log::Activity {
        let mut activity = memory_log::Activity {
            unseen: self.ui.unseen,
            ..Default::default()
        };
        for session in &self.sessions {
            let streaming = &session.streaming;
            activity.watches.extend(
                streaming
                    .watching
                    .iter()
                    .filter(|watch| watch.own.is_none())
                    .map(|watch| {
                        let stats = &watch.stats;
                        format!(
                            "{:?} {} {} {}x{} {:.0} fps",
                            watch.phase,
                            stats.codec.trim_start_matches("video/"),
                            stats.decoder,
                            stats.width,
                            stats.height,
                            stats.fps
                        )
                    }),
            );
            activity
                .shares
                .extend(streaming.sharing.shares.iter().map(|share| {
                    let kind = match share.kind {
                        Some(streaming::publishing::SourceKind::Screen(_)) => "screen",
                        Some(streaming::publishing::SourceKind::Window(_)) => "window",
                        Some(streaming::publishing::SourceKind::Camera(_)) => "camera",
                        None => "starting",
                    };
                    format!("{kind} · {}", share.detail)
                }));
        }
        activity
    }

    /// Whether the window is on a server you're connected to.
    fn live(&self) -> bool {
        self.server().connected && !self.loopback && !self.server().stopping
    }

    /// The servers on the rail, in the order of the saved list so each keeps its place, then
    /// the rest, oldest first. One being disconnected leaves the rail at once, unless it's the
    /// last one and the page is still showing it.
    fn rail_sessions(&self) -> impl Iterator<Item = &ServerSession> {
        let showing = self.active;
        let mut sessions: Vec<_> = self
            .sessions
            .iter()
            .filter(|session| !session.stopping || Some(session.id) == showing)
            .collect();
        sessions.sort_by_key(|session| {
            let address = session.address.trim();
            self.servers
                .iter()
                .position(|server| server.address.trim() == address)
                .unwrap_or(usize::MAX)
        });
        sessions.into_iter()
    }

    /// Makes a server the one shown, whose streams you see and hear. Your voice goes on to
    /// every server you are unmuted on.
    fn activate(&mut self, id: Option<hub::SessionId>) {
        if self.active == id {
            return;
        }
        let before = self.ui.fullscreen.take();
        let others_hidden = {
            let old = self.server_mut();
            // Full screen hides the others only for as long as it lasts.
            if let Some(before) = before {
                old.streaming.arrange(before);
            }
            // The session stops these streams itself; this clears them from the screen now. They
            // are back, laid out as they are, once you are.
            old.leave_streams();
            old.streaming.share_open = false;
            // What the dialog is waiting for comes to the server on screen, so this one would
            // wait for ever. It looks again when it is opened there.
            old.streaming.sharing.loading = false;
            old.streaming.sharing.previews.clear();
            old.streaming.others_hidden
        };
        let view = self.stream_view;
        self.settling = false;
        self.active = id;
        self.switches += 1;
        let switches = self.switches;
        self.hub.set_active(id);
        self.level = 0.0;
        self.ui.open = None;
        self.ui.member_menu = None;
        self.ui.member_stats = false;
        self.ui.channel_menu = None;
        self.ui.move_menu = false;
        self.ui.whisper_menu = false;
        self.ui.manage_menu = false;
        self.ui.groups_menu = None;
        self.ui.drag = None;
        self.ui.tile_drag = None;
        self.ui.servers_menu = None;
        self.ui.share_menu = None;
        self.ui.found_me = false;
        let new = self.server_mut();
        apply_stream_view(&mut new.streaming, view);
        new.streaming.others_hidden = others_hidden;
        new.unseen_pokes = 0;
        new.unseen_mentions = 0;
        new.shown = switches;
        // Off screen the list of its streams isn't kept up, so what is new in it isn't news.
        new.catalog_quiet = Some(Instant::now() + ALREADY_LIVE);
        new.activate_on_connect = false;
        self.ui.chat_toast = None;
        self.ui.close_chat_lists();
        self.chat_seen();
        self.sync_page_visibility();
    }

    /// Picks another server to show after this one goes, or none: the one you looked at last,
    /// and one that is up before one that isn't.
    fn next_active(&self, leaving: hub::SessionId) -> Option<hub::SessionId> {
        self.rail_sessions()
            .filter(|session| session.id != leaving && !session.stopping)
            .min_by_key(|session| (!session.connected, std::cmp::Reverse(session.shown)))
            .map(|session| session.id)
    }

    /// At launch, while you haven't chosen a server to look at: when the one shown can't be
    /// reached and another is up, that one is shown. Once the one shown has been up, it stays.
    fn show_one_that_is_up(&mut self) {
        self.settling &= !self.server().connected;
        let waiting = |session: &ServerSession| !session.connected && session.outage.is_some();
        if self.settling && self.active.is_some() && waiting(self.server()) {
            let up = self.rail_sessions().find(|session| session.connected);
            if let Some(id) = up.map(|session| session.id) {
                self.activate(Some(id));
            }
        }
    }

    /// Ends one of your streams on a server, or all of them.
    fn stop_sharing(&mut self, id: hub::SessionId, key: Option<u64>) {
        self.end_reshare(id);
        if let Some(session) = self.session(id) {
            session.streaming.sharing.stop_capture(key);
        }
        self.send_to(id, client::Command::StopSharing(key));
    }

    /// Disconnects from a server. While you share there it asks first: leaving cuts the stream
    /// off for its viewers.
    fn leave_server(&mut self, id: hub::SessionId) {
        let sharing = |session: &ServerSession| session.streaming.sharing.active();
        if self.session(id).is_some_and(sharing) {
            self.disconnect_prompt = Some(id);
        } else {
            self.stop_session(id);
        }
    }

    /// Ends a server's connection and moves the window to another if there is one.
    fn stop_session(&mut self, id: hub::SessionId) {
        let Some(session) = self.session_mut(id) else {
            return;
        };
        let leaving = session.connected && !session.stopping;
        session.streaming.sharing.stop_capture(None);
        self.whisper_server_gone(id);
        // While the output is still open: it closes with the last server.
        if leaving && !self.loopback && !self.closing {
            self.play_sound(sounds::Sound::Disconnected);
        }
        self.send_to(id, client::Command::Stop);
        self.ui.rail_kept = false;
        if let Some(session) = self.session_mut(id) {
            session.stopping = true;
            session.status = "Disconnecting…".into();
        }
        if self.active == Some(id)
            && let Some(next) = self.next_active(id)
        {
            self.activate(Some(next));
        }
    }

    /// Files an alert under the active server, or the app when it isn't about a server.
    fn raise_active(&mut self, source: Source, detail: impl AsRef<str>) {
        match self.active.filter(|_| source.server_scoped()) {
            Some(id) => self.raise_for(id, source, detail),
            None => self.alerts.raise(source, detail),
        }
    }

    fn raise_for(&mut self, id: hub::SessionId, source: Source, detail: impl AsRef<str>) {
        if !source.server_scoped() {
            return self.alerts.raise(source, detail);
        }
        // Say which server, unless there is only the one you're looking at.
        let server = (self.sessions.len() > 1 || self.active != Some(id))
            .then(|| self.session(id).map(|session| session.title().to_owned()))
            .flatten();
        self.alerts.raise_in(id.0, server, source, detail);
    }

    /// Lines up another try at a watch that broke off by itself, or a failed one of someone you
    /// auto-watch, unless its tries are used up. True if one is coming.
    fn retry_failed_watch(
        &mut self,
        id: hub::SessionId,
        stream: &streaming::StreamInfo,
        broke_off: bool,
        by_hand: bool,
    ) -> bool {
        let picked = self.session(id).is_some_and(|session| {
            session.connected
                && (broke_off
                    || picked_for_auto_watch(
                        &session.state.channels,
                        stream.publisher,
                        &self.auto_watch,
                    ))
        });
        let Some(session) = self.session_mut(id).filter(|_| picked) else {
            return false;
        };
        let delay = retry_watch(
            &mut session.watch_retries,
            &stream.id,
            by_hand,
            Instant::now(),
        );
        let tries = session
            .watch_retries
            .get(&stream.id)
            .map_or(0, |retry| retry.tries);
        tracing::info!(
            target: "flexspeak::stream",
            session = id.0,
            stream = stream.id.as_str(),
            tries,
            broke_off,
            by_hand,
            again_in_s = delay.map_or(0, |delay| delay.as_secs()),
            "watch failed; {}",
            if delay.is_some() { "trying again" } else { "no tries left" }
        );
        delay.is_some()
    }

    /// The failed watches due another try, by session: still live, and either still holding
    /// their place on the stage or not watched and shared by someone still picked for auto-watch.
    fn due_watch_retries(&mut self, now: Instant) -> Vec<(hub::SessionId, String)> {
        let people = &self.auto_watch;
        let mut due = Vec::new();
        let shown = self.active;
        // Off screen nothing plays, so those wait until you are back.
        for session in self.sessions.iter_mut().filter(|s| Some(s.id) == shown) {
            session.watch_retries.retain(|_, retry| {
                retry.due.is_some()
                    || now.saturating_duration_since(retry.failed) < WATCH_RETRY_RESET
            });
            // A try that went out has the client take its place over at once. One still held by
            // now was refused, as while the server asks to slow down, and the client said so.
            let refused: Vec<String> = session
                .streaming
                .held()
                .map(|watch| watch.stream.id.clone())
                .filter(|stream| {
                    let retry = session.watch_retries.get(stream);
                    retry.is_none_or(|retry| retry.due.is_none())
                })
                .collect();
            for stream in refused {
                session.streaming.forget(&stream);
            }
            let held: Vec<String> = session
                .streaming
                .held()
                .map(|watch| watch.stream.id.clone())
                .collect();
            let mut watched = session.streaming.watched();
            let mut opening = Vec::new();
            for (stream, retry) in &mut session.watch_retries {
                if retry.due.is_none_or(|at| at > now) {
                    continue;
                }
                retry.due = None;
                if !session.connected {
                    continue;
                }
                if held.contains(stream) {
                    due.push((session.id, stream.clone()));
                    continue;
                }
                let live: Vec<_> = session
                    .streaming
                    .catalog
                    .iter()
                    .filter(|live| {
                        &live.id == stream
                            && picked_for_auto_watch(
                                &session.state.channels,
                                live.publisher,
                                people,
                            )
                    })
                    .cloned()
                    .collect();
                opening.extend(auto_watchable(&session.streaming, &live, &mut watched));
            }
            for stream in opening {
                session.show_what_opens(&stream);
                due.push((session.id, stream));
            }
        }
        due
    }

    fn begin_alert(&mut self, source: Source) {
        match self.active.filter(|_| source.server_scoped()) {
            Some(id) => self.alerts.begin_in(id.0, source),
            None => self.alerts.begin(source),
        }
    }

    fn command(&mut self, command: client::Command) -> bool {
        match self.active {
            Some(id) => self.send_to(id, command),
            None => false,
        }
    }

    fn send_to(&mut self, id: hub::SessionId, command: client::Command) -> bool {
        let Some(sender) = self.session(id).and_then(|session| session.session.clone()) else {
            return false;
        };
        if sender.try_send(command).is_err() {
            self.alerts.raise(
                Source::Worker,
                "The audio worker is busy or stopped. Wait for it to finish, then reconnect.",
            );
            false
        } else {
            self.alerts.recover(Source::Worker);
            true
        }
    }

    /// The servers whose microphone and sound can be switched, as the rail has them.
    fn switchable(&self) -> Vec<&ServerSession> {
        self.rail_sessions()
            .filter(|session| !self.loopback && session.controls_reachable())
            .collect()
    }

    /// Mutes or unmutes you on one server: its mark on the rail did, or the mute button, its key
    /// or the tray while it is on screen.
    fn toggle_mute(&mut self, id: hub::SessionId) {
        let servers = self.switchable();
        if let Some(session) = servers.iter().find(|session| session.id == id) {
            let value = !session.muted;
            self.mute_on(&[id], value);
        }
    }

    fn toggle_deafen(&mut self, id: hub::SessionId) {
        let servers = self.switchable();
        if let Some(session) = servers.iter().find(|session| session.id == id) {
            let value = !session.deafened;
            self.deafen_on(&[id], value);
        }
    }

    /// Whether you are muted on the server on screen and no other hears you either: what you say
    /// goes nowhere, and unmuting there changes that.
    fn muted_everywhere(&self) -> bool {
        let heard = self.switchable().iter().any(|s| !s.muted && !s.deafened);
        !heard && self.voice_server().is_some_and(|session| session.muted)
    }

    /// The server the voice buttons, their keys and the tray are about: the one on screen, unless
    /// its microphone can't be switched yet.
    fn voice_server(&self) -> Option<&ServerSession> {
        let shown = Some(self.server());
        shown.filter(|session| !self.loopback && session.controls_reachable())
    }

    /// Whether the channel you are in on the server on screen is what keeps you quiet there.
    fn blocked_here(&self) -> bool {
        self.voice_server().is_some_and(ServerSession::blocks_you)
    }

    /// Whether another server hears you while the one on screen doesn't.
    fn heard_elsewhere(&self) -> bool {
        self.voice_server()
            .is_some_and(|session| !session.hears_you())
            && self.microphone_open_anywhere()
    }

    /// Servers in a sentence, in the rail's order: their names, or how many past three.
    fn named(&self, ids: &[hub::SessionId]) -> String {
        if ids.len() > 3 {
            return format!("{} servers", ids.len());
        }
        let names: Vec<_> = self
            .rail_sessions()
            .filter(|session| ids.contains(&session.id))
            .map(ServerSession::title)
            .collect();
        listed(&names)
    }

    /// Unmutes you on this server and mutes you on every other.
    fn talk_only_on(&mut self, id: hub::SessionId) {
        let servers = self.switchable();
        if !servers.iter().any(|session| session.id == id) {
            return;
        }
        let others = servers.iter().filter(|s| s.id != id && !s.muted);
        let others: Vec<_> = others.map(|session| session.id).collect();
        let deafened = servers.iter().any(|s| s.id == id && s.deafened);
        for other in others {
            self.set_muted(other, true);
            self.note_microphone(other);
        }
        if deafened {
            self.set_deafened(id, false);
        }
        self.mute_those_coming(id);
        self.mute_on(&[id], false);
    }

    /// Has every other server that hasn't got through yet come up muted, whatever it was to do.
    fn mute_those_coming(&mut self, but: hub::SessionId) {
        let as_left = self.mic_start == settings::MicStart::AsLeft;
        let left = self.saved.as_ref().filter(|_| as_left);
        for session in self.sessions.iter_mut().filter(|s| s.id != but) {
            if session.controls_reachable() {
                continue;
            }
            let left = left.and_then(|saved| saved.mic_left.get(session.address.trim()));
            let mic = session.mic.unwrap_or_else(|| MicBack {
                deafened: left.is_some_and(|left| left.deafened),
                ..MicBack::default()
            });
            session.mic = Some(MicBack { muted: true, ..mic });
        }
    }

    /// Switches the microphone on these servers, with one sound for all.
    fn mute_on(&mut self, ids: &[hub::SessionId], value: bool) {
        for id in ids {
            self.set_muted(*id, value);
            self.note_microphone(*id);
        }
        if value {
            self.recap_note(Metric::Mutes, 1);
        }
        self.ui.mic_open = None;
        self.ui.muted_talk = None;
        // Whoever just muted knows it, and goes on talking to somebody in the room.
        self.ui.muted_talk_after = Some(Instant::now() + ui::JUST_MUTED);
        self.play_sound(if value {
            sounds::Sound::MicOff
        } else {
            sounds::Sound::MicOn
        });
    }

    fn deafen_on(&mut self, ids: &[hub::SessionId], value: bool) {
        for id in ids {
            self.set_deafened(*id, value);
            self.note_microphone(*id);
        }
        if value {
            self.recap_note(Metric::Deafens, 1);
        }
        self.ui.mic_open = None;
        self.ui.muted_talk = None;
        self.play_sound(if value {
            sounds::Sound::Deafened
        } else {
            sounds::Sound::Undeafened
        });
    }

    /// Plays an event's sound, if sounds are on and that one isn't turned off. It waits for a
    /// sound already playing, unless it answers something you just did.
    /// Asks for attention to something the window doesn't show: while it is in the background,
    /// when its taskbar button flashes until it comes to the front, or because it is about a
    /// server that isn't on screen. `toast` shows as a system notification, one per `TOAST_GAP`
    /// at most.
    fn background_attention(&mut self, id: Option<hub::SessionId>, toast: Option<Toast>) {
        if self.window_focused && (id.is_none() || id == self.active) {
            return;
        }
        if !self.window_focused {
            window_place::flash(true);
        }
        let Some(toast) = toast else {
            return;
        };
        let now = Instant::now();
        if self
            .last_toast
            .is_some_and(|at| now.saturating_duration_since(at) < TOAST_GAP)
        {
            return;
        }
        self.last_toast = Some(now);
        self.show_toast(toast);
    }

    /// Shows a system notification.
    fn show_toast(&mut self, toast: Toast) {
        let Toast { title, body, about } = toast;
        let link = self.notice_links.link(about);
        #[cfg(test)]
        {
            let _ = body;
            self.shown_toasts.push(title);
            self.toast_links.push(link);
        }
        #[cfg(not(test))]
        notify::show(&title, &body, link);
    }

    /// Goes to what the clicked notification with this link was about. The window is on its way
    /// to the front, and stays as it is for a link from an earlier run or a server you've left.
    fn open_notice(&mut self, link: &str) -> Task {
        use notify::About;
        if self.onboarding.is_some() {
            return Task::none();
        }
        let Some(about) = self.notice_links.about(link).cloned() else {
            return Task::none();
        };
        if let About::Messages(id, _)
        | About::Poke(id, _)
        | About::Watch(id)
        | About::Microphone(id) = &about
        {
            if self.session(*id).is_none_or(|session| session.stopping) {
                return Task::none();
            }
            let _ = self.update(Message::SwitchServer(*id));
        }
        match about {
            About::Messages(_, scope) => {
                return self.update(Message::Chat(chat::Action::Open(scope)));
            }
            // Its card lies over whatever is open; the others waiting come after it.
            About::Poke(_, key) => {
                let pokes = &mut self.server_mut().pokes;
                if let Some(at) = pokes.iter().position(|poke| poke.key == key) {
                    pokes[..=at].rotate_right(1);
                }
            }
            About::Watch(_) | About::Microphone(_) => {
                self.leave_collection();
                self.chat_come_back();
            }
            About::Caffeine => return self.update(Message::CaffeineLowClose(true)),
        }
        Task::none()
    }

    /// “ on Zirkumflex”, for the end of a sentence, while there are several servers it could be.
    fn on_server(&self, id: hub::SessionId) -> String {
        let session = self.session(id).filter(|_| self.sessions.len() > 1);
        session.map_or_else(String::new, |session| format!(" on {}", session.title()))
    }

    /// Counts a message for you that came while another window was in front, for the tray icon,
    /// and says who it is from in a notification: only while the window is out of sight, where
    /// a flashing taskbar button may not be seen or isn't there, and once for a conversation
    /// until you come back. Never what was said, as notifications show on a locked screen too.
    fn message_missed(&mut self, id: hub::SessionId, entry: &chat::Entry) {
        let known = self
            .missed
            .iter()
            .position(|missed| missed.session == id && missed.scope == entry.scope);
        let index = known.unwrap_or_else(|| {
            self.missed.push(Missed {
                session: id,
                scope: entry.scope.clone(),
                count: 0,
                told: false,
            });
            self.missed.len() - 1
        });
        let away = self.window_hidden || self.ui.unseen;
        let missed = &mut self.missed[index];
        missed.count = missed.count.saturating_add(1);
        if missed.told || !away || !self.message_notices {
            return;
        }
        missed.told = true;
        let on = self.on_server(id);
        self.show_toast(Toast {
            title: if entry.scope.is_private() {
                format!("{} sent you a message{on}", entry.from)
            } else {
                format!("{} mentioned you{on}", entry.from)
            },
            body: "Open Flexspeak to read it.".into(),
            about: notify::About::Messages(id, entry.scope.clone()),
        });
    }

    fn play_sound(&mut self, heard: impl Into<sounds::Heard>) {
        let heard = heard.into();
        let sound = heard.listed();
        if self.sound_cues && self.sounds.plays(sound) {
            #[cfg(test)]
            self.played_sounds.push(sound);
            self.send_sound(heard, sound.urgent());
        }
    }

    /// Plays a sound of something that happened on a server. Who comes and goes on one you
    /// aren't looking at isn't heard while you are deafened there. What is for you always is.
    fn play_sound_from(&mut self, id: hub::SessionId, heard: impl Into<sounds::Heard>) {
        let heard = heard.into();
        let sound = heard.listed();
        let passing = match sound.group() {
            sounds::Group::People | sounds::Group::Contacts => true,
            sounds::Group::Streams => sound != sounds::Sound::WatchRequested,
            _ => false,
        };
        let deafened = self.session(id).is_some_and(|session| session.deafened);
        if !(passing && deafened && self.active != Some(id)) {
            self.play_sound(heard);
        }
    }

    /// Plays the sound now, for hearing it in Settings, whether or not it is switched on. With
    /// no server's devices open, it plays on its own.
    fn preview_sound(&self, sound: sounds::Sound) {
        if !self.loopback && self.sessions.iter().any(|session| session.connected) {
            self.send_sound(sound.into(), true);
            return;
        }
        let gain = self.sounds.gain();
        let Some(output) = self.output.clone().or_else(|| self.devices.output.clone()) else {
            return;
        };
        if gain == 0.0 || cfg!(test) || ui::headless() {
            return;
        }
        let mut samples = sounds::samples(self.sounds.pack, sound, &self.sound_bank);
        samples.iter_mut().for_each(|sample| *sample *= gain);
        audio::play_alone(output, samples, self.playback_volume.clone());
    }

    /// Hands the sound, from the chosen pack, to the output at the chosen volume.
    fn send_sound(&self, heard: sounds::Heard, urgent: bool) {
        let gain = self.sounds.gain();
        if gain == 0.0 {
            return;
        }
        let mut samples = sounds::samples(self.sounds.pack, heard, &self.sound_bank);
        samples.iter_mut().for_each(|sample| *sample *= gain);
        self.hub.play(audio::Chime {
            id: heard.id(),
            urgent,
            samples,
        });
    }

    /// Takes one picture of each screen for its tile and of the chosen source, unless they
    /// have one already.
    fn take_share_preview(&mut self) -> Task {
        if !self.server().streaming.share_open
            || self.server().streaming.sharing.editing_share().is_some()
        {
            return Task::none();
        }
        let sharing = &self.server().streaming.sharing;
        let mut wanted: Vec<_> = sharing
            .sources
            .iter()
            .filter(|source| matches!(source.kind, streaming::publishing::SourceKind::Screen(_)))
            .cloned()
            .collect();
        if let Some(selected) = sharing.selected.clone()
            && !wanted.contains(&selected)
        {
            wanted.push(selected);
        }
        let tasks: Vec<Task> = wanted
            .into_iter()
            .filter(|source| self.server_mut().streaming.sharing.begin_preview(source))
            .map(|source| {
                let wanted = source.clone();
                Task::perform(
                    async move { streaming::share_still(wanted).await.ok().flatten() },
                    move |still| Message::SharePreview(source.clone(), still),
                )
            })
            .collect();
        Task::batch(tasks)
    }

    /// Who may watch a share started with one press: anyone in the channel, unless a share that
    /// runs already asks first. A second one is never more open than the first.
    fn quick_access(&self) -> streaming::publishing::Access {
        use streaming::publishing::Access;
        let shares = &self.server().streaming.sharing.shares;
        if shares.iter().any(|share| share.access == Access::Private) {
            Access::Private
        } else {
            Access::Public
        }
    }

    /// What a share of `kind` shows, as far as its quality goes.
    fn share_subject(
        &self,
        kind: Option<&streaming::publishing::SourceKind>,
    ) -> streaming::publishing::Subject {
        use streaming::publishing::{SourceKind, Subject};
        let game = |kind: &SourceKind| {
            let known = &self.ui.quick_sources;
            known.iter().any(|source| source.kind == *kind) || self.ui.shared_games.contains(kind)
        };
        match kind {
            Some(SourceKind::Camera(_)) => Subject::Camera,
            Some(window @ SourceKind::Window(_)) if game(window) => Subject::Game,
            _ => Subject::Screen,
        }
    }

    /// Puts the quality kept for the kind of source now chosen in the share dialog there, once
    /// that is another kind than before. What was set for the last kind is kept for it first.
    fn follow_share_source(&mut self) {
        let sharing = &self.server().streaming.sharing;
        let subject = self.share_subject(sharing.selected.as_ref().map(|source| &source.kind));
        if sharing.editing_share().is_some() || sharing.subject == subject {
            return;
        }
        let mut next = self.share_defaults;
        // A closed dialog's was kept as it closed, and another server's may have come since.
        if self.server().streaming.share_open {
            next.keep(sharing.subject, sharing.quality);
            self.save_share_defaults(next);
        }
        let sharing = &mut self.server_mut().streaming.sharing;
        sharing.subject = subject;
        sharing.quality = next.quality_for(subject);
    }

    fn save_share_defaults(&mut self, next: streaming::publishing::ShareDefaults) {
        if next == self.share_defaults {
            return;
        }
        self.share_defaults = next;
        self.save_preference(
            |saved| saved.share = next,
            "Your sharing settings apply for now but were not saved",
        );
    }

    /// Starts a share as the dialog has it, which the next one starts with on every server
    /// (`dialog`), or with one press, at the quality kept for that kind of source.
    fn start_share(
        &mut self,
        source: streaming::publishing::ShareSource,
        access: streaming::publishing::Access,
        dialog: bool,
    ) -> Task {
        let sharing = &self.server().streaming.sharing;
        if !self.server().connected
            || sharing.full()
            || sharing.in_use(&source)
            || self.loopback
            || self.server().stopping
            || self.tab != Tab::Home
        {
            return Task::none();
        }
        self.begin_alert(Source::StreamPublish);
        let audio = if self.server().streaming.sharing.audio {
            let Some(device) = self.system_audio_device() else {
                self.raise_active(
                    Source::StreamPublish,
                    "Choose an output device for system audio",
                );
                return Task::none();
            };
            Some(device)
        } else {
            None
        };
        let subject = self.share_subject(Some(&source.kind));
        let quality = if dialog {
            self.server().streaming.sharing.quality
        } else {
            self.share_defaults.quality_for(subject)
        };
        let kind = source.kind.clone();
        let options = self.share_options(source, audio, quality, access);
        if self.command(client::Command::StartSharing(options)) {
            if let Some(id) = self.active {
                self.end_reshare(id);
                self.alerts.begin_in(id.0, Source::StreamResume);
            }
            self.server_mut().streaming.share_open = false;
            self.server_mut().streaming.sharing.previews.clear();
            if dialog {
                self.remember_share();
            }
            if subject == streaming::publishing::Subject::Game {
                self.shared_game(kind);
            }
            self.ui.open = None;
        }
        Task::none()
    }

    fn share_options(
        &self,
        source: streaming::publishing::ShareSource,
        audio: Option<audio::DeviceChoice>,
        quality: streaming::publishing::Quality,
        access: streaming::publishing::Access,
    ) -> streaming::publishing::Options {
        let settings::Streaming {
            fast_capture,
            hardware_av1,
        } = self.stream_options;
        streaming::publishing::Options {
            source,
            audio,
            voice_output: self.output.clone(),
            quality,
            access,
            // Windows only: elsewhere it isn't asked for, so the dialog doesn't report it.
            fast_capture: fast_capture && cfg!(windows),
            hardware_av1: hardware_av1 && cfg!(windows),
        }
    }

    /// Keeps that this window is a game, for the quality it is shared with.
    fn shared_game(&mut self, kind: streaming::publishing::SourceKind) {
        if !self.ui.shared_games.contains(&kind) {
            self.ui.shared_games.push(kind);
        }
    }

    /// What this server shares now, for the restart of an update.
    fn shares_to_resume(&self, session: &ServerSession) -> Vec<resume::Share> {
        let shares = session.streaming.sharing.shares.iter();
        shares
            .filter_map(|share| self.share_to_resume(share))
            .collect()
    }

    /// What it takes to put this share on air again as it is, if it is on.
    fn share_to_resume(&self, share: &streaming::publishing::Status) -> Option<resume::Share> {
        use streaming::publishing::{ShareSource, SourceKind, Subject};
        // One you stopped a moment ago says so before it has ended.
        if !share.active || share.stop.as_ref().is_some_and(|stop| stop.stopped()) {
            return None;
        }
        // On a Mac the system's picker asks what to share each time, and the main screen is
        // whichever is the main one by then.
        let kind = share.kind.clone().filter(|kind| {
            !matches!(kind, SourceKind::Screen(id) if id.is_none() || cfg!(target_os = "macos"))
        })?;
        let monitor = match kind {
            SourceKind::Screen(Some(screen)) => (self.monitor)(screen),
            _ => None,
        };
        Some(resume::Share {
            monitor,
            game: self.share_subject(Some(&kind)) == Subject::Game,
            source: ShareSource {
                kind,
                name: share.source.clone(),
            },
            access: share.access,
            quality: share.quality,
            sound: share.output.clone(),
        })
    }

    /// One of your shares ended with the connection. It goes live again once the connection is
    /// back, unless you don't want that; then you are told, as nothing else says it is over.
    fn share_lost(&mut self, id: hub::SessionId, key: u64) {
        let Some(session) = self.session(id) else {
            return;
        };
        let mut shares = session.streaming.sharing.shares.iter();
        let share = shares
            .find(|share| share.key == key)
            .and_then(|share| self.share_to_resume(share));
        let channel = session.state.current.as_ref().map(|channel| channel.id);
        let (Some(share), Some(channel)) = (share, channel) else {
            return;
        };
        if !self.share_after_update {
            self.raise_for(
                id,
                Source::StreamResume,
                "Your share ended as the connection dropped. Share again to go live.",
            );
            return;
        }
        let now = SystemTime::now();
        let Some(session) = self.session_mut(id) else {
            return;
        };
        // Another share may still wait for its window, from before the drop.
        let mut reshare = session
            .reshare
            .take()
            .filter(|reshare| reshare.channel == channel)
            .unwrap_or_else(|| Reshare::none(Interruption::LostConnection, channel, now));
        reshare.after = Interruption::LostConnection;
        reshare.reached = false;
        reshare.look = Instant::now();
        reshare.until = now + RESHARE_WAIT;
        reshare.shares.push(share);
        session.reshare = Some(reshare);
    }

    /// Whether something you share now goes live again after an update's restart.
    fn shares_go_on(&self) -> bool {
        self.share_after_update
            && self
                .sessions
                .iter()
                .any(|session| !self.shares_to_resume(session).is_empty())
    }

    /// Once a second: looks for what ran before an interruption, on each server that is back in
    /// the channel it ran in. What is there comes back as `Message::ShareAgain`.
    fn share_again(&mut self, now: Instant) -> Vec<Task> {
        let ids: Vec<_> = self.sessions.iter().map(|session| session.id).collect();
        ids.into_iter()
            .filter_map(|id| self.look_for_shares(id, now))
            .collect()
    }

    fn look_for_shares(&mut self, id: hub::SessionId, now: Instant) -> Option<Task> {
        let window_state = self.window_state;
        let session = self.session_mut(id)?;
        let can_share = |reshare: &Reshare| session.can_share_in(reshare.channel);
        let there = session.reshare.as_ref().is_some_and(can_share);
        let reshare = session.reshare.as_mut()?;
        if SystemTime::now() >= reshare.until {
            tracing::info!(
                target: "flexspeak::stream",
                session = id.0,
                shares = reshare.shares.len(),
                after = ?reshare.after,
                "gave up on sharing again"
            );
            let told = !reshare.said.is_empty();
            let after = reshare.after;
            let mut gone = std::mem::take(&mut reshare.gone);
            self.end_reshare(id);
            if told {
                gone.push(format!(
                    "The window you shared {} didn't come back in time. Share it again to go \
                     live.",
                    after.before()
                ));
            } else if after == Interruption::LostConnection {
                gone.push(
                    "Your share ended as the connection dropped, and that was too long ago to \
                     start it again by itself. Share again to go live."
                        .into(),
                );
            }
            if !gone.is_empty() {
                self.raise_for(id, Source::StreamResume, gone.join(" "));
            }
            return None;
        }
        if !there || reshare.looking || now < reshare.look {
            return None;
        }
        // Listing what can be shared starts the graphics card up each time, so while windows are
        // waited for it is only done once one of them shows, or has closed.
        let away = |share: &resume::Share| match share.source.kind {
            streaming::publishing::SourceKind::Window(window) => {
                window_state(window) == streaming::WindowState::Hidden
            }
            _ => false,
        };
        if !reshare.said.is_empty() && reshare.shares.iter().all(away) {
            return None;
        }
        reshare.looking = true;
        let sound = reshare.shares.iter().any(|share| share.sound.is_some());
        Some(Task::perform(
            async move {
                tokio::task::spawn_blocking(move || what_can_be_shared(sound))
                    .await
                    .map_err(|error| error.to_string())?
            },
            move |found| Message::ShareAgain(id, found),
        ))
    }

    /// Takes the shares from before the interruption up again, each as it ran, with what can be
    /// shared now, and says which isn't there. A window that is minimized is waited for: a
    /// full-screen game minimizes itself as you leave it to press Restart.
    fn shares_found(&mut self, id: hub::SessionId, found: Result<Shareable, String>) {
        use streaming::{WindowState, publishing::SourceKind};
        let (window_state, monitor) = (self.window_state, self.monitor);
        // Without one, it ended while the sources were being listed.
        let Some(session) = self.session_mut(id) else {
            return;
        };
        let Some(mut reshare) = session.reshare.take() else {
            return;
        };
        if !session.can_share_in(reshare.channel) || SystemTime::now() >= reshare.until {
            // The connection dropped, and once it is back, so may the shares be. Or the list took
            // too long, and the next look gives up on them.
            reshare.looking = false;
            session.reshare = Some(reshare);
            return;
        }
        let now = match found {
            Ok(now) => now,
            Err(error) => {
                self.raise_for(id, Source::StreamResume, error);
                return;
            }
        };
        let (found, gone): (Vec<_>, Vec<_>) = std::mem::take(&mut reshare.shares)
            .into_iter()
            .partition(|share| share.find(&now.sources, monitor).is_some());
        tracing::info!(
            target: "flexspeak::stream",
            session = id.0,
            found = found.len(),
            gone = gone.len(),
            after = ?reshare.after,
            "sharing again"
        );
        let before = reshare.after.before();
        for share in found {
            self.share_as_before(id, reshare.channel, share, &now);
        }
        let mut waiting = None;
        for share in gone {
            let (detail, waits) = match share.source.kind {
                SourceKind::Screen(_) => (
                    format!("The screen you shared {before} isn't connected any more."),
                    false,
                ),
                SourceKind::Camera(_) => (
                    format!("The camera you shared {before} isn't connected any more."),
                    false,
                ),
                SourceKind::Window(_) if !(self.screen_allowed)() => (
                    "macOS doesn't let the updated Flexspeak record your screen yet. Allow it \
                     under Settings → Permissions, then share again."
                        .into(),
                    false,
                ),
                SourceKind::Window(window) if window_state(window) == WindowState::Closed => {
                    (format!("The window you shared {before} was closed."), false)
                }
                SourceKind::Window(_) => (
                    format!(
                        "The window you shared {before} is minimized or hidden. Bring it back \
                         within two minutes and it goes live again."
                    ),
                    true,
                ),
            };
            if waits {
                waiting = Some(detail);
                reshare.shares.push(share);
            } else if !reshare.gone.contains(&detail) {
                reshare.gone.push(detail);
            }
        }
        let said: Vec<_> = reshare.gone.iter().cloned().chain(waiting).collect();
        let said = said.join(" ");
        if said != reshare.said {
            self.alerts.begin_in(id.0, Source::StreamResume);
            if !said.is_empty() {
                self.raise_for(id, Source::StreamResume, &said);
            }
        }
        reshare.said = said;
        reshare.look = Instant::now() + RESHARE_LOOK;
        reshare.looking = false;
        if let Some(session) = self.session_mut(id).filter(|_| !reshare.shares.is_empty()) {
            session.reshare = Some(reshare);
        }
    }

    fn share_as_before(
        &mut self,
        id: hub::SessionId,
        channel: u64,
        share: resume::Share,
        now: &Shareable,
    ) {
        let Some(source) = share.find(&now.sources, self.monitor).cloned() else {
            return;
        };
        let mut audio = None;
        if let Some(asked) = share.sound {
            audio = audio::find_choice(&now.outputs, &asked.id, None).cloned();
            match &audio {
                // Where its settings, opened while it runs, take the sound from.
                Some(output) if self.devices.output.as_ref() != Some(output) => {
                    if let Some(session) = self.session_mut(id) {
                        session.streaming.sharing.audio_device = Some(output.clone());
                    }
                }
                Some(_) => {}
                // Never another one's: what that plays wasn't on air.
                None => self.raise_for(
                    id,
                    Source::StreamAudio,
                    "The output your share took its sound from isn't there any more. The share \
                     carries on without sound.",
                ),
            }
        }
        if share.game {
            self.shared_game(source.kind.clone());
        }
        let options = self.share_options(source, audio, share.quality, share.access);
        self.recap.share_comes_back(Instant::now());
        self.send_to(id, client::Command::ResumeSharing(channel, options));
    }

    /// Stops waiting to share again on this server, and takes the notice about it away.
    fn end_reshare(&mut self, id: hub::SessionId) {
        if let Some(session) = self.session_mut(id)
            && session.reshare.take().is_some()
        {
            self.alerts.begin_in(id.0, Source::StreamResume);
        }
    }

    /// [`Self::end_reshare`] on every server.
    fn end_reshares(&mut self) {
        let ids: Vec<_> = self.sessions.iter().map(|session| session.id).collect();
        for id in ids {
            self.end_reshare(id);
        }
    }

    /// Sends the dialog's audio and quality to the running share it shows, if it shows one.
    fn configure_share(&mut self) {
        let Some(key) = self
            .server()
            .streaming
            .sharing
            .editing_share()
            .map(|share| share.key)
        else {
            return;
        };
        // Sliders land here many times a second, so this reads no devices; turning audio on
        // already looked for one.
        let sharing = &self.server().streaming.sharing;
        let audio = sharing
            .audio
            .then(|| {
                sharing
                    .audio_device
                    .clone()
                    .or_else(|| self.devices.output.clone())
            })
            .flatten();
        let live = streaming::LiveShare {
            audio,
            quality: sharing.quality,
        };
        self.command(client::Command::ConfigureSharing(key, live));
    }

    /// The output a share takes system audio from: the one picked in the share dialog, else
    /// the system's default. A list read before any output was ready (a headset still
    /// connecting at sign-in) has no default and is never read again by itself, so it is read
    /// again here before giving up.
    fn system_audio_device(&mut self) -> Option<audio::DeviceChoice> {
        if let Some(device) = &self.server().streaming.sharing.audio_device {
            return Some(device.clone());
        }
        if self.devices.output.is_none() {
            match (self.list_devices)() {
                Ok(devices) => self.devices = devices,
                Err(error) => tracing::warn!("Could not read the audio devices again: {error:#}"),
            }
        }
        self.devices.output.clone()
    }

    /// Turning system audio on for a running share: finds the device, or says why there is
    /// none rather than leaving the share silent. Its last failure is set aside first, so the
    /// message shows again even after it was closed.
    fn system_audio_for_running_share(&mut self) -> Option<audio::DeviceChoice> {
        self.begin_alert(Source::StreamAudio);
        let device = self.system_audio_device();
        if device.is_none() {
            self.raise_active(Source::StreamAudio, NO_SYSTEM_AUDIO_DEVICE);
        }
        device
    }

    /// Whether a share sends system audio, kept for the next one at once: it is chosen beside
    /// the button that goes live and on a running share, not only in the dialog.
    fn remember_share_sound(&mut self, on: bool) {
        for session in &mut self.sessions {
            // The dialog open on a running share shows that share's own.
            if session.streaming.sharing.editing.is_none() {
                session.streaming.sharing.audio = on;
            }
        }
        if self.share_defaults.audio == on {
            return;
        }
        self.save_share_defaults(streaming::publishing::ShareDefaults {
            audio: on,
            ..self.share_defaults
        });
    }

    fn remember_share(&mut self) {
        let sharing = &self.server().streaming.sharing;
        let camera = match sharing.editing_share() {
            Some(share) => share.kind.as_ref().is_some_and(|kind| kind.is_camera()),
            None => sharing
                .selected
                .as_ref()
                .is_some_and(|s| s.kind.is_camera()),
        };
        // Another share already sending system audio turns it off for this one, too.
        let others = sharing
            .shares
            .iter()
            .any(|share| Some(share.key) != sharing.editing && share.asks_sound());
        let mut next = streaming::publishing::ShareDefaults {
            access: sharing.access,
            // A camera share turns system sound off without that being a preference.
            audio: if camera || others {
                self.share_defaults.audio
            } else {
                sharing.audio
            },
            ..self.share_defaults
        };
        next.keep(sharing.subject, sharing.quality);
        if next == self.share_defaults {
            return;
        }
        for session in &mut self.sessions {
            session.streaming.sharing.apply(next);
        }
        self.save_share_defaults(next);
    }

    fn save_sounds(&mut self) {
        let sounds = self.sounds.clone();
        self.save_preference(
            |saved| saved.sounds = sounds,
            "That sound choice applies for now but was not saved",
        );
    }

    /// Stores the devices, playback volume and voice settings, and hands them to the devices
    /// that are open, so a change applies during a session too.
    fn save_audio(&mut self) {
        self.audio_unsaved = false;
        let (input, output) = (self.input.clone(), self.output.clone());
        let volume = self.playback_volume.percent();
        let (processing, transmission) = (self.audio_processing, self.transmission);
        self.save_preference(
            |saved| {
                saved.input_device_id = input.as_ref().map(|device| device.id.clone());
                saved.input_device_name = input.map(|device| device.name);
                saved.output_device_id = output.as_ref().map(|device| device.id.clone());
                saved.output_device_name = output.map(|device| device.name);
                saved.playback_volume_percent = volume;
                saved.audio_processing = processing;
                saved.transmission = transmission;
            },
            "That audio choice applies for now but was not saved",
        );
        self.retune_audio();
    }

    /// Saves the chosen devices' names with their ids, and the new id Windows gave a device
    /// found by its name, so both find it next time. Only a choice that was saved, and only once
    /// it's plugged in: a default stays unsaved, and an unplugged one stays as saved.
    fn remember_devices(&mut self) {
        let Some(saved) = &self.saved else {
            return;
        };
        let plugged_in = |chosen: &Option<audio::DeviceChoice>,
                          devices: &[audio::DeviceChoice],
                          id: &Option<String>,
                          name: &Option<String>| {
            chosen
                .as_ref()
                .filter(|chosen| id.is_some() && devices.contains(chosen))
                .filter(|chosen| {
                    id.as_deref() != Some(&chosen.id) || name.as_deref() != Some(&chosen.name)
                })
                .cloned()
        };
        let input = plugged_in(
            &self.input,
            &self.devices.inputs,
            &saved.input_device_id,
            &saved.input_device_name,
        );
        let output = plugged_in(
            &self.output,
            &self.devices.outputs,
            &saved.output_device_id,
            &saved.output_device_name,
        );
        if input.is_none() && output.is_none() {
            return;
        }
        self.save_preference(
            |saved| {
                if let Some(input) = input {
                    saved.input_device_id = Some(input.id);
                    saved.input_device_name = Some(input.name);
                }
                if let Some(output) = output {
                    saved.output_device_id = Some(output.id);
                    saved.output_device_name = Some(output.name);
                }
            },
            "The audio devices were found but not saved",
        );
    }

    /// Reopens whatever audio is running, a server's or the microphone test's, with the
    /// devices and voice settings chosen now.
    fn retune_audio(&mut self) {
        let (Some(input), Some(output)) = (self.input.clone(), self.output.clone()) else {
            return;
        };
        let retune = hub::Retune {
            input,
            output,
            processing: self.audio_processing,
            transmission: self.transmission,
        };
        if self.loopback {
            if let Some(id) = self.active {
                self.send_to(id, client::Command::Retune(retune));
            }
        } else {
            self.hub.retune(retune);
        }
    }

    /// The nickname typed in Settings differs from the saved one.
    fn nickname_edited(&self) -> bool {
        self.onboarding.is_none()
            && self
                .saved
                .as_ref()
                .is_some_and(|saved| saved.nickname != self.nickname.trim())
    }

    /// Saves the nickname typed in Settings, or says under its field why it can't be kept.
    fn commit_nickname(&mut self) {
        if !self.nickname_edited() {
            self.nickname_error = None;
            return;
        }
        let nickname = self.nickname.trim().to_owned();
        if let Some(problem) = onboarding::nickname_problem(&nickname) {
            self.nickname_error = Some(problem.into());
            return;
        }
        self.nickname_error = None;
        self.save_preference(
            |saved| saved.nickname = nickname,
            "Your nickname applies for now but was not saved",
        );
    }

    /// Saves what sliders and the nickname field held back while they were being changed.
    fn flush_unsaved(&mut self) {
        if std::mem::take(&mut self.sounds_unsaved) {
            self.save_sounds();
        }
        if self.audio_unsaved {
            self.save_audio();
        }
        self.save_caffeine();
        self.commit_nickname();
        self.save_gains(false);
    }

    /// Keeps what automatic gain has learned about each microphone, when that has changed.
    /// Off the interface's thread while the app runs on, and at once when it is about to end.
    fn save_gains(&self, running: bool) {
        let Some(path) = &self.settings_path else {
            return;
        };
        let Some(learned) = audio_processing::GAINS.unsaved() else {
            return;
        };
        let path = audio_processing::Gains::path(path);
        let save = move || {
            if let Err(error) = audio_processing::Gains::save(&path, &learned) {
                tracing::warn!(%error, "Microphone gain not saved");
            }
        };
        if running {
            std::thread::spawn(save);
        } else {
            save();
        }
    }

    /// Saves the caffeine switches and mark, if they changed since they were last saved.
    fn save_caffeine(&mut self) {
        if !std::mem::take(&mut self.caffeine_unsaved) || self.onboarding.is_some() {
            return;
        }
        let (options, weight) = (self.caffeine, self.caffeine_weight);
        self.save_preference(
            |saved| {
                saved.caffeine = options;
                saved.caffeine_weight_kg = weight;
            },
            "The caffeine choice applies for now but was not saved",
        );
    }

    /// How the voice threads play each person. Everyone unset stays out of the map.
    fn sync_listening(&self) {
        self.listening
            .even_out
            .store(self.even_out_voices, Ordering::Relaxed);
        *self.listening.people.lock().unwrap() = self
            .user_audio
            .iter()
            .map(|(uid, audio)| (uid.clone(), *audio))
            .collect();
    }

    fn user_audio(&self, uid: &str) -> settings::UserAudio {
        self.user_audio.get(uid).copied().unwrap_or_default()
    }

    /// Applies a change to one person, forgetting them again once they're back to normal.
    fn change_user_audio(&mut self, uid: String, change: impl FnOnce(&mut settings::UserAudio)) {
        let mut audio = self.user_audio(&uid);
        change(&mut audio);
        if audio == settings::UserAudio::default() {
            self.user_audio.remove(&uid);
        } else {
            self.user_audio.insert(uid, audio);
        }
        self.sync_listening();
    }

    /// A layout you pick is the one to keep: when leaving full screen, and while streams are
    /// still coming back.
    fn keep_arrangement(&mut self) {
        self.server_mut().streaming.settle();
        if self.ui.fullscreen.is_some() {
            self.ui.fullscreen = Some(self.server().streaming.arrangement());
        }
    }

    /// Saves the streams' layout and details toggle as they are on screen now.
    fn save_stream_view(&mut self) {
        let view = settings::StreamView {
            beside: self.server().streaming.strip == streaming::Strip::Beside,
            details: self.server().streaming.show_stats,
            hide_unjoined: self.stream_view.hide_unjoined,
        };
        if view == self.stream_view {
            return;
        }
        self.stream_view = view;
        self.save_preference(
            |saved| saved.stream_view = view,
            "That stream layout applies for now but was not saved",
        );
    }

    fn save_stream_volumes(&mut self) {
        self.stream_volumes_changed = None;
        let volumes = self.stream_volumes.clone();
        self.save_preference(
            |saved| saved.stream_volumes = volumes,
            "That stream volume applies for now but was not saved",
        );
    }

    /// Who to remember a watched stream's volume or mute for: its streamer's identity, once
    /// every stream of theirs you hear is at that stream's volume. With two of their streams,
    /// muting one leaves their next stream as it was; muting both is kept.
    fn stream_streamer(&self, stream: &str) -> Option<String> {
        let streaming = &self.server().streaming;
        let publisher = streaming
            .watches()
            .find(|w| w.stream.id == stream)?
            .stream
            .publisher;
        let volume = streaming.volume(stream);
        if streaming
            .heard_from(publisher)
            .any(|(_, other)| other != volume)
        {
            return None;
        }
        self.find_member(publisher)
            .filter(|member| !member.uid.is_empty())
            .map(|member| member.uid.clone())
    }

    /// Settings > Streaming > Even out streams. A change puts every watched stream on it, on
    /// every server, the ones switched by their own button too; settings loaded again without
    /// a change leave those as they are.
    fn set_even_out_streams(&mut self, on: bool) {
        let changed = self.even_out_streams != on || self.home.streaming.surfaces.even_out() != on;
        self.even_out_streams = on;
        self.home.streaming.surfaces.set_even_out(on);
        if changed {
            self.home.streaming.follow_even_out();
            for session in &mut self.sessions {
                session.streaming.follow_even_out();
            }
        }
    }

    /// Keeps whether a streamer's stream is muted, by identity, so it starts that way the
    /// next time they share. Saved at once: a mute is one click, not a drag.
    fn remember_stream_mute(&mut self, stream: &str) {
        let muted = self.server().streaming.volume(stream) == 0;
        let Some(uid) = self.stream_streamer(stream) else {
            return;
        };
        let changed = if muted {
            self.stream_muted.insert(uid)
        } else {
            self.stream_muted.remove(&uid)
        };
        if changed {
            let muted = self.stream_muted.clone();
            self.save_preference(
                |saved| saved.stream_muted = muted,
                "That stream mute applies for now but was not saved",
            );
        }
    }

    fn save_user_audio(&mut self) {
        let audio = self.user_audio.clone();
        self.save_preference(
            |saved| saved.user_audio = audio,
            "That volume applies for now but was not saved",
        );
    }

    fn set_muted(&mut self, id: hub::SessionId, value: bool) {
        self.alerts.begin_in(id.0, Source::Controls);
        if self.send_to(id, client::Command::Mute(value))
            && let Some(session) = self.session_mut(id)
        {
            session.muted = value;
            session.controls_pending = true;
        }
    }

    fn set_deafened(&mut self, id: hub::SessionId, value: bool) {
        self.alerts.begin_in(id.0, Source::Controls);
        if self.send_to(id, client::Command::Deafen(value))
            && let Some(session) = self.session_mut(id)
        {
            session.deafened = value;
            session.controls_pending = true;
        }
    }

    /// Notes how the microphone and the sound are left on a server, while connecting goes back
    /// to that. A file of this computer's own: it isn't synced.
    fn note_microphone(&mut self, id: hub::SessionId) {
        if self.mic_start != settings::MicStart::AsLeft || self.loopback {
            return;
        }
        let Some(session) = self
            .session(id)
            .filter(|session| session.connected || session.reconnecting)
        else {
            return;
        };
        let address = session.address.trim().to_owned();
        let left = settings::MicLeft {
            muted: session.muted,
            deafened: session.deafened,
        };
        let known = |saved: &settings::Settings| saved.mic_left.get(&address) == Some(&left);
        if self.saved.as_ref().is_some_and(|saved| !known(saved)) {
            self.save_preference(
                |saved| {
                    saved.mic_left.insert(address, left);
                },
                "How you left the microphone was not saved",
            );
        }
    }

    /// Whether what you say goes out to this server by itself, and not only while a key is held.
    fn microphone_open(&self, id: hub::SessionId) -> bool {
        !self.loopback
            && self.transmission.mode != transmission::Mode::PushToTalk
            && self.session(id).is_some_and(ServerSession::hears_you)
    }

    /// Says that people hear you on a server you came to, on screen or not: on the window, and
    /// in a system notification while that is out of sight, as when Flexspeak starts with
    /// Windows. Several that come up together share the notice.
    fn microphone_came_on(&mut self, id: hub::SessionId) {
        if !self.mic_on_notice || !self.microphone_open(id) {
            return;
        }
        let mut servers = self.ui.mic_open.take().map_or(Vec::new(), |on| on.servers);
        servers.retain(|other| *other != id && self.microphone_open(*other));
        servers.push(id);
        self.ui.mic_open = Some(ui::MicOpen {
            servers,
            until: Instant::now() + ui::MIC_NOTICE,
        });
        if (self.window_hidden || self.ui.unseen)
            && let Some(session) = self.session(id)
        {
            let server = session.title().to_owned();
            self.show_toast(Toast {
                title: "Your microphone is on".into(),
                body: format!("You're connected to {server}, and people there can hear you."),
                about: notify::About::Microphone(id),
            });
        }
    }

    /// Once a second: puts up the notice that you're muted when you talk all the same, at most
    /// once a minute, and has the microphone listened to for it only while the notice could
    /// come up. True when it did.
    fn watch_muted_talk(&mut self, now: Instant) -> bool {
        let could_talk = self.voice_server().is_some_and(|session| {
            session.connected && !session.deafened && !session.state.silenced
        });
        let listen = self.muted_notice
            && !self.ui.unseen
            && self.muted_everywhere()
            && could_talk
            && self.ui.muted_talk_after.is_none_or(|at| now >= at);
        self.hub.listen_while_muted(listen);
        if !(self.hub.talked_while_muted() && listen) {
            return false;
        }
        self.ui.muted_talk = Some(now + ui::MIC_NOTICE);
        self.ui.muted_talk_after = Some(now + ui::MUTED_TALK_GAP);
        self.recap_note(Metric::MutedTalk, 1);
        true
    }

    /// Files from before the collection server was built in may name the one typed in Settings
    /// then. A session with another server is no good with this one, and neither is the
    /// settings version that account saw, so both are dropped; true when they were. The old
    /// fields go either way, and the next save leaves them out.
    fn retire_typed_server(&self, saved: &mut settings::Settings) -> bool {
        saved.retired_settings_sync = None;
        let Some(typed) = saved.retired_server.take() else {
            return false;
        };
        if Some(typed.trim_end_matches('/')) == self.monster.server.as_deref() {
            return false;
        }
        saved.backend_session = None;
        saved.settings_sync_version = 0;
        true
    }

    fn load_settings(&mut self, path: PathBuf) {
        let mut forget_session = false;
        let mut loaded = false;
        match settings::load(&path) {
            Ok(Some(mut saved)) => {
                tracing::info!(
                    path = %path.display(),
                    servers = saved.servers.len(),
                    input = ?saved.input_device_id,
                    output = ?saved.output_device_id,
                    audio_processing = ?saved.audio_processing,
                    transmission = ?saved.transmission,
                    streaming = ?saved.streaming,
                    share = ?saved.share,
                    debug_logging = saved.debug_logging,
                    playback_volume = saved.playback_volume_percent,
                    // How many people have their own volume or mute; who stays out.
                    people_adjusted = saved.user_audio.len(),
                    streams_adjusted = saved.stream_volumes.len(),
                    streams_muted = saved.stream_muted.len(),
                    auto_watch = saved.auto_watch.len(),
                    contacts_on = saved.contacts.on,
                    contacts = saved.contacts.people.len(),
                    sound_cues = saved.sound_cues,
                    hide_system_clients = saved.hide_system_clients,
                    even_out_voices = saved.even_out_voices,
                    even_out_streams = saved.even_out_streams,
                    lower_streams = saved.lower_streams,
                    interface_size = saved.interface_size,
                    close_button = ?saved.close_button,
                    auto_download_updates = saved.auto_download_updates,
                    share_after_update = saved.share_after_update,
                    "settings loaded"
                );
                forget_session = self.retire_typed_server(&mut saved);
                self.settings_sync = settings_sync::SettingsSync::new(saved.settings_sync_version);
                self.apply_settings(saved);
                self.onboarding = None;
                loaded = true;
            }
            Ok(None) => self.begin_setup(),
            Err(error) => {
                self.open_settings(SettingsPage::General);
                self.alerts.raise(Source::SettingsLoad,format!("{error:#}. The file was not changed. Repair it and Reload, or Save to replace it with the values shown."));
            }
        }
        self.voice_memory.open(&path, &self.hub);
        // Tests give it one of their own: Windows can't delete a folder with an open database.
        if !ui::tooling() && !cfg!(test) {
            self.recap.open(&path, recap_app::build());
        }
        self.settings_path = Some(path);
        if forget_session {
            self.forget_backend_session_file();
        }
        // Once the file is known to be good and where it is.
        if loaded {
            self.remember_devices();
        }
    }

    /// Looks for a TeamSpeak 6 install to offer. Nothing is read until the user asks.
    fn find_ts6(&mut self) {
        self.ts6_path = ts6_import::path().filter(|path| path.exists());
        self.ts6 = None;
    }

    /// Fills in setup from TeamSpeak 6; every value stays editable on its step.
    fn apply_ts6(&mut self, imported: &ts6_import::Imported) {
        if self.nickname.trim().is_empty()
            && let Some(nickname) = &imported.nickname
        {
            self.nickname = nickname.clone();
        }
        if self.address.trim().is_empty()
            && let Some(first) = imported.servers.first()
        {
            self.address = first.clone();
        }
        let find = |devices: &[audio::DeviceChoice], name: &Option<String>| {
            let name = name.as_deref()?;
            devices.iter().find(|device| device.name == name).cloned()
        };
        if let Some(input) = find(&self.devices.inputs, &imported.input) {
            self.input = Some(input);
        }
        if let Some(output) = find(&self.devices.outputs, &imported.output) {
            self.output = Some(output);
        }
        if imported.push_to_talk {
            self.transmission.mode = transmission::Mode::PushToTalk;
            self.transmission.ptt_release_ms = imported.ptt_release_ms;
        }
    }

    fn begin_setup(&mut self) {
        self.find_ts6();
        // There is no file yet, so nobody has chosen these. A TeamSpeak 6 import and setup's
        // own steps come after.
        self.audio_processing = audio_processing::Settings::first_run();
        self.transmission = transmission::Settings::first_run();
        self.even_out_voices = true;
        self.sync_listening();
        self.onboarding = Some(onboarding::Step::Username);
        self.ui.nickname.focused = true;
        self.onboarding_error = None;
        self.saved = None;
        self.nickname.clear();
        self.address.clear();
        self.password.clear();
        self.servers.clear();
        self.server_editor = None;
        (self.setup_identity, self.setup_usual) = (None, None);
        // Setup says how its own import went, not one from before.
        (self.identities.note, self.contacts_note) = (None, None);
        self.tab = Tab::Home;
        self.close_settings();
        self.sync_page_visibility();
    }

    /// Shows a setup step with its first field taking the keyboard. Permissions is passed over,
    /// in the direction of travel, when nothing there needs doing (as on Windows, usually).
    fn show_setup_step(&mut self, mut step: onboarding::Step, forward: bool) {
        if step == onboarding::Step::Permissions && !self.permissions_needed() {
            let beyond = if forward {
                step.next()
            } else {
                step.previous()
            };
            if let Some(beyond) = beyond {
                step = beyond;
            }
        }
        self.onboarding = Some(step);
        self.refresh_visible_permissions();
        self.ui.nickname.focused = step == onboarding::Step::Username;
        self.ui.address.focused = step == onboarding::Step::Server;
    }

    /// Saves what setup collected; false if it couldn't, with the problem already shown.
    fn save_setup(&mut self) -> bool {
        // Saving goes back to the first server of the list, which needn't be the one it is about.
        let (about, password) = (self.address.clone(), self.password.clone());
        if !self.save_settings() {
            return false;
        }
        if !password.is_empty()
            && let Some(server) = self.saved_at(&about)
        {
            let address = server.address.trim().to_owned();
            self.server_passwords.insert(address, password);
        }
        true
    }

    /// Leaves setup for the home screen.
    fn close_setup(&mut self) {
        self.onboarding = None;
        self.redoing_setup = false;
        (self.setup_identity, self.setup_usual) = (None, None);
        self.tab = Tab::Home;
        self.sync_page_visibility();
    }

    /// Picks up the backend session kept from before, or starts signing in: for the Monster
    /// page and for setup's account step.
    fn connect_backend(&mut self) -> Task {
        self.monster
            .read(collection_home(self.settings_path.as_deref()));
        let saved = (self.monster.online() && !self.monster.session_read)
            .then(|| self.read_backend_session())
            .flatten();
        let effects = self.monster.connect(saved);
        self.monster_effects(effects)
    }

    /// Whether any permission still needs the user, read fresh. Tests use what they set.
    fn permissions_needed(&mut self) -> bool {
        #[cfg(not(test))]
        self.permissions.refresh();
        self.permissions.needs_action()
    }

    /// Stops listening for a shortcut and gives the saved ones back to the system.
    fn end_recording(&mut self) {
        if self.key_capture.take().is_none() {
            return;
        }
        self.ui.key_capture.focused = false;
        let keys = self.keybinds.clone();
        let whisper = self.whisper.clone();
        if let Err(error) = self.configure_shortcuts(&keys, &whisper) {
            self.alerts.raise(Source::Shortcuts, format!("{error:#}"));
        }
    }

    fn open_settings(&mut self, page: SettingsPage) {
        self.end_recording();
        self.settings_page = Some(page);
        self.settings_recent = page;
        self.settings_query.clear();
        self.ui.settings_pick = 0;
        self.ui.settings_target = None;
        self.ui.open = None;
    }

    fn close_settings(&mut self) {
        self.end_recording();
        self.flush_unsaved();
        // An empty nickname isn't kept: the saved one comes back.
        if self.nickname_error.take().is_some()
            && let Some(saved) = &self.saved
        {
            self.nickname = saved.nickname.clone();
        }
        self.settings_page = None;
        self.settings_query.clear();
        self.ui.settings_target = None;
        self.server_editor = None;
        self.ui.open = None;
        self.ui.chat_clear_armed = false;
        self.chat_seen();
    }

    /// The session running or starting for this saved address, if any.
    fn session_at(&self, address: &str) -> Option<&ServerSession> {
        let address = address.trim();
        self.sessions
            .iter()
            .find(|session| !self.loopback && session.address.trim() == address)
    }

    /// The dialogs know their server by its place in the list, and a list that arrives from
    /// another computer may have it elsewhere, or not at all: Edit Server then adds it.
    fn follow_servers(&mut self, new: &[settings::Server]) {
        let servers = &self.servers;
        let place = |index: usize| {
            let address = onboarding::address_key(&servers.get(index)?.address);
            new.iter()
                .position(|server| onboarding::address_key(&server.address) == address)
        };
        if let Some(editor) = &mut self.server_editor {
            editor.index = editor.index.and_then(place);
        }
        self.server_password_prompt = self.server_password_prompt.take().and_then(|prompt| {
            let index = place(prompt.index)?;
            Some(ServerPasswordPrompt { index, ..prompt })
        });
    }

    /// Whether the server at `index` is in use: then only its name and icon can be changed, and
    /// it can't be removed.
    fn server_in_use(&self, index: usize) -> bool {
        self.servers
            .get(index)
            .is_some_and(|server| self.session_at(&server.address).is_some())
    }

    /// Adds or updates the dialog's server and saves the list. Returns the server to connect to
    /// when the dialog was Add and Connect.
    fn submit_server(&mut self) -> Option<usize> {
        let editor = self.server_editor.clone().filter(|open| !open.reading)?;
        let normalized = onboarding::normalize_address(&editor.address);
        let address = normalized.clone().unwrap_or_default();
        let same = |server: &settings::Server| onboarding::address_key(&server.address) == address;
        let old = editor.index.and_then(|index| self.servers.get(index));
        // While you are on it, only how it looks here can change.
        let used = old.filter(|server| self.session_at(&server.address).is_some());
        let error = if let Err(error) = normalized {
            Some(error)
        } else if used.is_some_and(|server| !same(server)) {
            Some("Disconnect before changing this server's address.")
        } else if self
            .servers
            .iter()
            .enumerate()
            .any(|(i, server)| Some(i) != editor.index && same(server))
        {
            Some("This server is already in the list.")
        } else if used.is_none() && !editor.nickname.trim().is_empty() {
            onboarding::nickname_problem(&editor.nickname)
        } else {
            None
        };
        if let Some(error) = error {
            if let Some(open) = &mut self.server_editor {
                open.error = Some(error.into());
            }
            return None;
        }
        let icon = match &editor.picture {
            None => editor.icon,
            Some(tile) => match self.server_icons.keep(tile) {
                Ok(icon) => icon,
                Err(error) => {
                    if let Some(open) = &mut self.server_editor {
                        open.error = Some(format!("The picture wasn't saved: {error:#}."));
                    }
                    return None;
                }
            },
        };
        let name = editor.name.trim().to_owned();
        let in_use = used.is_some();
        let server = if let Some(used) = used {
            settings::Server {
                name,
                icon,
                ..used.clone()
            }
        } else {
            let password = if editor.remember && !editor.password.is_empty() {
                secret::protect(&editor.password).unwrap_or_default()
            } else {
                String::new()
            };
            // A channel belongs to its server, and so does what it calls itself: another address
            // starts without them.
            let there = old.filter(|server| same(server));
            settings::Server {
                name,
                address: address.clone(),
                auto_connect: old.is_some_and(|server| server.auto_connect),
                password,
                default_channel: there.and_then(|server| server.default_channel.clone()),
                identity: editor.identity,
                nickname: editor.nickname.trim().to_owned(),
                own_name: there.map_or_else(String::new, |server| server.own_name.clone()),
                icon,
            }
        };
        let mut servers = self.servers.clone();
        let index = match editor.index {
            Some(index) if index < servers.len() => {
                let old = std::mem::replace(&mut servers[index], server);
                if !in_use && old.address.trim() != address {
                    self.server_passwords.remove(old.address.trim());
                }
                index
            }
            _ => {
                servers.push(server);
                servers.len() - 1
            }
        };
        if in_use {
            // The password it was entered with stays as it is.
        } else if editor.password.is_empty() {
            self.server_passwords.remove(&address);
        } else {
            self.server_passwords.insert(address, editor.password);
        }
        self.set_servers(servers);
        self.close_server_editor();
        editor.connect.then_some(index)
    }

    /// Gives the servers you are on the names they are saved under now, whether changed here or
    /// on another computer.
    fn name_sessions(&mut self) {
        if self.loopback {
            return;
        }
        for session in &mut self.sessions {
            let address = onboarding::address_key(&session.address);
            let same =
                |server: &&settings::Server| onboarding::address_key(&server.address) == address;
            if let Some(server) = self.servers.iter().find(same) {
                session.name.clone_from(&server.name);
            }
        }
    }

    /// Notes what a server calls itself, to know it by while you aren't on it.
    fn note_own_name(&mut self, id: hub::SessionId) {
        let Some(session) = self.session(id).filter(|_| !self.loopback) else {
            return;
        };
        let own = session.state.server.chars().filter(|c| !c.is_control());
        let own = own.take(64).collect::<String>().trim().to_owned();
        let address = session.address.trim();
        let known =
            |server: &settings::Server| server.address.trim() != address || server.own_name == own;
        if own.is_empty() || self.servers.iter().all(known) {
            return;
        }
        let mut servers = self.servers.clone();
        for server in &mut servers {
            if server.address.trim() == address {
                server.own_name.clone_from(&own);
            }
        }
        self.set_servers(servers);
    }

    /// Remembers or forgets the password of the saved server at `address`, as the user chose.
    fn remember_password(&mut self, address: &str, password: Option<&str>) {
        let sealed = password
            .filter(|password| !password.is_empty())
            .and_then(secret::protect)
            .unwrap_or_default();
        let mut servers = self.servers.clone();
        let Some(server) = servers
            .iter_mut()
            .find(|server| server.address.trim() == address.trim())
        else {
            return;
        };
        if server.password != sealed {
            server.password = sealed;
            self.set_servers(servers);
        }
    }

    /// The identity a server being added starts with: the one every saved server uses, or
    /// Flexspeak's own.
    fn usual_identity(&self) -> String {
        settings::usual_identity(&self.servers)
    }

    /// What you are called on this server: its own nickname for you, or the usual one.
    fn nickname_on<'a>(&'a self, server: &'a settings::Server) -> &'a str {
        server.own_nickname().unwrap_or(self.nickname.trim())
    }

    /// The saved server with this address, however it is spelled.
    fn saved_at(&self, address: &str) -> Option<&settings::Server> {
        let address = onboarding::address_key(address);
        let mut servers = self.servers.iter();
        servers.find(|server| onboarding::address_key(&server.address) == address)
    }

    /// Which saved server setup's Server step is about, if it is saved.
    fn setup_about(&self) -> Option<String> {
        let saved = self.saved_at(&self.address)?;
        Some(onboarding::address_key(&saved.address))
    }

    /// The identity setup's Server step shows: the one chosen there, else the one the server is
    /// saved with, as when setup runs again.
    fn identity_in_setup(&self) -> String {
        let about = self.setup_about();
        let chosen = self.setup_identity.as_ref();
        if let Some((_, identity)) = chosen.filter(|(server, _)| *server == about) {
            return identity.clone();
        }
        let saved = about.and_then(|address| self.saved_at(&address));
        saved.map_or_else(
            || self.identity_of_added(),
            |server| server.identity.clone(),
        )
    }

    /// The identity a server setup adds starts with.
    fn identity_of_added(&self) -> String {
        let usual = self.setup_usual.clone();
        usual.unwrap_or_else(|| self.usual_identity())
    }

    /// The names of the saved servers that connect with this identity.
    fn servers_with_identity(&self, id: &str) -> Vec<&str> {
        self.servers
            .iter()
            .filter(|server| server.identity == id)
            .map(settings::Server::title)
            .collect()
    }

    /// Reads identities from TeamSpeak's settings here, or from files it exported, and keeps
    /// them. It waits for the disk, and up to a second for TeamSpeak, on a worker thread.
    fn import_identities(&mut self, files: Option<Vec<PathBuf>>) -> Task {
        let Some(folder) = self.identities.folder.clone() else {
            return Task::none();
        };
        if std::mem::replace(&mut self.identities.importing, true) {
            return Task::none();
        }
        self.identities.note = None;
        self.identities.removing = None;
        let databases = self.identities.teamspeak.clone();
        Task::Perform(Box::new(move || {
            let found = match &files {
                Some(files) => identities::from_files(files),
                None => identities::from_databases(&databases),
            };
            let result = found.and_then(|found| identities::keep(&folder, found));
            Message::IdentitiesImported(
                result.map_err(|error| format!("{error:#}")),
                identities::list(&folder),
            )
        }))
    }

    fn identities_imported(
        &mut self,
        result: Result<identities::Imported, String>,
        kept: Vec<identities::Kept>,
    ) {
        self.identities.importing = false;
        self.identities.kept = kept;
        let count = |n: usize| {
            if n == 1 {
                "1 identity".to_owned()
            } else {
                format!("{n} identities")
            }
        };
        self.identities.note = Some(match &result {
            Ok(imported) => {
                tracing::info!(
                    added = imported.added.len(),
                    known = imported.known.len(),
                    "TeamSpeak identities imported"
                );
                match (imported.added.len(), imported.known.len()) {
                    (0, 0) => Err("TeamSpeak has no identity on this computer.".into()),
                    (0, known) => Ok(format!("Nothing new. {} already here.", count(known))),
                    (added, _) => Ok(format!("{} added.", count(added))),
                }
            }
            Err(error) => {
                tracing::warn!("TeamSpeak identities can't be imported: {error}");
                Err(format!("{error}."))
            }
        });
        // Asked for while choosing one: the one TeamSpeak would use is chosen, to be changed.
        // In setup only for servers that are new: one saved before knows you as you are there.
        if let Some(usual) = result.ok().and_then(|imported| imported.usual) {
            if let Some(editor) = &mut self.server_editor {
                if editor.identity.is_empty() {
                    editor.identity = usual;
                }
            } else if self.onboarding.is_some() {
                self.setup_usual = Some(usual);
            }
        }
        self.relink();
    }

    /// Forgets an identity no saved server uses, on the second press.
    fn remove_identity(&mut self, id: String) {
        if !self.servers_with_identity(&id).is_empty() {
            return;
        }
        if self.identities.removing.as_ref() != Some(&id) {
            self.identities.removing = Some(id);
            return;
        }
        self.identities.removing = None;
        let Some(folder) = self.identities.folder.clone() else {
            return;
        };
        self.identities.note = identities::remove(&folder, &id)
            .err()
            .map(|error| Err(format!("{error:#}.")));
        self.identities.kept = identities::list(&folder);
        self.setup_identity.take_if(|(_, chosen)| *chosen == id);
        self.setup_usual.take_if(|usual| *usual == id);
        self.relink();
    }

    /// Offers the account the identities as they are now, if it was offered them before.
    fn relink(&mut self) {
        if !self.monster.found.is_empty() {
            let found = linkable(&self.nickname, &self.identities.kept);
            self.monster.found(found);
        }
    }

    /// Closes the Add or Edit Server dialog, and Settings with it if it opened only for it.
    fn close_server_editor(&mut self) {
        if self.server_editor.take().is_some_and(|editor| editor.alone) {
            self.close_settings();
        }
    }

    /// Removes the dialog's server, unless it is the last one or in use.
    fn remove_server(&mut self) {
        let Some(index) = self.server_editor.as_ref().and_then(|editor| editor.index) else {
            return;
        };
        if self.servers.len() <= 1 || self.server_in_use(index) {
            return;
        }
        // The first press only asks, as Clear History does.
        if let Some(editor) = &mut self.server_editor
            && !std::mem::replace(&mut editor.remove_armed, true)
        {
            return;
        }
        let mut servers = self.servers.clone();
        let removed = servers.remove(index);
        self.server_passwords.remove(removed.address.trim());
        self.set_servers(servers);
        self.close_server_editor();
    }

    /// Connects to the servers set to connect at launch; the first one is shown.
    fn auto_connect(&mut self) -> Task {
        let mut tasks = Vec::new();
        let mut shown = None;
        for index in self.auto_connect_servers() {
            let address = self.servers[index].address.trim().to_owned();
            self.unattended = true;
            tasks.push(self.update(Message::Connect(index)));
            self.unattended = false;
            if let Some(id) = self.session_at(&address).map(|session| session.id)
                && let Some(session) = self.session_mut(id)
            {
                session.activate_on_connect = false;
                shown.get_or_insert(id);
            }
        }
        if shown.is_some() {
            self.activate(shown);
            self.settling = true;
        }
        Task::batch(tasks)
    }

    /// The channel the server on screen joins on connecting, when it is a saved server with one.
    fn default_channel(&self) -> Option<u64> {
        let address = self.server().address.trim();
        self.servers
            .iter()
            .find(|server| server.address.trim() == address)
            .and_then(|server| server.default_channel.as_ref())
            .map(|channel| channel.id)
    }

    /// Whether the server on screen is a saved one, which can keep a default channel.
    fn server_saved(&self) -> bool {
        let address = self.server().address.trim();
        self.servers
            .iter()
            .any(|server| server.address.trim() == address)
    }

    fn auto_connect_servers(&self) -> Vec<usize> {
        (0..self.servers.len())
            .filter(|index| self.servers[*index].auto_connect)
            .collect()
    }

    /// Uses `servers` and saves only the list, leaving other unsaved edits alone.
    fn set_servers(&mut self, servers: Vec<settings::Server>) {
        self.servers = servers.clone();
        self.name_sessions();
        if self.idle()
            && let Some(first) = servers.first()
        {
            self.address = first.address.clone();
        }
        self.save_preference(
            |saved| saved.servers = servers,
            "The server list applies for now but was not saved",
        );
    }

    /// Settings and the setup step show live status; re-read it while either is open, so a
    /// change made in the OS's privacy settings appears on return without a restart.
    fn refresh_visible_permissions(&mut self) {
        let showing = match self.onboarding {
            Some(step) => step == onboarding::Step::Permissions,
            None => self.settings_page == Some(SettingsPage::Permissions),
        };
        if showing {
            self.permissions.refresh();
        }
    }

    /// A newly added can gets opened, if you are there to see it.
    fn after_submit(&mut self) -> Task {
        if !matches!(self.monster.notice, Some(monster::Notice::Added(_))) {
            return Task::none();
        }
        // The Add panel goes back to what is likely next. After a can that couldn't be added it
        // stays as it was, ready for another try.
        self.ui.monster.added();
        self.monster.query.clear();
        let Some(identity) = self.monster.selected.clone() else {
            return Task::none();
        };
        // One still waiting to be told, from an opening that never got to its end, goes first.
        let earlier = self.announce_card();
        self.announce = self
            .monster
            .cans
            .iter()
            .find(|can| can.identity() == identity)
            .map(monster::Can::unboxed);
        let watched = self.opening_shows(&identity);
        let began = watched && self.begin_reveal(identity, false);
        if began {
            return earlier;
        }
        // Nothing to wait for: tell the channel now.
        Task::batch([earlier, self.announce_card()])
    }

    /// Whether an opening of this card would be on screen: the page is open, on a part that
    /// shows it, with nothing over it, in a window that can be seen.
    fn opening_shows(&self, identity: &str) -> bool {
        self.tab == Tab::Monster
            && self.onboarding.is_none()
            && self.settings_page.is_none()
            && !self.ui.unseen
            && self.monster.opens_here(identity)
    }

    /// Tells your channel about the card just opened, once, whatever its rarity. Only when the
    /// account has the identity you're connected with linked.
    fn announce_card(&mut self) -> Task {
        let Some(card) = self.announce.take() else {
            return Task::none();
        };
        if !self.server().connected || self.loopback {
            return Task::none();
        }
        let Some(own) = self
            .server()
            .state
            .channels
            .iter()
            .flat_map(|channel| &channel.members)
            .find(|member| member.is_self)
            .map(|member| (member.id, member.uid.clone()))
        else {
            return Task::none();
        };
        // A TeamSpeak 6 server shows your row by a uid the account doesn't keep, so the key of the
        // identity you're there with decides.
        let linked = self.monster.linked(&own.1)
            || match self.server().identity.clone() {
                Some(key) => Some(key),
                None => self.own_key(),
            }
            .is_some_and(|key| self.monster.linked_key(&key, &own.1));
        if !linked {
            return Task::none();
        }
        // Every card goes to your channel: most servers don't let people write to server chat.
        let target = client::ChatTarget::Channel;
        if !self.command(client::Command::Chat(target, card.announcement(), None)) {
            return Task::none();
        }
        self.light(own.0, card)
    }

    /// Lights a row for a card its person opened, and keeps the pulse going.
    fn light(&mut self, client: u16, card: monster::Unboxed) -> Task {
        self.server_mut()
            .unboxed
            .insert(client, monster::Lit::new(card));
        if std::mem::replace(&mut self.unbox_ticking, true) {
            return Task::none();
        }
        Self::unbox_tick()
    }

    fn unbox_tick() -> Task {
        Task::Perform(Box::new(|| {
            std::thread::sleep(monster::PULSE);
            Message::UnboxTick
        }))
    }

    /// Starts opening a card, with its sound. With animations off there is nothing
    /// to watch: the card is just there, with a short sound, and this returns false.
    fn begin_reveal(&mut self, identity: String, again: bool) -> bool {
        let still = self.appearance.disable_animations || self.ui.reduced_motion;
        let Some(reveal) = self.monster.start_reveal(identity, again) else {
            return false;
        };
        self.ui.monster.show_stage = true;
        let reveal = reveal.clone();
        let (output, volume) = (self.output.clone(), self.playback_volume.percent());
        self.reveal_sound = Some(if still {
            self.monster.reveal = None;
            reveal_sound::play_chime(reveal.rarity, output, volume)
        } else {
            reveal_sound::play(&reveal, output, volume)
        });
        !still
    }

    /// The rest of the card's sound, from the beat it is at after a skip.
    fn sound_reveal(&mut self) {
        if let Some(reveal) = &self.monster.reveal {
            self.reveal_sound = Some(reveal_sound::play(
                reveal,
                self.output.clone(),
                self.playback_volume.percent(),
            ));
        }
    }

    /// Ends an opening wherever it is, because you left it: the sound fades, the card is in the
    /// collection, and your channel hears about it.
    fn finish_reveal(&mut self) -> Task {
        self.monster.reveal = None;
        self.reveal_sound = None;
        self.announce_card()
    }

    /// Whether a card is being opened where nobody can see it any more: the page was left for
    /// another one or for another part of it, Settings covers it, the window went to the tray,
    /// or its can is gone. It would play on unseen, and stand half open when you come back, so
    /// `update` finishes it, whichever message it was that hid it.
    fn reveal_unseen(&self) -> bool {
        let reveal = self.monster.reveal.as_ref();
        reveal.is_some_and(|reveal| !self.opening_shows(&reveal.identity))
    }

    fn sync_page_visibility(&self) {
        let normal = self.onboarding.is_none();
        // Statistics and the Monster page cover the server view without ending its streams:
        // your share and the ones you watch keep running and are there again on the way back.
        let server_view = normal && matches!(self.tab, Tab::Home | Tab::Statistics | Tab::Monster);
        self.server()
            .streaming
            .visible
            .store(server_view, Ordering::Relaxed);
        self.channel_health_visible
            .store(server_view, Ordering::Relaxed);
    }

    fn apply_settings(&mut self, saved: settings::Settings) {
        let first = saved
            .servers
            .first()
            .map(|server| server.address.clone())
            .unwrap_or_default();
        if self.idle() && self.address.trim() != first.trim() {
            self.password.clear();
        }
        self.input = audio::restore_choice(
            &self.devices.inputs,
            saved.input_device_id.as_deref(),
            saved.input_device_name.as_deref(),
            self.devices.input.as_ref(),
            "Your saved microphone",
        );
        self.output = audio::restore_choice(
            &self.devices.outputs,
            saved.output_device_id.as_deref(),
            saved.output_device_name.as_deref(),
            self.devices.output.as_ref(),
            "Your saved playback device",
        );
        self.saved = Some(saved.clone());
        // A running session keeps the address it connected to.
        if self.idle() {
            self.address = first;
        }
        self.follow_servers(&saved.servers);
        self.servers = saved.servers;
        self.name_sessions();
        // Remembered passwords open for this session; the in-memory ones win.
        for server in &self.servers {
            if !server.password.is_empty()
                && let Some(password) = secret::unprotect(&server.password)
            {
                self.server_passwords
                    .entry(server.address.trim().to_owned())
                    .or_insert(password);
            }
        }
        self.nickname = saved.nickname;
        self.playback_volume
            .set_percent(saved.playback_volume_percent);
        self.audio_processing = saved.audio_processing;
        self.transmission = saved.transmission;
        self.keybinds = saved.keybinds.clone();
        self.keybind_draft = saved.keybinds;
        self.whisper_shared.configure(&saved.whisper);
        self.whisper = saved.whisper;
        self.log_pane = saved.log_pane;
        self.chat_height = saved.chat_height;
        self.updater.auto_download = saved.auto_download_updates;
        self.appearance = saved.appearance;
        self.user_audio = saved.user_audio;
        self.even_out_voices = saved.even_out_voices;
        self.sync_listening();
        self.set_even_out_streams(saved.even_out_streams);
        self.home.streaming.surfaces.set_lower(saved.lower_streams);
        self.stream_volumes = saved.stream_volumes;
        self.stream_muted = saved.stream_muted;
        self.auto_watch = saved.auto_watch;
        self.contacts = saved.contacts;
        self.sound_cues = saved.sound_cues;
        self.hide_system_clients
            .store(saved.hide_system_clients, Ordering::Relaxed);
        self.sounds = saved.sounds;
        self.stream_options = saved.streaming;
        self.debug_logging = saved.debug_logging;
        diagnostics::set_debug(saved.debug_logging);
        self.interface_size = saved.interface_size;
        self.stream_view = saved.stream_view;
        for session in &mut self.sessions {
            apply_stream_view(&mut session.streaming, saved.stream_view);
        }
        self.chat_options = saved.chat;
        self.message_notices = saved.message_notices;
        self.problem_reports = saved.problem_reports;
        self.mic_start = saved.mic_start;
        self.muted_notice = saved.muted_notice;
        self.mic_on_notice = saved.mic_on_notice;
        self.share_after_update = saved.share_after_update;
        if !self.share_after_update {
            self.end_reshares();
        }
        self.caffeine = saved.caffeine;
        // A weight from a hand-edited file is kept inside what the page offers.
        self.caffeine_weight = saved.caffeine_weight_kg.map(|kg| {
            kg.clamp(
                *monster::CAFFEINE_WEIGHT_RANGE.start(),
                *monster::CAFFEINE_WEIGHT_RANGE.end(),
            )
        });
        self.watch_caffeine();
        self.share_defaults = if saved.share.quality.validate().is_ok() {
            saved.share.upgraded()
        } else {
            Default::default()
        };
        let defaults = self.share_defaults;
        for session in &mut self.sessions {
            session.streaming.sharing.apply(defaults);
        }
        self.theme_library = themes::Library::new(&saved.custom_themes);
        self.custom_themes = saved.custom_themes;
    }

    fn edited_settings(&self) -> settings::Settings {
        settings::Settings {
            servers: self.setup_servers(),
            server_address: String::new(),
            nickname: self.nickname.trim().into(),
            playback_volume_percent: self.playback_volume.percent(),
            audio_processing: self.audio_processing,
            transmission: self.transmission,
            keybinds: self.keybind_draft.trimmed(),
            whisper: self.whisper.clone(),
            input_device_id: self.input.as_ref().map(|device| device.id.clone()),
            output_device_id: self.output.as_ref().map(|device| device.id.clone()),
            input_device_name: self.input.as_ref().map(|device| device.name.clone()),
            output_device_name: self.output.as_ref().map(|device| device.name.clone()),
            footer_hidden: self.saved.as_ref().is_some_and(|saved| saved.footer_hidden),
            log_pane: self.log_pane,
            share_viewers_open: self
                .saved
                .as_ref()
                .is_some_and(|saved| saved.share_viewers_open),
            sidebar_width: self.saved.as_ref().and_then(|saved| saved.sidebar_width),
            chat_height: self.chat_height,
            collapsed_channels: self
                .saved
                .as_ref()
                .map(|saved| saved.collapsed_channels.clone())
                .unwrap_or_default(),
            open_sections: self
                .saved
                .as_ref()
                .map(|saved| saved.open_sections.clone())
                .unwrap_or_default(),
            closed_sections: self
                .saved
                .as_ref()
                .map(|saved| saved.closed_sections.clone())
                .unwrap_or_default(),
            auto_download_updates: self.updater.auto_download,
            appearance: self.appearance.clone(),
            custom_themes: self.custom_themes.clone(),
            user_audio: self.user_audio.clone(),
            stream_volumes: self.stream_volumes.clone(),
            stream_muted: self.stream_muted.clone(),
            auto_watch: self.auto_watch.clone(),
            contacts: self.contacts.clone(),
            sound_cues: self.sound_cues,
            hide_system_clients: self.hide_system_clients.load(Ordering::Relaxed),
            even_out_voices: self.even_out_voices,
            even_out_streams: self.even_out_streams,
            lower_streams: self.home.streaming.surfaces.lower(),
            sounds: self.sounds.clone(),
            share: self.share_defaults,
            streaming: self.stream_options,
            stream_view: self.stream_view,
            debug_logging: self.debug_logging,
            interface_size: self.interface_size,
            chat: self.chat_options,
            message_notices: self.message_notices,
            problem_reports: self.problem_reports,
            mic_start: self.mic_start,
            mic_left: self
                .saved
                .as_ref()
                .map(|saved| saved.mic_left.clone())
                .unwrap_or_default(),
            muted_notice: self.muted_notice,
            mic_on_notice: self.mic_on_notice,
            share_after_update: self.share_after_update,
            caffeine: self.caffeine,
            caffeine_weight_kg: self.caffeine_weight,
            skip_install_prompt: self.never_install
                || self
                    .saved
                    .as_ref()
                    .is_some_and(|saved| saved.skip_install_prompt),
            close_button: self.close_button(),
            window: self.saved.as_ref().and_then(|saved| saved.window),
            retired_server: None,
            backend_session: self
                .saved
                .as_ref()
                .and_then(|saved| saved.backend_session.clone()),
            retired_settings_sync: None,
            settings_sync_version: self.settings_sync.seen,
        }
    }

    /// The server list to save. First-run setup has no list yet, so its one server becomes the
    /// first; setup run again from Settings puts a new address at the front of the list.
    fn setup_servers(&self) -> Vec<settings::Server> {
        let mut servers = self.chosen_servers();
        if self.onboarding.is_some()
            && let Some(imported) = &self.ts6
        {
            for address in &imported.servers {
                let key = onboarding::address_key(address);
                let same =
                    |server: &settings::Server| onboarding::address_key(&server.address) == key;
                if !servers.iter().any(same) {
                    servers.push(settings::Server::new(address));
                }
            }
            // Bookmarks keep the names they had in TeamSpeak.
            for server in &mut servers {
                if server.name.trim().is_empty()
                    && let Some(name) = imported.names.get(server.address.trim())
                {
                    server.name = name.clone();
                }
            }
        }
        // The server setup is about gets the identity shown there, and so do those added with
        // it if it is new. The others saved before keep theirs.
        if self.onboarding.is_some() {
            let about = onboarding::address_key(&self.address);
            let shown = self.identity_in_setup();
            let added = match self.setup_about() {
                Some(_) => self.identity_of_added(),
                None => shown.clone(),
            };
            for server in &mut servers {
                if onboarding::address_key(&server.address) == about {
                    server.identity.clone_from(&shown);
                } else if self.saved_at(&server.address).is_none() {
                    server.identity.clone_from(&added);
                }
            }
        }
        servers
    }

    fn chosen_servers(&self) -> Vec<settings::Server> {
        let address = self.address.trim();
        if self.servers.is_empty() {
            return vec![settings::Server::new(address)];
        }
        let mut servers = self.servers.clone();
        if self.onboarding.is_some() && !address.is_empty() && self.saved_at(address).is_none() {
            servers.insert(0, settings::Server::new(address));
        }
        servers
    }

    /// Unfolds the channel you are in on the server on screen, and those it is in.
    fn unfold_own_channel(&mut self) {
        let session = self.server_mut();
        let Some((own, _)) = session.own_place() else {
            return;
        };
        let mut unfolded = false;
        let mut below = usize::MAX;
        let up = session.state.channels.iter().rev();
        for channel in up.skip_while(|channel| channel.id != own) {
            if channel.depth < below {
                below = channel.depth;
                unfolded |= session.collapsed_channels.remove(&channel.id);
            }
        }
        if unfolded {
            self.save_tree();
        }
    }

    /// Stores which channels this server's tree folds away and which of its sections you opened
    /// or closed, for the next time you connect.
    fn save_tree(&mut self) {
        if self.loopback {
            return;
        }
        let server = self.server();
        let address = server.address.trim().to_owned();
        // Channels deleted since are dropped as the sets are saved. Not every heading is one.
        let labels = server.tree(true).labels;
        let still = |ids: &HashSet<u64>| -> BTreeSet<u64> {
            let channels = server.state.channels.iter().map(|channel| channel.id);
            let known = channels.chain(labels.iter().copied());
            known.filter(|id| ids.contains(id)).collect()
        };
        let folded = still(&server.collapsed_channels);
        let open = still(&server.open_sections);
        let closed = still(&server.closed_sections);
        let as_saved = |sets: &BTreeMap<String, BTreeSet<u64>>, now: &BTreeSet<u64>| {
            sets.get(&address).map_or(now.is_empty(), |set| set == now)
        };
        if address.is_empty()
            || self.saved.as_ref().is_some_and(|saved| {
                as_saved(&saved.collapsed_channels, &folded)
                    && as_saved(&saved.open_sections, &open)
                    && as_saved(&saved.closed_sections, &closed)
            })
        {
            return;
        }
        self.save_preference(
            move |saved| {
                for (sets, now) in [
                    (&mut saved.collapsed_channels, folded),
                    (&mut saved.open_sections, open),
                    (&mut saved.closed_sections, closed),
                ] {
                    if now.is_empty() {
                        sets.remove(&address);
                    } else {
                        sets.insert(address.clone(), now);
                    }
                }
            },
            "The folded channels apply for now but were not saved",
        );
    }

    /// Opens the log at the sidebar's foot or folds it to its line, and keeps that.
    fn set_log_open(&mut self, open: bool) {
        if !open {
            self.ui.log_people = false;
            self.ui.log_search.focused = false;
            let log = &mut self.server_mut().log;
            log.searching = false;
            log.clear_filter();
        }
        self.log_pane.collapsed = !open;
        self.save_log();
    }

    /// Stores how tall the log stands and whether it is folded, leaving unsaved edits alone.
    fn save_log(&mut self) {
        let pane = self.log_pane;
        self.save_preference(
            |saved| saved.log_pane = pane,
            "The log stays so for now but that was not saved",
        );
    }

    /// Opens the chat over the stage's corner or folds it away, and keeps that.
    fn set_chat_open(&mut self, open: bool) {
        if self.chat_options.hidden != open {
            return;
        }
        self.chat_options.hidden = !open;
        if !open {
            self.ui.chat_input.focused = false;
            self.ui.close_chat_lists();
            self.server_mut().chat.end_search();
        }
        self.save_preference(
            |saved| saved.chat.hidden = !open,
            "The chat stays so for now but that was not saved",
        );
        self.chat_seen();
    }

    /// Shows the folder holding the settings file, where custom themes are added.
    fn open_settings_folder(&mut self) {
        let Some(folder) = self
            .settings_path
            .as_deref()
            .and_then(Path::parent)
            .map(Path::to_path_buf)
        else {
            return;
        };
        self.open_folder(&folder, None, Source::SettingsLoad);
    }

    /// Shows `folder` in the file manager, with `file` selected where the system can do that.
    fn open_folder(&mut self, folder: &Path, file: Option<&Path>, source: Source) {
        let mut command = if cfg!(target_os = "macos") {
            let mut command = Command::new("open");
            match file {
                Some(file) => command.arg("-R").arg(file),
                None => command.arg(folder),
            };
            command
        } else if cfg!(windows) {
            let mut command = Command::new("explorer");
            match file {
                // Explorer reads `/select,` and the path as one argument.
                Some(file) => command.arg(format!("/select,{}", file.display())),
                None => command.arg(folder),
            };
            command
        } else {
            let mut command = Command::new("xdg-open");
            command.arg(folder);
            command
        };
        match command.spawn() {
            // Waited on elsewhere so it can't linger as a zombie.
            Ok(mut child) => {
                std::thread::spawn(move || child.wait());
            }
            Err(error) => self.alerts.raise(
                source,
                format!("Couldn't open {}: {error}", folder.display()),
            ),
        }
    }

    /// What the app is doing right now, for a diagnostics bundle: nothing typed, no secrets.
    fn diagnostic_state(&self) -> serde_json::Value {
        let device = |d: &Option<audio::DeviceChoice>| d.as_ref().map(|d| d.name.clone());
        let sessions: Vec<serde_json::Value> = self
            .sessions
            .iter()
            .map(|session| {
                serde_json::json!({
                    "session": session.id.0,
                    "address": session.address,
                    "on_screen": self.active == Some(session.id),
                    "muted": session.muted,
                    "deafened": session.deafened,
                    "status": format!("{:?}", session.status),
                    "watching": session
                        .streaming
                        .watching
                        .iter()
                        .map(|w| serde_json::json!({
                            "stream": w.stream.id,
                            "phase": format!("{:?}", w.phase),
                            "detail": w.detail,
                            "stats": format!("{:?}", w.stats),
                        }))
                        .collect::<Vec<_>>(),
                    "sharing": format!("{:?}", session.streaming.sharing.shares),
                })
            })
            .collect();
        serde_json::json!({
            "input": device(&self.input),
            "output": device(&self.output),
            "inputs": self.devices.inputs.iter().map(|d| &d.name).collect::<Vec<_>>(),
            "outputs": self.devices.outputs.iter().map(|d| &d.name).collect::<Vec<_>>(),
            "audio_processing": format!("{:?}", self.audio_processing),
            "transmission": format!("{:?}", self.transmission),
            "streaming": format!("{:?}", self.stream_options),
            "debug_logging": self.debug_logging,
            "sessions": sessions,
        })
    }

    /// Changes the colour scheme or themes and stores only that choice.
    fn set_appearance(&mut self, appearance: settings::Appearance) {
        self.appearance = appearance.clone();
        self.save_preference(
            |saved| saved.appearance = appearance,
            "The appearance choice applies for now but was not saved",
        );
    }

    /// The session kept from the last launch.
    fn read_backend_session(&self) -> Option<String> {
        #[cfg(windows)]
        {
            self.saved
                .as_ref()?
                .backend_session
                .as_deref()
                .and_then(secret::unprotect)
        }
        #[cfg(not(windows))]
        {
            backend_api::load_session(self.settings_path.as_deref()?)
        }
    }

    /// Keeps the session for the next launch, or forgets it: sealed in settings.json on
    /// Windows, in a file only this user can read elsewhere.
    fn keep_backend_session(&mut self, session: Option<String>) {
        #[cfg(windows)]
        {
            let sealed = session.as_deref().and_then(secret::protect);
            self.save_preference(
                |saved| saved.backend_session = sealed,
                "You stay signed in for now, but not after a restart",
            );
        }
        #[cfg(not(windows))]
        {
            let Some(settings) = self.settings_path.clone() else {
                return;
            };
            if session.is_none() {
                self.forget_backend_session_file();
            }
            let path = backend_api::session_path(&settings);
            if let Err(error) = backend_api::write_session(&path, session.as_deref()) {
                self.alerts.raise(
                    Source::SettingsSave,
                    format!("Your collection session couldn't be kept: {error}"),
                );
            }
        }
    }

    fn forget_backend_session_file(&mut self) {
        #[cfg(not(windows))]
        if let Some(settings) = self.settings_path.as_deref() {
            for path in [
                backend_api::session_path(settings),
                backend_api::legacy_session_path(settings),
            ] {
                if let Err(error) = backend_api::write_session(&path, None) {
                    tracing::warn!("The old collection session couldn't be removed: {error}");
                }
            }
        }
    }

    /// Fills in the Name step as it opens: the username there is, or the nickname to start from.
    /// Nothing is sent until it is saved.
    fn offer_username(&mut self) {
        if let (Some(monster::Gate::Name { .. }), Some(me)) = (&self.monster.gate, &self.monster.me)
        {
            let name = if me.needs_name {
                self.nickname.trim()
            } else {
                &me.name
            };
            self.ui.monster_name.replace_text(name);
        }
    }

    /// Runs what the Monster page asked for. Tests run nothing and keep the list instead.
    fn monster_effects(&mut self, effects: Vec<monster::Effect>) -> Task {
        #[cfg(test)]
        {
            self.monster.sent.extend(effects);
            Task::none()
        }
        #[cfg(not(test))]
        {
            let tasks: Vec<Task> = effects
                .into_iter()
                .map(|effect| self.monster_effect(effect))
                .collect();
            Task::batch(tasks)
        }
    }

    // Built in tests too, so it keeps compiling there, though tests never run it.
    #[cfg_attr(test, allow(dead_code))]
    fn monster_effect(&mut self, effect: monster::Effect) -> Task {
        use monster::{Answer, Effect};
        let Some(base) = self.monster.server.clone() else {
            return Task::none();
        };
        let server = backend_api::Server::new(&base, self.monster.session.clone());
        let answer = |answer: Answer| Message::MonsterAnswer(answer);
        match effect {
            Effect::Keep(session) => {
                self.keep_backend_session(session);
                Task::none()
            }
            Effect::Browse(url) => {
                self.open_in_browser(&url);
                Task::none()
            }
            Effect::FindIdentity => {
                let found = linkable(&self.nickname, &self.identities.kept);
                self.monster.found(found);
                Task::none()
            }
            Effect::Me => Task::perform(async move { server.me().await }, move |result| {
                answer(Answer::Me(result))
            }),
            Effect::LoginStart(email) => Task::perform(
                async move {
                    let result = server.login_start(&email).await;
                    (email, result)
                },
                move |(email, result)| answer(Answer::LoginStarted(email, result)),
            ),
            Effect::LoginFinish { email, code } => Task::perform(
                async move { server.login_finish(&email, &code).await },
                move |result| answer(Answer::LoginFinished(result)),
            ),
            Effect::LoginPasskey => {
                Task::perform(async move { server.login_passkey().await }, move |result| {
                    answer(Answer::Ticket(result))
                })
            }
            Effect::Poll { ticket, generation } => Task::perform(
                async move {
                    tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
                    server.login_poll(&ticket).await
                },
                move |result| answer(Answer::Polled(generation, result)),
            ),
            Effect::Link(uid) => {
                let kept = self.identities.kept.iter().find(|kept| kept.uid == uid);
                let (identity, source) = match kept {
                    Some(kept) => (self.identities.load(&kept.id), monster::TEAMSPEAK_SOURCE),
                    None => (client::load_identity(), monster::OWN_SOURCE),
                };
                let identity = identity.map_err(|error| backend_api::Problem {
                    error: backend_api::problem::INVALID.into(),
                    message: format!("{error:#}"),
                    tries_left: None,
                });
                Task::perform(
                    async move { server.link_identity(&identity?, source).await },
                    move |result| answer(Answer::Linked(uid, result)),
                )
            }
            Effect::Cans => Task::perform(async move { server.cans().await }, move |result| {
                answer(Answer::Cans(result))
            }),
            Effect::Add(can) => {
                Task::perform(async move { server.add_can(&can).await }, move |result| {
                    answer(Answer::Added(result))
                })
            }
            Effect::Import(cans) => {
                Task::perform(async move { server.import(&cans).await }, move |result| {
                    answer(Answer::Imported(result))
                })
            }
            Effect::Leaderboard(ranking) => Task::perform(
                async move { server.leaderboard(ranking).await },
                move |result| answer(Answer::Leaderboard(ranking, result)),
            ),
            Effect::Person(user) => Task::perform(
                async move { server.collection(user).await },
                move |result| answer(Answer::Person(user, result)),
            ),
            Effect::DeleteAccount => {
                Task::perform(async move { server.delete_me().await }, move |result| {
                    answer(Answer::Deleted(result))
                })
            }
            Effect::Hide(hidden) => Task::perform(
                async move {
                    server
                        .update_me(&backend_api::UpdateMe {
                            hidden: Some(hidden),
                            ..Default::default()
                        })
                        .await
                },
                move |result| answer(Answer::Hidden(hidden, result)),
            ),
            Effect::Name(name) => Task::perform(
                async move {
                    server
                        .update_me(&backend_api::UpdateMe {
                            name: Some(name),
                            ..Default::default()
                        })
                        .await
                },
                move |result| answer(Answer::Named(result)),
            ),
            // Nothing waits on it: the app has forgotten the session either way.
            Effect::SignOut(session) => Task::perform(
                async move {
                    let server = backend_api::Server::new(&base, Some(session));
                    if let Err(problem) = server.sign_out().await {
                        tracing::warn!("Signing out on the server failed: {}", problem.message);
                    }
                },
                |()| Message::MonsterSignInTyped,
            ),
        }
    }

    /// Opens a web page in the system browser.
    fn open_in_browser(&mut self, url: &str) {
        // Windows is handed the address itself: `explorer` can't be trusted with the part
        // after `#`, where the passkey page's ticket rides.
        #[cfg(windows)]
        let opened = permissions::shell_open(url)
            .then_some(())
            .ok_or_else(|| "Windows couldn't open it".to_owned());
        #[cfg(not(windows))]
        let opened = {
            let opener = if cfg!(target_os = "macos") {
                "open"
            } else {
                "xdg-open"
            };
            Command::new(opener)
                .arg(url)
                .spawn()
                .map(|mut child| {
                    // Waited on elsewhere so it can't linger as a zombie.
                    std::thread::spawn(move || child.wait());
                })
                .map_err(|error| error.to_string())
        };
        if let Err(error) = opened {
            self.monster.gate_problem = Some(format!("Couldn't open your browser: {error}"));
        }
    }

    /// Runs one settings sync step with the app as it is now, then what it asked for.
    fn with_settings_sync(
        &mut self,
        step: impl FnOnce(
            &mut settings_sync::SettingsSync,
            settings_sync::Context,
        ) -> Vec<settings_sync::Effect>,
    ) -> Task {
        let mut sync = std::mem::take(&mut self.settings_sync);
        let ctx = settings_sync::Context {
            signed_in: self.monster.online() && self.monster.session.is_some(),
            onboarding: self.onboarding.is_some(),
            local: self.saved.as_ref(),
        };
        let effects = step(&mut sync, ctx);
        self.settings_sync = sync;
        let tasks: Vec<Task> = effects
            .into_iter()
            .map(|effect| self.settings_sync_effect(effect))
            .collect();
        Task::batch(tasks)
    }

    fn settings_sync_effect(&mut self, effect: settings_sync::Effect) -> Task {
        use settings_sync::Effect;
        match effect {
            Effect::Apply(synced) => {
                self.apply_synced(*synced);
                Task::none()
            }
            Effect::Remember(version) => {
                self.save_preference(
                    |saved| saved.settings_sync_version = version,
                    "Settings sync will compare again after a restart",
                );
                Task::none()
            }
            Effect::SessionEnded => {
                let effects = self.monster.session_ended();
                self.monster_effects(effects)
            }
            request => self.settings_sync_request(request),
        }
    }

    /// Sends a settings sync request. Tests send nothing and keep the list instead.
    fn settings_sync_request(&mut self, effect: settings_sync::Effect) -> Task {
        #[cfg(test)]
        {
            self.settings_sync_sent.push(effect);
            Task::none()
        }
        #[cfg(not(test))]
        {
            use settings_sync::{Answer, Effect};
            let Some(base) = self.monster.server.clone() else {
                return Task::none();
            };
            let server = backend_api::Server::new(&base, self.monster.session.clone());
            let generation = self.settings_sync.generation();
            match effect {
                Effect::Fetch => {
                    Task::perform(async move { server.settings().await }, move |result| {
                        Message::SettingsSyncAnswer(Answer::Fetched(generation, result))
                    })
                }
                Effect::Save { base, data } => Task::perform(
                    async move { server.put_settings(base, data).await },
                    move |result| Message::SettingsSyncAnswer(Answer::Saved(generation, result)),
                ),
                _ => Task::none(),
            }
        }
    }

    /// Takes settings fetched from the account as if they had been changed here by hand:
    /// saved, and picked up by everything running.
    fn apply_synced(&mut self, synced: settings::Synced) {
        // A slider let go of a moment ago is saved first, so taking these doesn't undo it later.
        self.flush_unsaved();
        let Some(mut next) = self.saved.clone() else {
            return;
        };
        synced.apply(&mut next);
        if self.saved.as_ref() == Some(&next) {
            return;
        }
        const FAILED: &str = "Settings from your account were not saved";
        match self.write_settings(&next, FAILED) {
            Ok(()) => {
                let open = |app: &Self| -> Vec<hub::SessionId> {
                    let ids = app.sessions.iter().map(|session| session.id);
                    ids.filter(|id| app.microphone_open(*id)).collect()
                };
                let was_open = open(self);
                self.apply_settings(next);
                self.retune_audio();
                self.settings_handed_over();
                // Push-to-talk was changed for another way of talking on another computer.
                for id in open(self) {
                    if !was_open.contains(&id) {
                        self.microphone_came_on(id);
                    }
                }
            }
            Err(error) => self
                .alerts
                .raise(Source::SettingsSave, format!("{FAILED}: {error:#}")),
        }
    }

    /// Stores one choice that applies at once in the saved settings, leaving other unsaved edits
    /// alone. Before setup has saved anything, the choice is kept for the first save.
    fn save_preference(&mut self, change: impl FnOnce(&mut settings::Settings), failed: &str) {
        let Some(mut saved) = self.saved.clone() else {
            return;
        };
        change(&mut saved);
        match self.write_settings(&saved, failed) {
            Ok(()) => {
                self.saved = Some(saved);
                self.settings_handed_over();
            }
            Err(error) => self
                .alerts
                .raise(Source::SettingsSave, format!("{failed}: {error:#}")),
        }
    }

    fn update_software(&mut self, event: updater::Event) -> Task {
        match &event {
            updater::Event::Progress { .. } => {}
            updater::Event::Checked(Ok(found)) => tracing::info!(
                target: "flexspeak::update",
                release = ?found.as_ref().map(|found| found.release.tag.as_str()),
                staged = found.as_ref().is_some_and(|found| found.staged.is_some()),
                "checked"
            ),
            updater::Event::Checked(Err(error))
            | updater::Event::Downloaded {
                result: Err(error), ..
            }
            | updater::Event::Installed(Err(error)) => {
                tracing::warn!(target: "flexspeak::update", ?event, error = error.as_str(), "failed")
            }
            other => tracing::info!(target: "flexspeak::update", event = ?other, "update"),
        }
        if let updater::Event::AutoDownload(on) = event {
            self.save_preference(
                |saved| saved.auto_download_updates = on,
                "The update choice applies for now but was not saved",
            );
        }
        let wrap = |event| Message::Updater(event);
        match self.updater.handle(event, Instant::now()) {
            updater::Effect::None => Task::none(),
            updater::Effect::Check { running, package } => {
                Task::perform(updater::check(running, package), move |result| {
                    wrap(updater::Event::Checked(result))
                })
            }
            updater::Effect::Listen { after } => match updater::live_url() {
                Some(url) => Task::perform(updater::announced(url, after), move |build| {
                    wrap(updater::Event::Announced(build))
                }),
                None => Task::none(),
            },
            updater::Effect::Download {
                generation,
                release,
                package,
                cancel,
            } => Task::stream(move |emit| {
                let result =
                    updater::block_on(updater::download(&release, package, &cancel, |progress| {
                        emit(wrap(updater::Event::Progress {
                            generation,
                            progress,
                        }))
                    }));
                wrap(updater::Event::Downloaded { generation, result })
            }),
            updater::Effect::Install { staged, package } => Task::perform(
                async move { updater::install(&staged, package) },
                move |result| wrap(updater::Event::Installed(result)),
            ),
            // Leave as the window's close button does, so a session ends cleanly first.
            updater::Effect::Exit => {
                if let Some(path) = self.settings_path.as_deref().map(resume::path)
                    && let Err(error) =
                        resume::save(&path, &self.resume_snapshot(), SystemTime::now())
                {
                    tracing::warn!(
                        "The update restarts without returning to this session: {error}"
                    );
                }
                diagnostics::ending_because("restarting to update");
                self.update(Message::Quit)
            }
        }
    }

    /// The page, servers and channels to return to after an update's restart.
    fn resume_snapshot(&self) -> resume::Resume {
        // One whose connection is coming back belongs there as well as one that is up.
        let back_after_update =
            |session: &ServerSession| session.controls_reachable() || session.outage.is_some();
        let servers = self
            .sessions
            .iter()
            .filter(|session| !self.loopback && back_after_update(session))
            .map(|session| {
                // Not once through yet, as at sign-in without a network: it goes where it was
                // going, with the microphone it was to have.
                if !session.controls_reachable() {
                    let mic = session.mic.unwrap_or_default();
                    let going = session.resume.clone().unwrap_or_default();
                    return resume::Server {
                        address: session.address.clone(),
                        password: session.password.clone(),
                        muted: mic.muted,
                        deafened: mic.deafened,
                        untouched: session.mic.is_none(),
                        shares: Vec::new(),
                        ..going
                    };
                }
                let channel = session.state.current.as_ref().map(|channel| channel.id);
                let shares = if self.share_after_update {
                    self.shares_to_resume(session)
                } else {
                    Vec::new()
                };
                resume::Server {
                    address: session.address.clone(),
                    password: session.password.clone(),
                    channel,
                    channel_password: session
                        .channel_secret
                        .as_ref()
                        .filter(|(id, _)| Some(*id) == channel)
                        .map(|(_, password)| password.clone())
                        .unwrap_or_default(),
                    muted: session.muted,
                    deafened: session.deafened,
                    untouched: false,
                    shares,
                }
            })
            .collect();
        resume::Resume::new(
            match self.tab {
                _ if self.settings_page.is_some() => resume::Page::Settings,
                Tab::Home => resume::Page::Home,
                Tab::Statistics => resume::Page::Statistics,
                Tab::Monster => resume::Page::Home,
            },
            servers,
            self.active
                .and_then(|id| self.session(id))
                .filter(|session| back_after_update(session))
                .map(|session| session.address.clone()),
        )
    }

    fn resume(&mut self) -> Task {
        let Some(resume) = self.resume.take() else {
            return Task::none();
        };
        let mut tasks = vec![self.update(Message::ShowTab(match resume.page {
            resume::Page::Statistics => Tab::Statistics,
            resume::Page::Home | resume::Page::Settings => Tab::Home,
        }))];
        if resume.page == resume::Page::Settings {
            self.open_settings(SettingsPage::Updates);
        }
        let restarted = resume.restarted();
        let active = resume.active.as_deref().map(str::trim).map(str::to_owned);
        for saved in resume.servers {
            // Only a saved server is reconnected, with the password it was joined with.
            let Some(index) = self
                .servers
                .iter()
                .position(|server| server.address.trim() == saved.address.trim())
            else {
                continue;
            };
            let address = self.servers[index].address.trim().to_owned();
            if saved.password.is_empty() {
                self.server_passwords.remove(&address);
            } else {
                self.server_passwords
                    .insert(address.clone(), saved.password.clone());
            }
            self.arrive_in = saved
                .channel
                .map(|channel| (channel, saved.channel_password.clone()));
            self.unattended = true;
            tasks.push(self.update(Message::Connect(index)));
            self.unattended = false;
            self.arrive_in = None;
            if let Some(id) = self.session_at(&address).map(|session| session.id)
                && let Some(session) = self.session_mut(id)
            {
                session.activate_on_connect = false;
                session.reshare = Reshare::new(&saved, restarted);
                session.mic = MicBack::new(&saved);
                session.resume = Some(saved);
            }
        }
        if let Some(id) = active
            .as_deref()
            .and_then(|address| self.session_at(address))
            .map(|session| session.id)
        {
            self.activate(Some(id));
        }
        Task::batch(tasks)
    }

    /// Has the settings file written, without waiting for the disk: a failure comes back as
    /// `Message::SettingsWritten`, with `failed` in front of it. A tooling run (`--snap`,
    /// `--scene`, …) writes nothing: its scene is made up, and would land in the real file, or
    /// in one its made-up path names.
    fn write_settings(&self, settings: &settings::Settings, failed: &str) -> anyhow::Result<()> {
        if ui::tooling() {
            return Ok(());
        }
        let path = self.settings_file()?;
        match &self.settings_writer {
            Some(writer) => writer.save(path, settings, failed),
            None => settings::save(path, settings),
        }
    }

    /// Writes the settings file before going on, for setup: it ends only once they are kept.
    fn write_settings_now(&self, settings: &settings::Settings) -> anyhow::Result<()> {
        if ui::tooling() {
            return Ok(());
        }
        let path = self.settings_file()?;
        match &self.settings_writer {
            Some(writer) => writer.save_now(path, settings),
            None => settings::save(path, settings),
        }
    }

    fn settings_file(&self) -> anyhow::Result<&Path> {
        self.settings_path
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("Settings path is unavailable"))
    }

    /// The settings are written or on their way there. An alert about a disk that refused the
    /// last ones stays until the writer says one worked.
    fn settings_handed_over(&mut self) {
        if !self.settings_unwritten {
            self.alerts.recover(Source::SettingsSave);
        }
    }

    fn save_settings(&mut self) -> bool {
        self.settings_message = None;
        self.alerts.begin(Source::SettingsSave);
        self.alerts.begin(Source::Shortcuts);
        let saved = self.edited_settings();
        if let Err(error) = saved.validate() {
            self.alerts
                .raise(Source::SettingsSave, format!("{error:#}"));
            return false;
        }
        if let Err(error) = self.configure_shortcuts(&saved.keybinds, &saved.whisper) {
            self.alerts.raise(Source::Shortcuts, format!("{error:#}"));
            return false;
        }
        self.keybinds = saved.keybinds.clone();
        match self.write_settings_now(&saved) {
            Ok(()) => {
                self.apply_settings(saved);
                self.settings_unwritten = false;
                self.alerts.recover(Source::SettingsSave);
                self.alerts.recover(Source::SettingsLoad);
                true
            }
            Err(error) => {
                self.alerts.raise(
                    Source::SettingsSave,
                    format!("Shortcuts applied for this session, but settings could not be saved: {error:#}"),
                );
                false
            }
        }
    }

    /// Applies the shortcuts as recorded and stores only them.
    fn save_keybinds(&mut self) {
        self.alerts.begin(Source::Shortcuts);
        let keys = self.keybind_draft.trimmed();
        let whisper = self.whisper.clone();
        if let Err(error) = keys
            .parse_with(&whisper)
            .and_then(|_| self.configure_shortcuts(&keys, &whisper))
        {
            self.alerts.raise(Source::Shortcuts, format!("{error:#}"));
            return;
        }
        self.keybinds = keys.clone();
        self.save_preference(
            |saved| saved.keybinds = keys,
            "That shortcut applies for now but was not saved",
        );
    }

    fn configure_shortcuts(
        &mut self,
        keys: &shortcuts::Keybinds,
        whisper: &whisper::Settings,
    ) -> anyhow::Result<()> {
        if !shortcuts::supported() {
            self.shortcut_error =
                Some("Global shortcuts need X11; native Wayland is not supported.".into());
        }
        if let Some(shortcuts) = &mut self.shortcuts
            && shortcuts::supported()
        {
            if let Err(error) = shortcuts.configure(keys, whisper) {
                if !shortcuts.is_active() {
                    self.shortcut_error = Some(format!("{error:#}"));
                }
                return Err(error);
            }
            self.shortcut_error = None;
            self.alerts.recover(Source::Shortcuts);
            self.report_taken_shortcuts(keys);
        }
        Ok(())
    }

    /// Has the push-to-talk key listened for while it is how you talk, and left alone otherwise.
    fn sync_push_to_talk(&mut self) {
        let used = self.transmission.mode == transmission::Mode::PushToTalk;
        let Some(shortcuts) = &mut self.shortcuts else {
            return;
        };
        match shortcuts.set_ptt_used(used) {
            Ok(false) => {}
            Ok(true) => {
                let keys = self.keybinds.clone();
                self.report_taken_shortcuts(&keys);
            }
            Err(error) => self.alerts.raise(Source::Shortcuts, format!("{error:#}")),
        }
    }

    /// Says which shortcuts another app holds, or clears that once none is.
    fn report_taken_shortcuts(&mut self, keys: &shortcuts::Keybinds) {
        let taken = self
            .shortcuts
            .as_ref()
            .map(shortcuts::Shortcuts::taken)
            .unwrap_or_default();
        self.taken_shortcuts = taken.clone();
        if taken.is_empty() {
            self.alerts.recover(Source::Shortcuts);
            return;
        }
        let one = taken.len() == 1;
        let shortcuts: Vec<String> = taken
            .iter()
            .map(|binding| match binding {
                shortcuts::Binding::Whisper(_) => keyboard::in_words(&self.whisper_key(*binding)),
                _ => keyboard::in_words(keys.get(*binding)),
            })
            .collect();
        let actions: Vec<String> = taken
            .iter()
            .map(|binding| {
                match binding {
                    shortcuts::Binding::Mute => "mute",
                    shortcuts::Binding::Deafen => "deafen",
                    shortcuts::Binding::PushToTalk => "push-to-talk",
                    shortcuts::Binding::Whisper(whisper::Key::List(_)) => "whisper list",
                    shortcuts::Binding::Whisper(whisper::Key::Reply) => "whisper back",
                }
                .to_owned()
            })
            .collect();
        self.alerts.begin(Source::Shortcuts);
        self.alerts.raise(
            Source::Shortcuts,
            format!(
                "Another app is using {}, so the {} {} off. Flexspeak takes {} as soon as {} free.",
                spoken_list(&shortcuts),
                spoken_list(&actions),
                if one { "shortcut is" } else { "shortcuts are" },
                if one { "it" } else { "them" },
                if one { "it's" } else { "they're" },
            ),
        );
    }

    fn start(&mut self, loopback: bool) -> Task {
        // A microphone test is exclusive with server connections, in both directions.
        if (loopback && !self.idle())
            || (!loopback && self.loopback && !self.idle())
            || self.permissions.pending.is_some()
            || (!loopback && self.onboarding.is_some())
        {
            return Task::none();
        }
        if self.transmission.mode == transmission::Mode::PushToTalk
            && (!shortcuts::supported()
                || !self
                    .shortcuts
                    .as_ref()
                    .is_some_and(shortcuts::Shortcuts::has_ptt))
        {
            self.alerts.raise(
                Source::Shortcuts,
                if shortcuts::supported() {
                    "Push-to-talk needs a working global shortcut. Set one in Settings, or choose another transmission mode."
                } else {
                    "Push-to-talk needs a global shortcut, which native Wayland doesn't allow. Choose another transmission mode."
                },
            );
            return Task::none();
        }
        if self.transmission.mode == transmission::Mode::VoiceActivation
            && !audio_processing::AVAILABLE
        {
            self.alerts.raise(Source::Audio, "Speech detection is available on Mac and Windows. Choose continuous transmission or push-to-talk.");
            return Task::none();
        }
        let (Some(input), Some(output)) = (self.input.clone(), self.output.clone()) else {
            self.alerts.raise(
                Source::Audio,
                "Choose an available microphone and playback device first.",
            );
            return Task::none();
        };
        let address = self.address.trim().to_owned();
        let saved = self
            .servers
            .iter()
            .find(|server| server.address.trim() == address);
        let nickname = saved
            .map_or(self.nickname.trim(), |server| self.nickname_on(server))
            .to_owned();
        if !loopback && (address.is_empty() || nickname.is_empty()) {
            self.raise_active(Source::Connection, "Enter a server address and nickname.");
            return Task::none();
        }
        let name = saved.map(|server| server.name.clone()).unwrap_or_default();
        let known_as = saved.map(|server| server.own_name.clone());
        // Never another in its place: to the server you would be someone else.
        let chosen = saved.filter(|server| !loopback && !server.identity.is_empty());
        let identity = match chosen
            .map(|server| self.identities.load(&server.identity))
            .transpose()
        {
            Ok(identity) => identity,
            Err(error) => {
                self.alerts.raise_refused_at(
                    &address,
                    chosen.map(|server| server.title().to_owned()),
                    Source::Connection,
                    "The identity chosen for this server isn't on this computer. Choose another \
                     in the server's settings.",
                    &format!("{error:#}"),
                    false,
                );
                return Task::none();
            }
        };
        let key = identity.as_ref().map(|identity| identity.key().to_pub());
        let id = hub::SessionId(self.next_session);
        self.next_session += 1;
        let surfaces = self.home.streaming.surfaces.clone();
        let visible = self.home.streaming.visible.clone();
        let config = client::Config {
            id,
            listening: self.listening.clone(),
            hub: self.hub.clone(),
            playback_volume: self.playback_volume.clone(),
            audio_processing: self.audio_processing,
            transmission: self.transmission,
            ptt: self.ptt.clone(),
            whisper: self.whisper_shared.clone(),
            channel_health_visible: self.channel_health_visible.clone(),
            subscribe_all: self.subscribe_all.clone(),
            hide_system_clients: self.hide_system_clients.clone(),
            streaming_visible: visible.clone(),
            video_surfaces: surfaces.clone(),
            address: address.clone(),
            nickname: nickname.clone(),
            password: self.password.clone(),
            identity,
            channel: if loopback {
                None
            } else {
                self.arrive_in.take()
            },
            unattended: self.unattended && !loopback,
            input,
            output,
        };
        if self.idle() {
            self.ptt.store(false, Ordering::Release);
        }
        self.alerts.begin(Source::Audio);
        self.alerts.begin(Source::Worker);
        match client::start(config, loopback) {
            Ok((sender, events)) => {
                // The log's other lines have the number alone.
                tracing::info!(
                    target: "flexspeak::connection",
                    session = id.0,
                    address = address.as_str(),
                    own_identity = key.is_none(),
                    "connecting"
                );
                let mut session =
                    ServerSession::new(id, name, address, self.password.clone(), surfaces, visible);
                session.session = Some(sender);
                session.known_as = known_as.unwrap_or_default();
                session.nickname = nickname;
                session.identity = key;
                session.controls_pending = !loopback;
                session.status = if loopback {
                    "Opening local microphone test…"
                } else {
                    "Connecting…"
                }
                .into();
                // With a server on screen, it stays there until this one has connected.
                session.activate_on_connect = self.active.is_some();
                self.loopback = loopback;
                session.streaming.sharing.apply(self.share_defaults);
                apply_stream_view(&mut session.streaming, self.stream_view);
                self.sessions.push(session);
                if self.active.is_none() {
                    self.activate(Some(id));
                }
                Task::Events(id, events)
            }
            Err(error) => {
                self.alerts.raise(
                    Source::Audio,
                    format!("Cannot start audio worker: {error:#}"),
                );
                Task::none()
            }
        }
    }

    fn update(&mut self, message: Message) -> Task {
        // The nickname field keeps its text when it loses the keyboard.
        if !self.ui.nickname.focused && self.nickname_edited() && self.nickname_error.is_none() {
            self.commit_nickname();
        }
        let session = self.monster.session.clone();
        let cans = self.monster.cans.len();
        trace_message(&message);
        let mut task = self.update_inner(message);
        if self.reveal_unseen() {
            task = Task::batch([task, self.finish_reveal()]);
        }
        // A can added, or the collection arriving, moves when the level falls low.
        if self.monster.cans.len() != cans {
            self.watch_caffeine();
        }
        // Whatever the message added to a conversation goes to the history on disk.
        self.chat_persist();
        // Signing in or out of the collection server starts or stops settings sync.
        if self.monster.session != session {
            // A question about the account that was signed in.
            self.ui.account_delete = false;
            // Other people's levels belong to the account that asked for them.
            self.levels.clear();
            let now = Instant::now();
            // So do the server its backend keeps channel history for, and what was on its way
            // there; each channel is read again for the account signed in.
            self.chat_server.reset();
            for session in &mut self.sessions {
                session.share.set(false, 0, now);
            }
            let sync = if self.monster.session.is_some() {
                self.with_settings_sync(|sync, ctx| sync.signed_in(now, ctx))
            } else {
                self.with_settings_sync(|sync, _| sync.signed_out())
            };
            return Task::batch([task, sync]);
        }
        task
    }

    fn update_inner(&mut self, message: Message) -> Task {
        let _trace = profiler::scope(profiler::Category::Ui, "ui.update");
        match message {
            Message::SetupNext => {
                self.end_recording();
                if !self.idle() || self.permissions.pending.is_some() {
                    return Task::none();
                }
                if let Some(step) = self.onboarding {
                    if let Err(error) = step.validate(&self.nickname, &self.address) {
                        self.onboarding_error = Some(error.into());
                        return Task::none();
                    }
                    self.onboarding_error = None;
                    if step == onboarding::Step::Server
                        && let Ok(address) = onboarding::normalize_address(&self.address)
                    {
                        self.address = address;
                    }
                    // A build without a backend has no account step.
                    let next = step
                        .next()
                        .filter(|next| *next != onboarding::Step::Account || self.monster.online());
                    match next {
                        // Setup is saved on the way in, so leaving the account step, signed in
                        // or not, only closes setup.
                        Some(onboarding::Step::Account) => {
                            if self.save_setup() {
                                self.show_setup_step(onboarding::Step::Account, true);
                                return self.connect_backend();
                            }
                        }
                        Some(next) => self.show_setup_step(next, true),
                        None if step == onboarding::Step::Account => self.close_setup(),
                        None => {
                            if self.save_setup() {
                                self.close_setup();
                            }
                        }
                    }
                }
            }
            Message::ImportTs6 => {
                let Some(path) = self.ts6_path.clone() else {
                    // Only TeamSpeak 3 is here, which has these two to bring over.
                    return Task::batch([self.import_identities(None), self.read_contacts()]);
                };
                match ts6_import::read(&path) {
                    Ok(imported) => {
                        self.apply_ts6(&imported);
                        self.ts6 = Some(imported);
                        self.onboarding_error = None;
                        return Task::batch([self.import_identities(None), self.read_contacts()]);
                    }
                    // TeamSpeak's format isn't documented, so this can happen after its updates.
                    Err(_) => {
                        self.onboarding_error = Some(
                            "Couldn't read your TeamSpeak 6 settings. You can set things up here instead."
                                .into(),
                        );
                    }
                }
            }
            Message::DropTs6Server(address) => {
                if let Some(imported) = &mut self.ts6 {
                    imported.servers.retain(|server| *server != address);
                }
            }
            Message::SetupBack => {
                self.end_recording();
                if self.idle()
                    && self.permissions.pending.is_none()
                    && let Some(previous) = self.onboarding.and_then(onboarding::Step::previous)
                {
                    self.onboarding_error = None;
                    self.show_setup_step(previous, false);
                }
            }
            Message::RequestPermission(kind) => {
                if self.idle() && self.permissions.pending.is_none() {
                    self.permissions.pending = Some(kind);
                    self.permissions.messages[kind.index()] =
                        Some("Waiting for the operating system…".into());
                    return Task::perform(
                        permissions::request(kind, self.output.clone()),
                        move |result| {
                            Message::PermissionDone(
                                kind,
                                result.map_err(|error| format!("{error:#}")),
                            )
                        },
                    );
                }
            }
            Message::PermissionDone(kind, result) => {
                if self.permissions.pending == Some(kind) {
                    self.permissions.pending = None;
                    self.permissions.messages[kind.index()] = Some(match result {
                        Ok(message) => message,
                        Err(error) => error,
                    });
                    self.permissions.refresh();
                }
            }
            Message::OpenPermissionSettings(kind) => {
                if self.permissions.pending.is_none() && self.idle() {
                    self.permissions.pending = Some(kind);
                    return Task::perform(
                        async move {
                            tokio::task::spawn_blocking(move || permissions::open_settings(kind))
                                .await
                                .map_err(|error| error.to_string())?
                                .map(|_| {
                                    "Privacy settings opened. Return here after reviewing access."
                                        .to_string()
                                })
                                .map_err(|error| error.to_string())
                        },
                        move |result| Message::PermissionDone(kind, result),
                    );
                }
            }
            Message::DismissAlert(id) => self.alerts.dismiss(id),
            Message::Shortcut(action) => match action {
                shortcuts::Action::Mute => return self.update(Message::Mute),
                shortcuts::Action::Deafen => return self.update(Message::Deafen),
                shortcuts::Action::PushToTalk(_) => {}
                shortcuts::Action::Whisper(key, pressed) => self.whisper_shortcut(key, pressed),
            },
            Message::PlaybackVolume(percent) => {
                self.playback_volume.set_percent(percent);
                // Saved as Settings closes or the app quits, not at every step of the slider.
                self.audio_unsaved = true;
            }
            Message::AudioProcessing(options) => {
                // Without WebRTC only strong suppression runs; refuse to turn the rest on. A
                // file from another computer may have it on, which stays for that computer.
                let suppression = options.suppression();
                let kept = suppression.available()
                    && options == self.audio_processing.with_suppression(suppression);
                if kept || options.for_session(false) == options {
                    self.audio_processing = options;
                    self.save_audio();
                }
            }
            Message::Transmission(settings) => {
                if settings.validate().is_ok() {
                    let mode_changed = settings.mode != self.transmission.mode;
                    self.transmission = settings;
                    if mode_changed {
                        self.save_audio();
                    } else {
                        // A slider: the running audio follows it, the file waits for the end.
                        self.audio_unsaved = true;
                        self.retune_audio();
                    }
                }
            }
            Message::RecordShortcut(binding) => {
                // The keys are handed back meanwhile, so one held now would never be let go.
                self.stop_whisper();
                if self.key_capture.is_none()
                    && let Some(shortcuts) = &mut self.shortcuts
                {
                    shortcuts.suspend();
                }
                self.key_capture = Some(KeyCapture {
                    binding,
                    error: None,
                });
                self.ui.key_capture.focused = true;
                self.settings_message = None;
            }
            Message::CancelRecording => self.end_recording(),
            Message::ExtraModifiers(on) => {
                self.end_recording();
                self.keybind_draft.extra_modifiers = on;
                self.save_keybinds();
            }
            Message::Whisper(msg) => return self.update_whisper(msg),
            Message::Contacts(msg) => return self.update_contacts(msg),
            Message::Recorded(recorded) => {
                let Some(capture) = &mut self.key_capture else {
                    return Task::none();
                };
                let binding = capture.binding;
                let shortcut = match recorded {
                    shortcuts::Recorded::Ignored => return Task::none(),
                    shortcuts::Recorded::Cancel => {
                        self.end_recording();
                        return Task::none();
                    }
                    shortcuts::Recorded::Unusable => {
                        capture.error = Some("This key can't be a shortcut. Press another.".into());
                        return Task::none();
                    }
                    // Any shortcut may be left unset.
                    shortcuts::Recorded::Clear => String::new(),
                    shortcuts::Recorded::Shortcut(shortcut) => shortcut,
                };
                if matches!(binding, shortcuts::Binding::Whisper(_)) {
                    self.whisper_recorded(binding, shortcut);
                    return Task::none();
                }
                let next = self.keybind_draft.with(binding, shortcut);
                if let Err(error) = next.parse_with(&self.whisper) {
                    capture.error = Some(format!("{error:#}"));
                    return Task::none();
                }
                self.keybind_draft = next;
                self.end_recording();
                // Setup saves everything together at its last step.
                if self.onboarding.is_none() {
                    self.save_keybinds();
                }
            }
            Message::ReloadSettings => {
                if self.idle()
                    && let Some(path) = self.settings_path.clone()
                {
                    self.alerts.begin(Source::SettingsLoad);
                    if let Some(writer) = &self.settings_writer {
                        writer.settle(settings_writer::FINISH_LIMIT);
                    }
                    match settings::load(&path) {
                        Ok(Some(saved)) => {
                            match self.configure_shortcuts(&saved.keybinds, &saved.whisper) {
                                Ok(()) => {
                                    self.apply_settings(saved);
                                    if self.problem_reports != Some(true) {
                                        self.reports_chosen(false);
                                    }
                                    self.alerts.recover(Source::SettingsLoad);
                                    self.settings_message = Some("Settings reloaded".into());
                                }
                                Err(error) => {
                                    self.alerts.raise(Source::Shortcuts, format!("{error:#}"))
                                }
                            }
                        }
                        Ok(None) => self.begin_setup(),
                        Err(error) => self
                            .alerts
                            .raise(Source::SettingsLoad, format!("{error:#}")),
                    }
                }
            }
            Message::CopyErrorLog => return Task::Copy(self.alerts.history_text()),
            Message::ClearErrorLog => self.alerts.clear_history(),
            Message::SettingsWritten(result) => {
                self.settings_unwritten = result.is_err();
                match result {
                    Ok(()) => self.alerts.recover(Source::SettingsSave),
                    Err(problem) => self.alerts.raise(Source::SettingsSave, problem),
                }
            }
            Message::CopySettingsPath => {
                if let Some(path) = &self.settings_path {
                    return Task::Copy(path.display().to_string());
                }
            }
            Message::ShowTab(tab) => {
                if self.onboarding.is_some() {
                    return Task::none();
                }
                if tab != Tab::Statistics && self.server().expanded_client.is_some() {
                    self.select_client(None);
                }
                let mut task = Task::none();
                self.save_caffeine();
                if tab == Tab::Monster {
                    self.monster
                        .open(collection_home(self.settings_path.as_deref()));
                    task = self.connect_backend();
                }
                self.tab = tab;
                self.chat_seen();
                self.sync_page_visibility();
                self.refresh_visible_permissions();
                return task;
            }
            Message::OpenSettings(page) => {
                if self.onboarding.is_none() {
                    self.open_settings(page);
                    if page == SettingsPage::Account {
                        return self.connect_backend();
                    }
                }
            }
            Message::WhatIsSent => return Task::OpenUrl(WHAT_IS_SENT.into()),
            Message::CloseSettings => self.close_settings(),
            Message::MonsterSearch(query) => self.monster.query = query,
            Message::MonsterAlbumSearch(query) => self.ui.monster.album_query = query,
            Message::MonsterLook(look) => self.ui.monster.look(look),
            Message::MonsterConfirm(flavour) => {
                // Nothing is asked while a can is being added or opened.
                let busy = self.monster.reveal.is_some() || self.monster.adding;
                self.monster.confirming = flavour.filter(|_| !busy);
            }
            Message::MonsterAdd(flavour) => {
                self.monster.confirming = None;
                self.ui.monster.offered = None;
                // A can tapped while another is being opened waits for it to finish.
                if self.monster.reveal.is_some() {
                    return Task::none();
                }
                if self.monster.online() {
                    let effects = self.monster.add_online(flavour);
                    return self.monster_effects(effects);
                }
                self.monster.add(flavour, chrono::Utc::now().timestamp());
                return self.after_submit();
            }
            Message::MonsterRevealTick => {
                if self.monster.reveal.is_none() {
                    return Task::none();
                }
                if self.monster.advance_reveal().is_none() {
                    // The last of the sound rings on over the page as it comes back.
                    return self.announce_card();
                }
            }
            Message::MonsterRevealSkip => {
                if self.monster.reveal.is_none() {
                    return Task::none();
                }
                match self.monster.skip_reveal() {
                    Some(_) => self.sound_reveal(),
                    None => return self.finish_reveal(),
                }
            }
            Message::MonsterReplay(identity) => {
                let free = self.monster.reveal.is_none() && !self.monster.adding;
                if free && self.opening_shows(&identity) {
                    self.ui.monster.viewing = None;
                    self.begin_reveal(identity, true);
                }
            }
            Message::UnboxTick => {
                let now = Instant::now();
                let mut lit = false;
                for session in self
                    .sessions
                    .iter_mut()
                    .chain(std::iter::once(&mut self.home))
                {
                    session
                        .unboxed
                        .retain(|_, row| row.glow(now - row.at).is_some());
                    lit |= !session.unboxed.is_empty();
                }
                self.unbox_ticking = lit;
                if lit {
                    return Self::unbox_tick();
                }
            }
            Message::MonsterSelect(code) => {
                self.monster.selected = Some(code);
                self.ui.monster.viewing = None;
                self.ui.monster.show_stage = true;
            }
            Message::MonsterMore => self.monster.shown += monster::PAGE,
            Message::MonsterShow(section) => {
                self.ui.monster.leave();
                self.monster.shown = monster::PAGE;
                let effects = self.monster.show(section);
                return self.monster_effects(effects);
            }
            Message::Monster(action) => {
                self.ui.monster.leave();
                let entering = matches!(action, monster::Action::SendCode(_));
                let renaming = matches!(action, monster::Action::Rename);
                let effects = self.monster.act(action);
                if entering && !effects.is_empty() {
                    self.ui.monster_login_code.replace_text("");
                }
                if renaming {
                    self.offer_username();
                    // The step is in Settings, wherever it was asked for.
                    if self.settings_page != Some(SettingsPage::Account) {
                        self.open_settings(SettingsPage::Account);
                    }
                }
                return self.monster_effects(effects);
            }
            Message::MonsterAnswer(answer) => {
                let added = matches!(answer, monster::Answer::Added(Ok(_)));
                let deleted =
                    self.monster.deleting && matches!(answer, monster::Answer::Deleted(Ok(())));
                let naming = matches!(self.monster.gate, Some(monster::Gate::Name { .. }));
                let effects = self.monster.answer(answer);
                if !naming {
                    self.offer_username();
                }
                let task = self.monster_effects(effects);
                if deleted {
                    if let Some(settings) = &self.settings_path {
                        self.monster.put_local_away(settings);
                    }
                    if !self.recap.account_deleted() {
                        self.usage_data_not_deleted();
                    }
                }
                if added {
                    return Task::batch([task, self.after_submit()]);
                }
                return task;
            }
            Message::MonsterRanking(ranking) => {
                let effects = self.monster.rank(ranking);
                return self.monster_effects(effects);
            }
            Message::MonsterHidden(hidden) => {
                let effects = self.monster.hide(hidden);
                return self.monster_effects(effects);
            }
            Message::MonsterWarm => {
                if self.onboarding.is_some() {
                    return Task::none();
                }
                let effects = if self.monster.online() {
                    self.monster.warm()
                } else {
                    // Only a collection already kept: launch never makes the file.
                    if let Some(path) = collection_home(self.settings_path.as_deref())
                        && monster::path(path).exists()
                    {
                        self.monster.read(Some(path));
                    }
                    Vec::new()
                };
                self.watch_caffeine();
                return self.monster_effects(effects);
            }
            Message::CaffeineOptionsOpen(open) => {
                self.ui.caffeine_options = open;
                self.save_caffeine();
            }
            Message::CaffeineOptions(options) => {
                if !options.beside_names {
                    self.levels.clear();
                }
                // The mark is saved as its options fold away or the app quits, not at every
                // step of the slider; a switch is saved at once.
                let slid = settings::Caffeine {
                    low_mg: self.caffeine.low_mg,
                    ..options
                } == self.caffeine;
                self.caffeine = options;
                self.caffeine_unsaved = true;
                self.watch_caffeine();
                if !slid {
                    self.save_caffeine();
                }
            }
            Message::CaffeineWeight(weight) => {
                // As with the mark: a drag is saved once its options fold away or the app
                // quits, and the switch at once.
                let switched = weight.is_some() != self.caffeine_weight.is_some();
                self.caffeine_weight = weight.map(|kg| {
                    kg.clamp(
                        *monster::CAFFEINE_WEIGHT_RANGE.start(),
                        *monster::CAFFEINE_WEIGHT_RANGE.end(),
                    )
                });
                self.caffeine_unsaved = true;
                self.watch_caffeine();
                if switched {
                    self.save_caffeine();
                }
            }
            Message::CaffeineLow => {
                let was_due = self.caffeine_low_at.is_some();
                self.watch_caffeine();
                // Still above it (the clock was set back): the new time stands.
                if was_due && self.caffeine_low_at.is_none() && self.caffeine.low_notice {
                    self.caffeine_low = true;
                    tracing::info!(
                        target: "flexspeak::monster",
                        under_mg = self.caffeine.low(),
                        "caffeine low"
                    );
                    self.background_attention(
                        None,
                        Some(Toast {
                            title: "Caffeine running dangerously low".into(),
                            body: format!(
                                "You're under {} mg. Time for a can?",
                                self.caffeine.low()
                            ),
                            about: notify::About::Caffeine,
                        }),
                    );
                }
            }
            Message::CaffeineLowClose(add) => {
                self.caffeine_low = false;
                if add {
                    return self.update(Message::ShowTab(Tab::Monster));
                }
            }
            Message::CaffeineAsk(query) => return self.ask_levels(query),
            Message::CaffeineLevels(result) => {
                if let Err(problem) = &result
                    && problem.error == backend_api::problem::SIGNED_OUT
                {
                    self.levels.answer(result);
                    let effects = self.monster.session_ended();
                    return self.monster_effects(effects);
                }
                self.levels.answer(result);
            }
            Message::MonsterSignInTyped => {
                self.monster.gate_problem = None;
                if let Some(monster::Gate::Code { wrong, resent, .. }) = &mut self.monster.gate {
                    *wrong = false;
                    *resent = false;
                }
            }
            Message::SettingsSyncChoice(choice) => {
                let now = Instant::now();
                return self.with_settings_sync(|sync, ctx| sync.choose(choice, now, ctx));
            }
            Message::SettingsSyncAnswer(answer) => {
                let now = Instant::now();
                return self.with_settings_sync(|sync, ctx| sync.answer(now, answer, ctx));
            }
            Message::DataNoticeOk => self.data_notice_ok(),
            Message::RecapCount(on) => self.set_usage_data(on),
            Message::RecapDeleteAsk(open) => self.ui.recap_delete = open,
            Message::RecapDelete => {
                self.ui.recap_delete = false;
                if !self.recap.delete() {
                    self.usage_data_not_deleted();
                }
            }
            Message::RecapAnswer(generation, answer) => {
                return self.recap_answered(generation, answer);
            }
            Message::ProblemReports(on) => self.set_problem_reports(on),
            Message::ReportsSent(outcome) => self.reports.sent(outcome, Instant::now()),
            Message::AccountDeleteAsk(open) => {
                // Too late to put it away once it is under way.
                if !self.monster.deleting {
                    self.ui.account_delete = open;
                    self.monster.account_problem = None;
                }
            }
            Message::ChatServerAnswer(generation, answer) => {
                if self.chat_server.answer(generation, answer, Instant::now()) {
                    let effects = self.monster.session_ended();
                    return self.monster_effects(effects);
                }
            }
            Message::ChatShareAnswer(id, generation, answer) => {
                return self.chat_share_answer(id, generation, answer);
            }
            Message::ChatFiles(paths) => return self.chat_stage_files(paths),
            Message::ChatImage(png) => return self.chat_stage_image(png),
            Message::ChatStagedPicture(id, file, picture) => {
                if let (Some(session), Some(picture)) = (self.session_mut(id), picture) {
                    session.staged.thumbnail(file, picture);
                }
            }
            Message::ChatUnstage(file) => {
                let session = self.server_mut();
                session.chat.unstage(file);
                session.staged.take(file);
            }
            Message::ChatFolderCount(id, file, count) => {
                if let Some(session) = self.session_mut(id) {
                    session.staged.counted(file, count, false);
                }
            }
            Message::ChatFolderCounted(id, file, count) => {
                self.chat_folder_counted(id, file, count);
            }
            Message::ChatFolderZipping(id, file, done) => {
                if let Some(session) = self.session_mut(id) {
                    session.files.zipping(file, done);
                }
            }
            Message::ChatFolderZipped(id, file, zipped) => {
                return self.chat_folder_zipped(id, file, zipped);
            }
            Message::ChatUnstageAll => {
                let session = self.server_mut();
                for file in std::mem::take(&mut session.chat.attached) {
                    session.staged.take(file);
                }
            }
            Message::ChatPickFiles => {
                if self.server().files_ready {
                    return Task::PickFiles;
                }
            }
            Message::ChatFileRoom(id, file, answer) => {
                return self.chat_file_room(id, file, answer);
            }
            Message::ChatFileProgress(id, file, sent, speed) => {
                if let Some(session) = self.session_mut(id) {
                    session.files.progress(file, sent, speed);
                }
            }
            Message::ChatFileSent(id, file, result) => {
                return self.chat_file_sent(id, file, result);
            }
            Message::ChatFileCancel(file) => {
                if let Some(id) = self.active {
                    let give_up = self.server_mut().files.cancel(file);
                    let next = self.chat_files_next(id);
                    return match give_up {
                        Some(effect) => Task::batch([self.chat_file_effect(id, effect), next]),
                        None => next,
                    };
                }
            }
            Message::ChatFileRoomReturned => {}
            Message::ChatFileRetry(file) => {
                if let Some(id) = self.active {
                    self.server_mut().files.retry(file);
                    return self.chat_files_next(id);
                }
            }
            Message::ChatFileCopy(file) => {
                let files = self.server().files.files();
                if let Some(link) = files
                    .iter()
                    .find(|out| out.id == file)
                    .and_then(|out| out.link())
                {
                    return Task::Copy(link.to_owned());
                }
            }
            Message::ChatPreviewSeen(shared) => {
                let jobs = self.previews.seen(&shared, Instant::now());
                return self.chat_preview_jobs(jobs);
            }
            Message::ChatPreviewFetched(token, result) => {
                if let Err(failure) = &result {
                    tracing::debug!(target: "flexspeak::chat", ?failure, "A chat file's preview didn't load");
                }
                let jobs = self.previews.fetched(&token, result, Instant::now());
                return self.chat_preview_jobs(jobs);
            }
            Message::ChatPreviewOpen(token) => {
                if self.previews.open(&token) && !self.previews.offline {
                    return Task::perform(
                        chat_preview::fetch_full(token.clone()),
                        move |picture| Message::ChatPreviewFull(token, picture),
                    );
                }
            }
            Message::ChatPreviewFull(token, picture) => self.previews.full(&token, picture),
            Message::ChatPreviewClose => self.previews.close(),
            Message::ChatPreviewExpand(token) => self.previews.toggle(&token),
            Message::ChatPreviewCopy(token) => {
                if let Some(chat_preview::Preview::Ready(ready)) = self.previews.preview(&token)
                    && let chat_preview::Shown::Text { text, .. } = &ready.body
                {
                    return Task::Copy(text.clone());
                }
            }
            Message::ChatFileLink(link) => {
                // Only Files' own pages, as the cards link.
                if link.starts_with(&format!("{}/", chat_preview::ORIGIN)) {
                    return Task::OpenUrl(link);
                }
            }
            Message::ChatDownload(shared) => {
                if self.previews.download(&shared) && !self.previews.offline {
                    let token = shared.token;
                    return Task::perform(chat_preview::open(token.clone()), move |grant| {
                        Message::ChatDownloadOpened(token, grant)
                    });
                }
            }
            Message::ChatDownloadOpened(token, grant) => {
                if let Some(name) = self.previews.opened(&token, grant) {
                    return Task::SaveChatFile { token, name };
                }
            }
            Message::ChatDownloadTo(token, path) => {
                if let Some(path) = path.clone()
                    && let Some((grant, stop)) = self.previews.save_to(&token, Some(path.clone()))
                {
                    return Task::stream(move |emit| {
                        let progress = |got: u64, total: u64| {
                            emit(Message::ChatDownloadProgress(token.clone(), got, total));
                        };
                        let saved = updater::block_on(async {
                            Ok(chat_preview::save(&token, grant, &path, &stop, &progress).await)
                        });
                        Message::ChatDownloaded(
                            token,
                            saved.unwrap_or_else(|why| Err(chat_preview::Failure::Broken(why))),
                        )
                    });
                }
                if path.is_none() {
                    let _ = self.previews.save_to(&token, None);
                }
            }
            Message::ChatDownloadProgress(token, got, total) => {
                self.previews.progress(&token, got, total);
            }
            Message::ChatDownloaded(token, result) => {
                if let Err(failure) = &result {
                    tracing::info!(target: "flexspeak::chat", ?failure, "A chat file's download failed");
                }
                let jobs = self.previews.saved(&token, result, Instant::now());
                return self.chat_preview_jobs(jobs);
            }
            Message::ChatDownloadStop(token) => self.previews.stop(&token),
            Message::ChatDownloadReveal(token) => {
                if let Some(path) = self
                    .previews
                    .download_of(&token)
                    .and_then(|download| download.path.clone())
                {
                    return Task::Reveal(path);
                }
            }
            Message::SettingsSearch(query) => {
                if self.settings_page.is_some() {
                    self.settings_query = query;
                    self.ui.settings_pick = 0;
                    self.ui.settings_target = None;
                }
            }
            Message::SettingsTargetSeen(jump) => {
                if matches!(self.ui.settings_target, Some((_, current)) if current == jump) {
                    self.ui.settings_target = None;
                }
            }
            Message::RefreshStreams => {
                self.begin_alert(Source::StreamDiscovery);
                self.command(client::Command::RefreshStreams);
            }
            Message::WatchStream(id) => {
                if self.live() && self.tab == Tab::Home {
                    // Your own Watch takes over from a try that is still to come.
                    self.server_mut().watch_retries.remove(&id);
                    self.begin_alert(Source::StreamWatch);
                    self.begin_alert(Source::StreamFrame);
                    let session = self.server_mut();
                    session.streaming.unhide(&id);
                    session.streaming.unfold();
                    if session.rewatch_over(Instant::now()) {
                        session.streaming.settle();
                    }
                    // Also once full screen gives the stage back.
                    if let Some(before) = &mut self.ui.fullscreen {
                        before.others_hidden = false;
                    }
                    self.command(client::Command::WatchStream(id));
                }
            }
            Message::StopWatching(id) => {
                // A try that is still to come must not undo your own Stop.
                let retries = &mut self.server_mut().watch_retries;
                match &id {
                    Some(id) => {
                        retries.remove(id);
                    }
                    None => retries.clear(),
                }
                if self.command(client::Command::StopWatching(id.clone())) {
                    match id {
                        Some(id) => self.server_mut().streaming.forget(&id),
                        None => self.server_mut().streaming.clear_picture(),
                    }
                }
            }
            Message::FocusStream(id) => {
                self.server_mut().streaming.focus(&id);
                self.keep_arrangement();
            }
            Message::HideOtherStreams(hidden) => {
                self.server_mut().streaming.others_hidden = hidden;
                self.keep_arrangement();
            }
            Message::ShowOthers => {
                // Hidden together, or else one by one until none was left.
                let together = ui::others(self) > 0;
                let streaming = &mut self.server_mut().streaming;
                streaming.others_hidden = false;
                if !together {
                    streaming.unhide_all();
                }
                self.keep_arrangement();
            }
            // It plays on, as the others do when they are hidden together. The bar it was
            // hidden from goes with it.
            Message::HideStream(id) => {
                self.server_mut().streaming.hide(&id);
                self.ui.stream_hover.take_if(|hovered| *hovered == id);
            }
            Message::ShowStream(id) => {
                let streaming = &mut self.server_mut().streaming;
                match id {
                    Some(id) => streaming.unhide(&id),
                    None => streaming.unhide_all(),
                }
                // From a stream alone on the stage: there it is to be seen.
                streaming.others_hidden = false;
                self.keep_arrangement();
            }
            // One stream takes the whole screen with the others tucked away; leaving puts
            // everything back as it was.
            Message::StreamAlone(id) => {
                if ui::fullscreen_allowed(self) && self.server().streaming.watching(&id).is_some() {
                    let before = self.server().streaming.arrangement();
                    self.ui.fullscreen.get_or_insert(before);
                    let streaming = &mut self.server_mut().streaming;
                    streaming.settle();
                    streaming.focus(&id);
                    streaming.others_hidden = true;
                }
            }
            // The whole stage takes the screen as it is, every stream where it was.
            Message::StreamsFullscreen => {
                if ui::fullscreen_allowed(self) {
                    let before = self.server().streaming.arrangement();
                    self.ui.fullscreen.get_or_insert(before);
                }
            }
            Message::LeaveFullscreen => {
                if let Some(before) = self.ui.fullscreen.take() {
                    self.server_mut().streaming.arrange(before);
                }
            }
            Message::StreamLayout(None) => {
                self.server_mut().streaming.show_grid();
                self.keep_arrangement();
            }
            Message::StreamLayout(Some(strip)) => {
                // Choosing where the others go means showing them.
                self.server_mut().streaming.others_hidden = false;
                self.server_mut().streaming.strip = strip;
                self.save_stream_view();
                // Chosen by hand, so the stream stays large when you join another.
                if self.server().streaming.focused.is_none() {
                    self.server_mut().streaming.focus_any();
                }
                self.keep_arrangement();
            }
            Message::SwapStreams(from, to) => {
                self.server_mut().streaming.swap(&from, &to);
                self.keep_arrangement();
            }
            Message::StreamVolume(stream, percent) => {
                let percent = percent.min(streaming::MAX_VOLUME);
                self.server_mut().streaming.set_volume(&stream, percent);
                // Kept for this streamer by identity, so their streams start there next time.
                if let Some(uid) = self.stream_streamer(&stream) {
                    if percent == 100 {
                        self.stream_volumes.remove(&uid);
                    } else {
                        self.stream_volumes.insert(uid, percent);
                    }
                    self.stream_volumes_changed = Some(Instant::now());
                }
                // Moving the volume unmutes.
                self.remember_stream_mute(&stream);
            }
            // The mute is kept for this streamer; the saved volume stays what it was, for
            // when they are unmuted.
            Message::ToggleStreamMute(stream) => {
                self.server_mut().streaming.toggle_mute(&stream);
                self.remember_stream_mute(&stream);
            }
            // For this share only: the setting says how every stream starts.
            Message::ToggleStreamEvenOut(stream) => {
                self.server_mut().streaming.toggle_even_out(&stream);
            }
            Message::StreamMore(menu) => {
                self.ui.stream_menu = menu;
                self.ui.stream_menu_at = None;
            }
            Message::ShareMenu(menu) => {
                self.ui.share_menu = menu;
                // Cameras, screens and games come and go, so each opening looks again. What was
                // found before shows meanwhile.
                if menu == Some(ui::ShareMenu::Another) {
                    return Task::batch([
                        self.update(Message::RefreshShareSources),
                        self.update(Message::RefreshQuickSources),
                    ]);
                }
            }
            Message::ToggleStreamStats => {
                self.server_mut().streaming.show_stats = !self.server().streaming.show_stats;
                self.save_stream_view();
            }
            Message::OpenShare(key) => {
                self.leave_collection();
                if self.live() && self.tab == Tab::Home {
                    let sharing = &mut self.server_mut().streaming.sharing;
                    let shown = key.and_then(|key| sharing.share(key)).cloned();
                    if shown.is_none() && sharing.full() {
                        return Task::none();
                    }
                    sharing.editing = shown.as_ref().map(|share| share.key);
                    match shown {
                        // The dialog shows what the share runs with, to change while live.
                        Some(share) => {
                            sharing.quality = share.quality;
                            sharing.access = share.access;
                            sharing.audio = share.asks_sound();
                            let subject = self.share_subject(share.kind.as_ref());
                            self.server_mut().streaming.sharing.subject = subject;
                        }
                        None => {
                            // How the last share ended is old news in a dialog starting a new one.
                            sharing.ended.clear();
                            sharing.pick_free();
                            let chosen = sharing.selected.as_ref().map(|s| s.kind.clone());
                            let subject = self.share_subject(chosen.as_ref());
                            let defaults = self.share_defaults;
                            let sharing = &mut self.server_mut().streaming.sharing;
                            sharing.subject = subject;
                            sharing.apply(defaults);
                            // One share sending system audio is enough; a second would double it.
                            if sharing.shares.iter().any(|share| share.asks_sound()) {
                                sharing.audio = false;
                            }
                        }
                    }
                    self.server_mut().streaming.share_open = true;
                    if self.server().streaming.sharing.sources.is_empty() {
                        return self.update(Message::RefreshShareSources);
                    }
                    return self.take_share_preview();
                }
            }
            Message::CloseShare => {
                self.server_mut().streaming.share_open = false;
                self.server_mut().streaming.sharing.previews.clear();
                self.remember_share();
                self.server_mut().streaming.sharing.editing = None;
                self.ui.open = None;
                self.ui.share_group = None;
            }
            // While sharing, the quality changes at once, for viewers already watching too.
            Message::ShareQuality(quality) => {
                if quality.validate().is_ok() {
                    self.server_mut().streaming.sharing.quality = quality;
                    self.configure_share();
                }
            }
            Message::ShareResolution(resolution) => {
                let quality = streaming::publishing::Quality {
                    resolution,
                    ..self.server().streaming.sharing.quality
                };
                return self.update(Message::ShareQuality(quality));
            }
            Message::ShareFrameRate(frame_rate) => {
                let quality = streaming::publishing::Quality {
                    frame_rate,
                    ..self.server().streaming.sharing.quality
                };
                return self.update(Message::ShareQuality(quality));
            }
            Message::ShareVideoBitrate(video_kbps) => {
                let quality = streaming::publishing::Quality {
                    video_kbps,
                    ..self.server().streaming.sharing.quality
                };
                return self.update(Message::ShareQuality(quality));
            }
            Message::ShareAudioBitrate(audio_kbps) => {
                let quality = streaming::publishing::Quality {
                    audio_kbps,
                    ..self.server().streaming.sharing.quality
                };
                return self.update(Message::ShareQuality(quality));
            }
            Message::ShareStruggle(struggle) => {
                let quality = streaming::publishing::Quality {
                    struggle,
                    ..self.server().streaming.sharing.quality
                };
                return self.update(Message::ShareQuality(quality));
            }
            Message::ShareAdvanced(advanced) => self.ui.share_advanced = advanced,
            // Switching to Screen, Window or Camera picks the likely one of that kind: the main
            // screen, the game being played, the camera. Windows without a game wait for a pick.
            Message::ShareGroup(group) => {
                use streaming::publishing::{SourceGroup, default_source};
                if self.server().streaming.sharing.editing_share().is_some() {
                    return Task::none();
                }
                self.ui.share_group = Some(group);
                let sharing = &self.server().streaming.sharing;
                let kind =
                    |source: &streaming::publishing::ShareSource| SourceGroup::of(&source.kind);
                if sharing.selected.as_ref().map(kind) == Some(group) {
                    return Task::none();
                }
                let next = match group {
                    SourceGroup::Screen => default_source(&sharing.sources, &self.ui.quick_sources),
                    SourceGroup::Window => sharing
                        .sources
                        .iter()
                        .find(|source| {
                            kind(source) == SourceGroup::Window
                                && self.ui.quick_sources.iter().any(|q| q.kind == source.kind)
                        })
                        .cloned(),
                    SourceGroup::Camera => sharing
                        .sources
                        .iter()
                        .find(|source| {
                            kind(source) == SourceGroup::Camera && !sharing.in_use(source)
                        })
                        .cloned(),
                }
                // What you share already can't go live twice.
                .filter(|source| !sharing.in_use(source));
                match next {
                    Some(source) => return self.update(Message::ShareSource(source)),
                    None => {
                        self.server_mut().streaming.sharing.selected = None;
                        self.follow_share_source();
                    }
                }
            }
            Message::ShareAccess(access) => {
                if self.server().streaming.sharing.editing_share().is_none() {
                    self.server_mut().streaming.sharing.access = access;
                }
            }
            Message::RefreshShareSources => {
                if self.server().streaming.sharing.editing_share().is_none()
                    && !self.server().streaming.sharing.loading
                {
                    self.server_mut().streaming.sharing.loading = true;
                    self.server_mut().streaming.sharing.previews.clear();
                    self.begin_alert(Source::StreamPublish);
                    return Task::perform(
                        async {
                            tokio::task::spawn_blocking(streaming::share_sources)
                                .await
                                .map_err(|error| error.to_string())?
                                .map_err(|error| error.to_string())
                        },
                        Message::ShareSources,
                    );
                }
            }
            // The computer's own list, so whichever server is on screen by now can have it; that
            // it failed only concerns one that asked.
            Message::ShareSources(result) => {
                let asked = std::mem::take(&mut self.server_mut().streaming.sharing.loading);
                match result {
                    Ok(sources) => {
                        if self
                            .server()
                            .streaming
                            .sharing
                            .selected
                            .as_ref()
                            .is_some_and(|selected| !sources.contains(selected))
                        {
                            self.server_mut().streaming.sharing.selected = None;
                        }
                        // Opened to choose a window, the dialog waits for you to pick one.
                        if self.server().streaming.sharing.selected.is_none()
                            && self.ui.share_group
                                != Some(streaming::publishing::SourceGroup::Window)
                        {
                            self.server_mut().streaming.sharing.selected =
                                streaming::publishing::default_source(
                                    &sources,
                                    &self.ui.quick_sources,
                                );
                        }
                        self.server_mut().streaming.sharing.sources = sources;
                        self.server_mut().streaming.sharing.pick_free();
                        self.follow_share_source();
                        return self.take_share_preview();
                    }
                    Err(error) if asked => self.raise_active(Source::StreamPublish, error),
                    Err(_) => {}
                }
            }
            Message::ShareSource(source) => {
                let sharing = &self.server().streaming.sharing;
                if sharing.editing_share().is_none() && !sharing.in_use(&source) {
                    // A camera share starts without system sound; voice chat remains separate.
                    if source.kind.is_camera() {
                        self.server_mut().streaming.sharing.audio = false;
                    }
                    self.server_mut().streaming.sharing.selected = Some(source);
                    self.follow_share_source();
                    return self.take_share_preview();
                }
            }
            Message::SharePreview(source, still) => {
                let sharing = &mut self.server_mut().streaming.sharing;
                sharing.finish_preview(&source, still);
            }
            Message::ShareAudio(audio) => {
                // On a running share without a device the switch stays off, as the button does.
                let running = self.server().streaming.sharing.editing_share().is_some();
                let audio = audio && (!running || self.system_audio_for_running_share().is_some());
                self.server_mut().streaming.sharing.audio = audio;
                self.configure_share();
            }
            Message::StreamingHardwareAv1(on) => {
                self.stream_options.hardware_av1 = on;
                self.save_preference(
                    |saved| saved.streaming.hardware_av1 = on,
                    "The AV1 choice applies for now but was not saved",
                );
            }
            Message::StreamingFastCapture(on) => {
                self.stream_options.fast_capture = on;
                self.save_preference(
                    |saved| saved.streaming.fast_capture = on,
                    "The fast capture choice applies for now but was not saved",
                );
            }
            Message::ShareAudioOutput(device) => {
                self.server_mut().streaming.sharing.audio_device = Some(device);
                self.configure_share();
            }
            Message::StartSharing => {
                let sharing = &self.server().streaming.sharing;
                // While the list is looked up again, what is chosen may be about to go.
                if let Some(source) = sharing.selected.clone().filter(|_| !sharing.loading) {
                    let access = sharing.access;
                    return self.start_share(source, access, true);
                }
            }
            Message::ShareSound(on) => self.remember_share_sound(on),
            // Public unless a share that runs is private, and it leaves the dialog's choices as
            // they were.
            Message::QuickShare(source) => {
                self.leave_collection();
                // The dialog may have left the sound off for a camera, so the choice you made
                // counts; one share sending it is enough, and a camera starts without.
                let sound = self.share_defaults.audio && !source.kind.is_camera();
                let sharing = &mut self.server_mut().streaming.sharing;
                sharing.audio = sound && !sharing.shares.iter().any(|share| share.asks_sound());
                return self.start_share(source, self.quick_access(), false);
            }
            Message::RefreshQuickSources => {
                let session = self.server();
                if self.live()
                    && self.tab == Tab::Home
                    && streaming::AVAILABLE
                    && session.state.server_version.starts_with("6.")
                    // While you share, only the menu of the live bar's + offers what this finds.
                    && (!session.streaming.sharing.active()
                        || self.ui.share_menu == Some(ui::ShareMenu::Another))
                    && !self.ui.quick_checking
                    && screen_allowed()
                {
                    self.ui.quick_checking = true;
                    return Task::perform(
                        async {
                            tokio::task::spawn_blocking(streaming::quick_share_sources)
                                .await
                                .map_err(|error| error.to_string())?
                                .map_err(|error| error.to_string())
                        },
                        Message::QuickSources,
                    );
                }
            }
            Message::QuickSources(result) => {
                memory_log::quick_check();
                self.ui.quick_checking = false;
                self.ui.quick_sources = result.unwrap_or_default();
            }
            Message::ShareAgain(id, found) => self.shares_found(id, found),
            Message::StopSharing(key) => {
                if let Some(id) = self.active {
                    self.stop_sharing(id, key);
                }
            }
            Message::StopSharingOn(id) => self.stop_sharing(id, None),
            Message::DecideViewer(key, id, allow) => {
                self.command(client::Command::DecideViewer(key, id, allow));
            }
            Message::ShareSystemAudio(key, on) => {
                let Some((quality, camera)) =
                    self.server().streaming.sharing.share(key).map(|share| {
                        let camera = share.kind.as_ref().is_some_and(|kind| kind.is_camera());
                        (share.quality, camera)
                    })
                else {
                    return Task::none();
                };
                let audio = if on {
                    // Without a device, turning on would change nothing and say nothing.
                    let Some(device) = self.system_audio_for_running_share() else {
                        return Task::none();
                    };
                    Some(device)
                } else {
                    None
                };
                let live = streaming::LiveShare { audio, quality };
                // The open dialog showing this share follows.
                let sharing = &mut self.server_mut().streaming.sharing;
                if sharing.editing == Some(key) {
                    sharing.audio = on;
                }
                if !camera {
                    self.remember_share_sound(on);
                }
                self.command(client::Command::ConfigureSharing(key, live));
            }
            Message::PreviewShare(key, on) => {
                self.command(client::Command::PreviewSharing(key, on));
            }
            Message::RecordTrace => {
                if self.recording.is_none() && !self.trace_saving {
                    self.alerts.begin(Source::Trace);
                    self.trace_path = None;
                    self.trace_summary = None;
                    match profiler::Recording::start() {
                        Ok(recording) => self.recording = Some(recording),
                        Err(error) => self.alerts.raise(Source::Trace, error.to_string()),
                    }
                }
            }
            Message::StopTrace => return self.stop_trace(),
            Message::TraceSaved(result) => {
                self.trace_saving = false;
                match result {
                    Ok(path) => {
                        self.trace_path = Some(path);
                        self.alerts.recover(Source::Trace);
                    }
                    Err(error) => self.alerts.raise(Source::Trace, error),
                }
            }
            Message::CopyTracePath => {
                if let Some(path) = &self.trace_path {
                    return Task::Copy(path.display().to_string());
                }
            }
            Message::DebugLogging(on) => {
                self.debug_logging = on;
                diagnostics::set_debug(on);
                self.save_preference(
                    |saved| saved.debug_logging = on,
                    "Debug logging applies for now but was not saved",
                );
            }
            Message::InterfaceSize(percent) => {
                let percent = percent.clamp(
                    settings::INTERFACE_SIZES[0],
                    settings::INTERFACE_SIZES[settings::INTERFACE_SIZES.len() - 1],
                );
                if percent != self.interface_size {
                    tracing::debug!(target: "flexspeak::ui", percent, "interface size");
                    self.interface_size = percent;
                    self.save_preference(
                        |saved| saved.interface_size = percent,
                        "The interface size applies for now but was not saved",
                    );
                }
            }
            Message::OpenLogFolder => {
                if let Some(folder) = self.log_folder.clone() {
                    let _ = std::fs::create_dir_all(&folder);
                    self.open_folder(&folder, None, Source::Diagnostics);
                }
            }
            Message::SaveDiagnostics => {
                if !self.diagnostics_saving {
                    self.diagnostics_saving = true;
                    let report = diagnostics::Report {
                        settings: self.settings_path.clone(),
                        state: self.diagnostic_state(),
                        errors: self.alerts.history_text(),
                    };
                    return Task::perform(
                        async move {
                            tokio::task::spawn_blocking(move || {
                                // The bundle takes the file along as it is now.
                                settings_writer::finish();
                                diagnostics::save_bundle(report).map_err(|e| format!("{e:#}"))
                            })
                            .await
                            .map_err(|e| e.to_string())
                            .and_then(|result| result)
                        },
                        Message::DiagnosticsSaved,
                    );
                }
            }
            Message::DiagnosticsSaved(result) => {
                self.diagnostics_saving = false;
                match result {
                    Ok(path) => {
                        self.alerts.recover(Source::Diagnostics);
                        let folder = path.parent().unwrap_or(&path).to_path_buf();
                        self.open_folder(&folder, Some(&path), Source::Diagnostics);
                        self.diagnostics_path = Some(path);
                    }
                    Err(error) => self.alerts.raise(
                        Source::Diagnostics,
                        format!("The diagnostics couldn't be saved: {error}"),
                    ),
                }
            }
            Message::UsageTick => {
                // A shortcut another app held is taken as soon as it lets go.
                if self.key_capture.is_none()
                    && self
                        .shortcuts
                        .as_mut()
                        .is_some_and(shortcuts::Shortcuts::retry)
                {
                    let keys = self.keybinds.clone();
                    self.report_taken_shortcuts(&keys);
                }
                self.refresh_visible_permissions();
                if self
                    .stream_volumes_changed
                    .is_some_and(|at| at.elapsed() >= std::time::Duration::from_secs(1))
                {
                    self.save_stream_volumes();
                }
                self.save_gains(true);
                self.process_usage = self.process_monitor.sample();
                let now = Instant::now();
                self.voice_memory.tick(&self.hub, now);
                for session in &mut self.sessions {
                    if session.connected {
                        session.connection_history.advance(now);
                        session.client_history.advance(now);
                    }
                    // A message the server never sent back is shown after a short wait.
                    let (own, channel) = match &session.state.current {
                        Some(channel) => (
                            channel
                                .members
                                .iter()
                                .find(|member| member.is_self)
                                .map_or(session.nickname.as_str(), |member| member.name.as_str()),
                            channel.title(),
                        ),
                        None => (session.nickname.as_str(), ""),
                    };
                    let (own, channel) = (own.to_owned(), channel.to_owned());
                    session.chat.overdue(now, &own, &channel);
                }
                for (id, stream) in self.due_watch_retries(now) {
                    tracing::info!(
                        target: "flexspeak::stream",
                        session = id.0,
                        stream = stream.as_str(),
                        "trying a failed watch again"
                    );
                    self.send_to(id, client::Command::WatchStream(stream));
                }
                self.cpu_history
                    .push(now, self.process_usage.cpu_percent.map(f64::from));
                self.ram_history.push(
                    now,
                    self.process_usage.memory_bytes.map(|bytes| bytes as f64),
                );
                self.heap_usage = memory::snapshot();
                let activity = self.memory_activity();
                self.memory_log.tick(now, &activity);
                let (upload, download) = self.sessions.iter().fold((0.0, 0.0), |sum, session| {
                    (
                        sum.0 + session.network_usage.upload_per_second,
                        sum.1 + session.network_usage.download_per_second,
                    )
                });
                self.voice_playback = audio::voice_playback();
                let quality = self.server().connection_usage;
                profiler::record_counters(
                    self.process_usage.memory_bytes,
                    self.audio_buffer_bytes,
                    upload,
                    download,
                    self.voice_playback,
                    [
                        quality.packet_loss_in,
                        quality.loss_in.voice,
                        quality.loss_in.keepalive,
                        quality.loss_in.control,
                    ],
                );
                let mut tasks = self.share_again(now);
                tasks.push(self.with_settings_sync(|sync, ctx| sync.tick(now, ctx)));
                tasks.push(self.chat_share_tick(now));
                tasks.extend(self.recap_tick(now));
                if self
                    .recording
                    .as_ref()
                    .is_some_and(|r| r.started.elapsed() >= profiler::MAX_DURATION)
                {
                    tasks.push(self.stop_trace());
                }
                return Task::batch(tasks);
            }
            Message::Address(value) => {
                if self.idle() {
                    if self.address != value {
                        self.password.clear();
                    }
                    self.address = value;
                    self.settings_message = None;
                    self.onboarding_error = None;
                }
            }
            Message::Nickname(value) => {
                if self.idle() {
                    self.nickname = value;
                    self.nickname_error = None;
                    self.onboarding_error = None;
                }
            }
            Message::CommitNickname => self.commit_nickname(),
            Message::Password(value) => self.password = value,
            Message::ChannelPassword(value) => self.server_mut().channel_password = value,
            Message::Input(value) => {
                self.input = Some(value);
                self.save_audio();
            }
            Message::Output(value) => {
                self.output = Some(value);
                self.save_audio();
            }
            Message::Refresh => {
                self.alerts.begin(Source::Audio);
                match audio::devices() {
                    Ok(devices) => {
                        // A chosen device that's unplugged stays chosen: the hub stands in for
                        // it and goes back to it once it returns. One Windows gave a new id is
                        // found by its name.
                        for (chosen, list, default) in [
                            (&mut self.input, &devices.inputs, &devices.input),
                            (&mut self.output, &devices.outputs, &devices.output),
                        ] {
                            match chosen {
                                Some(device) => {
                                    if let Some(found) =
                                        audio::find_choice(list, &device.id, Some(&device.name))
                                    {
                                        *device = found.clone();
                                    }
                                }
                                None => *chosen = default.clone(),
                            }
                        }
                        self.devices = devices;
                        self.remember_devices();
                        self.alerts.recover(Source::Audio);
                    }
                    Err(error) => self
                        .alerts
                        .raise(Source::Audio, format!("Device detection failed: {error:#}")),
                }
            }
            Message::Connect(index) => {
                if self.onboarding.is_some() || self.loopback {
                    return Task::none();
                }
                let Some(server) = self.servers.get(index) else {
                    return Task::none();
                };
                let address = server.address.trim().to_owned();
                if self.session_at(&address).is_some() {
                    return Task::none();
                }
                let default_channel = server.default_channel.as_ref().map(|channel| channel.id);
                // An update's restart asks for where you were; otherwise the default channel.
                let arrive_in = self
                    .arrive_in
                    .take()
                    .or_else(|| default_channel.map(|channel| (channel, String::new())));
                self.ui.servers_menu = None;
                self.password = self
                    .server_passwords
                    .get(&address)
                    .cloned()
                    .unwrap_or_default();
                self.address = address.clone();
                // An edited nickname is kept; one that can't be falls back to the saved one.
                self.commit_nickname();
                if self.nickname_error.take().is_some()
                    && let Some(saved) = &self.saved
                {
                    self.nickname = saved.nickname.clone();
                }
                self.alerts.begin(Source::Connection);
                self.alerts.begin(Source::Audio);
                self.alerts.recover_at(&self.address.clone());
                self.arrive_in = arrive_in.clone();
                let task = self.start(false);
                self.arrive_in = None;
                // The server places you there on arrival. Should it put you in its own default
                // channel instead, the channel is joined once you're in. A return from an
                // update's restart sets this again after, with its password and microphone.
                if let Some((channel, _)) = arrive_in
                    && let Some(id) = self.session_at(&address).map(|session| session.id)
                    && let Some(session) = self.session_mut(id)
                {
                    session.join_on_connect(channel);
                }
                return task;
            }
            Message::AddServer => {
                self.ui.servers_menu = None;
                if self.onboarding.is_none() {
                    let alone = self.settings_page.is_none();
                    if alone {
                        self.open_settings(SettingsPage::Server);
                    }
                    self.identities.note = None;
                    self.server_editor = Some(ServerEditor {
                        alone,
                        connect: alone,
                        identity: self.usual_identity(),
                        ..ServerEditor::default()
                    });
                }
            }
            Message::EditServer(index) => {
                // From the rail, Settings opens only to hold the dialog.
                let alone = self.settings_page.is_none() && index < self.servers.len();
                if alone {
                    self.open_settings(SettingsPage::Server);
                }
                self.identities.note = None;
                if let Some(server) = self.servers.get(index) {
                    self.server_editor = Some(ServerEditor {
                        alone,
                        index: Some(index),
                        name: server.name.clone(),
                        address: server.address.clone(),
                        password: self
                            .server_passwords
                            .get(server.address.trim())
                            .cloned()
                            .unwrap_or_default(),
                        remember: !server.password.is_empty(),
                        identity: server.identity.clone(),
                        nickname: server.nickname.clone(),
                        icon: server.icon.clone(),
                        ..ServerEditor::default()
                    });
                }
            }
            Message::ServerName(value) => {
                if let Some(editor) = &mut self.server_editor {
                    editor.name = value;
                }
            }
            Message::ServerNickname(value) => {
                if let Some(editor) = &mut self.server_editor {
                    editor.nickname = value;
                    editor.error = None;
                }
            }
            Message::ServerAddress(value) => {
                if let Some(editor) = &mut self.server_editor {
                    editor.address = value;
                    editor.error = None;
                }
            }
            Message::ServerPassword(value) => {
                if let Some(editor) = &mut self.server_editor {
                    editor.password = value;
                }
            }
            Message::ServerIdentity(id) => {
                if let Some(editor) = &mut self.server_editor {
                    editor.identity = id;
                } else if self.onboarding.is_some() {
                    self.setup_identity = Some((self.setup_about(), id));
                }
            }
            Message::PickServerIcon => {
                let editor = self.server_editor.as_mut();
                if let Some(editor) = editor.filter(|editor| !editor.picking) {
                    self.icon_picks += 1;
                    (editor.pick, editor.picking) = (self.icon_picks, true);
                    return Task::PickServerIcon(editor.pick);
                }
            }
            Message::ServerIconFile(pick, path) => {
                let editor = self.server_editor.as_mut();
                if let Some(editor) = editor.filter(|editor| editor.pick == pick) {
                    editor.picking = false;
                    if let Some(path) = path {
                        editor.reading = true;
                        return Task::Perform(Box::new(move || {
                            Message::ServerIconRead(pick, server_icons::read(&path))
                        }));
                    }
                }
            }
            Message::ServerIconRead(pick, read) => {
                let editor = self.server_editor.as_mut();
                if let Some(editor) = editor.filter(|editor| editor.pick == pick) {
                    (editor.picking, editor.reading) = (false, false);
                    editor.error = match read {
                        Ok(tile) => {
                            editor.picture = Some(tile);
                            None
                        }
                        Err(error) => Some(error),
                    };
                }
            }
            Message::RoleIcons(id, here, missing) => {
                if let Some(session) = self.session_mut(id) {
                    for (icon, picture) in here {
                        session.role_icons.arrived(icon, picture);
                    }
                    if !missing.is_empty() {
                        self.send_to(id, client::Command::Icons(missing));
                    }
                }
            }
            Message::ClearServerIcon => {
                if let Some(editor) = &mut self.server_editor {
                    (editor.icon, editor.picture) = (String::new(), None);
                    (editor.pick, editor.picking, editor.reading) = (0, false, false);
                }
            }
            Message::ImportIdentities => return self.import_identities(None),
            Message::PickIdentityFiles => return Task::PickIdentityFiles,
            Message::IdentityFiles(files) => return self.import_identities(Some(files)),
            Message::IdentitiesImported(result, kept) => self.identities_imported(result, kept),
            Message::RemoveIdentity(id) => self.remove_identity(id),
            Message::ServerAutoConnect(index, on) => {
                let mut servers = self.servers.clone();
                if let Some(server) = servers.get_mut(index) {
                    server.auto_connect = on;
                    self.set_servers(servers);
                }
            }
            Message::AutoConnect => return self.auto_connect(),
            Message::DefaultChannel(channel) => {
                let address = self.server().address.trim().to_owned();
                let chosen = channel.and_then(|id| {
                    self.server()
                        .state
                        .channels
                        .iter()
                        .find(|channel| channel.id == id && channel.spacer().is_none())
                        .map(|channel| settings::DefaultChannel {
                            id,
                            name: channel.name.clone(),
                        })
                });
                let mut servers = self.servers.clone();
                if let Some(server) = servers
                    .iter_mut()
                    .find(|server| server.address.trim() == address)
                    && server.default_channel != chosen
                {
                    server.default_channel = chosen;
                    self.set_servers(servers);
                }
            }
            Message::ServerRemember(on) => {
                if let Some(editor) = &mut self.server_editor {
                    editor.remember = on;
                }
            }
            Message::PromptPassword(value) => {
                if let Some(prompt) = &mut self.server_password_prompt {
                    prompt.password = value;
                    prompt.error = None;
                }
            }
            Message::PromptRemember(on) => {
                if let Some(prompt) = &mut self.server_password_prompt {
                    prompt.remember = on;
                }
            }
            Message::SubmitPromptPassword => {
                let Some(prompt) = self.server_password_prompt.take() else {
                    return Task::none();
                };
                let Some(address) = self
                    .servers
                    .get(prompt.index)
                    .map(|server| server.address.trim().to_owned())
                else {
                    return Task::none();
                };
                if prompt.password.is_empty() {
                    self.server_passwords.remove(&address);
                } else {
                    self.server_passwords
                        .insert(address.clone(), prompt.password.clone());
                }
                if secret::AVAILABLE {
                    self.remember_password(
                        &address,
                        prompt.remember.then_some(prompt.password.as_str()),
                    );
                }
                return self.update(Message::Connect(prompt.index));
            }
            Message::CancelPromptPassword => self.server_password_prompt = None,
            Message::SubmitServer => {
                if let Some(index) = self.submit_server() {
                    return self.update(Message::Connect(index));
                }
            }
            Message::CancelServer => self.close_server_editor(),
            Message::RemoveServer => self.remove_server(),
            Message::TestAudio => {
                self.alerts.begin(Source::Audio);
                return self.start(true);
            }
            Message::Reconnect => {
                if self.server().connected || self.server().reconnecting {
                    self.command(client::Command::Reconnect);
                } else {
                    // Without internet at sign-in, every server waits: one press tries them all.
                    let waiting: Vec<_> = self
                        .sessions
                        .iter()
                        .filter(|session| session.outage.is_some() && !session.reconnecting)
                        .map(|session| session.id)
                        .collect();
                    for id in waiting {
                        self.send_to(id, client::Command::Reconnect);
                    }
                }
            }
            Message::Stop => {
                if let Some(id) = self.active {
                    self.leave_server(id);
                }
            }
            Message::ConfirmDisconnect(leave) => {
                if let Some(id) = self.disconnect_prompt.take().filter(|_| leave) {
                    self.stop_session(id);
                }
            }
            Message::TrayDisconnect => {
                if let Some(id) = self.active {
                    self.stop_session(id);
                }
            }
            Message::StopServer(id) => self.leave_server(id),
            Message::SwitchServer(id) => {
                if self.session(id).is_some_and(|session| !session.stopping) {
                    for session in &mut self.sessions {
                        session.activate_on_connect = false;
                    }
                    self.settling = false;
                    self.activate(Some(id));
                }
            }
            Message::Mute => {
                if let Some(id) = self.active {
                    self.toggle_mute(id);
                }
            }
            Message::Deafen => {
                if let Some(id) = self.active {
                    self.toggle_deafen(id);
                }
            }
            Message::MuteOn(id) => self.toggle_mute(id),
            Message::DeafenOn(id) => self.toggle_deafen(id),
            Message::TalkOnlyOn(id) => self.talk_only_on(id),
            Message::FindMe(id) => {
                let task = self.update(Message::SwitchServer(id));
                if self.active != Some(id) || self.server().own_place().is_none() {
                    return task;
                }
                self.unfold_own_channel();
                self.ui.finds += 1;
                self.ui.found_me = true;
                let find = self.ui.finds;
                let seen = Task::Perform(Box::new(move || {
                    std::thread::sleep(ui::MARKED);
                    Message::FoundMeSeen(find)
                }));
                return Task::batch([task, seen]);
            }
            Message::FoundMeSeen(find) => self.ui.found_me &= self.ui.finds != find,
            Message::MicNoticeMute => {
                let named = self.ui.mic_open.take().map_or(Vec::new(), |on| on.servers);
                let named = named.into_iter().filter(|id| self.microphone_open(*id));
                let named: Vec<_> = named.collect();
                if !named.is_empty() {
                    self.mute_on(&named, true);
                }
            }
            Message::Join(id) => {
                if self.can_request_join(id) {
                    self.begin_alert(Source::Join);
                    self.server_mut().password_error = None;
                    self.server_mut().channel_password.clear();
                    if self
                        .server()
                        .state
                        .channels
                        .iter()
                        .any(|channel| channel.id == id && channel.has_password)
                    {
                        self.server_mut().password_channel = Some(id);
                        return Task::Focus(ui::Field::ChannelPassword);
                    }
                    self.server_mut().expected_channel = Some(id);
                    self.command(client::Command::Join(id, String::new()));
                }
            }
            Message::SubmitChannelPassword => {
                if let Some(id) = self.server().password_channel
                    && self.can_request_join(id)
                    && self.command(client::Command::Join(
                        id,
                        self.server().channel_password.clone(),
                    ))
                {
                    self.server_mut().expected_channel = Some(id);
                    self.server_mut().channel_secret =
                        Some((id, self.server().channel_password.clone()));
                    self.server_mut().password_error = None;
                    self.server_mut().password_channel = None;
                    self.server_mut().channel_password.clear();
                }
            }
            Message::CancelChannelPassword => {
                self.server_mut().password_channel = None;
                self.server_mut().password_error = None;
                self.server_mut().channel_password.clear();
            }
            Message::Updater(event) => {
                if matches!(event, updater::Event::Dismiss) {
                    self.ui.update_notes = false;
                }
                return self.update_software(event);
            }
            Message::Resume => return self.resume(),
            Message::SelectMember(id, toggle) => {
                if toggle {
                    if !self.server_mut().selected_members.remove(&id) {
                        self.server_mut().selected_members.insert(id);
                    }
                } else if self.server().selected_members.len() == 1
                    && self.server().selected_members.contains(&id)
                {
                    self.server_mut().selected_members.clear();
                } else {
                    self.server_mut().selected_members = BTreeSet::from([id]);
                }
            }
            Message::ClearSelection => self.server_mut().selected_members.clear(),
            Message::MoveMembers(ids, channel) => {
                if !(self.live()) {
                    return Task::none();
                }
                self.server_mut().selected_members.clear();
                let own = self.own_id();
                let others: Vec<u16> = ids
                    .iter()
                    .copied()
                    .filter(|id| Some(*id) != own && self.member_channel(*id) != Some(channel))
                    .collect();
                if !others.is_empty() {
                    self.begin_alert(Source::Move);
                    self.command(client::Command::Move(others, channel));
                }
                if own.is_some_and(|own| ids.contains(&own)) {
                    return self.update(Message::Join(channel));
                }
            }
            Message::MemberStats(id) => {
                self.ui.member_stats = true;
                self.ui.move_menu = false;
                self.ui.whisper_menu = false;
                self.ui.manage_menu = false;
                self.ui.groups_menu = None;
                // A client number can pass to someone else, so the page waits for fresh figures.
                self.server_mut().member_stats.remove(&id);
                if self.find_member(id).is_some() && self.server().connected && !self.loopback {
                    self.command(client::Command::MemberStats(id));
                }
            }
            Message::OpenPoke(id) => {
                if let Some(member) = self.find_member(id).filter(|member| !member.is_self)
                    && self.server().connected
                    && !self.loopback
                {
                    self.server_mut().poke = Some(PokeDraft {
                        id,
                        name: member.name.clone(),
                        message: String::new(),
                    });
                    return Task::Focus(ui::Field::PokeMessage);
                }
            }
            Message::PokeText(value) => {
                if let Some(draft) = &mut self.server_mut().poke {
                    draft.message = value.chars().take(100).collect();
                }
            }
            Message::SubmitPoke => {
                if let Some(draft) = self.server_mut().poke.take() {
                    self.begin_alert(Source::Poke);
                    let key = self
                        .find_member(draft.id)
                        .map(|member| client::chat_key(&member.uid, member.id));
                    if self.command(client::Command::Poke(draft.id, draft.message.clone())) {
                        self.recap_note(Metric::PokesSent, 1);
                        if let Some(key) = key {
                            self.server_mut()
                                .chat
                                .poke(key, &draft.name, true, &draft.message);
                        }
                    }
                }
            }
            Message::CancelPoke => self.server_mut().poke = None,
            Message::DismissPoke => {
                if !self.server().pokes.is_empty() {
                    self.server_mut().pokes.remove(0);
                }
            }
            Message::ReplyPoke => {
                if self.server().pokes.is_empty() {
                    return Task::none();
                }
                let poke = self.server_mut().pokes.remove(0);
                self.chat_write_to(poke.key, &poke.from);
            }
            Message::OpenModeration(ids, action) => {
                let ids: Vec<u16> = ids
                    .into_iter()
                    .filter(|id| self.find_member(*id).is_some_and(|member| !member.is_self))
                    .collect();
                if self.live() && !ids.is_empty() {
                    self.server_mut().moderation = Some(ModerationDraft {
                        ids,
                        action,
                        reason: String::new(),
                    });
                    return Task::Focus(ui::Field::ModerationReason);
                }
            }
            Message::ModerationReason(value) => {
                if let Some(draft) = &mut self.server_mut().moderation {
                    draft.reason = value.chars().take(80).collect();
                }
            }
            Message::ModerationBan(seconds) => {
                if let Some(draft) = &mut self.server_mut().moderation
                    && matches!(draft.action, client::Moderation::Ban(_))
                {
                    draft.action = client::Moderation::Ban(seconds);
                }
            }
            Message::SubmitModeration => {
                if let Some(draft) = self.server_mut().moderation.take() {
                    self.server_mut().selected_members.clear();
                    self.begin_alert(Source::Moderate);
                    self.command(client::Command::Moderate(
                        draft.ids,
                        draft.action,
                        draft.reason,
                    ));
                }
            }
            Message::CancelModeration => self.server_mut().moderation = None,
            Message::OpenGroups(ids) => {
                let unchanged = self
                    .server()
                    .group_edit
                    .as_ref()
                    .is_some_and(|draft| draft.ids == ids);
                if self.live() && !ids.is_empty() && !unchanged {
                    self.server_mut().group_edit = Some(GroupEditDraft {
                        ids,
                        ..Default::default()
                    });
                    let state = &self.server().state;
                    if state.server_groups.is_empty() || state.channel_groups.is_empty() {
                        self.command(client::Command::RequestGroups);
                    }
                }
            }
            Message::ToggleServerGroup(group) => {
                if let Some(draft) = &self.server().group_edit {
                    let ids = draft.ids.clone();
                    let held = self.server_group_mark(&ids, group);
                    let waiting = draft
                        .wanted
                        .get(&group)
                        .is_some_and(|wanted| GroupMark::of(Some(*wanted), held) != held);
                    if !waiting {
                        let add = held != GroupMark::On;
                        if let Some(draft) = &mut self.server_mut().group_edit {
                            draft.wanted.insert(group, add);
                        }
                        let (added, removed) = if add {
                            (vec![group], Vec::new())
                        } else {
                            (Vec::new(), vec![group])
                        };
                        self.send_group_edit(
                            ids,
                            client::GroupEdit {
                                add: added,
                                remove: removed,
                                channel_group: None,
                            },
                        );
                    }
                }
            }
            Message::PickChannelGroup(group) => {
                if let Some(draft) = &self.server().group_edit {
                    let ids = draft.ids.clone();
                    let shared = self.shared_channel_group(&ids);
                    let waiting = draft
                        .channel_group
                        .is_some_and(|picked| Some(picked) != shared);
                    if !waiting && shared != Some(group) {
                        if let Some(draft) = &mut self.server_mut().group_edit {
                            draft.channel_group = Some(group);
                        }
                        self.send_group_edit(
                            ids,
                            client::GroupEdit {
                                channel_group: Some(group),
                                ..Default::default()
                            },
                        );
                    }
                }
            }
            Message::Install => {
                if let Some(offer) = self.install_offer.clone()
                    && !self.installing
                {
                    self.installing = true;
                    self.alerts.begin(Source::Install);
                    return Task::perform(
                        async move { install::install(&offer) },
                        Message::Installed,
                    );
                }
            }
            Message::Installed(result) => match result {
                Ok(()) => {
                    // Return to the same session in the installed copy, as an update does.
                    if let Some(path) = self.settings_path.as_deref().map(resume::path)
                        && let Err(error) =
                            resume::save(&path, &self.resume_snapshot(), SystemTime::now())
                    {
                        tracing::warn!("The installed copy opens without this session: {error}");
                    }
                    diagnostics::ending_because("restarting as the installed copy");
                    return self.update(Message::Quit);
                }
                Err(error) => {
                    self.installing = false;
                    self.alerts.raise(Source::Install, error);
                }
            },
            Message::DeclineInstall(forever) => {
                self.install_prompt = false;
                if forever {
                    self.never_install = true;
                    self.save_preference(
                        |saved| saved.skip_install_prompt = true,
                        "The choice applies for now but was not saved",
                    );
                }
            }
            Message::RedoSetup => {
                if self.idle() && self.onboarding.is_none() {
                    self.close_settings();
                    self.tab = Tab::Home;
                    self.redoing_setup = true;
                    (self.setup_identity, self.setup_usual) = (None, None);
                    self.find_ts6();
                    self.onboarding = Some(onboarding::Step::Username);
                    self.ui.nickname.focused = true;
                    self.onboarding_error = None;
                    if let Some(first) = self.servers.first() {
                        self.address = first.address.clone();
                        self.password = self
                            .server_passwords
                            .get(first.address.trim())
                            .cloned()
                            .unwrap_or_default();
                    }
                    self.sync_page_visibility();
                }
            }
            Message::CancelSetup => {
                if self.redoing_setup
                    && self.idle()
                    && self.permissions.pending.is_none()
                    && let Some(saved) = self.saved.clone()
                {
                    self.apply_settings(saved);
                    self.password.clear();
                    self.onboarding = None;
                    self.onboarding_error = None;
                    self.redoing_setup = false;
                    self.sync_page_visibility();
                }
            }
            Message::Appearance(appearance) => self.set_appearance(appearance),
            Message::Chat(action) => return self.chat_action(action),
            Message::OpenSettingsFolder => self.open_settings_folder(),
            Message::OpenUserVolume(id) => {
                if let Some(member) = self.find_member(id).filter(|m| !m.uid.is_empty()) {
                    self.ui.user_volume = Some(ui::UserVolumeTarget {
                        uid: member.uid.clone(),
                        name: member.name.clone(),
                    });
                }
            }
            Message::UserVolume(percent) => {
                if let Some(uid) = self.ui.user_volume.as_ref().map(|t| t.uid.clone()) {
                    self.change_user_audio(uid, |audio| {
                        audio.volume_percent = percent.min(settings::UserAudio::MAX_PERCENT);
                    });
                }
            }
            Message::UserEvenOut(on) => {
                if let Some(uid) = self.ui.user_volume.as_ref().map(|t| t.uid.clone()) {
                    self.change_user_audio(uid, |audio| audio.even_out = on);
                }
            }
            Message::EvenOutVoices(on) => {
                self.even_out_voices = on;
                self.sync_listening();
                self.save_preference(
                    |saved| saved.even_out_voices = on,
                    "Evening out voices applies for now but was not saved",
                );
            }
            Message::EvenOutStreams(on) => {
                self.set_even_out_streams(on);
                self.save_preference(
                    |saved| saved.even_out_streams = on,
                    "Evening out streams applies for now but was not saved",
                );
            }
            // The voice tick reads it from the stream surfaces, which every server shares.
            Message::LowerStreams(on) => {
                self.home.streaming.surfaces.set_lower(on);
                self.save_preference(
                    |saved| saved.lower_streams = on,
                    "Lowering streams applies for now but was not saved",
                );
            }
            // Saved here rather than on every step of the slider.
            Message::CloseUserVolume => {
                if self.ui.user_volume.take().is_some() {
                    self.save_user_audio();
                }
            }
            Message::ToggleUserMute(id) => {
                if let Some(uid) = self
                    .find_member(id)
                    .filter(|m| !m.uid.is_empty())
                    .map(|m| m.uid.clone())
                {
                    self.change_user_audio(uid, |audio| audio.muted = !audio.muted);
                    self.save_user_audio();
                }
            }
            Message::ToggleAutoWatch(id) => {
                if let Some(uid) = self
                    .find_member(id)
                    .filter(|m| !m.uid.is_empty() && !m.is_self)
                    .map(|m| m.uid.clone())
                {
                    let on = !self.auto_watch.remove(&uid);
                    if on {
                        self.auto_watch.insert(uid);
                    }
                    let people = self.auto_watch.clone();
                    self.save_preference(
                        |saved| saved.auto_watch = people,
                        "That applies for now but was not saved",
                    );
                    // Already live in your channel: turning it on joins them now.
                    if on {
                        let streaming = &self.server().streaming;
                        let live: Vec<_> = streaming
                            .catalog
                            .iter()
                            .filter(|stream| stream.publisher == id)
                            .cloned()
                            .collect();
                        let mut watched = streaming.watched();
                        for stream in auto_watchable(streaming, &live, &mut watched) {
                            self.server_mut().streaming.unhide(&stream);
                            self.command(client::Command::WatchStream(stream));
                        }
                    }
                }
            }
            Message::SoundVolume(percent) => {
                self.sounds.volume = percent.min(100);
                self.sounds_unsaved = true;
            }
            Message::SoundPack(pack) => {
                self.sounds.pack = pack;
                self.save_sounds();
            }
            Message::SoundGroup(group, on) => {
                self.sounds.set_group(group, on);
                self.save_sounds();
            }
            Message::SoundOn(sound, on) => {
                self.sounds.set_sound(sound, on);
                self.save_sounds();
            }
            Message::LogSearch(open) => {
                let log = &mut self.server_mut().log;
                log.searching = open;
                if !open {
                    log.clear_filter();
                }
                self.ui.log_people = false;
                self.ui.log_search.focused = open;
            }
            Message::LogQuery(query) => self.server_mut().log.set_query(query),
            Message::LogPerson(person) => {
                self.server_mut().log.set_person(person);
                self.ui.log_people = false;
            }
            Message::LogPeople => self.ui.log_people = !self.ui.log_people,
            Message::LogClear => self.server_mut().log.clear_filter(),
            Message::LogOpen(open) => self.set_log_open(open),
            Message::SaveLog => self.save_log(),
            Message::ChatOpen(open) => {
                // Opened to write in, or to see what waits: it goes there before anything counts
                // as read, and the caret is ready either way.
                let write = open && self.live();
                if write && self.chat_options.hidden {
                    self.chat_show_waiting();
                }
                self.set_chat_open(open);
                if write {
                    self.ui.chat_input.focused = true;
                }
            }
            Message::SaveChatHeight => {
                let height = self.chat_height;
                self.save_preference(
                    |saved| saved.chat_height = height,
                    "The chat's height applies for now but was not saved",
                );
            }
            Message::PreviewSound(sound) => self.preview_sound(sound),
            Message::SoundCues(on) => {
                self.sound_cues = on;
                self.save_preference(
                    |saved| saved.sound_cues = on,
                    "The sound cue choice applies for now but was not saved",
                );
            }
            Message::HideSystemClients(on) => {
                self.hide_system_clients.store(on, Ordering::Relaxed);
                // Every open connection sends its tree again, with them in or out.
                let ids: Vec<_> = self.sessions.iter().map(|session| session.id).collect();
                for id in ids {
                    self.send_to(id, client::Command::Refresh);
                }
                self.save_preference(
                    |saved| saved.hide_system_clients = on,
                    "Hiding system clients applies for now but was not saved",
                );
            }
            Message::HideUnjoinedStreams(on) => {
                self.stream_view.hide_unjoined = on;
                self.save_preference(
                    |saved| saved.stream_view.hide_unjoined = on,
                    "Hiding streams you haven't joined applies for now but was not saved",
                );
            }
            Message::ToggleSubscribeAll => {
                self.subscribe_all.fetch_xor(true, Ordering::Relaxed);
            }
            Message::ToggleChannel(id) => {
                if !self.server_mut().collapsed_channels.remove(&id) {
                    self.server_mut().collapsed_channels.insert(id);
                }
                self.save_tree();
            }
            Message::ToggleSection(id) => {
                let session = self.server_mut();
                if let Some(head) = session.tree(true).heads.get(&id) {
                    session.set_section(id, !head.open);
                    self.save_tree();
                }
            }
            Message::ShowEmptyChannels(on) => {
                let session = self.server_mut();
                for label in session.tree(true).labels {
                    if on {
                        // Open as they are by themselves: one you can't join a channel of
                        // stays as it is.
                        session.closed_sections.remove(&label);
                    } else {
                        session.set_section(label, false);
                    }
                }
                self.save_tree();
            }
            Message::ToggleClient(id) => {
                if self.server().connected
                    && !self.loopback
                    && !self.server().stopping
                    && self
                        .server()
                        .state
                        .current_members()
                        .iter()
                        .any(|member| member.id == id)
                {
                    self.select_client((self.server().expanded_client != Some(id)).then_some(id));
                }
            }
            Message::Close => {
                if self.idle() {
                    return self.update(Message::Quit);
                }
                match self.close_button() {
                    settings::CloseButton::Ask => {
                        self.close_prompt = true;
                        self.close_remember = false;
                    }
                    settings::CloseButton::HideToTray => self.hide_window(),
                    settings::CloseButton::Quit => return self.update(Message::Quit),
                }
            }
            Message::CloseRemember(remember) => self.close_remember = remember,
            Message::CloseChoice(choice) => {
                self.close_prompt = false;
                let Some(choice) = choice else {
                    return Task::none();
                };
                if self.close_remember {
                    self.save_preference(
                        |saved| saved.close_button = choice,
                        "The close choice applies for now but was not saved",
                    );
                }
                if choice == settings::CloseButton::HideToTray {
                    self.hide_window();
                } else {
                    return self.update(Message::Quit);
                }
            }
            Message::SetCloseButton(choice) => self.save_preference(
                |saved| saved.close_button = choice,
                "The close choice applies for now but was not saved",
            ),
            Message::TellOfMessages(on) => {
                self.message_notices = on;
                self.save_preference(
                    |saved| saved.message_notices = on,
                    "The notification choice applies for now but was not saved",
                );
            }
            Message::MicStart(start) => {
                self.mic_start = start;
                self.save_preference(
                    |saved| saved.mic_start = start,
                    "The microphone choice applies for now but was not saved",
                );
                // From here on it counts how you leave it, starting with how it is.
                let ids: Vec<_> = self.sessions.iter().map(|session| session.id).collect();
                for id in ids {
                    self.note_microphone(id);
                }
            }
            Message::MutedNotice(on) => {
                self.muted_notice = on;
                self.ui.muted_talk = None;
                self.save_preference(
                    |saved| saved.muted_notice = on,
                    "The notice choice applies for now but was not saved",
                );
            }
            Message::MicOnNotice(on) => {
                self.mic_on_notice = on;
                self.ui.mic_open = None;
                self.save_preference(
                    |saved| saved.mic_on_notice = on,
                    "The notice choice applies for now but was not saved",
                );
            }
            Message::ShareAfterUpdate(on) => {
                self.share_after_update = on;
                if !on {
                    self.end_reshares();
                }
                self.save_preference(
                    |saved| saved.share_after_update = on,
                    "The choice applies for now but was not saved",
                );
            }
            Message::MicNoticeClose => {
                self.ui.mic_open = None;
                self.ui.muted_talk = None;
            }
            Message::SetAutostart(wanted) => match autostart::set(wanted) {
                Ok(()) => self.autostart = wanted,
                Err(error) => self.alerts.raise(
                    Source::SettingsSave,
                    format!("Start with Windows was not changed: {error}"),
                ),
            },
            Message::WindowFocus(focused) => {
                self.window_focused = focused;
                if focused {
                    self.window_hidden = false;
                    for missed in std::mem::take(&mut self.missed) {
                        if missed.told {
                            let about = notify::About::Messages(missed.session, missed.scope);
                            let link = self.notice_links.link(about);
                            #[cfg(test)]
                            self.toast_links.retain(|shown| *shown != link);
                            #[cfg(not(test))]
                            notify::withdraw(link);
                        }
                    }
                    self.chat_seen();
                }
            }
            Message::OpenNotice(link) => return self.open_notice(&link),
            Message::Quit => {
                self.close_prompt = false;
                self.save_window_place();
                if self.stream_volumes_changed.is_some() {
                    self.save_stream_volumes();
                }
                self.flush_unsaved();
                self.voice_memory.save(&self.hub);
                self.recap.save();
                if self.idle() {
                    return Task::Exit;
                }
                self.closing = true;
                // Quitting doesn't wait for a sound to finish.
                self.hub.hush();
                if let Some(handle) = &self.handle {
                    // The window goes at once, so closing feels instant; each server is told
                    // goodbye behind it. Should one not answer, the app quits anyway.
                    handle.hide();
                    let handle = handle.clone();
                    let _ = std::thread::Builder::new()
                        .name("quit-deadline".into())
                        .spawn(move || {
                            std::thread::sleep(QUIT_DEADLINE);
                            handle.quit();
                        });
                }
                let ids: Vec<_> = self.sessions.iter().map(|session| session.id).collect();
                for id in ids {
                    if let Some(session) = self.session(id) {
                        session.streaming.sharing.stop_capture(None);
                    }
                    self.send_to(id, client::Command::Stop);
                    if let Some(session) = self.session_mut(id) {
                        session.stopping = true;
                    }
                }
            }
            Message::Backend(id, event) => return self.backend(id, event),
            Message::Alert(source, detail) => self.alerts.raise(source, detail),
        }
        Task::none()
    }

    /// Reads who is who on a server Flexspeak knows, and gets the pictures of the roles that
    /// aren't here yet: from the disk, else from the server.
    fn role_icons_due(&mut self, id: hub::SessionId) -> Option<Task> {
        let folder = self.settings_path.clone();
        let session = self.session_mut(id)?;
        let due = session.role_icons.read(&session.state);
        if due.is_empty() {
            return None;
        }
        let folder = role_icons::folder(&folder?, &session.state.server_uid);
        Some(Task::Perform(Box::new(move || {
            let (here, missing) = role_icons::load(&folder, due);
            Message::RoleIcons(id, here, missing)
        })))
    }

    /// One server's event. Everything here belongs to that server, active or not; only the
    /// marked places also touch what the window is showing.
    fn backend(&mut self, id: hub::SessionId, event: client::Event) -> Task {
        trace_event(id, &event);
        // Read before the event below takes the share away.
        if let client::Event::Streaming(streaming::Event::Publishing(status)) = &event
            && status.lost
        {
            self.share_lost(id, status.key);
        }
        let Some(index) = self.sessions.iter().position(|session| session.id == id) else {
            return Task::none();
        };
        let loopback = self.loopback;
        let active = self.active == Some(id);
        let tabs = self.chat_options.layout == chat::Layout::Tabs;
        let on = self.on_server(id);
        let session = &mut self.sessions[index];
        let mut sounds_due: Vec<sounds::Heard> = Vec::new();
        let mut rewatch_streams: Vec<String> = Vec::new();
        let mut arrived = None;
        let mut unboxed = None;
        // Shown only while the window is in the background.
        let mut toast = None;
        let mut poke_toast = None;
        // A first connection brings the server's saved conversations back once its first tree
        // has said who the server is: they are filed under its identity.
        let told = matches!(event, client::Event::State(_));
        let restore = told && session.history_due;
        match event {
            client::Event::Activity(activities) => {
                for activity in &activities {
                    let standing = self.contacts.standing(&activity.uid);
                    sounds_due.extend(activity_sound(activity).map(|sound| sound.by(standing)));
                    log_activity(&mut session.log, activity);
                    session.kicked |= activity.is_self
                        && matches!(activity.kind, client::ActivityKind::KickedFromChannel);
                    if !activity.is_self {
                        continue;
                    }
                    // A channel you asked for and never got to isn't why you go there now.
                    if activity.kind == client::ActivityKind::Moved {
                        session.expected_channel = None;
                    }
                    match activity.kind {
                        // Arriving on a server can take you through its lobby.
                        client::ActivityKind::Switched
                            if (session.resume_until)
                                .is_none_or(|until| Instant::now() > until) =>
                        {
                            self.recap.note(Metric::Hops, 1, recap::Wall::now());
                        }
                        client::ActivityKind::KickedFromChannel => {
                            (self.recap).note(Metric::Kicked, 1, recap::Wall::now());
                        }
                        _ => {}
                    }
                }
            }
            client::Event::Status(status) => {
                if status == client::CONNECTION_LOST && !session.reconnecting {
                    session.reconnecting = true;
                    session
                        .log
                        .add(server_log::Tone::Left, "", "Connection lost");
                    sounds_due.push(sounds::Sound::ConnectionLost.into());
                    // Several servers going at once are one lost connection.
                    let now = Instant::now();
                    let first = self.dropped_at.replace(now).is_none_or(|at| {
                        now.duration_since(at) > std::time::Duration::from_secs(60)
                    });
                    if first {
                        self.recap.note(Metric::Drops, 1, recap::Wall::now());
                    }
                }
                let before = self.ui.fullscreen.take_if(|_| active);
                session.lose_streams(before);
                session.catalog_seen = false;
                // Back, the channel is read again for what was said meanwhile, which goes after
                // what you saw before the drop.
                session.share.set(false, 0, Instant::now());
                session.chat.rejoin();
                session.streaming.reset();
                session.clear_client_details();
                session.client_usage.clear();
                session.member_stats.clear();
                session.client_health.clear();
                session.connection_health = usage::SteadyHealth::default();
                session.limited = false;
                session.talking.clear();
                session.music_bots.clear();
                session.connection_history = ConnectionHistory::new();
                session.password_channel = None;
                session.channel_password.clear();
                session.status = status;
                session.connected = false;
                session.network_usage.stop();
                session.connection_usage = usage::ConnectionUsage::default();
            }
            // Nothing to hear or show beyond the strip: the attempts come quietly until one
            // gets through, which "Reconnected" says.
            client::Event::Reconnecting { wait, cause } => {
                session.outage = (!session.connected).then(|| Outage {
                    cause,
                    next_try: Instant::now() + wait,
                });
                self.show_one_that_is_up();
            }
            client::Event::Connected(detail) => {
                session.outage = None;
                let back = std::mem::take(&mut session.reconnecting);
                session.role_icons.reconnected();
                if !loopback {
                    let (sound, words) = if back {
                        (sounds::Sound::Reconnected, "Reconnected")
                    } else {
                        (sounds::Sound::Connected, "Connected")
                    };
                    session.log.add(server_log::Tone::Arrived, "", words);
                    sounds_due.push(sound.into());
                }
                session.connected = true;
                session.detail = detail;
                session.history_due = session.chat.needs_restoring();
                session.resume_until = Some(Instant::now() + RESUME_CHANNEL_WAIT);
                // The tree folds as you left it on this server.
                if let Some(folded) = self
                    .saved
                    .as_ref()
                    .and_then(|saved| saved.collapsed_channels.get(session.address.trim()))
                {
                    session.collapsed_channels = folded.iter().copied().collect();
                }
                if let Some(open) = self
                    .saved
                    .as_ref()
                    .and_then(|saved| saved.open_sections.get(session.address.trim()))
                {
                    session.open_sections = open.iter().copied().collect();
                }
                if let Some(closed) = self
                    .saved
                    .as_ref()
                    .and_then(|saved| saved.closed_sections.get(session.address.trim()))
                {
                    session.closed_sections = closed.iter().copied().collect();
                }
                let take_over = std::mem::take(&mut session.activate_on_connect);
                // A new session starts muted; restore the microphone as it was, before a
                // restart or when you last left this server. A connection that came back by
                // itself still has it as you set it.
                let left = self
                    .saved
                    .as_ref()
                    .filter(|_| !back && self.mic_start == settings::MicStart::AsLeft)
                    .and_then(|saved| saved.mic_left.get(session.address.trim()))
                    .map(|left| (left.muted, left.deafened));
                let mic = session.mic.take();
                let restored = mic.map(|mic| (mic.muted, mic.deafened)).or(left);
                self.alerts.recover_in(id.0, Source::Connection);
                let address = session.address.trim().to_owned();
                self.alerts.recover_at(&address);
                if let Some((muted, deafened)) = restored
                    && !loopback
                {
                    if !muted {
                        self.set_muted(id, false);
                    }
                    if deafened {
                        self.set_deafened(id, true);
                    }
                }
                if mic.is_some() && !loopback {
                    self.note_microphone(id);
                }
                let mode = self.transmission.mode;
                if let Some(session) = self.session_mut(id) {
                    session.status = if loopback {
                        "Local microphone test — only you can hear this"
                    } else if session.muted || session.deafened {
                        "Connected — microphone starts muted"
                    } else if mode == transmission::Mode::PushToTalk {
                        "Connected — hold push-to-talk to talk"
                    } else {
                        "Connected — microphone starts on"
                    }
                    .into();
                }
                // Full screen isn't taken away for it: the server waits on the rail.
                if take_over && self.ui.fullscreen.is_none() {
                    self.activate(Some(id));
                }
                self.show_one_that_is_up();
                if !back {
                    self.microphone_came_on(id);
                }
            }
            client::Event::State(state) => {
                let channel_changed = session.state.current.as_ref().map(|channel| channel.id)
                    != state.current.as_ref().map(|channel| channel.id);
                sounds_due.extend(channel_sound(session, &state).map(sounds::Heard::from));
                if session.state.silenced != state.silenced {
                    tracing::info!(target: "flexspeak::connection", session = id.0, silenced = state.silenced, "channel's talk power");
                }
                // Sharing ends as you leave a channel, and so does waiting to share there. A
                // connection that has just come back doesn't say yet which one you are in.
                if let Some(channel) = &state.current
                    && session
                        .reshare
                        .take_if(|reshare| {
                            let there = channel.id == reshare.channel;
                            let left = reshare.reached && !there;
                            reshare.reached |= there;
                            left
                        })
                        .is_some()
                {
                    self.alerts.begin_in(id.0, Source::StreamResume);
                }
                if channel_changed {
                    session.catalog_seen = false;
                    session.catalog_quiet = Some(Instant::now() + ALREADY_LIVE);
                    session.client_usage.clear();
                    session.client_health.clear();
                    if let Some(channel) = &state.current {
                        session.share.entered(channel.id, Instant::now());
                    }
                } else {
                    let sampled = |id: &u16| {
                        state
                            .current_members()
                            .iter()
                            .any(|member| member.id == *id && !member.is_self)
                    };
                    session.client_usage.retain(|id, _| sampled(id));
                    session.client_health.retain(|id, _| sampled(id));
                }
                if session.expanded_client.is_some_and(|id| {
                    channel_changed || !state.current_members().iter().any(|member| member.id == id)
                }) {
                    session.clear_client_details();
                }
                let present = |id: &u16| {
                    state
                        .channels
                        .iter()
                        .any(|channel| channel.members.iter().any(|member| member.id == *id))
                };
                session.selected_members.retain(present);
                if session
                    .poke
                    .as_ref()
                    .is_some_and(|draft| !present(&draft.id))
                {
                    session.poke = None;
                }
                if session.moderation.as_mut().is_some_and(|draft| {
                    draft.ids.retain(present);
                    draft.ids.is_empty()
                }) {
                    session.moderation = None;
                }
                if session.group_edit.as_mut().is_some_and(|draft| {
                    draft.ids.retain(present);
                    draft.ids.is_empty()
                }) {
                    session.group_edit = None;
                }
                session.state = state;
                if let Some(channel) = &session.state.current {
                    session.chat.enter(channel.id, channel.title());
                }
                // Someone the tree shows as a person is written to there, and not at all once
                // they leave it, whoever has their client number by then.
                for member in session
                    .state
                    .channels
                    .iter()
                    .flat_map(|channel| &channel.members)
                    .filter(|member| !member.is_self && !member.system)
                {
                    session.chat.saw(&client::chat_key(&member.uid, member.id));
                }
                // Lines that name you stand out, under the name you have now.
                if let Some(me) = session
                    .state
                    .current_members()
                    .iter()
                    .find(|member| member.is_self)
                {
                    let name = me.name.clone();
                    session.chat.set_me(&name);
                }
                let mut join = None;
                // The server says where you are before the whole channel list has arrived, so
                // the channel to go to is waited for, and given up on once it's clearly gone.
                let wanted = session.resume.as_ref().map(|resume| resume.channel);
                let due = session.connected
                    // Asking for the channel you were put in is refused with an error.
                    && session.state.current.is_some()
                    && wanted.is_some_and(|channel| {
                        channel.is_none_or(|channel| {
                            session.state.channels.iter().any(|listed| listed.id == channel)
                        }) || session
                            .resume_until
                            .is_some_and(|until| Instant::now() >= until)
                    });
                if due
                    && let Some(resume) = session.resume.take()
                    && let Some(channel) = resume.channel
                {
                    // Kept whether the server placed you there or the join below takes you, so
                    // the next update's restart can return to a protected channel too.
                    if !resume.channel_password.is_empty() {
                        session.channel_secret = Some((channel, resume.channel_password.clone()));
                    }
                    if session.state.current.as_ref().map(|channel| channel.id) != Some(channel)
                        && session.can_request_join(loopback, channel)
                    {
                        join = Some((channel, resume.channel_password));
                    }
                }
                if session
                    .password_channel
                    .is_some_and(|channel| !session.can_request_join(loopback, channel))
                {
                    session.password_channel = None;
                    session.channel_password.clear();
                }
                if let Some((channel, password)) = join {
                    // Going to your default channel, or back after an update, isn't something
                    // to announce.
                    if let Some(session) = self.session_mut(id) {
                        session.quiet_channel_change = true;
                    }
                    self.alerts.begin_in(id.0, Source::Join);
                    self.send_to(id, client::Command::Join(channel, password));
                }
            }
            client::Event::Talking(talking) => session.talking = talking,
            client::Event::MusicBots(bots) => session.music_bots = bots,
            client::Event::Whispers { from, last } => self.whispered(id, from, last),
            client::Event::PermissionDenied => {
                sounds_due.push(sounds::Sound::InsufficientPermissions.into());
            }
            client::Event::Chat(message) => {
                if Self::counts_as_message(&message) {
                    self.recap.note(Metric::Messages, 1, recap::Wall::now());
                }
                let channel = session
                    .state
                    .current
                    .as_ref()
                    .map_or_else(String::new, |channel| channel.title().to_owned());
                if let Some(card) = monster::Unboxed::parse(&message.text) {
                    unboxed = Some((message.sender, message.own, card));
                }
                // A channel line goes to the shared history as the server sent it, so every
                // app there sends the same words. Your own goes once the server sends it back.
                // Not while the tree is behind where the connection says you are: the line would
                // be kept for the channel you left.
                let shared = (message.scope == chat::Scope::Channel
                    && message.channel == session.chat.here
                    && session.share.is_on())
                .then(|| {
                    (
                        message.uid.clone(),
                        message.from.clone(),
                        message.text.clone(),
                    )
                });
                arrived = session.chat.receive(message, &channel).cloned();
                if let Some((uid, from, text)) = shared {
                    let key = chat_share::key();
                    let here = session.chat.here;
                    // A late copy of a line already shown has no line of its own to mark.
                    if session
                        .share
                        .heard(key, here, &uid, &from, &text, Instant::now())
                        && let Some(entry) = &arrived
                    {
                        session.chat.sending(entry.id, key);
                    }
                }
            }
            client::Event::Poked {
                from,
                key,
                sender,
                message,
            } => {
                session.chat.wrote(&key, sender);
                session.chat.poke(key.clone(), &from, false, &message);
                (self.recap).note(Metric::PokesGot, 1, recap::Wall::now());
                // Its words as a chat line shows them, without the BBCode around them.
                let message = chat::plain(&message);
                sounds_due.push(sounds::Sound::Poke.into());
                // A poke always notifies, in front or not, and never waits for an earlier one.
                poke_toast = Some(Toast {
                    title: format!("{from} poked you{on}"),
                    body: if message.is_empty() {
                        "Open Flexspeak to reply.".to_owned()
                    } else {
                        message.clone()
                    },
                    about: notify::About::Poke(id, key.clone()),
                });
                if session.pokes.len() >= 10 {
                    session.pokes.remove(0);
                }
                session.pokes.push(Poke { from, key, message });
                if !active {
                    session.unseen_pokes = session.unseen_pokes.saturating_add(1);
                }
            }
            client::Event::Done(source) => self.alerts.recover_in(id.0, source),
            client::Event::Streaming(event) => {
                let share_sounds = viewer_sounds(&session.streaming.sharing.shares, &event);
                if let Some(name) =
                    asked_to_watch(&session.streaming.sharing.shares, &event).first()
                {
                    toast = Some(Toast {
                        title: format!("{name} asked to watch your stream{on}"),
                        body: "Open Flexspeak to let them in.".into(),
                        about: notify::About::Watch(id),
                    });
                }
                for sound in &share_sounds {
                    let words = match sound {
                        sounds::Sound::StreamStarted => "started sharing",
                        sounds::Sound::StreamStopped => "stopped sharing",
                        _ => continue,
                    };
                    session.log.add(server_log::Tone::Stream, "You", words);
                }
                sounds_due.extend(share_sounds.into_iter().map(sounds::Heard::from));
                if let streaming::Event::Catalog(catalog) = &event {
                    let auto = auto_watch_streams(session, catalog, &self.auto_watch);
                    sounds_due.extend(
                        stream_changes(session, catalog)
                            .into_iter()
                            .map(sounds::Heard::from),
                    );
                    // Streams play only on the server on screen: the others are watched once
                    // you are there.
                    if active && session.connected {
                        rewatch_streams = session.watch_again(catalog, Instant::now());
                        if !(rewatch_streams.is_empty() && auto.is_empty()) {
                            tracing::info!(
                                target: "flexspeak::stream",
                                session = id.0,
                                watched_before = rewatch_streams.len(),
                                always_watched = auto.len(),
                                "streams open by themselves"
                            );
                        }
                        for stream in auto {
                            if !rewatch_streams.contains(&stream) {
                                session.show_what_opens(&stream);
                                rewatch_streams.push(stream);
                            }
                        }
                    } else {
                        let auto = auto.into_iter().map(Again::Stream).collect();
                        session.expect(auto, REWATCH_WAIT);
                    }
                }
                // A streamer's stream starts at the volume saved for them, and muted if that
                // is how you left it. From there each of their streams has its own.
                if let streaming::Event::State { stream, .. } = &event
                    && !session.streaming.volumes.contains_key(&stream.id)
                    && let Some(uid) = session
                        .state
                        .channels
                        .iter()
                        .flat_map(|channel| &channel.members)
                        .find(|member| member.id == stream.publisher && !member.uid.is_empty())
                        .map(|member| &member.uid)
                {
                    let volume = self.stream_volumes.get(uid).copied();
                    if self.stream_muted.contains(uid) {
                        session
                            .streaming
                            .start_muted(&stream.id, volume.unwrap_or(100));
                    } else if let Some(volume) = volume {
                        session.streaming.volumes.insert(stream.id.clone(), volume);
                    }
                }
                // As the connection drops, its streams end one by one before it says so itself, and
                // the list of streams empties. Here all are still there to be noted, one that
                // broke off and waits to be tried again too, and go together. One by one, the last
                // would count as all there is, and come out of hiding for it.
                if matches!(event, streaming::Event::Lost) {
                    let before = self.ui.fullscreen.take_if(|_| active);
                    session.lose_streams(before);
                    session.streaming.clear_picture();
                }
                // Your own Stop forgets the stream first, so only an end you didn't ask for
                // finds it still on screen.
                let on_screen = matches!(&event, streaming::Event::State { generation, .. }
                    if session.streaming.watching.iter().any(|w| w.generation == *generation));
                // A picture that broke off keeps its place while it is tried again.
                let broke_off = session.streaming.broke_off(&event);
                let mut by_hand = false;
                if let streaming::Event::State { stream, .. } = &event {
                    let watch = session.streaming.watching(&stream.id);
                    by_hand = watch.is_some_and(|watch| watch.comeback.by_hand);
                    if broke_off {
                        session.streaming.hold(&stream.id);
                    }
                }
                if !broke_off {
                    session.streaming.update(event.clone());
                }
                match &event {
                    streaming::Event::State {
                        phase,
                        detail,
                        stream,
                        ..
                    } => match phase {
                        // A picture that broke off, and someone you auto-watch, is tried again a
                        // few times before you hear of it, unless they said no.
                        streaming::Phase::Failed => {
                            if streaming::publisher_said_no(detail)
                                || !self.retry_failed_watch(id, stream, broke_off, by_hand)
                            {
                                if let Some(session) = self.session_mut(id)
                                    && broke_off
                                {
                                    session.streaming.forget(&stream.id);
                                }
                                self.raise_for(id, Source::StreamWatch, detail)
                            }
                        }
                        streaming::Phase::Stopped
                            if on_screen && !streaming::ended_as_expected(detail) =>
                        {
                            self.raise_for(id, Source::StreamEnded, detail)
                        }
                        streaming::Phase::Receiving => {
                            self.alerts.recover_in(id.0, Source::StreamWatch)
                        }
                        _ => {}
                    },
                    streaming::Event::Notice(detail) if !detail.is_empty() => {
                        self.raise_for(id, Source::StreamDiscovery, detail)
                    }
                    _ => {}
                }
            }
            client::Event::Transmitting(value) => session.transmitting = value,
            client::Event::Meter {
                level,
                sent,
                received,
                audio_buffer_bytes,
            } => {
                session.sent = sent;
                session.received = received;
                if active {
                    self.level = level;
                    self.audio_buffer_bytes = audio_buffer_bytes;
                }
            }
            client::Event::ChatRefused(number, detail) => {
                // A file's refused line lists the file again, so its link isn't lost.
                if let Some(file) = session.chat.refused(number, tabs) {
                    session
                        .files
                        .refused(file, "The server didn't take its line.".into());
                }
                self.raise_for(id, Source::Chat, detail)
            }
            client::Event::Welcome { server, lines } => {
                session.chat.welcome(&server, &lines);
            }
            client::Event::Warning { source, detail } => {
                // A refused change must not keep showing as ticked.
                if matches!(source, Source::Groups | Source::Flood)
                    && let Some(draft) = &mut session.group_edit
                {
                    draft.wanted.clear();
                    draft.channel_group = None;
                }
                self.raise_for(id, source, detail)
            }
            client::Event::Icon(icon, bytes) => {
                let uid = &session.state.server_uid;
                let folder = self.settings_path.as_deref();
                let folder = folder.map(|settings| role_icons::folder(settings, uid));
                if let Some(bytes) = bytes {
                    return Task::Perform(Box::new(move || {
                        let picture = role_icons::keep(folder.as_deref(), icon, &bytes);
                        let here = picture.map(|picture| (icon, picture));
                        Message::RoleIcons(id, here.into_iter().collect(), Vec::new())
                    }));
                }
            }
            client::Event::Limited => session.limited = true,
            client::Event::Recovered(source) => {
                if source == Source::Flood {
                    session.limited = false;
                }
                match source.server_scoped() {
                    true => self.alerts.recover_in(id.0, source),
                    false => self.alerts.recover(source),
                }
            }
            client::Event::Controls { confirmed, pending } => {
                session.server_controls = confirmed;
                session.controls_pending = pending;
            }
            client::Event::Refused(refusal) => session.refusal = Some(refusal),
            client::Event::ChannelPasswordRequired(channel) => {
                if session.can_request_join(loopback, channel) {
                    session.password_channel = Some(channel);
                    session.channel_password.clear();
                    session.password_error =
                        Some("The channel password was missing or incorrect.".into());
                    if active {
                        return Task::Focus(ui::Field::ChannelPassword);
                    }
                }
            }
            client::Event::Usage {
                network,
                connection,
            } => {
                session.network_usage = network;
                session.connection_usage = connection;
                session
                    .connection_health
                    .update(connection.health(), Instant::now());
                if session.connected && !loopback {
                    session.connection_history.push(Instant::now(), connection);
                    let silent = connection
                        .server_silent_seconds
                        .is_some_and(|seconds| seconds >= 3);
                    self.pace
                        .report(id.0, connection.ping_ms, silent, Instant::now());
                }
            }
            client::Event::MemberStats { id: client, stats } => {
                if session.connected {
                    session.member_stats.insert(client, (Instant::now(), stats));
                }
            }
            client::Event::ClientUsage { id: client, result } => {
                if session.connected
                    && session
                        .state
                        .current_members()
                        .iter()
                        .any(|member| member.id == client && !member.is_self)
                {
                    if session.expanded_client == Some(client)
                        && let Ok(sample) = result
                    {
                        let now = Instant::now();
                        session.client_history.push(now, sample.sample(now));
                    }
                    match &result {
                        Ok(sample) => {
                            let now = Instant::now();
                            session
                                .client_health
                                .entry(client)
                                .or_default()
                                .update(sample.sample(now).health(), now);
                        }
                        Err(_) => {
                            session.client_health.remove(&client);
                        }
                    }
                    session.client_usage.insert(client, result);
                }
            }
            client::Event::Stopped(error) => {
                // Name the server before it goes, so its alert isn't taken for the active one's.
                // Filed under its address, so connecting there again clears it.
                // A session that was reconnecting had been connected: that is a drop too.
                let (address, name, was_connected, refusal, tried) = (
                    session.address.trim().to_owned(),
                    session.title().to_owned(),
                    session.connected || session.reconnecting,
                    session.refusal.take(),
                    !session.password.is_empty(),
                );
                let brought = session.identity.is_some();
                self.alerts.close_server(id.0);
                self.pace.hung_up(id.0);
                let audio_failed = matches!(error, Some((Source::Audio, _)));
                let saved = self
                    .servers
                    .iter()
                    .position(|server| server.address.trim() == address);
                match error {
                    // A refused password asks for the right one instead of reporting a failure.
                    Some((Source::Connection, _))
                        if !loopback
                            && refusal == Some(client::Refusal::Password)
                            && saved.is_some() =>
                    {
                        let index = saved.unwrap_or_default();
                        self.server_password_prompt = Some(ServerPasswordPrompt {
                            index,
                            title: name,
                            password: String::new(),
                            remember: !self.servers[index].password.is_empty(),
                            error: tried.then(|| "That password wasn't accepted.".into()),
                        });
                        self.ui.prompt_password.focused = true;
                    }
                    Some((Source::Connection, detail)) if !loopback => {
                        let source = if was_connected {
                            Source::Dropped
                        } else {
                            Source::Connection
                        };
                        match refusal {
                            Some(refusal) => self.alerts.raise_refused_at(
                                &address,
                                Some(name),
                                source,
                                match refusal {
                                    client::Refusal::IdentityInUse if brought => {
                                        client::IDENTITY_ELSEWHERE
                                    }
                                    _ => refusal.sentence(),
                                },
                                &detail,
                                !refusal.deliberate(),
                            ),
                            None => self.alerts.raise_at(&address, Some(name), source, detail),
                        }
                    }
                    Some((source, detail)) => self.alerts.raise(source, detail),
                    None => {}
                }
                if active {
                    let next = self.next_active(id);
                    let settling = self.settling;
                    self.activate(next);
                    // You didn't choose that one either, so it goes on if it isn't up.
                    self.settling = settling && !self.server().connected;
                }
                let by_itself = !self.sessions[index].stopping && !active;
                self.ui.rail_kept |= by_itself && self.sessions.len() == 2;
                self.sessions.remove(index);
                self.whisper_server_gone(id);
                self.disconnect_prompt.take_if(|asked| *asked == id);
                // Nothing is left to read there. Its notifications still go when you're back.
                for missed in &mut self.missed {
                    if missed.session == id {
                        missed.count = 0;
                    }
                }
                if self.sessions.is_empty() {
                    // The devices close with the last server, and with them what was wrong.
                    self.alerts.recover(Source::AudioFallback);
                    if !audio_failed {
                        self.alerts.recover(Source::Audio);
                    }
                    self.ptt.store(false, Ordering::Release);
                    self.level = 0.0;
                    self.audio_buffer_bytes = 0;
                    self.loopback = false;
                    self.resume = None;
                    self.settling = false;
                    self.ui.rail_kept = false;
                    self.home.status = "Disconnected".into();
                    if self.closing {
                        return Task::Exit;
                    }
                }
            }
        }
        for stream in rewatch_streams {
            self.send_to(id, client::Command::WatchStream(stream));
        }
        for sound in sounds_due {
            self.play_sound_from(id, sound);
        }
        if toast.is_some() {
            self.background_attention(Some(id), toast);
        }
        if let Some(toast) = poke_toast {
            if !self.window_focused {
                window_place::flash(true);
            }
            self.show_toast(toast);
        }
        if told {
            self.note_own_name(id);
        }
        let role_icons = told.then(|| self.role_icons_due(id)).flatten();
        if restore
            && !self.loopback
            && let Some(session) = self.session_mut(id)
            && session.connected
            && !session.state.server_uid.is_empty()
        {
            session.history_due = false;
            self.chat_restore(id);
        }
        if let Some(entry) = arrived {
            self.chat_arrived(id, entry);
        }
        if let Some((client, own, card)) = unboxed {
            // A card opened is a can drunk: their level beside their name is out of date.
            if !own {
                self.levels.stale(Instant::now());
            }
            return self.card_heard(id, client, own, card);
        }
        role_icons.unwrap_or_else(Task::none)
    }

    /// Your caffeine at `now` (Unix seconds), from your own cans.
    fn own_caffeine(&self, now: i64) -> monster::Caffeine {
        monster::Caffeine::new(&self.monster.cans, now).weighing(self.caffeine_weight)
    }

    /// The level to show beside this member's name, in mg: yours from your cans, anyone
    /// else's from what the collection server told. `None` when the setting is off, nothing
    /// is known, or there is next to none.
    fn caffeine_beside(&self, member: &client::Member, now: i64) -> Option<f32> {
        if !self.caffeine.beside_names {
            return None;
        }
        let level = if member.is_self {
            self.own_caffeine(now).mg(now)
        } else {
            self.levels.of(&member.uid, now)?.mg(now)
        };
        (level >= monster::CAFFEINE_TRACE_MG).then_some(level)
    }

    /// Works out again when your level falls under the notice's, after your cans or the
    /// switches changed. Heading back above it, or switched off, a notice still up goes away.
    fn watch_caffeine(&mut self) {
        let now = chrono::Utc::now().timestamp();
        let own = self.own_caffeine(now);
        let low = self.caffeine.low() as f32;
        self.caffeine_low_at = self
            .caffeine
            .low_notice
            .then(|| own.falls_below(low, now))
            .flatten();
        // A can just opened is still under it, and on its way back over.
        if !self.caffeine.low_notice || self.caffeine_low_at.is_some() {
            self.caffeine_low = false;
        }
    }

    /// What the caffeine estimate needs done at this tick: the low notice once its time has
    /// come, and a request for the levels of the people in view when one is due.
    fn caffeine_tick(&mut self, now: Instant) -> Vec<Message> {
        let mut due = Vec::new();
        if self
            .caffeine_low_at
            .is_some_and(|at| chrono::Utc::now().timestamp() >= at)
        {
            due.push(Message::CaffeineLow);
        }
        if self.caffeine.beside_names && self.monster.online() && self.monster.session.is_some() {
            let members: Vec<&str> = self
                .sessions
                .iter()
                .chain(std::iter::once(&self.home))
                .filter(|session| session.connected)
                .flat_map(|session| &session.state.channels)
                .flat_map(|channel| &channel.members)
                .filter(|member| !member.is_self && !member.uid.is_empty())
                .map(|member| member.uid.as_str())
                .collect();
            if let Some(query) = self.levels.request(&members, now) {
                due.push(Message::CaffeineAsk(query));
            }
        }
        due
    }

    /// Asks the collection server when the people in view drank their recent cans.
    fn ask_levels(&mut self, query: backend_api::api::CaffeineQuery) -> Task {
        let Some(base) = self.monster.server.clone() else {
            return Task::none();
        };
        let server = backend_api::Server::new(&base, self.monster.session.clone());
        Task::perform(
            async move { server.caffeine(&query).await },
            Message::CaffeineLevels,
        )
    }

    /// Someone's card line arrived: their row lights up and, for anyone but you, the chime
    /// plays (you heard the whole reveal already).
    fn card_heard(
        &mut self,
        id: hub::SessionId,
        client: u16,
        own: bool,
        card: monster::Unboxed,
    ) -> Task {
        let Some(session) = self.session_mut(id) else {
            return Task::none();
        };
        let deafened = session.deafened;
        session
            .unboxed
            .insert(client, monster::Lit::new(card.clone()));
        if !own && !deafened && self.active == Some(id) {
            self.unbox_sound = Some(reveal_sound::play_chime(
                card.rarity,
                self.output.clone(),
                self.playback_volume.percent(),
            ));
        }
        if std::mem::replace(&mut self.unbox_ticking, true) {
            return Task::none();
        }
        Self::unbox_tick()
    }

    // ---- chat history ----
    /// Runs `work` on the history file, opening it on first use. A failure is reported once
    /// and the file is then left alone until the app restarts. `forced` works on it even
    /// while keeping history is switched off, as clearing it must. A tooling run (`--snap`,
    /// `--scene`, …) never opens it: its lines are made up, and would join the real history.
    fn with_history<T>(
        &mut self,
        forced: bool,
        work: impl FnOnce(&mut chat_store::Store) -> anyhow::Result<T>,
    ) -> Option<T> {
        if self.chat_store_failed || ui::tooling() || !(forced || self.chat_options.history) {
            return None;
        }
        let result = match &mut self.chat_store {
            Some(store) => work(store),
            None => {
                let path = self
                    .settings_path
                    .as_deref()?
                    .parent()?
                    .join(chat_store::FILE);
                chat_store::Store::open(&path).and_then(|mut store| {
                    let value = work(&mut store);
                    self.chat_store = Some(store);
                    value
                })
            }
        };
        match result {
            Ok(value) => Some(value),
            Err(error) => {
                self.chat_store = None;
                self.chat_store_failed = true;
                self.alerts.raise(
                    Source::ChatHistory,
                    format!("{error:#}. Messages are kept until you quit."),
                );
                None
            }
        }
    }

    /// What a server's history is filed under: the server's own identity, so one reached by
    /// another address or a changed port keeps its conversations. Until the server has said
    /// who it is, the address it is connected by, as every history was filed before.
    fn history_key(session: &ServerSession) -> String {
        match session.state.server_uid.as_str() {
            "" => Self::address_key(session),
            uid => format!("ts:{uid}"),
        }
    }

    /// The address a server is connected by, as histories were filed before servers were
    /// told apart by their identity.
    fn address_key(session: &ServerSession) -> String {
        session.address.trim().to_ascii_lowercase()
    }

    /// Writes the lines added since the last time to the history on disk, takes out the ones
    /// taken back since, and notes which channels have a tab.
    fn chat_persist(&mut self) {
        for index in 0..self.sessions.len() {
            let chat = &mut self.sessions[index].chat;
            let lines = if chat.has_unsaved() {
                chat.unsaved()
            } else {
                Vec::new()
            };
            let forgotten = chat.forgotten();
            let tabs = chat.tabs();
            if self.loopback || (lines.is_empty() && forgotten.is_empty() && tabs.is_none()) {
                continue;
            }
            let server = Self::history_key(&self.sessions[index]);
            self.with_history(false, |store| {
                if !lines.is_empty() {
                    store.append(&server, &lines)?;
                }
                if !forgotten.is_empty() {
                    store.forget(&server, &forgotten)?;
                }
                match &tabs {
                    Some(tabs) => store.keep_tabs(&server, tabs),
                    None => Ok(()),
                }
            });
        }
    }

    /// Brings a server's saved conversations back when it first connects, once it has said
    /// who it is. What was kept under the address it is reached by joins its identity's.
    fn chat_restore(&mut self, id: hub::SessionId) {
        let Some((server, address)) = self
            .session(id)
            .map(|session| (Self::history_key(session), Self::address_key(session)))
        else {
            return;
        };
        let history = self.with_history(false, |store| {
            store.refile(&address, &server)?;
            store.load(&server)
        });
        if let Some(history) = history
            && let Some(session) = self.session_mut(id)
        {
            session.chat.restore(history);
        }
    }

    /// Remembers that a conversation's tab was closed, or opened again.
    fn chat_tab(&mut self, scope: &chat::Scope, closed: bool) {
        let server = Self::history_key(self.server());
        let scope = scope.clone();
        self.with_history(false, |store| match closed {
            true => store.close(&server, &scope),
            false => store.reopen(&server, &scope),
        });
    }

    // ---- shared channel history ----
    /// Your own uid on a server, as the server writes it, once it has listed you.
    fn own_uid(session: &ServerSession) -> Option<String> {
        session
            .state
            .channels
            .iter()
            .flat_map(|channel| &channel.members)
            .find(|member| member.is_self)
            .and_then(|member| monster::server_uid(&member.uid))
    }

    /// The public key of Flexspeak's own identity, read on first use.
    fn own_key(&mut self) -> Option<tsproto_types::crypto::EccKeyPubP256> {
        if self.own_key.is_none() {
            // Tests set it, rather than make an identity in this computer's own folder.
            let key = if cfg!(test) {
                None
            } else {
                client::load_identity()
                    .map_err(|error| {
                        tracing::warn!(
                            "Shared channel history can't read Flexspeak's identity: {error:#}"
                        );
                    })
                    .ok()
                    .map(|identity| identity.key().to_pub())
            };
            self.own_key = Some(key);
        }
        self.own_key.clone().flatten()
    }

    /// Why a server's channel history isn't shared just now, or `None` when it is. An empty
    /// reason is a moment's wait: connecting, or the backend not asked yet.
    fn share_blocked(
        &self,
        session: &ServerSession,
        backend: Option<&'static str>,
    ) -> Option<&'static str> {
        if !self.chat_options.shared_history {
            return Some("switched off in Settings");
        }
        if backend.is_none() && session.history_due {
            return Some("");
        }
        backend
    }

    /// Why the backend can't serve a server's chat just now, or `None` when it can: share its
    /// channel history, or take the files sent there. An empty reason is a moment's wait:
    /// connecting, or the backend not asked yet.
    fn backend_blocked(
        &self,
        session: &ServerSession,
        key: Option<&tsproto_types::crypto::EccKeyPubP256>,
    ) -> Option<&'static str> {
        if !self.monster.online() || self.monster.session.is_none() {
            return Some("signed out");
        }
        if self.loopback
            || !session.connected
            || session.stopping
            || session.state.current.is_none()
        {
            return Some("");
        }
        // Its WebQuery may write the server's uid either way; both come from the same key.
        match self.chat_server.uid() {
            None => return Some(""),
            Some(uid) if uid != session.state.server_uid6 && uid != session.state.server_uid => {
                return Some("not the server the backend keeps it for");
            }
            Some(_) => {}
        }
        let Some(own) = session
            .state
            .channels
            .iter()
            .flat_map(|channel| &channel.members)
            .find(|member| member.is_self)
        else {
            return Some("");
        };
        // TeamSpeak 6 shows your row by a uid the account doesn't keep, so the key decides.
        let linked = self.monster.linked(&own.uid)
            || key.is_some_and(|key| self.monster.linked_key(key, &own.uid));
        if !linked {
            return Some("the identity in use isn't linked to your account");
        }
        None
    }

    /// What the backend's part in chat needs done at this tick: asking the backend which server
    /// it keeps, sharing starting or stopping on each server, the reads and saves due, and the
    /// next file to send.
    fn chat_share_tick(&mut self, now: Instant) -> Task {
        let wanted = self.monster.online()
            && self.monster.session.is_some()
            && !self.loopback
            && self.sessions.iter().any(|session| session.connected);
        let mut tasks = Vec::new();
        if self.chat_server.due(wanted, now) {
            tasks.push(self.ask_chat_server());
        }
        let own = if wanted && self.chat_server.uid().is_some() {
            self.own_key()
        } else {
            None
        };
        let files = self.chat_server.files();
        for index in 0..self.sessions.len() {
            let session = &self.sessions[index];
            let key = session.identity.as_ref().or(own.as_ref());
            let backend = self.backend_blocked(session, key);
            let blocked = self.share_blocked(&self.sessions[index], backend);
            let session = &mut self.sessions[index];
            session.files_ready = files && backend.is_none();
            let here = session.chat.here;
            session.share.set(blocked.is_none(), here, now);
            // Whether it's on, or why not, when that changes; a moment's wait isn't news.
            let state = blocked.unwrap_or("on");
            if !state.is_empty() && state != session.share_logged {
                session.share_logged = state;
                match blocked {
                    None => tracing::info!(
                        session = session.id.0,
                        "Shared channel history is on for this server"
                    ),
                    // Settings and signing in explain themselves; the rest is worth knowing.
                    Some(why @ ("switched off in Settings" | "signed out")) => tracing::debug!(
                        session = session.id.0,
                        "Shared channel history is off for this server: {why}"
                    ),
                    Some(why) => tracing::info!(
                        session = session.id.0,
                        "Shared channel history is off for this server: {why}"
                    ),
                }
            }
            let (id, generation) = (session.id, session.share.generation());
            for effect in session.share.tick(now) {
                tasks.push(self.chat_share_send(id, generation, effect));
            }
            tasks.push(self.chat_files_next(id));
        }
        Task::batch(tasks)
    }

    // ---- files sent in chat ----

    /// Files and folders dropped on the chat, pasted or picked: each waits in the message box, to
    /// go with the next message to wherever the box points then. One that can't go says why now.
    fn chat_stage_files(&mut self, paths: Vec<PathBuf>) -> Task {
        let Some(id) = self.active else {
            return Task::none();
        };
        self.begin_alert(Source::Chat);
        let mut tasks = Vec::new();
        for path in paths {
            let name = path
                .file_name()
                .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
            let staged = match std::fs::metadata(&path) {
                Ok(meta) if meta.is_file() => {
                    self.chat_stage(id, chat_files::Source::Path(path), name, meta.len())
                }
                Ok(_) => {
                    // A drive has no name of its own: it goes under its letter.
                    let name = if name.is_empty() {
                        let path = path.to_string_lossy();
                        path.chars().filter(|c| c.is_alphanumeric()).collect()
                    } else {
                        name
                    };
                    self.chat_stage(id, chat_files::Source::Folder(path), name, 0)
                }
                Err(error) => Err(format!("{name} can't be read: {error}")),
            };
            match staged {
                Ok(task) => tasks.push(task),
                Err(why) => self.raise_for(id, Source::Chat, why),
            }
        }
        Task::batch(tasks)
    }

    /// A picture pasted into the message box: it waits there as a PNG named for when it was
    /// pasted.
    fn chat_stage_image(&mut self, png: Arc<[u8]>) -> Task {
        let Some(id) = self.active else {
            return Task::none();
        };
        self.begin_alert(Source::Chat);
        let name = format!(
            "Pasted image {}.png",
            chrono::Local::now().format("%Y-%m-%d %H.%M.%S")
        );
        let size = png.len() as u64;
        match self.chat_stage(id, chat_files::Source::Bytes(png), name, size) {
            Ok(task) => task,
            Err(why) => {
                self.raise_for(id, Source::Chat, why);
                Task::none()
            }
        }
    }

    /// Puts a file in a server's message box, beside what is written there, and has a
    /// picture's thumbnail decoded or a folder counted. The box takes the keyboard, so Enter
    /// sends it.
    fn chat_stage(
        &mut self,
        id: hub::SessionId,
        source: chat_files::Source,
        name: String,
        size: u64,
    ) -> Result<Task, String> {
        let Some(session) = self.session_mut(id) else {
            return Ok(Task::none());
        };
        Self::files_can_go(session)?;
        if session.chat.attached.len() >= chat_files::LISTED {
            return Err(format!(
                "A message can carry {} files. Send these first, then add {name}.",
                chat_files::LISTED
            ));
        }
        let file = session.staged.add(source.clone(), name.clone(), size)?;
        session.chat.attached.push(file);
        let wanted = session.staged.wanted(file);
        if self.active == Some(id) {
            self.ui.chat_input.focused = self.chat_showing();
        }
        if let chat_files::Source::Folder(folder) = source {
            return Ok(Task::stream(move |emit| {
                let progress = |count| emit(Message::ChatFolderCount(id, file, count));
                let most = backend_api::api::CHAT_FILE_BYTES;
                let count = folder_zip::count(&folder, most, &wanted, &progress);
                Message::ChatFolderCounted(id, file, count)
            }));
        }
        if chat_preview::Kind::of(&name) != chat_preview::Kind::Image {
            return Ok(Task::none());
        }
        Ok(Task::perform(
            async move { chat_files::thumbnail(&source, &name, size) },
            move |picture| Message::ChatStagedPicture(id, file, picture),
        ))
    }

    /// A folder in a message box is counted: it can be sent now, or it leaves the box and the
    /// app says why. One sent or taken out meanwhile isn't there any more.
    fn chat_folder_counted(
        &mut self,
        id: hub::SessionId,
        file: u64,
        count: Result<folder_zip::Count, folder_zip::Failure>,
    ) {
        let Some(session) = self.session_mut(id) else {
            return;
        };
        let Some(staged) = session.staged.get(file) else {
            return;
        };
        let why = match count {
            Ok(count) => match chat_files::folder_fits(&staged.name, count) {
                Ok(()) => return session.staged.counted(file, count, true),
                Err(why) => why,
            },
            Err(folder_zip::Failure::Broke(why, _)) => why,
            Err(folder_zip::Failure::Stopped) => return,
        };
        session.chat.unstage(file);
        session.staged.take(file);
        self.begin_alert(Source::Chat);
        self.raise_for(id, Source::Chat, why);
    }

    /// Whether files can go from a server's message box just now, to where it points; why
    /// not, in words fit to show.
    fn files_can_go(session: &ServerSession) -> Result<(), String> {
        if !session.files_ready {
            return Err(
                "Files go only to your collection account's TeamSpeak server, signed in.".into(),
            );
        }
        match &session.chat.target {
            chat::Scope::Past(_) => {
                Err("Send it in the channel you're in; this one is history.".into())
            }
            chat::Scope::Private(key) if Self::private_client(session, key).is_none() => {
                Err("They aren't on the server just now.".into())
            }
            _ => Ok(()),
        }
    }

    /// The files waiting in a server's message box, each with its size now, if all of them can
    /// go: a message never goes without a file it carried. Why not, in words fit to show.
    fn chat_attached(&self, id: hub::SessionId) -> Result<Vec<(u64, u64)>, String> {
        let Some(session) = self.session(id) else {
            return Ok(Vec::new());
        };
        Self::files_can_go(session)?;
        let attached = &session.chat.attached;
        let room = session.files.room();
        if attached.len() > room {
            return Err(if room == 0 {
                "Files are still on their way. Send these once some are through.".into()
            } else {
                format!(
                    "Only {room} more files can be on their way just now. Remove some, or send \
                     these once others are through."
                )
            });
        }
        // Looked at again: a file on disk may have changed or gone since it was added.
        let mut ready = Vec::with_capacity(attached.len());
        for &file in attached {
            let Some(staged) = session.staged.get(file) else {
                continue;
            };
            let size = match &staged.source {
                chat_files::Source::Path(path) => match std::fs::metadata(path) {
                    Ok(meta) if meta.is_file() => meta.len(),
                    _ => {
                        return Err(format!(
                            "{} can't be read any more. Remove it, or add it again.",
                            staged.name
                        ));
                    }
                },
                chat_files::Source::Bytes(bytes) => bytes.len() as u64,
                // Looked through again as it is zipped, so only that it is still there matters.
                chat_files::Source::Folder(path) => {
                    if !path.is_dir() {
                        return Err(format!(
                            "{} can't be read any more. Remove it, or add it again.",
                            staged.name
                        ));
                    }
                    if !staged.folder.as_ref().is_some_and(|held| held.counted) {
                        return Err(format!(
                            "{} is still being counted. Send it in a moment.",
                            staged.name
                        ));
                    }
                    ready.push((file, staged.size));
                    continue;
                }
                // Made once a folder is sent, so none waits here.
                chat_files::Source::Zip(_) => staged.size,
            };
            chat_files::fits(&staged.name, size)?;
            ready.push((file, size));
        }
        Ok(ready)
    }

    /// Lists the files from a server's message box to go to Zirkumflex Files, for the
    /// conversation the box points at, as [`App::chat_attached`] found them.
    fn chat_send_attached(&mut self, id: hub::SessionId, ready: Vec<(u64, u64)>) -> Task {
        let Some(session) = self.session_mut(id) else {
            return Task::none();
        };
        let to = session.chat.target.clone();
        let channel = session.chat.here;
        for (file, size) in ready {
            let Some(staged) = session.staged.take(file) else {
                continue;
            };
            // The room and every size were checked a moment ago.
            if session
                .files
                .add(to.clone(), channel, staged.source, staged.name, size)
                .is_err()
            {
                tracing::warn!(
                    target: "flexspeak::chat",
                    session = id.0,
                    "A file in the message box was turned away as it was sent"
                );
            }
        }
        session.chat.attached.clear();
        self.chat_files_next(id)
    }

    /// Someone else on a server, by the key their private conversation is filed under.
    fn member_by_key<'a>(session: &'a ServerSession, key: &str) -> Option<&'a client::Member> {
        session
            .state
            .channels
            .iter()
            .flat_map(|channel| &channel.members)
            .find(|member| !member.is_self && client::chat_key(&member.uid, member.id) == key)
    }

    /// [`App::private_target`] on any server.
    fn private_client(session: &ServerSession, key: &str) -> Option<u16> {
        if let Some(member) = Self::member_by_key(session, key) {
            return Some(member.id);
        }
        session.chat.hidden_client(key, |id| {
            session
                .state
                .channels
                .iter()
                .flat_map(|channel| &channel.members)
                .any(|member| member.id == id)
        })
    }

    /// Starts whatever a server's file list has next, while files can be sent there.
    fn chat_files_next(&mut self, id: hub::SessionId) -> Task {
        let Some(session) = self.session_mut(id) else {
            return Task::none();
        };
        if !session.files_ready {
            return Task::none();
        }
        // An upload, and a folder's zipping beside it.
        let effects: Vec<_> = std::iter::from_fn(|| session.files.next()).collect();
        Task::batch(
            effects
                .into_iter()
                .map(|effect| self.chat_file_effect(id, effect)),
        )
    }

    /// A sent folder's zip is done and goes next, or it couldn't be made. The log gets sizes and
    /// counts; the reason can name a file, so there it is only its kind.
    fn chat_folder_zipped(
        &mut self,
        id: hub::SessionId,
        file: u64,
        zipped: Result<folder_zip::Zipped, folder_zip::Failure>,
    ) -> Task {
        match &zipped {
            Ok(zip) => tracing::info!(
                target: "flexspeak::chat",
                session = id.0,
                files = zip.held.files,
                bytes = zip.held.bytes,
                zipped = zip.size,
                ms = zip.took.as_millis() as u64,
                "A folder sent in chat is zipped"
            ),
            Err(folder_zip::Failure::Stopped) => {}
            Err(folder_zip::Failure::Broke(_, kind)) => tracing::warn!(
                target: "flexspeak::chat",
                session = id.0,
                ?kind,
                "A folder sent in chat couldn't be zipped"
            ),
        }
        let zipped = match zipped {
            Ok(zip) => Ok(zip),
            Err(folder_zip::Failure::Broke(why, _)) => Err(why),
            // Taken off the list, which is what stopped it.
            Err(folder_zip::Failure::Stopped) => return self.chat_files_next(id),
        };
        if let Some(session) = self.session_mut(id) {
            session.files.zipped(file, zipped);
        }
        self.chat_files_next(id)
    }

    /// Does what a server's file list asks: asks the backend for room, sends the bytes to Files,
    /// or posts a file's line. Tests keep the list as well, and run none of the tasks.
    fn chat_file_effect(&mut self, id: hub::SessionId, effect: chat_files::Effect) -> Task {
        use chat_files::Effect;
        let pace = self.pace.clone();
        #[cfg(test)]
        if !matches!(effect, Effect::Post { .. }) {
            self.chat_files_sent.push((id, effect.clone()));
        }
        match effect {
            Effect::Zip {
                id: file,
                folder,
                cancel,
            } => Task::stream(move |emit| {
                let progress = |done| emit(Message::ChatFolderZipping(id, file, done));
                let most = backend_api::api::CHAT_FILE_BYTES;
                let zipped = folder_zip::zip(&folder, most, &cancel, &progress);
                Message::ChatFolderZipped(id, file, zipped)
            }),
            Effect::Post {
                id: file,
                to,
                channel,
                text,
            } => {
                let posted = self.post_chat_file(id, file, &to, channel, &text);
                if let Some(session) = self.session_mut(id) {
                    match posted {
                        Ok(()) => session.files.posted(file, Instant::now()),
                        Err(why) => {
                            tracing::info!(
                                target: "flexspeak::chat",
                                session = id.0,
                                "A file sent in chat is on Zirkumflex Files, but its line wasn't posted: {why}"
                            );
                            session.files.held(file, why.to_owned());
                        }
                    }
                }
                self.chat_files_next(id)
            }
            Effect::Ask {
                id: file,
                name,
                size,
            } => {
                let identity = self.session(id).and_then(Self::own_uid).unwrap_or_default();
                let channel = self.session(id).map_or(0, |session| session.chat.here);
                let base = self.monster.server.clone().unwrap_or_default();
                let server = backend_api::Server::new(&base, self.monster.session.clone());
                let ask = backend_api::api::NewChatFile {
                    channel,
                    identity,
                    name,
                    size,
                };
                Task::perform(async move { server.chat_file(&ask).await }, move |answer| {
                    Message::ChatFileRoom(id, file, answer)
                })
            }
            Effect::Upload {
                id: file,
                room,
                source,
                size,
                resume,
                cancel,
            } => Task::stream(move |emit| {
                // The bar moves a few times a second.
                let last = std::cell::Cell::new(None::<Instant>);
                let progress = |sent: u64, speed: Option<f64>| {
                    let now = Instant::now();
                    let due = last
                        .get()
                        .is_none_or(|at| now - at >= std::time::Duration::from_millis(250));
                    if due || sent == size {
                        last.set(Some(now));
                        emit(Message::ChatFileProgress(id, file, sent, speed));
                    }
                };
                let sent = updater::block_on(async {
                    let sent =
                        chat_files::upload(&room, &source, size, resume, &cancel, &pace, &progress);
                    Ok(sent.await)
                });
                Message::ChatFileSent(
                    id,
                    file,
                    sent.unwrap_or_else(|why| Err(chat_files::Failure::Broke(why))),
                )
            }),
            Effect::GiveUp { room } => {
                Task::perform(async move { chat_files::give_up_room(&room).await }, |()| {
                    Message::ChatFileRoomReturned
                })
            }
        }
    }

    /// Loads these previews of files sent in chat, each on a worker of its own.
    fn chat_preview_jobs(&self, jobs: Vec<chat_preview::Job>) -> Task {
        Task::batch(jobs.into_iter().map(|job| {
            let token = job.token.clone();
            Task::perform(chat_preview::fetch(job), move |result| {
                Message::ChatPreviewFetched(token, result)
            })
        }))
    }

    /// The backend answered a server's ask for room for one of its files.
    fn chat_file_room(
        &mut self,
        id: hub::SessionId,
        file: u64,
        answer: Result<backend_api::api::ChatFile, backend_api::Problem>,
    ) -> Task {
        if let Err(problem) = &answer {
            tracing::info!(
                target: "flexspeak::chat",
                session = id.0,
                "The backend gave no room for a file sent in chat: {}",
                problem.error
            );
            // It takes no files after all: none are offered until it is asked again.
            if problem.error == backend_api::problem::NOT_FOUND {
                self.chat_server.no_files();
            }
        }
        let Some(session) = self.session_mut(id) else {
            return Task::none();
        };
        let (effect, ended) = session.files.asked(file, answer);
        let mut tasks = vec![match effect {
            Some(effect) => self.chat_file_effect(id, effect),
            None => self.chat_files_next(id),
        }];
        if ended {
            let effects = self.monster.session_ended();
            tasks.push(self.monster_effects(effects));
        }
        Task::batch(tasks)
    }

    /// A file's upload ended: its line is posted, or it waits to be tried again.
    fn chat_file_sent(
        &mut self,
        id: hub::SessionId,
        file: u64,
        result: Result<(), chat_files::Failure>,
    ) -> Task {
        let Some(session) = self.session_mut(id) else {
            return Task::none();
        };
        let size = session
            .files
            .files()
            .iter()
            .find(|out| out.id == file)
            .map_or(0, |out| out.size);
        match &result {
            Ok(()) => tracing::info!(
                target: "flexspeak::chat",
                session = id.0,
                bytes = size,
                "A file sent in chat is on Zirkumflex Files"
            ),
            Err(chat_files::Failure::Stopped) => {}
            Err(chat_files::Failure::Gone(why) | chat_files::Failure::Broke(why)) => {
                tracing::warn!(
                    target: "flexspeak::chat",
                    session = id.0,
                    bytes = size,
                    "A file sent in chat didn't reach Zirkumflex Files: {why}"
                );
            }
        }
        match session.files.sent(file, result) {
            Some(effect) => self.chat_file_effect(id, effect),
            None => self.chat_files_next(id),
        }
    }

    /// Posts a sent file's line in the conversation it was sent to, or says why it can't be.
    fn post_chat_file(
        &mut self,
        id: hub::SessionId,
        file: u64,
        to: &chat::Scope,
        channel: u64,
        text: &str,
    ) -> Result<(), &'static str> {
        let Some(session) = self.session(id) else {
            return Err("The server is gone.");
        };
        if !session.connected || session.stopping {
            return Err("You aren't connected to the server just now.");
        }
        let target = match to {
            chat::Scope::Channel if session.chat.here != channel => {
                return Err("You left the channel it was for.");
            }
            chat::Scope::Channel => client::ChatTarget::Channel,
            chat::Scope::Server => client::ChatTarget::Server,
            chat::Scope::Private(key) => match Self::private_client(session, key) {
                Some(peer) => client::ChatTarget::Client(peer),
                None => return Err("They left the server."),
            },
            chat::Scope::Past(_) => return Err("You left the channel it was for."),
        };
        let Some(tagged) = chat::outgoing(text) else {
            return Err("Its line came out empty.");
        };
        let Some(number) = self.session_mut(id).map(|session| session.chat.number()) else {
            return Err("The server is gone.");
        };
        if !self.send_to(
            id,
            client::Command::Chat(target, tagged.clone(), Some(number)),
        ) {
            return Err("The connection is busy.");
        }
        // Refused, the line lists the file again.
        let mut size = None;
        if let Some(session) = self.session_mut(id) {
            let now = Instant::now();
            let sent = session.files.files().iter().find(|out| out.id == file);
            size = sent.map(|out| out.size);
            session
                .chat
                .sent_file(number, to.clone(), &tagged, file, now);
        }
        if let Some(size) = size
            && !matches!(to, chat::Scope::Private(_))
        {
            self.recap_note(Metric::Files, 1);
            self.recap_note(Metric::FileBytes, size);
        }
        Ok(())
    }

    /// Asks the backend which server's channel history it keeps. Tests send nothing and answer
    /// themselves.
    fn ask_chat_server(&mut self) -> Task {
        #[cfg(test)]
        {
            Task::none()
        }
        #[cfg(not(test))]
        {
            let generation = self.chat_server.generation();
            let base = self.monster.server.clone().unwrap_or_default();
            let server = backend_api::Server::new(&base, self.monster.session.clone());
            Task::perform(async move { server.chat_server().await }, move |result| {
                Message::ChatServerAnswer(generation, result)
            })
        }
    }

    /// Sends a server's shared channel history request, under the identity you're connected
    /// with there. Tests send nothing and keep the list instead.
    fn chat_share_send(
        &mut self,
        id: hub::SessionId,
        generation: u64,
        effect: chat_share::Effect,
    ) -> Task {
        #[cfg(test)]
        {
            let _ = generation;
            self.chat_share_sent.push((id, effect));
            Task::none()
        }
        #[cfg(not(test))]
        {
            use chat_share::{Answer, Effect};
            // Missing either, the request fails and is answered like any other.
            let identity = self.session(id).and_then(Self::own_uid).unwrap_or_default();
            let base = self.monster.server.clone().unwrap_or_default();
            let server = backend_api::Server::new(&base, self.monster.session.clone());
            match effect {
                Effect::Read(channel) => Task::perform(
                    async move { server.chat_lines(channel, &identity).await },
                    move |result| {
                        Message::ChatShareAnswer(id, generation, Answer::Read(channel, result))
                    },
                ),
                Effect::Save { channel, lines } => {
                    let lines = backend_api::api::SaveChatLines {
                        channel,
                        identity,
                        lines,
                    };
                    Task::perform(
                        async move { server.save_chat_lines(&lines).await },
                        move |result| {
                            Message::ChatShareAnswer(id, generation, Answer::Saved(result))
                        },
                    )
                }
            }
        }
    }

    /// The backend answered a server's shared channel history: lines sent take the numbers
    /// they're kept under, and what the channel kept joins the conversation.
    fn chat_share_answer(
        &mut self,
        id: hub::SessionId,
        generation: u64,
        answer: chat_share::Answer,
    ) -> Task {
        let Some(session) = self.session_mut(id) else {
            return Task::none();
        };
        let here = session.chat.here;
        let outcome = session
            .share
            .answer(generation, answer, here, Instant::now());
        for (key, number) in outcome.kept {
            session.chat.kept(key, number);
        }
        if let Some((channel, lines)) = outcome.read {
            let own = Self::own_uid(session);
            let name = session
                .state
                .current
                .as_ref()
                .map_or_else(String::new, |channel| channel.title().to_owned());
            let lines: Vec<chat::KeptLine> = lines
                .into_iter()
                .map(|line| chat::KeptLine {
                    number: line.id,
                    at_ms: line.at,
                    own: !line.uid.is_empty() && own.as_deref() == Some(line.uid.as_str()),
                    from: line.name,
                    who: monster::member_uid(&line.uid).unwrap_or_default(),
                    text: line.text,
                })
                .collect();
            let read = lines.len();
            let added = session.chat.merge_kept(channel, &name, lines);
            tracing::debug!(
                session = id.0,
                channel,
                read,
                added,
                "Read a channel's shared history"
            );
        }
        if outcome.signed_out {
            let effects = self.monster.session_ended();
            return self.monster_effects(effects);
        }
        Task::none()
    }

    // ---- text chat ----
    /// Whether the chat is on screen right now, over the stage's corner.
    fn chat_showing(&self) -> bool {
        self.live()
            // In the background, a message waits as unread for you to come back.
            && self.window_focused
            && !self.window_hidden
            // The collection takes the stage and leaves the chat where it is.
            && self.tab != Tab::Statistics
            && self.onboarding.is_none()
            // Settings covers it.
            && self.settings_page.is_none()
            && !self.chat_options.hidden
    }

    /// Whether the chat shows what a search found, not a conversation.
    fn chat_finding(&self) -> bool {
        !self.chat_options.hidden && self.server().chat.finding()
    }

    /// Clears the unread counts of what the chat has on screen, and its pop-up.
    fn chat_seen(&mut self) {
        // Read back, the lines below wait under the "new messages" control. Behind a search's
        // finds they wait too.
        if self.chat_showing() && !self.ui.chat_back && !self.chat_finding() {
            let layout = self.chat_options.layout;
            self.server_mut().chat.mark_seen(layout);
            self.ui.chat_toast = None;
        }
    }

    /// Counts a message you haven't seen, and pops it up while the chat is hidden.
    fn chat_arrived(&mut self, id: hub::SessionId, entry: chat::Entry) {
        if entry.own {
            return;
        }
        let now = Instant::now();
        let (layout, options) = (self.chat_options.layout, self.chat_options);
        let active = self.active == Some(id);
        let showing = active && self.chat_showing();
        let back = self.ui.chat_back || self.chat_finding();
        // A private message is for you alone, and so is a line that names you: in the
        // background they sound and flash the taskbar. Other channel and server messages only
        // wait as unread.
        let for_you = entry.scope.is_private() || entry.mention;
        if for_you && !active && self.window_focused {
            // On another server it would wait unheard until you look there.
            self.play_sound(sounds::Sound::PrivateMessage);
        }
        if for_you && !self.window_focused {
            self.play_sound(sounds::Sound::PrivateMessage);
            self.background_attention(Some(id), None);
            self.message_missed(id, &entry);
        }
        let Some(session) = self.session_mut(id) else {
            return;
        };
        if showing && !back && session.chat.shows(layout, &entry.scope) {
            return;
        }
        session.chat.mark_unread(&entry.scope);
        if entry.mention && !active {
            session.unseen_mentions = session.unseen_mentions.saturating_add(1);
        }
        if active
            && !showing
            && options.popups
            && (for_you || !options.popups_private_only)
            && self.onboarding.is_none()
        {
            self.ui.chat_toast = Some(ui::ChatToast {
                entry,
                until: now + ui::ChatToast::SHOWN,
            });
            self.ui.chat_toast_hover = false;
        }
    }

    /// The person a private conversation is with, while they're on the server and visible.
    fn chat_member(&self, key: &str) -> Option<&client::Member> {
        self.server()
            .state
            .channels
            .iter()
            .flat_map(|channel| &channel.members)
            .find(|member| !member.is_self && client::chat_key(&member.uid, member.id) == key)
    }

    /// The client a private conversation writes to: the person the tree shows under that key,
    /// else someone it leaves out, such as a server query client, at the client number they
    /// last wrote from, while nobody the tree shows has that number. None while there is
    /// nobody to write to.
    fn private_target(&self, key: &str) -> Option<u16> {
        Self::private_client(self.server(), key)
    }

    /// Who wrote a line, by the key their private conversation is filed under, while they can
    /// be written to: a private line's peer, else the writer the line keeps. Never by name,
    /// which someone else can take once its owner leaves. None for your own lines, the
    /// server's, and lines kept before writers were.
    pub(crate) fn chat_sender(&self, entry: &chat::Entry) -> Option<String> {
        if entry.own || entry.kind == chat::Kind::Notice {
            return None;
        }
        let key = match &entry.scope {
            chat::Scope::Private(key) => key.as_str(),
            _ => entry.who.as_str(),
        };
        (!key.is_empty() && self.private_target(key).is_some()).then(|| key.to_owned())
    }

    /// Opens the private conversation filed under `key` and puts the cursor in its box, while
    /// they can be written to. `name` names its tab unless the tree has a newer one.
    fn chat_write_to(&mut self, key: String, name: &str) {
        if !self.live() || self.private_target(&key).is_none() {
            return;
        }
        let name = self
            .chat_member(&key)
            .map_or_else(|| name.to_owned(), |member| member.name.clone());
        let park = self.chat_options.layout == chat::Layout::Tabs;
        self.server_mut()
            .chat
            .open(chat::Scope::Private(key), &name, park);
        self.chat_focus();
        self.chat_seen();
    }

    /// Back to the stage from the collection, for what only shows there.
    fn leave_collection(&mut self) {
        if self.tab == Tab::Monster {
            let _ = self.update(Message::ShowTab(Tab::Home));
        }
    }

    /// Brings the stage back into view for a message answered from its notice: out of Settings,
    /// and off a page that has no stage.
    fn chat_come_back(&mut self) {
        if self.settings_page.is_some() {
            self.close_settings();
        }
        if self.tab == Tab::Statistics {
            let _ = self.update(Message::ShowTab(Tab::Home));
        }
    }

    /// Puts the caret in the message box, opening the chat if it is folded away.
    fn chat_focus(&mut self) {
        self.set_chat_open(true);
        self.ui.chat_input.focused = true;
    }

    /// Shows a conversation and points the message box at it.
    fn chat_open(&mut self, scope: chat::Scope) {
        let name = match &scope {
            chat::Scope::Private(key) => self
                .server()
                .chat
                .peer(key)
                .map(|peer| peer.name.clone())
                .or_else(|| self.chat_member(key).map(|member| member.name.clone()))
                .unwrap_or_default(),
            _ => String::new(),
        };
        if matches!(scope, chat::Scope::Private(_) | chat::Scope::Past(_)) {
            self.chat_tab(&scope, false);
        }
        let park = self.chat_options.layout == chat::Layout::Tabs;
        self.server_mut().chat.open(scope, &name, park);
    }

    /// Tabs show one conversation at a time, so an opened chat goes to one with something
    /// unread, a private one first, unless the open one has some itself.
    fn chat_show_waiting(&mut self) {
        let chat = &self.server().chat;
        if self.chat_options.layout == chat::Layout::Tabs
            && !chat.everything
            && chat.unread(&chat.target) == 0
        {
            let waiting = chat
                .peers
                .iter()
                .map(|peer| chat::Scope::Private(peer.key.clone()))
                .chain([chat::Scope::Channel, chat::Scope::Server])
                .find(|scope| chat.unread(scope) > 0);
            if let Some(scope) = waiting {
                self.chat_open(scope);
            }
        }
    }

    /// Changes a chat setting and stores only that. Setup keeps it for its own save.
    fn set_chat_options(&mut self, options: settings::Chat) {
        self.chat_options = options;
        if self.onboarding.is_none() {
            self.save_preference(
                |saved| saved.chat = options,
                "The chat choice applies for now but was not saved",
            );
        }
        self.chat_seen();
    }

    /// Shows a line a search found in its conversation, with what was said around it.
    fn chat_show(&mut self, id: u64) {
        let layout = self.chat_options.layout;
        let chat = &mut self.server_mut().chat;
        chat.end_search();
        let Some(scope) = chat
            .entries()
            .find(|entry| entry.id == id)
            .map(|entry| chat.conversation(entry))
        else {
            return;
        };
        match layout {
            // The box keeps pointing where it did: only the view moves.
            chat::Layout::Feed => {
                if !chat.shown(layout).iter().any(|entry| entry.id == id) {
                    chat.filter = chat::Filter::All;
                }
            }
            chat::Layout::Tabs if chat.everything => {}
            chat::Layout::Tabs => self.chat_open(scope),
        }
        // As far back as the line, with some lines before it.
        let chat = &mut self.server_mut().chat;
        let shown = chat.shown(layout);
        if let Some(at) = shown.iter().position(|entry| entry.id == id) {
            let back = shown.len() - at + 20;
            chat.earlier = back.saturating_sub(ui::CHAT_LINES);
            self.ui.chat_reveal = Some(id);
        }
        self.ui.chat_back = false;
    }

    fn chat_action(&mut self, action: chat::Action) -> Task {
        use chat::Action;
        // Whatever shows a conversation shows it from its newest lines, and not behind a search.
        if matches!(
            action,
            Action::Send
                | Action::Target(_)
                | Action::Filter(_)
                | Action::Narrow(_)
                | Action::Everything
                | Action::Message(_)
                | Action::MessageFrom(_)
                | Action::People
                | Action::Toggle
                | Action::Open(_)
                | Action::Reply(_)
        ) {
            self.server_mut().chat.end_search();
        }
        match action {
            // Asked for again, the search keeps what was typed and takes the keyboard back.
            Action::Search(true) => {
                self.server_mut().chat.searching = true;
                self.ui.chat_search.focused = true;
            }
            Action::Search(false) => {
                self.server_mut().chat.end_search();
                self.ui.chat_search.focused = false;
                // The conversation comes back at its newest line.
                self.ui.chat_back = false;
                self.chat_seen();
            }
            Action::Query(query) => {
                let chat = &mut self.server_mut().chat;
                chat.query = query;
                chat.earlier = 0;
            }
            Action::Earlier => {
                self.server_mut().chat.earlier += ui::CHAT_LINES;
            }
            Action::Show(id) => self.chat_show(id),
            Action::Draft(text) => {
                let mut end = text.len().min(chat::MAX_BYTES);
                while !text.is_char_boundary(end) {
                    end -= 1;
                }
                let chat = &mut self.server_mut().chat;
                // More than a character over: a paste was cut, which the box says.
                chat.draft_cut = text.len() > chat::MAX_BYTES + 4;
                chat.draft = text[..end].to_owned();
            }
            Action::Send => {
                let Some(id) = self.active.filter(|_| self.live()) else {
                    return Task::none();
                };
                let chat = &self.server().chat;
                let text = chat::outgoing(&chat.draft);
                let files = !chat.attached.is_empty();
                if text.is_none() && !files {
                    return Task::none();
                }
                let scope = chat.target.clone();
                let target = match &chat.target {
                    chat::Scope::Channel => client::ChatTarget::Channel,
                    chat::Scope::Server => client::ChatTarget::Server,
                    // The box is locked while they're away, so this is a race with them leaving.
                    chat::Scope::Private(key) => match self.private_target(key) {
                        Some(id) => client::ChatTarget::Client(id),
                        None => return Task::none(),
                    },
                    // History of a channel you left: there is nobody to write to.
                    chat::Scope::Past(_) => return Task::none(),
                };
                self.begin_alert(Source::Chat);
                // The files are looked at first: a message whose files can't go stays in the
                // box with them, and says why.
                let ready = if files {
                    match self.chat_attached(id) {
                        Ok(ready) => ready,
                        Err(why) => {
                            self.raise_for(id, Source::Chat, why);
                            return Task::none();
                        }
                    }
                } else {
                    Vec::new()
                };
                if let Some(text) = text {
                    let number = self.server_mut().chat.number();
                    if !self.command(client::Command::Chat(target, text.clone(), Some(number))) {
                        return Task::none();
                    }
                    let chat = &mut self.server_mut().chat;
                    chat.sent(number, scope, &text, Instant::now());
                    chat.draft.clear();
                    chat.draft_cut = false;
                }
                if files {
                    return self.chat_send_attached(id, ready);
                }
            }
            Action::Recall => {
                let chat = &mut self.server_mut().chat;
                if chat.draft.is_empty()
                    && let Some(text) = chat.last_own().map(str::to_owned)
                {
                    chat.draft = text;
                }
            }
            Action::Target(scope) => {
                self.chat_open(scope);
                self.chat_seen();
                self.ui.chat_input.focused = self.chat_showing();
            }
            Action::Filter(filter) => {
                self.server_mut().chat.show_kind(filter);
                self.chat_seen();
            }
            Action::Narrow(scope) => {
                let writes = !matches!(scope, chat::Scope::Past(_));
                self.server_mut().chat.narrow(scope);
                self.chat_seen();
                // Picked to talk there: the next key goes into the message.
                if writes {
                    self.ui.chat_input.focused = self.chat_showing();
                }
            }
            Action::Everything => {
                self.server_mut().chat.everything = true;
                self.chat_seen();
            }
            Action::SendTo(scope) => {
                let name = match &scope {
                    chat::Scope::Private(key) => self
                        .chat_member(key)
                        .map(|member| member.name.clone())
                        .unwrap_or_default(),
                    _ => String::new(),
                };
                self.server_mut().chat.aim(scope, &name);
                self.ui.chat_input.focused = self.chat_showing();
            }
            Action::Message(id) => {
                if let Some(member) = self.find_member(id).filter(|member| !member.is_self) {
                    let key = client::chat_key(&member.uid, member.id);
                    let name = member.name.clone();
                    self.chat_write_to(key, &name);
                }
            }
            Action::MessageFrom(entry) => {
                let sender = self
                    .server()
                    .chat
                    .entries()
                    .find(|line| line.id == entry)
                    .and_then(|line| Some((self.chat_sender(line)?, line.from.clone())));
                if let Some((key, name)) = sender {
                    self.chat_write_to(key, &name);
                }
            }
            Action::ClosePeer(key) => {
                self.chat_tab(&chat::Scope::Private(key.clone()), true);
                self.server_mut().chat.close_peer(&key);
            }
            Action::ClosePast(id) => {
                self.chat_tab(&chat::Scope::Past(id), true);
                self.server_mut().chat.close_past(id);
            }
            Action::ClearHistory => {
                // The first press asks; the second, while Settings is still open, clears.
                if !std::mem::replace(&mut self.ui.chat_clear_armed, true) {
                    return Task::none();
                }
                self.ui.chat_clear_armed = false;
                self.with_history(true, |store| store.clear());
                for session in &mut self.sessions {
                    session.chat.clear();
                    session.staged.keep(session.chat.staged());
                }
                self.ui.chat_toast = None;
                self.settings_message = Some("Chat history cleared".into());
            }
            Action::People => {
                let chat = &self.server().chat;
                let waiting =
                    |peer: &&chat::Peer| chat.unread(&chat::Scope::Private(peer.key.clone())) > 0;
                let pick = chat
                    .peers
                    .iter()
                    .find(waiting)
                    .or(chat.peers.last())
                    .map(|peer| chat::Scope::Private(peer.key.clone()));
                if let Some(scope) = pick {
                    return self.chat_action(Action::Target(scope));
                }
            }
            Action::Toggle => {
                if !self.live() {
                    return Task::none();
                }
                return self.update(Message::ChatOpen(self.chat_options.hidden));
            }
            Action::Open(scope) => {
                self.chat_come_back();
                self.chat_open(scope);
                self.chat_focus();
                self.chat_seen();
            }
            Action::Reply(scope) => {
                self.chat_come_back();
                self.chat_open(scope);
                self.chat_focus();
                self.chat_seen();
            }
            Action::DismissToast => self.ui.chat_toast = None,
            Action::Layout(layout) => self.set_chat_options(settings::Chat {
                layout,
                ..self.chat_options
            }),
            Action::Options(options) => self.set_chat_options(options),
        }
        Task::none()
    }

    // ---- view-independent helpers ----
    fn select_client(&mut self, id: Option<u16>) {
        if id.is_some_and(|id| {
            !self
                .server()
                .state
                .current_members()
                .iter()
                .any(|member| member.id == id)
        }) {
            return;
        }
        self.server_mut().clear_client_details();
        self.server_mut().expanded_client = id;
    }
    fn connection_status(&self) -> (usage::Health, &'static str, String) {
        if self.live() && self.server().state.current.is_some() {
            let usage = self.server().connection_usage;
            // Unstable has already lasted seconds: it shows at once, not after the usual hold.
            let health = if usage.unstable() {
                usage.health()
            } else {
                self.server().connection_health.show(usage.health())
            };
            let label = if health == usage::Health::Unknown {
                "Unknown"
            } else {
                health.label()
            };
            (
                health,
                label,
                self.server().connection_usage.health_tooltip(),
            )
        } else {
            let label = if self.server().stopping {
                "Stopping"
            } else if self.loopback && self.server().connected {
                "Local test"
            } else if !self.idle() {
                "Connecting"
            } else {
                "Offline"
            };
            (usage::Health::Unknown, label, self.server().status.clone())
        }
    }
    fn microphone_status(&self) -> &'static str {
        if !self.server().connected || self.server().stopping {
            "Inactive"
        } else if self.loopback {
            match (self.transmission.mode, self.server().transmitting) {
                (transmission::Mode::PushToTalk, false) => "Local test: hold push-to-talk",
                (transmission::Mode::VoiceActivation, false) => "Local test: waiting for speech",
                _ => "Local test only",
            }
        } else if self.server().deafened {
            "Muted (deafened)"
        } else if self.server().muted {
            "Muted"
        } else if self.server().state.silenced {
            "Blocked by server"
        } else {
            match (self.transmission.mode, self.server().transmitting) {
                (transmission::Mode::PushToTalk, false) => "Waiting for push-to-talk",
                (transmission::Mode::VoiceActivation, false) => "Waiting for speech",
                (transmission::Mode::Continuous, _) => "Unmuted",
                _ => "Transmitting",
            }
        }
    }

    /// Whether anyone hears you, on any server: there is one microphone.
    fn microphone_open_anywhere(&self) -> bool {
        if self.loopback {
            self.server().connected && !self.server().stopping
        } else {
            self.sessions.iter().any(ServerSession::hears_you)
        }
    }

    /// Whether the server on screen hears you, as the button under its channels says. The rail
    /// has the others.
    fn microphone_icon(&self) -> Icon {
        if self.loopback && self.microphone_open_anywhere() || self.server().hears_you() {
            Icon::Mic
        } else {
            Icon::MicOff
        }
    }

    /// Whether you hear the server on screen.
    fn playback_icon(&self) -> Icon {
        if self.server().deafened {
            Icon::HeadphoneOff
        } else {
            Icon::Headphones
        }
    }

    /// The bar under the voice buttons, moved to the level now while the server on screen hears
    /// you. It draws itself, so a new reading needs no new view.
    fn microphone_meter(&self) -> &rune::Live<f32> {
        let heard = self.microphone_icon() == Icon::Mic;
        self.ui
            .microphone_meter
            .set(meter_step(self.microphone_meter_level(heard)));
        &self.ui.microphone_meter
    }

    /// The bar in Settings, which is about the microphone itself: any server will do.
    fn input_meter(&self) -> &rune::Live<f32> {
        let open = self.microphone_open_anywhere();
        self.ui
            .input_meter
            .set(meter_step(self.microphone_meter_level(open)));
        &self.ui.input_meter
    }

    fn microphone_meter_level(&self, open: bool) -> f32 {
        if open {
            self.level.sqrt().min(1.0)
        } else {
            0.0
        }
    }

    fn can_request_join(&self, id: u64) -> bool {
        self.server().can_request_join(self.loopback, id)
    }
    fn find_member(&self, id: u16) -> Option<&client::Member> {
        self.server()
            .state
            .channels
            .iter()
            .flat_map(|channel| &channel.members)
            .find(|member| member.id == id)
    }
    fn member_channel(&self, id: u16) -> Option<u64> {
        self.server()
            .state
            .channels
            .iter()
            .find(|channel| channel.members.iter().any(|member| member.id == id))
            .map(|channel| channel.id)
    }
    fn own_id(&self) -> Option<u16> {
        self.server().own_id()
    }
    /// Whether these clients can be moved: the server hasn't denied it for any of them.
    fn can_move(&self, ids: &[u16]) -> bool {
        self.server().connected
            && !self.loopback
            && !self.server().stopping
            && !ids.is_empty()
            && ids.iter().all(|id| {
                self.find_member(*id)
                    .is_some_and(|member| member.is_self || member.can_move != Some(false))
            })
    }
    /// One person's name, or how many people these are.
    fn people(&self, ids: &[u16]) -> String {
        match ids {
            [one] => self
                .find_member(*one)
                .map_or_else(|| "1 person".to_owned(), |member| member.name.clone()),
            many => format!("{} people", many.len()),
        }
    }
    /// Whether all, none or some of these clients are in a server group.
    fn server_group_mark(&self, ids: &[u16], group: u64) -> GroupMark {
        let holds = |id: &u16| {
            self.find_member(*id)
                .is_some_and(|member| member.server_groups.contains(&group))
        };
        if ids.iter().all(holds) {
            GroupMark::On
        } else if ids.iter().any(holds) {
            GroupMark::Mixed
        } else {
            GroupMark::Off
        }
    }
    /// The channel group these clients share, if they all have the same one.
    fn shared_channel_group(&self, ids: &[u16]) -> Option<u64> {
        let mut groups = ids
            .iter()
            .map(|id| self.find_member(*id).map(|member| member.channel_group));
        let first = groups.next()??;
        groups.all(|group| group == Some(first)).then_some(first)
    }
    fn send_group_edit(&mut self, ids: Vec<u16>, edit: client::GroupEdit) {
        self.begin_alert(Source::Groups);
        self.command(client::Command::SetGroups(ids, edit));
    }
    /// Whether the member is sharing a stream, in any channel. The server flags streamers
    /// everywhere you can see; the catalog adds your own channel's streams as they are found.
    fn is_streaming(&self, member: &client::Member) -> bool {
        let streaming = &self.server().streaming;
        if member.is_self {
            return streaming.sharing.live();
        }
        streaming.streamers.contains(&member.id)
            || streaming
                .catalog
                .iter()
                .any(|stream| stream.publisher == member.id)
    }
    fn member_health(
        &self,
        member: &client::Member,
        current_channel: bool,
    ) -> (usage::Health, String) {
        if member.is_self {
            let (health, _, detail) = self.connection_status();
            (health, detail)
        } else if !current_channel {
            (
                usage::Health::Unknown,
                "Connection health is only sampled for your current channel.".into(),
            )
        } else if let Some(Err(error)) = self.server().client_usage.get(&member.id) {
            (usage::Health::Unknown, (*error).into())
        } else {
            let quality = self.client_quality(member.id, Instant::now());
            let reading = quality.health();
            let health = self
                .server()
                .client_health
                .get(&member.id)
                .map_or(reading, |steady| steady.show(reading));
            (health, quality.health_tooltip())
        }
    }
    /// A playing stream's trouble, with the side it is most likely on.
    fn stream_problem(&self, watch: &streaming::Watching) -> Option<streaming::health::Problem> {
        // Your own picture comes straight from your capture: nothing travels.
        if watch.phase != streaming::Phase::Receiving || watch.own.is_some() {
            return None;
        }
        let (ours, _, _) = self.connection_status();
        let theirs = self
            .find_member(watch.stream.publisher)
            .map_or(usage::Health::Unknown, |member| {
                self.member_health(member, true).0
            });
        streaming::health::attribute(watch.stats.media, ours, theirs)
    }
    fn client_quality(&self, id: u16, now: Instant) -> usage::ConnectionUsage {
        self.server()
            .client_usage
            .get(&id)
            .and_then(|result| result.as_ref().ok())
            .map_or_else(usage::ConnectionUsage::default, |sample| sample.sample(now))
    }
    fn stop_trace(&mut self) -> Task {
        let Some(recording) = self.recording.take() else {
            return Task::none();
        };
        let report = recording.finish();
        self.trace_summary = Some(report.summary.clone());
        self.trace_saving = true;
        Task::perform(
            async move {
                tokio::task::spawn_blocking(move || report.save().map_err(|e| format!("{e:#}")))
                    .await
                    .map_err(|e| e.to_string())
                    .and_then(|result| result)
            },
            Message::TraceSaved,
        )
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Starts a pretend connection on `sender` and shows it, as `start` would.
    fn live(app: &mut App, sender: mpsc::Sender<client::Command>) -> hub::SessionId {
        let id = hub::SessionId(app.next_session);
        app.next_session += 1;
        let mut session = ServerSession::new(
            id,
            String::new(),
            app.address.trim().to_owned(),
            app.password.clone(),
            app.home.streaming.surfaces.clone(),
            app.home.streaming.visible.clone(),
        );
        session.session = Some(sender);
        app.sessions.push(session);
        app.activate(Some(id));
        id
    }

    /// A pretend connection with its commands to read.
    fn connection(app: &mut App) -> (hub::SessionId, mpsc::Receiver<client::Command>) {
        let (sender, commands) = mpsc::channel(32);
        (live(app, sender), commands)
    }

    fn setup_fixture(name: &str) -> (App, PathBuf) {
        let root = std::env::temp_dir().join(format!(
            "flexspeak-setup-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let input = audio::DeviceChoice {
            id: "mic-a".into(),
            name: "Microphone A".into(),
        };
        let other = audio::DeviceChoice {
            id: "mic-b".into(),
            name: "Microphone B".into(),
        };
        let output = audio::DeviceChoice {
            id: "speaker".into(),
            name: "Speakers".into(),
        };
        let mut app = App::with_devices(
            audio::Devices {
                inputs: vec![input.clone(), other],
                outputs: vec![output.clone()],
                input: Some(input),
                output: Some(output),
            },
            None,
        );
        app.load_settings(root.join("settings.json"));
        (app, root)
    }

    /// A saved profile with one server, written to a fresh file.
    fn saved_fixture(name: &str) -> (App, PathBuf) {
        let (mut app, root) = setup_fixture(name);
        let path = root.join("settings.json");
        settings::save(
            &path,
            &settings::Settings {
                servers: vec![settings::Server::new("one.example")],
                nickname: "Alex".into(),
                ..settings::Settings::default()
            },
        )
        .unwrap();
        app.load_settings(path);
        assert!(app.onboarding.is_none());
        (app, root)
    }

    fn add_server(app: &mut App, name: &str, address: &str, password: &str) {
        // From Settings, so the dialog is Add Server rather than Add and Connect.
        if app.settings_page.is_none() {
            app.open_settings(SettingsPage::Server);
        }
        let _ = app.update(Message::AddServer);
        let _ = app.update(Message::ServerName(name.into()));
        let _ = app.update(Message::ServerAddress(address.into()));
        let _ = app.update(Message::ServerPassword(password.into()));
        let _ = app.update(Message::SubmitServer);
    }

    /// An app that keeps identities in its own folder, with a TeamSpeak export of each of these
    /// to import.
    fn with_exports(name: &str, exports: &[(&str, u8)]) -> (App, PathBuf, Vec<PathBuf>) {
        let (mut app, root) = saved_fixture(name);
        app.identities.folder = Some(root.join("identities"));
        let files = exports
            .iter()
            .map(|(name, number)| {
                let path = root.join(format!("{name}.ini"));
                let key = identities::tests::scrambled(&identities::tests::made(*number, 0));
                std::fs::write(&path, format!("id={name}\nidentity=\"{key}\"\n")).unwrap();
                path
            })
            .collect();
        (app, root, files)
    }

    /// Imports these files and waits for it.
    fn import(app: &mut App, files: &[PathBuf]) {
        let Task::Perform(work) = app.update(Message::IdentityFiles(files.to_vec())) else {
            panic!("nothing is read")
        };
        assert!(app.identities.importing);
        let done = work();
        let shown = format!("{done:?}");
        assert!(
            !shown.contains("0V") && !shown.contains("MG"),
            "no key: {shown}"
        );
        let _ = app.update(done);
        assert!(!app.identities.importing);
    }

    #[test]
    fn an_identity_is_imported_and_chosen_for_one_server_and_stays_with_it() {
        let (mut app, root, files) =
            with_exports("identity-choice", &[("Work", 1), ("Friends", 2)]);
        add_server(&mut app, "Two", "two.example", "");
        import(&mut app, &files);
        assert_eq!(
            app.identities.note,
            Some(Ok("2 identities added.".to_owned()))
        );
        let ids: Vec<_> = app
            .identities
            .kept
            .iter()
            .map(|kept| (kept.name.clone(), kept.id.clone()))
            .collect();
        let work = &ids.iter().find(|(name, _)| name == "Work").unwrap().1;
        // Nothing changes for a server until it is chosen there.
        assert!(app.servers.iter().all(|server| server.identity.is_empty()));
        let _ = app.update(Message::EditServer(1));
        let _ = app.update(Message::ServerIdentity(work.clone()));
        let _ = app.update(Message::SubmitServer);
        assert_eq!(app.servers[1].identity, *work);
        assert!(app.servers[0].identity.is_empty());
        let saved = settings::load(app.settings_path.as_deref().unwrap())
            .unwrap()
            .unwrap();
        assert_eq!(saved.servers[1].identity, *work);
        // It outlives another edit of the server, and what else saves the list.
        let _ = app.update(Message::EditServer(1));
        let _ = app.update(Message::ServerName("Renamed".into()));
        let _ = app.update(Message::SubmitServer);
        let _ = app.update(Message::ServerAutoConnect(1, true));
        assert_eq!(app.servers[1].identity, *work);
        // Importing them again finds nothing new.
        import(&mut app, &files);
        assert_eq!(
            app.identities.note,
            Some(Ok("Nothing new. 2 identities already here.".to_owned()))
        );
        // While a server uses it, it stays; the other goes on the second press.
        let friends = ids.iter().find(|(name, _)| name == "Friends").unwrap();
        for _ in 0..2 {
            let _ = app.update(Message::RemoveIdentity(work.clone()));
        }
        assert_eq!(app.identities.kept.len(), 2);
        let _ = app.update(Message::RemoveIdentity(friends.1.clone()));
        assert_eq!(app.identities.kept.len(), 2, "the first press only asks");
        let _ = app.update(Message::RemoveIdentity(friends.1.clone()));
        assert_eq!(app.identities.kept.len(), 1);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn importing_while_adding_a_server_chooses_what_teamspeak_would_and_more_servers_follow() {
        let (mut app, root, files) = with_exports("identity-adding", &[("Work", 1)]);
        app.open_settings(SettingsPage::Server);
        let _ = app.update(Message::EditServer(0));
        import(&mut app, &files);
        let work = app.identities.kept[0].id.clone();
        assert_eq!(app.server_editor.as_ref().unwrap().identity, work);
        let _ = app.update(Message::SubmitServer);
        // Every server uses it now, so the next one starts with it too.
        let _ = app.update(Message::AddServer);
        assert_eq!(app.server_editor.as_ref().unwrap().identity, work);
        // A choice made is not changed by another import.
        let _ = app.update(Message::ServerIdentity(String::new()));
        let _ = app.update(Message::ServerAddress("two.example".into()));
        let _ = app.update(Message::SubmitServer);
        assert!(app.servers[1].identity.is_empty());
        let _ = app.update(Message::AddServer);
        assert!(
            app.server_editor.as_ref().unwrap().identity.is_empty(),
            "they differ, so it starts with Flexspeak's own"
        );
        // A file that isn't one is named, and what is here stays.
        let _ = app.update(Message::CancelServer);
        let wrong = root.join("notes.txt");
        std::fs::write(&wrong, "nothing").unwrap();
        import(&mut app, &[wrong]);
        assert_eq!(
            app.identities.note,
            Some(Err(
                "notes.txt isn't an identity TeamSpeak exported.".to_owned()
            ))
        );
        assert_eq!(app.identities.kept.len(), 1);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn setup_run_again_shows_and_changes_the_identity_of_the_server_it_is_about() {
        let (mut app, root, files) = with_exports("identity-again", &[("Work", 1), ("Fun", 2)]);
        import(&mut app, &files);
        let [fun, work] = [0, 1].map(|n: usize| app.identities.kept[n].id.clone());
        app.servers[0].identity = work.clone();
        app.servers.push(settings::Server {
            identity: fun.clone(),
            ..settings::Server::new("two.example")
        });
        let _ = app.update(Message::RedoSetup);
        app.onboarding = Some(onboarding::Step::Server);
        assert_eq!(app.identity_in_setup(), work);
        // An import offers its own only to a server that is new.
        import(&mut app, &files[..1]);
        assert_eq!(app.identity_in_setup(), work);
        let _ = app.update(Message::Address("TWO.example".into()));
        assert_eq!(app.identity_in_setup(), fun);
        let first = app.servers[0].address.clone();
        let _ = app.update(Message::Address(first));
        let _ = app.update(Message::ServerIdentity(String::new()));
        assert!(app.save_setup());
        assert!(app.servers[0].identity.is_empty());
        assert_eq!(app.servers[1].identity, fun, "the other keeps its own");
        // Back on the step after saving, it is still what is shown.
        assert!(app.identity_in_setup().is_empty());

        // Chosen for the second server, it changes no other one, also when setup saves again.
        let _ = app.update(Message::Address("TWO.example".into()));
        let _ = app.update(Message::ServerIdentity(work.clone()));
        let _ = app.update(Message::Password("secret".into()));
        // What TeamSpeak brings along starts with the one TeamSpeak uses.
        app.setup_usual = Some(fun.clone());
        app.ts6 = Some(ts6_import::Imported {
            servers: vec!["three.example".into(), "Two.Example".into()],
            ..Default::default()
        });
        for _ in 0..2 {
            assert!(app.save_setup());
            let identities: Vec<_> = app.servers.iter().map(|s| s.identity.as_str()).collect();
            assert_eq!(identities, ["", &work, &fun]);
        }
        assert_eq!(app.server_passwords["two.example"], "secret");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn edit_server_follows_its_server_when_another_computer_changes_the_list() {
        let (mut app, root) = saved_fixture("editor-follows");
        add_server(&mut app, "Two", "two.example", "");
        let _ = app.update(Message::EditServer(1));
        let mut next = app.saved.clone().unwrap();
        next.servers.reverse();
        app.apply_settings(next);
        let _ = app.update(Message::ServerName("Second".into()));
        let _ = app.update(Message::SubmitServer);
        assert_eq!(app.servers.len(), 2);
        assert_eq!(app.servers[0].name, "Second");
        // Gone from the list, saving adds it again and changes no other.
        let _ = app.update(Message::EditServer(0));
        let mut next = app.saved.clone().unwrap();
        next.servers.remove(0);
        let left = next.servers.clone();
        app.apply_settings(next);
        let _ = app.update(Message::RemoveServer);
        assert_eq!(app.servers, left);
        let _ = app.update(Message::SubmitServer);
        assert_eq!(app.servers.len(), 2);
        assert_eq!(app.servers[0], left[0]);
        std::fs::remove_dir_all(root).unwrap();
    }

    /// Going there as someone else would lose your groups and your name, or take someone's.
    #[test]
    fn a_server_whose_identity_is_gone_isnt_connected_to_as_someone_else() {
        let (mut app, root, files) = with_exports("identity-gone", &[("Work", 1)]);
        import(&mut app, &files);
        let work = app.identities.kept[0].id.clone();
        let _ = app.update(Message::EditServer(0));
        let _ = app.update(Message::ServerIdentity(work.clone()));
        let _ = app.update(Message::SubmitServer);
        std::fs::remove_dir_all(root.join("identities")).unwrap();
        let _ = app.update(Message::Connect(0));
        assert!(app.sessions.is_empty(), "no connection starts");
        let alert = app.alerts.current().unwrap();
        assert_eq!(alert.source, Source::Connection);
        assert!(alert.detail.contains("Choose another"), "{}", alert.detail);
        // Choosing Flexspeak's own again clears the way, and the next try clears the alert.
        assert_eq!(app.identities.name(&work).as_deref(), Some("Work"));
        app.identities.kept.clear();
        assert_eq!(app.identities.name(&work), None);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn setup_gives_the_servers_it_adds_the_identity_chosen_there() {
        let (mut app, root) = setup_fixture("identity");
        app.nickname = "Alex".into();
        app.address = "one.example".into();
        app.setup_identity = Some((None, "ab".repeat(20)));
        app.ts6 = Some(ts6_import::Imported {
            servers: vec!["two.example".into()],
            ..Default::default()
        });
        assert!(app.save_setup());
        assert_eq!(app.servers.len(), 2);
        assert!(
            app.servers
                .iter()
                .all(|server| server.identity == "ab".repeat(20))
        );
        // Run again later, it leaves those servers alone.
        app.onboarding = Some(onboarding::Step::Server);
        app.ts6 = None;
        app.setup_identity = Some((None, "cd".repeat(20)));
        app.address = "three.example".into();
        assert!(app.save_setup());
        let chosen: Vec<_> = app
            .servers
            .iter()
            .map(|server| (server.address.as_str(), &server.identity[..2]))
            .collect();
        assert_eq!(
            chosen,
            [
                ("three.example", "cd"),
                ("one.example", "ab"),
                ("two.example", "ab")
            ]
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_slow_disk_holds_nothing_up_and_one_that_refuses_still_raises_the_alert() {
        let (mut app, root) = saved_fixture("slow-disk");
        let (writer, disk) = settings_writer::tests::slow_disk();
        let mut reports = writer.reports();
        app.settings_writer = Some(writer.clone());
        let rename = |app: &mut App, name: &str| {
            app.save_preference(|saved| saved.nickname = name.into(), "Kept for now");
            app.saved.as_ref().unwrap().nickname.clone()
        };
        let long = std::time::Duration::from_secs(30);
        // Nobody answers the disk yet, so a save that waited for it would hang here.
        assert_eq!(rename(&mut app, "Robin"), "Robin");
        assert_eq!(disk.begun.recv_timeout(long).unwrap(), "Robin");
        assert!(app.alerts.visible().is_empty());
        disk.answer.send(false).unwrap();
        let report = reports.blocking_recv().unwrap();
        let _ = app.update(Message::SettingsWritten(report));
        assert_eq!(app.alerts.visible().len(), 1);
        // The next change is on its way, but nothing has reached the disk yet.
        rename(&mut app, "Kim");
        assert_eq!(app.alerts.visible().len(), 1);
        disk.answer.send(true).unwrap();
        let _ = app.update(Message::SettingsWritten(reports.blocking_recv().unwrap()));
        assert!(app.alerts.visible().is_empty());
        // Loading the file again waits for what is on its way there.
        rename(&mut app, "Sam");
        disk.answer.send(true).unwrap();
        let _ = app.update(Message::ReloadSettings);
        assert_eq!(*disk.written.lock().unwrap(), ["Kim", "Sam"]);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn servers_are_added_edited_and_removed_and_save_at_once() {
        let (mut app, root) = saved_fixture("servers");
        let path = root.join("settings.json");
        add_server(&mut app, "Friends", " two.example:9988 ", "secret");
        assert!(app.server_editor.is_none());
        let stored = settings::load(&path).unwrap().unwrap();
        assert_eq!(
            stored.servers,
            [
                settings::Server::new("one.example"),
                settings::Server {
                    name: "Friends".into(),
                    address: "two.example:9988".into(),
                    ..Default::default()
                },
            ]
        );
        assert_eq!(stored.nickname, "Alex", "the rest of the file is untouched");
        assert!(!std::fs::read_to_string(&path).unwrap().contains("secret"));
        // Empty and repeated addresses keep the dialog open with a reason.
        add_server(&mut app, "", "  ", "");
        assert!(app.server_editor.as_ref().unwrap().error.is_some());
        let _ = app.update(Message::CancelServer);
        add_server(&mut app, "Again", "two.example:9988", "");
        assert!(app.server_editor.as_ref().unwrap().error.is_some());
        let _ = app.update(Message::CancelServer);
        // Editing keeps the place in the list and the session password.
        let _ = app.update(Message::EditServer(1));
        assert_eq!(app.server_editor.as_ref().unwrap().password, "secret");
        let _ = app.update(Message::ServerName("Squad".into()));
        let _ = app.update(Message::SubmitServer);
        assert_eq!(app.servers[1].name, "Squad");
        assert_eq!(
            settings::load(&path).unwrap().unwrap().servers[1].name,
            "Squad"
        );
        let _ = app.update(Message::EditServer(0));
        let _ = app.update(Message::RemoveServer);
        assert_eq!(app.servers.len(), 2, "the first press only asks");
        assert!(app.server_editor.as_ref().unwrap().remove_armed);
        let _ = app.update(Message::RemoveServer);
        assert_eq!(app.servers.len(), 1);
        assert_eq!(app.servers[0].address, "two.example:9988");
        // The last server stays.
        let _ = app.update(Message::EditServer(0));
        let _ = app.update(Message::RemoveServer);
        assert_eq!(app.servers.len(), 1);
        assert_eq!(settings::load(&path).unwrap().unwrap().servers.len(), 1);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_remembered_password_is_sealed_in_the_file_and_opens_at_the_next_launch() {
        let (mut app, root) = saved_fixture("remember");
        let path = root.join("settings.json");
        app.open_settings(SettingsPage::Server);
        let _ = app.update(Message::AddServer);
        let _ = app.update(Message::ServerAddress("Two.Example:9987".into()));
        let _ = app.update(Message::ServerPassword("two-password".into()));
        let _ = app.update(Message::ServerRemember(true));
        let _ = app.update(Message::SubmitServer);
        assert_eq!(
            app.servers[1].address, "two.example",
            "saved in its plain form"
        );
        assert!(
            !std::fs::read_to_string(&path)
                .unwrap()
                .contains("two-password")
        );
        let stored = settings::load(&path).unwrap().unwrap();
        assert_eq!(!stored.servers[1].password.is_empty(), secret::AVAILABLE);

        let (mut again, _other) = setup_fixture("remember-again");
        again.load_settings(path.clone());
        assert_eq!(
            again
                .server_passwords
                .get("two.example")
                .map(String::as_str),
            secret::AVAILABLE.then_some("two-password"),
        );
        let _ = again.update(Message::EditServer(1));
        assert_eq!(
            again.server_editor.as_ref().unwrap().remember,
            secret::AVAILABLE
        );
        let _ = again.update(Message::ServerRemember(false));
        let _ = again.update(Message::SubmitServer);
        assert!(
            settings::load(&path).unwrap().unwrap().servers[1]
                .password
                .is_empty(),
            "forgetting takes it out of the file"
        );
        assert_eq!(
            again
                .server_passwords
                .get("two.example")
                .map(String::as_str),
            secret::AVAILABLE.then_some("two-password"),
            "but keeps it for this session"
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_refused_password_asks_for_one_and_other_refusals_say_why() {
        let (mut app, root) = saved_fixture("refused");
        app.address = "one.example".into();
        let (id, _commands) = connection(&mut app);
        let _ = app.update(Message::Backend(
            id,
            client::Event::Refused(client::Refusal::Password),
        ));
        let _ = app.update(Message::Backend(
            id,
            client::Event::Stopped(Some((Source::Connection, "invalid server password".into()))),
        ));
        let prompt = app
            .server_password_prompt
            .as_ref()
            .expect("the prompt opens");
        assert_eq!(prompt.index, 0);
        assert!(prompt.error.is_none(), "no password was tried yet");
        assert!(app.ui.prompt_password.focused);
        assert!(app.alerts.current().is_none(), "no failure is reported");
        let _ = app.update(Message::CancelPromptPassword);
        assert!(app.server_password_prompt.is_none());

        // A kick says so, and doesn't offer to go straight back.
        let (id, _commands) = connection(&mut app);
        app.session_mut(id).unwrap().connected = true;
        let _ = app.update(Message::Backend(
            id,
            client::Event::Refused(client::Refusal::Kicked),
        ));
        let _ = app.update(Message::Backend(
            id,
            client::Event::Stopped(Some((Source::Connection, "connection closed".into()))),
        ));
        let alert = app.alerts.current().unwrap();
        assert_eq!(alert.source, Source::Dropped);
        assert_eq!(alert.detail, client::Refusal::Kicked.sentence());
        assert_eq!(alert.address, None, "no Reconnect");
        assert!(
            app.alerts.history_text().contains("connection closed"),
            "the library's words stay in the Error Log"
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn mute_changes_while_the_connection_comes_back() {
        let mut app = App::with_devices(audio::Devices::default(), None);
        app.address = "ts.example.org".into();
        let (id, mut commands) = connection(&mut app);
        app.session_mut(id).unwrap().connected = true;
        let _ = app.update(Message::Backend(
            id,
            client::Event::Status(client::CONNECTION_LOST.into()),
        ));
        while commands.try_recv().is_ok() {}
        let muted = app.server().muted;
        let _ = app.update(Message::Mute);
        assert_eq!(app.server().muted, !muted);
        assert!(matches!(
            commands.try_recv(),
            Ok(client::Command::Mute(value)) if value == !muted
        ));
    }

    #[test]
    fn a_session_lost_while_reconnecting_is_reported_as_dropped() {
        let mut app = App::with_devices(audio::Devices::default(), None);
        app.address = "ts.example.org".into();
        let (id, _commands) = connection(&mut app);
        app.session_mut(id).unwrap().connected = true;
        let _ = app.update(Message::Backend(
            id,
            client::Event::Status(client::CONNECTION_LOST.into()),
        ));
        assert!(!app.session_mut(id).unwrap().connected);
        let _ = app.update(Message::Backend(
            id,
            client::Event::Stopped(Some((Source::Connection, "timed out".into()))),
        ));
        assert_eq!(app.alerts.current().unwrap().source, Source::Dropped);
    }

    #[test]
    fn auto_connect_is_set_per_server_and_survives_editing_it() {
        let (mut app, _root) = saved_fixture("auto-connect");
        add_server(&mut app, "", "two.example", "");
        assert!(app.auto_connect_servers().is_empty());
        let _ = app.update(Message::ServerAutoConnect(1, true));
        assert_eq!(app.auto_connect_servers(), [1]);
        let saved = settings::load(app.settings_path.as_deref().unwrap())
            .unwrap()
            .unwrap();
        assert!(saved.servers[1].auto_connect && !saved.servers[0].auto_connect);

        let _ = app.update(Message::EditServer(1));
        let _ = app.update(Message::ServerName("Two".into()));
        let _ = app.update(Message::SubmitServer);
        assert_eq!(app.auto_connect_servers(), [1], "editing keeps it");

        // Without a microphone nothing starts, but the field shows which server was tried.
        app.input = None;
        let _ = app.update(Message::AutoConnect);
        assert_eq!(app.address, "two.example");

        let _ = app.update(Message::ServerAutoConnect(1, false));
        assert!(app.auto_connect_servers().is_empty());
    }

    #[test]
    fn a_server_is_known_by_its_own_name_until_you_name_it_and_by_the_picture_you_choose() {
        let (mut app, root) = saved_fixture("server-looks");
        let icons = server_icons::folder(app.settings_path.as_deref().unwrap());
        app.server_icons.folder = Some(icons.clone());
        let stored = |app: &App| {
            let path = app.settings_path.as_deref().unwrap();
            settings::load(path).unwrap().unwrap().servers
        };
        app.address = "one.example".into();
        let (id, _commands) = connection(&mut app);
        let state = client::Snapshot {
            server: "The One".into(),
            ..client::Snapshot::default()
        };
        let _ = app.update(Message::Backend(id, client::Event::State(state)));
        assert_eq!(app.servers[0].title(), "The One");
        assert_eq!(stored(&app)[0].own_name, "The One");

        // On it, you can still change how it looks, and nothing else.
        let source = root.join("photo.png");
        image::RgbaImage::from_pixel(40, 40, image::Rgba([1, 2, 3, 255]))
            .save(&source)
            .unwrap();
        let _ = app.update(Message::EditServer(0));
        let _ = app.update(Message::ServerName("Mine".into()));
        let _ = app.update(Message::ServerPassword("other".into()));
        // Closing the picker without a file leaves everything as it was, and it opens again.
        assert!(matches!(
            app.update(Message::PickServerIcon),
            Task::PickServerIcon(1)
        ));
        let _ = app.update(Message::ServerIconFile(1, None));
        let pick = |app: &mut App| {
            let Task::PickServerIcon(pick) = app.update(Message::PickServerIcon) else {
                panic!("the system's file picker opens");
            };
            // The second half of a double click changes nothing: the first one's answer counts.
            assert!(matches!(app.update(Message::PickServerIcon), Task::None));
            let file = Some(source.clone());
            let Task::Perform(work) = app.update(Message::ServerIconFile(pick, file)) else {
                panic!("the picture is read on a worker");
            };
            work
        };
        let work = pick(&mut app);
        let _ = app.update(Message::SubmitServer);
        assert!(app.server_editor.is_some(), "it waits for the picture");
        let _ = app.update(work());
        let _ = app.update(Message::SubmitServer);
        assert!(app.server_editor.is_none());
        let server = &app.servers[0];
        assert_eq!(
            (server.title(), server.also_called()),
            ("Mine", Some("The One"))
        );
        assert_eq!(server.subtitle().unwrap(), "The One · one.example");
        assert_eq!(app.session(id).unwrap().title(), "Mine");
        assert!(!app.server_passwords.contains_key("one.example"));
        let icon = server.icon.clone();
        assert!(icons.join(&icon).exists());
        assert_eq!(stored(&app)[0].icon, icon);

        // A cancelled dialog changes nothing, and what it was still reading isn't the next one's.
        let _ = app.update(Message::EditServer(0));
        let _ = app.update(Message::ClearServerIcon);
        let late = pick(&mut app);
        let _ = app.update(Message::CancelServer);
        assert_eq!(app.servers[0].icon, icon);
        let _ = app.update(Message::AddServer);
        let _ = app.update(late());
        assert!(app.server_editor.as_ref().unwrap().picture.is_none());
        let _ = app.update(Message::CancelServer);
        // Back to the usual one. The file goes at the next start, once that is surely saved.
        let _ = app.update(Message::EditServer(0));
        let _ = app.update(Message::ClearServerIcon);
        let _ = app.update(Message::ServerName(String::new()));
        let _ = app.update(Message::SubmitServer);
        assert!(app.servers[0].icon.is_empty());
        assert!(icons.join(&icon).exists());
        assert_eq!(app.servers[0].title(), "The One");
        assert_eq!(app.session(id).unwrap().title(), "The One");

        // A name given on another computer shows here at once.
        let mut settings = app.saved.clone().unwrap();
        settings.servers[0].name = "Ours".into();
        app.apply_settings(settings);
        assert_eq!(app.session(id).unwrap().title(), "Ours");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_nickname_of_its_own_is_checked_saved_and_used_on_that_server_alone() {
        let (mut app, root) = saved_fixture("server-nickname");
        add_server(&mut app, "Two", "two.example", "");
        let set = |app: &mut App, nickname: &str| {
            let _ = app.update(Message::EditServer(1));
            let _ = app.update(Message::ServerNickname(nickname.into()));
            let _ = app.update(Message::SubmitServer);
        };
        set(&mut app, "Al");
        let error = app
            .server_editor
            .as_ref()
            .and_then(|open| open.error.clone());
        assert_eq!(
            error.as_deref(),
            Some("A nickname needs at least 3 characters.")
        );
        set(&mut app, " Alexander ");
        assert!(app.server_editor.is_none());
        let called = |app: &App| {
            let servers = app.servers.iter();
            servers
                .map(|server| app.nickname_on(server).to_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(called(&app), ["Alex", "Alexander"]);
        let path = app.settings_path.clone().unwrap();
        let stored = settings::load(&path).unwrap().unwrap();
        assert_eq!(stored.servers[1].nickname, "Alexander");
        assert_eq!(
            (stored.nickname.as_str(), app.nickname.as_str()),
            ("Alex", "Alex")
        );

        // While you are on it, it stays as you came in; how the server looks can still change.
        app.address = "two.example".into();
        let (_id, _commands) = connection(&mut app);
        let _ = app.update(Message::EditServer(1));
        let _ = app.update(Message::ServerNickname("Other".into()));
        let _ = app.update(Message::ServerName("Renamed".into()));
        let _ = app.update(Message::SubmitServer);
        assert_eq!(app.servers[1].name, "Renamed");
        assert_eq!(app.servers[1].nickname, "Alexander");
        app.sessions.clear();
        app.active = None;
        // Emptied, it is the usual one again.
        set(&mut app, "  ");
        assert_eq!(called(&app), ["Alex", "Alex"]);
        std::fs::remove_dir_all(root).unwrap();
    }

    /// Setup saves TeamSpeak's bookmarks as they are written there.
    #[test]
    fn a_server_saved_under_another_spelling_can_be_named_while_you_are_on_it() {
        let (mut app, root) = saved_fixture("server-spelling");
        app.servers[0].address = "One.Example:9987".into();
        app.servers[0].own_name = "The One".into();
        app.server_passwords
            .insert("One.Example:9987".into(), "kept".into());
        app.address = "One.Example:9987".into();
        let (id, _commands) = connection(&mut app);
        let _ = app.update(Message::EditServer(0));
        let _ = app.update(Message::ServerName("Mine".into()));
        let _ = app.update(Message::SubmitServer);
        assert!(app.server_editor.is_none(), "nothing about it is refused");
        assert_eq!(app.servers[0].name, "Mine");
        assert_eq!(app.session(id).unwrap().title(), "Mine");
        assert_eq!(app.server_passwords["One.Example:9987"], "kept");
        // Renamed on another computer while nobody was on it there, it comes back respelt.
        let mut settings = app.saved.clone().unwrap();
        settings.servers[0].address = "one.example".into();
        settings.servers[0].name = "Ours".into();
        app.apply_settings(settings);
        assert_eq!(app.session(id).unwrap().title(), "Ours");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn each_server_connects_once_and_the_ones_in_use_are_locked() {
        let (mut app, root) = saved_fixture("connect");
        add_server(&mut app, "", "two.example", "two-password");
        // Without a microphone the connection can't start, so the fields say what it would use.
        app.input = None;
        let _ = app.update(Message::Connect(1));
        assert_eq!(app.address, "two.example");
        assert_eq!(app.password, "two-password");
        let _ = app.update(Message::Connect(0));
        assert_eq!(app.nickname, "Alex");
        assert_eq!(app.address, "one.example");
        assert!(app.password.is_empty());
        // With a session on the second server, it can't be connected again or edited.
        app.address = "two.example".into();
        let (_id, mut commands) = connection(&mut app);
        let _ = app.update(Message::Connect(1));
        assert_eq!(app.sessions.len(), 1, "one session per server");
        assert!(app.server_in_use(1) && !app.server_in_use(0));
        let _ = app.update(Message::EditServer(1));
        let _ = app.update(Message::ServerAddress("elsewhere.example".into()));
        let _ = app.update(Message::SubmitServer);
        assert_eq!(app.servers[1].address, "two.example");
        let _ = app.update(Message::RemoveServer);
        assert_eq!(app.servers.len(), 2);
        let _ = app.update(Message::CancelServer);
        assert!(commands.try_recv().is_err());
        std::fs::remove_dir_all(root).unwrap();
    }

    type Connection = (hub::SessionId, mpsc::Receiver<client::Command>);

    fn two_servers() -> (App, Connection, Connection) {
        let mut app = App::with_devices(audio::Devices::default(), None);
        let first = connection(&mut app);
        app.server_mut().connected = true;
        app.server_mut().name = "First".into();
        let second = connection(&mut app);
        app.server_mut().connected = true;
        app.server_mut().name = "Second".into();
        let _ = app.update(Message::SwitchServer(first.0));
        assert_eq!(app.active, Some(first.0));
        (app, first, second)
    }

    /// Muted on each of these, in turn.
    fn muted(app: &App, ids: [hub::SessionId; 2]) -> [bool; 2] {
        ids.map(|id| app.session(id).unwrap().muted)
    }

    fn deafened(app: &App, ids: [hub::SessionId; 2]) -> [bool; 2] {
        ids.map(|id| app.session(id).unwrap().deafened)
    }

    fn shared(id: &str, publisher: u16) -> streaming::StreamInfo {
        streaming::StreamInfo {
            id: id.into(),
            publisher,
            name: "Screen".into(),
            viewers: 0,
            has_audio: true,
            server_relayed: false,
        }
    }

    fn streaming(app: &mut App, id: hub::SessionId, event: streaming::Event) {
        let _ = app.update(Message::Backend(id, client::Event::Streaming(event)));
    }

    /// A watched stream's first picture, on its place of the stage.
    fn playing(app: &mut App, id: hub::SessionId, slot: usize, stream: &streaming::StreamInfo) {
        let surfaces = &app.session(id).unwrap().streaming.surfaces;
        let generation = surfaces.get(slot).begin();
        let event = streaming::Event::State {
            generation,
            slot,
            stream: stream.clone(),
            phase: streaming::Phase::Receiving,
            detail: String::new(),
        };
        streaming(app, id, event);
    }

    /// The streams asked for since the last look.
    fn asked_for(commands: &mut mpsc::Receiver<client::Command>) -> Vec<String> {
        let sent = std::iter::from_fn(|| commands.try_recv().ok());
        sent.filter_map(|command| match command {
            client::Command::WatchStream(id) => Some(id),
            _ => None,
        })
        .collect()
    }

    /// Two servers with people on the first, whose streams are `a`, `b` and `c`.
    fn watching_two() -> (App, Connection, Connection, Vec<streaming::StreamInfo>) {
        let (mut app, first, second) = two_servers();
        let (mut other, _commands) = session_fixture();
        app.session_mut(first.0).unwrap().state = std::mem::take(&mut other.server_mut().state);
        // Mara runs a screen and a camera; only the screen is watched.
        let streams = vec![shared("a", 2), shared("b", 3), shared("c", 2)];
        streaming(
            &mut app,
            first.0,
            streaming::Event::Catalog(streams.clone()),
        );
        for (slot, stream) in streams[..2].iter().enumerate() {
            playing(&mut app, first.0, slot, stream);
        }
        (app, first, second, streams)
    }

    #[test]
    fn the_streams_you_watched_are_there_again_when_you_come_back() {
        let (mut app, (first, mut to_first), (second, _b), streams) = watching_two();
        let _ = app.update(Message::FocusStream("b".into()));
        let _ = asked_for(&mut to_first);
        let _ = app.update(Message::SwitchServer(second));
        assert_eq!(app.session(first).unwrap().streaming.watched(), 0);
        // Off screen nothing is watched: the picture would play to nobody.
        let list = || streaming::Event::Catalog(streams.clone());
        streaming(&mut app, first, list());
        assert!(asked_for(&mut to_first).is_empty());

        let _ = app.update(Message::SwitchServer(first));
        app.played_sounds.clear();
        // The list fills up over a moment.
        streaming(&mut app, first, streaming::Event::Catalog(Vec::new()));
        streaming(
            &mut app,
            first,
            streaming::Event::Catalog(streams[..1].to_vec()),
        );
        assert_eq!(asked_for(&mut to_first), ["a"]);
        playing(&mut app, first, 0, &streams[0]);
        streaming(&mut app, first, list());
        assert_eq!(asked_for(&mut to_first), ["b"], "not her camera");
        playing(&mut app, first, 1, &streams[1]);
        let view = &app.server().streaming;
        assert_eq!(
            view.stage().map(|watch| watch.stream.id.as_str()),
            Some("b"),
            "laid out as it was"
        );
        assert!(app.played_sounds.is_empty(), "nobody has just gone live");
        streaming(&mut app, first, list());
        assert!(asked_for(&mut to_first).is_empty(), "once");
    }

    #[test]
    fn a_layout_made_while_streams_come_back_stays() {
        let (mut app, (first, _a), (second, _b), streams) = watching_two();
        let _ = app.update(Message::FocusStream("b".into()));
        let _ = app.update(Message::SwitchServer(second));
        let _ = app.update(Message::SwitchServer(first));
        playing(&mut app, first, 0, &streams[0]);
        let _ = app.update(Message::StreamLayout(None));
        playing(&mut app, first, 1, &streams[1]);
        assert!(app.server().streaming.stage().is_none(), "still the grid");
    }

    #[test]
    fn a_stream_you_were_let_in_to_by_hand_isnt_asked_for_again() {
        let (mut app, (first, mut to_first), (second, _b), streams) = watching_two();
        app.server_mut().streaming.watching[0].comeback.by_hand = true;
        let _ = app.update(Message::SwitchServer(second));
        let _ = app.update(Message::SwitchServer(first));
        let _ = asked_for(&mut to_first);
        streaming(&mut app, first, streaming::Event::Catalog(streams));
        assert_eq!(asked_for(&mut to_first), ["b"]);
    }

    #[test]
    fn someone_always_watched_waits_until_you_are_on_their_server() {
        let (mut app, (first, mut to_first), (second, _b), streams) = watching_two();
        app.auto_watch.insert("uid-2".into());
        let _ = app.update(Message::SwitchServer(second));
        let session = app.session_mut(first).unwrap();
        session.rewatch.clear();
        session.streaming.catalog.clear();
        let _ = asked_for(&mut to_first);
        streaming(
            &mut app,
            first,
            streaming::Event::Catalog(streams[..1].to_vec()),
        );
        assert!(asked_for(&mut to_first).is_empty());
        assert!(app.alerts.current().is_none());
        let _ = app.update(Message::SwitchServer(first));
        streaming(&mut app, first, streaming::Event::Catalog(streams));
        assert_eq!(asked_for(&mut to_first)[0], "a");
    }

    #[test]
    fn after_a_dropped_connection_an_empty_list_doesnt_end_the_wait() {
        let (mut app, (first, mut to_first), _second, streams) = watching_two();
        let state = app.server().state.clone();
        let lost = client::Event::Status(client::CONNECTION_LOST.into());
        let _ = app.update(Message::Backend(first, lost));
        let _ = app.update(Message::Backend(first, client::Event::Connected("".into())));
        let _ = app.update(Message::Backend(first, client::Event::State(state)));
        let _ = asked_for(&mut to_first);
        streaming(&mut app, first, streaming::Event::Catalog(Vec::new()));
        streaming(&mut app, first, streaming::Event::Catalog(streams.clone()));
        let asked = asked_for(&mut to_first);
        assert!(asked.contains(&"a".into()) && asked.contains(&"b".into()));
        // Whoever isn't back in time is let go, and doesn't open by themselves later.
        for person in ["uid-9", "uid-2"] {
            app.server_mut().rewatch = vec![Again::Person(person.into())];
            app.server_mut().rewatch_until = Some(Instant::now());
            streaming(&mut app, first, streaming::Event::Catalog(streams.clone()));
            assert!(app.server().rewatch.is_empty());
            assert!(asked_for(&mut to_first).is_empty());
        }
    }

    /// When a whole line goes dead, a watched stream breaks off first and waits to be tried again.
    /// The server connection is given up later, and the list of streams empties before it says so.
    #[test]
    fn a_stream_that_broke_off_before_the_connection_dropped_comes_back_too() {
        let (mut app, (first, mut to_first), _second, streams) = watching_two();
        let state = app.server().state.clone();
        let tell = |app: &mut App, event| {
            let _ = app.update(Message::Backend(first, event));
        };
        for (slot, stream) in streams[..2].iter().enumerate() {
            let generation = app
                .server()
                .streaming
                .watching(&stream.id)
                .unwrap()
                .generation;
            let failed = streaming::Event::State {
                generation,
                slot,
                stream: stream.clone(),
                phase: streaming::Phase::Failed,
                detail: "The video connection was interrupted".into(),
            };
            streaming(&mut app, first, failed);
        }
        assert_eq!(app.server().streaming.held().count(), 2);
        streaming(&mut app, first, streaming::Event::Lost);
        streaming(&mut app, first, streaming::Event::Catalog(Vec::new()));
        tell(
            &mut app,
            client::Event::Status(client::CONNECTION_LOST.into()),
        );
        tell(&mut app, client::Event::Connected("".into()));
        tell(&mut app, client::Event::State(state));
        streaming(&mut app, first, streaming::Event::Catalog(Vec::new()));
        let _ = asked_for(&mut to_first);
        // Their own connection took longer, but not a minute.
        let left = app.server().rewatch_until.unwrap() - Instant::now();
        assert!(left > std::time::Duration::from_secs(50), "{left:?}");
        streaming(&mut app, first, streaming::Event::Catalog(streams));
        let asked = asked_for(&mut to_first);
        assert!(asked.contains(&"a".into()) && asked.contains(&"b".into()));
    }

    /// As the client sends it: the streams end, one by one, then the connection is said to be lost.
    #[test]
    fn a_dropped_connection_brings_the_streams_back_as_they_were_laid_out() {
        let (mut app, (first, mut to_first), _second, streams) = watching_two();
        let state = app.server().state.clone();
        let _ = app.update(Message::FocusStream("a".into()));
        let _ = app.update(Message::HideStream("b".into()));
        // One stream has the screen as it happens. The hidden one is the last to end.
        let _ = app.update(Message::StreamAlone("a".into()));
        assert!(app.ui.fullscreen.is_some());
        let view = &app.server().streaming;
        let generations = [0, 1].map(|n| view.watching(&streams[n].id).unwrap().generation);
        streaming(&mut app, first, streaming::Event::Lost);
        for (slot, generation) in generations.into_iter().enumerate() {
            let stream = &streams[slot];
            let ended = streaming::Event::State {
                generation,
                slot,
                stream: stream.clone(),
                phase: streaming::Phase::Stopped,
                detail: "The server connection ended".into(),
            };
            streaming(&mut app, first, ended);
        }
        assert_eq!(app.server().streaming.watched(), 0);
        let lost = client::Event::Status(client::CONNECTION_LOST.into());
        let _ = app.update(Message::Backend(first, lost));
        assert!(app.ui.fullscreen.is_none());
        let _ = app.update(Message::Backend(first, client::Event::Connected("".into())));
        let _ = app.update(Message::Backend(first, client::Event::State(state)));
        let _ = asked_for(&mut to_first);
        streaming(&mut app, first, streaming::Event::Catalog(streams.clone()));
        let asked = asked_for(&mut to_first);
        assert!(asked.contains(&"a".into()) && asked.contains(&"b".into()));
        for (slot, stream) in streams[..2].iter().enumerate() {
            playing(&mut app, first, slot, stream);
        }
        let view = &app.server().streaming;
        assert_eq!(view.stage().unwrap().stream.id, "a", "large as before");
        assert!(view.is_hidden("b") && !view.others_hidden);
    }

    #[test]
    fn a_stream_put_away_shows_once_it_opens_by_itself() {
        let (mut app, (first, mut to_first), _second, streams) = watching_two();
        let _ = asked_for(&mut to_first);
        let _ = app.update(Message::HideStream("c".into()));
        assert!(app.server().streaming.is_hidden("c"));
        // Mara, whose camera it is.
        let _ = app.update(Message::ToggleAutoWatch(2));
        assert_eq!(asked_for(&mut to_first), ["c"]);
        assert!(!app.server().streaming.is_hidden("c"));
        // It opens as well when the connection was lost while it was only on offer.
        let _ = app.update(Message::HideStream("c".into()));
        app.server_mut().lose_streams(None);
        app.server_mut().streaming.reset();
        let due = app.server_mut().watch_again(&streams, Instant::now());
        assert!(due.contains(&"c".into()));
        assert!(!app.server().streaming.is_hidden("c"));
        // And when a try at it that failed is made again.
        playing(&mut app, first, 1, &streams[1]);
        let _ = app.update(Message::HideStream("c".into()));
        let now = Instant::now();
        let retry = WatchRetry {
            tries: 1,
            failed: now,
            due: Some(now),
        };
        let session = app.server_mut();
        session.streaming.settle();
        session.streaming.catalog = streams.clone();
        session.watch_retries.insert("c".into(), retry);
        assert_eq!(app.due_watch_retries(now), [(first, "c".to_owned())]);
        assert!(!app.server().streaming.is_hidden("c"));
        // And when it is opened for being hers, as in a channel you come to.
        playing(&mut app, first, 1, &streams[1]);
        let _ = app.update(Message::HideStream("c".into()));
        assert!(app.server().streaming.is_hidden("c"));
        app.server_mut().rewatch.clear();
        app.server_mut().streaming.settle();
        app.server_mut().catalog_seen = false;
        streaming(&mut app, first, streaming::Event::Catalog(streams));
        assert!(asked_for(&mut to_first).contains(&"c".into()));
        assert!(!app.server().streaming.is_hidden("c"));
    }

    #[test]
    fn a_layout_isnt_kept_for_a_stream_that_wont_come_back() {
        let (mut app, (first, _a), (second, _b), streams) = watching_two();
        app.server_mut().streaming.watching[0].comeback.by_hand = true;
        app.server_mut().streaming.watching[1].comeback.by_hand = true;
        let _ = app.update(Message::FocusStream("b".into()));
        let _ = app.update(Message::SwitchServer(second));
        let _ = app.update(Message::SwitchServer(first));
        assert!(!app.server().streaming.had_a_place("b"));
        // Neither once the wait for the rest is over.
        playing(&mut app, first, 1, &streams[1]);
        app.server_mut().streaming.leave(|_| true);
        assert!(app.server().streaming.had_a_place("b"));
        app.server_mut().streaming.clear_picture();
        let _ = app.update(Message::WatchStream("c".into()));
        assert!(!app.server().streaming.had_a_place("b"));
    }

    /// Folded away, the others come back for a stream you ask for, which would otherwise join
    /// them out of sight. In full screen as well, and once that is left.
    #[test]
    fn a_stream_you_ask_for_is_not_folded_away() {
        let (mut app, (_, mut to_first), _second, _streams) = watching_two();
        let _ = asked_for(&mut to_first);
        let _ = app.update(Message::FocusStream("a".into()));
        let _ = app.update(Message::HideOtherStreams(true));
        let _ = app.update(Message::StreamAlone("a".into()));
        assert!(app.server().streaming.others_hidden);
        let _ = app.update(Message::WatchStream("c".into()));
        assert!(!app.server().streaming.others_hidden);
        let _ = app.update(Message::LeaveFullscreen);
        assert!(!app.server().streaming.others_hidden);
        assert_eq!(app.server().streaming.focused.as_deref(), Some("a"));
    }

    #[test]
    fn a_hidden_stream_plays_on_and_comes_back() {
        let (mut app, (first, mut to_first), _second, streams) = watching_two();
        let _ = asked_for(&mut to_first);
        app.ui.stream_hover = Some("b".into());
        let _ = app.update(Message::HideStream("b".into()));
        assert!(to_first.try_recv().is_err(), "the server isn't told");
        assert!(app.ui.stream_hover.is_none(), "its bar went with it");
        let view = &app.server().streaming;
        assert_eq!((view.watched(), view.shown().count()), (2, 1));
        // Watching one you had put away brings it back, as does the button over the streams.
        let _ = app.update(Message::HideStream("c".into()));
        assert!(app.server().streaming.is_hidden("c"));
        let _ = app.update(Message::WatchStream("c".into()));
        assert!(!app.server().streaming.is_hidden("c"));
        let _ = app.update(Message::ShowStream(Some("b".into())));
        assert_eq!(app.server().streaming.shown().count(), 2);
        // Away and back, one that was hidden still is.
        let _ = app.update(Message::HideStream("b".into()));
        let second = app.sessions[1].id;
        let _ = app.update(Message::SwitchServer(second));
        let _ = app.update(Message::SwitchServer(first));
        for (slot, stream) in streams[..2].iter().enumerate() {
            playing(&mut app, first, slot, stream);
        }
        assert!(app.server().streaming.is_hidden("b"));
        // With all of them hidden one by one, the tab over the last brings them back.
        let _ = app.update(Message::HideStream("c".into()));
        let _ = app.update(Message::ShowOthers);
        assert!(
            !["b", "c"]
                .iter()
                .any(|id| app.server().streaming.is_hidden(id))
        );
    }

    #[test]
    fn leaving_a_server_you_share_on_asks_about_that_one() {
        let (mut app, (first, _a), (second, _b)) = two_servers();
        streaming(
            &mut app,
            second,
            streaming::Event::Publishing(streaming::publishing::Status {
                key: 1,
                active: true,
                ..Default::default()
            }),
        );
        let stopping = |app: &App, id| app.session(id).is_none_or(|session| session.stopping);
        let _ = app.update(Message::StopServer(second));
        assert_eq!(app.disconnect_prompt, Some(second));
        assert!(!stopping(&app, second));
        // Thrown out meanwhile, there is nothing left to ask, and the other isn't left instead.
        let _ = app.update(Message::Backend(second, client::Event::Stopped(None)));
        assert_eq!(app.disconnect_prompt, None);
        let _ = app.update(Message::ConfirmDisconnect(true));
        assert!(!stopping(&app, first));
        let _ = app.update(Message::StopServer(first));
        assert!(stopping(&app, first), "not live there, so at once");
    }

    #[test]
    fn a_share_on_another_server_ends_from_its_own_menu() {
        let (mut app, (first, mut to_first), (second, mut to_second)) = two_servers();
        while to_first.try_recv().is_ok() || to_second.try_recv().is_ok() {}
        let _ = app.update(Message::StopSharingOn(second));
        assert!(matches!(
            to_second.try_recv(),
            Ok(client::Command::StopSharing(None))
        ));
        assert!(to_first.try_recv().is_err());
        assert_eq!(app.active, Some(first));
    }

    #[test]
    fn a_line_for_you_on_another_server_sounds_and_waits_on_its_tile() {
        let (mut app, (first, _a), (second, _b)) = two_servers();
        app.window_focused = true;
        let chat = &mut app.server_mut().chat;
        let line = chat.add(
            chat::Scope::Channel,
            chat::Kind::Message,
            false,
            "Mara".into(),
            "Lobby".into(),
            "hey you",
            "21:04".into(),
        );
        let line = line.clone();
        let line = |mention| chat::Entry {
            mention,
            ..line.clone()
        };
        for (id, mention, sounds, waiting) in [
            (second, false, 0, 0),
            (second, true, 1, 1),
            (first, true, 0, 1),
        ] {
            app.played_sounds.clear();
            app.chat_arrived(id, line(mention));
            assert_eq!(app.played_sounds.len(), sounds, "{id:?} {mention}");
            assert_eq!(app.session(second).unwrap().unseen_mentions, waiting);
        }
        let _ = app.update(Message::SwitchServer(second));
        assert_eq!(app.server().unseen_mentions, 0);
    }

    #[test]
    fn the_server_you_are_deafened_on_is_quiet_about_who_comes_and_goes() {
        let (mut app, (first, _a), (second, _b)) = two_servers();
        let _ = app.update(Message::DeafenOn(second));
        app.played_sounds.clear();
        app.play_sound_from(second, sounds::Sound::PersonJoinedChannel);
        assert!(app.played_sounds.is_empty());
        app.play_sound_from(second, sounds::Sound::Poke);
        app.play_sound_from(first, sounds::Sound::PersonJoinedChannel);
        assert_eq!(app.played_sounds.len(), 2);
    }

    #[test]
    fn a_server_that_connects_leaves_full_screen_alone() {
        let (mut app, (first, _a), (second, _b)) = two_servers();
        app.ui.fullscreen = Some(app.server().streaming.arrangement());
        let session = app.session_mut(second).unwrap();
        session.connected = false;
        session.activate_on_connect = true;
        let connected = || client::Event::Connected(String::new());
        let _ = app.update(Message::Backend(second, connected()));
        assert_eq!(app.active, Some(first));
        assert!(app.ui.fullscreen.is_some());
        // Nor does it come to the front later by itself.
        app.ui.fullscreen = None;
        let _ = app.update(Message::Backend(second, connected()));
        assert_eq!(app.active, Some(first));
    }

    #[test]
    fn at_launch_the_server_that_is_up_is_shown() {
        let (mut app, (first, _a), (second, _b)) = two_servers();
        let down = |app: &mut App| {
            let session = app.session_mut(first).unwrap();
            session.connected = false;
            session.outage = Some(Outage {
                cause: client::Cause::NoAnswer,
                next_try: Instant::now(),
            });
        };
        down(&mut app);
        app.show_one_that_is_up();
        assert_eq!(app.active, Some(first), "you chose it");
        app.settling = true;
        app.show_one_that_is_up();
        assert_eq!(app.active, Some(second));
        // Once: the first one coming up changes nothing, nor the second going.
        assert!(!app.settling);
        // Neither does one that got through first and drops hours later.
        app.activate(Some(first));
        app.settling = true;
        let _ = app.update(Message::Backend(
            first,
            client::Event::Connected(String::new()),
        ));
        assert!(!app.settling);
        down(&mut app);
        app.show_one_that_is_up();
        assert_eq!(app.active, Some(first));
        // Nor one shown in place of a server that refused you.
        app.settling = true;
        let _ = app.update(Message::Backend(first, client::Event::Stopped(None)));
        assert_eq!(app.active, Some(second));
        assert!(!app.settling);
    }

    #[test]
    fn an_update_brings_back_a_server_that_was_reconnecting() {
        let (mut app, (first, _a), (second, _b)) = two_servers();
        for (id, address) in [(first, "a.example"), (second, "b.example")] {
            app.session_mut(id).unwrap().address = address.into();
        }
        let session = app.server_mut();
        (session.connected, session.reconnecting) = (false, true);
        let resume = app.resume_snapshot();
        let servers: Vec<_> = resume.servers.iter().map(|s| s.address.as_str()).collect();
        assert_eq!(servers, ["a.example", "b.example"]);
        assert_eq!(resume.active.as_deref(), Some("a.example"));
        app.session_mut(second).unwrap().stopping = true;
        assert_eq!(app.resume_snapshot().servers.len(), 1);
    }

    #[test]
    fn the_rail_stays_when_the_other_server_goes_by_itself() {
        let (mut app, (first, _a), (second, _b)) = two_servers();
        let _ = app.update(Message::Backend(second, client::Event::Stopped(None)));
        assert!(app.ui.rail_kept);
        let _ = app.update(Message::Backend(first, client::Event::Stopped(None)));
        assert!(!app.ui.rail_kept);
        let (mut app, _first, (second, _b)) = two_servers();
        let _ = app.update(Message::StopServer(second));
        let _ = app.update(Message::Backend(second, client::Event::Stopped(None)));
        assert!(!app.ui.rail_kept, "you left it");
    }

    #[test]
    fn a_servers_mark_switches_that_server_alone() {
        let (mut app, (first, mut to_first), (second, mut to_second)) = two_servers();
        let _ = app.update(Message::MuteOn(first));
        assert!(matches!(
            to_first.try_recv(),
            Ok(client::Command::Mute(false))
        ));
        assert!(to_second.try_recv().is_err());
        assert_eq!(muted(&app, [first, second]), [false, true]);
        // Off screen it does the same, and nothing moves.
        let _ = app.update(Message::MuteOn(second));
        assert!(matches!(
            to_second.try_recv(),
            Ok(client::Command::Mute(false))
        ));
        assert_eq!(muted(&app, [first, second]), [false, false]);
        assert_eq!(app.active, Some(first));
        let _ = app.update(Message::DeafenOn(second));
        assert_eq!(deafened(&app, [first, second]), [false, true]);
        let _ = app.update(Message::DeafenOn(first));
        assert_eq!(deafened(&app, [first, second]), [true, true]);
    }

    /// The buttons, their keys and the tray are about what you are looking at, and about nothing
    /// else, whoever hears you elsewhere.
    #[test]
    fn muting_changes_the_server_on_screen_alone() {
        for press in [Message::Mute, Message::Shortcut(shortcuts::Action::Mute)] {
            let (mut app, (first, _a), (second, mut to_second)) = two_servers();
            let both = [first, second];
            let _ = app.update(Message::MuteOn(first));
            let _ = app.update(Message::SwitchServer(second));
            assert_eq!(muted(&app, both), [false, true]);
            assert_eq!(app.microphone_icon(), Icon::MicOff, "not heard here");
            assert!(app.microphone_open_anywhere());

            let _ = app.update(press.clone());
            assert_eq!(muted(&app, both), [false, false]);
            assert_eq!(app.microphone_icon(), Icon::Mic);
            let _ = app.update(press.clone());
            assert_eq!(muted(&app, both), [false, true], "still heard on the first");
            assert!(!app.muted_everywhere(), "so you talk to somebody");
            assert!(matches!(
                to_second.try_recv(),
                Ok(client::Command::Mute(false))
            ));
            assert!(matches!(
                to_second.try_recv(),
                Ok(client::Command::Mute(true))
            ));

            // Muted by its mark, the other stays so.
            let _ = app.update(Message::MuteOn(first));
            assert!(app.muted_everywhere());
            let _ = app.update(press.clone());
            assert_eq!(muted(&app, both), [true, false]);

            // Deafened here you aren't heard, but you would be once you undeafen.
            let _ = app.update(Message::MuteOn(first));
            let _ = app.update(Message::DeafenOn(second));
            assert_eq!(app.microphone_icon(), Icon::MicOff);
            assert!(app.heard_elsewhere());
            let _ = app.update(press.clone());
            assert_eq!(muted(&app, both), [false, true]);
            let _ = app.update(press.clone());
            assert_eq!(muted(&app, both), [false, false]);

            // One that isn't through yet has no microphone to switch; the others keep theirs.
            app.session_mut(second).unwrap().connected = false;
            assert!(app.microphone_open_anywhere());
            assert_eq!(app.microphone_icon(), Icon::MicOff, "not heard here yet");
            app.played_sounds.clear();
            let _ = app.update(press);
            assert_eq!(muted(&app, both), [false, false]);
            assert!(app.played_sounds.is_empty());
        }
    }

    /// Find Me, from the menu of a server off screen: it is shown, and nothing stays folded over
    /// the channel you are in. What else you folded stays so.
    #[test]
    fn finding_yourself_unfolds_only_what_hides_you() {
        let (mut app, (first, _a), (second, _b)) = two_servers();
        let room = |id, depth, members| client::Channel {
            id,
            depth,
            members,
            ..client::Channel::default()
        };
        let me = client::Member {
            id: 9,
            is_self: true,
            ..client::Member::default()
        };
        let session = app.session_mut(second).unwrap();
        session.state.channels = vec![
            room(1, 0, Vec::new()),
            room(2, 1, Vec::new()),
            room(3, 0, Vec::new()),
            room(4, 1, Vec::new()),
            room(5, 2, Vec::new()),
            room(6, 1, vec![me.clone()]),
            room(7, 0, Vec::new()),
        ];
        session.collapsed_channels = [1, 3, 4, 6, 7].into();
        // Nowhere yet: it is shown all the same.
        let _ = app.update(Message::FindMe(second));
        assert_eq!(app.active, Some(second));
        assert!(!app.ui.found_me);
        let _ = app.update(Message::SwitchServer(first));

        app.session_mut(second).unwrap().state.current = Some(room(6, 1, vec![me]));
        let _ = app.update(Message::FindMe(second));
        assert_eq!(app.active, Some(second));
        assert_eq!(app.server().collapsed_channels, [1, 4, 7].into());
        // Asked again, the first one's end leaves the mark on.
        let find = app.ui.finds;
        let _ = app.update(Message::FindMe(second));
        let _ = app.update(Message::FoundMeSeen(find));
        assert!(app.ui.found_me);
        let _ = app.update(Message::FoundMeSeen(find + 1));
        assert!(!app.ui.found_me);
        // The mark is about the server on screen.
        let _ = app.update(Message::FindMe(second));
        let _ = app.update(Message::SwitchServer(first));
        assert!(!app.ui.found_me);
    }

    /// The dialog's list arrives a moment after it was asked for, on whichever server is shown
    /// by then. The one it was opened on went on waiting for it.
    #[test]
    fn switching_servers_while_the_screens_are_listed_leaves_no_dialog_waiting() {
        let (mut app, (first, _a), (second, _b)) = two_servers();
        let loading = |app: &App, id| app.session(id).unwrap().streaming.sharing.loading;
        let _ = app.update(Message::RefreshShareSources);
        assert!(loading(&app, first));
        let _ = app.update(Message::SwitchServer(second));
        assert!(!loading(&app, first) && !loading(&app, second));
        let _ = app.update(Message::ShareSources(Err("no screens".into())));
        assert!(app.alerts.current().is_none(), "this one never asked");
        let _ = app.update(Message::SwitchServer(first));
        let _ = app.update(Message::RefreshShareSources);
        assert!(loading(&app, first), "it looks again");
    }

    #[test]
    fn deafening_changes_the_server_on_screen_alone() {
        for press in [
            Message::Deafen,
            Message::Shortcut(shortcuts::Action::Deafen),
        ] {
            let (mut app, (first, _a), (second, _b)) = two_servers();
            let both = [first, second];
            let _ = app.update(press.clone());
            assert_eq!(deafened(&app, both), [true, false]);
            assert_eq!(app.playback_icon(), Icon::HeadphoneOff);
            let _ = app.update(Message::SwitchServer(second));
            assert_eq!(app.playback_icon(), Icon::Headphones, "you hear this one");
            let _ = app.update(press.clone());
            assert_eq!(deafened(&app, both), [true, true]);
            let _ = app.update(press);
            assert_eq!(deafened(&app, both), [true, false]);
        }
    }

    /// Each server comes back from an update's restart as you had it there, whichever is first.
    #[test]
    fn an_update_keeps_each_servers_microphone_and_one_that_never_got_through() {
        let (mut app, (first, _a), (second, _b)) = two_servers();
        for (id, address) in [(first, "a.example"), (second, "b.example")] {
            app.session_mut(id).unwrap().address = address.into();
            app.set_muted(id, false);
        }
        let _ = app.update(Message::Mute);
        let _ = app.update(Message::DeafenOn(second));
        // One more waits for the network since sign-in, on its way to a channel.
        let (waiting, _c) = connection(&mut app);
        let session = app.session_mut(waiting).unwrap();
        session.address = "c.example".into();
        session.join_on_connect(9);
        session.outage = Some(Outage {
            cause: client::Cause::NoAnswer,
            next_try: Instant::now(),
        });
        let saved = app.resume_snapshot().servers;
        assert_eq!(saved.len(), 3);
        assert!(saved[0].muted && !saved[0].untouched);
        assert!(saved[2].untouched && saved[2].channel == Some(9));
        assert_eq!(MicBack::new(&saved[2]), None);

        let (mut back, (first, _a), (second, _b)) = two_servers();
        for (id, saved) in [(first, &saved[0]), (second, &saved[1])] {
            let session = back.session_mut(id).unwrap();
            session.connected = false;
            session.muted = true;
            session.mic = MicBack::new(saved);
        }
        for id in [first, second] {
            let _ = back.update(Message::Backend(
                id,
                client::Event::Connected(String::new()),
            ));
        }
        assert_eq!(muted(&back, [first, second]), [true, false]);
        assert_eq!(deafened(&back, [first, second]), [false, true]);
    }

    #[test]
    fn a_default_channel_doesnt_keep_the_microphone_from_being_as_you_left_it() {
        let (mut app, root) = saved_fixture("mic-default-channel");
        app.mic_start = settings::MicStart::AsLeft;
        app.address = "one.example".into();
        let open = settings::MicLeft {
            muted: false,
            deafened: false,
        };
        let saved = app.saved.as_mut().unwrap();
        saved.mic_left.insert("one.example".into(), open);
        let (id, _commands) = connection(&mut app);
        app.server_mut().join_on_connect(3);
        let _ = app.update(Message::Backend(
            id,
            client::Event::Connected(String::new()),
        ));
        assert!(!app.server().muted);
        // Muted by an update that never let it hear you, it stays so the next time as well.
        app.server_mut().connected = false;
        app.server_mut().muted = true;
        app.server_mut().mic = Some(MicBack {
            muted: true,
            ..MicBack::default()
        });
        let _ = app.update(Message::Backend(
            id,
            client::Event::Connected(String::new()),
        ));
        assert!(app.saved.as_ref().unwrap().mic_left["one.example"].muted);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn talking_only_on_one_server_mutes_the_others() {
        let (mut app, (first, _a), (second, _b)) = two_servers();
        let both = [first, second];
        let _ = app.update(Message::Mute);
        let _ = app.update(Message::DeafenOn(second));
        let _ = app.update(Message::TalkOnlyOn(second));
        assert_eq!(muted(&app, both), [true, false]);
        assert_eq!(deafened(&app, both), [false, false]);
        assert_eq!(app.active, Some(first), "you stay where you are");
    }

    /// One still on its way, after an update or at sign-in, was to come up as it was left: open.
    #[test]
    fn talking_only_on_one_server_mutes_those_still_connecting() {
        let open = settings::MicLeft {
            muted: false,
            deafened: false,
        };
        for mic in [Some(MicBack::default()), None] {
            let (mut app, (first, _a), (second, _b)) = two_servers();
            app.mic_start = settings::MicStart::AsLeft;
            let mut saved = settings::Settings::default();
            saved.mic_left.insert("a.example".into(), open);
            app.saved = Some(saved);
            let session = app.session_mut(first).unwrap();
            session.address = "a.example".into();
            (session.connected, session.muted, session.mic) = (false, true, mic);
            let _ = app.update(Message::TalkOnlyOn(second));
            let connected = client::Event::Connected(String::new());
            let _ = app.update(Message::Backend(first, connected));
            assert_eq!(muted(&app, [first, second]), [true, false]);
        }
    }

    #[test]
    fn servers_keep_the_saved_lists_order_and_the_last_one_shown_takes_over() {
        let (mut app, (first, _a), (second, _b)) = two_servers();
        let (third, _c) = connection(&mut app);
        for (id, address) in [(first, "c.example"), (second, "a.example"), (third, "x")] {
            app.session_mut(id).unwrap().address = address.into();
        }
        app.servers = ["a.example", "b.example", "c.example"]
            .map(settings::Server::new)
            .to_vec();
        let order = |app: &App| -> Vec<_> { app.rail_sessions().map(|s| s.id).collect() };
        assert_eq!(order(&app), [second, first, third]);
        // The third was looked at last, but is still connecting.
        for id in [second, third, first] {
            let _ = app.update(Message::SwitchServer(id));
        }
        assert_eq!(app.next_active(first), Some(second));
        app.session_mut(third).unwrap().connected = true;
        assert_eq!(app.next_active(first), Some(third));
        app.session_mut(third).unwrap().stopping = true;
        assert_eq!(app.next_active(first), Some(second));
    }

    #[test]
    fn a_background_error_names_its_server_and_leaves_the_active_view_alone() {
        let (mut app, (first, _a), (second, _b)) = two_servers();
        app.server_mut().talking = BTreeSet::from([2]);
        let _ = app.update(Message::Backend(
            second,
            client::Event::Warning {
                source: Source::Join,
                detail: "No room".into(),
            },
        ));
        let alert = app.alerts.current().unwrap();
        assert_eq!(alert.server.as_deref(), Some("Second"));
        assert_eq!(alert.source, Source::Join);
        let _ = app.update(Message::DismissAlert(app.alerts.current().unwrap().id));
        // Its connection dropping takes it off the rail and nothing else.
        let _ = app.update(Message::Backend(
            second,
            client::Event::Status("Lost".into()),
        ));
        let _ = app.update(Message::Backend(
            second,
            client::Event::Stopped(Some((Source::Connection, "Kicked".into()))),
        ));
        assert_eq!(app.active, Some(first));
        assert_eq!(app.server().talking, BTreeSet::from([2]));
        assert!(app.server().connected);
        assert_eq!(
            app.alerts.current().unwrap().server.as_deref(),
            Some("Second")
        );
        assert!(app.session(second).is_none());
        // An event from a server that has gone is dropped.
        let _ = app.update(Message::Backend(
            second,
            client::Event::Status("Late".into()),
        ));
        assert_eq!(app.sessions.len(), 1);
    }

    #[test]
    fn a_poke_on_a_background_server_counts_and_clears_on_switch() {
        let (mut app, (first, _a), (second, _b)) = two_servers();
        for from in ["Mara", "Theo"] {
            let _ = app.update(Message::Backend(
                second,
                client::Event::Poked {
                    key: "uid-9".into(),
                    from: from.into(),
                    sender: 9,
                    message: String::new(),
                },
            ));
        }
        assert_eq!(app.session(second).unwrap().unseen_pokes, 2);
        assert!(
            app.server().pokes.is_empty(),
            "no dialog over the active view"
        );
        let _ = app.update(Message::SwitchServer(second));
        assert_eq!(app.session(second).unwrap().unseen_pokes, 0);
        assert_eq!(app.server().pokes.len(), 2, "still there to read");
        // On the active server it's the usual notification, with no marker.
        let _ = app.update(Message::Backend(
            second,
            client::Event::Poked {
                key: "uid-9".into(),
                from: "Noor".into(),
                sender: 9,
                message: String::new(),
            },
        ));
        assert_eq!(app.session(second).unwrap().unseen_pokes, 0);
        let _ = app.update(Message::SwitchServer(first));
        assert_eq!(app.session(first).unwrap().unseen_pokes, 0);
    }

    #[test]
    fn disconnecting_activates_another_server_or_returns_home() {
        let (mut app, (first, mut first_commands), (second, _b)) = two_servers();
        let _ = app.update(Message::Stop);
        assert!(matches!(
            first_commands.try_recv(),
            Ok(client::Command::Stop)
        ));
        assert_eq!(
            app.active,
            Some(second),
            "the other server takes over at once"
        );
        assert!(
            app.rail_sessions().all(|session| session.id != first),
            "one being disconnected leaves the rail"
        );
        let _ = app.update(Message::Backend(first, client::Event::Stopped(None)));
        let _ = app.update(Message::Stop);
        assert_eq!(
            app.active,
            Some(second),
            "the last one stays on screen as it stops"
        );
        let _ = app.update(Message::Backend(second, client::Event::Stopped(None)));
        assert_eq!(app.active, None);
        assert!(app.idle());
        assert_eq!(app.server().status, "Disconnected");
    }

    #[test]
    fn quitting_waits_for_every_server_to_stop() {
        let (mut app, (first, mut a), (second, mut b)) = two_servers();
        assert!(matches!(app.update(Message::Quit), Task::None));
        assert!(matches!(a.try_recv(), Ok(client::Command::Stop)));
        assert!(matches!(b.try_recv(), Ok(client::Command::Stop)));
        assert!(matches!(
            app.update(Message::Backend(first, client::Event::Stopped(None))),
            Task::None
        ));
        assert!(matches!(
            app.update(Message::Backend(second, client::Event::Stopped(None))),
            Task::Exit
        ));
    }

    #[test]
    fn only_the_active_server_sets_what_the_mic_meter_shows() {
        let (mut app, (first, _a), (second, _b)) = two_servers();
        let meter = |level| client::Event::Meter {
            level,
            sent: 3,
            received: 4,
            audio_buffer_bytes: 9,
        };
        let _ = app.update(Message::Backend(second, meter(0.9)));
        assert_eq!(app.level, 0.0);
        assert_eq!(app.session(second).unwrap().sent, 3);
        let _ = app.update(Message::Backend(first, meter(0.4)));
        assert_eq!(app.level, 0.4);
        // Each server says for itself whether it hears you.
        let _ = app.update(Message::Backend(second, client::Event::Transmitting(true)));
        assert!(!app.server().transmitting);
        let _ = app.update(Message::SwitchServer(second));
        assert!(app.server().transmitting, "looking there changes nothing");
    }

    #[test]
    fn a_microphone_test_and_server_connections_exclude_each_other() {
        let (mut app, _root) = setup_fixture("exclusive");
        let (sender, _commands) = mpsc::channel(4);
        live(&mut app, sender);
        app.loopback = true;
        assert!(!app.idle());
        // The running test holds the fields and blocks connecting.
        let _ = app.update(Message::Connect(0));
        assert_eq!(app.sessions.len(), 1);
    }

    #[test]
    fn tucked_away_streams_come_back_with_the_grid_or_a_layout_choice() {
        let (mut app, _first, _second) = two_servers();
        let _ = app.update(Message::HideOtherStreams(true));
        assert!(app.server().streaming.others_hidden);
        let _ = app.update(Message::StreamLayout(None));
        assert!(
            !app.server().streaming.others_hidden,
            "the grid shows every stream"
        );
        let _ = app.update(Message::HideOtherStreams(true));
        let _ = app.update(Message::StreamLayout(Some(streaming::Strip::Beside)));
        assert!(
            !app.server().streaming.others_hidden,
            "choosing where the others go shows them"
        );
    }

    /// One share running on the shown server, key 1, as its publisher reports it.
    fn share_running(app: &mut App) {
        app.server_mut()
            .streaming
            .update(streaming::Event::Publishing(
                streaming::publishing::Status {
                    key: 1,
                    active: true,
                    ..Default::default()
                },
            ));
    }

    #[test]
    fn switching_servers_reports_streaming_from_the_new_one() {
        let (mut app, (first, _a), (second, _b)) = two_servers();
        app.server_mut()
            .streaming
            .watching
            .push(streaming::Watching {
                stream: streaming::StreamInfo {
                    id: "a".into(),
                    publisher: 7,
                    name: "Window".into(),
                    viewers: 1,
                    has_audio: false,
                    server_relayed: false,
                },
                slot: 0,
                generation: 1,
                phase: streaming::Phase::Receiving,
                detail: String::new(),
                stats: streaming::Stats::default(),
                frame: None,
                own: None,
                comeback: Default::default(),
            });
        share_running(&mut app);
        let _ = app.update(Message::StreamLayout(Some(streaming::Strip::Beside)));
        let _ = app.update(Message::SwitchServer(second));
        assert!(app.server().streaming.watching.is_empty());
        assert_eq!(app.server().streaming.strip, streaming::Strip::Beside);
        assert!(app.session(first).unwrap().streaming.watching.is_empty());
        assert!(
            app.session(first).unwrap().streaming.sharing.active(),
            "a share in the background is left running"
        );
    }

    #[test]
    fn setup_passes_over_permissions_with_nothing_to_do_and_keeps_dont_ask_again() {
        let (mut app, root) = setup_fixture("skip-permissions");
        let path = root.join("settings.json");
        assert!(
            app.ui.nickname.focused,
            "the first field takes the keyboard"
        );
        let _ = app.update(Message::DeclineInstall(true));
        app.permissions.status = [
            permissions::Status::Granted,
            permissions::Status::NotRequired,
            permissions::Status::NotRequired,
        ];
        let _ = app.update(Message::SetupNext);
        assert_eq!(app.onboarding_error.as_deref(), Some("Enter a nickname."));
        let _ = app.update(Message::Nickname("Al".into()));
        assert!(app.onboarding_error.is_none(), "typing clears it");
        let _ = app.update(Message::SetupNext);
        assert!(app.onboarding_error.is_some(), "too short");
        let _ = app.update(Message::Nickname("Alex".into()));
        let _ = app.update(Message::SetupNext);
        assert_eq!(app.onboarding, Some(onboarding::Step::Server));
        assert!(app.ui.address.focused && !app.ui.nickname.focused);
        let _ = app.update(Message::Address(
            "ts3server://Voice.Example?port=9987".into(),
        ));
        let _ = app.update(Message::SetupNext);
        assert_eq!(app.onboarding, Some(onboarding::Step::Devices));
        assert_eq!(app.address, "voice.example");
        let _ = app.update(Message::SetupBack);
        assert_eq!(app.onboarding, Some(onboarding::Step::Server));
        assert!(!path.exists(), "nothing is saved before setup ends");
        assert!(
            app.edited_settings().skip_install_prompt,
            "Don't Ask Again reaches the first save"
        );
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn first_run_only_saves_after_six_steps_and_restores_devices_without_connecting() {
        let (mut app, root) = setup_fixture("complete");
        let path = root.join("settings.json");
        assert_eq!(app.onboarding, Some(onboarding::Step::Username));
        assert!(app.nickname.is_empty() && app.address.is_empty() && !path.exists());
        // Someone new sounds good to others, and hears everyone at one level.
        let first = audio_processing::Settings::first_run();
        assert_eq!(first.suppression(), audio_processing::Suppression::Strong);
        assert_eq!(app.audio_processing, first);
        assert_eq!(
            app.transmission.mode == transmission::Mode::VoiceActivation,
            audio_processing::AVAILABLE
        );
        assert!(app.even_out_voices && app.listening.even_out.load(Ordering::Relaxed));
        let _ = app.update(Message::SetupNext);
        assert_eq!(app.onboarding, Some(onboarding::Step::Username));
        assert!(app.onboarding_error.is_some());
        let _ = app.update(Message::Nickname("Alex".into()));
        let _ = app.update(Message::SetupNext);
        assert_eq!(app.onboarding, Some(onboarding::Step::Server));
        let _ = app.update(Message::SetupNext);
        assert_eq!(app.onboarding, Some(onboarding::Step::Server));
        let _ = app.update(Message::Address(" voice.example:9987 ".into()));
        let _ = app.update(Message::Password("temporary-test-password".into()));
        let _ = app.update(Message::SetupNext);
        assert_eq!(app.onboarding, Some(onboarding::Step::Permissions));
        // Permission decisions are made by the OS; denied/deferred access never becomes a fake grant.
        app.permissions.pending = Some(permissions::Kind::Microphone);
        let _ = app.update(Message::SetupNext);
        assert_eq!(app.onboarding, Some(onboarding::Step::Permissions));
        let _ = app.update(Message::PermissionDone(
            permissions::Kind::Microphone,
            Ok("Access denied".into()),
        ));
        let _ = app.update(Message::SetupNext);
        assert_eq!(app.onboarding, Some(onboarding::Step::Devices));
        let _ = app.update(Message::Input(app.devices.inputs[1].clone()));
        // The device step shows the same choices, and what is picked there is what is saved.
        let _ = app.update(Message::AudioProcessing(
            first.with_suppression(audio_processing::Suppression::Off),
        ));
        let (sender, _) = mpsc::channel(4);
        live(&mut app, sender);
        app.loopback = true;
        let _ = app.update(Message::SetupNext);
        assert_eq!(app.onboarding, Some(onboarding::Step::Devices));
        app.sessions.clear();
        app.active = None;
        app.loopback = false;
        let _ = app.update(Message::SetupNext);
        assert_eq!(app.onboarding, Some(onboarding::Step::Chat));
        // The layout picked here is kept for setup's own save.
        let _ = app.update(Message::Chat(chat::Action::Layout(chat::Layout::Feed)));
        let _ = app.update(Message::SetupNext);
        assert_eq!(app.onboarding, Some(onboarding::Step::Hotkeys));
        assert!(!path.exists());
        app.keybind_draft.toggle_mute = "F8".into();
        app.keybind_draft.toggle_deafen = "F9".into();
        let _ = app.update(Message::SetupNext);
        assert!(app.onboarding.is_none() && app.server().session.is_none());
        assert_eq!(app.password, "temporary-test-password");
        let saved = settings::load(&path).unwrap().unwrap();
        assert_eq!(saved.nickname, "Alex");
        assert_eq!(saved.servers, [settings::Server::new("voice.example")]);
        assert_eq!(saved.chat.layout, chat::Layout::Feed);
        assert_eq!(
            app.server_passwords
                .get("voice.example")
                .map(String::as_str),
            Some("temporary-test-password"),
            "the setup password is remembered for the session"
        );
        assert_eq!(saved.input_device_id.as_deref(), Some("mic-b"));
        assert_eq!(saved.output_device_id.as_deref(), Some("speaker"));
        assert_eq!(
            saved.audio_processing.suppression(),
            audio_processing::Suppression::Off
        );
        assert_eq!(
            saved.audio_processing.automatic_gain,
            audio_processing::AVAILABLE
        );
        assert_eq!(saved.transmission, transmission::Settings::first_run());
        assert!(saved.even_out_voices);
        assert_eq!(saved.keybinds.toggle_mute, "F8");
        assert!(
            !std::fs::read_to_string(&path)
                .unwrap()
                .contains("temporary-test-password")
        );
        let mut restarted = App::with_devices(app.devices.clone(), None);
        restarted.load_settings(path);
        assert!(restarted.onboarding.is_none());
        assert_eq!(restarted.input.as_ref().unwrap().id, "mic-b");
        assert!(restarted.password.is_empty());
        std::fs::remove_dir_all(root).unwrap();
    }

    /// With a backend, setup ends with the account step: setup is saved on the way in, the
    /// sign-in starts there, and skipping it only closes setup.
    #[test]
    fn setup_ends_with_an_account_step_that_saves_first_and_can_be_skipped() {
        let (mut app, root) = setup_fixture("account-step");
        app.monster
            .set_server(Some("https://collection.example".into()));
        app.nickname = "Alex".into();
        app.address = "voice.example".into();
        app.onboarding = Some(onboarding::Step::Hotkeys);
        app.keybind_draft = shortcuts::Keybinds {
            toggle_mute: "F8".into(),
            toggle_deafen: "F9".into(),
            ..shortcuts::Keybinds::default()
        };
        let _ = app.update(Message::SetupNext);
        assert_eq!(app.onboarding, Some(onboarding::Step::Account));
        let saved = settings::load(&root.join("settings.json"))
            .unwrap()
            .unwrap();
        assert_eq!(saved.nickname, "Alex", "saved before the account step");
        assert_eq!(app.monster.gate, Some(monster::Gate::Email));
        // Back and forth keeps it working.
        let _ = app.update(Message::SetupBack);
        assert_eq!(app.onboarding, Some(onboarding::Step::Hotkeys));
        let _ = app.update(Message::SetupNext);
        assert_eq!(app.onboarding, Some(onboarding::Step::Account));
        // Skip.
        let _ = app.update(Message::SetupNext);
        assert!(app.onboarding.is_none());
        assert_eq!(app.tab, Tab::Home);
        std::fs::remove_dir_all(root).unwrap();
    }

    /// Signed in on the account step, Finish Setup closes setup the same way.
    #[test]
    fn signing_in_on_the_account_step_then_finishing_closes_setup() {
        let (mut app, root) = setup_fixture("account-signed-in");
        app.monster
            .set_server(Some("https://collection.example".into()));
        app.nickname = "Alex".into();
        app.address = "voice.example".into();
        app.onboarding = Some(onboarding::Step::Hotkeys);
        app.keybind_draft = shortcuts::Keybinds {
            toggle_mute: "F8".into(),
            toggle_deafen: "F9".into(),
            ..shortcuts::Keybinds::default()
        };
        let _ = app.update(Message::SetupNext);
        app.monster.session = Some("s1".into());
        app.monster.gate = None;
        let _ = app.update(Message::SetupNext);
        assert!(app.onboarding.is_none());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn interrupted_setup_restarts_and_bad_hotkeys_or_failed_writes_do_not_finish_it() {
        let (mut app, root) = setup_fixture("incomplete");
        let _ = app.update(Message::Nickname("Draft".into()));
        let _ = app.update(Message::SetupNext);
        assert!(!root.exists());
        let mut restarted = App::with_devices(app.devices.clone(), None);
        restarted.load_settings(root.join("settings.json"));
        assert_eq!(restarted.onboarding, Some(onboarding::Step::Username));
        assert!(restarted.nickname.is_empty());
        app.address = "voice.example".into();
        app.onboarding = Some(onboarding::Step::Hotkeys);
        app.keybind_draft.toggle_deafen = app.keybind_draft.toggle_mute.clone();
        let _ = app.update(Message::SetupNext);
        assert!(app.onboarding.is_some() && !root.exists());
        app.keybind_draft = shortcuts::Keybinds {
            toggle_mute: "F8".into(),
            toggle_deafen: "F9".into(),
            ..shortcuts::Keybinds::default()
        };
        std::fs::write(&root, "not a directory").unwrap();
        let _ = app.update(Message::SetupNext);
        assert!(app.onboarding.is_some() && app.saved.is_none());
        assert_eq!(
            app.keybinds, app.keybind_draft,
            "The UI must describe the applied shortcuts even if saving fails"
        );
        std::fs::remove_file(root).unwrap();
    }

    #[test]
    fn corrupt_existing_settings_are_preserved_and_missing_saved_devices_are_not_replaced() {
        let (mut app, root) = setup_fixture("preserve");
        let path = root.join("settings.json");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(&path, "{ broken").unwrap();
        app.onboarding = None;
        app.load_settings(path.clone());
        assert!(app.onboarding.is_none());
        assert_eq!(app.settings_page, Some(SettingsPage::General));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{ broken");
        app.apply_settings(settings::Settings {
            input_device_id: Some("unplugged-microphone".into()),
            input_device_name: Some("Desk Microphone".into()),
            ..Default::default()
        });
        // Still chosen, so connecting works: the hub stands in for it until it's back.
        assert_eq!(
            app.input,
            Some(audio::DeviceChoice {
                id: "unplugged-microphone".into(),
                name: "Desk Microphone".into(),
            })
        );
        assert!(app.output.is_some());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn saved_devices_are_found_by_name_under_a_new_id_and_kept_while_unplugged() {
        let (mut app, root) = setup_fixture("device-names");
        let path = root.join("settings.json");
        std::fs::create_dir_all(&root).unwrap();
        // Saved before names were: ids only, one of them gone for good.
        let saved = settings::Settings {
            input_device_id: Some("mic-b".into()),
            output_device_id: Some("old-speaker-id".into()),
            ..Default::default()
        };
        settings::save(&path, &saved).unwrap();
        app.load_settings(path.clone());
        assert_eq!(app.input.as_ref().unwrap().name, "Microphone B");
        assert_eq!(
            app.output.as_ref().unwrap().name,
            "Your saved playback device",
            "unplugged and unnamed, it stays chosen"
        );
        let stored = settings::load(&path).unwrap().unwrap();
        assert_eq!(stored.input_device_name.as_deref(), Some("Microphone B"));
        assert_eq!(stored.output_device_id.as_deref(), Some("old-speaker-id"));
        assert_eq!(stored.output_device_name, None, "nothing is made up for it");
        assert!(
            app.input.is_some() && app.output.is_some(),
            "a missing device doesn't stop a session"
        );

        // Windows gave the microphone a new id; its name finds it, and the new id is kept.
        let mut renamed = stored.clone();
        renamed.input_device_id = Some("mic-b-before".into());
        settings::save(&path, &renamed).unwrap();
        let (mut restarted, _) = setup_fixture("device-names-restart");
        restarted.load_settings(path.clone());
        assert_eq!(restarted.input.as_ref().unwrap().id, "mic-b");
        assert_eq!(
            settings::load(&path)
                .unwrap()
                .unwrap()
                .input_device_id
                .as_deref(),
            Some("mic-b")
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn the_log_and_the_chat_open_apart_and_survive_a_restart() {
        let (mut app, root) = setup_fixture("log-chat");
        let path = root.join("settings.json");
        let saved = settings::Settings {
            nickname: "Saved name".into(),
            // From a version whose status bar could be folded.
            footer_hidden: true,
            // And from one whose sidebar could be dragged.
            sidebar_width: Some(280),
            // And from one whose share listed who watches under it.
            share_viewers_open: true,
            ..Default::default()
        };
        settings::save(&path, &saved).unwrap();
        app.load_settings(path.clone());
        assert!(app.chat_options.hidden, "the chat starts folded");
        let _ = app.update(Message::ChatOpen(true));
        let _ = app.update(Message::LogOpen(true));
        assert!(!app.chat_options.hidden && !app.log_pane.collapsed);
        app.chat_height = Some(321);
        let _ = app.update(Message::SaveChatHeight);
        let stored = settings::load(&path).unwrap().unwrap();
        assert!(!stored.chat.hidden && !stored.log_pane.collapsed);
        assert_eq!(stored.chat_height, Some(321));
        assert_eq!(
            stored.nickname, "Saved name",
            "the rest of the file is untouched"
        );
        assert!(stored.footer_hidden, "older versions keep theirs");
        assert_eq!(stored.sidebar_width, Some(280));
        assert!(stored.share_viewers_open);
        let _ = app.update(Message::ChatOpen(false));
        let (mut restarted, _) = setup_fixture("log-chat-restart");
        restarted.load_settings(path.clone());
        assert!(restarted.chat_options.hidden && !restarted.log_pane.collapsed);
        assert_eq!(restarted.chat_height, Some(321));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn automatic_update_downloads_save_at_once_and_survive_a_restart() {
        let (mut app, root) = setup_fixture("auto-update");
        let path = root.join("settings.json");
        settings::save(&path, &settings::Settings::default()).unwrap();
        app.load_settings(path.clone());
        assert!(app.updater.auto_download, "on by default");
        let _ = app.update(Message::Updater(updater::Event::AutoDownload(false)));
        assert!(!app.updater.auto_download);
        let stored = settings::load(&path).unwrap().unwrap();
        assert!(!stored.auto_download_updates);
        assert_eq!(
            stored.nickname, "Flexspeak",
            "the rest of the file is untouched"
        );
        let (mut restarted, _) = setup_fixture("auto-update-restart");
        restarted.load_settings(path.clone());
        assert!(!restarted.updater.auto_download);
        assert!(!restarted.edited_settings().auto_download_updates);
        let _ = restarted.update(Message::Updater(updater::Event::AutoDownload(true)));
        assert!(
            settings::load(&path)
                .unwrap()
                .unwrap()
                .auto_download_updates
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_collection_server_typed_before_it_was_built_in_is_retired() {
        let built_in = "https://collection.zirkumflex.io";
        // A file as older versions wrote it, with the server typed in Settings › WIP.
        let file = |typed: &str| {
            let mut json = serde_json::to_value(settings::Settings::default()).unwrap();
            let fields = json.as_object_mut().unwrap();
            fields.insert("monster_server".into(), typed.into());
            fields.insert("monster_session".into(), "sealed".into());
            fields.insert("settings_sync".into(), false.into());
            fields.insert("settings_sync_version".into(), 5.into());
            json.to_string()
        };
        // The same server, typed with a slash: the session and version still hold.
        let (mut app, root) = setup_fixture("retired-server-same");
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("settings.json");
        std::fs::write(&path, file(&format!("{built_in}/"))).unwrap();
        app.monster.set_server(Some(built_in.into()));
        app.load_settings(path.clone());
        let saved = app.saved.clone().unwrap();
        assert_eq!(saved.backend_session.as_deref(), Some("sealed"));
        assert_eq!(app.settings_sync.seen, 5);
        assert_eq!(saved.retired_server, None);
        let edited = app.edited_settings();
        assert_eq!(
            edited.retired_server, saved.retired_server,
            "nothing looks unsaved"
        );
        assert_eq!(edited.retired_settings_sync, saved.retired_settings_sync);
        assert_eq!(edited.backend_session, saved.backend_session);
        // Another server: its session and the version that account saw are dropped.
        let (mut other, other_root) = setup_fixture("retired-server-other");
        std::fs::create_dir_all(&other_root).unwrap();
        let other_path = other_root.join("settings.json");
        std::fs::write(&other_path, file("https://collection.example.com")).unwrap();
        other.monster.set_server(Some(built_in.into()));
        other.load_settings(other_path.clone());
        assert_eq!(other.saved.as_ref().unwrap().backend_session, None);
        assert_eq!(other.settings_sync.seen, 0);
        // The next save leaves the old fields out.
        let _ = other.update(Message::Appearance(settings::Appearance {
            disable_animations: true,
            ..settings::Appearance::default()
        }));
        let text = std::fs::read_to_string(&other_path).unwrap();
        assert!(!text.contains("monster_server"), "{text}");
        assert!(!text.contains("\"settings_sync\""), "{text}");
        assert!(!text.contains("monster_session"), "{text}");
        assert!(!text.contains("backend_session"), "{text}");
        std::fs::remove_dir_all(root).unwrap();
        std::fs::remove_dir_all(other_root).unwrap();
    }

    #[test]
    fn appearance_choices_save_alone_and_survive_a_restart() {
        let (mut app, root) = setup_fixture("appearance");
        let path = root.join("settings.json");
        settings::save(&path, &settings::Settings::default()).unwrap();
        app.load_settings(path.clone());
        let chosen = settings::Appearance {
            scheme: settings::ColorScheme::Light,
            light_theme: settings::ThemeName::Ocean,
            dark_theme: settings::ThemeName::Ember,
            disable_animations: true,
            dark_theme_id: Some("catppuccin-mocha".into()),
            ..settings::Appearance::default()
        };
        let _ = app.update(Message::Appearance(chosen.clone()));
        let stored = settings::load(&path).unwrap().unwrap();
        assert_eq!(stored.appearance, chosen);
        assert_eq!(stored.nickname, settings::Settings::default().nickname);
        let (mut restarted, _) = setup_fixture("appearance-restart");
        restarted.load_settings(path);
        assert_eq!(restarted.appearance, chosen);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_finished_update_install_records_every_server_then_closes() {
        let (mut app, root) = setup_fixture("resume-write");
        let path = root.join("settings.json");
        settings::save(&path, &settings::Settings::default()).unwrap();
        app.load_settings(path.clone());
        let (first, _a) = connection(&mut app);
        let session = app.session_mut(first).unwrap();
        session.connected = true;
        session.muted = false;
        session.password = "server secret".into();
        session.address = "ts.zirkumflex.io".into();
        session.state.current = Some(client::Channel {
            id: 9,
            ..client::Channel::default()
        });
        session.channel_secret = Some((9, "channel secret".into()));
        let (second, _b) = connection(&mut app);
        let session = app.session_mut(second).unwrap();
        session.connected = true;
        session.deafened = true;
        session.address = "two.example".into();
        app.tab = Tab::Statistics;
        app.updater = updater::Updater::new(
            updater::Build::parse_tag("v0.1.0-build.6"),
            Ok(updater::Package::MacApp),
            true,
        );
        app.updater.phase = updater::Phase::Installing;
        let _ = app.update(Message::Updater(updater::Event::Installed(Ok(()))));
        assert!(
            app.closing && app.sessions.iter().all(|session| session.stopping),
            "every session ends before exit"
        );
        let saved = resume::take(&resume::path(&path), SystemTime::now()).unwrap();
        assert_eq!(saved.page, resume::Page::Statistics);
        assert_eq!(saved.active.as_deref(), Some("two.example"));
        assert_eq!(saved.servers.len(), 2);
        assert_eq!(saved.servers[0].address, "ts.zirkumflex.io");
        assert_eq!(saved.servers[0].password, "server secret");
        assert_eq!(saved.servers[0].channel, Some(9));
        assert_eq!(saved.servers[0].channel_password, "channel secret");
        assert_eq!(
            (saved.servers[0].muted, saved.servers[0].deafened),
            (false, false)
        );
        assert!(saved.servers[1].deafened);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn after_an_update_each_server_rejoins_its_channel_with_the_same_microphone() {
        let mut app = App::with_devices(audio::Devices::default(), None);
        app.saved = Some(settings::Settings::default());
        app.servers = vec![settings::Server::new("ts.zirkumflex.io")];
        app.resume = Some(resume::Resume::new(
            resume::Page::Settings,
            vec![resume::Server {
                address: "ts.zirkumflex.io".into(),
                password: "server secret".into(),
                channel: Some(4),
                channel_password: "channel secret".into(),
                muted: false,
                deafened: true,
                ..resume::Server::default()
            }],
            None,
        ));
        // Without devices the reconnect can't start, so the resume ends there, on its page.
        let _ = app.update(Message::Resume);
        assert_eq!(app.settings_page, Some(SettingsPage::Updates));
        assert_eq!(app.password, "server secret");
        assert!(app.resume.is_none());

        // With a session under way: controls on connect, then one join once channels arrive.
        let (id, mut commands) = connection(&mut app);
        app.server_mut().resume = Some(resume::Server {
            address: "ts.zirkumflex.io".into(),
            channel: Some(4),
            channel_password: "channel secret".into(),
            ..resume::Server::default()
        });
        app.server_mut().mic = Some(MicBack {
            deafened: true,
            ..MicBack::default()
        });
        let _ = app.update(Message::Backend(
            id,
            client::Event::Connected(String::new()),
        ));
        assert!(!app.server().muted && app.server().deafened);
        assert!(matches!(
            commands.try_recv(),
            Ok(client::Command::Mute(false))
        ));
        assert!(matches!(
            commands.try_recv(),
            Ok(client::Command::Deafen(true))
        ));
        let lobby = client::Channel {
            id: 1,
            join_access: client::JoinAccess::Allowed,
            ..client::Channel::default()
        };
        let room = client::Channel {
            id: 4,
            has_password: true,
            join_access: client::JoinAccess::Allowed,
            ..client::Channel::default()
        };
        let _ = app.update(Message::Backend(
            id,
            client::Event::State(client::Snapshot {
                channels: vec![lobby.clone(), room],
                current: Some(lobby),
                ..client::Snapshot::default()
            }),
        ));
        match commands.try_recv() {
            Ok(client::Command::Join(4, password)) => assert_eq!(password, "channel secret"),
            other => panic!("expected a join, got {other:?}"),
        }
        assert!(app.server().resume.is_none(), "only once");
        assert_eq!(
            app.server().channel_secret,
            Some((4, "channel secret".into()))
        );
    }

    /// A share as it runs, for what an update's restart records of it.
    fn running_share(
        kind: streaming::publishing::SourceKind,
        name: &str,
    ) -> streaming::publishing::Status {
        streaming::publishing::Status {
            key: 1,
            active: true,
            live: true,
            source: name.into(),
            kind: Some(kind),
            access: streaming::publishing::Access::Public,
            ..streaming::publishing::Status::default()
        }
    }

    #[test]
    fn an_update_records_what_you_share_and_with_the_setting_off_nothing_of_it() {
        use streaming::publishing::{Access, Preset, Quality, SourceKind};
        let mut app = App::with_devices(audio::Devices::default(), None);
        let (_, _commands) = connection(&mut app);
        app.server_mut().connected = true;
        app.server_mut().state.current = Some(client::Channel {
            id: 4,
            ..client::Channel::default()
        });
        assert!(!app.shares_go_on());
        let own = Quality {
            video_kbps: 7000,
            ..Preset::Smooth.quality()
        };
        app.ui.shared_games = vec![SourceKind::Window(7)];
        let headset = audio::DeviceChoice {
            id: "headset".into(),
            name: "Headset".into(),
        };
        app.monitor = |place| Some(format!("monitor {place}"));
        let sharing = &mut app.server_mut().streaming.sharing;
        // Picked in the dialog for the next share: what runs keeps its own.
        sharing.audio_device = Some(audio::DeviceChoice {
            id: "speakers".into(),
            name: "Speakers".into(),
        });
        sharing.shares = vec![
            running_share(SourceKind::Screen(Some(0)), "Main screen"),
            streaming::publishing::Status {
                access: Access::Private,
                quality: own,
                // Its output went away, but its sound is still asked for.
                output: Some(headset.clone()),
                sound_lost: true,
                ..running_share(SourceKind::Window(7), "Game")
            },
            // Being stopped as the update's restart comes.
            streaming::publishing::Status {
                stop: Some(streaming::stopped_share()),
                ..running_share(SourceKind::Window(9), "Chat")
            },
            // Ended, or picked in the Mac's own picker: neither can start by itself.
            streaming::publishing::Status {
                active: false,
                ..running_share(SourceKind::Window(8), "Notes")
            },
            running_share(SourceKind::Screen(None), "Screen or window"),
        ];
        assert!(app.shares_go_on());
        let saved = app.resume_snapshot().servers.remove(0);
        // On a Mac the main screen may be another one by then.
        let screens = if cfg!(target_os = "macos") { 0 } else { 1 };
        assert_eq!(saved.shares.len(), screens + 1);
        for screen in &saved.shares[..screens] {
            assert_eq!(screen.source.kind, SourceKind::Screen(Some(0)));
            assert_eq!(screen.source.name, "Main screen");
            assert_eq!(screen.monitor.as_deref(), Some("monitor 0"));
            assert_eq!((&screen.sound, screen.game), (&None, false));
            assert_eq!(screen.access, Access::Public);
        }
        let game = &saved.shares[screens];
        assert_eq!((&game.sound, game.game), (&Some(headset), true));
        assert_eq!(game.monitor, None);
        assert_eq!((game.access, game.quality), (Access::Private, own));

        let _ = app.update(Message::ShareAfterUpdate(false));
        assert!(!app.shares_go_on());
        let saved = app.resume_snapshot().servers.remove(0);
        assert!(saved.shares.is_empty());
        assert_eq!(saved.channel, Some(4), "you still go back to the channel");
    }

    fn output(id: &str) -> audio::DeviceChoice {
        audio::DeviceChoice {
            id: id.into(),
            name: id.into(),
        }
    }

    fn shared_source(
        kind: streaming::publishing::SourceKind,
        name: &str,
    ) -> streaming::publishing::ShareSource {
        streaming::publishing::ShareSource {
            kind,
            name: name.into(),
        }
    }

    /// Back on a server after an update's restart, with what was shared there. The server isn't
    /// the one on screen.
    struct Back {
        app: App,
        id: hub::SessionId,
        commands: mpsc::Receiver<client::Command>,
        _other: mpsc::Receiver<client::Command>,
        /// The outputs there now.
        outputs: Vec<audio::DeviceChoice>,
        screen: streaming::publishing::ShareSource,
        second: streaming::publishing::ShareSource,
        game: streaming::publishing::ShareSource,
        notes: streaming::publishing::ShareSource,
    }

    impl Back {
        fn quality() -> streaming::publishing::Quality {
            streaming::publishing::Quality {
                video_kbps: 7000,
                ..streaming::publishing::Preset::Quality.quality()
            }
        }

        /// In the channel of the shares, `(source, output of its sound)`: 0 is the main screen,
        /// 1 the second one, 7 a game and 8 the notes.
        fn with(shares: &[(u64, Option<&str>)]) -> Self {
            let mut back = Self::in_the_lobby(shares);
            back.enter(4);
            back
        }

        fn in_the_lobby(shares: &[(u64, Option<&str>)]) -> Self {
            use streaming::publishing::SourceKind::{Screen, Window};
            let screen = shared_source(Screen(Some(0)), "Main screen");
            let second = shared_source(Screen(Some(1)), "Screen 2");
            let game = shared_source(Window(7), "Game");
            let notes = shared_source(Window(8), "Notes");
            let mut app = App::with_devices(audio::Devices::default(), None);
            // As at launch: what is there by the time a share goes live counts.
            app.devices.output = Some(output("speakers"));
            app.devices.outputs = vec![output("speakers"), output("headset")];
            app.window_state = |_| streaming::WindowState::Hidden;
            app.monitor = |place| Some(format!("monitor {place}"));
            app.screen_allowed = || true;
            let (id, commands) = connection(&mut app);
            let saved = resume::Server {
                channel: Some(4),
                shares: shares
                    .iter()
                    .map(|(source, sound)| resume::Share {
                        source: match source {
                            0 => &screen,
                            1 => &second,
                            7 => &game,
                            _ => &notes,
                        }
                        .clone(),
                        monitor: (*source < 2).then(|| format!("monitor {source}")),
                        access: streaming::publishing::Access::Private,
                        quality: Self::quality(),
                        sound: sound.map(output),
                        game: *source == 7,
                    })
                    .collect(),
                ..resume::Server::default()
            };
            app.server_mut().reshare = Reshare::new(&saved, SystemTime::now());
            app.server_mut().connected = true;
            let (_, other) = connection(&mut app);
            let mut back = Self {
                app,
                id,
                commands,
                _other: other,
                outputs: vec![output("speakers"), output("headset")],
                screen,
                second,
                game,
                notes,
            };
            back.enter(1);
            back
        }

        fn enter(&mut self, channel: u64) {
            let room = |id| client::Channel {
                id,
                join_access: client::JoinAccess::Allowed,
                ..client::Channel::default()
            };
            let state = client::Snapshot {
                server_version: "6.0.0".into(),
                channels: vec![room(1), room(4)],
                current: Some(room(channel)),
                ..client::Snapshot::default()
            };
            let _ = self
                .app
                .update(Message::Backend(self.id, client::Event::State(state)));
        }

        fn session(&mut self) -> &mut ServerSession {
            self.app.session_mut(self.id).unwrap()
        }

        fn waits(&mut self) -> bool {
            self.session().reshare.is_some()
        }

        /// Whether the sources are looked through, this long from now.
        fn looks(&mut self, later: std::time::Duration) -> bool {
            !self.app.share_again(Instant::now() + later).is_empty()
        }

        /// What can be shared, as a look brings it back.
        fn find(&mut self, found: &[&streaming::publishing::ShareSource]) {
            let found = Shareable {
                sources: found.iter().map(|source| (*source).clone()).collect(),
                outputs: self.outputs.clone(),
            };
            let _ = self.app.update(Message::ShareAgain(self.id, Ok(found)));
        }

        /// What was put on air since the last call.
        fn started(&mut self) -> Vec<streaming::publishing::Options> {
            let mut started = Vec::new();
            while let Ok(command) = self.commands.try_recv() {
                match command {
                    client::Command::ResumeSharing(4, options) => started.push(options),
                    client::Command::ResumeSharing(..) => panic!("another channel"),
                    client::Command::StartSharing(_) => panic!("not a share of your own"),
                    _ => {}
                }
            }
            started
        }

        fn notice(&self, source: Source) -> Option<&str> {
            self.app
                .alerts
                .visible()
                .iter()
                .find(|alert| alert.source == source)
                .map(|alert| alert.detail.as_str())
        }

        fn told(&self) -> Option<&str> {
            self.notice(Source::StreamResume)
        }
    }

    const NOW: std::time::Duration = std::time::Duration::ZERO;

    #[test]
    fn after_an_update_what_you_shared_goes_live_again_as_it_was_and_only_there() {
        // Nothing is looked for in another channel, or before the server says what it is.
        let mut back =
            Back::in_the_lobby(&[(0, None), (7, Some("headset")), (8, Some("speakers"))]);
        assert!(!back.looks(NOW) && back.waits());
        back.enter(4);
        back.session().state.server_version.clear();
        assert!(!back.looks(NOW));
        back.enter(4);
        assert!(back.looks(NOW));
        assert!(
            !back.looks(NOW) && !back.looks(RESHARE_LOOK),
            "one at a time"
        );
        let (screen, game, notes) = (back.screen.clone(), back.game.clone(), back.notes.clone());
        let second = back.second.clone();
        back.find(&[&second, &screen, &game, &notes]);
        let started = back.started();
        let sources: Vec<_> = started.iter().map(|share| share.source.clone()).collect();
        assert_eq!(sources, [screen, game.clone(), notes]);
        // Each takes its sound from where it did.
        let sound: Vec<_> = started.iter().map(|share| share.audio.clone()).collect();
        assert_eq!(
            sound,
            [None, Some(output("headset")), Some(output("speakers"))]
        );
        for share in &started {
            assert_eq!(share.quality, Back::quality());
            assert_eq!(share.access, streaming::publishing::Access::Private);
        }
        assert_eq!(back.app.ui.shared_games, [game.kind]);
        assert!(!back.waits() && back.told().is_none());
        assert!(
            back.app.share_defaults == Default::default(),
            "the next one's own stay"
        );
    }

    #[test]
    fn a_screen_that_is_gone_after_an_update_is_said_and_never_replaced() {
        let mut back = Back::with(&[(0, None)]);
        let (screen, second) = (back.screen.clone(), back.second.clone());
        back.find(&[&second]);
        assert!(back.started().is_empty() && !back.waits());
        assert!(back.told().unwrap().contains("screen"));

        // Another monitor has its place in the list, and its name.
        let mut back = Back::with(&[(0, None), (1, None)]);
        back.app.monitor = |place| Some(format!("monitor {}", place + 1));
        back.find(&[&screen]);
        assert!(back.started().is_empty() && !back.waits());

        // The notice about one outlasts another one going live.
        let mut back = Back::with(&[(0, None), (1, None)]);
        back.find(&[&screen]);
        assert_eq!(back.started().len(), 1);
        let live = client::Event::Recovered(Source::StreamPublish);
        let _ = back.app.update(Message::Backend(back.id, live));
        assert!(back.told().unwrap().contains("screen"));
    }

    #[test]
    fn a_minimized_window_is_waited_for_after_an_update_and_a_closed_one_is_not() {
        let mut back = Back::with(&[(7, None)]);
        let game = back.game.clone();
        back.find(&[]);
        assert!(back.told().unwrap().contains("minimized") && back.waits());
        // While it is hidden nothing is listed, which would cost more than asking for it.
        assert!(!back.looks(NOW) && !back.looks(RESHARE_LOOK));
        back.app.window_state = |_| streaming::WindowState::Shown;
        assert!(!back.looks(NOW), "a moment after the last look");
        assert!(back.looks(RESHARE_LOOK));
        // Said once, however often it is looked for.
        back.find(&[]);
        assert_eq!(back.app.alerts.visible()[0].reports, 1);
        back.find(&[&game]);
        assert_eq!(back.started().len(), 1);
        assert!(back.told().is_none() && !back.waits());

        // Closed, in the meantime or from the start, it can't come back.
        for waited in [false, true] {
            let mut back = Back::with(&[(7, None)]);
            if waited {
                back.find(&[]);
            }
            back.app.window_state = |_| streaming::WindowState::Closed;
            assert!(back.looks(RESHARE_LOOK));
            back.find(&[]);
            assert!(back.told().unwrap().contains("closed") && !back.waits());
        }

        // What is said of one that can't come back stays as the other one does, or doesn't.
        for (returns, closed) in [(true, false), (false, false), (false, true)] {
            let mut back = Back::with(&[(0, None), (7, None)]);
            back.find(&[]);
            assert!(back.told().unwrap().contains("screen"));
            assert!(back.told().unwrap().contains("minimized"));
            if closed {
                back.app.window_state = |_| streaming::WindowState::Closed;
                back.find(&[]);
                assert!(back.told().unwrap().contains("closed"));
            } else if returns {
                back.find(&[&game]);
                assert_eq!(back.started().len(), 1);
            } else {
                back.session().reshare.as_mut().unwrap().until = SystemTime::now();
                assert!(!back.looks(NOW));
                assert!(back.told().unwrap().contains("didn't come back"));
            }
            assert!(back.told().unwrap().contains("screen") && !back.waits());
            assert!(!back.told().unwrap().contains("minimized"));
        }

        // Too late, it is given up on, and what was promised isn't any more.
        let mut back = Back::with(&[(7, None)]);
        back.find(&[]);
        back.app.window_state = |_| streaming::WindowState::Shown;
        assert!(back.looks(RESHARE_LOOK));
        back.session().reshare.as_mut().unwrap().until = SystemTime::now();
        back.find(&[&game]);
        assert!(back.started().is_empty(), "the list came too late");
        assert!(!back.looks(NOW) && !back.waits());
        assert!(back.told().unwrap().contains("didn't come back"));
        assert!(back.started().is_empty());

        // The two minutes run from the restart, not from when the app is open again.
        let saved = resume::Server {
            channel: Some(4),
            shares: vec![resume::Share {
                source: game.clone(),
                monitor: None,
                access: streaming::publishing::Access::Public,
                quality: Back::quality(),
                sound: None,
                game: true,
            }],
            ..resume::Server::default()
        };
        back.session().reshare = Reshare::new(&saved, SystemTime::now() - RESHARE_WAIT);
        assert!(!back.looks(NOW) && !back.waits());
    }

    fn dropped_while_sharing(on: bool) -> Back {
        let mut back = Back::in_the_lobby(&[]);
        back.enter(4);
        back.app.share_after_update = on;
        drops_while_sharing(&mut back);
        back
    }

    /// The connection drops while the screen and a game are shared, and each share ends with it.
    fn drops_while_sharing(back: &mut Back) {
        let tell = |back: &mut Back, event| {
            let _ = back.app.update(Message::Backend(back.id, event));
        };
        let share = |key, source: &streaming::publishing::ShareSource, lost: bool| {
            client::Event::Streaming(streaming::Event::Publishing(
                streaming::publishing::Status {
                    key,
                    active: !lost,
                    live: !lost,
                    lost,
                    source: source.name.clone(),
                    kind: Some(source.kind.clone()),
                    quality: Back::quality(),
                    output: (key == 2).then(|| output("headset")),
                    ..Default::default()
                },
            ))
        };
        let (screen, game) = (back.screen.clone(), back.game.clone());
        for lost in [false, true] {
            if lost {
                tell(back, client::Event::Streaming(streaming::Event::Lost));
            }
            tell(back, share(1, &screen, lost));
            tell(back, share(2, &game, lost));
        }
        tell(back, client::Event::Status(client::CONNECTION_LOST.into()));
    }

    #[test]
    fn what_a_lost_connection_ended_goes_live_again_once_it_is_back() {
        let mut back = dropped_while_sharing(true);
        assert!(back.waits() && back.told().is_none());
        assert!(!back.looks(NOW), "nothing goes on air without a server");
        // Back in the lobby first, as when the server puts you there, and then moved.
        back.session().connected = true;
        back.enter(1);
        assert!(!back.looks(NOW) && back.waits());
        back.enter(4);
        assert!(back.looks(NOW));
        let (screen, game) = (back.screen.clone(), back.game.clone());
        back.find(&[&screen, &game]);
        let started = back.started();
        let sources: Vec<_> = started.iter().map(|share| share.source.clone()).collect();
        assert_eq!(sources, [screen, game]);
        assert_eq!(started[0].quality, Back::quality());
        assert_eq!(started[1].audio, Some(output("headset")));
        assert!(!back.waits() && back.told().is_none());

        // The network goes once more right after, and again while the sources are being listed.
        drops_while_sharing(&mut back);
        assert!(back.waits() && !back.looks(NOW));
        back.session().connected = true;
        back.enter(4);
        assert!(back.looks(NOW));
        let _ = back.app.update(Message::Backend(
            back.id,
            client::Event::Status(client::CONNECTION_LOST.into()),
        ));
        let (screen, game) = (back.screen.clone(), back.game.clone());
        back.find(&[&screen, &game]);
        assert!(back.started().is_empty() && back.waits());
        back.session().connected = true;
        back.enter(4);
        assert!(back.looks(NOW));
        back.find(&[&screen, &game]);
        assert_eq!(back.started().len(), 2);
        assert!(!back.waits() && back.told().is_none());

        // Gone for too long, you are told: nothing else says that nobody sees you any more.
        let mut back = dropped_while_sharing(true);
        back.session().reshare.as_mut().unwrap().until = SystemTime::now();
        assert!(!back.looks(NOW) && !back.waits());
        assert!(back.told().unwrap().contains("connection dropped"));

        // A drop while a window is still waited for keeps waiting for it.
        let mut back = dropped_while_sharing(true);
        back.session().connected = true;
        back.enter(4);
        let screen = back.screen.clone();
        back.find(&[&screen]);
        assert_eq!(back.started().len(), 1);
        assert!(
            back.told()
                .unwrap()
                .contains("before the connection dropped")
        );
        let _ = back.app.update(Message::Backend(
            back.id,
            client::Event::Status(client::CONNECTION_LOST.into()),
        ));
        assert!(back.waits());

        // Not wanted, it only says so.
        let mut back = dropped_while_sharing(false);
        assert!(!back.waits());
        assert!(back.told().unwrap().contains("Share again"));
    }

    #[test]
    fn what_you_do_yourself_ends_sharing_again_after_an_update() {
        // Each while a window is waited for, and while the sources are being listed.
        type End = fn(&mut Back);
        let ends: [(&str, End); 5] = [
            ("another channel", |back| back.enter(1)),
            ("the setting", |back| {
                let _ = back.app.update(Message::ShareAfterUpdate(false));
            }),
            ("the setting, synced from another computer", |back| {
                let mut saved = back.app.edited_settings();
                saved.share_after_update = false;
                back.app.apply_settings(saved);
            }),
            ("a share stopped", |back| {
                back.app.activate(Some(back.id));
                let _ = back.app.update(Message::StopSharing(Some(1)));
            }),
            ("a share of your own", |back| {
                back.app.activate(Some(back.id));
                let screen = back.screen.clone();
                let public = streaming::publishing::Access::Public;
                let _ = back.app.start_share(screen, public, false);
                let own = std::iter::from_fn(|| back.commands.try_recv().ok())
                    .any(|command| matches!(command, client::Command::StartSharing(_)));
                assert!(own);
            }),
        ];
        for (what, end) in ends {
            for listing in [false, true] {
                let mut back = Back::with(&[(7, None)]);
                let game = back.game.clone();
                back.find(&[]);
                back.app.window_state = |_| streaming::WindowState::Shown;
                if listing {
                    assert!(back.looks(RESHARE_LOOK));
                }
                assert!(back.waits() && back.told().is_some());
                end(&mut back);
                assert!(!back.waits() && back.told().is_none(), "{what}");
                assert!(!back.looks(RESHARE_LOOK), "{what}");
                if listing {
                    back.find(&[&game]);
                }
                assert!(back.started().is_empty() && !back.waits(), "{what}");
            }
        }
        // A connection that drops for a moment doesn't.
        let mut back = Back::with(&[(0, None)]);
        let screen = back.screen.clone();
        assert!(back.looks(NOW));
        back.session().connected = false;
        back.find(&[&screen]);
        assert!(back.started().is_empty() && back.waits());
        // Back again, the server says little by little where you are.
        back.session().connected = true;
        let nowhere = client::Event::State(client::Snapshot::default());
        let _ = back.app.update(Message::Backend(back.id, nowhere.clone()));
        assert!(back.waits() && !back.looks(NOW));
        back.enter(4);
        assert!(back.looks(NOW));
        back.find(&[&screen]);
        assert_eq!(back.started().len(), 1);
        // Unless it puts you in another channel.
        let mut back = Back::with(&[(0, None)]);
        let _ = back.app.update(Message::Backend(back.id, nowhere));
        back.enter(1);
        assert!(!back.waits());
    }

    #[test]
    fn a_share_without_its_output_after_an_update_goes_on_silent_and_says_so() {
        let mut back = Back::with(&[(0, Some("headset"))]);
        // Another one by the same name isn't it.
        back.outputs = vec![
            output("speakers"),
            audio::DeviceChoice {
                name: "headset".into(),
                ..output("other")
            },
        ];
        let screen = back.screen.clone();
        back.find(&[&screen]);
        assert_eq!(back.started()[0].audio, None, "never another one's");
        let told = back.notice(Source::StreamAudio).unwrap();
        assert!(told.contains("without sound"));
    }

    #[test]
    fn the_channel_to_go_to_is_waited_for_while_the_list_arrives_in_parts() {
        let mut app = App::with_devices(audio::Devices::default(), None);
        let (id, mut commands) = connection(&mut app);
        app.server_mut().join_on_connect(2);
        let _ = app.update(Message::Backend(
            id,
            client::Event::Connected(String::new()),
        ));
        let room = |id| client::Channel {
            id,
            join_access: client::JoinAccess::Unknown,
            ..client::Channel::default()
        };
        // As the server sends it: you're placed in the lobby while it's the only channel known.
        for channels in [vec![room(1)], vec![room(1), room(2), room(3)]] {
            let _ = app.update(Message::Backend(
                id,
                client::Event::State(client::Snapshot {
                    channels,
                    current: Some(room(1)),
                    ..client::Snapshot::default()
                }),
            ));
        }
        match commands.try_recv() {
            Ok(client::Command::Join(2, password)) => assert!(password.is_empty()),
            other => panic!("expected a join once the channel was listed, got {other:?}"),
        }
        assert!(app.server().resume.is_none());

        // A channel that never shows up is given up on, and nothing is asked for.
        app.server_mut().join_on_connect(9);
        let lobby = client::Snapshot {
            channels: vec![room(1), room(2)],
            current: Some(room(1)),
            ..client::Snapshot::default()
        };
        let _ = app.update(Message::Backend(id, client::Event::State(lobby.clone())));
        assert!(app.server().resume.is_some(), "still waiting");
        app.server_mut().resume_until = Some(Instant::now() - std::time::Duration::from_secs(1));
        let _ = app.update(Message::Backend(id, client::Event::State(lobby)));
        assert!(app.server().resume.is_none());
        assert!(commands.try_recv().is_err());
    }

    #[test]
    fn a_saved_server_joins_its_default_channel_on_connect() {
        let (mut app, root) = saved_fixture("default-channel");
        let path = app.settings_path.clone().unwrap();
        let (id, mut commands) = connection(&mut app);
        let room = |id, name: &str| client::Channel {
            id,
            name: name.into(),
            join_access: client::JoinAccess::Allowed,
            ..client::Channel::default()
        };
        let state = client::Snapshot {
            channels: vec![
                room(1, "Lobby"),
                room(4, "Raid night"),
                room(5, "[cspacer]Games"),
            ],
            current: Some(room(1, "Lobby")),
            ..client::Snapshot::default()
        };
        let _ = app.update(Message::Backend(
            id,
            client::Event::Connected(String::new()),
        ));
        let _ = app.update(Message::Backend(id, client::Event::State(state.clone())));
        assert!(app.server_saved() && app.default_channel().is_none());
        assert!(commands.try_recv().is_err(), "nothing to join without one");

        // A spacer is never one; a channel is saved with its name, and survives an edit.
        let _ = app.update(Message::DefaultChannel(Some(5)));
        assert!(app.default_channel().is_none());
        let _ = app.update(Message::DefaultChannel(Some(4)));
        assert_eq!(app.default_channel(), Some(4));
        let chosen = Some(settings::DefaultChannel {
            id: 4,
            name: "Raid night".into(),
        });
        assert_eq!(
            settings::load(&path).unwrap().unwrap().servers[0].default_channel,
            chosen
        );

        // The next connection starts muted in the lobby and asks for the channel once.
        app.sessions.clear();
        app.active = None;
        let (id, mut commands) = connection(&mut app);
        app.server_mut().join_on_connect(4);
        let _ = app.update(Message::Backend(
            id,
            client::Event::Connected(String::new()),
        ));
        assert!(app.server().muted && !app.server().deafened);
        let _ = app.update(Message::Backend(id, client::Event::State(state.clone())));
        match commands.try_recv() {
            Ok(client::Command::Join(4, password)) => assert!(password.is_empty()),
            other => panic!("expected a join, got {other:?}"),
        }
        let _ = app.update(Message::Backend(id, client::Event::State(state)));
        assert!(commands.try_recv().is_err(), "only once");

        // Editing the name keeps it; another address is another server, without one.
        app.sessions.clear();
        app.active = None;
        let _ = app.update(Message::EditServer(0));
        let _ = app.update(Message::ServerName("Home".into()));
        let _ = app.update(Message::SubmitServer);
        assert_eq!(app.servers[0].default_channel, chosen);
        let _ = app.update(Message::EditServer(0));
        let _ = app.update(Message::ServerAddress("elsewhere.example".into()));
        let _ = app.update(Message::SubmitServer);
        assert_eq!(app.servers[0].address, "elsewhere.example");
        assert_eq!(app.servers[0].default_channel, None);
        // The session's chat history may still be open, so the folder is removed if it can be.
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn teamspeak_6_settings_fill_in_setup_and_stay_changeable() {
        let mic = |id: &str, name: &str| audio::DeviceChoice {
            id: id.into(),
            name: name.into(),
        };
        let devices = audio::Devices {
            inputs: vec![mic("a", "Laptop Mic"), mic("b", "Desk Mic")],
            outputs: vec![mic("c", "Speakers")],
            input: Some(mic("a", "Laptop Mic")),
            output: Some(mic("c", "Speakers")),
        };
        let mut app = App::with_devices(devices, None);
        app.begin_setup();
        app.input = Some(mic("a", "Laptop Mic"));
        let imported = ts6_import::Imported {
            nickname: Some("Alex".into()),
            servers: vec!["one.example".into(), "two.example".into()],
            names: [("two.example".to_owned(), "Two".to_owned())].into(),
            input: Some("Desk Mic".into()),
            output: Some("Unplugged Headset".into()),
            push_to_talk: true,
            ptt_release_ms: 200,
        };
        app.apply_ts6(&imported);
        app.ts6 = Some(imported);
        assert_eq!(app.address, "one.example");
        assert_eq!(app.input.as_ref().unwrap().name, "Desk Mic");
        assert_eq!(
            app.output.as_ref().unwrap().name,
            "Speakers",
            "not on this computer"
        );
        assert_eq!(
            app.transmission.mode,
            transmission::Mode::PushToTalk,
            "over what someone new starts with"
        );
        assert_eq!(app.transmission.ptt_release_ms, 200);

        // Your own choice comes first, and the rest of TeamSpeak's servers are kept.
        let _ = app.update(Message::Address("mine.example".into()));
        let saved = |app: &App| {
            app.edited_settings()
                .servers
                .iter()
                .map(|server| server.address.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(saved(&app), ["mine.example", "one.example", "two.example"]);
        assert_eq!(
            app.setup_servers()[2].name,
            "Two",
            "the bookmark's name comes along"
        );
        let _ = app.update(Message::DropTs6Server("one.example".into()));
        assert_eq!(saved(&app), ["mine.example", "two.example"]);
    }

    #[test]
    fn an_unreadable_teamspeak_6_file_leaves_setup_usable() {
        let mut app = App::with_devices(audio::Devices::default(), None);
        app.begin_setup();
        app.ts6_path = Some(std::env::temp_dir().join("flexspeak-no-such-folder/settings.db"));
        let _ = app.update(Message::ImportTs6);
        assert!(app.ts6.is_none());
        assert!(app.onboarding_error.is_some());
        assert_eq!(app.onboarding, Some(onboarding::Step::Username));
    }

    #[test]
    fn each_person_has_their_own_volume_and_mute_for_you_alone() {
        let (mut app, _commands) = session_fixture();
        let other = app
            .server()
            .state
            .current_members()
            .iter()
            .find(|member| !member.is_self)
            .unwrap()
            .clone();
        let person = |app: &App| {
            app.listening
                .people
                .lock()
                .unwrap()
                .get(&other.uid)
                .copied()
        };
        let gain = |app: &App| person(app).map(|person| person.gain());
        assert_eq!(gain(&app), None, "full volume by default");

        let _ = app.update(Message::OpenUserVolume(other.id));
        let _ = app.update(Message::UserVolume(40));
        assert_eq!(gain(&app), Some(0.4));
        let _ = app.update(Message::CloseUserVolume);
        assert!(app.ui.user_volume.is_none());

        let _ = app.update(Message::ToggleUserMute(other.id));
        assert_eq!(gain(&app), Some(0.0));
        assert_eq!(
            app.user_audio(&other.uid).volume_percent,
            40,
            "kept while muted"
        );
        let _ = app.update(Message::ToggleUserMute(other.id));
        assert_eq!(gain(&app), Some(0.4));

        let _ = app.update(Message::OpenUserVolume(other.id));
        let _ = app.update(Message::UserVolume(100));
        assert_eq!(gain(&app), None, "back to normal is forgotten");
        assert!(app.edited_settings().user_audio.is_empty());

        // Leaving one person out of evening out, which itself starts off.
        assert!(!app.listening.even_out.load(Ordering::Relaxed));
        let _ = app.update(Message::EvenOutVoices(true));
        assert!(app.listening.even_out.load(Ordering::Relaxed));
        assert!(app.edited_settings().even_out_voices);
        assert!(
            !app.edited_settings().even_out_streams,
            "streams are their own switch"
        );
        let _ = app.update(Message::OpenUserVolume(other.id));
        let _ = app.update(Message::UserEvenOut(false));
        assert_eq!(person(&app).map(|person| person.even_out), Some(false));
        assert_eq!(gain(&app), Some(1.0));
        let _ = app.update(Message::UserEvenOut(true));
        assert_eq!(person(&app), None);
    }

    #[test]
    fn a_person_picked_for_it_has_their_streams_joined_as_they_go_live() {
        let (mut app, mut commands) = session_fixture();
        if !streaming::AVAILABLE {
            return;
        }
        let id = app.active.unwrap();
        let other = app
            .server()
            .state
            .current_members()
            .iter()
            .find(|member| !member.is_self)
            .unwrap()
            .clone();
        let stream = |publisher: u16| streaming::StreamInfo {
            id: format!("stream-{publisher}"),
            publisher,
            name: "Screen".into(),
            viewers: 0,
            has_audio: true,
            server_relayed: false,
        };
        let mut joined = |app: &mut App, streams: Vec<streaming::StreamInfo>| {
            let event = streaming::Event::Catalog(streams);
            let _ = app.update(Message::Backend(id, client::Event::Streaming(event)));
            let mut joined = Vec::new();
            while let Ok(command) = commands.try_recv() {
                if let client::Command::WatchStream(stream) = command {
                    joined.push(stream);
                }
            }
            joined
        };
        let theirs = format!("stream-{}", other.id);
        assert!(
            joined(&mut app, vec![stream(other.id)]).is_empty(),
            "nobody is picked at first"
        );

        // Picked while live: joined straight away, and kept for the next launch.
        let _ = app.update(Message::ToggleAutoWatch(other.id));
        assert_eq!(
            joined(&mut app, vec![stream(other.id)]),
            std::slice::from_ref(&theirs)
        );
        assert!(app.edited_settings().auto_watch.contains(&other.uid));
        assert!(
            joined(&mut app, vec![stream(other.id)]).is_empty(),
            "a stream you left isn't joined again while it runs"
        );

        assert!(joined(&mut app, vec![]).is_empty());
        assert_eq!(joined(&mut app, vec![stream(other.id)]), [theirs]);

        let _ = app.update(Message::ToggleAutoWatch(other.id));
        assert!(app.edited_settings().auto_watch.is_empty());
        assert!(joined(&mut app, vec![]).is_empty());
        assert!(joined(&mut app, vec![stream(other.id)]).is_empty());
    }

    #[test]
    fn a_failed_watch_of_someone_picked_is_tried_again_a_few_times() {
        let (mut app, mut commands) = session_fixture();
        if !streaming::AVAILABLE {
            return;
        }
        let id = app.active.unwrap();
        let other = app
            .server()
            .state
            .current_members()
            .iter()
            .find(|member| !member.is_self)
            .unwrap()
            .clone();
        let stream = streaming::StreamInfo {
            id: format!("stream-{}", other.id),
            publisher: other.id,
            name: "Screen".into(),
            viewers: 0,
            has_audio: true,
            server_relayed: false,
        };
        let catalog = streaming::Event::Catalog(vec![stream.clone()]);
        let _ = app.update(Message::Backend(id, client::Event::Streaming(catalog)));
        let fail = |app: &mut App, generation: u64| {
            let event = streaming::Event::State {
                generation,
                slot: 0,
                stream: stream.clone(),
                phase: streaming::Phase::Failed,
                detail: "The video connection was interrupted. Watch again to reconnect.".into(),
            };
            let _ = app.update(Message::Backend(id, client::Event::Streaming(event)));
        };
        let mut tried = |app: &mut App, after: u64| {
            let later = Instant::now() + std::time::Duration::from_secs(after);
            for (id, stream) in app.due_watch_retries(later) {
                app.send_to(id, client::Command::WatchStream(stream));
            }
            let mut tries = 0;
            while let Ok(command) = commands.try_recv() {
                tries += usize::from(matches!(command, client::Command::WatchStream(_)));
            }
            tries
        };

        let reported = |app: &App| {
            app.alerts
                .history()
                .filter(|logged| logged.source == Source::StreamWatch)
                .map(|logged| logged.reports)
                .sum::<u32>()
        };
        // Nobody picked: a failed watch waits for you, and says so.
        fail(&mut app, 1);
        assert_eq!(tried(&mut app, 60), 0);
        assert_eq!(reported(&app), 1);

        // Picked: tried again three times, later each time, without a word until the last.
        let _ = app.update(Message::ToggleAutoWatch(other.id));
        assert_eq!(tried(&mut app, 0), 1, "joined at once as it is live");
        for (generation, delay) in [(2, 3), (3, 10), (4, 30)] {
            fail(&mut app, generation);
            assert_eq!(reported(&app), 1, "a try is coming");
            assert_eq!(tried(&mut app, delay - 1), 0, "not before {delay} s");
            assert_eq!(tried(&mut app, delay), 1);
        }
        fail(&mut app, 5);
        assert_eq!(tried(&mut app, 600), 0, "then it waits for you");
        assert_eq!(reported(&app), 2);

        // A publisher who declines, or doesn't answer, is not asked again, even with tries
        // to spare.
        app.server_mut().watch_retries.clear();
        for (generation, detail) in [
            (6, "The publisher declined the viewing request"),
            (7, "Mara didn't answer your request."),
        ] {
            let event = streaming::Event::State {
                generation,
                slot: 0,
                stream: stream.clone(),
                phase: streaming::Phase::Failed,
                detail: detail.into(),
            };
            let _ = app.update(Message::Backend(id, client::Event::Streaming(event)));
            assert_eq!(tried(&mut app, 600), 0, "{detail}");
        }
        assert!(streaming::publisher_said_no(
            "The streamer didn't answer your request."
        ));
        assert!(!streaming::publisher_said_no(
            "The video connection was interrupted. Watch again to reconnect."
        ));

        // Your own Watch or Stop takes over from a try that is still to come.
        for (generation, own) in [
            (8, Message::WatchStream(stream.id.clone())),
            (9, Message::StopWatching(Some(stream.id.clone()))),
        ] {
            let watch = usize::from(matches!(own, Message::WatchStream(_)));
            app.server_mut().watch_retries.clear();
            fail(&mut app, generation);
            assert!(app.server().watch_retries.contains_key(&stream.id));
            let _ = app.update(own);
            assert!(!app.server().watch_retries.contains_key(&stream.id));
            assert!(
                tried(&mut app, 600) <= watch,
                "only your own Watch went out"
            );
        }

        // A try that finds the stream gone leaves it.
        let soon = Instant::now();
        app.server_mut().watch_retries.insert(
            "gone".into(),
            WatchRetry {
                tries: 1,
                failed: soon,
                due: Some(soon),
            },
        );
        assert_eq!(tried(&mut app, 1), 0);

        // A failure long after the last starts the tries over.
        let mut retries = HashMap::new();
        let now = Instant::now();
        assert_eq!(
            retry_watch(&mut retries, "s", false, now + WATCH_RETRY_RESET),
            Some(WATCH_RETRIES[0])
        );
        assert_eq!(
            retry_watch(&mut retries, "s", false, now + WATCH_RETRY_RESET * 2),
            Some(WATCH_RETRIES[0])
        );
    }

    /// The stream someone shares in the session fixture, listed in the channel.
    fn live_stream(app: &mut App) -> streaming::StreamInfo {
        let members = app.server().state.current_members();
        let publisher = members.iter().find(|member| !member.is_self).unwrap().id;
        let stream = streaming::StreamInfo {
            id: "s".into(),
            publisher,
            name: "Screen".into(),
            viewers: 0,
            has_audio: true,
            server_relayed: false,
        };
        streaming_event(app, streaming::Event::Catalog(vec![stream.clone()]));
        stream
    }

    fn streaming_event(app: &mut App, event: streaming::Event) {
        let id = app.active.unwrap();
        let _ = app.update(Message::Backend(id, client::Event::Streaming(event)));
    }

    /// Takes a watch through `phases`; a failed one was interrupted.
    fn watch_goes(
        app: &mut App,
        stream: &streaming::StreamInfo,
        generation: u64,
        phases: &[streaming::Phase],
    ) {
        for phase in phases {
            let event = streaming::Event::State {
                generation,
                slot: 0,
                stream: stream.clone(),
                phase: *phase,
                detail: if *phase == streaming::Phase::Failed {
                    "The video connection was interrupted. Watch again to reconnect.".into()
                } else {
                    String::new()
                },
            };
            streaming_event(app, event);
        }
    }

    /// The streams tried again by `seconds` from now.
    fn tried_after(app: &mut App, seconds: u64) -> Vec<String> {
        let later = Instant::now() + std::time::Duration::from_secs(seconds);
        let due = app.due_watch_retries(later).into_iter();
        due.map(|(_, stream)| stream).collect()
    }

    #[test]
    fn a_stream_that_breaks_off_comes_back_by_itself_unless_you_stop_it() {
        use streaming::Phase::{Failed, Negotiating, Receiving, Requesting};
        let (mut app, _commands) = session_fixture();
        if !streaming::AVAILABLE {
            return;
        }
        let stream = live_stream(&mut app);
        let label = |app: &App| app.server().streaming.watching("s").map(|w| w.label());
        let reported = |app: &App| {
            app.alerts
                .history()
                .any(|logged| logged.source == Source::StreamWatch)
        };
        assert!(app.auto_watch.is_empty(), "nobody is picked for it");
        let whole = [Requesting, Negotiating, Receiving, Failed];
        watch_goes(&mut app, &stream, 1, &whole);
        assert_eq!(label(&app), Some("Reconnecting"), "it keeps its place");
        assert!(!reported(&app), "a try is coming");
        assert!(tried_after(&mut app, 2).is_empty());
        assert_eq!(tried_after(&mut app, 3), ["s"]);
        watch_goes(&mut app, &stream, 2, &[Requesting, Negotiating]);
        assert_eq!(label(&app), Some("Reconnecting"));
        // Back again, it is a stream like any other.
        watch_goes(&mut app, &stream, 2, &[Receiving]);
        assert_eq!(label(&app), Some(Receiving.label()));

        // Down for good, the tries run out: it leaves the stage and says why.
        watch_goes(&mut app, &stream, 2, &[Failed]);
        assert_eq!(tried_after(&mut app, 10), ["s"], "the second is later");
        watch_goes(&mut app, &stream, 3, &[Requesting, Failed]);
        assert_eq!(tried_after(&mut app, 30), ["s"]);
        assert!(!reported(&app));
        watch_goes(&mut app, &stream, 4, &[Requesting, Negotiating, Failed]);
        assert_eq!(label(&app), None);
        assert!(reported(&app));
        assert!(tried_after(&mut app, 600).is_empty());

        // Your Stop ends it while it waits, and while it is tried.
        app.server_mut().watch_retries.clear();
        watch_goes(&mut app, &stream, 5, &whole);
        let _ = app.update(Message::StopWatching(Some("s".into())));
        assert_eq!(label(&app), None);
        assert!(tried_after(&mut app, 600).is_empty());
        watch_goes(&mut app, &stream, 6, &whole);
        assert_eq!(tried_after(&mut app, 3), ["s"]);
        watch_goes(&mut app, &stream, 7, &[Requesting]);
        let _ = app.update(Message::StopWatching(Some("s".into())));
        assert_eq!(label(&app), None);
        assert!(tried_after(&mut app, 600).is_empty());

        // One that never showed a picture waits for you, as before.
        watch_goes(&mut app, &stream, 8, &[Requesting, Negotiating, Failed]);
        assert_eq!(label(&app), None);
        assert!(tried_after(&mut app, 600).is_empty());
    }

    #[test]
    fn a_stream_on_its_way_back_leaves_when_there_is_nothing_to_come_back_to() {
        use streaming::Phase::{Failed, Negotiating, Receiving, Requesting};
        let (mut app, _commands) = session_fixture();
        if !streaming::AVAILABLE {
            return;
        }
        let stream = live_stream(&mut app);
        let whole = [Requesting, Negotiating, Receiving, Failed];
        watch_goes(&mut app, &stream, 1, &whole);
        streaming_event(&mut app, streaming::Event::Catalog(Vec::new()));
        assert!(
            app.server().streaming.watching.is_empty(),
            "its share ended"
        );
        assert!(tried_after(&mut app, 600).is_empty());

        // The client could not start the try, so nothing takes the place over.
        live_stream(&mut app);
        app.server_mut().watch_retries.clear();
        watch_goes(&mut app, &stream, 2, &whole);
        assert_eq!(tried_after(&mut app, 3), ["s"]);
        assert_eq!(app.server().streaming.watching.len(), 1);
        assert!(tried_after(&mut app, 4).is_empty());
        assert!(app.server().streaming.watching.is_empty());
    }

    #[test]
    fn a_streamer_who_lets_people_in_by_hand_is_asked_once_more_at_most() {
        use streaming::Phase::{Failed, Negotiating, Receiving, Requesting};
        let (mut app, _commands) = session_fixture();
        if !streaming::AVAILABLE {
            return;
        }
        let stream = live_stream(&mut app);
        watch_goes(&mut app, &stream, 1, &[Requesting, Negotiating, Receiving]);
        app.server_mut().streaming.watching[0].comeback.by_hand = true;
        watch_goes(&mut app, &stream, 1, &[Failed]);
        assert_eq!(tried_after(&mut app, 3), ["s"]);
        watch_goes(&mut app, &stream, 2, &[Requesting]);
        // Whether they answer or not, that was it.
        app.server_mut().streaming.watching[0].comeback.by_hand = true;
        watch_goes(&mut app, &stream, 2, &[Failed]);
        assert!(app.server().streaming.watching.is_empty());
        assert!(tried_after(&mut app, 600).is_empty());
    }

    #[test]
    fn share_settings_are_remembered_when_the_dialog_closes() {
        use streaming::publishing::{Access, Preset};
        let (mut app, _commands) = session_fixture();
        let _ = app.update(Message::ShareQuality(Preset::Performance.quality()));
        let _ = app.update(Message::ShareAccess(Access::Public));
        assert_ne!(
            app.share_defaults.quality,
            Preset::Performance.quality(),
            "not while dragging"
        );
        let _ = app.update(Message::CloseShare);
        assert_eq!(app.share_defaults.quality, Preset::Performance.quality());
        assert_eq!(app.share_defaults.access, Access::Public);
        assert!(app.share_defaults.audio);
    }

    #[test]
    fn screens_cameras_and_games_each_keep_their_own_quality() {
        use streaming::publishing::{
            CAMERA_QUALITY, Preset, Quality, ShareSource, SourceKind, Status,
        };
        let (mut app, mut commands) = moderation_app();
        app.share_defaults.audio = false;
        let source = |kind, name: &str| ShareSource {
            kind,
            name: name.into(),
        };
        let screen = source(SourceKind::Screen(Some(0)), "Main screen");
        let window = source(SourceKind::Window(1), "Notes");
        let game = source(SourceKind::Window(2), "Game");
        let camera = source(SourceKind::Camera("desk".into()), "Camera · Desk");
        app.ui.quick_sources = vec![screen.clone(), game.clone()];
        let started = |commands: &mut tokio::sync::mpsc::Receiver<client::Command>| loop {
            if let client::Command::StartSharing(options) = commands.try_recv().unwrap() {
                break options.quality;
            }
        };
        let mut quick = |app: &mut App, source: &ShareSource| {
            let _ = app.update(Message::QuickShare(source.clone()));
            started(&mut commands)
        };
        let standard = Preset::Quality.quality();
        assert_eq!(quick(&mut app, &screen), standard);
        assert_eq!(quick(&mut app, &window), standard);
        assert_eq!(quick(&mut app, &game), Preset::Smooth.quality());
        assert_eq!(quick(&mut app, &camera), CAMERA_QUALITY);
        assert!(app.edited_settings().share.camera.is_none());

        // The dialog shows what is kept for the source picked in it, and keeps a change for
        // that kind alone.
        let shown = |app: &App| app.server().streaming.sharing.quality;
        app.server_mut().streaming.sharing.sources =
            vec![screen.clone(), window.clone(), game.clone(), camera.clone()];
        app.server_mut().streaming.sharing.selected = Some(screen.clone());
        let _ = app.update(Message::OpenShare(None));
        assert_eq!(shown(&app), standard);
        let _ = app.update(Message::ShareSource(camera.clone()));
        assert_eq!(shown(&app), CAMERA_QUALITY);
        assert!(!app.server().streaming.sharing.audio);
        let _ = app.update(Message::ShareVideoBitrate(2000));
        let own = Quality {
            video_kbps: 2000,
            ..CAMERA_QUALITY
        };
        let _ = app.update(Message::ShareSource(window.clone()));
        assert_eq!(shown(&app), standard);
        let _ = app.update(Message::ShareQuality(Preset::Performance.quality()));
        let _ = app.update(Message::ShareSource(screen.clone()));
        assert_eq!(
            shown(&app),
            Preset::Performance.quality(),
            "screens and windows are one"
        );
        let _ = app.update(Message::ShareSource(game.clone()));
        assert_eq!(
            shown(&app),
            Preset::Performance.quality(),
            "yours, until you choose one for games"
        );
        let _ = app.update(Message::ShareQuality(Preset::Smooth.quality()));
        let _ = app.update(Message::CloseShare);
        let saved = app.edited_settings().share;
        assert_eq!(saved.quality, Preset::Performance.quality());
        assert_eq!(saved.camera, Some(own));
        assert_eq!(saved.game, Some(Preset::Smooth.quality()));
        assert_eq!(quick(&mut app, &screen), Preset::Performance.quality());
        assert_eq!(quick(&mut app, &game), Preset::Smooth.quality());
        assert_eq!(quick(&mut app, &camera), own);

        // Changed while the camera runs, it is kept for cameras, too.
        app.server_mut()
            .streaming
            .update(streaming::Event::Publishing(Status {
                key: 7,
                active: true,
                kind: Some(camera.kind.clone()),
                quality: own,
                ..Default::default()
            }));
        let _ = app.update(Message::OpenShare(Some(7)));
        assert_eq!(shown(&app), own);
        let _ = app.update(Message::ShareVideoBitrate(4000));
        let _ = app.update(Message::CloseShare);
        assert_eq!(app.share_defaults.camera.unwrap().video_kbps, 4000);
        assert_eq!(app.share_defaults.quality, Preset::Performance.quality());
        // And the next dialog starts on what it has chosen.
        app.server_mut().streaming.sharing.selected = Some(screen.clone());
        let _ = app.update(Message::OpenShare(None));
        assert_eq!(shown(&app), Preset::Performance.quality());
    }

    #[test]
    fn a_closed_dialog_leaves_what_another_server_chose_since() {
        use streaming::publishing::{CAMERA_QUALITY, ShareSource, SourceKind};
        let (mut app, _first, second) = two_servers();
        let source = |kind, name: &str| ShareSource {
            kind,
            name: name.into(),
        };
        let screen = source(SourceKind::Screen(Some(0)), "Main screen");
        let camera = source(SourceKind::Camera("desk".into()), "Camera · Desk");
        let choose = |app: &mut App, source: &ShareSource| {
            let _ = app.update(Message::ShareSource(source.clone()));
        };
        app.share_defaults.audio = false;
        // Each server's dialog was last left on another kind.
        let _ = app.update(Message::SwitchServer(second.0));
        for sharing in app.sessions.iter_mut().map(|s| &mut s.streaming.sharing) {
            sharing.sources = vec![screen.clone(), camera.clone()];
        }
        let _ = app.update(Message::OpenShare(None));
        choose(&mut app, &camera);
        let _ = app.update(Message::CloseShare);
        assert_eq!(app.share_defaults.camera, None);
        let first = app.sessions[0].id;
        let _ = app.update(Message::SwitchServer(first));
        let _ = app.update(Message::OpenShare(None));
        choose(&mut app, &camera);
        let _ = app.update(Message::ShareVideoBitrate(2000));
        choose(&mut app, &screen);
        let _ = app.update(Message::CloseShare);
        let chosen = app.share_defaults.camera.unwrap();
        assert_eq!(chosen.video_kbps, 2000);
        assert_ne!(chosen, CAMERA_QUALITY);
        // Back on the other one, the + looks again for what there is, and the camera is gone.
        let _ = app.update(Message::SwitchServer(second.0));
        let _ = app.update(Message::ShareSources(Ok(vec![screen])));
        assert_eq!(app.share_defaults.camera, Some(chosen));
    }

    #[test]
    fn muting_and_deafening_play_their_sounds_unless_turned_off() {
        use sounds::Sound::{Deafened, MicOff, MicOn, Undeafened};
        let (mut app, _commands) = session_fixture();
        let _ = app.update(Message::Mute);
        let _ = app.update(Message::Mute);
        let _ = app.update(Message::Deafen);
        let _ = app.update(Message::Deafen);
        let mut played = std::mem::take(&mut app.played_sounds);
        played.sort();
        let mut expected = vec![MicOff, MicOn, Deafened, Undeafened];
        expected.sort();
        assert_eq!(played, expected);

        let _ = app.update(Message::SoundOn(MicOff, false));
        app.server_mut().muted = false;
        let _ = app.update(Message::Mute);
        assert!(app.played_sounds.is_empty(), "this sound is off");
        let _ = app.update(Message::Mute);
        assert_eq!(
            app.played_sounds,
            [MicOn],
            "the others in its group still play"
        );
        let _ = app.update(Message::SoundGroup(sounds::Group::Controls, false));
        let _ = app.update(Message::Deafen);
        assert_eq!(app.played_sounds, [MicOn], "its whole group is off");
        let _ = app.update(Message::SoundGroup(sounds::Group::Controls, true));
        let _ = app.update(Message::Deafen);
        assert_eq!(app.played_sounds.len(), 2, "and back on");
        app.played_sounds.clear();
        let _ = app.update(Message::SoundCues(false));
        let _ = app.update(Message::Deafen);
        assert!(app.played_sounds.is_empty(), "all sounds are off");
    }

    #[test]
    fn joining_and_being_moved_sound_different_and_connecting_is_silent() {
        use sounds::Sound::{JoinedChannel, MovedChannel};
        let (mut app, _commands) = session_fixture();
        let id = app.active.unwrap();
        let channels = app.server().state.channels.clone();
        let home = app.server().state.current.clone().unwrap();
        let other = channels.iter().find(|c| c.id != home.id).unwrap().clone();
        let arrive = |app: &mut App, channel: Option<client::Channel>| {
            let mut state = app.server().state.clone();
            state.current = channel;
            let _ = app.update(Message::Backend(id, client::Event::State(state)));
        };

        arrive(&mut app, Some(other.clone()));
        assert_eq!(app.played_sounds, [MovedChannel], "nobody asked for this");
        app.played_sounds.clear();

        app.server_mut().expected_channel = Some(home.id);
        arrive(&mut app, Some(home.clone()));
        assert_eq!(app.played_sounds, [JoinedChannel]);
        app.played_sounds.clear();

        arrive(&mut app, Some(home.clone()));
        assert!(app.played_sounds.is_empty(), "no change");
        arrive(&mut app, None);
        arrive(&mut app, Some(other.clone()));
        assert!(app.played_sounds.is_empty(), "connecting isn't a move");

        app.server_mut().quiet_channel_change = true;
        arrive(&mut app, Some(home));
        assert!(app.played_sounds.is_empty(), "returning after an update");
    }

    #[test]
    fn being_kicked_from_your_channel_is_not_heard_as_a_move_as_well() {
        use sounds::Sound::{KickedFromChannel, MovedChannel};
        let (mut app, _commands) = session_fixture();
        let id = app.active.unwrap();
        let home = app.server().state.current.clone().unwrap();
        let channels = app.server().state.channels.clone();
        let other = channels.iter().find(|c| c.id != home.id).unwrap().clone();
        let arrive = |app: &mut App, channel: client::Channel| {
            let mut state = app.server().state.clone();
            state.current = Some(channel);
            let _ = app.update(Message::Backend(id, client::Event::State(state)));
        };
        let kicked = client::Activity {
            kind: client::ActivityKind::KickedFromChannel,
            name: "Jan".into(),
            uid: String::new(),
            channel: other.name.clone(),
            is_self: true,
            entered_yours: false,
            left_yours: true,
        };
        let _ = app.update(Message::Backend(id, client::Event::Activity(vec![kicked])));
        arrive(&mut app, other);
        assert_eq!(app.played_sounds, [KickedFromChannel]);
        arrive(&mut app, home);
        assert_eq!(
            app.played_sounds,
            [KickedFromChannel, MovedChannel],
            "the next move is heard again"
        );
    }

    #[test]
    fn someone_else_going_live_or_stopping_has_a_sound() {
        use sounds::Sound::{PersonStreamStarted, PersonStreamStopped};
        let (mut app, _commands) = session_fixture();
        let id = app.active.unwrap();
        app.server_mut().catalog_quiet = None;
        let stream = |publisher: u16| streaming::StreamInfo {
            id: format!("stream-{publisher}"),
            publisher,
            name: "Screen".into(),
            viewers: 0,
            has_audio: true,
            server_relayed: false,
        };
        let list = |app: &mut App, streams: Vec<streaming::StreamInfo>| {
            let event = streaming::Event::Catalog(streams);
            let _ = app.update(Message::Backend(id, client::Event::Streaming(event)));
            std::mem::take(&mut app.played_sounds)
        };
        assert!(
            list(&mut app, vec![stream(2)]).is_empty(),
            "already live when you arrived"
        );
        assert_eq!(
            list(&mut app, vec![stream(2), stream(3)]),
            [PersonStreamStarted]
        );
        assert!(list(&mut app, vec![stream(2), stream(3)]).is_empty());
        assert_eq!(list(&mut app, vec![stream(3)]), [PersonStreamStopped]);
        assert!(
            list(&mut app, vec![stream(3), stream(1)]).is_empty(),
            "your own stream has its own sounds"
        );
        let _ = app.update(Message::SoundOn(PersonStreamStarted, false));
        assert!(list(&mut app, vec![stream(1), stream(2), stream(3)]).is_empty());
        assert_eq!(
            list(&mut app, vec![stream(1), stream(2)]),
            [PersonStreamStopped]
        );
        // On a server you have just come to the list fills up over a moment, and nothing in it
        // is new.
        let _ = app.update(Message::SoundOn(PersonStreamStarted, true));
        app.server_mut().catalog_quiet = Some(Instant::now() + ALREADY_LIVE);
        let lines = app.server().log.len();
        assert!(list(&mut app, vec![stream(2), stream(3)]).is_empty());
        assert_eq!(app.server().log.len(), lines);
    }

    /// Someone in a channel of its own on that server.
    fn person(app: &mut App, server: hub::SessionId, id: u16, uid: &str) {
        let channels = &mut app.session_mut(server).unwrap().state.channels;
        channels.push(client::Channel {
            id: u64::from(id),
            members: vec![client::Member {
                id,
                uid: uid.into(),
                name: uid.to_uppercase(),
                ..Default::default()
            }],
            ..Default::default()
        });
    }

    fn whisper_key(app: &mut App, key: whisper::Key, pressed: bool) {
        let _ = app.update(Message::Shortcut(shortcuts::Action::Whisper(key, pressed)));
    }

    fn whisper_target(app: &App) -> Option<(u64, whisper::Target)> {
        let going = app.whisper_shared.going()?;
        Some((going.server, (*going.target).clone()))
    }

    #[test]
    fn a_whisper_key_holds_or_toggles_and_finds_its_server_wherever_you_look() {
        use whisper::{Key, List, Target};
        let (mut app, (first, _a), (second, _b)) = two_servers();
        app.session_mut(first).unwrap().address = "one.example".into();
        app.session_mut(second).unwrap().address = "two.example".into();
        let list = |name: &str, server: &str, toggle| List {
            server: server.into(),
            toggle,
            ..List::new(name.into(), name.into())
        };
        let held = list("held", "", false);
        let toggled = list("toggled", "two.example", true);
        let elsewhere = list("elsewhere", "three.example", false);
        app.whisper.lists = vec![held.clone(), toggled.clone(), elsewhere];

        // The press starts it and the release ends it.
        whisper_key(&mut app, Key::List(0), true);
        assert_eq!(whisper_target(&app), Some((first.0, Target::List(held))));
        whisper_key(&mut app, Key::List(0), true);
        whisper_key(&mut app, Key::List(0), false);
        assert_eq!(whisper_target(&app), None);
        assert!(app.whispering.is_none());

        // One press starts this one, for a server that isn't on screen, and the next ends it.
        // Looking at another server meanwhile changes nothing.
        let going = Some((second.0, Target::List(toggled)));
        whisper_key(&mut app, Key::List(1), true);
        whisper_key(&mut app, Key::List(1), false);
        assert_eq!(whisper_target(&app), going);
        let _ = app.update(Message::SwitchServer(second));
        let _ = app.update(Message::SwitchServer(first));
        assert_eq!(whisper_target(&app), going);
        whisper_key(&mut app, Key::List(1), true);
        assert_eq!(whisper_target(&app), None);

        // You aren't on that server: the key still keeps what you say from the channel.
        whisper_key(&mut app, Key::List(2), true);
        assert_eq!(whisper_target(&app), Some((0, Target::Nobody)));
        let status = app.whisper_status().unwrap();
        assert!(!status.reaches && status.detail.contains("three.example"));
        whisper_key(&mut app, Key::List(2), false);

        // The server goes while you whisper there: nobody hears the rest, least of all here.
        whisper_key(&mut app, Key::List(1), true);
        app.whisper_server_gone(second);
        assert_eq!(whisper_target(&app), Some((0, Target::Nobody)));
        assert!(app.whisper_status().unwrap().detail.contains("Second"));
        app.whisper_server_gone(first);
        assert!(whisper_target(&app).is_some(), "it wasn't there any more");
        let _ = app.update(Message::Whisper(whisper_app::Msg::Stop));
        assert_eq!(whisper_target(&app), None);
    }

    #[test]
    fn whispering_back_stays_with_whoever_it_was_when_you_pressed_the_key() {
        use whisper::{Key, Target};
        let (mut app, (first, _a), (second, _b)) = two_servers();
        person(&mut app, first, 3, "mara");
        person(&mut app, second, 3, "theo");
        let to = |server: hub::SessionId, uid: &str| {
            let uid = uid.to_owned();
            Some((server.0, Target::Person { id: 3, uid }))
        };
        let whispers = |app: &mut App, server, from: &[u16], last| {
            let from = from.iter().copied().collect();
            app.whispered(server, from, last);
        };
        whisper_key(&mut app, Key::Reply, true);
        assert_eq!(whisper_target(&app), Some((0, Target::Nobody)));
        whisper_key(&mut app, Key::Reply, false);

        whispers(&mut app, first, &[3], Some(3));
        whispers(&mut app, first, &[], Some(3));
        whisper_key(&mut app, Key::Reply, true);
        assert_eq!(
            whisper_target(&app),
            to(first, "mara"),
            "after they stopped"
        );
        // Someone else whispers while you answer.
        whispers(&mut app, second, &[3], Some(3));
        whisper_key(&mut app, Key::Reply, true);
        assert_eq!(whisper_target(&app), to(first, "mara"));
        whisper_key(&mut app, Key::Reply, false);
        whisper_key(&mut app, Key::Reply, true);
        assert_eq!(whisper_target(&app), to(second, "theo"));
        whisper_key(&mut app, Key::Reply, false);

        // Letting go of a key you didn't start it with doesn't end what you started by hand.
        let _ = app.update(Message::Whisper(whisper_app::Msg::To(3)));
        whisper_key(&mut app, Key::Reply, false);
        assert_eq!(whisper_target(&app), to(first, "mara"));
    }

    #[test]
    fn going_to_a_group_and_back_keeps_the_people_on_the_list() {
        use whisper::{Entry, GroupKind, Whom};
        let mut app = App::with_devices(audio::Devices::default(), None);
        let kind = |app: &mut App, kind| {
            let _ = app.update(Message::Whisper(whisper_app::Msg::GroupKind(kind)));
        };
        let _ = app.update(Message::Whisper(whisper_app::Msg::NewWith {
            uid: "mara".into(),
            name: "Mara".into(),
        }));
        let to = |app: &App| app.whisper_editor.as_ref().unwrap().list.to.clone();
        let people = to(&app);
        assert!(matches!(&people, Whom::Listed(all) if matches!(all[..], [Entry::Client { .. }])));
        for next in [
            Some(GroupKind::ChannelCommanders),
            Some(GroupKind::ServerGroup),
        ] {
            kind(&mut app, next);
            assert!(matches!(to(&app), Whom::Group(group) if Some(group.kind) == next));
        }
        // No group is chosen, as no server is connected to choose one from.
        let _ = app.update(Message::Whisper(whisper_app::Msg::Save));
        assert!(app.whisper_editor.as_ref().unwrap().error.is_some());
        kind(&mut app, None);
        assert_eq!(to(&app), people);
        kind(&mut app, None);
        assert_eq!(to(&app), people);
    }

    #[test]
    fn the_tray_says_whether_anyone_hears_you() {
        let mut app = App::with_devices(audio::Devices::default(), None);
        assert_eq!(
            app.tray_status().map(|status| status.state),
            tray::SUPPORTED.then_some(tray::State::Offline)
        );
        if !tray::SUPPORTED {
            return;
        }
        let _connection = connection(&mut app);
        let server = app.server_mut();
        server.connected = true;
        server.muted = false;
        server.state.channels = vec![client::Channel {
            id: 1,
            members: vec![client::Member {
                id: 7,
                is_self: true,
                ..Default::default()
            }],
            ..Default::default()
        }];
        assert_eq!(app.tray_status().unwrap().state, tray::State::Open);
        app.server_mut().talking = BTreeSet::from([7]);
        assert_eq!(app.tray_status().unwrap().state, tray::State::Talking);
        app.server_mut().talking = BTreeSet::from([8]);
        assert_eq!(
            app.tray_status().unwrap().state,
            tray::State::Open,
            "someone else talking"
        );
        app.server_mut().muted = true;
        assert_eq!(app.tray_status().unwrap().state, tray::State::Muted);
        app.server_mut().deafened = true;
        let status = app.tray_status().unwrap();
        assert_eq!(status.state, tray::State::Deafened);
        assert!(status.muted && status.deafened);
        assert_eq!(status.shown, None);
        // Another server hears you while the one on screen doesn't: that is what counts.
        let shown = app.active;
        let _other = connection(&mut app);
        app.server_mut().connected = true;
        app.server_mut().name = "Raid Night".into();
        let other = app.server().id;
        app.activate(shown);
        app.server_mut().name = "Zirkumflex".into();
        let status = app.tray_status().unwrap();
        assert_eq!(status.state, tray::State::Muted, "deafened on one alone");
        assert!(status.muted && status.deafened);
        assert_eq!(status.server, "Zirkumflex and Raid Night");
        assert_eq!(status.shown.as_deref(), Some("Zirkumflex"));
        // The ticks are the server on screen's, however the other has you.
        let (one, two) = (shown.unwrap(), other);
        let set = |app: &mut App, id, muted, deafened| {
            let session = app.session_mut(id).unwrap();
            (session.muted, session.deafened) = (muted, deafened);
        };
        set(&mut app, one, true, false);
        set(&mut app, two, false, true);
        assert!(app.tray_status().unwrap().muted);
        set(&mut app, two, false, false);
        assert!(app.tray_status().unwrap().muted);
        // On its way back it can be switched all the same.
        set(&mut app, one, false, false);
        set(&mut app, two, true, true);
        app.server_mut().connected = false;
        app.server_mut().reconnecting = true;
        let status = app.tray_status().unwrap();
        assert!(!status.muted && !status.deafened && status.switchable);
        // On its way for the first time it can't.
        app.server_mut().reconnecting = false;
        assert!(!app.tray_status().unwrap().switchable);
        app.server_mut().reconnecting = true;
        set(&mut app, one, true, false);
        set(&mut app, two, true, false);
        // The microphone test is no server, and nothing is deafened by it.
        app.loopback = true;
        assert!(!app.tray_status().unwrap().deafened);
        app.loopback = false;
        // Down for a moment, it is still the one Disconnect leaves.
        assert_eq!(
            app.tray_status().unwrap().shown.as_deref(),
            Some("Zirkumflex")
        );
        app.server_mut().connected = true;
        app.session_mut(other).unwrap().muted = false;
        let status = app.tray_status().unwrap();
        assert_eq!(status.state, tray::State::Open);
        assert_eq!(status.server, "Raid Night");
        assert!(status.muted, "on the one on screen");
        app.closing = true;
        assert!(
            app.tray_status().is_none(),
            "the icon goes as the window does"
        );
    }

    #[test]
    fn viewers_arriving_and_leaving_your_stream_have_sounds() {
        use sounds::Sound::{ViewerJoined, ViewerLeft};
        let (mut app, _commands) = session_fixture();
        let id = app.active.unwrap();
        let publish = |app: &mut App, live: bool, viewers: &[u16]| {
            let status = streaming::publishing::Status {
                key: 1,
                active: live,
                live,
                viewers: viewers
                    .iter()
                    .map(|v| (*v, format!("V{v}"), true))
                    .collect(),
                ..Default::default()
            };
            let event = streaming::Event::Publishing(status);
            let _ = app.update(Message::Backend(id, client::Event::Streaming(event)));
        };
        publish(&mut app, true, &[]);
        assert_eq!(app.played_sounds, [sounds::Sound::StreamStarted]);
        app.played_sounds.clear();
        publish(&mut app, true, &[7]);
        assert_eq!(app.played_sounds, [ViewerJoined]);
        app.played_sounds.clear();
        publish(&mut app, true, &[]);
        assert_eq!(app.played_sounds, [ViewerLeft]);
        app.played_sounds.clear();
        publish(&mut app, true, &[7]);
        app.played_sounds.clear();
        publish(&mut app, false, &[]);
        assert_eq!(
            app.played_sounds,
            [sounds::Sound::StreamStopped],
            "not a viewer leaving as well"
        );
    }

    #[test]
    fn a_request_to_watch_sounds_and_in_the_background_flashes_and_toasts() {
        let (mut app, _commands) = session_fixture();
        let id = app.active.unwrap();
        let publish = |app: &mut App, requests: &[u16]| {
            let status = streaming::publishing::Status {
                key: 1,
                active: true,
                live: true,
                requests: requests.iter().map(|r| (*r, format!("R{r}"))).collect(),
                ..Default::default()
            };
            let event = streaming::Event::Publishing(status);
            let _ = app.update(Message::Backend(id, client::Event::Streaming(event)));
        };
        publish(&mut app, &[]);
        app.played_sounds.clear();
        publish(&mut app, &[4]);
        assert_eq!(app.played_sounds, [sounds::Sound::WatchRequested]);
        assert!(app.shown_toasts.is_empty(), "The window is in front");
        app.played_sounds.clear();
        publish(&mut app, &[4]);
        assert!(app.played_sounds.is_empty(), "Only a new request sounds");
        let _ = app.update(Message::WindowFocus(false));
        publish(&mut app, &[4, 5]);
        assert_eq!(app.shown_toasts, ["R5 asked to watch your stream"]);
    }

    #[test]
    fn every_poke_notifies_in_front_or_in_the_background() {
        let (mut app, _commands) = session_fixture();
        let id = app.active.unwrap();
        let poke = |app: &mut App| {
            let _ = app.update(Message::Backend(
                id,
                client::Event::Poked {
                    from: "Mara".into(),
                    key: "uid-2".into(),
                    sender: 2,
                    message: "look".into(),
                },
            ));
        };
        poke(&mut app);
        assert_eq!(app.shown_toasts, ["Mara poked you"], "in front too");
        let _ = app.update(Message::WindowFocus(false));
        poke(&mut app);
        poke(&mut app);
        assert_eq!(app.shown_toasts.len(), 3, "no wait between pokes");
    }

    #[test]
    fn one_notification_a_conversation_says_who_wrote_while_the_window_is_away() {
        let (mut app, _commands) = session_fixture();
        let id = app.active.unwrap();
        let mara = chat::Scope::Private("uid-2".into());
        let theo = chat::Scope::Private("uid-3".into());
        let write = |app: &mut App, scope: &chat::Scope, from: &str| {
            let _ = app.update(Message::Backend(
                id,
                chat_event(scope.clone(), from, "the words stay here", false),
            ));
        };
        let unread = |app: &App| app.tray_status().map_or(0, |status| status.unread);
        // In front there is nothing to say, and behind other windows its taskbar button flashes.
        write(&mut app, &mara, "Mara");
        assert_eq!(unread(&app), 0);
        let _ = app.update(Message::WindowFocus(false));
        write(&mut app, &mara, "Mara");
        assert!(app.shown_toasts.is_empty());
        // In the tray it has none.
        app.window_hidden = true;
        write(&mut app, &mara, "Mara");
        write(&mut app, &mara, "Mara");
        write(&mut app, &theo, "Theo");
        write(&mut app, &chat::Scope::Channel, "Lukas");
        assert_eq!(
            app.shown_toasts,
            ["Mara sent you a message", "Theo sent you a message"],
            "each at once, whatever the last notification was, and nobody twice"
        );
        if tray::SUPPORTED {
            assert_eq!(
                unread(&app),
                4,
                "the channel's own lines aren't for you alone"
            );
        }
        // Someone names you in the channel.
        let mut entry = app.server().chat.entries().last().unwrap().clone();
        entry.mention = true;
        app.chat_arrived(id, entry);
        assert_eq!(app.shown_toasts.last().unwrap(), "Lukas mentioned you");
        // Back at the window it starts over, and the notifications go.
        assert_eq!(app.toast_links.len(), 3);
        let _ = app.update(Message::WindowFocus(true));
        assert_eq!(unread(&app), 0);
        assert!(app.toast_links.is_empty());
        app.hide_window();
        write(&mut app, &mara, "Mara");
        assert_eq!(app.shown_toasts.len(), 4);
        // Switched off, the tray's mark stays.
        let _ = app.update(Message::TellOfMessages(false));
        write(&mut app, &theo, "Theo");
        assert_eq!(app.shown_toasts.len(), 4);
        if tray::SUPPORTED {
            assert_eq!(unread(&app), 2);
        }
        // Nothing waits on a server you've left, and what it left in the notification centre
        // goes when you're back.
        let _ = app.update(Message::Backend(id, client::Event::Stopped(None)));
        assert_eq!(unread(&app), 0);
        assert_eq!(app.toast_links.len(), 1);
        let _ = app.update(Message::WindowFocus(true));
        assert!(app.toast_links.is_empty());
    }

    #[test]
    fn a_click_on_a_notification_opens_what_it_was_about() {
        let (mut app, _commands) = session_fixture();
        let first = app.active.unwrap();
        let mara = chat::Scope::Private("uid-2".into());
        app.hide_window();
        let _ = app.update(Message::Backend(
            first,
            chat_event(mara.clone(), "Mara", "psst", false),
        ));
        // Meanwhile another server is on screen, on a page without a chat, under Settings.
        let (second, _more) = connection(&mut app);
        app.server_mut().connected = true;
        let _ = app.update(Message::ShowTab(Tab::Statistics));
        app.open_settings(SettingsPage::Audio);
        for made_up in ["flexspeak-notice://open/0/1", "nonsense"] {
            let _ = app.update(Message::OpenNotice(made_up.into()));
            assert_eq!(app.active, Some(second));
            assert!(app.settings_page.is_some(), "only the window comes forward");
        }
        let link = app.toast_links[0].clone();
        let _ = app.update(Message::OpenNotice(link.clone()));
        assert_eq!(app.active, Some(first));
        assert!(app.tab == Tab::Home && app.settings_page.is_none());
        assert_eq!(app.server().chat.target, mara);

        // A poke's card comes up over whatever is open, before those that came earlier.
        for (from, key) in [("Theo", "uid-3"), ("Mara", "uid-2")] {
            let _ = app.update(Message::Backend(
                second,
                client::Event::Poked {
                    from: from.into(),
                    key: key.into(),
                    sender: 2,
                    message: String::new(),
                },
            ));
        }
        let _ = app.update(Message::OpenNotice(app.toast_links[2].clone()));
        assert_eq!(app.active, Some(second));
        let waiting: Vec<_> = app.server().pokes.iter().map(|poke| &poke.from).collect();
        assert_eq!(waiting, ["Mara", "Theo"]);

        // The server it came from is gone: nothing to go to.
        let _ = app.update(Message::Backend(first, client::Event::Stopped(None)));
        let _ = app.update(Message::OpenNotice(link));
        assert_eq!(app.active, Some(second));
    }

    #[test]
    fn a_click_on_a_request_to_watch_or_on_the_caffeine_notice_goes_to_its_page() {
        let (mut app, _commands) = session_fixture();
        let id = app.active.unwrap();
        let click = |app: &mut App, about| {
            app.show_toast(Toast {
                title: String::new(),
                body: String::new(),
                about,
            });
            let link = app.toast_links.last().unwrap().clone();
            let _ = app.update(Message::OpenNotice(link));
        };
        app.caffeine_low = true;
        click(&mut app, notify::About::Caffeine);
        assert!(app.tab == Tab::Monster && !app.caffeine_low);
        app.open_settings(SettingsPage::Audio);
        click(&mut app, notify::About::Watch(id));
        assert!(app.tab == Tab::Home && app.settings_page.is_none());
    }

    #[test]
    fn people_arriving_and_leaving_are_logged_with_their_sounds() {
        use client::{Activity, ActivityKind};
        let (mut app, _commands) = session_fixture();
        let id = app.active.unwrap();
        let person = |kind, entered_yours, left_yours| Activity {
            kind,
            name: "Mara".into(),
            uid: "uid-mara".into(),
            channel: "Lobby".into(),
            is_self: false,
            entered_yours,
            left_yours,
        };
        let list = vec![
            person(ActivityKind::Moved, true, false),
            person(ActivityKind::Disconnected, false, true),
            person(ActivityKind::Connected, false, false),
        ];
        let _ = app.update(Message::Backend(id, client::Event::Activity(list)));
        assert_eq!(
            app.played_sounds,
            [
                sounds::Sound::PersonMovedIn,
                sounds::Sound::PersonDisconnected
            ],
            "nothing for someone elsewhere on the server"
        );
        let log = &app.server().log;
        assert_eq!(log.len(), 3);
        assert_eq!(log.get(0).unwrap().action, "was moved to Lobby");
        assert_eq!(log.get(1).unwrap().tone, server_log::Tone::Left);
        assert_eq!(log.get(2).unwrap().action, "connected");
    }

    #[test]
    fn friends_and_blocked_people_come_and_go_with_their_own_sounds() {
        use client::{Activity, ActivityKind};
        use contacts::Standing;
        use sounds::Sound;
        let (mut app, _commands) = session_fixture();
        let id = app.active.unwrap();
        for (uid, standing) in [("a", Standing::Friend), ("b", Standing::Blocked)] {
            app.contacts.people.insert(
                uid.into(),
                contacts::Contact {
                    standing,
                    name: String::new(),
                },
            );
        }
        let came = |uid: &str, kind| Activity {
            kind,
            name: "Someone".into(),
            uid: uid.into(),
            channel: "Lobby".into(),
            is_self: false,
            entered_yours: true,
            left_yours: false,
        };
        let play = |app: &mut App| {
            app.played_sounds.clear();
            let list = vec![
                came("a", ActivityKind::Switched),
                came("b", ActivityKind::Connected),
                came("c", ActivityKind::Switched),
            ];
            let _ = app.update(Message::Backend(id, client::Event::Activity(list)));
            app.played_sounds.clone()
        };
        assert_eq!(
            play(&mut app),
            [
                Sound::PersonJoinedChannel,
                Sound::PersonConnected,
                Sound::PersonJoinedChannel
            ],
            "marks are off"
        );
        let _ = app.update(Message::Contacts(contacts_app::Msg::On(true)));
        assert_eq!(
            play(&mut app),
            [
                Sound::FriendJoinedChannel,
                Sound::BlockedJoinedChannel,
                Sound::PersonJoinedChannel
            ]
        );
        // Each has a switch of its own.
        app.sounds.set_sound(Sound::BlockedJoinedChannel, false);
        assert_eq!(
            play(&mut app),
            [Sound::FriendJoinedChannel, Sound::PersonJoinedChannel]
        );
    }

    #[test]
    fn blocking_mutes_and_the_mute_can_be_taken_back_by_itself() {
        use contacts::Standing::{Blocked, Friend};
        use contacts_app::Msg;
        let (mut app, _commands) = moderation_app();
        let (saver, root) = saved_app("contacts-block");
        app.settings_path = saver.settings_path.clone();
        app.saved = saver.saved.clone();
        for member in &mut app.server_mut().state.channels[0].members {
            member.uid = format!("uid-{}", member.id);
        }
        let mark = |app: &mut App, id, standing| {
            let _ = app.update(Message::Contacts(Msg::Mark(id, standing)));
        };
        let _ = app.update(Message::Contacts(Msg::On(true)));
        mark(&mut app, 2, Some(Blocked));
        assert_eq!(app.contacts.standing("uid-2"), Some(Blocked));
        assert_eq!(app.contacts.people["uid-2"].name, "Person 2");
        assert!(app.user_audio("uid-2").muted);
        assert_eq!(
            app.listening.people.lock().unwrap()["uid-2"].gain(),
            0.0,
            "the voice threads know at once"
        );
        let saved = app.saved.clone().unwrap();
        assert!(saved.user_audio["uid-2"].muted);
        assert_eq!(saved.contacts, app.contacts);

        // Unmuted by hand they are still blocked, and stay unmuted.
        let _ = app.update(Message::ToggleUserMute(2));
        assert_eq!(app.contacts.standing("uid-2"), Some(Blocked));
        mark(&mut app, 2, Some(Blocked));
        assert!(!app.user_audio("uid-2").muted);

        // Unblocking unmutes, whether it leaves them unmarked or makes them a friend.
        mark(&mut app, 3, Some(Blocked));
        mark(&mut app, 3, Some(Friend));
        assert_eq!(app.contacts.standing("uid-3"), Some(Friend));
        assert!(!app.user_audio("uid-3").muted);
        mark(&mut app, 3, Some(Blocked));
        let _ = app.update(Message::Contacts(Msg::Forget("uid-3".into())));
        assert_eq!(app.contacts.standing("uid-3"), None);
        assert!(app.user_audio.is_empty());

        // A friend you muted stays muted when they stop being one.
        mark(&mut app, 3, Some(Friend));
        let _ = app.update(Message::ToggleUserMute(3));
        mark(&mut app, 3, None);
        assert!(app.user_audio("uid-3").muted);

        // You can't mark yourself.
        mark(&mut app, 1, Some(Friend));
        assert_eq!(app.contacts.standing("uid-1"), None);
        // Off, the marks are kept.
        let _ = app.update(Message::Contacts(Msg::On(false)));
        assert_eq!(app.contacts.standing("uid-2"), None);
        let saved = app.saved.as_ref().unwrap();
        assert!(saved.contacts.people.contains_key("uid-2"));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn teamspeak_contacts_are_picked_from_and_turn_marks_on() {
        use contacts::{Found, Standing};
        use contacts_app::Msg;
        let (mut app, root) = saved_app("contacts-import");
        let person = |name: &str, standing, muted| Found {
            uids: [format!("uid-{name}")].into(),
            name: name.into(),
            standing,
            muted,
        };
        let found = vec![
            person("Mara", Standing::Friend, false),
            person("Theo", Standing::Blocked, true),
            person("Ines", Standing::Blocked, false),
            person("Jan", Standing::Friend, false),
        ];
        let read = |app: &mut App, found: &[Found]| {
            let _ = app.update(Message::Contacts(Msg::Found(Ok(found.to_vec()))));
        };
        read(&mut app, &found);
        assert_eq!(app.contacts_import.as_ref().unwrap().picked(), 4);
        assert!(!app.contacts.on, "nothing changes until it is confirmed");
        let _ = app.update(Message::Contacts(Msg::Cancel));
        assert!(app.contacts_import.is_none() && app.contacts.people.is_empty());

        read(&mut app, &found);
        let _ = app.update(Message::Contacts(Msg::Pick(3, false)));
        let _ = app.update(Message::Contacts(Msg::Confirm));
        assert!(app.contacts.on);
        assert_eq!(app.contacts.people.len(), 3);
        assert!(app.user_audio("uid-Theo").muted);
        assert!(!app.user_audio("uid-Ines").muted, "unmuted in TeamSpeak");
        assert_eq!(
            app.contacts_note,
            Some(Ok("1 friend and 2 blocked people added.".into()))
        );
        assert_eq!(app.saved.as_ref().unwrap().contacts, app.contacts);

        // Again there is nothing to pick, but marks turned off come back on.
        let _ = app.update(Message::Contacts(Msg::On(false)));
        read(&mut app, &found[..3]);
        assert!(app.contacts_import.is_none() && app.contacts.on);
        read(&mut app, &[]);
        assert!(app.contacts_note.as_ref().unwrap().is_err());

        // In setup they come over with the rest.
        app.begin_setup();
        app.contacts = contacts::Settings::default();
        read(&mut app, &found);
        assert!(app.contacts_import.is_none() && app.contacts.on);
        assert_eq!(app.edited_settings().contacts.people.len(), 4);
        std::fs::remove_dir_all(root).unwrap();
    }

    fn moderation_app() -> (App, mpsc::Receiver<client::Command>) {
        let mut app = App::with_devices(audio::Devices::default(), None);
        let (_, commands) = connection(&mut app);
        let person = |id: u16, is_self: bool, groups: &[u64], channel_group: u64| client::Member {
            id,
            name: format!("Person {id}"),
            is_self,
            server_groups: groups.to_vec(),
            channel_group,
            ..Default::default()
        };
        app.server_mut().connected = true;
        app.server_mut().state.channels = vec![client::Channel {
            id: 1,
            members: vec![
                person(1, true, &[], 5),
                person(2, false, &[7, 8], 5),
                person(3, false, &[8], 6),
            ],
            ..Default::default()
        }];
        (app, commands)
    }

    #[test]
    fn a_kick_waits_for_confirmation_and_skips_yourself() {
        let (mut app, mut commands) = moderation_app();
        let action = client::Moderation::KickServer;
        assert!(matches!(
            app.update(Message::OpenModeration(vec![1, 2, 3], action)),
            Task::Focus(ui::Field::ModerationReason)
        ));
        assert_eq!(app.server().moderation.as_ref().unwrap().ids, vec![2, 3]);
        assert!(commands.try_recv().is_err(), "Opening sends nothing");
        let _ = app.update(Message::ModerationReason("x".repeat(100)));
        assert_eq!(app.server().moderation.as_ref().unwrap().reason.len(), 80);
        let _ = app.update(Message::ModerationReason("Spam".into()));
        let _ = app.update(Message::SubmitModeration);
        match commands.try_recv().unwrap() {
            client::Command::Moderate(ids, sent, reason) => {
                assert_eq!((ids, sent, reason.as_str()), (vec![2, 3], action, "Spam"));
            }
            other => panic!("Unexpected command: {other:?}"),
        }
    }

    #[test]
    fn a_ban_length_only_changes_a_ban() {
        let (mut app, _commands) = moderation_app();
        let _ = app.update(Message::OpenModeration(
            vec![2],
            client::Moderation::KickChannel,
        ));
        let _ = app.update(Message::ModerationBan(None));
        assert_eq!(
            app.server().moderation.as_ref().unwrap().action,
            client::Moderation::KickChannel
        );
        let _ = app.update(Message::OpenModeration(
            vec![2],
            client::Moderation::Ban(Some(60)),
        ));
        let _ = app.update(Message::ModerationBan(None));
        assert_eq!(
            app.server().moderation.as_ref().unwrap().action,
            client::Moderation::Ban(None)
        );
    }

    fn sent_edit(commands: &mut mpsc::Receiver<client::Command>) -> client::GroupEdit {
        match commands.try_recv().unwrap() {
            client::Command::SetGroups(ids, edit) => {
                assert_eq!(ids, vec![2, 3]);
                edit
            }
            other => panic!("Unexpected command: {other:?}"),
        }
    }

    #[test]
    fn each_group_tick_applies_to_everyone_right_away() {
        let (mut app, mut commands) = moderation_app();
        let _ = app.update(Message::OpenGroups(vec![2, 3]));
        assert!(commands.try_recv().is_ok(), "Asks for the missing lists");
        assert_eq!(app.server_group_mark(&[2, 3], 8), GroupMark::On);
        assert_eq!(app.server_group_mark(&[2, 3], 7), GroupMark::Mixed);
        assert_eq!(app.server_group_mark(&[2, 3], 9), GroupMark::Off);
        assert_eq!(app.shared_channel_group(&[2, 3]), None);

        let _ = app.update(Message::ToggleServerGroup(9));
        assert_eq!(sent_edit(&mut commands).add, vec![9]);
        let _ = app.update(Message::OpenGroups(vec![2, 3]));
        assert_eq!(
            app.server().group_edit.as_ref().unwrap().wanted.len(),
            1,
            "Switching submenus keeps your ticks"
        );
        let _ = app.update(Message::ToggleServerGroup(8));
        assert_eq!(sent_edit(&mut commands).remove, vec![8]);
        let _ = app.update(Message::ToggleServerGroup(7));
        assert_eq!(sent_edit(&mut commands).add, vec![7], "Mixed adds to all");
        let _ = app.update(Message::PickChannelGroup(6));
        assert_eq!(sent_edit(&mut commands).channel_group, Some(6));
        assert!(app.server().group_edit.is_some(), "The menu stays usable");
    }

    #[test]
    fn a_group_waits_for_the_server_before_it_can_flip_back() {
        let (mut app, mut commands) = moderation_app();
        let _ = app.update(Message::OpenGroups(vec![2, 3]));
        let _ = commands.try_recv();
        let _ = app.update(Message::ToggleServerGroup(9));
        let _ = sent_edit(&mut commands);
        let _ = app.update(Message::ToggleServerGroup(9));
        assert!(commands.try_recv().is_err(), "Still waiting for the server");

        for member in &mut app.server_mut().state.channels[0].members {
            member.server_groups.push(9);
        }
        let _ = app.update(Message::ToggleServerGroup(9));
        assert_eq!(sent_edit(&mut commands).remove, vec![9]);
    }

    #[test]
    fn a_refused_group_change_stops_showing_as_ticked() {
        let (mut app, mut commands) = moderation_app();
        let _ = app.update(Message::OpenGroups(vec![2, 3]));
        let _ = commands.try_recv();
        let _ = app.update(Message::ToggleServerGroup(9));
        let id = app.active.unwrap();
        let _ = app.update(Message::Backend(
            id,
            client::Event::Warning {
                source: Source::Groups,
                detail: "Denied".into(),
            },
        ));
        assert!(app.server().group_edit.as_ref().unwrap().wanted.is_empty());
    }

    #[test]
    fn someone_leaving_drops_them_from_open_dialogs() {
        let (mut app, _commands) = moderation_app();
        let _ = app.update(Message::OpenGroups(vec![2]));
        let _ = app.update(Message::OpenModeration(
            vec![2],
            client::Moderation::KickChannel,
        ));
        let id = app.active.unwrap();
        let mut state = app.server().state.clone();
        state.channels[0].members.retain(|member| member.id != 2);
        let _ = app.update(Message::Backend(id, client::Event::State(state)));
        assert!(app.server().moderation.is_none());
        assert!(app.server().group_edit.is_none());
    }

    #[test]
    fn one_click_goes_live_publicly_and_leaves_the_dialogs_choices() {
        use streaming::publishing::{Access, ShareSource, SourceKind};
        let (mut app, mut commands) = moderation_app();
        // A camera dialog left the sound off, which says nothing about the next screen.
        app.devices.output = Some(audio::DeviceChoice {
            id: "speakers".into(),
            name: "Speakers".into(),
        });
        app.share_defaults.audio = true;
        app.server_mut().streaming.sharing.audio = false;
        app.server_mut().streaming.sharing.access = Access::Private;
        let defaults = app.share_defaults;
        let source = ShareSource {
            kind: SourceKind::Screen(Some(0)),
            name: "Main screen".into(),
        };
        let _ = app.update(Message::QuickShare(source.clone()));
        match commands.try_recv().unwrap() {
            client::Command::StartSharing(options) => {
                assert_eq!(options.source, source);
                assert_eq!(options.access, Access::Public);
                assert!(options.audio.is_some(), "with the PC's sound, as chosen");
            }
            other => panic!("Unexpected command: {other:?}"),
        }
        assert_eq!(app.server().streaming.sharing.access, Access::Private);
        assert!(app.server().streaming.sharing.selected.is_none());
        assert_eq!(app.share_defaults, defaults);
    }

    #[test]
    fn a_camera_joins_your_screen_without_its_sound_while_the_list_still_loads() {
        use streaming::publishing::{Access, ShareSource, SourceKind, Status};
        let (mut app, mut commands) = moderation_app();
        app.devices.output = Some(audio::DeviceChoice {
            id: "speakers".into(),
            name: "Speakers".into(),
        });
        app.share_defaults.audio = true;
        // Your screen runs with its sound switched off, so nothing else sends any.
        app.server_mut()
            .streaming
            .update(streaming::Event::Publishing(Status {
                key: 1,
                active: true,
                live: true,
                kind: Some(SourceKind::Screen(Some(0))),
                access: Access::Private,
                ..Default::default()
            }));
        let camera = ShareSource {
            kind: SourceKind::Camera("desk".into()),
            name: "Camera · Desk".into(),
        };
        // Opening the menu looks for cameras again; one it already knows can be pressed.
        app.server_mut().streaming.sharing.loading = true;
        let _ = app.update(Message::QuickShare(camera.clone()));
        match commands.try_recv().unwrap() {
            client::Command::StartSharing(options) => {
                assert_eq!(options.source, camera);
                assert!(options.audio.is_none(), "a camera starts without sound");
                assert_eq!(options.access, Access::Private, "as your screen is");
            }
            other => panic!("Unexpected command: {other:?}"),
        }
        // The dialog's own button still waits for the list.
        app.server_mut().streaming.sharing.selected = Some(camera);
        let _ = app.update(Message::StartSharing);
        assert!(commands.try_recv().is_err());
    }

    #[test]
    fn each_thing_that_happens_in_your_channel_has_its_own_sound() {
        use client::ActivityKind::*;
        use sounds::Sound;
        let heard = |kind, is_self, entered_yours, left_yours| {
            activity_sound(&client::Activity {
                kind,
                name: "Mara".into(),
                uid: String::new(),
                channel: "Lobby".into(),
                is_self,
                entered_yours,
                left_yours,
            })
        };
        for (kind, sound) in [
            (Connected, Sound::PersonConnected),
            (Moved, Sound::PersonMovedIn),
            (Switched, Sound::PersonJoinedChannel),
            (KickedFromChannel, Sound::PersonKickedIntoChannel),
        ] {
            assert_eq!(heard(kind, false, true, false), Some(sound));
        }
        for (kind, sound) in [
            (Disconnected, Sound::PersonDisconnected),
            (LostConnection, Sound::PersonLostConnection),
            (Moved, Sound::PersonMovedOut),
            (Switched, Sound::PersonLeftChannel),
            (MovedAway, Sound::PersonMovedOut),
            (SwitchedAway, Sound::PersonLeftChannel),
            (KickedFromChannel, Sound::PersonKickedFromChannel),
            (KickedFromServer, Sound::PersonKickedFromServer),
            (Banned, Sound::PersonBanned),
        ] {
            assert_eq!(heard(kind, false, false, true), Some(sound));
        }
        for (kind, sound) in [
            (RecordingStarted, Sound::PersonRecordingStarted),
            (RecordingStopped, Sound::PersonRecordingStopped),
            (Whispered, Sound::WhisperReceived),
        ] {
            assert_eq!(heard(kind, false, true, false), Some(sound));
        }
        for (kind, sound) in [
            (TalkPowerGranted, Sound::TalkPowerGranted),
            (TalkPowerRevoked, Sound::TalkPowerRevoked),
            (ServerGroupAssigned, Sound::ServerGroupAssigned),
            (ServerGroupRevoked, Sound::ServerGroupRevoked),
            (ChannelGroupChanged, Sound::ChannelGroupChanged),
        ] {
            assert_eq!(heard(kind, true, false, false), Some(sound));
        }
        assert_eq!(heard(Banned, false, false, false), None, "somewhere else");
        assert_eq!(
            heard(KickedFromChannel, true, false, true),
            Some(Sound::KickedFromChannel)
        );
        assert_eq!(
            heard(KickedFromServer, true, false, true),
            Some(Sound::Kicked)
        );
        assert_eq!(
            heard(Moved, true, true, false),
            None,
            "has its channel sound"
        );
    }

    #[test]
    fn being_kicked_and_losing_the_connection_are_logged_and_heard() {
        let (mut app, _commands) = session_fixture();
        let id = app.active.unwrap();
        let kicked = client::Activity {
            kind: client::ActivityKind::KickedFromServer,
            name: "Jan".into(),
            uid: String::new(),
            channel: "Lobby".into(),
            is_self: true,
            entered_yours: false,
            left_yours: true,
        };
        let _ = app.update(Message::Backend(id, client::Event::Activity(vec![kicked])));
        assert_eq!(app.played_sounds, [sounds::Sound::Kicked]);
        app.played_sounds.clear();
        let lost = || client::Event::Status(client::CONNECTION_LOST.into());
        let _ = app.update(Message::Backend(id, lost()));
        let _ = app.update(Message::Backend(id, lost()));
        assert_eq!(app.played_sounds, [sounds::Sound::ConnectionLost], "once");
        app.played_sounds.clear();
        let _ = app.update(Message::Backend(
            id,
            client::Event::Connected(String::new()),
        ));
        assert_eq!(app.played_sounds, [sounds::Sound::Reconnected]);
        let log = &app.server().log;
        assert_eq!(log.get(0).unwrap().name, "You");
        assert_eq!(log.get(1).unwrap().action, "Connection lost");
        assert_eq!(log.get(2).unwrap().action, "Reconnected");
    }

    #[test]
    fn a_server_that_stays_away_is_tried_again_quietly_and_counted_down() {
        use std::time::Duration;
        let (mut app, mut commands) = session_fixture();
        let id = app.active.unwrap();
        let _ = app.update(Message::Backend(
            id,
            client::Event::Status(client::CONNECTION_LOST.into()),
        ));
        app.played_sounds.clear();
        let entries = app.server().log.len();
        let failed = |wait: u64| client::Event::Reconnecting {
            wait: Duration::from_secs(wait),
            cause: client::Cause::Restarting,
        };
        for wait in [10, 15, 20] {
            let _ = app.update(Message::Backend(id, failed(wait)));
        }
        assert!(app.played_sounds.is_empty(), "an attempt makes no sound");
        assert!(app.alerts.current().is_none(), "nor a card");
        assert_eq!(app.server().log.len(), entries, "nor a line in the log");
        let outage = app.server().outage.unwrap();
        assert_eq!(outage.cause, client::Cause::Restarting);
        let wait = app.server().retry_in(Instant::now()).unwrap();
        assert!(wait > Duration::from_secs(19) && wait <= Duration::from_secs(20));
        // The wait is over: the strip says an attempt is under way.
        assert_eq!(
            app.server()
                .retry_in(Instant::now() + Duration::from_secs(21)),
            None
        );

        while commands.try_recv().is_ok() {}
        let _ = app.update(Message::Reconnect);
        assert!(matches!(
            commands.try_recv(),
            Ok(client::Command::Reconnect)
        ));

        let _ = app.update(Message::Backend(
            id,
            client::Event::Connected(String::new()),
        ));
        assert_eq!(app.played_sounds, [sounds::Sound::Reconnected]);
        assert!(app.server().outage.is_none());
        assert_eq!(app.server().retry_in(Instant::now()), None);
    }

    #[test]
    fn a_countdown_shows_only_while_the_server_is_away() {
        let (mut app, _commands) = session_fixture();
        let id = app.active.unwrap();
        // Still connected, a stray report changes nothing.
        let _ = app.update(Message::Backend(
            id,
            client::Event::Reconnecting {
                wait: std::time::Duration::from_secs(10),
                cause: client::Cause::NoAnswer,
            },
        ));
        assert!(app.server().outage.is_none());
        assert_eq!(app.server().retry_in(Instant::now()), None);
    }

    #[test]
    fn servers_that_connect_by_themselves_say_when_they_are_tried_next() {
        let (mut app, _commands) = session_fixture();
        let connected = app.active.unwrap();
        let _ = app.update(Message::Backend(connected, client::Event::Stopped(None)));
        let waits = [(4, client::Cause::Lookup), (9, client::Cause::NoAnswer)];
        let mut waiting = Vec::new();
        for (wait, cause) in waits {
            let (id, commands) = connection(&mut app);
            let _ = app.update(Message::Backend(
                id,
                client::Event::Reconnecting {
                    wait: std::time::Duration::from_secs(wait),
                    cause,
                },
            ));
            waiting.push((id, commands));
        }
        for ((id, _), (wait, cause)) in waiting.iter().zip(waits) {
            let session = app.session(*id).unwrap();
            assert_eq!(session.outage.unwrap().cause, cause);
            let left = session.retry_in(Instant::now()).unwrap();
            assert!(left.as_secs() == wait - 1 || left.as_secs() == wait);
            assert!(!session.reconnecting, "it had never connected");
        }
        // One press tries every server that waits.
        let _ = app.update(Message::Reconnect);
        for (_, commands) in &mut waiting {
            assert!(matches!(
                commands.try_recv(),
                Ok(client::Command::Reconnect)
            ));
        }
        // Connected at last, it is a first connection like any other.
        app.played_sounds.clear();
        let id = waiting[0].0;
        let _ = app.update(Message::Backend(
            id,
            client::Event::Connected(String::new()),
        ));
        assert_eq!(app.played_sounds, [sounds::Sound::Connected]);
        assert!(app.session(id).unwrap().outage.is_none());
    }

    #[test]
    fn a_poke_on_any_server_plays_its_sound() {
        let (mut app, _commands) = session_fixture();
        let id = app.active.unwrap();
        let poke = client::Event::Poked {
            key: "uid-9".into(),
            from: "Mara".into(),
            sender: 9,
            message: String::new(),
        };
        let _ = app.update(Message::Backend(id, poke));
        assert_eq!(app.played_sounds, [sounds::Sound::Poke]);
    }

    #[test]
    fn teamspeak_sounds_are_available_without_loading_settings_or_an_install() {
        let (mut app, _commands) = session_fixture();
        let _ = app.update(Message::SoundPack(sounds::Pack::TeamSpeak));
        app.sound_bank = sounds::Bank::with(sounds::Sound::Poke, vec![0.5]);
        app.played_sounds.clear();
        app.play_sound(sounds::Sound::Poke);
        assert_eq!(app.played_sounds, [sounds::Sound::Poke]);
    }

    /// The servers the notice names whose people hear you.
    fn said(app: &App) -> Vec<hub::SessionId> {
        let on = app.ui.mic_open.as_ref();
        on.map_or(Vec::new(), |on| on.servers.clone())
    }

    #[test]
    fn the_microphone_starts_muted_or_as_you_left_it_and_an_open_one_is_said() {
        use settings::MicStart;
        let (mut app, root) = saved_fixture("mic-start");
        app.address = "one.example".into();
        let connect = |app: &mut App| {
            let (id, commands) = connection(app);
            let _ = app.update(Message::Backend(
                id,
                client::Event::Connected(String::new()),
            ));
            (id, commands)
        };
        let leave = |app: &mut App, id| {
            let _ = app.update(Message::Backend(id, client::Event::Stopped(None)));
        };
        let state = |app: &App| (app.server().muted, app.server().deafened);
        // As it always was: muted, however it was left.
        let (id, _commands) = connect(&mut app);
        assert_eq!(state(&app), (true, false));
        assert!(app.server().status.contains("starts muted"));
        let _ = app.update(Message::Mute);
        assert!(app.saved.as_ref().unwrap().mic_left.is_empty(), "not kept");
        leave(&mut app, id);
        let (id, _commands) = connect(&mut app);
        assert_eq!(state(&app), (true, false));
        assert!(app.ui.mic_open.is_none());

        // Chosen while connected, it counts from how it is now.
        let _ = app.update(Message::Mute);
        let _ = app.update(Message::MicStart(MicStart::AsLeft));
        leave(&mut app, id);
        let (id, mut commands) = connect(&mut app);
        assert!(matches!(
            commands.try_recv(),
            Ok(client::Command::Mute(false))
        ));
        assert_eq!(state(&app), (false, false));
        assert!(app.server().status.contains("starts on"));
        assert_eq!(said(&app), [id]);
        assert!(app.shown_toasts.is_empty(), "the window says it");
        // The notice's button mutes, and the notice goes.
        let _ = app.update(Message::Mute);
        assert!(app.ui.mic_open.is_none());
        // What the server restarting brings back is as you set it, not as you left it before.
        let _ = app.update(Message::Mute);
        app.server_mut().reconnecting = true;
        app.server_mut().muted = true;
        let _ = app.update(Message::Backend(
            id,
            client::Event::Connected(String::new()),
        ));
        assert!(app.server().muted);
        assert!(app.ui.mic_open.is_none());
        app.server_mut().muted = false;

        // Out of sight, a notification says it.
        leave(&mut app, id);
        app.hide_window();
        let (id, _commands) = connect(&mut app);
        assert_eq!(app.shown_toasts, ["Your microphone is on"]);
        // Deafened counts as well, and somewhere new it starts muted.
        let _ = app.update(Message::Deafen);
        leave(&mut app, id);
        let (id, _commands) = connect(&mut app);
        assert_eq!(state(&app), (false, true));
        assert!(app.ui.mic_open.is_none(), "nobody hears you deafened");
        let _ = app.update(Message::Deafen);
        leave(&mut app, id);
        app.address = "two.example".into();
        let (id, _commands) = connect(&mut app);
        assert_eq!(state(&app), (true, false));
        leave(&mut app, id);

        // With push-to-talk nobody hears you until you hold the key.
        app.address = "one.example".into();
        app.transmission.mode = transmission::Mode::PushToTalk;
        let _connected = connect(&mut app);
        assert_eq!(state(&app), (false, false));
        assert!(app.server().status.contains("push-to-talk"));
        assert!(app.ui.mic_open.is_none());
        assert_eq!(app.shown_toasts.len(), 1);

        // It is all in the file for the next start.
        let saved = settings::load(app.settings_path.as_ref().unwrap())
            .unwrap()
            .unwrap();
        assert_eq!(saved.mic_start, MicStart::AsLeft);
        assert_eq!(
            saved.mic_left.get("one.example"),
            Some(&settings::MicLeft {
                muted: false,
                deafened: false
            })
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn with_its_notice_off_an_open_microphone_is_not_said() {
        let (mut app, root) = saved_fixture("mic-on-notice");
        app.address = "one.example".into();
        app.mic_start = settings::MicStart::AsLeft;
        let _ = app.update(Message::MicOnNotice(false));
        for away in [false, true] {
            let (id, _commands) = connection(&mut app);
            app.server_mut().mic = Some(MicBack::default());
            if away {
                app.hide_window();
            }
            let _ = app.update(Message::Backend(
                id,
                client::Event::Connected(String::new()),
            ));
            assert!(app.microphone_open(id));
            assert!(app.ui.mic_open.is_none() && app.shown_toasts.is_empty());
            let _ = app.update(Message::Backend(id, client::Event::Stopped(None)));
        }
        // It stays off after a restart, and Settings turns it on again.
        let path = app.settings_path.clone().unwrap();
        assert!(!settings::load(&path).unwrap().unwrap().mic_on_notice);
        let (mut restarted, _) = setup_fixture("mic-on-notice-restart");
        restarted.load_settings(path.clone());
        assert!(!restarted.mic_on_notice && !restarted.edited_settings().mic_on_notice);
        let _ = restarted.update(Message::MicOnNotice(true));
        assert!(settings::load(&path).unwrap().unwrap().mic_on_notice);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_microphone_that_comes_on_is_said_at_once_for_every_server_that_hears_you() {
        use settings::MicStart;
        let (mut app, root) = saved_fixture("mic-second");
        app.mic_start = MicStart::AsLeft;
        let open = settings::MicLeft {
            muted: false,
            deafened: false,
        };
        let saved = app.saved.as_mut().unwrap();
        for address in ["one.example", "two.example"] {
            saved.mic_left.insert(address.into(), open);
        }
        let mut ids = Vec::new();
        let mut kept = Vec::new();
        for address in ["one.example", "two.example", "three.example"] {
            app.address = address.into();
            let (id, commands) = connection(&mut app);
            ids.push(id);
            kept.push(commands);
        }
        app.activate(Some(ids[0]));
        for id in &ids {
            let _ = app.update(Message::Backend(
                *id,
                client::Event::Connected(String::new()),
            ));
        }
        assert_eq!(said(&app), ids[..2], "muted on the third");

        // Its button mutes you on those, and on no other.
        let _ = app.update(Message::MuteOn(ids[2]));
        app.ui.mic_open = Some(ui::MicOpen {
            servers: ids[..2].to_vec(),
            until: Instant::now() + ui::MIC_NOTICE,
        });
        let _ = app.update(Message::MicNoticeMute);
        let muted: Vec<_> = app.sessions.iter().map(|session| session.muted).collect();
        assert_eq!(muted, [true, true, false]);
        assert!(app.ui.mic_open.is_none());

        // Out of sight it is said for a server off screen too, and going there is no news.
        app.hide_window();
        app.shown_toasts.clear();
        let _ = app.update(Message::Mute);
        let _ = app.update(Message::MuteOn(ids[1]));
        let _ = app.update(Message::Backend(ids[1], client::Event::Stopped(None)));
        app.address = "two.example".into();
        let (again, _commands) = connection(&mut app);
        app.activate(Some(ids[0]));
        let _ = app.update(Message::Backend(
            again,
            client::Event::Connected(String::new()),
        ));
        assert_eq!(said(&app), [again]);
        assert_eq!(app.shown_toasts, ["Your microphone is on"]);
        app.activate(Some(again));
        assert_eq!(app.shown_toasts.len(), 1);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_synced_way_of_talking_that_opens_the_microphone_is_said() {
        let (mut app, root) = saved_fixture("mic-synced");
        let (id, _commands) = connection(&mut app);
        let saved = app.saved.as_mut().unwrap();
        saved.transmission.mode = transmission::Mode::PushToTalk;
        app.transmission.mode = transmission::Mode::PushToTalk;
        let _ = app.update(Message::Backend(
            id,
            client::Event::Connected(String::new()),
        ));
        let from_elsewhere = |app: &App, mode| {
            let mut other = app.saved.clone().unwrap();
            other.transmission.mode = mode;
            settings::Synced::from_settings(&other)
        };
        // Muted, it opens nothing.
        let synced = from_elsewhere(&app, transmission::Mode::VoiceActivation);
        app.apply_synced(synced);
        assert_eq!(app.transmission.mode, transmission::Mode::VoiceActivation);
        assert!(app.ui.mic_open.is_none());

        let synced = from_elsewhere(&app, transmission::Mode::PushToTalk);
        app.apply_synced(synced);
        let _ = app.update(Message::Mute);
        assert!(!app.microphone_open(id));
        let synced = from_elsewhere(&app, transmission::Mode::Continuous);
        app.apply_synced(synced);
        assert!(app.microphone_open(id));
        assert_eq!(said(&app), [id]);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn talking_while_muted_is_said_once_a_minute_and_not_to_whoever_just_muted() {
        let (mut app, _commands) = session_fixture();
        assert!(app.server().muted);
        let start = Instant::now();
        let second = std::time::Duration::from_secs(1);
        // The hub hears you all along; the first tick asks it to.
        let talk = |app: &mut App, at: Instant| {
            app.hub.talk_while_muted();
            app.watch_muted_talk(at)
        };
        assert!(talk(&mut app, start));
        assert!(app.hub.talk_while_muted(), "it is listened for");
        assert!(app.ui.muted_talk.is_some());
        assert!(!talk(&mut app, start + 30 * second));
        assert!(!app.hub.talk_while_muted(), "nor listened for meanwhile");
        assert!(talk(&mut app, start + ui::MUTED_TALK_GAP));
        // Unmuting takes the notice away; muting again is no accident.
        let _ = app.update(Message::Mute);
        assert!(app.ui.muted_talk.is_none());
        assert!(!talk(&mut app, start + 200 * second), "everyone hears you");
        let _ = app.update(Message::Mute);
        app.ui.muted_talk_after = Some(start + 300 * second);
        assert!(!talk(&mut app, start + 299 * second));
        assert!(talk(&mut app, start + 300 * second));
        // Not deafened, not while nobody could see it, and not once switched off.
        let later = start + 900 * second;
        let _ = app.update(Message::Deafen);
        assert!(!talk(&mut app, later));
        let _ = app.update(Message::Deafen);
        app.ui.unseen = true;
        assert!(!talk(&mut app, later));
        app.ui.unseen = false;
        let _ = app.update(Message::MutedNotice(false));
        assert!(app.ui.muted_talk.is_none());
        assert!(!talk(&mut app, later));
        let _ = app.update(Message::MutedNotice(true));
        // Not where you couldn't talk if you did unmute.
        app.server_mut().state.silenced = true;
        assert!(!talk(&mut app, later));
        app.server_mut().state.silenced = false;
        // Heard on another server, you are talking to them.
        let shown = app.active;
        let (other, _commands) = connection(&mut app);
        app.server_mut().connected = true;
        app.activate(shown);
        app.session_mut(other).unwrap().muted = false;
        assert!(!talk(&mut app, later));
        app.session_mut(other).unwrap().muted = true;
        assert!(talk(&mut app, later));
    }

    #[test]
    fn resuming_waits_to_learn_your_channel_and_skips_the_join_if_you_are_there() {
        let mut app = App::with_devices(audio::Devices::default(), None);
        let (sender, mut commands) = mpsc::channel(8);
        let id = live(&mut app, sender);
        app.server_mut().resume = Some(resume::Server {
            channel: Some(1),
            ..resume::Server::default()
        });
        app.server_mut().connected = true;
        let lobby = client::Channel {
            id: 1,
            join_access: client::JoinAccess::Allowed,
            ..client::Channel::default()
        };
        let _ = app.update(Message::Backend(
            id,
            client::Event::State(client::Snapshot {
                channels: vec![lobby.clone()],
                current: None,
                ..client::Snapshot::default()
            }),
        ));
        assert!(
            app.server().resume.is_some(),
            "still waiting to learn the channel"
        );
        let _ = app.update(Message::Backend(
            id,
            client::Event::State(client::Snapshot {
                channels: vec![lobby.clone()],
                current: Some(lobby),
                ..client::Snapshot::default()
            }),
        ));
        assert!(app.server().resume.is_none());
        assert!(commands.try_recv().is_err(), "already there, so no join");
    }

    /// A live session in Lobby with Mara and Theo, and an empty Games channel.
    fn session_fixture() -> (App, mpsc::Receiver<client::Command>) {
        let mut app = App::with_devices(audio::Devices::default(), None);
        // It starts folded; most of what these tests check happens with it open.
        app.chat_options.hidden = false;
        let (sender, commands) = mpsc::channel(16);
        live(&mut app, sender);
        app.server_mut().connected = true;
        let person = |id: u16, name: &str, is_self: bool, can_move: Option<bool>| client::Member {
            id,
            uid: format!("uid-{id}"),
            name: name.into(),
            is_self,
            mic_muted: false,
            sound_muted: false,
            can_poke: Some(true),
            can_move,
            ..Default::default()
        };
        let lobby = client::Channel {
            id: 1,
            name: "Lobby".into(),
            join_access: client::JoinAccess::Allowed,
            members: vec![
                person(1, "Me", true, None),
                person(2, "Mara", false, Some(true)),
                person(3, "Theo", false, Some(false)),
            ],
            ..Default::default()
        };
        let games = client::Channel {
            id: 2,
            name: "Games".into(),
            join_access: client::JoinAccess::Allowed,
            ..Default::default()
        };
        app.server_mut().state.channels = vec![lobby.clone(), games];
        app.server_mut().state.current = Some(lobby);
        (app, commands)
    }

    #[test]
    fn clicks_select_one_member_and_command_clicks_add_to_the_selection() {
        let (mut app, _commands) = session_fixture();
        let id = app.active.unwrap();
        let _ = app.update(Message::SelectMember(2, false));
        assert_eq!(app.server().selected_members, BTreeSet::from([2]));
        let _ = app.update(Message::SelectMember(3, true));
        assert_eq!(app.server().selected_members, BTreeSet::from([2, 3]));
        let _ = app.update(Message::SelectMember(3, false));
        assert_eq!(app.server().selected_members, BTreeSet::from([3]));
        let _ = app.update(Message::SelectMember(3, false));
        assert!(
            app.server().selected_members.is_empty(),
            "A second click unselects"
        );
        let _ = app.update(Message::SelectMember(2, true));
        let mut state = app.server().state.clone();
        state.channels[0].members.retain(|member| member.id != 2);
        let _ = app.update(Message::Backend(id, client::Event::State(state)));
        assert!(
            app.server().selected_members.is_empty(),
            "Leavers drop out of the selection"
        );
    }

    #[test]
    fn moving_sends_others_to_the_server_and_joins_for_yourself() {
        let (mut app, mut commands) = session_fixture();
        assert!(app.can_move(&[2]));
        assert!(!app.can_move(&[2, 3]), "The server denied moving Theo");
        assert!(app.can_move(&[1]), "You can always try to join");
        app.server_mut().selected_members = BTreeSet::from([1, 2]);
        let _ = app.update(Message::MoveMembers(vec![1, 2], 2));
        assert!(matches!(
            commands.try_recv(),
            Ok(client::Command::Move(ids, 2)) if ids == vec![2]
        ));
        assert!(matches!(
            commands.try_recv(),
            Ok(client::Command::Join(2, password)) if password.is_empty()
        ));
        assert!(app.server().selected_members.is_empty());
        // Nobody to move when everyone is already there.
        let _ = app.update(Message::MoveMembers(vec![2], 1));
        assert!(commands.try_recv().is_err());
    }

    #[test]
    fn stats_ask_the_server_and_show_what_comes_back() {
        let (mut app, mut commands) = session_fixture();
        let id = app.active.unwrap();
        let stale = client::MemberStats {
            connections: Some(3),
            ..Default::default()
        };
        app.server_mut()
            .member_stats
            .insert(2, (Instant::now(), stale));
        let _ = app.update(Message::MemberStats(2));
        assert!(app.ui.member_stats);
        assert!(
            app.server().member_stats.is_empty(),
            "a client number can pass to someone else"
        );
        assert!(matches!(
            commands.try_recv(),
            Ok(client::Command::MemberStats(2))
        ));
        let stats = client::MemberStats {
            online: Some(std::time::Duration::from_secs(60)),
            ..Default::default()
        };
        let _ = app.update(Message::Backend(
            id,
            client::Event::MemberStats {
                id: 2,
                stats: stats.clone(),
            },
        ));
        assert_eq!(app.server().member_stats[&2].1, stats);
        let _ = app.update(Message::Backend(id, client::Event::Stopped(None)));
        assert!(app.server().member_stats.is_empty());
    }

    #[test]
    fn a_poke_is_written_sent_and_received_in_order() {
        let (mut app, mut commands) = session_fixture();
        let id = app.active.unwrap();
        let _ = app.update(Message::OpenPoke(1));
        assert!(app.server().poke.is_none(), "You can't poke yourself");
        assert!(matches!(
            app.update(Message::OpenPoke(2)),
            Task::Focus(ui::Field::PokeMessage)
        ));
        let _ = app.update(Message::PokeText("x".repeat(150)));
        assert_eq!(app.server().poke.as_ref().unwrap().message.len(), 100);
        let _ = app.update(Message::PokeText("Raid now".into()));
        let _ = app.update(Message::SubmitPoke);
        assert!(app.server().poke.is_none());
        assert!(matches!(
            commands.try_recv(),
            Ok(client::Command::Poke(2, message)) if message == "Raid now"
        ));
        for from in ["Mara", "Theo"] {
            let _ = app.update(Message::Backend(
                id,
                client::Event::Poked {
                    key: "uid-9".into(),
                    from: from.into(),
                    sender: 9,
                    message: String::new(),
                },
            ));
        }
        assert_eq!(app.server().pokes.len(), 2);
        let _ = app.update(Message::DismissPoke);
        assert_eq!(app.server().pokes[0].from, "Theo");
        let _ = app.update(Message::OpenPoke(2));
        let _ = app.update(Message::Backend(id, client::Event::Stopped(None)));
        assert!(
            app.server().poke.is_none(),
            "Disconnecting drops an unsent poke"
        );
    }

    fn watch_event(publisher: u16, generation: u64) -> client::Event {
        client::Event::Streaming(streaming::Event::State {
            generation,
            slot: 0,
            stream: streaming::StreamInfo {
                id: format!("stream-{publisher}"),
                publisher,
                name: "Screen".into(),
                viewers: 1,
                has_audio: true,
                server_relayed: false,
            },
            phase: streaming::Phase::Receiving,
            detail: String::new(),
        })
    }

    #[test]
    fn stream_volume_goes_to_300_percent_and_is_remembered_per_streamer() {
        let (mut app, _commands) = session_fixture();
        let id = app.active.unwrap();
        let _ = app.update(Message::Backend(id, watch_event(2, 900)));
        let _ = app.update(Message::StreamVolume("stream-2".into(), 1000));
        assert_eq!(
            app.server().streaming.volume("stream-2"),
            streaming::MAX_VOLUME
        );
        assert!((app.server().streaming.surfaces.get(0).volume() - 3.0).abs() < 1e-6);
        let _ = app.update(Message::StreamVolume("stream-2".into(), 250));
        assert_eq!(app.stream_volumes.get("uid-2"), Some(&250));
        assert!(app.stream_volumes_changed.is_some(), "saved a moment later");

        // Unmuting brings 250% back, and the saved volume stays through a mute.
        let _ = app.update(Message::ToggleStreamMute("stream-2".into()));
        assert_eq!(app.server().streaming.volume("stream-2"), 0);
        assert_eq!(app.stream_volumes.get("uid-2"), Some(&250));
        assert!(app.stream_muted.contains("uid-2"));
        let _ = app.update(Message::ToggleStreamMute("stream-2".into()));
        assert_eq!(app.server().streaming.volume("stream-2"), 250);
        assert!(app.stream_muted.is_empty());

        // A later session starts Mara's stream at her saved volume, even under a new client id.
        let (mut later, _commands) = session_fixture();
        later.stream_volumes = app.stream_volumes.clone();
        let id = later.active.unwrap();
        let _ = later.update(Message::Backend(id, watch_event(2, 901)));
        assert_eq!(later.server().streaming.volume("stream-2"), 250);
        assert!((later.server().streaming.surfaces.get(0).volume() - 2.5).abs() < 1e-6);
        // Back at 100% the streamer is forgotten again.
        let _ = later.update(Message::StreamVolume("stream-2".into(), 100));
        assert!(later.stream_volumes.is_empty());
    }

    /// One of a streamer's streams, in its own slot, with or without sound.
    fn stream_event(id: &str, publisher: u16, slot: usize, has_audio: bool) -> client::Event {
        client::Event::Streaming(streaming::Event::State {
            generation: 900 + slot as u64,
            slot,
            stream: streaming::StreamInfo {
                id: id.into(),
                publisher,
                name: "Screen share".into(),
                viewers: 1,
                has_audio,
                server_relayed: false,
            },
            phase: streaming::Phase::Receiving,
            detail: String::new(),
        })
    }

    #[test]
    fn two_streams_of_one_streamer_keep_their_own_volumes() {
        let (mut app, _commands) = session_fixture();
        app.stream_volumes.insert("uid-2".into(), 60);
        let id = app.active.unwrap();
        // Mara shares two windows with sound, and her camera without.
        for (slot, (stream, sound)) in [("a", true), ("b", true), ("camera", false)]
            .into_iter()
            .enumerate()
        {
            let _ = app.update(Message::Backend(id, stream_event(stream, 2, slot, sound)));
        }
        let volume = |app: &App, stream: &str| app.server().streaming.volume(stream);
        assert_eq!(
            (volume(&app, "a"), volume(&app, "b")),
            (60, 60),
            "where hers start"
        );

        // Muting one leaves the other playing. It isn't kept for her: her next stream
        // shouldn't start muted because one of two was.
        let _ = app.update(Message::ToggleStreamMute("b".into()));
        assert_eq!((volume(&app, "a"), volume(&app, "b")), (60, 0));
        assert_eq!(app.server().streaming.surfaces.get(0).volume(), 0.6);
        assert_eq!(app.server().streaming.surfaces.get(1).volume(), 0.0);
        assert!(app.stream_muted.is_empty());
        let _ = app.update(Message::StreamVolume("a".into(), 150));
        assert_eq!(volume(&app, "b"), 0, "moving one doesn't unmute the other");
        assert_eq!(
            app.stream_volumes.get("uid-2"),
            Some(&60),
            "not kept while they differ"
        );

        // Once both agree, that is kept; her silent camera has no say.
        let _ = app.update(Message::StreamVolume("b".into(), 150));
        assert_eq!(app.stream_volumes.get("uid-2"), Some(&150));
        let _ = app.update(Message::ToggleStreamMute("a".into()));
        assert!(app.stream_muted.is_empty());
        let _ = app.update(Message::ToggleStreamMute("b".into()));
        assert!(app.stream_muted.contains("uid-2"));
        let _ = app.update(Message::ToggleStreamMute("a".into()));
        assert!(
            app.stream_muted.contains("uid-2"),
            "kept until both are unmuted"
        );
        assert_eq!(volume(&app, "a"), 150);
        let _ = app.update(Message::ToggleStreamMute("b".into()));
        assert!(app.stream_muted.is_empty());
        assert_eq!(
            app.edited_settings().stream_volumes.get("uid-2"),
            Some(&150)
        );
    }

    #[test]
    fn streams_are_evened_out_from_settings_and_the_switch() {
        let (mut app, _commands) = session_fixture();
        assert!(!app.home.streaming.surfaces.even_out());
        let _ = app.update(Message::EvenOutStreams(true));
        assert!(app.home.streaming.surfaces.even_out());
        assert!(
            app.server().streaming.surfaces.even_out(),
            "one switch for every server"
        );
        assert!(app.edited_settings().even_out_streams);
        assert!(!app.edited_settings().even_out_voices);
        let _ = app.update(Message::EvenOutStreams(false));
        assert!(!app.home.streaming.surfaces.even_out());

        let mut saved = app.edited_settings();
        saved.even_out_streams = true;
        app.apply_settings(saved);
        assert!(app.even_out_streams);
        assert!(app.home.streaming.surfaces.even_out());
    }

    #[test]
    fn streams_are_lowered_for_voices_only_once_that_is_switched_on() {
        let (mut app, _commands) = session_fixture();
        assert!(!app.home.streaming.surfaces.lower(), "off unless chosen");
        let _ = app.update(Message::LowerStreams(true));
        assert!(
            app.server().streaming.surfaces.lower(),
            "one switch for every server"
        );
        let saved = app.edited_settings();
        assert!(saved.lower_streams);
        let _ = app.update(Message::LowerStreams(false));
        assert!(!app.edited_settings().lower_streams);
        app.apply_settings(saved);
        assert!(app.home.streaming.surfaces.lower());
    }

    #[test]
    fn a_stream_is_evened_out_by_its_own_button() {
        let (mut app, _commands) = session_fixture();
        let id = app.active.unwrap();
        for (slot, stream) in ["a", "b"].into_iter().enumerate() {
            let _ = app.update(Message::Backend(id, stream_event(stream, 2, slot, true)));
        }
        let evened = |app: &App| {
            let streaming = &app.server().streaming;
            [0, 1].map(|slot| streaming.surfaces.get(slot).even_out())
        };
        let _ = app.update(Message::ToggleStreamEvenOut("b".into()));
        assert_eq!(evened(&app), [false, true]);
        assert!(app.server().streaming.evened("b"));
        assert!(
            !app.edited_settings().even_out_streams,
            "one stream's button leaves the setting"
        );

        // Settings loaded again without a change keep the stream's own choice.
        app.apply_settings(app.edited_settings());
        assert_eq!(evened(&app), [false, true]);

        // The setting puts every stream on it.
        let _ = app.update(Message::EvenOutStreams(true));
        assert_eq!(evened(&app), [true, true]);
        let _ = app.update(Message::ToggleStreamEvenOut("a".into()));
        assert_eq!(evened(&app), [false, true]);
        let _ = app.update(Message::EvenOutStreams(false));
        assert_eq!(evened(&app), [false, false]);
        assert!(!app.server().streaming.evened("a"));
    }

    #[test]
    fn a_muted_stream_starts_muted_the_next_time_its_streamer_shares() {
        let (mut app, _commands) = session_fixture();
        let id = app.active.unwrap();
        let _ = app.update(Message::Backend(id, watch_event(2, 900)));
        let _ = app.update(Message::StreamVolume("stream-2".into(), 60));
        let _ = app.update(Message::ToggleStreamMute("stream-2".into()));
        assert!(app.stream_muted.contains("uid-2"));
        assert!(app.edited_settings().stream_muted.contains("uid-2"));

        // A later session: Mara's stream starts muted, and unmuting goes back to her volume.
        let (mut later, _commands) = session_fixture();
        later.stream_volumes = app.stream_volumes.clone();
        later.stream_muted = app.stream_muted.clone();
        let id = later.active.unwrap();
        let _ = later.update(Message::Backend(id, watch_event(2, 901)));
        assert_eq!(later.server().streaming.volume("stream-2"), 0);
        assert!(later.server().streaming.surfaces.get(0).volume().abs() < 1e-6);
        let _ = later.update(Message::ToggleStreamMute("stream-2".into()));
        assert_eq!(later.server().streaming.volume("stream-2"), 60);
        assert!(later.stream_muted.is_empty());

        // Someone muted with no volume of their own comes back at 100%.
        let (mut plain, _commands) = session_fixture();
        plain.stream_muted.insert("uid-2".into());
        let id = plain.active.unwrap();
        let _ = plain.update(Message::Backend(id, watch_event(2, 902)));
        assert_eq!(plain.server().streaming.volume("stream-2"), 0);
        // Moving the volume unmutes, and that is remembered too.
        let _ = plain.update(Message::StreamVolume("stream-2".into(), 80));
        assert!(plain.stream_muted.is_empty());
        let _ = plain.update(Message::ToggleStreamMute("stream-2".into()));
        let _ = plain.update(Message::ToggleStreamMute("stream-2".into()));
        assert_eq!(plain.server().streaming.volume("stream-2"), 80);
    }

    #[test]
    fn changing_quality_or_audio_while_sharing_reaches_the_running_share() {
        let (mut app, mut commands) = session_fixture();
        let _ = app.update(Message::ShareFrameRate(24));
        assert!(
            commands.try_recv().is_err(),
            "nothing runs before going live"
        );
        share_running(&mut app);
        // The dialog shows the running share.
        app.server_mut().streaming.sharing.editing = Some(1);
        app.server_mut().streaming.sharing.audio = false;
        let _ = app.update(Message::ShareFrameRate(48));
        match commands.try_recv() {
            Ok(client::Command::ConfigureSharing(1, live)) => {
                assert_eq!(live.quality.frame_rate, 48);
                assert!(live.audio.is_none());
            }
            other => panic!("Unexpected command: {other:?}"),
        }
        let output = audio::DeviceChoice {
            id: "speakers".into(),
            name: "Speakers".into(),
        };
        let _ = app.update(Message::ShareAudioOutput(output.clone()));
        let _ = commands.try_recv();
        let _ = app.update(Message::ShareAudio(true));
        match commands.try_recv() {
            Ok(client::Command::ConfigureSharing(1, live)) => assert_eq!(live.audio, Some(output)),
            other => panic!("Unexpected command: {other:?}"),
        }
    }

    #[test]
    fn the_share_audio_button_reads_the_devices_again_or_says_why_it_cannot() {
        // Launched before any output was ready: the list has no default.
        let (mut app, mut commands) = session_fixture();
        share_running(&mut app);
        let no_device = |app: &App| {
            app.alerts.current().is_some_and(|alert| {
                alert.source == Source::StreamAudio && alert.detail == NO_SYSTEM_AUDIO_DEVICE
            })
        };
        let _ = app.update(Message::ShareSystemAudio(1, true));
        assert!(commands.try_recv().is_err(), "no device, nothing to send");
        assert!(no_device(&app));
        // Closed and pressed again, it says so again.
        let _ = app.update(Message::DismissAlert(app.alerts.current().unwrap().id));
        assert!(app.alerts.current().is_none());
        let _ = app.update(Message::ShareSystemAudio(1, true));
        assert!(no_device(&app));
        // The dialog's switch on the running share says the same and stays off.
        app.server_mut().streaming.sharing.editing = Some(1);
        let _ = app.update(Message::DismissAlert(app.alerts.current().unwrap().id));
        let _ = app.update(Message::ShareAudio(true));
        assert!(no_device(&app));
        assert!(!app.server().streaming.sharing.audio);
        while commands.try_recv().is_ok() {}

        // The headset is ready now; the button finds it without a trip to Settings.
        app.list_devices = || {
            let headset = audio::DeviceChoice {
                id: "headset".into(),
                name: "Headset".into(),
            };
            Ok(audio::Devices {
                outputs: vec![headset.clone()],
                output: Some(headset),
                ..Default::default()
            })
        };
        let _ = app.update(Message::ShareSystemAudio(1, true));
        match commands.try_recv() {
            Ok(client::Command::ConfigureSharing(1, live)) => {
                assert_eq!(
                    live.audio.map(|device| device.id).as_deref(),
                    Some("headset")
                );
            }
            other => panic!("Unexpected command: {other:?}"),
        }
        assert!(app.alerts.current().is_none(), "the old message is gone");
        assert!(
            app.server().streaming.sharing.audio,
            "the open dialog follows"
        );
        assert_eq!(
            app.devices.outputs.len(),
            1,
            "the share dialog lists it too"
        );

        // Turning it off needs no device.
        let _ = app.update(Message::ShareSystemAudio(1, false));
        assert!(matches!(
            commands.try_recv(),
            Ok(client::Command::ConfigureSharing(1, live)) if live.audio.is_none()
        ));
    }

    #[test]
    fn a_share_that_lost_its_sound_still_asks_for_it_whatever_else_changes() {
        let (mut app, mut commands) = session_fixture();
        share_running(&mut app);
        app.tab = Tab::Home;
        app.devices.output = Some(audio::DeviceChoice {
            id: "headset".into(),
            name: "Headset".into(),
        });
        let share = &mut app.server_mut().streaming.sharing.shares[0];
        (share.system_audio, share.sound_lost) = (false, true);
        let _ = app.update(Message::OpenShare(Some(1)));
        while commands.try_recv().is_ok() {}
        assert!(app.server().streaming.sharing.audio, "it is on, not off");
        let _ = app.update(Message::ShareFrameRate(48));
        match commands.try_recv() {
            Ok(client::Command::ConfigureSharing(1, live)) => assert!(live.audio.is_some()),
            other => panic!("Unexpected command: {other:?}"),
        }
    }

    #[test]
    fn several_streams_are_watched_focused_and_stopped_one_at_a_time() {
        let (mut app, mut commands) = session_fixture();
        let id = app.active.unwrap();
        let session = id;
        for (slot, id) in ["a", "b"].into_iter().enumerate() {
            let _ = app.update(Message::Backend(
                session,
                client::Event::Streaming(streaming::Event::State {
                    generation: 900 + slot as u64,
                    slot,
                    stream: streaming::StreamInfo {
                        id: id.into(),
                        publisher: 2 + slot as u16,
                        name: id.into(),
                        viewers: 1,
                        has_audio: true,
                        server_relayed: false,
                    },
                    phase: streaming::Phase::Receiving,
                    detail: String::new(),
                }),
            ));
        }
        assert_eq!(app.server().streaming.watching.len(), 2);
        assert_eq!(app.server().streaming.stage().unwrap().stream.id, "a");
        let _ = app.update(Message::FocusStream("missing".into()));
        assert_eq!(app.server().streaming.stage().unwrap().stream.id, "a");
        let _ = app.update(Message::FocusStream("b".into()));
        assert_eq!(app.server().streaming.stage().unwrap().stream.id, "b");
        let _ = app.update(Message::StreamVolume("b".into(), 30));
        assert_eq!(app.server().streaming.volume("b"), 30);
        assert_eq!(
            app.server().streaming.volume("a"),
            100,
            "the other keeps its own"
        );
        assert!((app.server().streaming.surfaces.get(1).volume() - 0.3).abs() < 1e-6);
        let _ = app.update(Message::StopWatching(Some("b".into())));
        assert!(matches!(
            commands.try_recv(),
            Ok(client::Command::StopWatching(Some(id))) if id == "b"
        ));
        assert_eq!(app.server().streaming.stage().unwrap().stream.id, "a");
        let _ = app.update(Message::ToggleStreamStats);
        assert!(app.server().streaming.show_stats);
    }

    #[test]
    fn setup_runs_again_over_saved_settings_and_cancel_restores_them() {
        let (mut app, root) = saved_fixture("redo");
        let _ = app.update(Message::RedoSetup);
        assert_eq!(app.onboarding, Some(onboarding::Step::Username));
        assert_eq!(app.nickname, "Alex", "Setup starts from what was saved");
        assert_eq!(app.address, "one.example");
        let _ = app.update(Message::Nickname("Blake".into()));
        let _ = app.update(Message::CancelSetup);
        assert!(app.onboarding.is_none());
        assert_eq!(app.nickname, "Alex");
        let _ = app.update(Message::RedoSetup);
        let _ = app.update(Message::Nickname("Blake".into()));
        let _ = app.update(Message::SetupNext);
        let _ = app.update(Message::Address("two.example".into()));
        for _ in 0..5 {
            let _ = app.update(Message::SetupNext);
        }
        assert!(app.onboarding.is_none() && !app.redoing_setup);
        let saved = settings::load(&root.join("settings.json"))
            .unwrap()
            .unwrap();
        assert_eq!(saved.nickname, "Blake");
        assert_eq!(
            saved
                .servers
                .iter()
                .map(|server| server.address.as_str())
                .collect::<Vec<_>>(),
            ["two.example", "one.example"],
            "A new address joins the list instead of replacing it"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn the_install_offer_can_be_declined_for_good() {
        let (mut app, root) = saved_fixture("install");
        app.install_offer = Some(install::Offer {
            from: "/tmp/Flexspeak.exe".into(),
            to: "/tmp/installed/Flexspeak.exe".into(),
        });
        app.install_prompt = true;
        let _ = app.update(Message::DeclineInstall(false));
        assert!(!app.install_prompt);
        assert!(!app.saved.as_ref().unwrap().skip_install_prompt);
        app.install_prompt = true;
        let _ = app.update(Message::DeclineInstall(true));
        let saved = settings::load(&root.join("settings.json"))
            .unwrap()
            .unwrap();
        assert!(saved.skip_install_prompt);
        let _ = app.update(Message::Installed(Err("Disk full".into())));
        assert!(!app.installing);
        assert_eq!(app.alerts.current().unwrap().source, Source::Install);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn the_eye_toggles_between_every_channel_and_your_own() {
        let mut app = App::with_devices(audio::Devices::default(), None);
        assert!(
            app.subscribe_all.load(Ordering::Relaxed),
            "TeamSpeak's default"
        );
        let _ = app.update(Message::ToggleSubscribeAll);
        assert!(!app.subscribe_all.load(Ordering::Relaxed));
        let _ = app.update(Message::ToggleSubscribeAll);
        assert!(app.subscribe_all.load(Ordering::Relaxed));
    }

    #[test]
    fn unified_home_drives_streaming_and_statistics_keep_peer_details() {
        let mut app = App::with_devices(audio::Devices::default(), None);
        let _ = app.update(Message::ShowTab(Tab::Home));
        assert!(app.server().streaming.visible.load(Ordering::Relaxed));
        assert!(app.channel_health_visible.load(Ordering::Relaxed));
        let _ = app.update(Message::ShowTab(Tab::Statistics));
        assert!(app.server().streaming.visible.load(Ordering::Relaxed));
        assert!(app.channel_health_visible.load(Ordering::Relaxed));
        let _ = app.update(Message::ShowTab(Tab::Monster));
        assert!(app.server().streaming.visible.load(Ordering::Relaxed));
        assert!(app.channel_health_visible.load(Ordering::Relaxed));
        // Settings floats over the page, so it leaves what that page shows running.
        let _ = app.update(Message::OpenSettings(SettingsPage::Audio));
        assert!(app.channel_health_visible.load(Ordering::Relaxed));
        let _ = app.update(Message::CloseSettings);
        assert_eq!(app.settings_page, None);
        app.begin_setup();
        let _ = app.update(Message::ShowTab(Tab::Home));
        assert!(!app.server().streaming.visible.load(Ordering::Relaxed));
        assert!(!app.channel_health_visible.load(Ordering::Relaxed));
    }

    #[test]
    fn a_dropped_server_is_named_and_cleared_by_connecting_there_again() {
        let mut app = App::with_devices(audio::Devices::default(), None);
        app.address = "ts.example.org".into();
        let (id, _commands) = connection(&mut app);
        app.session_mut(id).unwrap().connected = true;
        let _ = app.update(Message::Backend(
            id,
            client::Event::Stopped(Some((Source::Connection, "Kicked: Take a break".into()))),
        ));
        let alert = app.alerts.current().unwrap();
        assert_eq!(alert.source, Source::Dropped);
        assert_eq!(alert.heading(), "Disconnected from ts.example.org");
        assert_eq!(alert.address.as_deref(), Some("ts.example.org"));
        // A device problem the last server reported closes with it.
        app.alerts.raise(Source::AudioFallback, "Speakers stand in");
        let (other, _more) = connection(&mut app);
        let _ = app.update(Message::Backend(other, client::Event::Stopped(None)));
        assert!(
            app.alerts
                .visible()
                .iter()
                .all(|alert| alert.source != Source::AudioFallback)
        );
        // Coming back clears why it ended.
        let (again, _commands) = connection(&mut app);
        let _ = app.update(Message::Backend(
            again,
            client::Event::Connected(String::new()),
        ));
        assert!(app.alerts.current().is_none());
    }

    #[test]
    fn a_device_problem_never_ends_the_connection() {
        let mut app = App::with_devices(audio::Devices::default(), None);
        let (id, _commands) = connection(&mut app);
        let _ = app.update(Message::Backend(
            id,
            client::Event::Warning {
                source: Source::AudioFallback,
                detail: "Headphones are gone".into(),
            },
        ));
        assert_eq!(app.alerts.current().unwrap().source, Source::AudioFallback);
        assert!(app.session(id).is_some());
        let _ = app.update(Message::Backend(
            id,
            client::Event::Recovered(Source::AudioFallback),
        ));
        assert!(app.alerts.current().is_none());
    }

    #[test]
    fn lists_read_as_sentences() {
        let words = |items: &[&str]| -> Vec<String> {
            items.iter().map(|item| (*item).to_owned()).collect()
        };
        assert_eq!(spoken_list(&words(&["mute"])), "mute");
        assert_eq!(spoken_list(&words(&["mute", "deafen"])), "mute and deafen");
        assert_eq!(
            spoken_list(&words(&["mute", "deafen", "push-to-talk"])),
            "mute, deafen and push-to-talk"
        );
    }

    #[test]
    fn background_flooding_shows_in_the_footer_without_a_dialog() {
        let mut app = App::with_devices(audio::Devices::default(), None);
        let (id, _commands) = connection(&mut app);
        let _ = app.update(Message::Backend(id, client::Event::Limited));
        assert!(app.server().limited);
        assert!(app.alerts.current().is_none());
        let _ = app.update(Message::Backend(
            id,
            client::Event::Recovered(Source::Flood),
        ));
        assert!(!app.server().limited);
    }

    #[test]
    fn modal_dismissal_retry_and_recovery_follow_the_specific_operation() {
        let mut app = App::with_devices(audio::Devices::default(), None);
        let (id, _commands) = connection(&mut app);
        let warning = || {
            Message::Backend(
                id,
                client::Event::Warning {
                    source: Source::Flood,
                    detail: "Cooldown".into(),
                },
            )
        };
        let _ = app.update(warning());
        let _ = app.update(warning());
        assert_eq!(app.alerts.current().unwrap().reports, 2);
        let _ = app.update(Message::Backend(
            id,
            client::Event::Recovered(Source::Controls),
        ));
        assert_eq!(app.alerts.current().unwrap().source, Source::Flood);
        let _ = app.update(Message::DismissAlert(app.alerts.current().unwrap().id));
        let _ = app.update(warning());
        assert!(app.alerts.current().is_none());
        let _ = app.update(Message::Backend(
            id,
            client::Event::Recovered(Source::Flood),
        ));
        let _ = app.update(warning());
        assert_eq!(app.alerts.current().unwrap().reports, 1);
        let _ = app.update(Message::DismissAlert(app.alerts.current().unwrap().id));
        app.keybind_draft.toggle_mute = "Nonsense+Key".into();
        app.save_keybinds();
        assert_eq!(app.alerts.current().unwrap().source, Source::Shortcuts);
        let _ = app.update(Message::DismissAlert(app.alerts.current().unwrap().id));
        app.save_keybinds();
        assert_eq!(app.alerts.current().unwrap().source, Source::Shortcuts);
    }

    /// An app with a valid saved profile written to a temporary settings file.
    fn saved_app(name: &str) -> (App, PathBuf) {
        let root = std::env::temp_dir().join(format!(
            "flexspeak-{name}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let mut app = App::with_devices(audio::Devices::default(), None);
        let saved = settings::Settings {
            servers: vec![settings::Server::new("ts.example")],
            nickname: "Ada".into(),
            ..settings::Settings::default()
        };
        app.settings_path = Some(root.join("settings.json"));
        settings::save(app.settings_path.as_deref().unwrap(), &saved).unwrap();
        app.apply_settings(saved);
        (app, root)
    }

    fn on_disk(app: &App) -> settings::Settings {
        settings::load(app.settings_path.as_deref().unwrap())
            .unwrap()
            .unwrap()
    }

    #[test]
    fn settings_save_as_they_change_without_a_save_button() {
        let (mut app, root) = saved_app("save-on-change");
        let _ = app.update(Message::Transmission(transmission::Settings {
            mode: transmission::Mode::PushToTalk,
            ..app.transmission
        }));
        assert_eq!(
            on_disk(&app).transmission.mode,
            transmission::Mode::PushToTalk
        );
        // Sliders wait for Settings to close, or the app to quit, before writing the file.
        let _ = app.update(Message::PlaybackVolume(40));
        let _ = app.update(Message::SoundVolume(30));
        assert_ne!(on_disk(&app).playback_volume_percent, 40);
        let _ = app.update(Message::Close);
        let saved = on_disk(&app);
        assert_eq!(saved.playback_volume_percent, 40);
        assert_eq!(saved.sounds.volume, 30);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn the_nickname_saves_on_enter_and_an_empty_one_is_explained_under_its_field() {
        let (mut app, root) = saved_app("nickname");
        app.open_settings(SettingsPage::Server);
        let _ = app.update(Message::Nickname("  ".into()));
        let _ = app.update(Message::CommitNickname);
        assert_eq!(app.nickname_error.as_deref(), Some("Enter a nickname."));
        assert!(app.alerts.current().is_none(), "no corner notice for it");
        assert_eq!(on_disk(&app).nickname, "Ada");
        // Closing Settings brings the saved name back.
        app.close_settings();
        assert_eq!(
            (app.nickname.as_str(), app.nickname_error.as_deref()),
            ("Ada", None)
        );

        app.open_settings(SettingsPage::Server);
        let _ = app.update(Message::Nickname("Grace".into()));
        let _ = app.update(Message::CommitNickname);
        assert_eq!(on_disk(&app).nickname, "Grace");
        // An edit not yet committed is kept when Settings closes, too.
        let _ = app.update(Message::Nickname("Hopper".into()));
        app.close_settings();
        assert_eq!(on_disk(&app).nickname, "Hopper");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn connecting_keeps_an_edited_nickname() {
        let (mut app, root) = saved_app("nickname-connect");
        let _ = app.update(Message::Nickname("Grace".into()));
        let _ = app.update(Message::Connect(0));
        assert_eq!(app.nickname, "Grace");
        assert_eq!(on_disk(&app).nickname, "Grace");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn footer_health_only_reports_live_channel_metrics_and_marks_paused_sampling() {
        let mut app = App::with_devices(audio::Devices::default(), None);
        app.server_mut().state.current = Some(client::Channel::default());
        app.server_mut().connection_usage = usage::ConnectionUsage {
            packet_loss_in: Some(6.0),
            packet_loss_out: Some(0.0),
            ping_ms: Some(23.0),
            ping_deviation_ms: Some(5.0),
            ..Default::default()
        };
        assert_eq!(app.connection_status().1, "Offline");
        app.server_mut().connected = true;
        // A problem shows once it has held, as readings arriving each second make it do.
        let reading = app.server().connection_usage.health();
        let start = Instant::now();
        app.server_mut().connection_health.update(reading, start);
        assert_eq!(app.connection_status().0, usage::Health::Good);
        app.server_mut()
            .connection_health
            .update(reading, start + usage::HEALTH_HOLD);
        let (health, label, details) = app.connection_status();
        assert_eq!(health, usage::Health::Poor);
        assert_eq!(label, "Poor");
        assert_eq!(details, "Incoming packet loss: 6.0%");
        app.loopback = true;
        assert_eq!(app.connection_status().1, "Local test");
        app.server_mut().stopping = true;
        assert_eq!(app.connection_status().1, "Stopping");
    }

    fn peer_sample(loss: f32, now: Instant) -> usage::ServerUsage {
        let data = serde_json::from_value(serde_json::json!({
            "client_id": 11, "ping": [0, 23_000_000], "ping_deviation": [0, 11_200_000],
            "idle_time": [60, 0], "server_to_client_packetloss_total": loss,
            "client_to_server_packetloss_speech": 0.0, "client_to_server_packetloss_keepalive": 0.0,
            "client_to_server_packetloss_control": 0.0, "client_to_server_packetloss_total": 0.0
        }))
        .unwrap();
        usage::ServerUsage::new(&data, now)
    }

    fn health_test_state() -> client::Snapshot {
        let mut state = client::Snapshot {
            channels: [1, 2]
                .into_iter()
                .map(|id| client::Channel {
                    id,
                    members: vec![client::Member {
                        id: id as u16 + 10,
                        uid: String::new(),
                        name: format!("Client {id}"),
                        is_self: false,
                        mic_muted: true,
                        sound_muted: false,
                        can_poke: None,
                        can_move: None,
                        ..Default::default()
                    }],
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        };
        state.current = Some(state.channels[0].clone());
        state
    }

    #[test]
    fn member_indicators_share_own_health_and_do_not_invent_remote_health() {
        let mut app = App::with_devices(audio::Devices::default(), None);
        app.server_mut().connected = true;
        app.server_mut().state = health_test_state();
        let now = Instant::now();
        let mut member = app.server().state.current.as_ref().unwrap().members[0].clone();
        app.server_mut()
            .client_usage
            .insert(member.id, Ok(peer_sample(0.02, now)));
        let (health, detail) = app.member_health(&member, true);
        assert_eq!(health, usage::Health::Fair);
        assert_eq!(detail, "Incoming packet loss: 2.0%");
        let (health, detail) = app.member_health(&member, false);
        assert_eq!(health, usage::Health::Unknown);
        assert!(detail.contains("current channel"));
        app.server_mut()
            .client_usage
            .insert(member.id, Err("Permission denied"));
        assert_eq!(
            app.member_health(&member, true),
            (usage::Health::Unknown, "Permission denied".into())
        );
        app.server_mut().client_usage.insert(
            member.id,
            Ok(peer_sample(0.0, now - std::time::Duration::from_secs(16))),
        );
        assert_eq!(app.member_health(&member, true).0, usage::Health::Unknown);
        member.is_self = true;
        app.server_mut().connection_usage = peer_sample(0.06, now).sample(now);
        let (health, _, detail) = app.connection_status();
        assert_eq!(app.member_health(&member, true), (health, detail));
    }

    #[test]
    fn collapsed_health_updates_without_expansion_and_expires_without_false_good() {
        let mut app = App::with_devices(audio::Devices::default(), None);
        let (id, _commands) = connection(&mut app);
        app.server_mut().connected = true;
        app.server_mut().state = health_test_state();
        let now = Instant::now();
        assert_eq!(app.client_quality(11, now).health(), usage::Health::Unknown);
        for (loss, health) in [
            (0.0, usage::Health::Good),
            (0.02, usage::Health::Fair),
            (0.06, usage::Health::Poor),
        ] {
            let _ = app.update(Message::Backend(
                id,
                client::Event::ClientUsage {
                    id: 11,
                    result: Ok(peer_sample(loss, now)),
                },
            ));
            assert_eq!(app.server().expanded_client, None);
            assert_eq!(app.client_quality(11, now).health(), health);
        }
        let _ = app.update(Message::ToggleClient(11));
        assert_eq!(app.server().expanded_client, Some(11));
        let _ = app.update(Message::ToggleClient(11));
        assert_eq!(app.server().expanded_client, None);
        assert_eq!(app.client_quality(11, now).health(), usage::Health::Poor);
        assert_eq!(
            app.client_quality(11, now + std::time::Duration::from_secs(16))
                .health(),
            usage::Health::Unknown
        );
        let _ = app.update(Message::Backend(
            id,
            client::Event::ClientUsage {
                id: 11,
                result: Err("Denied"),
            },
        ));
        assert_eq!(app.client_quality(11, now).health(), usage::Health::Unknown);
        let _ = app.update(Message::ShowTab(Tab::Statistics));
        assert!(app.channel_health_visible.load(Ordering::Relaxed));
        let _ = app.update(Message::ShowTab(Tab::Home));
        assert!(app.channel_health_visible.load(Ordering::Relaxed));
    }

    #[test]
    fn client_health_cache_is_scoped_to_current_members_and_clears_on_channel_moves() {
        let mut app = App::with_devices(audio::Devices::default(), None);
        let (session, _commands) = connection(&mut app);
        app.server_mut().connected = true;
        let mut state = health_test_state();
        app.server_mut().state = state.clone();
        let now = Instant::now();
        for id in [12, 99] {
            let _ = app.update(Message::ToggleClient(id));
            let _ = app.update(Message::Backend(
                session,
                client::Event::ClientUsage {
                    id,
                    result: Ok(peer_sample(0.0, now)),
                },
            ));
        }
        assert!(app.server().client_usage.is_empty());
        assert_eq!(app.server().expanded_client, None);
        let _ = app.update(Message::Backend(
            session,
            client::Event::ClientUsage {
                id: 11,
                result: Ok(peer_sample(0.0, now)),
            },
        ));
        let _ = app.update(Message::ToggleClient(11));
        let peer = state.channels[0].members.pop().unwrap();
        state.channels[1].members.push(peer);
        state.current = Some(state.channels[0].clone());
        let _ = app.update(Message::Backend(
            session,
            client::Event::State(state.clone()),
        ));
        assert!(app.server().client_usage.is_empty());
        assert_eq!(app.server().expanded_client, None);
        state.current = Some(state.channels[1].clone());
        let _ = app.update(Message::Backend(
            session,
            client::Event::State(state.clone()),
        ));
        let _ = app.update(Message::ToggleClient(12));
        let _ = app.update(Message::Backend(
            session,
            client::Event::ClientUsage {
                id: 12,
                result: Ok(peer_sample(0.0, now)),
            },
        ));
        assert_eq!(app.server().expanded_client, Some(12));
        state.current = Some(state.channels[0].clone());
        let _ = app.update(Message::Backend(session, client::Event::State(state)));
        assert!(app.server().client_usage.is_empty());
        assert_eq!(app.server().expanded_client, None);
        let _ = app.update(Message::Backend(
            session,
            client::Event::ClientUsage {
                id: 12,
                result: Err("Late response"),
            },
        ));
        assert!(app.server().client_usage.is_empty());
    }

    #[test]
    fn joining_blocks_known_denials_and_lets_the_server_check_unknown_access() {
        let mut app = App::with_devices(audio::Devices::default(), None);
        let (sender, mut commands) = mpsc::channel(16);
        live(&mut app, sender);
        app.server_mut().connected = true;
        app.server_mut().channel_password = "channel secret".into();
        app.server_mut().state.channels = [
            client::JoinAccess::Allowed,
            client::JoinAccess::Denied,
            client::JoinAccess::Unknown,
            client::JoinAccess::UnsupportedCodec,
        ]
        .into_iter()
        .enumerate()
        .map(|(index, join_access)| client::Channel {
            id: index as u64 + 1,
            join_access,
            ..client::Channel::default()
        })
        .collect();
        for id in [2, 4, 999] {
            let _ = app.update(Message::Join(id));
            assert!(commands.try_recv().is_err());
        }
        for id in [1, 3] {
            let _ = app.update(Message::Join(id));
            assert!(
                matches!(commands.try_recv(), Ok(client::Command::Join(sent_id, password)) if sent_id == id && password.is_empty())
            );
        }
        app.server_mut().state.current = Some(app.server().state.channels[0].clone());
        let _ = app.update(Message::Join(1));
        assert!(commands.try_recv().is_err());
        app.server_mut().state.current = None;
        app.server_mut().stopping = true;
        let _ = app.update(Message::Join(1));
        assert!(commands.try_recv().is_err());
        app.server_mut().stopping = false;
        app.server_mut().connected = false;
        let _ = app.update(Message::Join(1));
        assert!(commands.try_recv().is_err());
    }

    #[test]
    fn channel_password_is_prompted_on_join_and_cleared_after_submit_or_cancel() {
        let mut app = App::with_devices(audio::Devices::default(), None);
        let (sender, mut commands) = mpsc::channel(16);
        let id = live(&mut app, sender);
        app.server_mut().connected = true;
        app.server_mut().state.channels = vec![client::Channel {
            id: 2,
            has_password: true,
            join_access: client::JoinAccess::Unknown,
            ..client::Channel::default()
        }];
        let _ = app.update(Message::Join(2));
        assert_eq!(app.server().password_channel, Some(2));
        assert!(commands.try_recv().is_err());
        let _ = app.update(Message::ChannelPassword("secret".into()));
        let _ = app.update(Message::SubmitChannelPassword);
        assert!(
            matches!(commands.try_recv(), Ok(client::Command::Join(2, password)) if password == "secret")
        );
        assert!(
            app.server().password_channel.is_none() && app.server().channel_password.is_empty()
        );
        let _ = app.update(Message::Backend(
            id,
            client::Event::ChannelPasswordRequired(2),
        ));
        assert_eq!(app.server().password_channel, Some(2));
        assert!(app.server().password_error.is_some());
        let _ = app.update(Message::ChannelPassword("discard me".into()));
        let _ = app.update(Message::CancelChannelPassword);
        assert!(
            app.server().password_channel.is_none() && app.server().channel_password.is_empty()
        );
        assert!(commands.try_recv().is_err());
    }

    #[test]
    fn mute_and_deafen_toggles_preserve_state_and_ignore_inactive_sessions() {
        let mut app = App::with_devices(audio::Devices::default(), None);
        app.sound_cues = false;
        let (sender, mut commands) = mpsc::channel(16);
        live(&mut app, sender);
        let _ = app.update(Message::Shortcut(shortcuts::Action::Mute));
        assert!(commands.try_recv().is_err());
        app.server_mut().connected = true;
        let _ = app.update(Message::Shortcut(shortcuts::Action::Deafen));
        assert!(app.server().deafened && app.server().muted);
        assert!(matches!(
            commands.try_recv(),
            Ok(client::Command::Deafen(true))
        ));
        let _ = app.update(Message::Mute);
        assert!(!app.server().muted && app.server().deafened);
        assert_eq!(app.microphone_status(), "Muted (deafened)");
        assert!(matches!(
            commands.try_recv(),
            Ok(client::Command::Mute(false))
        ));
        let _ = app.update(Message::Mute);
        let _ = app.update(Message::Deafen);
        assert!(app.server().muted && !app.server().deafened);
        assert!(matches!(
            commands.try_recv(),
            Ok(client::Command::Mute(true))
        ));
        assert!(matches!(
            commands.try_recv(),
            Ok(client::Command::Deafen(false))
        ));
        app.server_mut().stopping = true;
        let _ = app.update(Message::Mute);
        let _ = app.update(Message::Deafen);
        assert!(app.server().muted && !app.server().deafened);
        assert!(commands.try_recv().is_err());
    }

    fn drank(app: &mut App, minutes_ago: i64) {
        let id = app.monster.cans.len() as i64 + 1;
        app.monster.cans.push(monster::Can {
            id,
            flavour: "original".into(),
            at: chrono::Utc::now().timestamp() - minutes_ago * 60,
            rarity: monster::Rarity::Common,
            seed: 0,
        });
        app.watch_caffeine();
    }

    #[test]
    fn the_low_caffeine_notice_comes_once_on_the_way_down_and_never_at_launch() {
        let tick = |app: &mut App| app.caffeine_tick(Instant::now());
        // Launched already under the mark: nothing to say.
        let mut app = App::with_devices(audio::Devices::default(), None);
        drank(&mut app, 6 * 60);
        assert_eq!(app.caffeine_low_at, None);
        assert!(tick(&mut app).is_empty() && !app.caffeine_low);

        // Above it, the fall is ahead, and nothing shows before its time.
        let mut app = App::with_devices(audio::Devices::default(), None);
        drank(&mut app, 60);
        let now = chrono::Utc::now().timestamp();
        assert!(app.caffeine_low_at.is_some_and(|at| at > now + 3600));
        assert!(tick(&mut app).is_empty());
        // Told too early (the clock was set back), it only works the time out again.
        let _ = app.update(Message::CaffeineLow);
        assert!(!app.caffeine_low && app.caffeine_low_at.is_some());

        // Its time has come: the notice, and a system one while the window is behind others.
        let mut app = App::with_devices(audio::Devices::default(), None);
        app.window_focused = false;
        drank(&mut app, 6 * 60);
        app.caffeine_low_at = Some(now - 1);
        assert!(matches!(tick(&mut app)[..], [Message::CaffeineLow]));
        let _ = app.update(Message::CaffeineLow);
        assert!(app.caffeine_low);
        assert_eq!(app.shown_toasts, ["Caffeine running dangerously low"]);
        assert!(tick(&mut app).is_empty(), "once");
        // A can puts it away, and sets the next fall.
        drank(&mut app, 0);
        assert!(!app.caffeine_low && app.caffeine_low_at.is_some());

        // Switched off, nothing is waited for and a notice still up goes.
        app.caffeine_low = true;
        let _ = app.update(Message::CaffeineOptions(settings::Caffeine {
            low_notice: false,
            ..app.caffeine
        }));
        assert!(!app.caffeine_low && app.caffeine_low_at.is_none());
        // A higher mark moves the fall earlier.
        let _ = app.update(Message::CaffeineOptions(settings::Caffeine::default()));
        let at_80 = app.caffeine_low_at.unwrap();
        let _ = app.update(Message::CaffeineOptions(settings::Caffeine {
            low_mg: 120,
            ..app.caffeine
        }));
        assert!(app.caffeine_low_at.unwrap() < at_80);
        assert_eq!(app.edited_settings().caffeine.low_mg, 120);
    }

    #[test]
    fn caffeine_beside_a_name_is_yours_from_your_cans_and_theirs_from_the_server() {
        let mut app = App::with_devices(audio::Devices::default(), None);
        let now = chrono::Utc::now().timestamp();
        let member = |uid: &str, is_self| client::Member {
            uid: uid.into(),
            is_self,
            ..client::Member::default()
        };
        assert_eq!(app.caffeine_beside(&member("aa", true), now), None, "none");
        drank(&mut app, 60);
        assert!(app.caffeine_beside(&member("aa", true), now).unwrap() > 100.0);
        assert_eq!(app.caffeine_beside(&member("bb", false), now), None);
        app.levels.set("bb", vec![now - 3600, now - 3600]);
        assert!(app.caffeine_beside(&member("bb", false), now).unwrap() > 200.0);
        // Long gone reads as nothing, not as 0 mg.
        app.levels.set("cc", vec![now - 39 * 3600]);
        assert_eq!(app.caffeine_beside(&member("cc", false), now), None);
        let _ = app.update(Message::CaffeineOptions(settings::Caffeine {
            beside_names: false,
            ..app.caffeine
        }));
        assert_eq!(app.caffeine_beside(&member("aa", true), now), None);
        assert_eq!(app.caffeine_beside(&member("bb", false), now), None);
    }

    #[test]
    fn failed_control_delivery_does_not_report_a_false_mute_state() {
        let mut app = App::with_devices(audio::Devices::default(), None);
        let (sender, _commands) = mpsc::channel(1);
        sender.try_send(client::Command::Mute(true)).unwrap();
        live(&mut app, sender);
        app.server_mut().connected = true;
        let _ = app.update(Message::Mute);
        let _ = app.update(Message::Deafen);
        assert!(app.server().muted && !app.server().deafened);
        assert_eq!(app.alerts.current().unwrap().source, Source::Worker);
    }

    #[test]
    fn volume_and_portable_settings_do_not_change_microphone_state() {
        let mut app = App::with_devices(audio::Devices::default(), None);
        app.server_mut().connected = true;
        app.server_mut().muted = false;
        let worker_volume = app.playback_volume.clone();
        let _ = app.update(Message::PlaybackVolume(0));
        assert_eq!(worker_volume.percent(), 0);
        assert!(!app.server().muted && !app.server().deafened);
        assert_eq!(app.edited_settings().playback_volume_percent, 0);
        app.server_mut().connected = false;
        app.password = "old-server-password".into();
        app.server_mut().channel_password = "old-channel-password".into();
        app.apply_settings(settings::Settings {
            servers: vec![settings::Server::new("voice.example:9987")],
            nickname: "Portable name".into(),
            playback_volume_percent: 42,
            ..settings::Settings::default()
        });
        assert_eq!(app.address, "voice.example:9987");
        assert_eq!(app.nickname, "Portable name");
        assert_eq!(worker_volume.percent(), 42);
        assert!(app.password.is_empty());
    }

    #[test]
    fn processing_settings_are_saved_and_reach_the_devices_of_an_active_session() {
        let mut app = App::with_devices(audio::Devices::default(), None);
        let chosen = audio_processing::Settings {
            noise_suppression: true,
            automatic_gain: true,
            echo_cancellation: true,
            ..crate::audio_processing::Settings::default()
        };
        let _ = app.update(Message::AudioProcessing(chosen));
        assert_eq!(
            app.audio_processing,
            if audio_processing::AVAILABLE {
                chosen
            } else {
                audio_processing::Settings::default()
            }
        );
        app.apply_settings(settings::Settings {
            audio_processing: chosen,
            ..settings::Settings::default()
        });
        assert_eq!(app.edited_settings().audio_processing, chosen);
        // Another suppressor can be chosen beside effects this computer can't run.
        let strong = chosen.with_suppression(audio_processing::Suppression::Strong);
        let _ = app.update(Message::AudioProcessing(strong));
        assert_eq!(app.audio_processing, strong);
        let (sender, _commands) = mpsc::channel(1);
        live(&mut app, sender);
        app.server_mut().muted = true;
        app.server_mut().deafened = true;
        let device = audio::DeviceChoice {
            id: "speakers".into(),
            name: "Speakers".into(),
        };
        app.input = Some(device.clone());
        app.output = Some(device);
        let _ = app.update(Message::AudioProcessing(
            audio_processing::Settings::default(),
        ));
        assert_eq!(app.audio_processing, audio_processing::Settings::default());
        assert_eq!(
            app.hub.pending_retune().map(|retune| retune.processing),
            Some(audio_processing::Settings::default()),
            "the open devices take the change"
        );
        assert!(app.server().muted && app.server().deafened);
    }

    #[test]
    fn transmission_ui_preserves_safety_gates_and_requires_a_ptt_binding() {
        let mut app = App::with_devices(audio::Devices::default(), None);
        let settings = transmission::Settings {
            mode: transmission::Mode::PushToTalk,
            ptt_release_ms: 75,
            voice_threshold_db: -35,
        };
        let _ = app.update(Message::Transmission(settings));
        assert_eq!(app.edited_settings().transmission, settings);
        let _ = app.start(false);
        assert!(app.server().session.is_none());
        assert_eq!(app.alerts.current().unwrap().source, Source::Shortcuts);
        app.ptt.store(false, Ordering::Release);
        let _ = app.update(Message::Shortcut(shortcuts::Action::PushToTalk(true)));
        assert!(
            !app.ptt.load(Ordering::Acquire),
            "Delayed UI messages must not reopen a released key"
        );
        let (sender, _commands) = mpsc::channel(1);
        let id = live(&mut app, sender);
        app.server_mut().connected = true;
        app.server_mut().muted = false;
        assert_eq!(app.microphone_status(), "Waiting for push-to-talk");
        app.server_mut().transmitting = true;
        assert_eq!(app.microphone_status(), "Transmitting");
        let _ = app.update(Message::Backend(id, client::Event::Transmitting(false)));
        assert_eq!(app.microphone_status(), "Waiting for push-to-talk");
        app.server_mut().muted = true;
        assert_eq!(app.microphone_status(), "Muted");
        // The mode can change during a session too.
        let _ = app.update(Message::Transmission(transmission::Settings::default()));
        assert_eq!(app.transmission, transmission::Settings::default());
    }

    #[test]
    fn microphone_status_and_meter_reflect_effective_capture_state() {
        let mut app = App::with_devices(audio::Devices::default(), None);
        let (id, _commands) = connection(&mut app);
        let meter = |app: &App| app.microphone_meter_level(app.microphone_open_anywhere());
        app.level = 0.25; // A queued meter event must not show activity after capture stops.
        assert_eq!(app.microphone_status(), "Inactive");
        assert_eq!(app.microphone_icon(), Icon::MicOff);
        assert_eq!(meter(&app), 0.0);
        assert_eq!(app.playback_icon(), Icon::Headphones);
        app.server_mut().connected = true;
        assert_eq!(app.microphone_status(), "Muted");
        assert_eq!(app.microphone_icon(), Icon::MicOff);
        assert_eq!(meter(&app), 0.0);
        app.server_mut().muted = false;
        app.server_mut().state.silenced = true;
        assert_eq!(app.microphone_status(), "Blocked by server");
        assert_eq!(app.microphone_icon(), Icon::MicOff);
        assert_eq!(meter(&app), 0.0);
        app.server_mut().state.silenced = false;
        assert_eq!(app.microphone_status(), "Unmuted");
        assert_eq!(app.microphone_icon(), Icon::Mic);
        assert_eq!(meter(&app), 0.5);
        app.server_mut().deafened = true;
        assert_eq!(app.microphone_status(), "Muted (deafened)");
        assert_eq!(app.microphone_icon(), Icon::MicOff);
        assert_eq!(meter(&app), 0.0);
        assert_eq!(app.playback_icon(), Icon::HeadphoneOff);
        app.loopback = true;
        assert_eq!(app.microphone_status(), "Local test only");
        assert_eq!(app.microphone_icon(), Icon::Mic);
        assert_eq!(meter(&app), 0.5);
        app.server_mut().stopping = true;
        assert_eq!(app.microphone_status(), "Inactive");
        assert_eq!(app.microphone_icon(), Icon::MicOff);
        assert_eq!(meter(&app), 0.0);
        let _ = app.update(Message::Backend(id, client::Event::Stopped(None)));
        assert_eq!(app.microphone_status(), "Inactive");
        assert_eq!(meter(&app), 0.0);
    }

    /// Connected as "Me" (uid `ab01ff10`), with the collection on this computer.
    pub(super) fn collecting(linked: bool) -> (App, mpsc::Receiver<client::Command>) {
        use base64::{Engine, engine::general_purpose::STANDARD};
        let (mut app, commands) = session_fixture();
        for channel in &mut app.server_mut().state.channels {
            for member in &mut channel.members {
                if member.is_self {
                    member.uid = "ab01ff10".into();
                }
            }
        }
        app.monster.open(None);
        app.monster.me = Some(monster::api::Me {
            id: 1,
            name: "me".into(),
            needs_name: false,
            email: "me@example.com".into(),
            hidden: false,
            imported: true,
            identities: if linked {
                vec![monster::api::LinkedIdentity {
                    uid: STANDARD.encode([0xab_u8, 0x01, 0xff, 0x10]),
                    source: "Flexspeak".into(),
                    linked_at: 0,
                }]
            } else {
                Vec::new()
            },
        });
        (app, commands)
    }

    /// The lines sent to a channel since the last look.
    fn told(commands: &mut mpsc::Receiver<client::Command>) -> Vec<String> {
        std::iter::from_fn(|| commands.try_recv().ok())
            .filter_map(|command| match command {
                // Never server chat, whatever the rarity: most people may not write there.
                // And nothing waits on it, since the chat didn't send it.
                client::Command::Chat(client::ChatTarget::Channel, text, None) => Some(text),
                client::Command::Chat(..) => panic!("told in the wrong place"),
                _ => None,
            })
            .collect()
    }

    /// Runs what is being opened to its end, beat by beat, as the clock does.
    fn see_it_open(app: &mut App) {
        for _ in 0..10 {
            let _ = app.update(Message::MonsterRevealTick);
        }
        assert!(app.monster.reveal.is_none());
    }

    #[test]
    fn an_opened_card_is_told_in_your_channel_once_it_is_open() {
        let (mut app, mut commands) = collecting(true);
        app.tab = Tab::Monster;
        let _ = app.update(Message::MonsterAdd(0));
        let card = app.monster.cans.last().unwrap().unboxed();
        // Nothing before the end: it would give the card away to everyone but you.
        while app.monster.reveal.is_some() {
            assert_eq!(told(&mut commands), [""; 0]);
            assert!(app.server().unboxed.is_empty());
            let _ = app.update(Message::MonsterRevealTick);
        }
        let lines = told(&mut commands);
        assert_eq!(lines.len(), 1);
        assert_eq!(monster::Unboxed::parse(&lines[0]), Some(card));
        // Your own row lights up at once, and only once is it told.
        assert!(app.server().unboxed.contains_key(&1));
        see_it_open(&mut app);
        assert_eq!(told(&mut commands), [""; 0]);
    }

    #[test]
    fn skipping_goes_to_the_card_and_then_to_the_end_and_tells_it_once() {
        let (mut app, mut commands) = collecting(true);
        app.tab = Tab::Monster;
        let _ = app.update(Message::MonsterAdd(0));
        let _ = app.update(Message::MonsterRevealSkip);
        let beat = app.monster.reveal.as_ref().map(|reveal| reveal.beat);
        assert_eq!(beat, Some(monster::Beat::Card));
        assert_eq!(told(&mut commands), [""; 0]);
        let _ = app.update(Message::MonsterRevealSkip);
        assert!(app.monster.reveal.is_none());
        assert_eq!(told(&mut commands).len(), 1);
        // One press too many does nothing.
        let _ = app.update(Message::MonsterRevealSkip);
        assert_eq!(told(&mut commands), [""; 0]);
    }

    #[test]
    fn leaving_a_card_half_open_finishes_it_and_tells_it_once() {
        type Leave = fn(&mut App);
        let ways: [(&str, Leave); 6] = [
            ("another page", |app| {
                let _ = app.update(Message::ShowTab(Tab::Home));
            }),
            ("another part of the page", |app| {
                let _ = app.update(Message::MonsterShow(monster::Section::Leaderboard));
            }),
            ("another flavour's page", |app| {
                let _ = app.update(Message::MonsterShow(monster::Section::Flavour(5)));
            }),
            ("Settings", |app| {
                let _ = app.update(Message::OpenSettings(SettingsPage::Audio));
            }),
            ("the window put away", |app| {
                app.ui.unseen = true;
                let _ = app.update(Message::UsageTick);
            }),
            ("the can gone from the collection", |app| {
                app.monster.cans.clear();
                let _ = app.update(Message::UsageTick);
            }),
        ];
        for (way, leave) in ways {
            // While the can tells its clues, holds still and opens, and with the card out.
            for beats in 0..monster::Beat::ALL.len() {
                let (mut app, mut commands) = collecting(true);
                app.tab = Tab::Monster;
                let _ = app.update(Message::MonsterAdd(0));
                for _ in 0..beats {
                    let _ = app.update(Message::MonsterRevealTick);
                }
                assert!(app.monster.reveal.is_some(), "{way} after {beats}");
                assert_eq!(told(&mut commands), [""; 0], "{way} after {beats}");
                leave(&mut app);
                assert!(app.monster.reveal.is_none(), "{way} after {beats}");
                assert!(app.reveal_sound.is_none(), "{way} after {beats}");
                assert_eq!(told(&mut commands).len(), 1, "{way} after {beats}");
                // Coming back starts nothing and tells nothing.
                app.ui.unseen = false;
                app.close_settings();
                let _ = app.update(Message::ShowTab(Tab::Monster));
                let _ = app.update(Message::MonsterShow(monster::Section::Overview));
                see_it_open(&mut app);
                assert_eq!(told(&mut commands), [""; 0], "{way} after {beats}");
            }
        }
    }

    /// Signed in to a collection server, which answers when the test says so.
    fn collecting_online() -> (App, mpsc::Receiver<client::Command>) {
        let (mut app, commands) = collecting(true);
        app.monster.server = Some("https://collection.example.com".into());
        app.monster.session = Some("s1".into());
        app.monster.session_read = true;
        (app, commands)
    }

    /// The server's answer to a can added, as number `id`.
    fn added(id: i64) -> Message {
        Message::MonsterAnswer(monster::Answer::Added(Ok(monster::api::Can {
            id,
            flavour: "khaotic".into(),
            at: id,
            rarity: monster::Rarity::Rare,
            seed: 5,
            legacy: false,
        })))
    }

    #[test]
    fn a_card_that_comes_while_you_are_elsewhere_is_told_at_once() {
        let (mut app, mut commands) = collecting_online();
        app.tab = Tab::Monster;
        let _ = app.update(Message::MonsterAdd(0));
        assert_eq!(app.monster.sent.len(), 1, "on its way");
        let _ = app.update(Message::ShowTab(Tab::Home));
        assert_eq!(told(&mut commands), [""; 0]);
        let _ = app.update(added(9));
        assert!(app.monster.reveal.is_none(), "it would play to nobody");
        assert_eq!(told(&mut commands).len(), 1);
        // Back on the page, the card is there and nothing starts.
        let _ = app.update(Message::ShowTab(Tab::Monster));
        see_it_open(&mut app);
        assert_eq!(app.monster.featured().map(|can| can.id), Some(9));
        assert_eq!(told(&mut commands), [""; 0]);
    }

    #[test]
    fn a_can_that_comes_before_the_last_one_was_open_loses_neither() {
        let (mut app, mut commands) = collecting_online();
        app.tab = Tab::Monster;
        let _ = app.update(added(9));
        assert!(app.monster.reveal.is_some());
        let _ = app.update(added(10));
        let opening = app.monster.reveal.as_ref().map(|r| r.identity.clone());
        assert_eq!(opening.as_deref(), Some("can-10"));
        let first = told(&mut commands);
        assert_eq!(first.len(), 1, "the first is told as the second begins");
        assert_eq!(monster::Unboxed::parse(&first[0]).unwrap().number, 9);
        see_it_open(&mut app);
        let second = told(&mut commands);
        assert_eq!(second.len(), 1);
        assert_eq!(monster::Unboxed::parse(&second[0]).unwrap().number, 10);
    }

    #[test]
    fn without_animations_a_card_is_open_at_once() {
        let (mut app, mut commands) = collecting(true);
        app.tab = Tab::Monster;
        app.appearance.disable_animations = true;
        let _ = app.update(Message::MonsterAdd(0));
        assert!(app.monster.reveal.is_none());
        assert!(app.reveal_sound.is_some(), "heard all the same");
        assert_eq!(told(&mut commands).len(), 1);
    }

    #[test]
    fn watching_a_card_open_again_tells_nobody() {
        let (mut app, mut commands) = collecting(true);
        app.tab = Tab::Monster;
        let _ = app.update(Message::MonsterAdd(0));
        see_it_open(&mut app);
        assert_eq!(told(&mut commands).len(), 1);
        let identity = app.monster.cans[0].identity();
        app.ui.monster.viewing = Some(ui::monster::collection::Viewing {
            whose: None,
            at: 0,
            among: [identity.clone()].into(),
        });
        let _ = app.update(Message::MonsterReplay(identity.clone()));
        assert!(app.monster.reveal.is_some());
        assert!(app.ui.monster.viewing.is_none(), "the viewer makes way");
        assert_eq!(app.monster.hidden_can(), None, "you know it already");
        assert_eq!(app.monster.counted().len(), 1);
        see_it_open(&mut app);
        assert_eq!(told(&mut commands), [""; 0]);
        // Where the page shows another flavour there is no cabinet to open it in.
        let _ = app.update(Message::MonsterShow(monster::Section::Flavour(5)));
        let _ = app.update(Message::MonsterReplay(identity));
        assert!(app.monster.reveal.is_none());
    }

    #[test]
    fn a_card_stays_quiet_without_a_linked_identity() {
        let (mut app, mut commands) = collecting(false);
        app.tab = Tab::Monster;
        let _ = app.update(Message::MonsterAdd(0));
        see_it_open(&mut app);
        assert_eq!(told(&mut commands), [""; 0], "Not linked: nothing told");
    }

    #[test]
    fn a_card_line_lights_its_writer_until_it_is_over() {
        let (mut app, _commands) = session_fixture();
        let id = app.active.unwrap();
        let card = monster::Unboxed {
            rarity: monster::Rarity::Legendary,
            flavour: "Ultra Gold".into(),
            number: 487,
        };
        let line = chat::Incoming {
            scope: chat::Scope::Server,
            own: false,
            sender: 2,
            who: "uid-2".into(),
            uid: String::new(),
            channel: 1,
            from: "Mara".into(),
            peer: String::new(),
            text: card.announcement(),
        };
        let _ = app.update(Message::Backend(id, client::Event::Chat(line)));
        assert_eq!(
            app.server().unboxed.get(&2).map(|lit| &lit.card),
            Some(&card)
        );
        assert!(app.unbox_ticking);
        let _ = app.update(Message::UnboxTick);
        assert!(app.server().unboxed.contains_key(&2), "Still lit");
        app.server_mut().unboxed.get_mut(&2).unwrap().at -= std::time::Duration::from_secs(11);
        let _ = app.update(Message::UnboxTick);
        assert!(app.server().unboxed.is_empty());
        assert!(!app.unbox_ticking);
    }

    pub(super) fn chat_event(
        scope: chat::Scope,
        from: &str,
        text: &str,
        own: bool,
    ) -> client::Event {
        client::Event::Chat(chat::Incoming {
            scope,
            own,
            sender: 0,
            who: String::new(),
            uid: String::new(),
            channel: 1,
            from: from.into(),
            peer: "Mara".into(),
            text: text.into(),
        })
    }

    #[test]
    fn a_message_goes_where_the_box_points_and_links_are_marked_for_teamspeak() {
        let (mut app, mut commands) = session_fixture();
        let _ = app.update(Message::Chat(chat::Action::Send));
        assert!(commands.try_recv().is_err(), "Nothing to send yet");
        let _ = app.update(Message::Chat(chat::Action::Draft(
            " notes: https://example.org/vault ".into(),
        )));
        let _ = app.update(Message::Chat(chat::Action::Send));
        assert!(matches!(
            commands.try_recv(),
            Ok(client::Command::Chat(client::ChatTarget::Channel, text, Some(_)))
                if text == "notes: [URL]https://example.org/vault[/URL]"
        ));
        assert!(app.server().chat.draft.is_empty());
        // The server sends your own line back; only then does it show.
        assert!(app.server().chat.shown(chat::Layout::Tabs).is_empty());

        let _ = app.update(Message::Chat(chat::Action::Message(1)));
        assert_eq!(
            app.server().chat.target,
            chat::Scope::Channel,
            "You can't message yourself"
        );
        let _ = app.update(Message::Chat(chat::Action::Message(2)));
        assert_eq!(
            app.server().chat.target,
            chat::Scope::Private("uid-2".into())
        );
        let _ = app.update(Message::Chat(chat::Action::Draft("psst".into())));
        let _ = app.update(Message::Chat(chat::Action::Send));
        assert!(matches!(
            commands.try_recv(),
            Ok(client::Command::Chat(client::ChatTarget::Client(2), text, Some(_)))
                if text == "psst"
        ));
        // Once they've left there is nobody to send to, and the draft stays.
        let mut state = app.server().state.clone();
        state.channels[0].members.retain(|member| member.id != 2);
        let id = app.active.unwrap();
        let _ = app.update(Message::Backend(id, client::Event::State(state)));
        let _ = app.update(Message::Chat(chat::Action::Draft("still there?".into())));
        let _ = app.update(Message::Chat(chat::Action::Send));
        assert!(commands.try_recv().is_err());
        assert_eq!(app.server().chat.draft, "still there?");
        // Each tab keeps its own text: the server's box starts empty, and hers keeps it.
        let mara = chat::Scope::Private("uid-2".into());
        let _ = app.update(Message::Chat(chat::Action::Target(chat::Scope::Server)));
        assert!(app.server().chat.draft.is_empty());
        let _ = app.update(Message::Chat(chat::Action::Target(mara)));
        assert_eq!(app.server().chat.draft, "still there?");
        // One Feed has one box, and its text goes wherever it is pointed.
        let _ = app.update(Message::Chat(chat::Action::Layout(chat::Layout::Feed)));
        let _ = app.update(Message::Chat(chat::Action::Target(chat::Scope::Server)));
        let _ = app.update(Message::Chat(chat::Action::Send));
        assert!(matches!(
            commands.try_recv(),
            Ok(client::Command::Chat(client::ChatTarget::Server, text, Some(_)))
                if text == "still there?"
        ));
    }

    #[test]
    fn a_refusal_puts_back_the_message_it_names_and_no_other() {
        let (mut app, mut commands) = session_fixture();
        let id = app.active.unwrap();
        let mut send = |app: &mut App, text: &str| {
            let _ = app.update(Message::Chat(chat::Action::Draft(text.into())));
            let _ = app.update(Message::Chat(chat::Action::Send));
            match commands.try_recv() {
                Ok(client::Command::Chat(_, _, Some(number))) => number,
                _ => panic!("The message should have gone out with its number"),
            }
        };
        let first = send(&mut app, "meet at the gate");
        let second = send(&mut app, "bring potions");
        assert_ne!(first, second);
        // Refused, something the chat didn't send, such as a card told in the channel, takes
        // back neither.
        let _ = app.update(Message::Backend(
            id,
            client::Event::ChatRefused(None, "The server rejected it: flood".into()),
        ));
        assert!(app.server().chat.draft.is_empty());
        let _ = app.update(Message::Backend(
            id,
            client::Event::ChatRefused(Some(second), "The server denied it".into()),
        ));
        assert_eq!(app.server().chat.draft, "bring potions");
        assert_eq!(
            app.alerts.current().map(|alert| alert.source),
            Some(Source::Chat)
        );
        // The first is still on its way, and shows when the server sends it back.
        let _ = app.update(Message::Backend(
            id,
            chat_event(chat::Scope::Channel, "Me", "meet at the gate", true),
        ));
        let lines = app.server().chat.shown(chat::Layout::Tabs);
        assert_eq!(
            lines
                .iter()
                .map(|line| line.text.as_str())
                .collect::<Vec<_>>(),
            ["meet at the gate"]
        );
    }

    #[test]
    fn someone_the_tree_leaves_out_can_be_written_back_to() {
        let (mut app, mut commands) = session_fixture();
        let id = app.active.unwrap();
        let bot = chat::Scope::Private("uid-41".into());
        let _ = app.update(Message::Backend(
            id,
            client::Event::Chat(chat::Incoming {
                scope: bot.clone(),
                own: false,
                sender: 41,
                who: "uid-41".into(),
                uid: String::new(),
                channel: 1,
                from: "Rank Bot".into(),
                peer: "Rank Bot".into(),
                text: "You reached Veteran".into(),
            }),
        ));
        let line = app.server().chat.entries().last().unwrap().id;
        let _ = app.update(Message::Chat(chat::Action::MessageFrom(line)));
        assert_eq!(app.server().chat.target, bot);
        let _ = app.update(Message::Chat(chat::Action::Draft("!rank".into())));
        let _ = app.update(Message::Chat(chat::Action::Send));
        assert!(matches!(
            commands.try_recv(),
            Ok(client::Command::Chat(client::ChatTarget::Client(41), text, Some(_)))
                if text == "!rank"
        ));
        // Their poke is answered the same way.
        let _ = app.update(Message::Chat(chat::Action::Target(chat::Scope::Channel)));
        let _ = app.update(Message::Backend(
            id,
            client::Event::Poked {
                from: "Rank Bot".into(),
                key: "uid-41".into(),
                sender: 41,
                message: String::new(),
            },
        ));
        let _ = app.update(Message::ReplyPoke);
        assert_eq!(app.server().chat.target, bot);
        // Someone the tree shows has their number now: they have gone.
        let mut state = app.server().state.clone();
        state.channels[1].members.push(client::Member {
            id: 41,
            uid: "uid-50".into(),
            name: "Nora".into(),
            ..Default::default()
        });
        let _ = app.update(Message::Backend(id, client::Event::State(state)));
        let _ = app.update(Message::Chat(chat::Action::Draft("still there?".into())));
        let _ = app.update(Message::Chat(chat::Action::Send));
        assert!(commands.try_recv().is_err());
        assert_eq!(app.server().chat.draft, "still there?");
    }

    #[test]
    fn a_line_opens_a_chat_with_whoever_wrote_it_not_whoever_has_the_name() {
        let (mut app, _commands) = session_fixture();
        let id = app.active.unwrap();
        let said_by = |who: &str, from: &str, text: &str| match chat_event(
            chat::Scope::Channel,
            from,
            text,
            false,
        ) {
            client::Event::Chat(line) => client::Event::Chat(chat::Incoming {
                who: who.into(),
                ..line
            }),
            _ => unreachable!(),
        };
        let _ = app.update(Message::Backend(id, said_by("uid-2", "Mara", "gg")));
        let mara = app.server().chat.entries().last().unwrap().clone();
        assert_eq!(app.chat_sender(&mara).as_deref(), Some("uid-2"));
        let _ = app.update(Message::Chat(chat::Action::MessageFrom(mara.id)));
        assert_eq!(
            app.server().chat.target,
            chat::Scope::Private("uid-2".into())
        );
        // An earlier Theo, who has left: the Theo in the tree now is someone else.
        let _ = app.update(Message::Chat(chat::Action::Target(chat::Scope::Channel)));
        let _ = app.update(Message::Backend(id, said_by("uid-9", "Theo", "brb")));
        let theo = app.server().chat.entries().last().unwrap().clone();
        assert_eq!(app.chat_sender(&theo), None);
        let _ = app.update(Message::Chat(chat::Action::MessageFrom(theo.id)));
        assert_eq!(app.server().chat.target, chat::Scope::Channel);
    }

    #[test]
    fn the_servers_welcome_shows_once_in_its_conversation() {
        let (mut app, _commands) = session_fixture();
        let id = app.active.unwrap();
        let welcome = || client::Event::Welcome {
            server: "Zirkumflex".into(),
            lines: vec![
                "Welcome to [b]Zirkumflex[/b]".into(),
                "Maintenance on Sunday".into(),
            ],
        };
        let _ = app.update(Message::Backend(id, welcome()));
        // Back after a dropped connection, the server says it again.
        let _ = app.update(Message::Backend(id, welcome()));
        let _ = app.update(Message::Chat(chat::Action::Target(chat::Scope::Server)));
        let lines = app.server().chat.shown(chat::Layout::Tabs);
        assert_eq!(
            lines
                .iter()
                .map(|line| (line.kind, line.from.as_str(), line.text.as_str()))
                .collect::<Vec<_>>(),
            [
                (chat::Kind::Notice, "Zirkumflex", "Welcome to Zirkumflex"),
                (chat::Kind::Notice, "Zirkumflex", "Maintenance on Sunday"),
            ]
        );
        assert!(
            app.chat_sender(lines[0]).is_none(),
            "The server can't be written to"
        );
    }

    #[test]
    fn a_poke_reads_as_the_chat_shows_it() {
        let (mut app, _commands) = session_fixture();
        let id = app.active.unwrap();
        let _ = app.update(Message::Backend(
            id,
            client::Event::Poked {
                from: "Mara".into(),
                key: "uid-2".into(),
                sender: 2,
                message: "[b]raid[/b] at [URL=https://example.org/raid]the gate[/URL]".into(),
            },
        ));
        let words = "raid at the gate (https://example.org/raid)";
        assert_eq!(app.server().pokes[0].message, words);
        assert_eq!(app.server().chat.entries().last().unwrap().text, words);
    }

    #[test]
    fn up_in_the_empty_box_brings_back_your_last_message() {
        let (mut app, _commands) = session_fixture();
        let id = app.active.unwrap();
        let _ = app.update(Message::Chat(chat::Action::Recall));
        assert!(app.server().chat.draft.is_empty(), "Nothing said yet");
        let _ = app.update(Message::Backend(
            id,
            chat_event(chat::Scope::Channel, "Me", "brb 5", true),
        ));
        let _ = app.update(Message::Chat(chat::Action::Recall));
        assert_eq!(app.server().chat.draft, "brb 5");
        // Text being written isn't replaced.
        let _ = app.update(Message::Chat(chat::Action::Draft("back".into())));
        let _ = app.update(Message::Chat(chat::Action::Recall));
        assert_eq!(app.server().chat.draft, "back");
    }

    #[test]
    fn a_line_that_names_you_sounds_in_the_background_like_a_private_one() {
        let (mut app, _commands) = session_fixture();
        let id = app.active.unwrap();
        let mut state = app.server().state.clone();
        for channel in state.channels.iter_mut().chain(state.current.as_mut()) {
            for member in channel.members.iter_mut().filter(|member| member.is_self) {
                member.name = "Alex Moreau".into();
            }
        }
        let _ = app.update(Message::Backend(id, client::Event::State(state)));
        let _ = app.update(Message::WindowFocus(false));
        let _ = app.update(Message::Backend(
            id,
            chat_event(chat::Scope::Channel, "Theo", "anyone up for a raid?", false),
        ));
        assert!(!app.played_sounds.contains(&sounds::Sound::PrivateMessage));
        let _ = app.update(Message::Backend(
            id,
            chat_event(chat::Scope::Channel, "Theo", "alex, you in?", false),
        ));
        assert!(app.played_sounds.contains(&sounds::Sound::PrivateMessage));
        let chat = &app.server().chat;
        let marked: Vec<_> = chat.entries().filter(|entry| entry.mention).collect();
        assert_eq!(marked.len(), 1);
        assert_eq!(marked[0].text, "alex, you in?");
    }

    #[test]
    fn unread_counts_follow_what_the_chat_column_shows() {
        let (mut app, _commands) = session_fixture();
        let id = app.active.unwrap();
        let mara = chat::Scope::Private("uid-2".into());
        assert!(!app.chat_options.hidden);
        // Tabs is on the channel: its lines are read as they arrive, a private one is not.
        let _ = app.update(Message::Backend(
            id,
            chat_event(chat::Scope::Channel, "Theo", "back", false),
        ));
        let _ = app.update(Message::Backend(
            id,
            chat_event(mara.clone(), "Mara", "psst", false),
        ));
        let chat = &app.server().chat;
        assert_eq!(
            (chat.unread(&chat::Scope::Channel), chat.unread(&mara)),
            (0, 1)
        );
        assert_eq!(chat.shown(chat::Layout::Tabs)[0].place, "Lobby");
        assert!(app.ui.chat_toast.is_none(), "The column is showing");
        // Opening her tab reads it.
        let _ = app.update(Message::Chat(chat::Action::Target(mara.clone())));
        assert_eq!(app.server().chat.unread(&mara), 0);
        // One Feed shows everything, so nothing arrives unread.
        let _ = app.update(Message::Chat(chat::Action::Layout(chat::Layout::Feed)));
        let _ = app.update(Message::Backend(
            id,
            chat_event(chat::Scope::Server, "Lukas", "restart at 4", false),
        ));
        assert_eq!(app.server().chat.unread_public(), 0);
        // Narrowed to the channel, a server line waits.
        let _ = app.update(Message::Chat(chat::Action::Filter(chat::Filter::Channel)));
        let _ = app.update(Message::Backend(
            id,
            chat_event(chat::Scope::Server, "Lukas", "really", false),
        ));
        assert_eq!(app.server().chat.unread(&chat::Scope::Server), 1);
    }

    #[test]
    fn messages_in_the_background_wait_unread_and_private_ones_sound() {
        let (mut app, _commands) = session_fixture();
        let id = app.active.unwrap();
        let mara = chat::Scope::Private("uid-2".into());
        let _ = app.update(Message::WindowFocus(false));
        assert!(!app.chat_showing());
        let _ = app.update(Message::Backend(
            id,
            chat_event(chat::Scope::Channel, "Theo", "back", false),
        ));
        assert_eq!(app.server().chat.unread(&chat::Scope::Channel), 1);
        assert!(
            !app.played_sounds.contains(&sounds::Sound::PrivateMessage),
            "Channel messages only wait"
        );
        let _ = app.update(Message::Backend(
            id,
            chat_event(mara.clone(), "Mara", "psst", false),
        ));
        assert_eq!(app.server().chat.unread(&mara), 1);
        assert!(app.played_sounds.contains(&sounds::Sound::PrivateMessage));
        // Back in front, the conversation on screen is read.
        let _ = app.update(Message::WindowFocus(true));
        assert!(app.chat_showing());
        assert_eq!(app.server().chat.unread(&chat::Scope::Channel), 0);
        app.played_sounds.clear();
        let _ = app.update(Message::Backend(
            id,
            chat_event(mara.clone(), "Mara", "again", false),
        ));
        assert!(app.played_sounds.is_empty(), "In front, the chat shows it");
        // Hidden in the tray counts as the background too.
        app.window_hidden = true;
        assert!(!app.chat_showing());
    }

    #[test]
    fn closing_while_connected_asks_and_can_hide_and_stay() {
        let (mut app, mut commands) = session_fixture();
        let _ = app.update(Message::Close);
        assert!(app.close_prompt);
        assert!(commands.try_recv().is_err(), "Nothing ends while it asks");
        let _ = app.update(Message::CloseChoice(None));
        assert!(!app.close_prompt && !app.closing);
        let _ = app.update(Message::Close);
        let _ = app.update(Message::CloseChoice(Some(
            settings::CloseButton::HideToTray,
        )));
        assert!(!app.close_prompt && !app.closing && !app.window_focused);
        assert!(commands.try_recv().is_err(), "Still connected");
        let _ = app.update(Message::WindowFocus(true));
        assert!(!app.window_hidden);
        let _ = app.update(Message::Close);
        let _ = app.update(Message::CloseChoice(Some(settings::CloseButton::Quit)));
        assert!(app.closing);
        assert!(matches!(commands.try_recv(), Ok(client::Command::Stop)));
        let mut idle = App::with_devices(audio::Devices::default(), None);
        assert!(matches!(idle.update(Message::Close), Task::Exit));
    }

    #[test]
    fn disconnect_asks_first_only_while_sharing() {
        let (mut app, mut commands) = session_fixture();
        share_running(&mut app);
        let _ = app.update(Message::Stop);
        assert!(app.disconnect_prompt.is_some());
        assert!(commands.try_recv().is_err());
        let _ = app.update(Message::ConfirmDisconnect(false));
        assert!(app.disconnect_prompt.is_none() && !app.server().stopping);
        let _ = app.update(Message::Stop);
        let _ = app.update(Message::ConfirmDisconnect(true));
        assert!(app.server().stopping);
        let (mut app, mut commands) = session_fixture();
        let _ = app.update(Message::Stop);
        assert!(app.disconnect_prompt.is_none() && app.server().stopping);
        assert!(matches!(commands.try_recv(), Ok(client::Command::Stop)));
    }

    #[test]
    fn a_folded_chat_shows_messages_and_counts_what_waits() {
        let (mut app, _commands) = session_fixture();
        let id = app.active.unwrap();
        let mara = chat::Scope::Private("uid-2".into());
        let _ = app.update(Message::Chat(chat::Action::Toggle));
        assert!(app.chat_options.hidden);
        let _ = app.update(Message::Backend(
            id,
            chat_event(chat::Scope::Channel, "Me", "my own line", true),
        ));
        assert!(app.ui.chat_toast.is_none(), "Your own lines never pop up");
        assert_eq!(app.server().chat.unread_public(), 0);
        let _ = app.update(Message::Backend(
            id,
            chat_event(chat::Scope::Channel, "Theo", "anyone?", false),
        ));
        assert_eq!(app.ui.chat_toast.as_ref().unwrap().entry.text, "anyone?");
        assert_eq!(app.server().chat.unread_public(), 1);
        // Only private ones pop up when asked; the rest still light the dot.
        let _ = app.update(Message::Chat(chat::Action::DismissToast));
        let _ = app.update(Message::Chat(chat::Action::Options(settings::Chat {
            popups_private_only: true,
            ..app.chat_options
        })));
        let _ = app.update(Message::Backend(
            id,
            chat_event(chat::Scope::Channel, "Theo", "hello?", false),
        ));
        assert!(app.ui.chat_toast.is_none());
        assert_eq!(app.server().chat.unread_public(), 2);
        let _ = app.update(Message::Backend(
            id,
            chat_event(mara.clone(), "Mara", "psst", false),
        ));
        assert_eq!(app.ui.chat_toast.as_ref().unwrap().entry.scope, mara);
        // Reply opens the chat on that conversation, ready to type.
        let _ = app.update(Message::Chat(chat::Action::Reply(mara.clone())));
        assert!(app.ui.chat_toast.is_none() && app.ui.chat_input.focused);
        assert!(!app.chat_options.hidden);
        assert_eq!(app.server().chat.target, mara);
        assert_eq!(app.server().chat.unread(&mara), 0);
        assert_eq!(
            app.server().chat.unread_public(),
            2,
            "The channel tab isn't open"
        );
        let _ = app.update(Message::Chat(chat::Action::Open(chat::Scope::Channel)));
        assert!(!app.chat_options.hidden);
        assert_eq!(app.server().chat.unread_public(), 0);
    }

    #[test]
    fn a_message_on_another_server_waits_without_a_pop_up() {
        let (mut app, _commands) = session_fixture();
        let first = app.active.unwrap();
        let (sender, _other) = mpsc::channel(4);
        let second = live(&mut app, sender);
        app.server_mut().connected = true;
        let _ = app.update(Message::Chat(chat::Action::Toggle));
        let mara = chat::Scope::Private("uid-2".into());
        let _ = app.update(Message::Backend(
            first,
            chat_event(mara.clone(), "Mara", "hi", false),
        ));
        assert!(app.ui.chat_toast.is_none());
        assert_eq!(app.session(first).unwrap().chat.unread_private(), 1);
        assert_eq!(app.session(second).unwrap().chat.unread_private(), 0);
    }

    #[test]
    fn changing_channel_leaves_the_old_one_as_history() {
        let (mut app, mut commands) = session_fixture();
        let id = app.active.unwrap();
        // The fixture is already in the Lobby; tell the chat as a State event would.
        let state = app.server().state.clone();
        let _ = app.update(Message::Backend(id, client::Event::State(state.clone())));
        let _ = app.update(Message::Backend(
            id,
            chat_event(chat::Scope::Channel, "Theo", "in the lobby", false),
        ));
        let mut moved = state.clone();
        moved.current = Some(moved.channels[1].clone());
        let _ = app.update(Message::Backend(id, client::Event::State(moved)));
        let chat = &app.server().chat;
        assert!(
            chat.shown(chat::Layout::Tabs).is_empty(),
            "Games starts empty"
        );
        assert_eq!(chat.past().map(|room| room.id).collect::<Vec<_>>(), [1]);
        // The Lobby's lines can be read but not added to. What was being written in the channel
        // tab waits there meanwhile.
        let _ = app.update(Message::Chat(chat::Action::Draft("hello".into())));
        let _ = app.update(Message::Chat(chat::Action::Target(chat::Scope::Past(1))));
        assert_eq!(app.server().chat.shown(chat::Layout::Tabs).len(), 1);
        assert!(app.server().chat.draft.is_empty());
        let _ = app.update(Message::Chat(chat::Action::Draft("hello".into())));
        let _ = app.update(Message::Chat(chat::Action::Send));
        assert!(commands.try_recv().is_err());
        // Back in the Lobby its tab is the channel tab again, with the channel's text.
        let _ = app.update(Message::Chat(chat::Action::Draft(String::new())));
        let _ = app.update(Message::Backend(id, client::Event::State(state)));
        assert_eq!(app.server().chat.target, chat::Scope::Channel);
        assert_eq!(app.server().chat.shown(chat::Layout::Tabs).len(), 1);
        assert_eq!(app.server().chat.draft, "hello");
        let _ = app.update(Message::Chat(chat::Action::Send));
        assert!(matches!(
            commands.try_recv(),
            Ok(client::Command::Chat(client::ChatTarget::Channel, text, Some(_)))
                if text == "hello"
        ));
    }

    #[test]
    fn conversations_come_back_after_a_restart_until_history_is_off_or_cleared() {
        let (mut app, root) = saved_fixture("chat-history");
        let settings_file = root.join("settings.json");
        let mara = chat::Scope::Private("uid-2".into());
        // The first tree says who the server is, and its history is filed under that. Without
        // it, lines go under the address, as every version before did.
        let connect = |app: &mut App, uid: &str| {
            let (sender, commands) = mpsc::channel(16);
            let id = live(app, sender);
            let _ = app.update(Message::Backend(
                id,
                client::Event::Connected("test".into()),
            ));
            let state = client::Snapshot {
                server_uid: uid.into(),
                ..Default::default()
            };
            let _ = app.update(Message::Backend(id, client::Event::State(state)));
            (id, commands)
        };
        let uid = "c2VydmVyLXVpZA==";
        let restart = || {
            let mut app = App::with_devices(audio::Devices::default(), None);
            app.load_settings(settings_file.clone());
            app
        };
        let (id, _commands) = connect(&mut app, "");
        assert!(app.server().chat.shown(chat::Layout::Feed).is_empty());
        let _ = app.update(Message::Backend(
            id,
            chat_event(chat::Scope::Channel, "Theo", "see you tomorrow", false),
        ));
        let _ = app.update(Message::Backend(
            id,
            chat_event(mara.clone(), "Mara", "psst", false),
        ));
        assert!(root.join(chat_store::FILE).exists());

        // The next launch has both lines again, and Mara's tab, with nothing unread: what was
        // filed under the address moves to the server's identity.
        let mut app = restart();
        let (id, _commands) = connect(&mut app, uid);
        let texts = |app: &App| -> Vec<String> {
            let lines = app.server().chat.shown(chat::Layout::Feed);
            lines.iter().map(|line| line.text.clone()).collect()
        };
        assert_eq!(texts(&app), ["see you tomorrow", "psst"]);
        assert_eq!(app.server().chat.peers[0].name, "Mara");
        assert_eq!(app.server().chat.unread_private(), 0);
        // A reconnect in the same run doesn't bring them a second time.
        let _ = app.update(Message::Backend(
            id,
            client::Event::Connected("test".into()),
        ));
        let state = app.server().state.clone();
        let _ = app.update(Message::Backend(id, client::Event::State(state)));
        assert_eq!(texts(&app).len(), 2);
        // A closed tab stays closed after a restart.
        let _ = app.update(Message::Chat(chat::Action::ClosePeer("uid-2".into())));
        // With history off, what is said now is gone after a restart.
        let _ = app.update(Message::Chat(chat::Action::Options(settings::Chat {
            history: false,
            ..app.chat_options
        })));
        let _ = app.update(Message::Backend(
            id,
            chat_event(chat::Scope::Channel, "Theo", "off the record", false),
        ));
        let mut app = restart();
        assert!(!app.chat_options.history);
        let (id, _commands) = connect(&mut app, uid);
        assert!(
            texts(&app).is_empty(),
            "Nothing is read while it is off either"
        );
        // Switched on again mid-connection, nothing is loaded under what was said meanwhile,
        // and that isn't written afterwards either.
        let _ = app.update(Message::Backend(
            id,
            chat_event(chat::Scope::Channel, "Theo", "still off", false),
        ));
        let _ = app.update(Message::Chat(chat::Action::Options(settings::Chat {
            history: true,
            ..app.chat_options
        })));
        let state = app.server().state.clone();
        let _ = app.update(Message::Backend(id, client::Event::State(state)));
        assert_eq!(texts(&app), ["still off"]);
        let mut app = restart();
        let (_id, _commands) = connect(&mut app, uid);
        assert_eq!(texts(&app), ["see you tomorrow", "psst"]);
        assert!(app.server().chat.peers.is_empty(), "Mara's tab was closed");

        // Clearing asks twice, then empties the file and the window.
        let _ = app.update(Message::Chat(chat::Action::ClearHistory));
        assert_eq!(texts(&app).len(), 2);
        let _ = app.update(Message::Chat(chat::Action::ClearHistory));
        assert!(texts(&app).is_empty());
        let mut app = restart();
        let (_id, _commands) = connect(&mut app, uid);
        assert!(texts(&app).is_empty());
        assert!(app.alerts.visible().is_empty());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn pokes_are_kept_in_the_conversation_both_ways() {
        let (mut app, mut commands) = session_fixture();
        let id = app.active.unwrap();
        let _ = app.update(Message::OpenPoke(2));
        let _ = app.update(Message::PokeText("Raid now".into()));
        let _ = app.update(Message::SubmitPoke);
        assert!(matches!(
            commands.try_recv(),
            Ok(client::Command::Poke(2, _))
        ));
        let _ = app.update(Message::Backend(
            id,
            client::Event::Poked {
                from: "Mara".into(),
                key: "uid-2".into(),
                sender: 2,
                message: "coming".into(),
            },
        ));
        let _ = app.update(Message::Chat(chat::Action::Message(2)));
        let lines = app.server().chat.shown(chat::Layout::Tabs);
        assert_eq!(lines.len(), 2);
        assert!(lines.iter().all(|line| line.kind == chat::Kind::Poke));
        assert_eq!((lines[0].own, lines[0].text.as_str()), (true, "Raid now"));
        assert_eq!((lines[1].own, lines[1].from.as_str()), (false, "Mara"));
        assert_eq!(
            app.server().chat.unread_private(),
            0,
            "A poke has its own dialog and chime"
        );
    }

    #[test]
    fn the_chat_layout_and_hiding_are_saved_straight_away() {
        let (mut app, root) = saved_fixture("chat");
        app.chat_options.hidden = false;
        let path = root.join("settings.json");
        let _ = app.update(Message::Chat(chat::Action::Layout(chat::Layout::Feed)));
        let (sender, _commands) = mpsc::channel(4);
        live(&mut app, sender);
        app.server_mut().connected = true;
        let _ = app.update(Message::Chat(chat::Action::Toggle));
        let saved = settings::load(&path).unwrap().unwrap();
        assert_eq!(saved.chat.layout, chat::Layout::Feed);
        assert!(saved.chat.hidden);
        let _ = app.update(Message::Chat(chat::Action::Toggle));
        assert!(!settings::load(&path).unwrap().unwrap().chat.hidden);
        // It is one chat, in the window and in full screen.
        app.ui.fullscreen = Some(app.server().streaming.arrangement());
        let _ = app.update(Message::Chat(chat::Action::Toggle));
        assert!(app.chat_options.hidden);
        assert!(settings::load(&path).unwrap().unwrap().chat.hidden);
        let _ = std::fs::remove_dir_all(root);
    }
}

#[cfg(test)]
mod shared_history_tests {
    use super::tests::{chat_event, collecting};
    use super::*;
    use backend_api::api::{ChatLine, ChatLines, ChatSaved, ChatServer};
    use std::time::Duration;

    /// The backend's server, as TeamSpeak 6 writes its uid.
    const SERVER6: &str = "c2VydmVyLXNpeA==";
    /// "Me" (`ab01ff10`) as the server writes the uid.
    const ME: &str = "qwH/EA==";

    /// Connected as "Me" to the backend's server, signed in with that identity linked, in the
    /// Lobby (channel 1). Sharing starts at the next tick.
    fn signed_in() -> (App, hub::SessionId) {
        let (mut app, _commands) = collecting(true);
        let me = app.monster.me.take();
        app.monster
            .set_server(Some("https://collection.example".into()));
        app.monster.me = me;
        app.monster.session = Some("s1".into());
        let id = app.active.unwrap();
        let mut state = app.server().state.clone();
        state.server_uid = "c2VydmVyLXRocmVl".into();
        state.server_uid6 = SERVER6.into();
        let _ = app.update(Message::Backend(id, client::Event::State(state)));
        let generation = app.chat_server.generation();
        let _ = app.update(Message::ChatServerAnswer(
            generation,
            Ok(Some(ChatServer {
                uid: SERVER6.into(),
                files: false,
            })),
        ));
        (app, id)
    }

    /// As [`signed_in`], with sharing on and the Lobby read: it kept nothing yet.
    fn sharing() -> (App, hub::SessionId) {
        let (mut app, id) = signed_in();
        assert_eq!(tick(&mut app, Duration::ZERO), []);
        assert_eq!(
            tick(&mut app, chat_share::READ_DELAY * 2),
            [chat_share::Effect::Read(1)]
        );
        let generation = app.server().share.generation();
        let _ = app.update(Message::ChatShareAnswer(
            id,
            generation,
            chat_share::Answer::Read(1, Ok(ChatLines { lines: vec![] })),
        ));
        (app, id)
    }

    /// Runs shared history's tick `later` from now, and takes what it asked of the backend.
    fn tick(app: &mut App, later: Duration) -> Vec<chat_share::Effect> {
        let _ = app.chat_share_tick(Instant::now() + later);
        std::mem::take(&mut app.chat_share_sent)
            .into_iter()
            .map(|(_, effect)| effect)
            .collect()
    }

    fn said(sender: u16, uid: &str, from: &str, text: &str, scope: chat::Scope) -> client::Event {
        client::Event::Chat(chat::Incoming {
            scope,
            own: false,
            sender,
            who: format!("#{sender}"),
            uid: uid.into(),
            channel: 1,
            from: from.into(),
            peer: from.into(),
            text: text.into(),
        })
    }

    #[test]
    fn your_channel_is_read_and_its_lines_kept_on_the_backends_server() {
        let (mut app, id) = signed_in();
        assert_eq!(
            tick(&mut app, Duration::ZERO),
            [],
            "the read waits a moment"
        );
        assert!(app.server().share.is_on());
        assert_eq!(
            tick(&mut app, chat_share::READ_DELAY * 2),
            [chat_share::Effect::Read(1)]
        );

        // Only a channel message goes: private and server ones and pokes stay here.
        let _ = app.update(Message::Backend(
            id,
            said(3, "AQI=", "Theo", "[b]gg[/b]", chat::Scope::Channel),
        ));
        let _ = app.update(Message::Backend(
            id,
            said(
                2,
                "AwQ=",
                "Mara",
                "psst",
                chat::Scope::Private("uid-2".into()),
            ),
        ));
        let _ = app.update(Message::Backend(
            id,
            said(2, "AwQ=", "Mara", "restart at 4", chat::Scope::Server),
        ));
        let _ = app.update(Message::Backend(
            id,
            client::Event::Poked {
                from: "Mara".into(),
                key: "uid-2".into(),
                sender: 2,
                message: "hey".into(),
            },
        ));
        let effects = tick(&mut app, chat_share::SAVE_DELAY * 2);
        let [chat_share::Effect::Save { channel: 1, lines }] = effects.as_slice() else {
            panic!("one save for the Lobby: {effects:?}");
        };
        assert_eq!(lines.len(), 1);
        assert_eq!(
            (
                lines[0].uid.as_str(),
                lines[0].name.as_str(),
                lines[0].text.as_str()
            ),
            ("AQI=", "Theo", "[b]gg[/b]"),
            "as the server sent it"
        );
        let generation = app.server().share.generation();
        let _ = app.update(Message::ChatShareAnswer(
            id,
            generation,
            chat_share::Answer::Saved(Ok(ChatSaved {
                ids: vec![Some(41)],
            })),
        ));
        let theo = |app: &App| {
            app.server()
                .chat
                .entries()
                .find(|entry| entry.text == "gg")
                .map(|entry| entry.kept)
        };
        assert_eq!(theo(&app), Some(chat::Kept::Yes(41)));

        // The Lobby's history arrives: what you said before, and Theo's line once more.
        let unread = app.server().chat.unread_public();
        let at = chrono::Utc::now().timestamp_millis();
        let _ = app.update(Message::ChatShareAnswer(
            id,
            generation,
            chat_share::Answer::Read(
                1,
                Ok(ChatLines {
                    lines: vec![
                        ChatLine {
                            id: 40,
                            at: at - 3_600_000,
                            uid: ME.into(),
                            name: "Me".into(),
                            text: "back in an hour".into(),
                        },
                        ChatLine {
                            id: 41,
                            at,
                            uid: "AQI=".into(),
                            name: "Theo".into(),
                            text: "[b]gg[/b]".into(),
                        },
                    ],
                }),
            ),
        ));
        let lines: Vec<_> = app
            .server()
            .chat
            .shown(chat::Layout::Tabs)
            .into_iter()
            .map(|entry| (entry.text.clone(), entry.own))
            .collect();
        assert_eq!(
            lines,
            [("back in an hour".into(), true), ("gg".into(), false)]
        );
        assert_eq!(
            app.server().chat.unread_public(),
            unread,
            "nothing new to read"
        );
        assert!(app.ui.chat_toast.is_none());
    }

    #[test]
    fn your_own_line_goes_once_the_server_sends_it_back() {
        let (mut app, id) = sharing();
        let _ = app.update(Message::Chat(chat::Action::Draft("on my way".into())));
        let _ = app.update(Message::Chat(chat::Action::Send));
        assert_eq!(
            tick(&mut app, chat_share::SAVE_DELAY * 2),
            [],
            "not back yet"
        );
        let _ = app.update(Message::Backend(
            id,
            client::Event::Chat(chat::Incoming {
                own: true,
                sender: 1,
                uid: ME.into(),
                ..match chat_event(chat::Scope::Channel, "Me", "on my way", true) {
                    client::Event::Chat(line) => line,
                    _ => unreachable!(),
                }
            }),
        ));
        let effects = tick(&mut app, chat_share::SAVE_DELAY * 2);
        let [chat_share::Effect::Save { lines, .. }] = effects.as_slice() else {
            panic!("your line goes: {effects:?}");
        };
        assert_eq!(
            (lines[0].uid.as_str(), lines[0].text.as_str()),
            (ME, "on my way")
        );
    }

    #[test]
    fn nothing_is_shared_off_the_backends_server_unlinked_signed_out_or_switched_off() {
        let quiet = |app: &mut App, id: hub::SessionId| {
            let _ = app.update(Message::Backend(
                id,
                said(3, "AQI=", "Theo", "gg", chat::Scope::Channel),
            ));
            let effects = tick(app, chat_share::RETRY);
            assert_eq!(effects, [], "nothing goes");
            assert!(!app.server().share.is_on());
        };

        // Another server.
        let (mut app, id) = sharing();
        let mut state = app.server().state.clone();
        state.server_uid6 = "b3RoZXI=".into();
        let _ = app.update(Message::Backend(id, client::Event::State(state)));
        quiet(&mut app, id);

        // The identity you're connected with isn't linked.
        let (mut app, id) = sharing();
        app.monster.me.as_mut().unwrap().identities.clear();
        quiet(&mut app, id);

        // Switched off in Settings.
        let (mut app, id) = sharing();
        let _ = app.update(Message::Chat(chat::Action::Options(settings::Chat {
            shared_history: false,
            ..app.chat_options
        })));
        quiet(&mut app, id);

        // Signed out: the server is asked again after the next sign-in.
        let (mut app, id) = sharing();
        assert!(app.server().share.is_on());
        let _ = app.update(Message::Monster(monster::Action::SignOut));
        assert_eq!(app.chat_server.uid(), None);
        quiet(&mut app, id);

        // The backend keeps no history.
        let (mut app, id) = sharing();
        app.chat_server.reset();
        let generation = app.chat_server.generation();
        let _ = app.update(Message::ChatServerAnswer(generation, Ok(None)));
        quiet(&mut app, id);
    }

    /// Which identity counts is the one you are on that server with, not Flexspeak's own.
    #[test]
    fn a_server_is_judged_by_the_identity_you_are_there_with() {
        let (mut app, id) = sharing();
        let own = identities::tests::made(1, 0).key().to_pub();
        let work = identities::tests::made(2, 0).key().to_pub();
        // The server shows your row by the SHA-256 of the key, as TeamSpeak 6 does, and the
        // account has the uid TeamSpeak 3 would show.
        let mut state = app.server().state.clone();
        for member in state
            .channels
            .iter_mut()
            .flat_map(|channel| &mut channel.members)
            .filter(|member| member.is_self)
        {
            use sha2::Digest;
            member.uid = client::uid_key(&sha2::Sha256::digest(work.to_ts().as_bytes()));
        }
        let _ = app.update(Message::Backend(id, client::Event::State(state)));
        app.own_key = Some(Some(own.clone()));
        app.monster.me.as_mut().unwrap().identities[0].uid = work.get_uid();
        let _ = tick(&mut app, chat_share::RETRY);
        assert!(!app.server().share.is_on(), "Flexspeak's own isn't linked");
        app.server_mut().identity = Some(work);
        let _ = tick(&mut app, chat_share::RETRY);
        assert!(app.server().share.is_on());
        // The other way round: only Flexspeak's own is linked.
        app.monster.me.as_mut().unwrap().identities[0].uid = own.get_uid();
        let _ = tick(&mut app, chat_share::RETRY);
        assert!(!app.server().share.is_on());
    }

    #[test]
    fn a_new_channel_is_read_and_what_was_said_in_the_last_goes_at_once() {
        let (mut app, id) = sharing();
        let _ = app.update(Message::Backend(
            id,
            said(3, "AQI=", "Theo", "bye", chat::Scope::Channel),
        ));
        let mut moved = app.server().state.clone();
        moved.current = Some(moved.channels[1].clone());
        let _ = app.update(Message::Backend(id, client::Event::State(moved)));
        let effects = tick(&mut app, Duration::ZERO);
        assert!(
            matches!(
                effects.as_slice(),
                [chat_share::Effect::Save { channel: 1, .. }]
            ),
            "the Lobby's line goes at once: {effects:?}"
        );
        assert_eq!(
            tick(&mut app, chat_share::READ_DELAY),
            [chat_share::Effect::Read(2)]
        );

        // A dropped connection stops it; back, the channel is read again.
        let _ = app.update(Message::Backend(
            id,
            client::Event::Status(client::CONNECTION_LOST.into()),
        ));
        assert!(!app.server().share.is_on());
        let _ = app.update(Message::Backend(
            id,
            client::Event::Connected("test".into()),
        ));
        let state = app.server().state.clone();
        let _ = app.update(Message::Backend(id, client::Event::State(state)));
        assert_eq!(tick(&mut app, Duration::ZERO), []);
        assert_eq!(
            tick(&mut app, chat_share::READ_DELAY),
            [chat_share::Effect::Read(2)]
        );
    }

    #[test]
    fn the_backend_can_name_its_server_as_teamspeak_3_writes_the_uid() {
        let (mut app, _id) = signed_in();
        app.chat_server.reset();
        let generation = app.chat_server.generation();
        let _ = app.update(Message::ChatServerAnswer(
            generation,
            Ok(Some(ChatServer {
                uid: "c2VydmVyLXRocmVl".into(),
                files: false,
            })),
        ));
        let _ = tick(&mut app, Duration::ZERO);
        assert!(app.server().share.is_on());
    }

    #[test]
    fn a_line_from_a_channel_the_tree_doesnt_show_yet_stays_here() {
        let (mut app, id) = sharing();
        let client::Event::Chat(line) = said(3, "AQI=", "Theo", "gg", chat::Scope::Channel) else {
            unreachable!()
        };
        let _ = app.update(Message::Backend(
            id,
            client::Event::Chat(chat::Incoming { channel: 2, ..line }),
        ));
        assert_eq!(tick(&mut app, chat_share::SAVE_DELAY * 2), []);
    }
}

#[cfg(test)]
mod chat_files_tests {
    use super::tests::collecting;
    use super::*;
    use backend_api::api::{ChatFile, ChatServer};

    /// The backend's server, as TeamSpeak 6 writes its uid.
    const SERVER6: &str = "c2VydmVyLXNpeA==";

    /// Connected as "Me" to the backend's server, signed in with that identity linked, in the
    /// Lobby (channel 1): files can be sent.
    fn ready() -> (App, hub::SessionId, mpsc::Receiver<client::Command>) {
        let ready = on_the_backends_server(true);
        assert!(ready.0.server().files_ready);
        ready
    }

    /// The same, with a backend that says whether it takes files.
    fn on_the_backends_server(
        files: bool,
    ) -> (App, hub::SessionId, mpsc::Receiver<client::Command>) {
        let (mut app, mut commands) = collecting(true);
        let me = app.monster.me.take();
        app.monster
            .set_server(Some("https://collection.example".into()));
        app.monster.me = me;
        app.monster.session = Some("s1".into());
        let id = app.active.unwrap();
        let mut state = app.server().state.clone();
        state.server_uid6 = SERVER6.into();
        let _ = app.update(Message::Backend(id, client::Event::State(state)));
        let generation = app.chat_server.generation();
        let _ = app.update(Message::ChatServerAnswer(
            generation,
            Ok(Some(ChatServer {
                uid: SERVER6.into(),
                files,
            })),
        ));
        let _ = app.chat_share_tick(Instant::now());
        while commands.try_recv().is_ok() {}
        (app, id, commands)
    }

    fn room() -> ChatFile {
        ChatFile {
            upload_url: "https://files.example/api/v1/chat/uploads/u1".into(),
            upload_token: "token".into(),
            link: "https://files.example/share#secret".into(),
            expires_at: chrono::Utc::now().timestamp() + 7 * 24 * 3600,
        }
    }

    /// What the file list asked for since the last look.
    fn asked(app: &mut App) -> Vec<chat_files::Effect> {
        std::mem::take(&mut app.chat_files_sent)
            .into_iter()
            .map(|(_, effect)| effect)
            .collect()
    }

    /// The chat lines handed to the connection since the last look.
    fn posted(commands: &mut mpsc::Receiver<client::Command>) -> Vec<String> {
        std::iter::from_fn(|| commands.try_recv().ok())
            .filter_map(|command| match command {
                client::Command::Chat(client::ChatTarget::Channel, text, _) => Some(text),
                _ => None,
            })
            .collect()
    }

    /// A picture pasted into the box and sent gets room, its upload starts, and the file's id.
    fn pasted(app: &mut App, id: hub::SessionId) -> u64 {
        let _ = app.update(Message::ChatImage(Arc::from(vec![7u8; 2048])));
        assert!(asked(app).is_empty(), "nothing goes before Send");
        let _ = app.update(Message::Chat(chat::Action::Send));
        let effects = asked(app);
        let [
            chat_files::Effect::Ask {
                id: file,
                name,
                size,
            },
        ] = effects.as_slice()
        else {
            panic!("room is asked for");
        };
        assert!(name.starts_with("Pasted image ") && name.ends_with(".png"));
        assert_eq!(*size, 2048);
        let file = *file;
        let _ = app.update(Message::ChatFileRoom(id, file, Ok(room())));
        assert!(matches!(
            asked(app).as_slice(),
            [chat_files::Effect::Upload {
                resume: false,
                size: 2048,
                ..
            }]
        ));
        file
    }

    #[test]
    fn a_pasted_picture_goes_to_files_and_its_link_to_the_channel() {
        let (mut app, id, mut commands) = ready();
        let file = pasted(&mut app, id);
        let _ = app.update(Message::ChatFileProgress(id, file, 1024, Some(512.0)));
        assert_eq!(
            app.server().files.files()[0].state,
            chat_files::State::Sending {
                sent: 1024,
                speed: Some(512.0)
            }
        );
        let _ = app.update(Message::ChatFileSent(id, file, Ok(())));
        let lines = posted(&mut commands);
        let [line] = lines.as_slice() else {
            panic!("one line: {lines:?}");
        };
        assert!(line.starts_with("Pasted image "), "{line}");
        assert!(
            line.ends_with("[URL]https://files.example/share#secret[/URL]"),
            "{line}"
        );
        assert!(app.server().files.files().is_empty());
    }

    #[test]
    fn an_upload_is_held_back_only_while_you_are_on_a_server() {
        let (mut app, id, _commands) = ready();
        assert_eq!(app.pace.next(Instant::now()).0, pacing::PIECE);
        let connection = usage::ConnectionUsage {
            ping_ms: Some(20.0),
            ..usage::ConnectionUsage::default()
        };
        let _ = app.update(Message::Backend(
            id,
            client::Event::Usage {
                network: usage::NetworkUsage::default(),
                connection,
            },
        ));
        assert!(app.pace.next(Instant::now()).0 < pacing::PIECE);
        let _ = app.update(Message::Backend(id, client::Event::Stopped(None)));
        assert_eq!(app.pace.next(Instant::now()).0, pacing::PIECE);
    }

    #[test]
    fn a_dropped_file_waits_in_the_box_until_sent() {
        let (mut app, _id, mut commands) = ready();
        let folder = std::env::temp_dir().join(format!("flexspeak-drop-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("notes.txt");
        std::fs::write(&file, b"pull left").unwrap();
        let _ = app.update(Message::ChatFiles(vec![file]));
        // Nothing has gone anywhere: no room asked, no line, only the box holds it.
        assert!(asked(&mut app).is_empty());
        assert!(app.server().files.files().is_empty());
        assert!(posted(&mut commands).is_empty());
        let [waiting] = app.server().chat.attached[..] else {
            panic!("one file in the box");
        };
        assert_eq!(app.server().staged.get(waiting).unwrap().name, "notes.txt");

        let _ = app.update(Message::Chat(chat::Action::Send));
        let effects = asked(&mut app);
        assert!(
            matches!(effects.as_slice(), [chat_files::Effect::Ask { name, size: 9, .. }] if name == "notes.txt"),
            "{effects:?}"
        );
        assert!(app.server().chat.attached.is_empty());
        assert!(app.server().staged.get(waiting).is_none());
        let _ = std::fs::remove_dir_all(folder);
    }

    /// A folder in the box, not counted yet: its id there, and its path.
    fn dropped_folder(app: &mut App, name: &str) -> (u64, PathBuf) {
        let folder = std::env::temp_dir().join(format!("flexspeak-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let _ = app.update(Message::ChatFiles(vec![folder.clone()]));
        assert!(app.alerts.current().is_none(), "it isn't turned away");
        (*app.server().chat.attached.last().unwrap(), folder)
    }

    fn count(files: u64, bytes: u64) -> folder_zip::Count {
        folder_zip::Count { files, bytes }
    }

    #[test]
    fn a_dropped_folder_is_counted_then_zipped_on_send_and_its_zip_goes_to_files() {
        let (mut app, id, mut commands) = ready();
        let (waiting, folder) = dropped_folder(&mut app, "raid-logs");
        let _ = app.update(Message::ChatFolderCount(id, waiting, count(2, 100)));
        // Not before it is known what would go.
        let _ = app.update(Message::Chat(chat::Action::Send));
        let alert = app.alerts.current().expect("it says why");
        assert!(alert.detail.contains("still being counted"));
        assert!(asked(&mut app).is_empty());
        let _ = app.update(Message::ChatFolderCounted(id, waiting, Ok(count(3, 900))));
        assert_eq!(app.server().staged.get(waiting).unwrap().size, 900);
        assert!(asked(&mut app).is_empty(), "nothing is zipped before Send");

        let _ = app.update(Message::Chat(chat::Action::Send));
        let effects = asked(&mut app);
        let [
            chat_files::Effect::Zip {
                id: file,
                folder: path,
                ..
            },
        ] = effects.as_slice()
        else {
            panic!("the folder is zipped: {effects:?}");
        };
        assert_eq!(*path, folder);
        let file = *file;
        let _ = app.update(Message::ChatFolderZipping(id, file, 450));
        assert_eq!(
            app.server().files.files()[0].state,
            chat_files::State::Zipping(450)
        );
        let zipped = folder_zip::Zipped {
            file: Arc::new(std::fs::File::open(std::env::current_exe().unwrap()).unwrap()),
            size: 400,
            held: count(3, 900),
            took: std::time::Duration::from_millis(5),
        };
        let _ = app.update(Message::ChatFolderZipped(id, file, Ok(zipped)));
        assert!(matches!(
            asked(&mut app).as_slice(),
            [chat_files::Effect::Ask { size: 400, name, .. }] if name.ends_with(".zip")
        ));
        let _ = app.update(Message::ChatFileRoom(id, file, Ok(room())));
        let _ = app.update(Message::ChatFileSent(id, file, Ok(())));
        let lines = posted(&mut commands);
        assert!(
            matches!(lines.as_slice(), [line] if line.contains(".zip (400 B")),
            "{lines:?}"
        );
        let _ = std::fs::remove_dir_all(folder);
    }

    /// A folder with nothing in it, or one that can't be read, leaves the box and the app says
    /// why, also when its conversation isn't the one open any more.
    #[test]
    fn a_folder_that_cant_go_leaves_the_box() {
        let (mut app, id, _commands) = ready();
        let (empty, folder) = dropped_folder(&mut app, "empty");
        let _ = app.update(Message::ChatFolderCounted(id, empty, Ok(count(0, 0))));
        assert!(app.server().chat.attached.is_empty());
        assert!(app.server().staged.get(empty).is_none());
        let alert = app.alerts.current().expect("it says why");
        assert!(alert.detail.ends_with("has no files in it."));

        let _ = app.update(Message::ChatFiles(vec![folder.clone()]));
        let locked = app.server().chat.attached[0];
        app.server_mut().chat.open(chat::Scope::Server, "", true);
        assert!(app.server().chat.attached.is_empty(), "put aside");
        let failure = folder_zip::Failure::Broke(
            "secret can't be read: Access is denied.".into(),
            std::io::ErrorKind::PermissionDenied,
        );
        let _ = app.update(Message::ChatFolderCounted(id, locked, Err(failure)));
        assert_eq!(app.server().chat.staged().count(), 0);
        assert_eq!(
            app.alerts.current().map(|alert| alert.detail.as_str()),
            Some("secret can't be read: Access is denied.")
        );
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn a_file_taken_out_of_the_box_is_never_sent() {
        let (mut app, _id, mut commands) = ready();
        for _ in 0..3 {
            let _ = app.update(Message::ChatImage(Arc::from(vec![7u8; 16])));
        }
        let [first, second, third] = app.server().chat.attached[..] else {
            panic!("three in the box");
        };
        let _ = app.update(Message::ChatUnstage(second));
        assert_eq!(app.server().chat.attached, [first, third]);
        assert!(app.server().staged.get(second).is_none());
        let _ = app.update(Message::ChatUnstageAll);
        assert!(app.server().chat.attached.is_empty());
        assert!(app.server().staged.get(first).is_none());
        // An empty box sends nothing.
        let _ = app.update(Message::Chat(chat::Action::Send));
        assert!(asked(&mut app).is_empty());
        assert!(posted(&mut commands).is_empty());
    }

    #[test]
    fn a_message_goes_with_its_files() {
        let (mut app, _id, mut commands) = ready();
        let _ = app.update(Message::ChatImage(Arc::from(vec![7u8; 16])));
        let _ = app.update(Message::Chat(chat::Action::Draft("look at this".into())));
        let _ = app.update(Message::Chat(chat::Action::Send));
        assert_eq!(posted(&mut commands), ["look at this"]);
        assert!(matches!(
            asked(&mut app).as_slice(),
            [chat_files::Effect::Ask { size: 16, .. }]
        ));
        let chat = &app.server().chat;
        assert!(chat.draft.is_empty() && chat.attached.is_empty());
    }

    /// Files that can't go hold back the message too: it stays in the box with them, and the
    /// box says why.
    #[test]
    fn a_message_whose_files_cant_go_stays_in_the_box() {
        let (mut app, _id, mut commands) = ready();
        let dropped =
            std::env::temp_dir().join(format!("flexspeak-chat-gone-{}.txt", std::process::id()));
        std::fs::write(&dropped, b"hello").unwrap();
        let _ = app.update(Message::ChatFiles(vec![dropped.clone()]));
        let _ = app.update(Message::Chat(chat::Action::Draft("here you go".into())));
        std::fs::remove_file(&dropped).unwrap();
        let _ = app.update(Message::Chat(chat::Action::Send));
        let alert = app.alerts.current().expect("it says why");
        assert!(
            alert.detail.contains("can't be read any more"),
            "{}",
            alert.detail
        );
        assert!(posted(&mut commands).is_empty());
        assert!(asked(&mut app).is_empty());
        assert_eq!(app.server().chat.draft, "here you go");
        assert_eq!(app.server().chat.attached.len(), 1);

        // Signed out meanwhile: the same.
        let _ = app.update(Message::ChatUnstageAll);
        let _ = app.update(Message::ChatImage(Arc::from(vec![7u8; 16])));
        app.server_mut().files_ready = false;
        let _ = app.update(Message::Chat(chat::Action::Send));
        assert!(posted(&mut commands).is_empty());
        assert_eq!(app.server().chat.attached.len(), 1);
        assert_eq!(
            app.alerts.current().map(|alert| alert.detail.as_str()),
            Some("Files go only to your collection account's TeamSpeak server, signed in.")
        );
    }

    #[test]
    fn a_box_holds_as_many_files_as_can_be_on_their_way() {
        let (mut app, _id, _commands) = ready();
        for _ in 0..chat_files::LISTED + 1 {
            let _ = app.update(Message::ChatImage(Arc::from(vec![7u8; 16])));
        }
        assert_eq!(app.server().chat.attached.len(), chat_files::LISTED);
        let alert = app.alerts.current().expect("the last is turned away");
        assert!(
            alert.detail.starts_with("A message can carry 20 files."),
            "{}",
            alert.detail
        );
        let _ = app.update(Message::Chat(chat::Action::Send));
        assert_eq!(app.server().files.files().len(), chat_files::LISTED);
        // While they are on their way, more can wait in the box but not go yet.
        let _ = app.update(Message::ChatImage(Arc::from(vec![7u8; 16])));
        let _ = app.update(Message::Chat(chat::Action::Send));
        assert_eq!(app.server().chat.attached.len(), 1);
        assert!(
            app.alerts
                .current()
                .unwrap()
                .detail
                .contains("still on their way")
        );
    }

    #[test]
    fn nothing_is_sent_off_the_backends_server() {
        let (mut app, _commands) = collecting(true);
        let _ = app.chat_share_tick(Instant::now());
        assert!(!app.server().files_ready);
        let _ = app.update(Message::ChatImage(Arc::from(vec![7u8; 16])));
        assert!(asked(&mut app).is_empty());
        assert!(app.server().files.files().is_empty());
        assert!(app.server().chat.attached.is_empty(), "nor does it wait");
        assert!(app.alerts.current().is_some(), "it says why");
    }

    /// A backend that takes no files, or one from before them, still shares the history, but
    /// nothing offers to send a file or sends one.
    #[test]
    fn a_backend_that_takes_no_files_is_sent_none() {
        let (mut app, _id, _commands) = on_the_backends_server(false);
        assert!(!app.server().files_ready);
        assert_eq!(app.server().share_logged, "on", "history is shared");
        let _ = app.update(Message::ChatImage(Arc::from(vec![7u8; 16])));
        let dropped = std::env::temp_dir().join(format!(
            "flexspeak-chat-file-test-{}.txt",
            std::process::id()
        ));
        std::fs::write(&dropped, b"hello").unwrap();
        let _ = app.update(Message::ChatFiles(vec![dropped.clone()]));
        let _ = std::fs::remove_file(&dropped);
        assert!(asked(&mut app).is_empty());
        assert!(app.server().files.files().is_empty());
        assert_eq!(
            app.alerts.current().map(|alert| alert.detail.as_str()),
            Some("Files go only to your collection account's TeamSpeak server, signed in.")
        );
    }

    /// Removing an upload that broke off gives its room on Files back, and a 404 for room
    /// means the backend takes no files after all.
    #[test]
    fn a_failed_upload_taken_off_gives_its_room_back_and_a_404_ends_files() {
        let (mut app, id, _commands) = ready();
        let file = pasted(&mut app, id);
        let broke = chat_files::Failure::Broke("The connection broke.".into());
        let _ = app.update(Message::ChatFileSent(id, file, Err(broke)));
        let _ = app.update(Message::ChatFileCancel(file));
        assert!(matches!(
            asked(&mut app).as_slice(),
            [chat_files::Effect::GiveUp { room: given }] if *given == room()
        ));

        let _ = app.update(Message::ChatImage(Arc::from(vec![7u8; 16])));
        let _ = app.update(Message::Chat(chat::Action::Send));
        let effects = asked(&mut app);
        let [chat_files::Effect::Ask { id: second, .. }] = effects.as_slice() else {
            panic!("room is asked for: {effects:?}");
        };
        let gone = backend_api::Problem {
            error: backend_api::problem::NOT_FOUND.into(),
            message: "Not found.".into(),
            tries_left: None,
        };
        let _ = app.update(Message::ChatFileRoom(id, *second, Err(gone)));
        let _ = app.chat_share_tick(Instant::now());
        assert!(
            !app.server().files_ready,
            "no paperclip until it is asked again"
        );
    }

    /// The server refuses a file's line while something else is being written: the writing
    /// stays in the box, and the file is listed again with its link to copy.
    #[test]
    fn a_refused_file_line_lists_the_file_again() {
        let (mut app, id, mut commands) = ready();
        let file = pasted(&mut app, id);
        let _ = app.update(Message::Chat(chat::Action::Draft("still typing".into())));
        let _ = app.update(Message::ChatFileSent(id, file, Ok(())));
        let numbers: Vec<u64> = std::iter::from_fn(|| commands.try_recv().ok())
            .filter_map(|command| match command {
                client::Command::Chat(client::ChatTarget::Channel, _, number) => number,
                _ => None,
            })
            .collect();
        let [number] = numbers[..] else {
            panic!("one line, with its number");
        };
        assert!(
            app.server().files.files().is_empty(),
            "done, as far as anyone knows"
        );
        let _ = app.update(Message::Backend(
            id,
            client::Event::ChatRefused(
                Some(number),
                "The server denied it: you lack the permission (insufficient client permissions)."
                    .into(),
            ),
        ));
        assert_eq!(app.server().chat.draft, "still typing");
        let [out] = app.server().files.files() else {
            panic!("listed again");
        };
        assert_eq!(
            out.state,
            chat_files::State::Held("The server didn't take its line.".into())
        );
        assert!(matches!(
            app.update(Message::ChatFileCopy(file)),
            Task::Copy(link) if link == "https://files.example/share#secret"
        ));
    }

    #[test]
    fn leaving_the_channel_first_keeps_the_link_to_copy() {
        let (mut app, id, mut commands) = ready();
        let file = pasted(&mut app, id);
        let mut moved = app.server().state.clone();
        moved.current = Some(moved.channels[1].clone());
        let _ = app.update(Message::Backend(id, client::Event::State(moved)));
        let _ = app.update(Message::ChatFileSent(id, file, Ok(())));
        assert!(posted(&mut commands).is_empty(), "not in the new channel");
        let out = &app.server().files.files()[0];
        assert_eq!(
            out.state,
            chat_files::State::Held("You left the channel it was for.".into())
        );
        assert!(matches!(
            app.update(Message::ChatFileCopy(file)),
            Task::Copy(link) if link == "https://files.example/share#secret"
        ));
        let _ = app.update(Message::ChatFileCancel(file));
        assert!(app.server().files.files().is_empty());
    }

    #[test]
    fn a_failed_upload_is_tried_again_where_it_stopped() {
        let (mut app, id, _commands) = ready();
        let file = pasted(&mut app, id);
        let broke = chat_files::Failure::Broke("The connection broke.".into());
        let _ = app.update(Message::ChatFileSent(id, file, Err(broke)));
        assert!(matches!(
            app.server().files.files()[0].state,
            chat_files::State::Failed(_)
        ));
        let _ = app.update(Message::ChatFileRetry(file));
        assert!(matches!(
            asked(&mut app).as_slice(),
            [chat_files::Effect::Upload { resume: true, .. }]
        ));
    }

    #[test]
    fn a_signed_out_answer_ends_the_session() {
        let (mut app, id, _commands) = ready();
        let _ = app.update(Message::ChatImage(Arc::from(vec![7u8; 16])));
        let _ = app.update(Message::Chat(chat::Action::Send));
        let effects = asked(&mut app);
        let [chat_files::Effect::Ask { id: file, .. }] = effects.as_slice() else {
            panic!();
        };
        let ended = backend_api::Problem {
            error: backend_api::problem::SIGNED_OUT.into(),
            message: String::new(),
            tries_left: None,
        };
        let _ = app.update(Message::ChatFileRoom(id, *file, Err(ended)));
        assert_eq!(app.monster.session, None);
        assert_eq!(
            app.server().files.files()[0].state,
            chat_files::State::Failed("Sign in again to send files.".into())
        );
    }
}
