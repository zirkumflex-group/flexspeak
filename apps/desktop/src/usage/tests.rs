use super::*;

use std::time::Duration;

#[test]
fn a_quiet_server_shows_as_unstable_then_severe() {
    let usage = |silent| ConnectionUsage {
        ping_ms: Some(20.0),
        ping_deviation_ms: Some(2.0),
        server_silent_seconds: Some(silent),
        ..Default::default()
    };
    assert!(!usage(4).unstable());
    assert_eq!(usage(4).ping_text(), "20 ± 2.0 ms");
    assert!(usage(5).unstable());
    assert_eq!(usage(5).health(), Health::Fair);
    assert_eq!(usage(5).ping_health(), Health::Fair);
    assert_eq!(usage(14).health(), Health::Fair);
    assert_eq!(usage(15).health(), Health::Poor);
    assert_eq!(usage(15).ping_health(), Health::Poor);
    assert_eq!(usage(5).ping_text(), "No answer");
    assert_eq!(
        usage(7).health_tooltip(),
        "No answer from the server for 7 s"
    );
    assert!(!ConnectionUsage::default().unstable());
}

#[test]
fn resource_load_turns_amber_then_red() {
    const MIB: u64 = 1024 * 1024;
    assert_eq!(cpu_health(None), Health::Unknown);
    assert_eq!(cpu_health(Some(24.9)), Health::Good);
    assert_eq!(cpu_health(Some(25.0)), Health::Fair);
    assert_eq!(cpu_health(Some(50.0)), Health::Poor);
    assert_eq!(memory_health(Some(399 * MIB)), Health::Good);
    assert_eq!(memory_health(Some(400 * MIB)), Health::Fair);
    assert_eq!(memory_health(Some(700 * MIB)), Health::Poor);
}

#[test]
fn cpu_shows_one_decimal_and_marks_tiny_readings() {
    for (value, expected) in [
        (0.0, "0.0%"),
        (0.0001, "<0.1%"),
        (f64::from(0.02_f32), "<0.1%"),
        (0.2, "0.2%"),
        (1.23456, "1.2%"),
        (26.562, "26.6%"),
        (100.0, "100.0%"),
        (201.125, "201.1%"),
    ] {
        assert_eq!(format_cpu_percent(value), expected);
    }
}

#[test]
fn steady_health_waits_before_changing() {
    let start = Instant::now();
    let at = |seconds: u64| start + Duration::from_secs(seconds);
    let mut steady = SteadyHealth::default();
    // The first readings after joining are noisy: a bad one is held back like any other.
    steady.update(Health::Poor, at(0));
    assert_eq!(steady.show(Health::Poor), Health::Good);
    // Missing data neither shows as a problem nor counts toward one.
    steady.update(Health::Unknown, at(0));
    steady.update(Health::Good, at(0));
    // One jittery reading, then back: never shown.
    steady.update(Health::Fair, at(1));
    assert_eq!(steady.show(Health::Fair), Health::Good);
    steady.update(Health::Good, at(2));
    steady.update(Health::Fair, at(3));
    steady.update(Health::Poor, at(5));
    assert_eq!(steady.show(Health::Poor), Health::Good);
    // Away from Good for the whole hold: the latest reading shows.
    steady.update(Health::Poor, at(7));
    assert_eq!(steady.show(Health::Poor), Health::Poor);
    // Missing data is never held back.
    assert_eq!(steady.show(Health::Unknown), Health::Unknown);
}

#[test]
fn traffic_rates_use_all_packet_categories_and_actual_elapsed_time() {
    let start = Instant::now();
    let mut meter = TrafficMeter::new(start);
    let first = meter.sample(&[100, 20, 80, 30, 4, 6], start + Duration::from_secs(2));
    assert_eq!((first.uploaded, first.downloaded), (40, 200));
    assert_eq!(
        (first.upload_per_second, first.download_per_second),
        (20.0, 100.0)
    );
    let next = meter.sample(&[100, 30, 180, 60, 4, 16], start + Duration::from_secs(4));
    assert_eq!((next.uploaded, next.downloaded), (80, 310));
    assert_eq!(
        (next.upload_per_second, next.download_per_second),
        (20.0, 55.0)
    );
}

#[test]
fn reconnect_preserves_totals_without_counter_underflow_or_rate_spikes() {
    let start = Instant::now();
    let mut meter = TrafficMeter::new(start);
    meter.sample(&[1000, 0, 0, 500, 0, 0], start + Duration::from_secs(1));
    let paused = meter.reset_transport(start + Duration::from_secs(5));
    assert_eq!((paused.uploaded, paused.downloaded), (500, 1000));
    assert_eq!(
        (paused.upload_per_second, paused.download_per_second),
        (0.0, 0.0)
    );
    let next = meter.sample(&[20, 0, 0, 10, 0, 0], start + Duration::from_secs(6));
    assert_eq!((next.uploaded, next.downloaded), (510, 1020));
    assert_eq!(
        (next.upload_per_second, next.download_per_second),
        (10.0, 20.0)
    );
    let unchanged = meter.sample(&[99; 6], start + Duration::from_secs(6));
    assert_eq!(unchanged.uploaded, next.uploaded);
}

