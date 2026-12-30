# Agent notes

## Layout

- `apps/desktop`: the desktop app (crate `flexspeak`). The root `Cargo.toml` is its workspace, with `packages/api` and the vendored protocol crates, so its commands run from the root. [`docs/development.md`](docs/development.md) has the source map.
- `packages/backend`: the backend, a Cargo workspace of its own with its own lock file; its commands run from that folder. A change only there releases no app.
- `packages/api`: the contract between the app and the backend (crate `flexspeak-api`). A new or changed call, or a change to the shared Monster rules, goes here once, and affects both.
- `apps/ios`: the iPhone app, work in progress. Its Rust library (`apps/ios/rust`) compiles the desktop app's session sources behind a C interface, so a change to one of those can break it. Only a Mac can build it. GitHub doesn't at the moment: `ios` is off in `.github/platforms.json`, by the maintainer's wish, so start no iPhone build there unless asked (`gh workflow run ios.yml --ref <branch> -f build-anyway=true`). `cargo check -p flexspeak-ios` fails on Windows whatever you changed. [`apps/ios/HANDOFF.md`](apps/ios/HANDOFF.md) has the rest.
- `vendor/` holds the patched TeamSpeak protocol crates, `scripts/` the checks, shipping and release packaging, `infra/mirror/` the update mirror (its own Cargo project, built on the server it runs on), `docs/` notes per feature.

`python scripts/ship.py check` runs CI's checks for the parts you changed.

## The desktop app's files

- One topic a file, about 1,000 lines at most. A module that outgrows its file gets a folder of the same name (`hub.rs` with `hub/`), and its tests go into `hub/tests.rs`. A new topic gets a file of its own instead of a place at the end of a large one.
- The first line of every file but a `tests.rs` (`//!`) says what is in it. `grep -m2 '^//!' apps/desktop/src/ui/*.rs` is the map of a folder: read that, then only the files you need. Keep the line true when you change what is in a file.
- What the app does about a `Message` starts in `app/update.rs`. More than a few lines of it are a method of `App` in the file of their topic under `app/`.
- A file the iPhone library compiles by path (they are listed in `apps/ios/rust/src/lib.rs`) needs `#[path = "hub/lines.rs"]` on each of its modules, its tests too, or that library no longer finds them. Nothing on Windows or in CI notices.

## Shipping

"Ship", "ship it" or "merge it to main", anywhere in a request, means: take the change all the way to a published release as [`docs/shipping.md`](docs/shipping.md) describes. It is the go-ahead to push, open the PR and merge it; no command has to be typed. Asking about shipping, or how it works, is not. Without that word, stop at a finished local change and say so.

## UI changes

You have a free hand with the design. [`docs/design-system.md`](docs/design-system.md) records how the app looks today and which tokens and widgets exist; it is there to inform an idea, not to veto one. Propose a different direction when you see a better one, and update the doc when it lands.

Look at what you built:

- `python scripts/scenes.py --pictures <folder>` names the scenes that look different from `main`, also those you didn't mean to change, and takes a PNG of each. `--before` adds `main`'s.
- `cargo run --locked -- --snap <file>.png --scene <name> --scale 1` takes a single one. `--list-scenes` names them, and `-light` after a name shows it in light mode. The debug build is enough; a release build takes a minute more for the same picture.
- Embed the PNGs in your reply with Markdown image syntax and an absolute path, with a before shot where the comparison helps the user judge. Starting a built exe from PowerShell needs `Start-Process -Wait`, or it returns before the PNG exists.

A new state gets a scene of its own only when no other scene shows it. Light mode, another window size and long names never need one: the tests try them with every scene.

## Working on the maintainer's PC

