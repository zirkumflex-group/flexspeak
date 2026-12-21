# Flexspeak

A native Rust desktop client for TeamSpeak servers: voice, text chat and, on TS6 servers, screen sharing.

[Download the latest Windows/macOS/Linux release](https://github.com/zirkumflex-group/flexspeak/releases/latest), or follow the [Homebrew, Omarchy and automatic-release guide](docs/releases.md).

## Layout

```
apps/desktop/      the desktop app (crate `flexspeak`)
apps/ios/          the iPhone app, work in progress (see its HANDOFF.md)
packages/backend/  the backend server (axum + SQLite): accounts, settings sync, the Monster collection
packages/api/      the app↔backend contract (crate `flexspeak-api`)
vendor/            vendored tsclientlib and tsproto (TeamSpeak protocol)
scripts/           release packaging, macOS bundle, icons
infra/mirror/      the update mirror (Rust, systemd, Caddy)
docs/              feature notes, design and research
```

## Run the desktop app

You need Rust (the version in `rust-toolchain.toml`), a C/C++ toolchain, CMake and Git. From the repository root:

```sh
cargo run --locked
```

- **macOS:** `brew install cmake pkg-config opus`. For predictable microphone permissions, build the app bundle with `sh scripts/macos-app.sh` and `open dist/Flexspeak.app`. macOS 14.2 or later.
- **Linux (Ubuntu/Debian):** `sudo apt-get install build-essential cmake pkg-config libasound2-dev libopus-dev libxkbcommon-dev libwayland-dev`.
- **Windows:** Rust's MSVC toolchain, Visual Studio C++ Build Tools, Git and CMake.

## Run the backend

```sh
cd packages/backend
DEV_CODE=123456 PASSKEYS=off PUBLIC_URL=http://localhost:8787 DATA_DIR=./data cargo run
```

Every sign-in code is then `123456` and no email is sent. See [`packages/backend/README.md`](packages/backend/README.md) for its settings and Docker image.

## More

- [Features](docs/features.md): what the app does, a first voice session, data and scope
- [Development](docs/development.md): building, checks, previews, source map
- [Controls and settings](docs/controls-and-settings.md) and the [example settings file](apps/desktop/settings.example.json)
- [Streaming](docs/streaming.md)
- [Statistics, metrics and traces](docs/statistics.md)
- [Errors and server command pacing](docs/error-handling.md)
- [From a change to a release](docs/shipping.md)
- [Releases and updates](docs/releases.md)
- [Design system](docs/design-system.md)