#[test]
fn process_monitor_reads_only_this_process_and_warms_up_cpu() {
    let mut monitor = ProcessMonitor::new();
    let first = monitor.sample();
    assert!(first.memory_bytes.is_some_and(|bytes| bytes > 0));
    #[cfg(target_os = "macos")]
    assert!(first.memory_detail_bytes.is_some_and(|bytes| bytes > 0));
    assert!(first.cpu_percent.is_none());
    #[cfg(not(windows))]
    {
        let system = monitor.system.as_ref().expect("process information opens");
        assert_eq!(system.processes().len(), 1);
    }
    std::thread::sleep(Duration::from_millis(220));
    let second = monitor.sample();
    assert!(
        second
            .cpu_percent
            .is_some_and(|cpu| cpu.is_finite() && cpu >= 0.0)
    );
}

#[test]
fn traffic_reads_like_the_size_of_a_file_in_the_chat() {
    for (bytes, reads) in [
        (0, "0 B"),
        (999, "999 B"),
        (1_000, "1.0 KB"),
        (48_250, "48.2 KB"),
        (999_940, "999.9 KB"),
        (999_990, "1.0 MB"),
        (12_300_000, "12.3 MB"),
        (4_100_000_000_u64, "4.1 GB"),
    ] {
        assert_eq!(format_bytes(bytes as f64), reads);
    }
    assert_eq!(crate::chat_files::size_text(12_300_000), "12.3 MB");
}

#[test]
fn memory_counts_as_task_manager_does_and_keeps_unavailable_values() {
    assert_eq!(format_memory(None), "—");
    assert_eq!(format_memory(Some(0)), "0 B");
    assert_eq!(format_memory(Some(157_286_400)), "150.0 MB");
    assert_eq!(format_memory(Some(1_288_490_189)), "1.2 GB");
    #[cfg(target_os = "macos")]
    {
        assert_eq!(std::mem::size_of::<libc::rusage_info_v0>(), 96);
        assert_eq!(
            std::mem::offset_of!(libc::rusage_info_v0, ri_phys_footprint),
            72
        );
    }
}

#[test]
fn connection_metrics_expire_and_voice_resets_idle_time() {
    let start = Instant::now();
    let mut stats = ConnectionStats::default();
    stats.rtt = Duration::from_millis(17);
    stats.rtt_dev = Duration::from_micros(2100);
    let server = ServerUsage {
        received_at: start,
        quality: ConnectionUsage {
            packet_loss_out: loss_percent(0.025),
            idle_seconds: Some(3600),
            file_upload_per_second: Some(100),
            ..Default::default()
        },
    };
    let sample = connection_usage(&stats, Some(&server), None, start + Duration::from_secs(3));
    assert_eq!(sample.ping_ms, Some(17.0));
    assert_eq!(sample.ping_deviation_ms, Some(2.1));
    assert_eq!(sample.packet_loss_out, Some(2.5));
    assert_eq!(sample.idle_seconds, Some(3603));
    assert_eq!(format_idle(3603), "01:00:03");
    assert_eq!(sample.file_upload_per_second, Some(100));
    assert_eq!(sample.file_download_per_second, None);
    let speaking = connection_usage(
        &stats,
        Some(&server),
        Some(start + Duration::from_secs(2)),
        start + Duration::from_secs(3),
    );
    assert_eq!(speaking.idle_seconds, Some(1));
    let stale = connection_usage(&stats, Some(&server), None, start + Duration::from_secs(16));
    assert_eq!(stale.packet_loss_out, None);
    assert_eq!(stale.idle_seconds, None);
    assert_eq!(stale.file_upload_per_second, None);
    assert_eq!(stale.ping_ms, Some(17.0));
    assert_eq!(loss_percent(f32::NAN), None);
    assert_eq!(loss_percent(-0.1), None);
}

#[test]
fn health_flags_loss_latency_and_variation_without_treating_missing_data_as_good() {
    for (value, expected) in [
        (None, Health::Unknown),
        (Some(f32::NAN), Health::Unknown),
        (Some(-1.0), Health::Unknown),
        (Some(101.0), Health::Unknown),
        (Some(0.0), Health::Good),
        (Some(0.9), Health::Good),
        (Some(1.0), Health::Fair),
        (Some(5.0), Health::Poor),
    ] {
        assert_eq!(Health::loss(value), expected);
    }
    assert_eq!(Health::ping(Some(99.0), None), Health::Good);
    assert_eq!(Health::ping(Some(100.0), None), Health::Fair);
    assert_eq!(Health::ping(Some(200.0), None), Health::Poor);
    assert_eq!(Health::ping(Some(23.0), Some(20.0)), Health::Fair);
    assert_eq!(Health::ping(Some(23.0), Some(50.0)), Health::Poor);
    assert_eq!(Health::ping(None, Some(0.0)), Health::Unknown);
    assert_eq!(Health::ping(None, Some(50.0)), Health::Poor);
    let mut quality = ConnectionUsage {
        ping_ms: Some(23.0),
        packet_loss_in: Some(0.0),
        packet_loss_out: Some(0.0),
        ..Default::default()
    };
    assert_eq!(quality.health(), Health::Good);
    quality.packet_loss_out = None;
    assert_eq!(quality.health(), Health::Unknown);
    quality.packet_loss_in = Some(5.0);
    assert_eq!(quality.health(), Health::Poor);
}

