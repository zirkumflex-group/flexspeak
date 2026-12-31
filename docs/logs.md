# Logs

Every run of the app writes a log on the user's computer (`apps/desktop/src/diagnostics.rs`).

| System | Folder |
| --- | --- |
| Windows | `%LOCALAPPDATA%\Venator\TeamSpeakNative\data\logs` |
| Any | **Settings → General → Advanced → Log files → Open Folder** |
| Test runs | `NATIVE_VOICE_LOGS` moves it |

- The running app writes `flexspeak-<YYYYMMDD-HHMMSS>-<part>.jsonl`, gzipped to `.jsonl.gz` once the run is over. Name order is time order. Read a gzipped one with `gzip -dc <file> | jq`.
- Each line is a JSON object: `ts` (local time with offset), `level`, `target`, `src` (file:line), `thread`, optional `spans`, `msg`, then the event's own fields. A field with one of those names gets a leading `_`.
- **Debug logging** (`debug_logging` in `settings.json`) adds detail, including from the voice libraries. `RUST_LOG` overrides both levels.
- **Save Diagnostics** zips recent logs, `settings.json` without secrets, `state.json` and the Error Log into Downloads.

## Start, end and crashes

- `session start` is a run's first line: version, build, OS, CPU, arguments and whether debug logging is on.
- `session end` is the last line of a clean exit, with its `reason`: a quit, an update restart, or Windows signing out or shutting down. A log without it crashed or was killed.
- `target: "flexspeak::crash"` has a panic, or a native crash with module, offset and `system_free_mb`, followed by a `native crash stack` line. Frames are `module+0xoffset`, since released builds have no symbols.
- Code `0x80000003` inside libwebrtc is one of its own checks, most likely memory it couldn't get.

## Targets

| Target | What it logs |
| --- | --- |
| `flexspeak::alerts` | Every problem the app showed, and its recovery |
| `flexspeak::connection` | Status, stops and why, usage |
| `flexspeak::stream` | Shares, watches, statistics per stream |
| `flexspeak::update` | Update checks, downloads and installs |
| `flexspeak::memory` | Memory, see below |
| `flexspeak::ui` | What was clicked (debug logging) |
| `flexspeak::layout` | A server's channels and roles, on joining and when they change; icons go to `icons/<server uid>` beside the logs (debug logging) |

libwebrtc warns about things that are normal here. `HARMLESS` in `diagnostics.rs` lists them; they are logged only with debug logging on, as `debug`.

## Memory

`flexspeak::memory` writes a `memory` line every minute, whenever a watch or share starts or ends, and when commit jumps by 64 MB (12 MB once it is past 256 MB, at most every 10 s).

- `system_free_mb`: what the whole computer has left to give. Other programs can use it up.
- `commit_mb`: the figure that grows in a leak, even when the working set doesn't.
- `heap_mb`: the Rust heap. If it is small beside `commit_mb`, native code holds the rest: libwebrtc, dav1d, capture or the GPU driver.
- Also: working set, dedicated and shared GPU memory, handles, threads, GDI/USER objects, running watches and shares, and quick-share checks since the last line.

Past 256 MB commit, a `memory map` line lists the largest private block sizes with their counts whenever that list changes. A size whose count keeps rising is the leak.

## Problem reports

Reports from other people's computers are on the backend. `flexspeak-backend reports [days]` prints them, one JSON line per run. The app builds them from these logs (`apps/desktop/src/reports.rs`).
