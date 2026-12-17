# Agent notes

## Layout

- `apps/desktop`: the desktop app (crate `flexspeak`). The root `Cargo.toml` is its workspace, with `packages/api` and the vendored protocol crates, so its commands run from the root. Checks: `cargo test --locked -p flexspeak -p flexspeak-api`, `cargo clippy --locked -p flexspeak -p flexspeak-api --all-targets -- -D warnings`, `cargo fmt --check`, and `python3 -m unittest discover -s scripts -p 'test_*.py'` for the release scripts. [`docs/development.md`](docs/development.md) has the source map.
- `packages/backend`: the backend, a Cargo workspace of its own with its own lock file. Run and check it from that folder: `cargo fmt --all --check`, `cargo clippy --locked --all-targets -- -D warnings`, `cargo test --locked`. Its CI is `.github/workflows/backend.yml`; a change only there releases no app.
- `packages/api`: the contract between the app and the backend (crate `flexspeak-api`). A new or changed call, or a change to the shared Monster rules, goes here once, and needs both the app's and the backend's checks.
- `apps/ios`: the iPhone app, work in progress. Its Rust library (`apps/ios/rust`, crate `flexspeak-ios`) compiles the desktop app's session sources behind a C interface, so a change to `client`, `hub`, `audio`, `chat`, `streaming`, `monster` or `backend_api` can break it: `cargo check --locked -p flexspeak-ios` shows that on any computer. The app itself builds only on a Mac; [`apps/ios/HANDOFF.md`](apps/ios/HANDOFF.md) says how.
- `vendor/` holds the patched TeamSpeak protocol crates, `scripts/` the release packaging, `infra/mirror/` the update mirror (its own Cargo project, built on the server it runs on), `docs/` notes per feature.

## UI changes

When a change alters visible UI, render each changed state with `--snap` (a new state gets a new scene; the app is a GUI-subsystem exe, so start a built one with `Start-Process -Wait` or it returns before the PNG exists) and embed the PNGs in your reply: done means every changed or removed state is visible in the thread. The PR gets the same shots plus before shots from `main`; [`docs/pr-screenshots.md`](docs/pr-screenshots.md) has the steps (they go on the `pr-screenshots` branch, never the PR branch, so `main` stays free of images).

## Working on this PC

These hold for the maintainer's Windows machine, where most agent work runs; none of it shows in the code.

- Builds need `CMAKE_POLICY_VERSION_MINIMUM=3.5` and the crt-static RUSTFLAGS; [`docs/development.md`](docs/development.md#building) has both. In a worktree under `.claude/worktrees` or `~/.t3/worktrees`, set `CARGO_TARGET_DIR` to a short path such as `C:\fs-target`, because the prebuilt libwebrtc headers pass Windows' 260-character path limit and webrtc-sys fails with missing absl headers. A running Flexspeak locks `target/release/flexspeak.exe`; rename it aside to build without closing it.
- The vendored jitter-buffer tests are not in CI: after editing `vendor/tsclientlib`, run `cargo test --release --features audio --lib audio::` in that folder. CI's `cargo fmt --check` covers the vendored crates too, so fix every `Diff in` there by hand; "Incorrect newline style" lines come only from the local CRLF checkout.
- `cargo fmt` on Windows can churn line endings in `vendor/tsclientlib`, and discarding that churn with `git checkout --` or `git restore` also discards any uncommitted edit there (it wiped a jitter-buffer change once), so leave it unstaged and stage your paths explicitly instead.
- The user's own client is usually running, and Flexspeak is single-instance. Ask before closing it. Restart it through the desktop's shell (ShellExecute on the desktop window's `Shell.Application`), because anything started from an agent's shell, even with `Start-Process` or `explorer.exe`, stays in the agent's process job and dies when the agent's session ends.
- Any test that plays sound on the real speakers stays at or below 2% of full scale and under 1 s, and say beforehand that it will play; a 30% tone was far too loud.
- The live backend and the update mirror run on the maintainer's server, pinned to a commit, and don't update themselves from this repository. Their deploy steps are kept on that server. Change nothing there without the user's go-ahead in the current conversation.

## Changelog

Settings → Updates and the GitHub release notes are built by `scripts/release.py` from the message of the commit that lands on `main`. A change people can notice needs an entry there, or the app shows only the commit subject under Changed.

- In the PR description, write one line per change starting `New:`, `Fixed:` or `Changed:`, in plain language for people using the app.
- When merging, squash and pass those lines as the commit body, so they reach `main`: `gh pr merge <number> --squash --body-file <notes>`. A merge commit drops them.
- Don't add build entries to `apps/desktop/CHANGELOG.md` by hand; the release build adds them. Edit it only to reword an entry.

## Logs

Every run of the client writes a log, kept on the user's computer (`apps/desktop/src/diagnostics.rs`). Read it before guessing at what happened.

- Where: `%LOCALAPPDATA%\Venator\TeamSpeakNative\data\logs` on Windows; Settings → Diagnostics → Open Folder shows it. `NATIVE_VOICE_LOGS` moves it, for test runs.
- Files: `flexspeak-<YYYYMMDD-HHMMSS>-<part>.jsonl` for the running app, gzipped to `.jsonl.gz` once that run is over. Name order is time order. Read a gzipped one with `gzip -dc <file> | jq …` (or Python's `gzip` module).
- Lines: one JSON object each, keys `ts` (local time with offset), `level`, `target`, `src` (file:line), `thread`, optional `spans`, then `msg` and the event's own fields. A field named like one of those is written with a `_` in front.
- The first line of a run is `msg: "session start"` (version, build, OS, CPU, args, whether debug logging is on); a clean exit ends with `"session end"` and its `reason` (a quit, an update restart, Windows signing out or shutting down). Builds before mid-December 2026 never wrote it (Rune's fast exit skipped the code after `run`), so in their logs its absence means nothing. From then on, a log without the end line crashed or was killed; look for `target: "flexspeak::crash"` (a panic with backtrace, or a native crash with module and offset).
- Useful targets: `flexspeak::alerts` (every problem the app showed, and its recovery), `flexspeak::connection` (status, stops and why, usage), `flexspeak::stream` (shares, watches, per-stream stats), `flexspeak::update`, `flexspeak::ui` (what was clicked, with debug logging on).
- Memory: `flexspeak::memory` writes a `memory` line every minute, at once when a watch or share starts or ends, and on a jump in commit (64 MB; 12 MB once commit is past 256 MB, at most every 10 s). It has commit (`commit_mb`, the figure that grows in a leak even when the working set doesn't), working set, Rust heap, GPU memory on the card and shared, handles, threads, GDI/USER objects, the running watches and shares, and quick-share checks since the last line. Past 256 MB commit, a `memory map` line lists the largest private block sizes with counts whenever that list changes; a size whose count keeps rising is the leak. Compare `heap_mb` with `commit_mb`: a small heap means native code (libwebrtc, dav1d, capture, the GPU driver) holds the rest.
- Debug logging (Settings → Diagnostics, `debug_logging` in settings.json) adds debug detail and the voice libraries' info; `RUST_LOG` overrides both levels. Save Diagnostics zips recent logs, `settings.json` with secrets removed, `state.json` and the Error Log into Downloads.
- When adding logging: put user-typed text, chat and secrets in no field; make per-frame or per-packet events `trace`, not `debug`.
