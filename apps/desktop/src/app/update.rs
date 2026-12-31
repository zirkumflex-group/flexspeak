//! What is done about each message. The message says what it asks for ([`Message`]); a longer
//! answer is a method in the file of its topic.

use std::sync::Arc;
use std::time::Instant;

use super::account::SignInField;
use crate::alerts::Source;
use crate::{
    AWAY_LENGTH, App, Message, SettingsPage, Tab, Task, chat, chat_preview, client, memory_log,
    monster, profiler, settings, shortcuts, sounds, streaming, trace_message, ui, updater,
};

/// Where the project lists what is counted and sent, one by one.
const WHAT_IS_SENT: &str =
    "https://github.com/zirkumflex-group/flexspeak#usage-data-and-problem-reports";

impl App {
    pub(crate) fn update(&mut self, message: Message) -> Task {
        // The nickname field keeps its text when it loses the keyboard.
        if !self.ui.nickname.focused && self.nickname_edited() && self.nickname_error.is_none() {
            self.commit_nickname();
        }
        let session = self.monster.session.clone();
        let cans = self.monster.cans.len();
        let signing_in = self.sign_in_field();
        // Opened like any other page, Profile leaves the keyboard to the search as they do.
        let only_opened = matches!(message, Message::OpenSettings(_));
        trace_message(&message);
        let mut task = self.update_inner(message);
        // A sign-in step that comes up is ready to type into.
        if let field = self.sign_in_field()
            && field != signing_in
            && !only_opened
            && let Some(edit) = field.map(|field| match field {
                SignInField::Email => &mut self.ui.monster_email,
                SignInField::Code => &mut self.ui.monster_login_code,
                SignInField::Username => &mut self.ui.monster_name,
            })
        {
            edit.focused = true;
            // Of two fields that want the cursor, the first on the page would get it.
            self.ui.settings_search.focused = false;
        }
        if self.reveal_unseen() {
            task = Task::batch([task, self.finish_reveal()]);
        }
        if let Some(restart) = self.restart_unasked() {
            task = Task::batch([task, restart]);
        }
        // A can added, or the collection arriving, moves when the level falls low.
        if self.monster.cans.len() != cans {
            self.watch_caffeine();
        }
        // Whatever the message added to a conversation goes to the history on disk.
        self.chat_persist();
        self.settle_notices();
        // Signing in or out of the collection server starts or stops settings sync.
        if self.monster.session != session {
            if std::mem::take(&mut self.monster.deleted) {
                self.account_deleted();
            }
            // A question about the account that was signed in.
            self.ui.account_delete = false;
            if self.monster.session.is_some() {
                self.alerts.recover(Source::Account);
            } else if self.monster.gate_problem.is_some() {
                // The server ended it: signing out and deleting the account leave no problem.
                self.tell_signed_out();
            }
            // Other people's levels belong to the account that asked for them.
            self.levels.clear();
            let now = Instant::now();
            // So do the server its backend keeps channel history for, and what was on its way
            // there; each channel is read again for the account signed in.
            self.chat_server.reset();
            for session in &mut self.sessions {
                session.share.set(false, 0, now);
            }
            let sync = if self.monster.session.is_some() && self.setup_starts_from_account() {
                self.read_account_settings()
            } else if self.monster.session.is_some() {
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
            Message::SetupNext => return self.setup_next(),
            Message::SetupBack => self.setup_back(),
            Message::SetupNameEntered => return self.setup_name_entered(),
            Message::SetupSignIn => return self.setup_sign_in(),
            Message::SetupReadAccount => return self.setup_read_account(),
            Message::TeamSpeak(msg) => return self.update_teamspeak(msg),
            Message::Identity(msg) => return self.update_identity(msg),
            Message::SetupRemember(on) => self.setup.remember = Some(on),
            Message::RequestPermission(kind) => return self.request_permission(kind),
            Message::PermissionDone(kind, result) => self.permission_done(kind, result),
            Message::OpenPermissionSettings(kind) => return self.open_permission_settings(kind),
            Message::DismissAlert(id) => self.dismiss_alert(id),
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
            Message::AudioProcessing(options) => self.set_audio_processing(options),
            Message::Transmission(settings) => self.set_transmission(settings),
            Message::RecordShortcut(binding) => self.record_shortcut(binding),
            Message::CancelRecording => self.end_recording(),
            Message::ExtraModifiers(on) => {
                self.end_recording();
                self.keybind_draft.extra_modifiers = on;
                self.save_keybinds();
            }
            Message::Whisper(msg) => return self.update_whisper(msg),
            Message::Contacts(msg) => return self.update_contacts(msg),
            Message::Recorded(recorded) => return self.shortcut_recorded(recorded),
            Message::StartOver => self.start_over(),
            Message::CopyErrorLog => return Task::Copy(self.alerts.history_text()),
            Message::ClearErrorLog => self.alerts.clear_history(),
            Message::SettingsWritten(result) => self.settings_written(result),
            Message::ShowTab(tab) => return self.show_tab(tab),
            Message::OpenSettings(page) => {
                if self.onboarding.is_none() {
                    self.open_settings(page);
                    if page == SettingsPage::Profile {
                        return self.connect_backend();
                    }
                }
            }
            Message::OpenSignIn => {
                return self.update_inner(Message::OpenSettings(SettingsPage::Profile));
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
            Message::MonsterAdd(flavour) => return self.monster_add(flavour),
            Message::MonsterRevealTick => return self.monster_reveal_tick(),
            Message::MonsterRevealSkip => return self.monster_reveal_skip(),
            Message::MonsterReplay(identity) => self.monster_replay(identity),
            Message::UnboxTick => return self.advance_unboxing(),
            Message::MonsterSelect(code) => {
                self.monster.selected = Some(code);
                self.ui.monster.viewing = None;
                self.ui.monster.show_stage = true;
            }
            Message::MonsterMore => self.monster.shown += monster::PAGE,
            Message::MonsterShow(section) => {
                self.ui.monster.leave();
                // The month looked at stays for a visit to somebody's board and back.
                let visit = |section| matches!(section, monster::Section::Person(_));
                if !visit(section) && !visit(self.monster.section) {
                    self.ui.monster.month = None;
                }
                self.monster.shown = monster::PAGE;
                let effects = self.monster.show(section);
                return self.monster_effects(effects);
            }
            Message::MonsterReload => return self.connect_backend(),
            Message::Monster(action) => return self.monster_action(action),
            Message::MonsterAnswer(answer) => return self.monster_answer(answer),
            Message::MonsterRanking(ranking) => {
                self.ui.monster.month = None;
                let effects = self.monster.rank(ranking);
                return self.monster_effects(effects);
            }
            Message::MonsterMonth(month) => return self.monster_month(month),
            Message::MonsterHidden(hidden) => {
                let effects = self.monster.hide(hidden);
                return self.monster_effects(effects);
            }
            Message::Extra(extra, on) => return self.switch_extra(extra, on),
            Message::ExtraOpen(extra) => return self.open_extra(extra),
            Message::MonsterWarm => return self.monster_warm(),
            Message::CaffeineOptionsOpen(open) => {
                self.ui.caffeine_options = open;
                self.save_caffeine();
                if open {
                    // They unfold under what may be the window's last line.
                    let rows = "monster-caffeine-options".to_owned();
                    return Task::ScrollTo("monster-scroll-overview", rows);
                }
            }
            Message::CaffeineOptions(options) => self.set_caffeine_options(options),
            Message::AnnounceCards(on) => self.set_announce_cards(on),
            Message::CaffeineWeight(weight) => self.set_caffeine_weight(weight),
            Message::CaffeineLow => self.tell_caffeine_low(),
            Message::CaffeineLowClose(add) => {
                self.caffeine_low = false;
                if add {
                    self.close_settings();
                    return self.update(Message::ShowTab(Tab::Monster));
                }
            }
            Message::CaffeineAsk(query) => return self.ask_levels(query),
            Message::CaffeineLevels(result) => return self.take_caffeine_levels(result),
            Message::MonsterSignInTyped => return self.monster_sign_in_typed(),
            Message::SettingsSyncChoice(choice) => return self.settings_sync_choice(choice),
            Message::SettingsSyncAnswer(answer) if self.setup_starts_from_account() => {
                self.account_settings_read(answer);
            }
            Message::SettingsSyncAnswer(answer) => return self.settings_sync_answer(answer),
            Message::DataNoticeOk => self.data_notice_ok(),
            Message::RecapCount(on) => self.set_usage_data(on),
            Message::RecapDeleteAsk(open) => self.ui.recap_delete = open,
            Message::RecapDelete => {
                self.ui.recap_delete = false;
                self.alerts.begin(Source::UsageData);
                if !self.recap.delete() {
                    self.usage_data_not_deleted();
                }
            }
            Message::RecapAnswer(generation, answer) => {
                return self.recap_answered(generation, answer);
            }
            Message::ProblemReports(on) => self.set_problem_reports(on),
            Message::ReportsSent(outcome) => self.reports.sent(outcome, Instant::now()),
            Message::AccountDeleteAsk(open) => self.account_delete_ask(open),
            Message::ChatClearAsk(open) => self.chat_clear_ask(open),
            Message::ChatOlder(id, lines) => self.chat_older(id, lines),
            Message::ChatFoundSeen(line) => {
                self.ui.chat_found.take_if(|found| *found == line);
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
            Message::ChatFileCancel(file) => return self.chat_file_cancel(file),
            Message::ChatFileRoomReturned => {}
            Message::ChatFileRetry(file) => return self.chat_file_retry(file),
            Message::ChatFileCopy(file) => return self.chat_file_copy(file),
            Message::ChatPreviewSeen(shared) => {
                let jobs = self.previews.seen(&shared, Instant::now());
                return self.chat_preview_jobs(jobs);
            }
            Message::ChatPreviewFetched(token, result) => {
                return self.chat_preview_fetched(token, result);
            }
            Message::ChatPreviewAgain(shared) => return self.chat_preview_again(&shared),
            Message::ChatPreviewOpen(shared) => return self.chat_preview_open(&shared),
            Message::ChatPreviewFull(token, picture) => self.previews.full(&token, picture),
            Message::ChatPreviewClose => self.previews.close(),
            Message::ChatPreviewExpand(token) => self.previews.toggle(&token),
            Message::ChatPreviewCopy(token) => return self.chat_preview_copy(token),
            Message::ChatFileLink(link) => {
                // Only Files' own pages, as the cards link.
                if link.starts_with(&format!("{}/", chat_preview::ORIGIN)) {
                    return Task::OpenUrl(link);
                }
            }
            Message::ChatDownload(shared) => return self.chat_download(shared),
            Message::ChatDownloadOpened(token, grant) => {
                if let Some(name) = self.previews.opened(&token, grant) {
                    return Task::SaveChatFile { token, name };
                }
                self.chat_download_stopped(&token);
            }
            Message::ChatDownloadTo(token, Err(why)) => {
                self.previews.no_place(&token, why);
                self.chat_download_stopped(&token);
            }
            Message::ChatDownloadTo(token, Ok(path)) => return self.chat_download_to(token, path),
            Message::ChatDownloadProgress(token, got, total) => {
                self.previews.progress(&token, got, total);
            }
            Message::ChatDownloaded(token, result) => return self.chat_downloaded(token, result),
            Message::ChatDownloadStop(token) => self.previews.stop(&token),
            Message::ChatDownloadReveal(token) => return self.chat_download_reveal(token),
            Message::SettingsSearch(query) => self.search_settings(query),
            Message::SettingsTargetSeen(jump) => {
                if matches!(self.ui.settings_target, Some((_, current)) if current == jump) {
                    self.ui.settings_target = None;
                }
            }
            Message::RefreshStreams => {
                self.begin_alert(Source::StreamDiscovery);
                self.command(client::Command::RefreshStreams);
            }
            Message::WatchStream(id) => self.watch_stream(id),
            Message::StopWatching(id) => self.stop_watching(id),
            Message::FocusStream(id) => {
                self.server_mut().streaming.focus(&id);
                self.keep_arrangement();
            }
            Message::HideOtherStreams(hidden) => {
                self.server_mut().streaming.others_hidden = hidden;
                self.keep_arrangement();
            }
            Message::ShowOthers => self.show_others(),
            // It plays on, as the others do when they are hidden together. The bar it was
            // hidden from goes with it.
            Message::HideStream(id) => {
                self.server_mut().streaming.hide(&id);
                self.ui.stream_hover.take_if(|hovered| *hovered == id);
            }
            Message::ShowStream(id) => self.show_stream(id),
            Message::StreamAlone(id) => self.stream_alone(id),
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
            Message::StreamLayout(Some(strip)) => self.lay_out_streams(strip),
            Message::SwapStreams(from, to) => {
                self.server_mut().streaming.swap(&from, &to);
                self.keep_arrangement();
            }
            Message::StreamVolume(stream, percent) => self.set_stream_volume(stream, percent),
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
            Message::ShareMenu(menu) => return self.open_share_menu(menu),
            Message::ToggleStreamStats => {
                self.server_mut().streaming.show_stats = !self.server().streaming.show_stats;
                self.save_stream_view();
            }
            Message::OpenShare(key) => return self.open_share(key),
            Message::CloseShare => {
                self.remember_share();
                self.close_share();
            }
            Message::ShareQuality(quality) => self.set_share_quality(quality),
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
            Message::ShareGroup(group) => return self.pick_share_group(group),
            Message::ShareAccess(access) => self.set_share_access(access),
            Message::RefreshShareSources => return self.refresh_share_sources(),
            Message::ShareSources(result) => return self.share_sources_found(result),
            Message::ShareSource(source) => return self.pick_share_source(source),
            Message::SharePreview(source, still) => {
                let sharing = &mut self.server_mut().streaming.sharing;
                sharing.finish_preview(&source, still);
            }
            Message::ShareAudio(audio) => return self.set_share_audio(audio),
            Message::StreamingHardwareAv1(on) => self.set_hardware_av1(on),
            Message::StreamingFastCapture(on) => self.set_fast_capture(on),
            Message::ShareAudioOutput(device) => self.set_share_output(device),
            Message::StartSharing => {
                let sharing = &self.server().streaming.sharing;
                if let Some(source) = sharing.selected.clone() {
                    let access = sharing.access;
                    return self.start_share(source, access, true);
                }
            }
            Message::ShareSound(on) => self.remember_share_sound(on),
            Message::QuickShare(source) => return self.quick_share(source),
            Message::RefreshQuickSources => return self.refresh_quick_sources(),
            Message::QuickSources(result) => {
                memory_log::quick_check();
                self.ui.quick_checking = false;
                self.ui.quick_sources = result.unwrap_or_default();
            }
            Message::ShareAgain(id, found) => self.shares_found(id, found),
            Message::StayOffAir(id) => self.end_reshare(id),
            Message::EndedShares(id, true) => return self.share_ended_again(id),
            Message::EndedShares(id, false) => {
                if let Some(session) = self.session_mut(id) {
                    session.ended_shares = None;
                }
            }
            Message::StopSharing(key) => {
                if let Some(id) = self.active {
                    self.stop_sharing(id, key);
                }
            }
            Message::StopSharingOn(id) => self.stop_sharing(id, None),
            Message::DecideViewer(id, key, viewer, allow) => {
                self.send_to(id, client::Command::DecideViewer(key, viewer, allow));
            }
            Message::ShareSystemAudio(key, on) => return self.share_system_audio(key, on),
            Message::PreviewShare(key, on) => {
                self.command(client::Command::PreviewSharing(key, on));
            }
            Message::RecordTrace => self.record_trace(),
            Message::StopTrace => return self.stop_trace(),
            Message::TraceSaved(result) => self.trace_saved(result),
            Message::CopyTracePath => {
                if let Some(path) = &self.trace_path {
                    return Task::Copy(path.display().to_string());
                }
            }
            Message::DebugLogging(on) => self.set_debug_logging(on),
            Message::InterfaceSize(percent) => self.set_interface_size(percent),
            Message::OpenLogFolder => {
                if let Some(folder) = self.log_folder.clone() {
                    let _ = std::fs::create_dir_all(&folder);
                    self.open_folder(&folder, None);
                }
            }
            Message::SaveDiagnostics => return self.save_diagnostics(),
            Message::DiagnosticsSaved(result) => self.diagnostics_saved(result),
            Message::UsageTick => return self.usage_tick(),
            Message::Address(value) => {
                if self.idle() {
                    self.enter_setup_address(value);
                    self.settings_message = None;
                    self.onboarding_error = None;
                }
            }
            Message::Nickname(value) => {
                self.nickname = value;
                self.nickname_error = None;
                self.onboarding_error = None;
            }
            Message::CommitNickname => self.commit_nickname(),
            Message::Password(value) => self.password = value,
            Message::ChannelPassword(value) => self.server_mut().channel_password = value,
            Message::Input(chosen) => {
                self.input = chosen;
                self.devices_chosen();
            }
            Message::Output(chosen) => {
                self.output = chosen;
                self.devices_chosen();
            }
            Message::ReadDevices => return self.read_devices(),
            Message::DevicesRead(read) => self.devices_read(read),
            Message::Connect(index) => return self.connect(index),
            Message::AddServer => self.add_server(),
            Message::EditServer(index) => self.edit_server(index),
            Message::EditIdentity(index) => return self.edit_identity(index),
            Message::ServerMore(open) => {
                if let Some(editor) = &mut self.server_editor {
                    editor.more = open;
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
            Message::ServerAddress(value) => self.server_address_typed(value),
            Message::ServerPassword(value) => {
                if let Some(editor) = &mut self.server_editor {
                    editor.password = value;
                }
            }
            Message::ServerIdentity(id) => {
                if let Some(editor) = &mut self.server_editor {
                    editor.identity = id;
                }
            }
            Message::PickServerIcon => return self.pick_server_icon(),
            Message::ServerIconFile(pick, path) => return self.server_icon_file(pick, path),
            Message::ServerIconRead(pick, read) => self.server_icon_read(pick, read),
            Message::RoleIcons(id, here, missing) => self.role_icons_read(id, here, missing),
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
            Message::ServerAutoConnect(on) => {
                if let Some(editor) = &mut self.server_editor {
                    editor.auto_connect = on;
                }
            }
            Message::AutoConnect => return self.auto_connect(),
            Message::DefaultChannel(channel) => self.choose_default_channel(channel),
            Message::ServerRemember(on) => {
                if let Some(editor) = &mut self.server_editor {
                    editor.remember = on;
                }
            }
            Message::PromptPassword(value) => {
                if let Some(prompt) = self.server_password_prompts.front_mut() {
                    prompt.password = value;
                    prompt.error = None;
                }
            }
            Message::PromptRemember(on) => {
                if let Some(prompt) = self.server_password_prompts.front_mut() {
                    prompt.remember = on;
                }
            }
            Message::SubmitPromptPassword => return self.submit_prompt_password(),
            Message::CancelPromptPassword => {
                self.server_password_prompts.pop_front();
                self.focus_password_prompt();
            }
            Message::SubmitServer => return self.submit_server(),
            Message::CancelServer => self.server_editor = None,
            Message::RemoveServer => self.remove_server(),
            Message::TestAudio => return self.start(true),
            Message::Reconnect(id) => {
                self.send_to(id, client::Command::Reconnect);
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
            Message::TrayDisconnect => self.tray_disconnect(),
            Message::TrayQuit => return self.quit_or_ask(),
            Message::StopServer(id) => self.leave_server(id),
            Message::SwitchServer(id) => self.switch_server(id),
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
            Message::FindMe(id) => return self.find_me(id),
            Message::FoundMeSeen(find) => self.ui.found_me &= self.ui.finds != find,
            Message::MicNoticeMute => self.mic_notice_mute(),
            Message::Join(id) => return self.join_channel(id),
            Message::SubmitChannelPassword => self.submit_channel_password(),
            Message::CancelChannelPassword => {
                self.server_mut().expected_channel = None;
                self.server_mut().password_channel = None;
                self.server_mut().password_error = None;
                self.server_mut().channel_password.clear();
            }
            Message::Updater(event) => {
                if matches!(event, updater::Event::Dismiss) {
                    self.ui.update_notes = false;
                }
                if matches!(event, updater::Event::Restart) {
                    return self.restart_or_ask();
                }
                return self.update_software(event);
            }
            Message::Resume => return self.resume(),
            // They may have left between the press and its release.
            Message::SelectMember(id, _) if self.find_member(id).is_none() => {}
            Message::SelectMember(id, pick) => self.select_member(id, pick),
            Message::ClearSelection => self.server_mut().selected_members.clear(),
            Message::MoveMembers(ids, channel) => return self.move_members(ids, channel),
            Message::MoveYourChannel(channel) => {
                let (ids, _) = self.your_channel_moves();
                return self.move_members(ids, channel);
            }
            Message::OpenPassingName => return self.open_passing_name(),
            Message::PassingName(typed) => self.type_passing_name(&typed),
            Message::SubmitPassingName => return self.submit_passing_name(false),
            Message::LeavePassingName => return self.submit_passing_name(true),
            Message::CancelPassingName => self.server_mut().passing_name = None,
            Message::MemberStats(id) => self.open_member_stats(id),
            Message::OpenPoke(id) => return self.update(Message::PokePeople(vec![id])),
            Message::PokePeople(ids) => return self.poke_people(ids),
            Message::PokeText(value) => {
                if let Some(draft) = &mut self.server_mut().poke {
                    draft.message = chat::untabbed(&value).chars().take(100).collect();
                }
            }
            Message::SubmitPoke => self.submit_poke(),
            Message::CancelPoke => self.server_mut().poke = None,
            Message::OpenAway => {
                if self.live() {
                    self.server_mut().away_draft = Some(String::new());
                    return Task::Focus(ui::Field::AwayMessage);
                }
            }
            Message::AwayText(value) => {
                if let Some(draft) = &mut self.server_mut().away_draft {
                    *draft = value.chars().take(AWAY_LENGTH).collect();
                }
            }
            Message::SubmitAway => {
                if let Some(draft) = self.server_mut().away_draft.take() {
                    self.set_away(Some(draft.trim().to_owned()));
                }
            }
            Message::CancelAway => self.server_mut().away_draft = None,
            Message::ComeBack => self.set_away(None),
            Message::AboutChannel(id) => self.ask_about_channel(id),
            Message::DismissPoke(key) => {
                self.close_poke(&key);
            }
            Message::PokeReplyTo(key) => {
                self.server_mut().pokes.reply_to(&key);
                self.ui.poke_reply.focused = true;
            }
            Message::PokeReply(text) => {
                let text = chat::fitting(&text).to_owned();
                self.server_mut().pokes.write(text);
            }
            Message::SendPokeReply => self.send_poke_reply(),
            Message::OpenPokeChat(key) => self.open_poke_chat(&key),
            Message::OpenModeration(ids, action) => return self.open_moderation(ids, action),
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
            Message::SubmitModeration => self.submit_moderation(),
            Message::CancelModeration => self.server_mut().moderation = None,
            Message::OpenGroups(ids) => return self.open_groups(ids),
            Message::CloseGroups => self.server_mut().group_edit = None,
            Message::GroupsTab(tab) => {
                if let Some(draft) = &mut self.server_mut().group_edit {
                    draft.tab = tab;
                    draft.query.clear();
                }
            }
            Message::GroupQuery(query) => {
                if let Some(draft) = &mut self.server_mut().group_edit {
                    draft.query = query;
                }
            }
            Message::GroupSubmit => return self.submit_group(),
            // The default group is everybody's who has no other.
            Message::ToggleServerGroup(group)
                if (self.server().state.server_groups.iter())
                    .any(|one| one.id == group && one.default) => {}
            Message::ToggleServerGroup(group) => self.toggle_server_group(group),
            Message::PickChannelGroup(group) => self.pick_channel_group(group),
            Message::Install => return self.install(),
            Message::Installed(result) => return self.installed(result),
            Message::InstallRemember(remember) => self.install_remember = remember,
            Message::DeclineInstall(forever) => self.decline_install(forever),
            Message::RedoSetup => self.redo_setup(),
            Message::CancelSetup => self.cancel_setup(),
            Message::Appearance(appearance) => self.set_appearance(appearance),
            Message::Chat(action) => return self.chat_action(action),
            Message::OpenSettingsFolder => self.open_settings_folder(),
            Message::OpenUserVolume(id) => self.open_user_volume(id),
            Message::UserVolume(percent) => self.set_user_volume(percent),
            Message::UserEvenOut(on) => {
                if let Some(uid) = self.ui.user_volume.as_ref().map(|t| t.uid.clone()) {
                    self.change_user_audio(uid, |audio| audio.even_out = on);
                }
            }
            Message::EvenOutVoices(on) => self.set_even_out_voices(on),
            Message::EvenOutStreams(on) => {
                self.set_even_out_streams(on);
                self.save_preference(
                    |saved| saved.even_out_streams = on,
                    "Evening out streams applies for now but was not saved",
                );
            }
            Message::LowerStreams(on) => self.set_lower_streams(on),
            // Saved here rather than on every step of the slider.
            Message::CloseUserVolume => {
                if self.ui.user_volume.take().is_some() {
                    self.save_user_audio();
                }
            }
            Message::ToggleUserMute(id) => self.toggle_user_mute(id),
            Message::MutePeople(ids, muted) => self.mute_people(ids, muted),
            Message::ToggleAutoWatch(id) => self.toggle_auto_watch(id),
            Message::SoundVolume(percent) => {
                self.sounds.volume = percent.min(100);
                self.sounds_unsaved = true;
            }
            Message::SoundPack(pack) => {
                self.sounds.pack = pack;
                self.save_sounds();
            }
            Message::FindSounds => {
                return Task::Perform(Box::new(|| {
                    Message::SoundsFound(Arc::new(sounds::Bank::installed()))
                }));
            }
            Message::SoundsFound(bank) => self.sound_bank = bank,
            Message::SoundGroup(group, on) => {
                self.sounds.set_group(group, on);
                self.save_sounds();
            }
            Message::SoundOn(sound, on) => {
                self.sounds.set_sound(sound, on);
                self.save_sounds();
            }
            Message::LogSearch(open) => self.search_log(open),
            Message::LogQuery(query) => self.server_mut().log.set_query(query),
            Message::LogPerson(person) => {
                self.server_mut().log.set_person(person);
                self.ui.log_people = false;
            }
            Message::LogPeople => self.ui.log_people = !self.ui.log_people,
            Message::LogClear => self.server_mut().log.clear_filter(),
            Message::LogOpen(open) => self.set_log_open(open),
            Message::SaveLog => self.save_log(),
            // The large chat is always open: its keys go to the message box and leave it again.
            Message::ChatOpen(open) if self.chat_fills() => {
                self.ui.chat_input.focused = open && self.live();
            }
            Message::ChatOpen(open) => self.open_chat(open),
            Message::SaveChatHeight => self.save_chat_height(),
            Message::LargeChat(address, on) => self.switch_large_chat(&address, on),
            Message::SaveSideWidth => self.save_side_width(),
            Message::PreviewSound(sound) => self.preview_sound(sound),
            Message::SoundCues(on) => self.set_sound_cues(on),
            Message::HideSystemClients(on) => self.set_hide_system_clients(on),
            Message::HideUnjoinedStreams(on) => self.set_hide_unjoined_streams(on),
            Message::ToggleSubscribeAll => self.toggle_everyone(),
            Message::ToggleChannel(id) => {
                if !self.server_mut().collapsed_channels.remove(&id) {
                    self.server_mut().collapsed_channels.insert(id);
                }
                self.save_tree();
            }
            Message::ToggleSection(id) => self.toggle_section(id),
            Message::ShowEmptyChannels(on) => self.show_empty_channels(on),
            Message::ToggleClient(id) => self.toggle_client(id),
            Message::Close => match self.close_button() {
                settings::CloseButton::HideToTray if self.any_server() => self.hide_window(),
                settings::CloseButton::Ask if self.any_server() => self.ask_to_close(),
                _ => return self.quit_or_ask(),
            },
            Message::CloseRemember(remember) => self.close_remember = remember,
            Message::CloseChoice(choice) => return self.close_choice(choice),
            Message::RestartAnyway => return self.restart_to_update(),
            Message::SetCloseButton(choice) => self.save_preference(
                |saved| saved.close_button = choice,
                "The close choice applies for now but was not saved",
            ),
            Message::TellOfMessages(on) => self.set_message_notices(on),
            Message::MicStart(start) => self.set_mic_start(start),
            Message::MutedNotice(on) => self.set_muted_notice(on),
            Message::MicOnNotice(on) => self.set_mic_on_notice(on),
            Message::ShareAfterUpdate(on) => self.set_share_after_update(on),
            Message::MicNoticeClose => {
                self.ui.mic_open = None;
                self.ui.muted_talk = None;
            }
            Message::SetAutostart(wanted) => self.set_autostart(wanted),
            Message::WindowFocus(focused) => self.window_focus(focused),
            Message::OpenNotice(link) => return self.open_notice(&link),
            Message::Quit => return self.quit(),
            Message::Backend(id, event) => return self.backend(id, event),
            Message::Alert(source, detail) => self.alerts.raise(source, detail),
        }
        Task::none()
    }
}
