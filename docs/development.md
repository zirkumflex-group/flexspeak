# Development

The root `Cargo.toml` is the workspace for `apps/desktop`, its helper crates, `apps/ios/rust`, `packages/api` and the vendored protocol crates. From the root, `cargo run`, `cargo build` and `cargo test` mean the desktop app. The [backend](../packages/backend/README.md) is a workspace of its own.

| Folder | What is in it |
| --- | --- |
| `apps/desktop` | The desktop app |
| `apps/ios` | The [iPhone app](../apps/ios/README.md), in progress |
| `packages/backend` | The [server](../packages/backend/README.md) for accounts, settings sync, usage data and the Monster collection |
| `packages/api` | What the app and the backend share |
| `infra/mirror` | The [update mirror](../infra/mirror/README.md) |
| `vendor` | [Patched TeamSpeak protocol crates](../vendor/README.md) |
| `scripts` | Checks, shipping and release packaging |

## Building

`rust-toolchain.toml` pins the toolchain. Use `--locked`.

| System | You need |
| --- | --- |
| Windows | Rust's MSVC toolchain, Visual Studio C++ Build Tools, Git, CMake |
| macOS 14.2 or later | `brew install cmake pkg-config opus` |
| Ubuntu, Debian | `sudo apt-get install build-essential cmake pkg-config libasound2-dev libopus-dev libxkbcommon-dev libwayland-dev` |

```sh
cargo run --locked
```

- **Windows:** the app opens no console. For console output use `cargo run --locked -- --list-devices`. Don't set `RUSTFLAGS`: it replaces the static C runtime setting in `.cargo/config.toml`, and the link fails.
- **macOS:** `sh scripts/macos-app.sh` builds `dist/Flexspeak.app`, so permission prompts belong to the app and not the terminal. Pass `debug` for a faster build.
- **Opus** links statically: an installed one found through pkg-config, or a bundled, older copy that conceals lost packets without a neural network. `OPUS_LIB_DIR` chooses another; it names the folder that contains `lib/`. Releases build the version in `scripts/opus.json`. The log's `session start` line names the one that runs.
- **Backend address:** `FLEXSPEAK_BACKEND_URL` in `.cargo/config.toml`. `FLEXSPEAK_BACKEND_URL= cargo run` builds an app that stays offline.

## Checks

```sh
python scripts/ship.py check
```

runs CI's checks for the parts your branch changes, uncommitted files included. Output goes to `target/ship/`. Files that already passed are skipped. Single commands are quicker while you work:

```sh
cargo test --locked -p flexspeak -p flexspeak-api -p flexspeak-fluid -p flexspeak-leveler -p flexspeak-synth <name>
cargo clippy --locked -p flexspeak -p flexspeak-api -p flexspeak-fluid -p flexspeak-leveler -p flexspeak-synth --all-targets -- -D warnings
cargo test --locked -p tsclientlib -p tsproto
```

- Dependencies are optimized in debug builds too, because the UI tests spend their time there. The first build takes several minutes longer.
- Debug builds carry file and line numbers only. The root `Cargo.toml` says how to get full debug info.
- Tests against a live server or native media are skipped by default.
- A test that needs files asks `testing::folder` for a place.

## Command-line tools

```sh
cargo run --locked -- --list-devices
cargo run --locked -- --probe <server address>
cargo run --locked -- --identity-path
cargo run --locked -- --settings-path
```

`--probe` connects muted and deafened under a temporary identity, reports the server's state and the connection time, and disconnects. It never opens a microphone or plays audio. `RUST_LOG=tsproto=debug` also lists every packet.

Every run writes a [log](logs.md). `RUST_LOG=flexspeak=debug,tsclientlib=debug` adds connection detail.

## Previews

```sh
cargo run --locked -- --snap out.png --scene connected --scale 1
```

renders a screen with demo data and no window. `--list-scenes` lists them, `<name>-light` is light mode, and `--size 760x560` sets the window size. Without `--scale 1` the picture has twice the pixels in each direction. Release builds need `--features tooling`.

```sh
python scripts/scenes.py --pictures out --before
```

takes before and after pictures of the scenes that differ from `main`. It ignores what a shader paints, such as a can or a video. The first run builds a copy of `main` in `~/.fs-builds/scenes`, which takes six minutes and 5 GB.

- A scene is a function in its topic's file under `apps/desktop/src/ui/scenes/`, named in the `scenes!` list at the top of that file. Add one only for a state no other scene shows.
- `scenes/tests/fit.rs` draws every scene in five windows, one with the longest names and one in light mode, and fails where something doesn't fit.
- The clock stands still in scenes (`clock.rs`).
- A scene you render by hand uses your own settings. Point `NATIVE_VOICE_SETTINGS` at a file that doesn't exist for the defaults.

## Source map

Paths are in `apps/desktop/src/`. A module that outgrew one file is a file and a folder of the same name, and every file except `tests.rs` starts with a line that says what is in it:

```sh
grep -m2 '^//!' apps/desktop/src/app/*.rs
```

Tests are in a module's `tests.rs` or `tests/`. Tests through the whole app are in `app/tests/`, tests that press what is drawn in `ui/scenes/tests/`.

**App**

