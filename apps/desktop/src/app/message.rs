//! Everything that can happen in the app, as one message each.

use std::path::PathBuf;
use std::sync::Arc;

use crate::alerts::Source;
use crate::{
    Pick, SettingsPage, Shareable, Tab, audio, audio_processing, autostart, backend_api, chat,
    chat_files, chat_preview, chat_share, client, contacts_app, extras, folder_zip, hub,
    identities, identity_app, monster, permissions, recap, reports, server_icons, settings,
    settings_sync, settings_writer, shortcuts, sounds, streaming, teamspeak_app, transmission, ui,
    updater, whisper_app,
};

#[derive(Debug, Clone)]
pub enum Message {
    SetupNext,
    SetupBack,
    /// Return in the nickname's field on setup's first step.
    SetupNameEntered,
    /// Setup starts from an account there is already.
    SetupSignIn,
    /// Asks the account for its settings again, after they couldn't be read.
    SetupReadAccount,
    RequestPermission(permissions::Kind),
    PermissionDone(permissions::Kind, Result<String, String>),
    OpenPermissionSettings(permissions::Kind),
    /// Closes one row of the notice strip.
    DismissAlert(u64),
    Shortcut(shortcuts::Action),
    /// Brings settings over from the TeamSpeak on this computer.
    TeamSpeak(teamspeak_app::Msg),
    /// Who you are to a server that takes you for a guest.
    Identity(identity_app::Msg),
    /// Whether the password on setup's first step is remembered.
    SetupRemember(bool),
    /// Starts listening for the next key press as this shortcut.
    RecordShortcut(shortcuts::Binding),
    /// `Keybinds::extra_modifiers`.
    ExtraModifiers(bool),
    Whisper(whisper_app::Msg),
    CancelRecording,
    Recorded(shortcuts::Recorded),
    /// Puts a damaged settings file aside and runs first-run setup.
    StartOver,
    /// How the last settings fared on disk; heard only when that is news.
    SettingsWritten(settings_writer::Report),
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
    /// Talks through this microphone, or the system's default.
    Input(Option<audio::DeviceChoice>),
    /// Plays through this output, or the system's default.
    Output(Option<audio::DeviceChoice>),
    /// Looks which devices there are, and what came of it.
    ReadDevices,
    DevicesRead(Result<audio::Devices, String>),
    /// Connects to the saved server at this index, alongside any others.
    Connect(usize),
    /// Shows this server: its channels, streams and voice panel, and sends your microphone there.
    SwitchServer(hub::SessionId),
    /// Ends one server's connection, or cancels it while it's still connecting.
    StopServer(hub::SessionId),
    AddServer,
    EditServer(usize),
    /// Opens Edit Server with the list of identities open.
    EditIdentity(usize),
    /// Add/Edit Server's switch for connecting when Flexspeak opens.
    ServerAutoConnect(bool),
    /// Opens or folds what Add Server can do without.
    ServerMore(bool),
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
    /// Has this server connect again now: Reconnect Now while it has stopped answering, Try Now
    /// while it waits for its next attempt.
    Reconnect(hub::SessionId),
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
    /// See every channel's people on the server on screen, or only your own channel's.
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
    /// The same for everybody picked, to this one state.
    MutePeople(Vec<u16>, bool),
    /// Starts or stops joining a person's streams as soon as they go live in your channel.
    ToggleAutoWatch(u16),
    /// Friends and blocked people (`contacts_app`).
    Contacts(contacts_app::Msg),
    SoundCues(bool),
    HideSystemClients(bool),
    /// Settings > Streaming > Hide streams you don't watch, or the same in the stage's menus.
    HideUnjoinedStreams(bool),
    SoundVolume(u8),
    SoundPack(sounds::Pack),
    /// Looks which sound packs of TeamSpeak's there are, and what came of it.
    FindSounds,
    SoundsFound(Arc<sounds::Bank>),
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
    /// Settings > Extras: the large chat on the server at this address, on or off.
    LargeChat(String, bool),
    /// A resize of the sidebar beside it ended: keep its width.
    SaveSideWidth,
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
    /// Restarts into the update, though files are on their way.
    RestartAnyway,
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
    /// The tray's Disconnect, for the server on screen, and its Quit. Both ask first while files
    /// are on their way, and bring the window forward for it.
    TrayDisconnect,
    TrayQuit,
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
    /// Settings where you sign in, from a button that says so: the step there takes the keyboard.
    OpenSignIn,
    /// Asks before adding a can of this flavour; `None` closes the question.
    MonsterConfirm(Option<usize>),
    /// Records a can of this flavour, by its place in `flavours()`, drunk just now.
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
    /// Ask for the collection again after it couldn't be fetched.
    MonsterReload,
    /// A sign-in step's button, or Sign Out.
    Monster(monster::Action),
    /// The collection server answered.
    MonsterAnswer(monster::Answer),
    MonsterRanking(monster::Ranking),
    /// Show how a month went on the leaderboard.
    MonsterMonth(monster::Month),
    MonsterHidden(bool),
    /// Once at launch: read your cans, so your caffeine is known before the page opens.
    MonsterWarm,
    /// Settings > Extras: a switch.
    Extra(extras::Extra, bool),
    /// The button beside it: to its settings, or its page.
    ExtraOpen(extras::Extra),
    /// The gear on the caffeine chart: unfold or fold its switches.
    CaffeineOptionsOpen(bool),
    /// A switch or the level under the caffeine chart.
    CaffeineOptions(settings::Caffeine),
    /// The switch there for telling your channel about the cards you open.
    AnnounceCards(bool),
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
    /// Settings > Profile: count for the recap, or stop.
    RecapCount(bool),
    /// Ask before deleting the usage data, or put that question away.
    RecapDeleteAsk(bool),
    RecapDelete,
    RecapAnswer(u64, recap::Answer),
    /// Settings > Profile: report crashes and problems.
    ProblemReports(bool),
    ReportsSent(reports::Outcome),
    /// Ask before clearing the chat history, or put that question away.
    ChatClearAsk(bool),
    /// The whole history kept of a server was read for the chat's search, or couldn't be.
    ChatOlder(hub::SessionId, Option<Vec<chat::Stored>>),
    /// The mark on the chat line a search led to has been up long enough.
    ChatFoundSeen(u64),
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
    /// Sends a file that failed again, from where it stopped, or posts the line one lacks.
    ChatFileRetry(u64),
    /// Copies the link of a file whose line couldn't be posted.
    ChatFileCopy(u64),
    /// A file's line in chat came on screen: its preview loads, unless it has.
    ChatPreviewSeen(chat_preview::Shared),
    /// A file's preview loaded, or didn't.
    ChatPreviewFetched(String, Result<chat_preview::Fetched, chat_preview::Failure>),
    /// Loads a file's preview again after it broke too often.
    ChatPreviewAgain(chat_preview::Shared),
    /// Shows a picture sent in chat full size over the window.
    ChatPreviewOpen(chat_preview::Shared),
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
    ChatDownloadTo(String, Result<Option<PathBuf>, String>),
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
    /// Nothing that a lost connection ended on this server goes live again by itself.
    StayOffAir(hub::SessionId),
    /// Your answer to the card about shares that ended on this server: share them again, or
    /// leave it.
    EndedShares(hub::SessionId, bool),
    /// Stops one share, or with `None` every one.
    StopSharing(Option<u64>),
    /// Lets somebody watch a share on this server, or turns them away.
    DecideViewer(hub::SessionId, u64, u16, bool),
    /// Turns one running share's system audio on or off.
    ShareSystemAudio(u64, bool),
    /// Shows or hides your own picture of one share, or of every one.
    PreviewShare(Option<u64>, bool),
    RecordTrace,
    StopTrace,
    TraceSaved(Result<PathBuf, String>),
    CopyTracePath,
    /// Settings > General: debug detail in the log file.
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
    /// A click on a member, with what the keys held make of it.
    SelectMember(u16, Pick),
    ClearSelection,
    /// Moves clients into a channel; your own client joins it instead.
    MoveMembers(Vec<u16>, u64),
    /// Moves everybody in your channel to this one, you included.
    MoveYourChannel(u64),
    /// Opens the field on your own row for a name to go by until you leave the server.
    OpenPassingName,
    PassingName(String),
    SubmitPassingName,
    /// The field lost the keyboard: a name that can be used is taken all the same.
    LeavePassingName,
    CancelPassingName,
    OpenPoke(u16),
    /// Opens the poke dialog for everybody picked.
    PokePeople(Vec<u16>),
    /// Switches the member menu to someone's Stats page and asks the server for them.
    MemberStats(u16),
    PokeText(String),
    SubmitPoke,
    CancelPoke,
    /// Asks for the message to be away with on the server on screen.
    OpenAway,
    AwayText(String),
    SubmitAway,
    CancelAway,
    /// You are back.
    ComeBack,
    /// Switches the channel menu to About Channel and asks the server for its description.
    AboutChannel(u64),
    /// Closes somebody's pokes, by the key of their conversation as in those after it.
    DismissPoke(String),
    /// Moves the field for a reply to somebody's card.
    PokeReplyTo(String),
    /// What you write back on the card that has the field.
    PokeReply(String),
    /// Sends it, and closes the card.
    SendPokeReply,
    /// Opens the private chat with them instead, and closes the card.
    OpenPokeChat(String),
    /// Asks to kick or ban these clients; nothing happens until it's confirmed.
    OpenModeration(Vec<u16>, client::Moderation),
    ModerationReason(String),
    ModerationBan(Option<u64>),
    SubmitModeration,
    CancelModeration,
    /// Opens the dialog with these people's groups.
    OpenGroups(Vec<u16>),
    CloseGroups,
    GroupsTab(ui::GroupsTab),
    GroupQuery(String),
    /// Enter in the search: ticks the group that is meant, if that is clear.
    GroupSubmit,
    ToggleServerGroup(u64),
    PickChannelGroup(u64),
    Install,
    Installed(Result<(), updater::Stopped>),
    /// Closes the install dialog; `true` also stops it asking at launch.
    DeclineInstall(bool),
    InstallRemember(bool),
    RedoSetup,
    CancelSetup,
    /// Text chat: writing, sending, and what the chat shows.
    Chat(chat::Action),
}
