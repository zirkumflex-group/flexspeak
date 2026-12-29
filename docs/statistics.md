# Statistics, metrics and traces

Open **Statistics** from the connection reading at the top right: point at the dot and ping, then **All Statistics**. Sampling and history continue while other pages are open.

The same card has your connection's health with loss in, loss out and ping, and the app's CPU and memory, on every page. See [connection health and thresholds](controls-and-settings.md#connection-health).

## Metrics

- **CPU** is this process's usage, with 100% representing one logical core. It can exceed 100% when several cores are busy. Readings show up to three decimal places (for example `0.001%` or `0.02%`), with positive readings below `0.001%` shown as `<0.001%`. CPU percentiles and trace percentage labels use the same formatting. The first CPU sample is left blank until a measurement interval exists.
- **Memory** is resident memory (RSS), counted as Task Manager counts it (1 MB is 1024 KB). On Windows this is the total working set, private and shared pages together (see [below](#windows-working-set-and-task-manager)).
- **Footprint** appears beside RSS on macOS, using the lightweight `proc_pid_rusage` physical-footprint counter; it can differ from both RSS and Activity Monitor. On Windows the adjacent value is **Private memory**, the private working set from `PROCESS_MEMORY_COUNTERS_EX2.PrivateWorkingSetSize`, which matches Task Manager's usual memory column more closely. It needs Windows 10/11 22H2 with the September 2023 cumulative update or later; unavailable readings show `—`. These are overlapping measurements and must not be added together. The memory history and percentiles describe RSS only.
- **History** keeps at most 300 samples from the last five minutes. CPU and memory show what is **Typical** and their **Peaks**: the samples' 50th and 99th percentile, by the nearest-rank method. Missing samples are omitted, gaps are shown across long pauses, and history is not stored on disk.
- **Upload/download** show bytes per second, counted as the chat counts a file's size (1 MB is 1000 KB); **session sent/received** show cumulative bytes since connecting. They use TeamSpeak's UDP transport counters for voice, control and keepalive traffic, including the library's UDP/IPv4 header estimates. They are not whole-machine bandwidth and do not include DNS or separate TCP file transfers. Automatic reconnects keep accumulated totals; a new session resets them. Disconnecting zeros rates and keeps the final totals visible.
- **Packet loss (in)** is measured locally for server-to-client traffic. **Packet loss (out)** comes from the server's report for this client.
- **Ping** is round-trip milliseconds plus or minus the measured deviation, for example `17 ms ± 2.1`.
- **Idle time** uses the server's report in `HH:MM:SS`, advances between reports, and resets when this client sends voice.
- **File transfer (in/out)** uses the server-reported per-client bandwidth. File sharing is not implemented; absent server fields show `—`, not invented zeros.

WebRTC media for streams is not part of these counters; it is reported separately in the streaming diagnostics.

Process and local connection metrics refresh once per second. Only this process's CPU and memory are sampled. The client requests its own server-side connection information every five seconds; if the server denies that request, polling stops until reconnecting. Server measurements older than 15 seconds become unavailable, and disconnected or unsupported values show `—`.

## Traces and breakdowns

**CPU trace and memory**, the last line of **Statistics**, opens what the app itself spends its time and memory on. Under **CPU Trace** there, choose **Record 30 s Trace**. Recording stops and saves after about 30 seconds, or use **Stop and Save** earlier. Closing the app discards an unfinished recording. The result includes CPU time and call counts for UI handlers, network polling and sending, audio processing and audio callbacks, plus the longest elapsed duration of each captured operation. Uninstrumented CPU work, including framework, renderer and monitoring overhead, stays in **Everything else**.

Trace results start with summary cards and three ranked bar panels:

1. **CPU Time by Area:** total CPU by subsystem, including a grey bar for work nothing was put down to.
2. **CPU Time by Operation:** summed CPU across all calls, with call counts and average CPU per call.
3. **Longest Single Calls:** the maximum elapsed duration for each operation, ranked independently of CPU cost.

CPU and elapsed-time bars are separate because an operation can wait a long time while using little CPU. Friendly labels keep the raw operation name for matching against the exported trace.

CPU timing uses operating-system thread clocks. Only synchronous work is timed: network futures are measured per poll rather than across an await. The exported Chrome Trace Event JSON uses elapsed durations for its timeline and puts CPU microseconds in each span's `thread_cpu_us` argument, plus memory and network counter tracks. Open it in [Perfetto](https://ui.perfetto.dev/). **Copy Path** copies the saved file name. Files are stored in the app data directory's `traces/` folder, beside the identity directory `--identity-path` reports.

The recorder keeps at most 20,000 events and reports dropped events if the buffer fills. It is instrumented tracing, not a call-stack sampling profiler or GPU profiler. It records static operation names and numeric counters; it does not record voice audio, chat, passwords or server addresses. The trace buffer is allocated on first use and kept for reuse; export writes one event at a time to a buffered file. Recording adds overhead, so compare normal use with recording off.

The memory charts below the trace results show:

- Process resident memory.
- Live and peak Rust allocation sizes, tracked by a thin wrapper around the system allocator. Peak is since launch. This excludes direct C and native-library allocations and allocator bookkeeping.
- Reserved capacity of known audio sample queues and work buffers, history samples and the trace event buffer. Decoder internals, renderer caches and GPU allocations are not attributed.

These overlap and must not be added together. A small live Rust heap does not explain the whole resident footprint: native graphics, framework allocations, stacks and allocator-retained pages need native profiling.

## Memory

Rune draws with one instanced pipeline and analytic anti-aliasing, so there are no MSAA targets; an idle window presents no frames, and video frames go to the GPU through `rune::Pixels` without a UI-thread copy. The renderer and footprint measurements made in October 2026 were of the earlier Iced interface and were removed from `docs/`; they are in git history if a comparison is needed. They found most of the footprint in native graphics memory rather than the Rust heap, which is why the app keeps the system allocator and its bounded audio queues and history as they are.

The memory log (`flexspeak::memory`, see `AGENTS.md`) is the first place to look for a leak in a running app.

To sample the app from outside on macOS, find its PID and run:

```sh
python3 scripts/measure_macos_process.py PID --label comparison \
  --warmup 10 --seconds 20 --output /tmp/flexspeak-comparison.json
```

It reads RSS, CPU time and the `proc_pid_rusage` physical footprint once per second, without touching the app. `--vmmap` adds a deep mapping summary afterwards; avoid it during real-time audio, since one such run coincided with an audio buffer error.

## Windows working set and Task Manager

The app's Memory reading on Windows is `PROCESS_MEMORY_COUNTERS_EX.WorkingSetSize`, the total working set including shared resident pages. Task Manager's usual Memory column is the private working set, which the app shows as **Private memory**. A gap between the two, such as 250 MB against 150 MB, is shared resident pages, not two amounts to add. For a matching column, use Task Manager → Details → Select columns → **Working set (memory)**. Dedicated and shared GPU memory are separate counters again. ([Microsoft working-set definition](https://learn.microsoft.com/en-us/windows/win32/memory/working-set), [GPU memory in Task Manager](https://devblogs.microsoft.com/directx/gpus-in-the-task-manager/))