| Files | What they do |
| --- | --- |
| `main.rs` | Command line and module list |
| `app.rs`, `app/` | The app's state (`App`), everything that can happen (`message.rs`) and what is done about it (`update.rs`), with one file per topic |
| `<feature>_app.rs` | A feature's side of the app, beside what it does without it: `whisper.rs` and `whisper_app.rs` |
| `settings.rs`, `settings/`, `settings_writer.rs`, `settings_sync.rs` | The settings file, writing it, and what follows your account (`settings/synced.rs`) |
| `extras.rs` | The parts of the app with a switch in **Settings → Extras** |
| `alerts.rs`, `command_flow.rs`, `batches.rs` | [Notices and paced server commands](error-handling.md) |
| `updater.rs`, `install.rs`, `changelog.rs`, `resume.rs`, `stamp.rs` | [Updates and self-install](releases.md#in-app-updates) |
| `diagnostics.rs`, `memory_log.rs`, `reports.rs` | [Logs](logs.md) and problem reports |
| `recap.rs`, `recap/`, `recap_app.rs` | Usage data: counting, storing and sending |
| `usage.rs`, `memory.rs`, `profiler.rs`, `connection_charts.rs` | [Statistics and traces](statistics.md) |
| `notify.rs`, `tray.rs` | System notifications and the tray icon. On Windows they keep `AppUserModelId\io.venator.flexspeak` and `flexspeak-notice` under `HKCU\Software\Classes`; `--uninstall` removes both |
| `clock.rs`, `testing.rs` | The clock scenes stop, and folders for tests |

**Connection and people**

| Files | What they do |
| --- | --- |
| `client.rs`, `client/` | One server's connection: the worker, channels and groups, requests and refusals, voices, Flexspeak's own identity |
| `presence.rs` | Your nickname and away status on a server |
| `network.rs`, `pacing.rs` | Network changes, wake from sleep, voice packet priority, upload pacing |
| `identities.rs`, `identity_app.rs` | TeamSpeak identities, and changing the one a server knows you by |
| `ts3_import.rs`, `ts6_import.rs`, `teamspeak_app.rs`, `onboarding.rs`, `onboarding_app.rs` | Setup and importing from TeamSpeak |
| `contacts.rs`, `contacts_app.rs` | Friends and blocked people |
| `server_icons.rs`, `server_layout.rs` | Server pictures; a server's layout for the debug log |
| `lyl.rs`, `role_icons.rs`, `icon_downloads.rs` | The LiveYourLife [extra](controls-and-settings.md#extras): channel order, roles and icons |

**Sound**

| Files | What they do |
| --- | --- |
| `hub.rs`, `hub/` | The audio devices all servers share (`core.rs`) and each server's voices in the mix (`lines.rs`) |
| `audio.rs`, `audio/`, `audio_processing.rs`, `transmission.rs`, `native_audio.rs` | Devices, callback queues, Opus, WebRTC processing and the transmission gate |
| `devices_app.rs` | Which devices exist, which are chosen and what is wrong with them |
| `voice_memory.rs`, `voice_levels.rs`, crate `leveler` | Evening out voices and streams |
| `sounds.rs`, `sounds/`, crate `synth` | Notification sounds |
| `shortcuts.rs`, `keyboard.rs`, `push_to_talk.rs` | Global shortcuts, keyboard layouts and the push-to-talk key |
| `whisper.rs`, `whisper_app.rs` | Whisper lists |

Audio callbacks only convert and copy samples through bounded queues. Encoding, decoding and resampling run on the session worker, and the UI gets its updates through a bounded channel.

**Streams, chat and trackers**

| Files | What they do |
| --- | --- |
| `streaming/` | [Streams](streaming.md) over WebRTC: watching (`session.rs`, `rtc.rs`, `view.rs`), sharing (`publishing.rs`), capture (`publish_media/native/`) |
| `chat.rs`, `chat/`, `chat_store.rs`, `chat_share.rs` | Conversations, their file on this computer, and channel history through the backend |
| `chat_files.rs`, `folder_zip.rs`, `chat_preview.rs` | Files sent in chat, zipped folders, previews and downloads |
| `large_chat.rs` | Which servers show the chat in place of the stage |
| `trackers.rs`, `trackers/` | What every tracker shares: habits and levels over time |
| `monster.rs`, `monster/`, `backend_api.rs` | The [Monster collection](monster.md) and the calls to the backend |

**Interface** (`ui/`, see the [design system](design-system.md))

| Files | What they do |
| --- | --- |
| `dispatch.rs`, `tasks.rs`, `state.rs`, `keys.rs`, `polling.rs`, `launch.rs` | How the interface runs |
| `theme.rs`, `widgets/`, `menus.rs`, `hover_list.rs`, `icons.rs`, `charts.rs` | Tokens and building blocks |
| `home/`, `rail.rs`, `sections.rs`, `members.rs`, `groups.rs`, `log.rs`, `connection.rs` | Window, sidebar and channel tree |
| `streams/`, `video.rs` | The stage |
| `chat/`, `file_lists.rs`, `file_card.rs` | The chat |
| `settings.rs`, `settings/`, `statistics.rs`, `onboarding.rs`, `modals.rs`, `notices.rs`, `updates.rs` | Pages and dialogs |
| `monster.rs`, `monster/`, `opening.rs`, `opening/`, crate `fluid` | The Monster page and a can being opened |
| `scenes.rs`, `scenes/` | The [previews](#previews) |

Two tests to know:

- `every_key_sets_off_the_shortcut_recorded_for_it` presses most keys in your keyboard layout. Run it by hand; it takes the keyboard for about a second.
- `app/tests/whisper_lists.rs` uses the lists that build 186 saved (`apps/desktop/tests/fixtures/settings-build-186.json`). Don't change that file.

## The backend contract

`packages/api` defines every call between the app and the backend, and the Monster rules both share. Both compile it, so after a change run the app's checks and the backend's (`cd packages/backend && cargo test --locked`).

What a tracker offers, such as the flavours, is a list of `tracker::Item`s built into both. The backend can [add to it or correct it](../packages/backend/README.md#the-flavours-and-other-lists) while it runs; the app fetches the list at launch and keeps it for offline use.
