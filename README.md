# Flexspeak

A native Rust desktop client for TeamSpeak servers: voice, text chat and, on TS6 servers, screen sharing.

[Download the latest Windows/macOS/Linux release](https://github.com/zirkumflex-group/flexspeak/releases/latest), or follow the [Homebrew, Omarchy and automatic-release guide](docs/releases.md).

## Layout

```
apps/desktop/      the desktop app (crate `flexspeak`)
apps/ios/          the iPhone app, work in progress (see its HANDOFF.md)
apps/web/          the website (Astro): the download, your own stats, everyone's totals for admins
packages/backend/  the backend server (axum + SQLite): accounts, settings sync, the Monster collection, usage data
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

## Run the website

```sh
cd apps/web
pnpm install
pnpm dev
```

Its numbers and signed-in pages need the backend beside it. [`apps/web/README.md`](apps/web/README.md) says how, and fills it with made-up people.

## Usage data and problem reports

Flexspeak saves usage statistics to your account for a monthly and yearly recap, and sends crash and problem reports. Both are preset to on. A card says so after setup or the first update that has them, and nothing is counted or sent before you press **OK** there. Turn either off in **Settings → Account**.

**Usage data**, for each day:

- by the hour, time spent: on servers, alone, together with others and the longest stretch of it, talking, talking at the same time as others, deafened, listening to music bots, sharing, with a camera, watching, and being watched
- by the hour, how many: times you spoke and the longest, times you talked while muted, mutes and deafens, shares, streams watched, messages, files and their size, pokes sent and received, whispers, channel changes, kicks, lost connections and updates; the largest group and audience
- the people you were together with, watched, or were watched by for a minute or more, by TeamSpeak ID and name, and for how long
- the channels and servers you were together in for a minute or more, by name, and for how long
- a random number for the computer, so that several add up

What is said, written, shared or shown is never part of it, and private messages aren't counted. Days go to your Flexspeak account once they are over; without an account they stay on your computer. Only you can get them back out, in the app or on the website. Added up over everyone, and never over fewer than three people, the hours also make the numbers on the website's front page and the totals that those who run Flexspeak see there. **Settings → Account → Delete Data** deletes them from your computer and your account, and so does deleting the account.

**Problem reports**, after a run with a crash or a problem: the day and length of the run, the version, operating system, processor and memory size, what failed and where in the code, the last places in the code before a crash, error codes, memory use, and how many streams were watched and shared. A random number tells computers apart until you turn reports off. They hold no names, addresses, chat or servers, aren't tied to your account, and are deleted after 90 days. Your own log shows each one in full.

Both go to the Flexspeak server only. The exact fields are in [`usage.rs`](packages/api/src/usage.rs) and [`report.rs`](packages/api/src/report.rs). A build without `FLEXSPEAK_BACKEND_URL` has neither.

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
