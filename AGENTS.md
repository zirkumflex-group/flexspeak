# Agent notes

## Layout

- `apps/desktop`: the desktop app (crate `flexspeak`). The root `Cargo.toml` is its workspace, together with `packages/api` and the vendored crates, so run its commands from the root. [`docs/development.md`](docs/development.md) has the source map.
- `packages/backend`: the backend, a Cargo workspace with its own lock file. Run its commands from that folder. A change only there releases no app.
- `packages/api`: the contract between app and backend (crate `flexspeak-api`). New or changed calls and shared Monster rules go here, once, and affect both.
- `apps/ios`: the iPhone app, in progress ([`README`](apps/ios/README.md)). Its Rust library compiles the desktop app's session sources, so changing one of those can break it. It builds only on a Mac: `cargo check -p flexspeak-ios` always fails on Windows. CI builds are off (`ios` in `.github/platforms.json`); start one only when asked: `gh workflow run ios.yml --ref <branch> -f build-anyway=true`.
- `vendor`: patched TeamSpeak protocol crates. `scripts`: checks, shipping, packaging. `infra/mirror`: the update mirror, its own Cargo project. `docs`: one file per feature.

`python scripts/ship.py check` runs CI's checks for the parts you changed.

## Desktop source files

- One topic per file, about 1,000 lines at most. A module that outgrows its file gets a folder of the same name (`hub.rs` with `hub/`), with its tests in `hub/tests.rs`. A new topic gets its own file.
- Every file except `tests.rs` starts with a `//!` line that says what is in it. Read a folder's map with `grep -m2 '^//!' apps/desktop/src/ui/*.rs`, then only the files you need. Update the line when the content changes.
- `app/update.rs` handles every `Message`. An answer longer than a few lines is a method of `App` in its topic's file under `app/`.
- Files the iPhone library compiles by path (listed in `apps/ios/rust/src/lib.rs`) need `#[path = "hub/lines.rs"]` on each of their modules, tests included. Nothing on Windows or in CI catches a missing one.

## Shipping

When asked to ship a change or merge it to `main`, take it to a published release as [`docs/shipping.md`](docs/shipping.md) describes: push, open the PR and merge. Otherwise stop at a finished local change.

## UI changes

[`docs/design-system.md`](docs/design-system.md) lists the tokens, widgets and rules. Better ideas are welcome; update the doc with the change.

Check the result in pictures:

- `python scripts/scenes.py --pictures <folder>` takes a PNG of every scene that differs from `main`, including ones you didn't mean to change. `--before` adds `main`'s.
- `cargo run --locked -- --snap <file>.png --scene <name> --scale 1` takes one. `--list-scenes` names them, and `<name>-light` is light mode. A debug build is enough.
- Show the PNGs in your reply, with a before shot where it helps. From PowerShell, start a built exe with `Start-Process -Wait`, or it returns before the PNG exists.

Add a scene only for a state no other scene shows, with fictional names and content. Tests already try every scene in light mode, other window sizes and with long names.

Don't commit artwork or sounds that belong to others.

## Local builds

- Test builds, clones and scratch folders go into `~/.fs-builds/<name>`, outside the checkout. Delete yours when done.
- In a worktree with a long path, set `CARGO_TARGET_DIR` to such a folder, its name at most 16 characters. Otherwise libwebrtc's headers pass Windows' 260-character limit and webrtc-sys fails with missing absl headers.
- A running Flexspeak locks `target/release/flexspeak.exe`; rename the file to build without closing the app.
- Only one Flexspeak runs at a time. Ask before closing an open one. To restart it, use the desktop's shell (ShellExecute on the desktop window's `Shell.Application`), or it closes with your session.
- A test that plays sound on real speakers stays at or below 2% of full scale and under 1 s. Announce it first.
- The live backend and update mirror are deployed by hand. Don't change them unless asked.

## Logs

Every run of the app writes a log. Read it before guessing at what happened: [`docs/logs.md`](docs/logs.md) says where it is and what it holds.

When adding logging:

- Never log text a user typed, chat or secrets.
- Per-frame and per-packet events are `trace`, not `debug`.
- `apps/desktop/src/reports.rs` reads problem reports out of the logs. If you rename a target, message or field it looks for, change it there too.
