# Working on the desktop app

The root `Cargo.toml` is the workspace for `apps/desktop`, its `fluid`, `leveler` and `synth` crates, `packages/api` and the vendored protocol crates, with one `Cargo.lock` and one `target/`. `cargo run`, `cargo build` and `cargo test` from the root mean the desktop app. The backend is a workspace of its own; see [`packages/backend/README.md`](../packages/backend/README.md).

## Building

The toolchain is pinned in `rust-toolchain.toml`. Use `--locked`. The first build downloads the pinned protocol repository and its declarations submodule.

libopus links statically. The binding finds an installed libopus through pkg-config where available, or builds its bundled copy with CMake. To choose an installed build, set `OPUS_LIB_DIR` to the directory that contains its `lib/` directory. The bundled fallback is older than current libopus and fills in lost packets without a neural network. `.cargo/config.toml` sets what CMake 4 needs to build it. Release builds use the Opus version, checksum and options in `scripts/opus.json` instead (see [releases](releases.md#automation)). On Windows and macOS WebRTC brings an Opus of its own as well, and the linker would take that one for everything; `apps/desktop/build.rs` puts the one in `OPUS_LIB_DIR` first. The log's `session start` line names the version that runs (`opus`).

On macOS, `sh scripts/macos-app.sh` builds `dist/Flexspeak.app`, ad-hoc signed with the microphone usage description, so permission prompts belong to the app rather than the terminal. Pass `debug` for a faster development build. CPAL needs macOS 14.2 or later.

On Windows the app is a GUI-subsystem executable, so a release launch opens no console; use `cargo run --locked -- --list-devices` for console output. The prebuilt libwebrtc uses the static C runtime, and `.cargo/config.toml` builds the app the same way. Don't set `RUSTFLAGS`: it replaces that setting, and the link fails. The executable then imports only Windows system DLLs.

## Checks

```sh
python scripts/ship.py check
```

runs what CI runs, for the parts the branch changes (uncommitted files included): formatting, Clippy and tests for the app (Clippy beside the running tests), the backend and the update mirror, and the release scripts' own tests. The patched TeamSpeak library's tests run with the app's when `vendor/` changed. The output goes to `target/ship/`. Files that already passed aren't checked twice. While working, the single commands are quicker:

```sh
cargo test --locked -p flexspeak -p flexspeak-api -p flexspeak-fluid -p flexspeak-leveler -p flexspeak-synth <name>
cargo clippy --locked -p flexspeak -p flexspeak-api -p flexspeak-fluid -p flexspeak-leveler -p flexspeak-synth --all-targets -- -D warnings
cargo test --locked -p tsclientlib -p tsproto
```

Dependencies are built optimized in debug builds too, because the UI tests spend their time there: the first build in a new `target/` takes several minutes longer, and every test run after it a fraction. The liquid of a can being opened (`apps/desktop/fluid`), the leveler (`apps/desktop/leveler`) and what makes up the app's sounds (`apps/desktop/synth`) are crates of their own for the same reason. A debug build knows files and lines, but nothing else for a debugger, as that made every build slower; the root `Cargo.toml` says how to get it back. The live-server and native-media tests are opt-in and skipped by default. A test that needs files asks `testing::folder` for a place, which a later run deletes.

## Command-line tools

```sh
cargo run --locked -- --list-devices
cargo run --locked -- --probe ts.zirkumflex.io
cargo run --locked -- --identity-path
cargo run --locked -- --settings-path
```

`--probe` connects muted and deafened under an identity made for the occasion, reports server state and how long connecting took, then disconnects. It never opens a microphone or plays audio. With `RUST_LOG=tsproto=debug` it also lists every packet of the connection by type and number. Every run of the client writes a log; `AGENTS.md` describes where and what it holds. `RUST_LOG=flexspeak=debug,tsclientlib=debug` adds connection detail; don't share logs that contain private server details.

## Previews

```sh
cargo run --locked -- --snap out.png --scene connected --scale 1
```

renders a screen headlessly with demo data. `--list-scenes` lists every scene, and `-light` after a scene's name shows it in light mode. Common starting points are `setup`, `home`, `servers`, `connected`, `settings-page`, `statistics`, `sharing`, `watching` and `alert`. `--size 760x560` sets the size of the window; without `--scale 1` a picture has twice its pixels in each direction. Shipped builds leave the tooling out, and `--features tooling` puts it into a release build.

```sh
python scripts/scenes.py --pictures out --before
```

says which scenes look different from `main` and takes a picture of each, before and after. It compares what the test below draws in each of its windows, without what a shader paints by itself, such as a can or a video. The first run builds a copy of `main` in `~/.fs-builds/scenes`, which takes six minutes and 5 GB; later ones take as long as a build of your own. Delete the folder whenever you like.

A scene is a function in the file of its topic under `apps/desktop/src/ui/scenes/`, named in the `scenes!` list at the top of that file. A new state gets one when no other scene shows it. More than that costs time on every test run and shows nothing new: `scenes/tests/fit.rs` draws each scene in five windows, one with the longest names and one in light mode, and fails where something doesn't fit. In a scene the clock stands still (`clock.rs`), so it looks the same on every day.

By hand, a scene shows the switches of your own settings, and the share dialog the outputs of your computer. Point `NATIVE_VOICE_SETTINGS` at a file that isn't there for the ones Flexspeak starts with, as `scenes.py` does.

## Source map

Everything here is in `apps/desktop/src/`. A module that outgrew one file is a file and a folder of the same name: `hub.rs` has what the rest of the app uses of the audio hub, `hub/` its parts. Every file but a `tests.rs` starts with a line that says what is in it, so this is the map of a folder:

```sh
grep -m2 '^//!' apps/desktop/src/app/*.rs
```

Tests of a module are in its `tests.rs`, or in a folder `tests/` by topic. Those that play something through the whole app are in `app/tests/`, and those that press what is drawn are in `ui/scenes/tests/`.

- `main.rs`: the command line and the list of modules.
- `app.rs`, `app/`: the app as a whole. `App` is all it holds, `app/message.rs` has everything that can happen as one `Message` each, and `app/update.rs` what is done about it: a short answer stands there, a longer one is a method of `App` in the file of its topic.
  - Servers: `connecting.rs`, `servers.rs` (which one is on screen), `session.rs` (what is kept for each), `server_events.rs` (what a connection reports), `saved_servers.rs`.
  - People and chat: `people.rs`, `passing_name.rs` (another name until you leave a server), `chat_panel.rs`, `chat_transfers.rs` (files), `chat_history.rs`.
  - Sound and streams: `microphone.rs`, `keybinds.rs`, `watching.rs`, `sharing.rs`, `resharing.rs` (shares that go on by themselves), `drawing.rs` (who may draw on what you share, and the tools for what you watch).
  - Account and extras: `account.rs`, `monster_page.rs`, `caffeine.rs`.
  - The window and the rest: `window.rs`, `sidebar.rs`, `notices.rs`, `preferences.rs`, `settings_file.rs`, `restart.rs`, `upkeep.rs` (every second), `trace.rs` (what the log says).
- `<feature>_app.rs`: a feature with messages of its own has its side of the app in such a file, such as `whisper_app.rs`, beside what it does without the app (`whisper.rs`).
- `ui/`: the Rune interface. See the [design system](design-system.md).
  - How it runs: `dispatch.rs` (a message on its way into the app and what follows it), `tasks.rs`, `state.rs` (what only the interface keeps, such as open menus), `keys.rs`, `polling.rs`, `launch.rs`.
  - What everything is made of: tokens in `theme.rs`, building blocks in `widgets/` (`buttons.rs`, `choices.rs`, `layout.rs`, `levels.rs`, `words.rs`), `menus.rs`, `hover_list.rs`, `icons.rs`, `charts.rs`.
  - The window and its sidebar: `home/`, with `channels.rs` and `member_rows.rs` for the tree, `voice_controls.rs` under it and `saved_servers.rs` for the start page. `rail.rs` has the servers you are on, `sections.rs` the sections of a large server's tree, `lyl.rs` LiveYourLife's, `places.rs` the tree as a menu's list of channels, `channel_info.rs` a channel's tooltip and About Channel, `members.rs` what you can do with people, `groups.rs` the dialog with somebody's groups, `log.rs` the server log at the sidebar's foot, `connection.rs` the title bar's connection reading.
  - The stage: `streams/`, with `stage.rs` for the pane, `tile.rs` for one stream, `arrange.rs` for where each goes, `controls.rs` and `overlays.rs` for what lies over a picture, `live_bar.rs` for your own shares, `share_dialog.rs`, and `drawing.rs` with `drawing/` for the tools you draw on a stream with. `video.rs` draws the pictures and `marks.rs` what is drawn on them.
  - The chat: `chat/`, with `lines.rs` for the conversation, `composer.rs` for the message box, `tabs.rs`, `filters.rs` and `head.rs` for the ways between conversations, `arrivals.rs` for what shows while it is folded away. `file_lists.rs` has the lists of files over the message box, `file_card.rs` a file's card.
  - Pages and dialogs: `settings.rs` with `settings/`, `statistics.rs`, `onboarding.rs`, `modals.rs`, `notices.rs`, `updates.rs`. `monster.rs` is the Monster page, with a file per part of it in `monster/`, and `opening.rs` a can being opened, with its choreography in `opening/` and its liquid in the crate `apps/desktop/fluid`.
  - `scenes.rs` with `scenes/`: the [previews](#previews).
- `client.rs`, `client/`: the connection worker for one server (`connection.rs`), its channels and groups as the app shows them (`tree.rs`), what is asked of it and its refusals (`requests.rs`, `refusal.rs`), the voices on it (`voices.rs`), and Flexspeak's own identity (`identity.rs`). `book_tests.rs` feeds it a server's own messages.
- `presence.rs`: the nickname you go by on a server and being away there: when to tell the server, and what its answer means.
- `network.rs`, `pacing.rs`: noticing a new network or a wake from sleep and marking voice packets for the Wi-Fi's voice class (Windows); how fast a file sent in chat may go up beside a call.
- `hub.rs`, `hub/`: the audio devices all servers share, on a thread of its own (`core.rs`), and each server's voices in the mix (`lines.rs`).
- `audio.rs`, `audio/`, `audio_processing.rs`, `transmission.rs`, `native_audio.rs`: opening the devices, the callback queues (`capture.rs`, `playback.rs`), Opus (`encoder.rs`), WebRTC processing and the transmission gate. `apps/desktop/native/audio.cpp` is the C interface to WebRTC's audio processing.
- `devices_app.rs`: which microphones and outputs there are, which are chosen, and the card about what is wrong with those in use, which the hub reports.
- `sounds.rs`, `sounds/`: the notification sounds, which event plays which, TeamSpeak's own recordings and its other sound packs. The crate `apps/desktop/synth` makes Flexspeak's own.
- the crate `apps/desktop/leveler`, `voice_memory.rs`, `voice_levels.rs`: evening out voices and streams, the file that remembers people's levels, and the log's `levels` line.
- `streaming/`: watching and sharing streams over WebRTC (see [streaming](streaming.md)). `session.rs` and `rtc.rs` watch, `view.rs` has the watched streams as the page shows them, `publishing.rs` with `publishing/` runs your shares, and `publish_media/native/` captures and sends them. `sdp.rs` has the edits to the session descriptions, `pace.rs` what a share sends when and to whom, both without a connection so their tests run anywhere.
- `streaming/draw.rs`, `streaming/draw/`: [drawing on a share](streaming.md#drawing-on-a-share). `wire.rs` has what is sent, `board.rs` keeps everybody's marks, `sheet.rs` is a viewer's side and `canvas.rs` the publisher's, `channels.rs` connects the two, and `sdp/data.rs` gets the channels past clients that don't know them. `overlay.rs` shows the marks on the shared screen, painted by `painting.rs` and `raster.rs` with the shapes in `shape.rs`, which the viewer's window draws as well. Nothing in there needs the interface. `ui/scenes/tests/drawing.rs` draws with the mouse and the keys on a made-up stream, whose streamer is a real `Canvas`, and the scenes that start with `drawing` show the tools.
- `command_flow.rs`, `batches.rs`, `alerts.rs`: paced server commands, the answers to what you ask for several people at once, and the notices (see [error handling](error-handling.md)).
- `usage.rs`, `memory.rs`, `profiler.rs`, `connection_charts.rs`: process and connection metrics, allocation accounting and traces (see [statistics](statistics.md)).
- `settings.rs`, `settings/`, `settings_writer.rs`, `settings_sync.rs`, `shortcuts.rs`, `keyboard.rs`, `push_to_talk.rs` with `push_to_talk/`, `onboarding.rs`, `ts6_import.rs`: the settings file (`settings/file.rs`), which of the settings follow your account (`settings/synced.rs`), the thread that writes it, sync through the backend, global shortcuts, which key a shortcut's name means on this keyboard layout, the push-to-talk key on Windows, and the other shortcuts on mouse buttons and in games that turn hotkeys off (raw input), and setup. `every_key_sets_off_the_shortcut_recorded_for_it` presses most keys in the computer's own layout to check that; run it by hand, as it takes those keys for about a second.
- `whisper.rs`, `whisper_app.rs`, `ts3_import.rs`: what a whisper list is and whom it reaches (also built into the iPhone app), starting (`whisper_app/talking.rs`) and editing them (`whisper_app/editor.rs`), and bringing them over from TeamSpeak. The dialog for one is in `ui/settings/whisper_editor.rs`, and the menu that adds people and channels to them is `whisper_item` in `ui/members.rs`. `app/tests/whisper_lists.rs` plays them through the whole app, with the lists build 186 saved (`apps/desktop/tests/fixtures/settings-build-186.json`), which have to stay as they are. `hub/core.rs` decides per frame where your voice goes (`Route`), and the target travels with the frame. `client/tests.rs` has one against a real server, `a_server_brings_whispers_…`, to run by hand with `NATIVE_VOICE_TEST_SERVER`.
- `extras.rs`, `ui/settings/extras_page.rs`: the parts of the app with a switch in Settings → Extras, who has which on without choosing, and what goes when one is switched off. `app/tests/extra_switches.rs` plays them through the whole app.
- `contacts.rs`, `contacts_app.rs`: friends and blocked people, and reading the ones TeamSpeak 3 has; marking somebody and importing them.
- `identities.rs`: the TeamSpeak identities brought over from TeamSpeak 3 and 6, where they are kept and how they are read. `client/identity.rs` has Flexspeak's own.
- `onboarding_app.rs`, `teamspeak_app.rs`: which steps setup has, what it saves and what Cancel puts back; and bringing over what `ts6_import.rs` reads from either TeamSpeak, in setup and in Settings. `app/tests/arrival.rs` plays setup through with made-up TeamSpeak settings.
- `identity_app.rs`: whether a server knows you, the card that asks somebody it has as a guest, and changing the identity on a server you are on, which `client.rs` does with a new connection. `app/tests/identity.rs` plays it through.
- `ui/settings.rs`, `ui/settings/`: the Settings window, with a file for each page. A page is a list of sections and a section a list of rows, each with the words search finds it by. What few people change goes into the page's `advanced` section. The scenes `identity-…`, `setup…` and `settings-…` show all of it.
- `server_icons.rs`: the servers' pictures: the ones that come with the app (`assets/servers/`), the ones people choose, and how a picture becomes a tile.
- `large_chat.rs`: which servers have the large chat in the stage's place, when it gives way to a stream, and how wide the sidebar beside it is. `page` in `ui/chat.rs` draws it; its scenes are those that start with `large-chat`, and `settings-large-chat`.
- `lyl.rs`, `role_icons.rs`, `icon_downloads.rs`: which roles of LiveYourLife say who someone is, their pictures, and fetching those from the server beside a call. The scenes `lyl`, `lyl-busy`, `lyl-marks`, `lyl-narrowed`, `lyl-empty`, `lyl-police`, `lyl-clans`, `lyl-light`, `lyl-move`, `lyl-names`, `lyl-stats`, `lyl-stats-many`, `lyl-channel-group` and `lyl-groups` (with `-search`, `-none` and `-light`) have its real channels and roles, with made-up people, clans and pictures.
- `server_layout.rs`: with debug logging on, notes a server's channels, roles and icons as the server has them, to lay a tree out by.
- `notify.rs`, `tray.rs`: system notifications with what a click on one opens, and the tray icon. Windows keeps two entries for them under `HKCU\Software\Classes`: `AppUserModelId\io.venator.flexspeak` for the name on a notification, and `flexspeak-notice` for the link a click opens. Both are written with the first notification of a run and removed by `--uninstall`.
- `chat.rs`, `chat/`, `chat_store.rs`, `chat_share.rs`, `chat_files.rs`, `folder_zip.rs`, `chat_preview.rs`: the conversations, their file on this computer, the channel history shared through the backend, the files sent in chat by way of Zirkumflex Files, the zipping of folders sent there (its `times_a_folder` test measures it), and the previews and downloads of files sent to you (drawn by `ui/file_card.rs`).
- `diagnostics.rs`, `memory_log.rs`: the log file.
- `clock.rs`: the time as the screen shows it, which a scene stops. `testing.rs`: folders for the files of the tests.
- `recap.rs` with `recap/`, `recap_app.rs`: usage data. `recap.rs` counts what goes on, `store.rs` keeps it in `recap.sqlite`, `sending.rs` decides when a day goes to the account, and `recap_app.rs` ties them to the app.
- `reports.rs`: finds crashes and problems in the logs of finished runs and sends them without names, chat or servers.
- `updater.rs`, `updater/`, `install.rs`, `changelog.rs`, `resume.rs`: in-app updates (looking for one, the download, putting it in place) and self-install (see [releases](releases.md)). `stamp.rs` reads the build number and the newest notes, which a release writes into the finished program.
- `trackers.rs`, `trackers/`: what every tracker shares: habits over days (runs, streaks, breaks, the usual hour: `habit.rs`) and the level of a substance in the blood over time (`level.rs`). Nothing in there knows about cans.
- `monster.rs`, `monster/`, `backend_api.rs`: the first tracker, the Monster can collection: signing in and the calls to the collection server (`monster/online.rs`), what its page makes of the cans (`monster/facts.rs`), what an opening tells before the card shows (`monster/clues.rs`), the flavours there are (`monster/list.rs`) and the calls to the backend. The iPhone app compiles `monster.rs` and `trackers.rs` too.

Audio callbacks only convert and copy samples through bounded queues; encoding, decoding and resampling run on the session worker. The UI receives session updates through a bounded event channel.

## The backend contract

Every call between the app and the backend is defined once in `packages/api` (crate `flexspeak-api`), and the Monster rules both sides share are in `packages/api/src/monster.rs`. What a tracker offers, such as the flavours, is a list of `tracker::Item`s: the app and the backend are built with one, the backend can add to it or correct it while it runs ([how](../packages/backend/README.md#the-flavours-and-other-lists)), and the app takes the backend's list at launch and keeps it for when it is offline. Both compile it, so a change there changes both; run the app's checks above and the backend's (`cd packages/backend && cargo test --locked`) after one.
