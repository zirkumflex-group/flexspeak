# Statistics, metrics and traces

Point at the dot and ping at the top right, then choose **All Statistics**. The same card shows your [connection health](controls-and-settings.md#connection-health) and the app's CPU and memory on every page. Sampling goes on while other pages are open.

## Metrics

A dash (`—`) means the value isn't available.

| Reading | Meaning |
| --- | --- |
| **CPU** | This process only. 100% is one logical core, so it can exceed 100%. One decimal; below 0.05% it shows `<0.1%` |
| **Memory** | Resident memory (RSS), shared pages included. 1 MB is 1024 KB |
| **Private memory** (Windows) | The private working set. Needs Windows 10 or 11 22H2 with the September 2023 update or later |
| **Footprint** (macOS) | The physical footprint from `proc_pid_rusage`. It can differ from RSS and from Activity Monitor |
| **Typical**, **Peaks** | 50th and 99th percentile of the last five minutes, at most 300 samples. Not stored on disk |
| **Upload**, **Download** | Bytes a second. 1 MB is 1000 KB |
| **Session sent**, **Session received** | Bytes since you connected. Automatic reconnects keep the totals, a new session resets them |
| **Packet loss in** | Server to client, measured here. Also split into voice, keepalive and control |
| **Packet loss out** | Client to server, as the server reports it |
| **Ping** | Round trip and its deviation, such as `17 ± 2.1 ms`. **No answer** while the server is silent |
| **Idle time** | From the server, as `HH:MM:SS`. Sending voice resets it |
| **File transfer in**, **File transfer out** | The server's figure for TeamSpeak file transfers of this client. Files in chat don't use them |
| **Voice Playback** | Voice packets played, filled in or dropped since Flexspeak started, from every server |

- **Memory** overlaps with **Private memory** and **Footprint**: never add them up.
- Network figures count TeamSpeak's UDP traffic (voice, control and keepalive) with estimated UDP/IPv4 headers. DNS, TCP and [stream media](streaming.md#log) are not included.
- Process and local connection figures refresh every second. The client asks the server for its own connection figures every five seconds, and stops until the next connection if the server refuses. Server figures older than 15 seconds are not shown.

## Traces and breakdowns

A trace shows what the app spends its time on:

1. Open **CPU trace and memory**, the last line of **Statistics**.
2. Press **Record 30 s Trace**. It stops and saves after 30 seconds, or earlier with **Stop and Save**. Closing the app discards an unfinished recording.
3. **Copy Path** copies where the file is. Open it in [Perfetto](https://ui.perfetto.dev/).

Files go to `traces/` in the app's data directory, beside the identity directory that `--identity-path` reports.

| Panel | Shows |
| --- | --- |
| **CPU Time by Area** | CPU time of UI handlers, network protocol, audio processing and audio callbacks. **Everything else** is what isn't timed, such as the renderer |
| **CPU Time by Operation** | CPU time over all calls, with call counts and the average per call |
| **Longest Single Calls** | The longest call of each operation from start to end, waiting included |

- A trace holds operation names and counters, never voice, chat, passwords or server addresses.
- It keeps at most 20,000 events and says how many it dropped.
- Only instrumented, synchronous work is timed; network futures are measured per poll. Recording adds overhead.
- The file is Chrome Trace Event JSON. The timeline shows elapsed time; each span's `thread_cpu_us` has its CPU time in microseconds.

## Memory

The charts below the trace results overlap, so don't add them up:

- **Whole app**: resident memory, graphics and libraries included
- **Rust heap now** and **Rust heap at its highest** (since launch): only what Rust code allocates, not native libraries
- **Buffers**: audio queues, usage history and trace events, all parts of the Rust heap

A small Rust heap beside a large resident size means native code, mostly graphics, holds the rest.

To look for a leak, start with the `flexspeak::memory` lines in the [log](logs.md#memory).

To sample a running app from outside on macOS:

```sh
python3 scripts/measure_macos_process.py PID --label comparison \
  --warmup 10 --seconds 20 --output /tmp/flexspeak-comparison.json
```

It reads RSS, CPU time and physical footprint once a second without touching the app. `--vmmap` adds a mapping summary at the end; avoid it during a call, since it can disturb the audio.

## Windows working set and Task Manager

**Memory** is `PROCESS_MEMORY_COUNTERS_EX.WorkingSetSize`, the total [working set](https://learn.microsoft.com/en-us/windows/win32/memory/working-set) with shared pages. Task Manager's usual Memory column is the private working set, which Flexspeak shows as **Private memory**. The gap between the two is shared pages.

For a matching column, use Task Manager → Details → Select columns → **Working set (memory)**. [GPU memory](https://devblogs.microsoft.com/directx/gpus-in-the-task-manager/) is counted separately.