- Test builds, clones and other scratch folders outside the checkout go into `~/.fs-builds/<name>`, never directly on `C:\`: Claude Code refuses to delete a folder that sits there. Delete yours when the work is done, with a plain `rm -rf ~/.fs-builds/<name>`.
- In a worktree under `.claude/worktrees` or `~/.t3/worktrees`, set `CARGO_TARGET_DIR` to such a folder, with a name of at most 16 characters: libwebrtc's headers pass Windows' 260-character limit there otherwise, and webrtc-sys fails with missing absl headers.
- A running Flexspeak locks `target/release/flexspeak.exe`; rename the file to build without closing the app.
- The user's own client is usually running, and Flexspeak is single-instance. Ask before closing it. Restart it through the desktop's shell (ShellExecute on the desktop window's `Shell.Application`), because anything started from an agent's shell dies when the agent's session ends.
- A test that plays sound on the real speakers stays at or below 2% of full scale and under 1 s; say beforehand that it will play.
- The live backend and the update mirror run on the maintainer's server, pinned to a commit, and don't update themselves from this repository. Change nothing there without the user's go-ahead in the current conversation.

## Logs

Every run of the client writes a log, kept on the user's computer (`apps/desktop/src/diagnostics.rs`). Read it before guessing at what happened.

- Where: `%LOCALAPPDATA%\Venator\TeamSpeakNative\data\logs` on Windows; Settings → General → Advanced → Log files → Open Folder shows it. `NATIVE_VOICE_LOGS` moves it, for test runs.
- Files: `flexspeak-<YYYYMMDD-HHMMSS>-<part>.jsonl` for the running app, gzipped to `.jsonl.gz` once that run is over. Name order is time order. Read a gzipped one with `gzip -dc <file> | jq …` (or Python's `gzip` module).
- Lines: one JSON object each, keys `ts` (local time with offset), `level`, `target`, `src` (file:line), `thread`, optional `spans`, then `msg` and the event's own fields. A field named like one of those is written with a `_` in front.
- The first line of a run is `msg: "session start"` (version, build, OS, CPU, args, whether debug logging is on); a clean exit ends with `"session end"` and its `reason` (a quit, an update restart, Windows signing out or shutting down). Builds before mid-December 2026 never wrote it (Rune's fast exit skipped the code after `run`), so in their logs its absence means nothing. From then on, a log without the end line crashed or was killed; look for `target: "flexspeak::crash"`: a panic, or a native crash with module and offset, `system_free_mb` and a second line, `native crash stack`. The frames of both stacks are `module+0xoffset`, as released builds have no symbols to name them by. Code `0x80000003` in libwebrtc is one of its own checks, most likely memory it couldn't get.
- Useful targets: `flexspeak::alerts` (every problem the app showed, and its recovery), `flexspeak::connection` (status, stops and why, usage), `flexspeak::stream` (shares, watches, per-stream stats), `flexspeak::update`, `flexspeak::ui` (what was clicked, with debug logging on), `flexspeak::layout` (with debug logging on: a server's channels and roles as it has them, on joining and when they change; their icons go to `icons/<server uid>` beside the logs).
- Memory: `flexspeak::memory` writes a `memory` line every minute, at once when a watch or share starts or ends, and on a jump in commit (64 MB; 12 MB once commit is past 256 MB, at most every 10 s). It has the memory the whole computer has left to give (`system_free_mb`; other programs can use it up), commit (`commit_mb`, the figure that grows in a leak even when the working set doesn't), working set, Rust heap, GPU memory on the card and shared, handles, threads, GDI/USER objects, the running watches and shares, and quick-share checks since the last line. Past 256 MB commit, a `memory map` line lists the largest private block sizes with counts whenever that list changes; a size whose count keeps rising is the leak. Compare `heap_mb` with `commit_mb`: a small heap means native code (libwebrtc, dav1d, capture, the GPU driver) holds the rest.
- Debug logging (Settings → General → Advanced, `debug_logging` in settings.json) adds debug detail and the voice libraries' info; `RUST_LOG` overrides both levels. Save Diagnostics zips recent logs, `settings.json` with secrets removed, `state.json` and the Error Log into Downloads.
- Problem reports from other people's computers are on the backend: `flexspeak-backend reports [days]` prints them, one JSON line for each run. A report is read out of these logs by `apps/desktop/src/reports.rs`, so a renamed target, message or field it looks for has to change there too.
- libwebrtc warns of things that are normal here; `HARMLESS` in `diagnostics.rs` lists them. They are written with debug logging on, as `debug`, and left out otherwise.
- When adding logging: put user-typed text, chat and secrets in no field; make per-frame or per-packet events `trace`, not `debug`.
