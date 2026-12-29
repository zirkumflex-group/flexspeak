//! What is done every second, and what helps to find a fault: memory figures, performance traces
//! and the diagnostics file.

use std::path::PathBuf;
use std::time::Instant;

use crate::alerts::Source;
use crate::{
    App, Message, Task, audio, client, diagnostics, file_words, memory, memory_log, profiler,
    settings_writer, shortcuts, streaming,
};

/// How often the window's place is saved while it changes, so a run that doesn't end as it
/// should loses little of it.
const WINDOW_PLACE_CHECK: std::time::Duration = std::time::Duration::from_secs(60);

impl App {
    pub(super) fn usage_tick(&mut self) -> Task {
        // A shortcut another app held is taken as soon as it lets go.
        if self.key_capture.is_none()
            && self
                .shortcuts
                .as_mut()
                .is_some_and(shortcuts::Shortcuts::retry)
        {
            let (keys, whisper) = (self.keybinds.clone(), self.whisper_in_use());
            self.report_taken_shortcuts(&keys, &whisper);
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
        if now.duration_since(self.window_place_checked) >= WINDOW_PLACE_CHECK {
            self.window_place_checked = now;
            self.save_window_place();
        }
        self.take_edits();
        self.voice_memory.tick(&self.hub, now);
        for session in &mut self.sessions {
            if session.connected {
                session.connection_history.advance(now);
                session.client_history.advance(now);
            }
            // A message the server never sent back is shown after a short wait.
            let me = session
                .state
                .current
                .as_ref()
                .and_then(|channel| channel.members.iter().find(|member| member.is_self));
            let own = me.map_or(&session.nickname, |member| &member.name);
            session.chat.overdue(now, own);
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
        self.tell_of_departures(now);
        self.recognize(now);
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
        Task::batch(tasks)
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
            "default_input": device(&self.devices.input),
            "default_output": device(&self.devices.output),
            "device_trouble": format!("{:?}", self.device_trouble),
            "inputs": self.devices.inputs.iter().map(|d| &d.name).collect::<Vec<_>>(),
            "outputs": self.devices.outputs.iter().map(|d| &d.name).collect::<Vec<_>>(),
            "audio_processing": format!("{:?}", self.audio_processing),
            "transmission": format!("{:?}", self.transmission),
            "streaming": format!("{:?}", self.stream_options),
            "debug_logging": self.debug_logging,
            "sessions": sessions,
        })
    }

    pub(super) fn save_diagnostics(&mut self) -> Task {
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
                        diagnostics::save_bundle(report)
                            .map_err(|error| file_words::why_any(&error))
                    })
                    .await
                    .map_err(|e| e.to_string())
                    .and_then(|result| result)
                },
                Message::DiagnosticsSaved,
            );
        }
        Task::none()
    }

    pub(super) fn diagnostics_saved(&mut self, result: Result<PathBuf, String>) {
        self.diagnostics_saving = false;
        match result {
            Ok(path) => {
                self.alerts.recover(Source::Diagnostics);
                let folder = path.parent().unwrap_or(&path).to_path_buf();
                self.open_folder(&folder, Some(&path));
                self.diagnostics_path = Some(path);
            }
            Err(error) => self.alerts.raise(
                Source::Diagnostics,
                format!("The diagnostics couldn't be saved: {error}."),
            ),
        }
    }

    pub(super) fn set_debug_logging(&mut self, on: bool) {
        self.debug_logging = on;
        diagnostics::set_debug(on);
        self.save_preference(
            |saved| saved.debug_logging = on,
            "Debug logging applies for now but was not saved",
        );
    }

    pub(super) fn record_trace(&mut self) {
        if self.recording.is_none() && !self.trace_saving {
            self.alerts.begin(Source::Trace);
            self.trace_path = None;
            self.trace_summary = None;
            match profiler::Recording::start() {
                Ok(recording) => self.recording = Some(recording),
                Err(error) => {
                    (self.alerts).raise(Source::Trace, file_words::sentence(&error));
                }
            }
        }
    }

    pub(super) fn stop_trace(&mut self) -> Task {
        let Some(recording) = self.recording.take() else {
            return Task::none();
        };
        let report = recording.finish();
        self.trace_summary = Some(report.summary.clone());
        self.trace_saving = true;
        Task::perform(
            async move {
                let save = move || report.save().map_err(|error| file_words::sentence(&error));
                tokio::task::spawn_blocking(save)
                    .await
                    .map_err(|e| e.to_string())
                    .and_then(|result| result)
            },
            Message::TraceSaved,
        )
    }

    pub(super) fn trace_saved(&mut self, result: Result<PathBuf, String>) {
        self.trace_saving = false;
        match result {
            Ok(path) => {
                self.trace_path = Some(path);
                self.alerts.recover(Source::Trace);
            }
            Err(error) => self.alerts.raise(Source::Trace, error),
        }
    }
}
