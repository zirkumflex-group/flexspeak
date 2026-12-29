//! Statistics: resource history, connection metrics, peers, and folded under them what the app
//! itself spends its time and memory on.

use rune::{Color, Cx, El, Transition, col, el, icon, row, text};
use rune_kit::Kit;

use super::dispatch::send;
use super::theme::{Theme, motion, radius, size, ty};
use super::widgets::{
    Variant, button, divider, faint, fold_row, heading, health_dot, muted, scroll_page, well,
};
use super::{charts, icons};
use crate::monster::facts::thousands;
use crate::{
    App, Message,
    memory::HeapUsage,
    profiler::{self, Category, Ranking, TraceSummary},
    usage,
};

pub fn view(s: &App, cx: &mut Cx<App>, t: &Theme, k: &Kit) -> El {
    let mut content = col()
        .w_full()
        .max_w(1100.0)
        .self_center()
        .padding(size::PAGE)
        .gap(12.0)
        .child(usage_view(s, cx, t));
    if s.server().connected && !s.loopback {
        content = content.child(client_connections(s, cx, t));
    }
    let open = s.ui.app_internals;
    content = content
        .child(
            fold_row(
                t,
                "app-internals-open",
                "CPU trace and memory".to_owned(),
                "For troubleshooting".to_owned(),
                open,
                move |s| s.ui.app_internals = !open,
            )
            .mt(12.0),
        )
        .children(open.then(|| internals(s, t)));
    scroll_page(k, "statistics-scroll", content)
}

/// Where the app's processor time and memory go: for finding out why it is slow or large, which
/// is rarely why anybody opens this page.
fn internals(s: &App, t: &Theme) -> El {
    let mut content = col()
        .key("app-internals")
        .w_full()
        .gap(12.0)
        .pt(8.0)
        .transition(Transition::opacity())
        .child(heading(t, "CPU Trace"))
        .child(muted(
            t,
            "Times what the app does for 30 seconds. No audio, messages or passwords are in it.",
        ));
    content = content.child(if let Some(recording) = &s.recording {
        row()
            .gap(12.0)
            .center_y()
            .child(super::widgets::pulse(t.live))
            .child(button(
                t,
                "stop-trace",
                format!(
                    "Stop and Save · {} s",
                    recording.started.elapsed().as_secs()
                ),
                Some(&icons::STOP),
                Variant::Danger,
                Some(Message::StopTrace),
            ))
    } else {
        row().child(button(
            t,
            "record-trace",
            if s.trace_saving {
                "Saving trace…"
            } else {
                "Record 30 s Trace"
            },
            Some(&icons::RECORD),
            Variant::Secondary,
            (!s.trace_saving).then_some(Message::RecordTrace),
        ))
    });
    if let Some(path) = &s.trace_path {
        content = content
            .child(
                row()
                    .gap(12.0)
                    .center_y()
                    .child(muted(
                        t,
                        format!(
                            "Saved {}",
                            path.file_name().unwrap_or_default().to_string_lossy()
                        ),
                    ))
                    .child(button(
                        t,
                        "copy-trace",
                        "Copy Path",
                        Some(&icons::COPY),
                        Variant::Secondary,
                        Some(Message::CopyTracePath),
                    )),
            )
            .child(faint(t, "It opens in Perfetto or Chrome's trace viewer."));
    }
    if let Some(summary) = &s.trace_summary {
        content = content.child(trace(t, summary));
    }
    content.child(divider(t).my(8.0)).child(memory(
        t,
        s.process_usage.memory_bytes,
        s.heap_usage,
        s.audio_buffer_bytes,
        s.cpu_history.buffer_bytes()
            + s.ram_history.buffer_bytes()
            + s.server().connection_history.buffer_bytes()
            + s.server().client_history.buffer_bytes(),
        profiler::buffer_bytes(),
    ))
}

