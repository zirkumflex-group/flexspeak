# Working on the desktop app

The root `Cargo.toml` is the workspace for `apps/desktop`, `packages/api` and the vendored protocol crates, with one `Cargo.lock` and one `target/`. `cargo run`, `cargo build` and `cargo test` from the root mean the desktop app. The backend is a workspace of its own; see [`packages/backend/README.md`](../packages/backend/README.md).

## Building

The toolchain is pinned in `rust-toolchain.toml`. Use `--locked`. The first build downloads the pinned protocol repository and its declarations submodule.

libopus links statically. The binding finds an installed libopus through pkg-config where available, or builds its bundled copy with CMake. To choose an installed build, set `OPUS_LIB_DIR` to the directory that contains its `lib/` directory. The bundled fallback is older than current libopus. With CMake 4 and the bundled sources, set `CMAKE_POLICY_VERSION_MINIMUM=3.5`. Release builds use the Opus version and checksum in `scripts/opus.json` instead (see [releases](releases.md#automation)).

On macOS, `sh scripts/macos-app.sh` builds `dist/Flexspeak.app`, ad-hoc signed with the microphone usage description, so permission prompts belong to the app rather than the terminal. Pass `debug` for a faster development build. CPAL needs macOS 14.2 or later.

On Windows the app is a GUI-subsystem executable, so a release launch opens no console; use `cargo run --locked -- --list-devices` for console output. The prebuilt libwebrtc uses the static C runtime, so builds set `CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS=-C target-feature=+crt-static`, as CI and `scripts/release.py` do. The executable then imports only Windows system DLLs.

## Checks

```sh
cargo test --locked -p flexspeak -p flexspeak-api
cargo clippy --locked -p flexspeak -p flexspeak-api --all-targets -- -D warnings
cargo fmt --check
python3 -m unittest discover -s scripts -p 'test_*.py'
```

These are what CI runs on every platform that is on (`.github/workflows/ci.yml`). The live-server and native-media tests are opt-in and skipped by default.

## Command-line tools

```sh
cargo run --locked -- --list-devices
cargo run --locked -- --probe ts.zirkumflex.io
cargo run --locked -- --identity-path
cargo run --locked -- --settings-path
```

`--probe` connects muted and deafened, reports server state, then disconnects. It never opens a microphone or plays audio. Every run of the client writes a log; `AGENTS.md` describes where and what it holds. `RUST_LOG=flexspeak=debug,tsclientlib=debug` adds connection detail; don't share logs that contain private server details.

## Previews

```sh
cargo run --release --locked --features tooling -- --snap out.png --scene connected
```

renders a screen headlessly with demo data. `--list-scenes` lists every scene; they are defined in `apps/desktop/src/ui/scenes.rs`, and a new UI state gets a new scene there. Common starting points are `setup`, `home`, `servers`, `connected`, `settings`, `statistics`, `sharing`, `watching` and `alert`. `--size 760x560` and `--at 1.5` set the window size and scale. Shipped builds leave the tooling out.

## Source map

In `apps/desktop/src/`:

- `main.rs`: the command line, the app state and its messages.
- `ui/`: the Rune interface, one file per view (`home.rs`, `settings.rs`, `statistics.rs`, `streams.rs`, `chat.rs`, `onboarding.rs`, …), with tokens in `theme.rs`, shared building blocks in `widgets.rs` and preview scenes in `scenes.rs`. See the [design system](design-system.md).
- `client.rs`: the connection worker for one server, channel state, identity storage and the muted network probe.
- `hub.rs`, `audio.rs`, `audio_processing.rs`, `transmission.rs`, `native_audio.rs`: shared audio devices, callback queues, Opus, resampling and playback, WebRTC processing and the transmission gate. `apps/desktop/native/audio.cpp` is the C interface to WebRTC's audio processing.
- `streaming/`: watching and sharing streams over WebRTC (see [streaming](streaming.md)).
- `command_flow.rs`, `alerts.rs`: paced server commands and the notices (see [error handling](error-handling.md)).
- `usage.rs`, `memory.rs`, `profiler.rs`, `connection_charts.rs`: process and connection metrics, allocation accounting and traces (see [statistics](statistics.md)).
- `settings.rs`, `settings_sync.rs`, `shortcuts.rs`, `onboarding.rs`, `ts6_import.rs`: the settings file, sync through the backend, global shortcuts and setup.
- `diagnostics.rs`, `memory_log.rs`: the log file.
- `updater.rs`, `install.rs`, `changelog.rs`, `resume.rs`: in-app updates and self-install (see [releases](releases.md)).
- `monster.rs`, `monster/`, `backend_api.rs`: the Monster can collection and the calls to the backend.

Audio callbacks only convert and copy samples through bounded queues; encoding, decoding and resampling run on the session worker. The UI receives session updates through a bounded event channel.

## The backend contract

Every call between the app and the backend is defined once in `packages/api` (crate `flexspeak-api`), and the Monster rules both sides share are in `packages/api/src/monster.rs`. Both compile it, so a change there changes both; run the app's checks above and the backend's (`cd packages/backend && cargo test --locked`) after one.

## Cross-compiling for Windows from macOS

CI builds Windows natively. Before that, Windows packages were cross-built on Apple Silicon with [cargo-xwin](https://github.com/rust-cross/cargo-xwin), last with Rust 1.92 and cargo-xwin 0.23.1; this is not checked by anything and may need adjusting. The binding's bundled Opus does not compile its SSE4.1 routines with clang-cl, so build the [official Opus release](https://opus-codec.org/downloads/) first with the cargo-xwin CMake toolchain (Release, Ninja, `BUILD_SHARED_LIBS=OFF`, `OPUS_STATIC_RUNTIME=ON`, `OPUS_BUILD_TESTING=OFF`, `OPUS_BUILD_PROGRAMS=OFF`), installed under `target/windows-opus/install`. Then:

```sh
env PATH="/opt/homebrew/opt/llvm/bin:/opt/homebrew/opt/lld/bin:$PATH" \
  CMAKE_GENERATOR=Ninja CMAKE_POLICY_VERSION_MINIMUM=3.5 \
  OPUS_NO_PKG=1 OPUS_LIB_DIR="$PWD/target/windows-opus/install" \
  XWIN_ARCH=x86_64 \
  CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS='-C target-feature=+crt-static' \
  uv tool run --from cargo-xwin==0.23.1 cargo-xwin build --release \
    --target x86_64-pc-windows-msvc --target-dir target/windows --locked
```

`OPUS_LIB_DIR` points to the prefix that contains `lib/opus.lib`, not to `lib` itself. The executable is `target/windows/x86_64-pc-windows-msvc/release/flexspeak.exe`.