#[test]
fn health_tooltip_only_lists_problems_and_separates_missing_measurements() {
    let mut quality = ConnectionUsage {
        packet_loss_in: Some(0.0),
        packet_loss_out: Some(0.0),
        ping_ms: Some(23.0),
        ping_deviation_ms: Some(11.2),
        idle_seconds: Some(86_400),
        ..Default::default()
    };
    assert_eq!(quality.health_tooltip(), "No connection issues detected.");
    quality.packet_loss_out = Some(2.0);
    quality.ping_deviation_ms = Some(55.0);
    assert_eq!(
        quality.health_tooltip(),
        "Outgoing packet loss: 2.0%\nPing variation: 55.0 ms"
    );
    assert_eq!(quality.health(), Health::Poor);
    quality.packet_loss_out = None;
    quality.ping_deviation_ms = Some(0.0);
    assert_eq!(
        quality.health_tooltip(),
        "Unavailable: Outgoing packet loss"
    );
    assert_eq!(quality.health(), Health::Unknown);
    quality.ping_ms = Some(220.0);
    assert_eq!(quality.health_tooltip(), "Ping: 220 ms");
}

#[test]
fn remote_samples_expire_and_do_not_invent_idle_activity_between_responses() {
    let now = Instant::now();
    let sample = ServerUsage {
        received_at: now,
        quality: ConnectionUsage {
            ping_ms: Some(23.0),
            ping_deviation_ms: Some(11.2),
            packet_loss_in: Some(0.0),
            packet_loss_out: Some(0.0),
            idle_seconds: Some(60),
            ..Default::default()
        },
    };
    assert_eq!(
        sample.sample(now + Duration::from_secs(5)).idle_seconds,
        Some(60)
    );
    assert_eq!(sample.sample(now).ping_text(), "23 ± 11.2 ms");
    let expired = sample.sample(now + Duration::from_secs(16));
    assert_eq!(expired.health(), Health::Unknown);
    assert!(
        expired.ping_ms.is_none()
            && expired.packet_loss_in.is_none()
            && expired.packet_loss_out.is_none()
            && expired.idle_seconds.is_none()
    );
}

#[test]
fn server_metrics_keep_client_directions_units_and_missing_fields() {
    let data: ConnectionClientData = serde_json::from_value(serde_json::json!({
        "client_id": 7,
        "ping": [0, 23_000_000], "ping_deviation": [0, 11_200_000],
        "idle_time": [60, 0],
        "server_to_client_packetloss_total": 0.025,
        "client_to_server_packetloss_speech": 0.0,
        "client_to_server_packetloss_keepalive": 0.0,
        "client_to_server_packetloss_control": 0.0,
        "client_to_server_packetloss_total": 0.01
    }))
    .unwrap();
    let now = Instant::now();
    let quality = ServerUsage::new(&data, now).sample(now);
    assert_eq!(quality.ping_ms, Some(23.0));
    assert!((quality.ping_deviation_ms.unwrap() - 11.2).abs() < 0.0001);
    assert_eq!(quality.packet_loss_in, Some(2.5));
    assert_eq!(quality.packet_loss_out, Some(1.0));
    assert_eq!(quality.idle_seconds, Some(60));
    let mut missing = data;
    missing.ping = None;
    missing.server_to_client_packetloss_total = None;
    let quality = ServerUsage::new(&missing, now).sample(now);
    assert!(quality.ping_ms.is_none() && quality.packet_loss_in.is_none());
}

#[test]
fn history_percentiles_use_real_samples_and_expire_after_five_minutes() {
    let start = Instant::now();
    let mut history = MetricHistory::new(start);
    history.push(start, None);
    history.push(start, Some(f64::NAN));
    assert!(history.percentiles.is_none());
    for n in 1..=100 {
        history.push(start + Duration::from_secs(n), Some(n as f64));
    }
    let percentiles = history.percentiles.unwrap();
    assert_eq!((percentiles.p50, percentiles.p99), (50.0, 99.0));
    for n in 101..=350 {
        history.push(start + Duration::from_secs(n), Some(n as f64));
    }
    assert_eq!(history.len(), HISTORY_SAMPLES);
    assert_eq!(history.percentiles.unwrap().p50, 200.0);
    history.push(start + Duration::from_secs(651), None);
    assert_eq!(history.len(), 0);
    assert!(history.percentiles.is_none());
}