/// Readings as a plain table under a heading: the label leads, the figure trails, and hairlines
/// part the rows, as a desktop app's inspector does.
/// `about` is what the figures count, for whoever points at the heading.
fn readings(
    t: &Theme,
    key: &str,
    title: impl Into<String>,
    about: &'static str,
    rows: Vec<(&'static str, String)>,
) -> El {
    let mut table = col()
        .key(key.to_owned())
        .grow(1.0)
        .w(0.0)
        .min_w(260.0)
        .child(row().child(heading(t, title).help(about)).mb(6.0));
    for (label, value) in rows {
        table = table.child(divider(t)).child(
            row()
                .w_full()
                .h(30.0)
                .gap(16.0)
                .center_y()
                .child(
                    text(label)
                        .font(ty::BODY)
                        .color(t.muted)
                        .grow(1.0)
                        .min_w(0.0),
                )
                .child(text(value).font(ty::NUMERIC).color(t.text)),
        );
    }
    table
}

fn usage_view(s: &App, cx: &mut Cx<App>, t: &Theme) -> El {
    let quality = s.server().connection_usage;
    let network = s.server().network_usage;
    let percent =
        |value: Option<f32>| value.map_or_else(|| "—".into(), |value| format!("{value:.1}%"));
    let rate = |value: f64| format!("{}/s", usage::format_bytes(value));
    let file_rate =
        |value: Option<u64>| value.map_or_else(|| "—".into(), |value| rate(value as f64));
    let voice = s.voice_playback;
    col()
        .w_full()
        .gap(20.0)
        .child(
            row()
                .w_full()
                .gap(40.0)
                .flex_wrap()
                .child(history_card(
                    cx,
                    t,
                    "cpu",
                    "CPU",
                    s.process_usage.cpu_percent.map_or_else(
                        || "—".into(),
                        |value| usage::format_cpu_percent(f64::from(value)),
                    ),
                    &s.cpu_history,
                    true,
                    None,
                ))
                .child(history_card(
                    cx,
                    t,
                    "ram",
                    "Memory",
                    usage::format_memory(s.process_usage.memory_bytes),
                    &s.ram_history,
                    false,
                    Some((
                        usage::MEMORY_DETAIL_LABEL,
                        usage::format_memory(s.process_usage.memory_detail_bytes),
                    )),
                )),
        )
        .child(
            row()
                .w_full()
                .gap(40.0)
                .flex_wrap()
                .child(readings(
                    t,
                    "connection-readings",
                    // This page has no rail to say which.
                    if s.rail_sessions().count() > 1 {
                        format!("Connection · {}", s.server().title())
                    } else {
                        "Connection".to_owned()
                    },
                    "As TeamSpeak estimates it. A dash means the server doesn't say.",
                    vec![
                        ("Upload", rate(network.upload_per_second)),
                        ("Download", rate(network.download_per_second)),
                        ("Packet loss in", percent(quality.packet_loss_in)),
                        ("Loss in · voice", percent(quality.loss_in.voice)),
                        ("Loss in · keepalive", percent(quality.loss_in.keepalive)),
                        ("Loss in · control", percent(quality.loss_in.control)),
                        ("Packet loss out", percent(quality.packet_loss_out)),
                        ("Ping", quality.ping_text()),
                        (
                            "Idle time",
                            quality
                                .idle_seconds
                                .map_or_else(|| "—".into(), usage::format_idle),
                        ),
                    ],
                ))
                .child(readings(
                    t,
                    "transfer-readings",
                    "Transfers",
                    "Everything sent and received since you connected",
                    vec![
                        (
                            "File transfer in",
                            file_rate(quality.file_download_per_second),
                        ),
                        (
                            "File transfer out",
                            file_rate(quality.file_upload_per_second),
                        ),
                        ("Session sent", usage::format_bytes(network.uploaded as f64)),
                        (
                            "Session received",
                            usage::format_bytes(network.downloaded as f64),
                        ),
                        ("Voice packets sent", thousands(s.server().sent)),
                        ("Voice packets received", thousands(s.server().received)),
                    ],
                ))
                .child(readings(
                    t,
                    "voice-readings",
                    "Voice Playback",
                    "Packets since Flexspeak started, from every server",
                    vec![
                        ("Played", thousands(voice.played)),
                        ("Filled in · lost or late", thousands(voice.concealed)),
                        ("Rebuilt from the next packet", thousands(voice.recovered)),
                        ("Dropped · too late", thousands(voice.dropped)),
                        ("Talkers timed out", thousands(voice.timed_out)),
                        (
                            "Buffered",
                            match voice.queued {
                                1 => "1 packet".to_owned(),
                                queued => format!("{queued} packets"),
                            },
                        ),
                        ("Playback gaps", crate::audio::playback_gaps().to_string()),
                    ],
                )),
        )
}

#[allow(clippy::too_many_arguments)]
fn history_card(
    cx: &mut Cx<App>,
    t: &Theme,
    key: &str,
    label: &'static str,
    current: String,
    history: &usage::MetricHistory,
    cpu: bool,
    memory_detail: Option<(&'static str, String)>,
) -> El {
    let format = |value: f64| {
        if cpu {
            usage::format_cpu_percent(value)
        } else {
            usage::format_memory(Some(value as u64))
        }
    };
    let (typical, peaks) = history.percentiles.map_or_else(
        || ("—".into(), "—".into()),
        |p| (format(p.p50), format(p.p99)),
    );
    let color = if cpu { t.cpu } else { t.ram };
    let mut heading_row = row()
        .w_full()
        .gap(10.0)
        .center_y()
        .child(
            icon(if cpu { &icons::CPU } else { &icons::MEMORY }, 16.0)
                .color(color)
                .a11y_hidden(),
        )
        .child(text(label).font(ty::LABEL).color(t.muted).help(if cpu {
            "100% is one whole core"
        } else {
            "Everything held in memory, shared pages too (RSS)"
        }))
        .child(text(current).font(ty::BIG_VALUE).color(t.text));
    if let Some((detail_label, value)) = memory_detail {
        // Wrapped under the reading when the card is narrow.
        heading_row = heading_row.flex_wrap().child(el().grow(1.0)).child(
            text(format!("{detail_label}  {value}"))
                .font(ty::NUMERIC)
                .color(t.muted),
        );
    }
    col()
        .grow(1.0)
        .min_w(320.0)
        .w(0.0)
        .gap(6.0)
        .child(heading_row)
        .child(charts::history(
            cx,
            t,
            &format!("{key}-history"),
            history,
            color,
            86.0,
        ))
        .child(
            row()
                .w_full()
                .gap(12.0)
                .center_y()
                .child(
                    text(format!("Typical {typical}   ·   Peaks {peaks}"))
                        .font(ty::NUMERIC)
                        .color(t.muted)
                        .help("Half the readings are below the first figure, 99 of 100 below the second"),
                )
                .child(el().grow(1.0))
                .child(faint(t, "Last 5 min")),
        )
}

fn client_connections(s: &App, cx: &mut Cx<App>, t: &Theme) -> El {
    let mut clients = col()
        .w_full()
        .gap(8.0)
        .pt(12.0)
        .child(heading(t, "People in Your Channel"));
    let mut count = 0;
    if let Some(channel) = &s.server().state.current {
        for member in channel.members.iter().filter(|member| !member.is_self) {
            count += 1;
            let expanded = s.server().expanded_client == Some(member.id);
            let quality = s.client_quality(member.id, std::time::Instant::now());
            let (health, detail) = s.member_health(member, true);
            let mut header = row()
                .key(format!("peer-{}", member.id))
                .role("button")
                .label(member.name.clone())
                .expanded(expanded)
                .w_full()
                .h(30.0)
                .px(6.0)
                .gap(10.0)
                .center_y()
                .radius(radius::ROW)
                .child(health_dot(t, health, detail))
                .child(
                    text(member.name.clone())
                        .font(ty::BODY_STRONG)
                        .color(t.text)
                        .grow(1.0)
                        .a11y_hidden(),
                )
                .child(
                    icon(&icons::CHEVRON_RIGHT, 14.0)
                        .color(t.faint)
                        .rotate(if expanded {
                            std::f32::consts::FRAC_PI_2
                        } else {
                            0.0
                        })
                        .motion(motion::QUICK)
                        .a11y_hidden(),
                );
            if !s.server().stopping {
                header = header
                    .focusable(true)
                    .cursor(rune::Cursor::Pointer)
                    .hover(t.wash(0.04))
                    .press(t.wash(0.08))
                    .on_press(send(Message::ToggleClient(member.id)));
            }
            clients = clients.child(header);
            if expanded {
                clients = clients.child(
                    col()
                        .key(format!("peer-detail-{}", member.id))
                        .w_full()
                        .gap(6.0)
                        .transition(Transition::opacity().combined(Transition::offset(0.0, -6.0)))
                        .child(charts::connection(
                            cx,
                            t,
                            "peer",
                            quality,
                            &s.server().client_history,
                            !member.is_self,
                        ))
                        .child(faint(
                            t,
                            match s.server().client_usage.get(&member.id) {
                                Some(Err(error)) => *error,
                                Some(Ok(_)) => "As the server reports it, every few seconds",
                                None => "Asking the server…",
                            },
                        )),
                );
            }
        }
    }
    if count == 0 {
        clients = clients.child(muted(t, "Nobody else is in your channel."));
    }
    clients
}

const MUTED_BAR: fn(&Theme) -> Color = |t| t.faint;

struct Bar {
    label: String,
    detail: String,
    value: f64,
    color: Color,
}

#[derive(Clone, Copy)]
enum Unit {
    Time,
    Memory,
}

impl Unit {
    fn format(self, value: f64) -> String {
        match self {
            Self::Time => duration_text(value),
            Self::Memory => usage::format_memory(Some(value as u64)),
        }
    }
}

fn duration_text(seconds: f64) -> String {
    if seconds == 0.0 {
        "0 ms".into()
    } else if seconds < 0.001 {
        format!("{:.1} µs", seconds * 1e6)
    } else if seconds < 1.0 {
        format!("{:.2} ms", seconds * 1000.0)
    } else {
        format!("{seconds:.2} s")
    }
}

fn stat_card(t: &Theme, title: &'static str, value: String, note: String) -> El {
    col()
        .grow(1.0)
        .min_w(180.0)
        .w(0.0)
        .gap(4.0)
        .child(text(title).font(ty::CAPTION).color(t.faint))
        .child(text(value).font(ty::BIG_VALUE).color(t.text))
        .child(faint(t, note))
}

fn bars(t: &Theme, title: &'static str, about: &'static str, entries: Vec<Bar>, unit: Unit) -> El {
    let scale = entries
        .iter()
        .map(|entry| entry.value)
        .fold(0.0_f64, f64::max);
    let mut content = col()
        .w_full()
        .gap(12.0)
        .pt(8.0)
        .child(row().child(heading(t, title).help(about)));
    for (index, entry) in entries.into_iter().enumerate() {
        let fraction = if scale > 0.0 {
            (entry.value / scale).clamp(0.0, 1.0) as f32
        } else {
            0.0
        };
        content = content.child(
            col()
                .key(format!("bar-{index}"))
                .w_full()
                .gap(5.0)
                .child(
                    row()
                        .w_full()
                        .gap(16.0)
                        .child(text(entry.label).font(ty::BODY).color(t.text).grow(1.0))
                        .child(
                            text(unit.format(entry.value))
                                .font(ty::NUMERIC)
                                .color(t.text),
                        ),
                )
                .child(
                    el().w_full()
                        .h(6.0)
                        .radius(3.0)
                        .fill(t.wash(0.06))
                        .child(el().h_full().w_frac(fraction).radius(3.0).fill(entry.color)),
                )
                .child(faint(t, entry.detail)),
        );
    }
    content
}

fn operation_label(name: &str) -> &str {
    match name {
        "ui.update" => "UI updates",
        "ui.view" => "Build the interface",
        "network.poll" => "Handle network events",
        "network.send_voice" => "Send voice packets",
        "audio.process" => "Encode, mix and resample",
        "audio.receive" => "Queue incoming voice",
        "audio.capture_callback" => "Microphone callback",
        "audio.playback_callback" => "Speaker callback",
        other => other,
    }
}

fn trace(t: &Theme, summary: &TraceSummary) -> El {
    let cpu_rank = summary.ranked_operations(Ranking::TotalCpu);
    let elapsed_rank = summary.ranked_operations(Ranking::LongestCall);
    let mut content = col().w_full().gap(18.0).child(
        row()
            .w_full()
            .gap(12.0)
            .flex_wrap()
            .child(stat_card(
                t,
                "Recording",
                format!("{:.1} s", summary.duration.as_secs_f64()),
                format!("{} events", thousands(summary.event_count as u64)),
            ))
            .child(stat_card(
                t,
                "Process CPU",
                summary.process_cpu.map_or_else(
                    || "Not available".into(),
                    |cpu| duration_text(cpu.as_secs_f64()),
                ),
                "Across all threads".into(),
            ))
            .child(stat_card(
                t,
                "Accounted For",
                duration_text(summary.captured_cpu().as_secs_f64()),
                format!("{} events dropped", thousands(summary.dropped)),
            )),
    );
    if summary.dropped > 0 {
        content = content.child(
            text("The recording ran full, so some work is missing from the lists below.")
                .font(ty::SMALL)
                .color(t.fair)
                .wrap(),
        );
    }
    if let (Some(costliest), Some(longest)) = (cpu_rank.first(), elapsed_rank.first()) {
        content = content.child(
            well(t)
                .padding(14.0)
                .gap(7.0)
                .child(super::widgets::body(
                    t,
                    format!(
                        "Most recorded CPU: {} · {} across {} calls",
                        operation_label(costliest.name),
                        duration_text(costliest.timing.cpu.as_secs_f64()),
                        thousands(costliest.timing.calls)
                    ),
                ))
                .child(super::widgets::body(
                    t,
                    format!(
                        "Longest single call: {} · {} elapsed",
                        operation_label(longest.name),
                        duration_text(longest.timing.longest.as_secs_f64())
                    ),
                )),
        );
    } else {
        content = content.child(muted(
            t,
            "Nothing was recorded. Try again while using the app.",
        ));
    }
    let mut subsystem_bars: Vec<_> = Category::ALL
        .into_iter()
        .map(|category| {
            let timing = summary.categories[category as usize];
            Bar {
                label: category.label().into(),
                value: timing.cpu.as_secs_f64(),
                color: t.cpu,
                detail: format!(
                    "{} calls · {} of one core on average",
                    thousands(timing.calls),
                    usage::format_cpu_percent(
                        timing.cpu.as_secs_f64() / summary.duration.as_secs_f64().max(0.001)
                            * 100.0
                    )
                ),
            }
        })
        .collect();
    if let Some(other) = summary.other_cpu() {
        subsystem_bars.push(Bar {
            label: "Everything else".into(),
            value: other.as_secs_f64(),
            color: MUTED_BAR(t),
            detail: "The renderer, the runtime and whatever else isn't timed.".into(),
        });
    }
    subsystem_bars.sort_by(|a, b| b.value.total_cmp(&a.value));
    content = content.child(bars(
        t,
        "CPU Time by Area",
        "The grey bar is what the trace can't put down to an area.",
        subsystem_bars,
        Unit::Time,
    ));
    if !cpu_rank.is_empty() {
        let cpu_bars = cpu_rank
            .into_iter()
            .take(10)
            .map(|operation| Bar {
                label: operation_label(operation.name).into(),
                value: operation.timing.cpu.as_secs_f64(),
                color: t.cpu,
                detail: format!(
                    "{} · {} calls · {} of CPU each",
                    operation.name,
                    thousands(operation.timing.calls),
                    duration_text(
                        operation.timing.cpu.as_secs_f64() / operation.timing.calls as f64
                    )
                ),
            })
            .collect();
        content = content.child(bars(
            t,
            "CPU Time by Operation",
            "Over all calls, so many small ones can cost more than one long one.",
            cpu_bars,
            Unit::Time,
        ));
        let elapsed_bars = elapsed_rank
            .into_iter()
            .take(10)
            .map(|operation| Bar {
                label: operation_label(operation.name).into(),
                value: operation.timing.longest.as_secs_f64(),
                color: t.fair,
                detail: format!(
                    "{} · {} calls · {} each on average",
                    operation.name,
                    thousands(operation.timing.calls),
                    duration_text(
                        operation.timing.wall.as_secs_f64() / operation.timing.calls as f64
                    )
                ),
            })
            .collect();
        content = content.child(bars(
            t,
            "Longest Single Calls",
            "From start to end, waiting included.",
            elapsed_bars,
            Unit::Time,
        ));
    }
    content
}

fn memory(
    t: &Theme,
    resident: Option<u64>,
    heap: HeapUsage,
    audio_bytes: usize,
    history_bytes: usize,
    trace_bytes: usize,
) -> El {
    let mut process = Vec::new();
    if let Some(resident) = resident {
        process.push(Bar {
            label: "Whole app".into(),
            value: resident as f64,
            color: t.ram,
            detail: "Everything in memory, graphics and libraries too.".into(),
        });
    }
    process.push(Bar {
        label: "Rust heap now".into(),
        value: heap.live as f64,
        color: t.cpu,
        detail: "What Flexspeak's own code holds.".into(),
    });
    process.push(Bar {
        label: "Rust heap at its highest".into(),
        value: heap.peak as f64,
        color: t.fair,
        detail: "Since Flexspeak started.".into(),
    });
    let mut buffers = vec![
        Bar {
            label: "Audio samples".into(),
            value: audio_bytes as f64,
            color: t.cpu,
            detail: "Sound waiting to be played or sent.".into(),
        },
        Bar {
            label: "Usage history".into(),
            value: history_bytes as f64,
            color: t.ram,
            detail: "The readings the charts draw.".into(),
        },
        Bar {
            label: "Trace events".into(),
            value: trace_bytes as f64,
            color: t.fair,
            detail: "Kept for the next recording.".into(),
        },
    ];
    buffers.sort_by(|a, b| b.value.total_cmp(&a.value));
    col()
        .w_full()
        .gap(14.0)
        .child(bars(
            t,
            "Memory",
            "The heap is part of the whole app, so the bars don't add up.",
            process,
            Unit::Memory,
        ))
        .child(bars(
            t,
            "Buffers",
            "Parts of the Rust heap, on a scale of their own.",
            buffers,
            Unit::Memory,
        ))
}
