use super::*;
use std::fs;

use super::synced::SyncedServer;
use anyhow::Context;

#[test]
fn a_damaged_file_is_described_without_quoting_from_it_and_kept_under_a_free_name() {
    let folder = crate::testing::folder("damaged");
    let path = folder.join("settings.json");
    fs::write(
        &path,
        "{\n  \"nickname\": \"Sam\",\n  \"servers\": \"hunter2\"\n}",
    )
    .unwrap();
    let error = load(&path).unwrap_err();
    assert_eq!(
        unreadable(&error),
        "The settings file can't be read: something is wrong in line 3."
    );
    assert!(
        format!("{error:#}").contains("hunter2"),
        "why it isn't shown"
    );
    // Notepad's "Unicode" isn't UTF-8, and its UTF-8 may start with a mark.
    fs::write(&path, b"\xff\xfe{\0}\0").unwrap();
    assert_eq!(
        unreadable(&load(&path).unwrap_err()),
        "The settings file can't be read: it has to be saved as UTF-8."
    );
    let good = r#"{"nickname": "Sam", "servers": [{"address": "one.example"}]}"#;
    fs::write(&path, format!("\u{feff}{good}")).unwrap();
    assert_eq!(load(&path).unwrap().unwrap().nickname, "Sam");
    fs::write(&path, good.replace("Sam", " ")).unwrap();
    assert_eq!(
        unreadable(&load(&path).unwrap_err()),
        "The settings file can't be used: Enter a nickname."
    );
    assert_eq!(spare_name(&path), folder.join("settings.damaged.json"));
    fs::write(spare_name(&path), "").unwrap();
    assert_eq!(spare_name(&path), folder.join("settings.damaged-2.json"));
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn the_caffeine_extras_are_on_until_turned_off_and_travel_with_the_account() {
    // A file from before them gets both, at the usual level, and stays as short.
    let old: Settings = serde_json::from_str(r#"{"nickname":"Sam"}"#).unwrap();
    assert_eq!(old.caffeine, Caffeine::default());
    assert!(old.caffeine.beside_names && old.caffeine.low_notice);
    assert!(old.announce_cards);
    assert_eq!(old.caffeine.low(), crate::monster::CAFFEINE_LOW_MG);
    let untouched = serde_json::to_string(&old).unwrap();
    assert!(!untouched.contains("caffeine") && !untouched.contains("announce_cards"));

    let changed = Settings {
        caffeine: Caffeine {
            beside_names: false,
            low_notice: true,
            low_mg: 120,
        },
        announce_cards: false,
        ..Settings::default()
    };
    let text = serde_json::to_string(&changed).unwrap();
    assert_eq!(serde_json::from_str::<Settings>(&text).unwrap(), changed);
    // One switch written alone leaves the other on.
    let part: Settings = serde_json::from_str(r#"{"caffeine":{"low_notice":false}}"#).unwrap();
    assert!(part.caffeine.beside_names && !part.caffeine.low_notice);
    // A level from a hand-edited file is kept inside what the page offers.
    let wild = Caffeine {
        low_mg: 5000,
        ..Caffeine::default()
    };
    assert_eq!(wild.low(), *crate::monster::CAFFEINE_LOW_RANGE.end());

    let mut onto = Settings::default();
    Synced::from_settings(&changed).apply(&mut onto);
    assert_eq!(onto.caffeine, changed.caffeine);
    assert!(!onto.announce_cards);
    // A copy from a version without the switch, or with one this version can't read,
    // leaves it as it is here.
    for copy in ["{}", r#"{"announce_cards":"loudly"}"#] {
        Synced::read(&serde_json::from_str(copy).unwrap()).apply(&mut onto);
        assert!(!onto.announce_cards, "{copy}");
    }
}

#[test]
fn older_files_start_muted_and_are_told_of_messages_and_how_a_microphone_was_left_stays_here() {
    let old: Settings = serde_json::from_str(r#"{"nickname":"Sam"}"#).unwrap();
    assert_eq!(old.mic_start, MicStart::Muted);
    assert!(old.message_notices && old.muted_notice && old.mic_left.is_empty());
    assert!(old.mic_on_notice && old.share_after_update, "on by default");
    let untouched = serde_json::to_string(&old).unwrap();
    for field in [
        "message_notices",
        "mic_start",
        "mic_left",
        "muted_notice",
        "mic_on_notice",
        "share_after_update",
    ] {
        assert!(!untouched.contains(field), "{field}: {untouched}");
    }

    let left = MicLeft {
        muted: false,
        deafened: true,
    };
    let changed = Settings {
        message_notices: false,
        mic_start: MicStart::AsLeft,
        mic_left: BTreeMap::from([("voice.example".into(), left)]),
        muted_notice: false,
        mic_on_notice: false,
        share_after_update: false,
        ..Settings::default()
    };
    let text = serde_json::to_string(&changed).unwrap();
    assert!(text.contains(r#""mic_start":"as_left""#), "{text}");
    assert_eq!(serde_json::from_str::<Settings>(&text).unwrap(), changed);

    let travelling = Synced::from_settings(&changed);
    assert!(
        !serde_json::to_string(&travelling)
            .unwrap()
            .contains("mic_left")
    );
    let mut onto = Settings::default();
    travelling.apply(&mut onto);
    assert!(!onto.message_notices && !onto.muted_notice);
    assert!(!onto.mic_on_notice && !onto.share_after_update);
    assert_eq!(onto.mic_start, MicStart::AsLeft);
    assert!(onto.mic_left.is_empty());
}

/// A file as builds before December 2026 wrote it, with something chosen in every group.
#[test]
fn a_full_file_from_an_older_build_keeps_every_choice() -> Result<()> {
    let old = serde_json::json!({
        "servers": [
            {"address": "voice.example", "name": "Friends", "auto_connect": true},
            {"address": "other.example"}
        ],
        "nickname": "Alex",
        "playback_volume_percent": 80,
        "even_out_voices": true,
        "even_out_streams": true,
        "audio_processing": {
            "noise_suppression": true,
            "suppression_level": "very_high",
            "automatic_gain": true,
            "echo_cancellation": true,
            "typing_suppression": false
        },
        "transmission": {
            "mode": "push_to_talk", "ptt_release_ms": 300, "voice_threshold_db": -35
        },
        "keybinds": {
            "toggle_mute": "F8", "toggle_deafen": "", "push_to_talk": "CapsLock"
        },
        "input_device_id": "in", "output_device_id": "out",
        "input_device_name": "Microphone", "output_device_name": "Speakers",
        "auto_download_updates": false,
        "appearance": {
            "scheme": "dark", "light_theme": "grove", "dark_theme": "ember",
            "disable_animations": true, "hide_tray_icon": true
        },
        "user_audio": {"uid=": {"volume_percent": 150, "even_out": false}},
        "stream_volumes": {"uid=": 60},
        "stream_muted": ["uid="],
        "auto_watch": ["uid="],
        "contacts": {"on": true, "people": {"uid=": {"standing": "friend", "name": "Mara"}}},
        "sound_cues": false,
        "hide_system_clients": false,
        "share": {
            "quality": {
                "resolution": "p1440", "frame_rate": 60, "video_kbps": 9000,
                "audio_kbps": 128, "struggle": "smoothness"
            },
            "access": "public",
            "audio": false
        },
        "streaming": {"hardware_av1": false, "fast_capture": false},
        "stream_view": {"beside": true, "details": true, "hide_unjoined": true},
        "skip_install_prompt": true,
        "close_button": "hide_to_tray",
        "window": {"x": 10, "y": 20, "width": 900, "height": 700, "maximized": true},
        "log_pane": {"height": 200, "collapsed": true},
        "chat_height": 400,
        "collapsed_channels": {"voice.example": [1, 2]},
        "open_sections": {"voice.example": [3]},
        "closed_sections": {"voice.example": [5]},
        "chat": {
            "layout": "feed", "hidden": true, "popups": false, "popups_private_only": true,
            "hide_while_watching": true, "tab_bar": "grouped", "history": false,
            "shared_history": false
        },
        "caffeine": {"low_notice": false},
        "caffeine_weight_kg": 70,
        "backend_session": "sealed",
        "settings_sync_version": 12,
        "debug_logging": true,
        "interface_size": 110
    });
    let root = crate::testing::folder("old-file");
    let path = root.join("settings.json");
    fs::write(&path, serde_json::to_vec(&old)?)?;
    let read = load(&path)?.context("the file is there")?;
    save(&path, &read)?;
    assert_eq!(load(&path)?.as_ref(), Some(&read));
    let written: serde_json::Value = serde_json::from_slice(&fs::read(&path)?)?;
    for (key, value) in old.as_object().unwrap() {
        match value.as_object() {
            // A group may have learned new choices, which are written beside the old ones.
            Some(group) => {
                for (name, value) in group {
                    assert_eq!(&written[key][name], value, "{key}.{name}");
                }
            }
            None => assert_eq!(&written[key], value, "{key}"),
        }
    }
    fs::remove_dir_all(root)?;
    Ok(())
}

/// Older builds refuse a file with a field they don't know.
#[test]
fn the_servers_with_only_your_channels_people_are_written_once_there_are_any() {
    let untouched = serde_json::to_string(&Settings::default()).unwrap();
    assert!(!untouched.contains("own_channel_only"), "{untouched}");
    let read: Settings = serde_json::from_str(&untouched).unwrap();
    assert!(read.own_channel_only.is_empty());

    let narrowed = Settings {
        own_channel_only: BTreeSet::from(["voice.example".into()]),
        ..Settings::default()
    };
    let text = serde_json::to_string(&narrowed).unwrap();
    let read: Settings = serde_json::from_str(&text).unwrap();
    assert_eq!(read, narrowed);
}

#[test]
fn a_body_weight_is_saved_here_and_never_travels_with_the_account() {
    let weighed = Settings {
        caffeine_weight_kg: Some(82),
        ..Settings::default()
    };
    let text = serde_json::to_string(&weighed).unwrap();
    let read: Settings = serde_json::from_str(&text).unwrap();
    assert_eq!(read.caffeine_weight_kg, Some(82));
    assert!(
        !serde_json::to_string(&Settings::default())
            .unwrap()
            .contains("caffeine_weight_kg")
    );

    let travelling = serde_json::to_string(&Synced::from_settings(&weighed)).unwrap();
    assert!(!travelling.contains("82") && !travelling.contains("weight"));
    let mut onto = Settings::default();
    Synced::from_settings(&weighed).apply(&mut onto);
    assert_eq!(onto.caffeine_weight_kg, None);
}

#[test]
fn the_output_a_share_takes_its_sound_from_is_kept_on_this_computer_only() {
    let picked = Settings {
        share_output: Some(crate::audio::DeviceChoice {
            id: "wasapi:{headset}".into(),
            name: "Headset".into(),
        }),
        ..Settings::default()
    };
    let text = serde_json::to_string(&picked).unwrap();
    let read: Settings = serde_json::from_str(&text).unwrap();
    assert_eq!(read, picked);
    let untouched = serde_json::to_string(&Settings::default()).unwrap();
    assert!(!untouched.contains("share_output"), "{untouched}");
    // One written in another way costs only itself, never the rest of the file.
    let other = r#"{"share_output":{"device":7},"share":{"access":"public"}}"#;
    let read: Settings = serde_json::from_str(other).unwrap();
    assert_eq!(read.share_output, None);
    assert_eq!(
        read.share.access,
        crate::streaming::publishing::Access::Public
    );

    let travelling = serde_json::to_string(&Synced::from_settings(&picked)).unwrap();
    assert!(!travelling.contains("eadset"), "{travelling}");
}

#[test]
fn drawing_is_written_once_it_is_used_and_travels_without_its_shortcut() {
    let untouched = serde_json::to_string(&Settings::default()).unwrap();
    assert!(!untouched.contains("drawing"), "{untouched}");
    let there = Settings {
        drawing: Drawing {
            open: false,
            colour: Some(3),
            key: "F9".into(),
        },
        ..Settings::default()
    };
    let text = serde_json::to_string(&there).unwrap();
    assert_eq!(serde_json::from_str::<Settings>(&text).unwrap(), there);

    let travelling = serde_json::to_value(Synced::from_settings(&there)).unwrap();
    assert!(!travelling.to_string().contains("F9"), "{travelling}");
    let mut here = Settings {
        drawing: Drawing {
            key: "F10".into(),
            ..Drawing::default()
        },
        ..Settings::default()
    };
    Synced::read(&travelling).apply(&mut here);
    let wanted = Drawing {
        key: "F10".into(),
        ..there.drawing
    };
    assert_eq!(here.drawing, wanted);
    // An older version says nothing about it.
    Synced::read(&serde_json::json!({})).apply(&mut here);
    assert_eq!(here.drawing, wanted);
}

#[test]
fn the_shortcut_for_drawing_counts_while_drawing_is_on_and_nothing_else_has_it() {
    let mut saved = Settings {
        drawing: Drawing {
            key: "F9".into(),
            ..Drawing::default()
        },
        ..Settings::default()
    };
    assert_eq!(saved.keybinds_in_use(), saved.keybinds);
    saved.extras.drawing = Some(true);
    assert_eq!(saved.keybinds_in_use().toggle_drawing, "F9");
    saved.keybinds.toggle_mute = "F9".into();
    assert_eq!(saved.keybinds_in_use(), saved.keybinds);
}

#[test]
fn a_remembered_password_round_trips_sealed_and_is_left_out_when_not_remembered() {
    let plain = serde_json::to_string(&Server::new("one.example")).unwrap();
    assert!(!plain.contains("password"), "{plain}");
    let Some(sealed) = crate::secret::protect("server-secret") else {
        return;
    };
    let server = Server {
        password: sealed,
        ..Server::new("one.example")
    };
    let json = serde_json::to_string(&server).unwrap();
    assert!(!json.contains("server-secret"), "{json}");
    let back: Server = serde_json::from_str(&json).unwrap();
    assert_eq!(back, server);
    assert_eq!(
        crate::secret::unprotect(&back.password).as_deref(),
        Some("server-secret")
    );
}

#[test]
fn streaming_options_round_trip_and_stay_out_of_the_file_when_untouched() {
    let untouched = serde_json::to_string(&Settings::default()).unwrap();
    assert!(!untouched.contains("streaming"), "{untouched}");
    // Both are on until someone turns them off, and off is kept by name.
    assert!(Streaming::default().fast_capture && Streaming::default().hardware_av1);
    for streaming in [
        Streaming {
            hardware_av1: true,
            fast_capture: false,
        },
        Streaming {
            hardware_av1: false,
            fast_capture: true,
        },
    ] {
        let settings = Settings {
            streaming,
            ..Settings::default()
        };
        let json = serde_json::to_string(&settings).unwrap();
        let off = if streaming.fast_capture {
            "\"hardware_av1\":false"
        } else {
            "\"fast_capture\":false"
        };
        assert!(json.contains(off), "{json}");
        let back: Settings = serde_json::from_str(&json).unwrap();
        assert_eq!(back.streaming, streaming);
    }
    // A file from before a default changed that only names the other option.
    let older: Streaming = serde_json::from_str(r#"{"hardware_av1":true}"#).unwrap();
    assert!(older.fast_capture);
    // Turning fast capture off always wrote AV1 beside it, which was off then and stays so.
    let older: Streaming =
        serde_json::from_str(r#"{"hardware_av1":false,"fast_capture":false}"#).unwrap();
    assert!(!older.hardware_av1);
}

/// Older builds refuse a file with a field they don't know.
#[test]
fn lowering_streams_is_only_written_when_switched_on() {
    let untouched = serde_json::to_string(&Settings::default()).unwrap();
    assert!(!untouched.contains("lower_streams"), "{untouched}");
    let on = Settings {
        lower_streams: true,
        ..Settings::default()
    };
    let back: Settings = serde_json::from_str(&serde_json::to_string(&on).unwrap()).unwrap();
    assert!(back.lower_streams);
}

#[test]
fn animations_default_on_and_the_option_is_only_written_when_used() {
    let appearance = Appearance {
        scheme: ColorScheme::Light,
        ..Appearance::default()
    };
    let json = serde_json::to_string(&appearance).unwrap();
    assert!(!json.contains("disable_animations"));
    let read: Appearance = serde_json::from_str(&json).unwrap();
    assert!(!read.disable_animations);
}

#[test]
fn settings_are_portable_and_missing_fields_have_defaults() -> Result<()> {
    assert_eq!(
        serde_json::from_str::<Settings>(include_str!("../../settings.example.json"))?,
        Settings::default()
    );
    let settings = Settings {
        servers: vec![
            Server::new("[::1]:9987"),
            Server {
                name: "Friends".into(),
                address: "voice.example".into(),
                ..Default::default()
            },
        ],
        nickname: "Älex".into(),
        playback_volume_percent: 37,
        audio_processing: crate::audio_processing::Settings {
            noise_suppression: true,
            automatic_gain: true,
            echo_cancellation: true,
            typing_suppression: true,
            ..crate::audio_processing::Settings::default()
        },
        keybinds: Keybinds {
            toggle_mute: "F8".into(),
            toggle_deafen: "Ctrl+Alt+D".into(),
            ..Keybinds::default()
        },
        transmission: crate::transmission::Settings {
            mode: crate::transmission::Mode::VoiceActivation,
            voice_threshold_db: -35,
            ptt_release_ms: 100,
        },
        input_device_id: Some("input-id".into()),
        output_device_id: Some("output-id".into()),
        footer_hidden: true,
        auto_download_updates: false,
        appearance: Appearance {
            scheme: ColorScheme::Light,
            light_theme: ThemeName::Grove,
            dark_theme: ThemeName::Iris,
            disable_animations: true,
            ..Appearance::default()
        },
        ..Settings::default()
    };
    settings.validate()?;
    assert_eq!(
        serde_json::from_str::<Settings>(&serde_json::to_string(&settings)?)?,
        settings
    );
    // A file from before the server list keeps its server, now the only one in the list.
    let minimal = serde_json::from_str::<Settings>(
        r#"{"server_address":"voice.example:9987","nickname":"Alex"}"#,
    )?
    .migrate();
    assert_eq!(minimal.servers, [Server::new("voice.example:9987")]);
    assert!(minimal.server_address.is_empty());
    assert!(!serde_json::to_string(&minimal)?.contains("server_address"));
    minimal.validate()?;
    // Somebody may not know a server yet, or have removed the last one.
    let with = |servers| Settings {
        servers,
        nickname: "Alex".into(),
        ..Settings::default()
    };
    with(Vec::new()).validate()?;
    assert!(with(vec![Server::new(" ")]).validate().is_err());
    assert_eq!(minimal.playback_volume_percent, 100);
    assert_eq!(
        minimal.transmission,
        crate::transmission::Settings::default()
    );
    let old_processing: Settings =
        serde_json::from_str(r#"{"audio_processing":{"noise_suppression":true}}"#)?;
    assert_eq!(
        old_processing.audio_processing.suppression_level,
        crate::audio_processing::SuppressionLevel::Moderate
    );
    // One noise suppression choice, in the two fields older versions read and write.
    let both = serde_json::to_value(settings.audio_processing)?;
    assert_eq!(both["noise_suppression"], true);
    assert_eq!(both["typing_suppression"], true);
    assert_eq!(
        both.as_object().unwrap().len(),
        5,
        "older versions refuse any other"
    );
    let suppression = |json: &str| -> Result<_> {
        Ok(serde_json::from_str::<Settings>(json)?
            .audio_processing
            .suppression())
    };
    use crate::audio_processing::Suppression;
    for (json, choice) in [
        (r#"{}"#, Suppression::Off),
        (
            r#"{"audio_processing":{"noise_suppression":true}}"#,
            Suppression::Standard,
        ),
        (
            r#"{"audio_processing":{"typing_suppression":true}}"#,
            Suppression::Strong,
        ),
        (
            r#"{"audio_processing":{"noise_suppression":true,"typing_suppression":true}}"#,
            Suppression::Strong,
        ),
    ] {
        assert_eq!(suppression(json)?, choice, "{json}");
    }
    let invalid: Settings = serde_json::from_str(r#"{"transmission":{"ptt_release_ms":501}}"#)?;
    assert!(invalid.validate().is_err());
    assert_eq!(
        minimal.audio_processing,
        crate::audio_processing::Settings::default()
    );
    assert!(
        serde_json::from_str::<Settings>(r#"{"audio_processing":{"noise_suppresion":true}}"#)
            .is_err()
    );
    assert_eq!(minimal.keybinds, Keybinds::default());
    assert!(
        minimal.auto_download_updates,
        "updates download unless turned off"
    );
    assert!(
        !serde_json::to_string(&Settings::default())?.contains("auto_download_updates"),
        "the default stays out of the file"
    );
    assert!(serde_json::to_string(&settings)?.contains(r#""auto_download_updates":false"#));
    assert!(serde_json::from_str::<Settings>(r#"{"nicknmae":"Alex"}"#).is_err());
    let themed: Settings =
        serde_json::from_str(r#"{"appearance":{"scheme":"dark","dark_theme":"ember"}}"#)?;
    assert_eq!(themed.appearance.light_theme, ThemeName::Flexspeak);
    assert_eq!(themed.appearance.theme(true), ThemeName::Ember);
    assert!(
        !serde_json::to_string(&Settings::default())?.contains("appearance"),
        "the default appearance stays out of the file"
    );
    assert!(
        Settings {
            playback_volume_percent: 101,
            ..Settings::default()
        }
        .validate()
        .is_err()
    );
    Ok(())
}

#[test]
fn save_replaces_complete_settings_and_failed_load_preserves_the_file() -> Result<()> {
    let root = crate::testing::folder("settings-test");
    let path = root.join("settings.json");
    assert_eq!(load(&path)?, None);
    assert!(
        !path.exists(),
        "Starting setup must not create a completed config"
    );
    let mut settings = Settings {
        nickname: "Saved name".into(),
        ..Settings::default()
    };
    save(&path, &settings)?;
    assert_eq!(load(&path)?, Some(settings.clone()));
    let old = fs::read(&path)?;
    settings.playback_volume_percent = 200;
    assert!(save(&path, &settings).is_err());
    assert_eq!(fs::read(&path)?, old);
    fs::write(&path, "{ malformed")?;
    assert!(load(&path).is_err());
    assert_eq!(fs::read_to_string(&path)?, "{ malformed");
    fs::remove_dir_all(root)?;
    Ok(())
}

fn travelling() -> Settings {
    Settings {
        servers: vec![
            Server {
                name: "Friends".into(),
                address: "voice.example".into(),
                auto_connect: true,
                password: "sealed-secret".into(),
                default_channel: Some(DefaultChannel {
                    id: 7,
                    name: "Raid night".into(),
                }),
                identity: "ab".repeat(20),
                new_there: true,
                nickname: "Sammy".into(),
                own_name: "The Friends' Place".into(),
                icon: "ab12.png".into(),
                large_chat: true,
            },
            Server::new("other.example:9988"),
        ],
        nickname: "Sam".into(),
        transmission: crate::transmission::Settings {
            mode: crate::transmission::Mode::VoiceActivation,
            voice_threshold_db: -30,
            ptt_release_ms: 200,
        },
        appearance: Appearance {
            scheme: ColorScheme::Light,
            light_theme: ThemeName::Ocean,
            ..Appearance::default()
        },
        footer_hidden: true,
        chat: Chat {
            hidden: false,
            popups: false,
            ..Chat::default()
        },
        close_button: CloseButton::HideToTray,
        sound_cues: false,
        hide_system_clients: false,
        even_out_voices: true,
        even_out_streams: true,
        lower_streams: true,
        user_audio: BTreeMap::from([(
            "uid-1".into(),
            UserAudio {
                volume_percent: 150,
                muted: true,
                even_out: false,
            },
        )]),
        stream_volumes: BTreeMap::from([("uid-2".into(), 60)]),
        stream_muted: BTreeSet::from(["uid-3".into()]),
        contacts: crate::contacts::Settings {
            on: true,
            people: BTreeMap::from([(
                "uid-1".into(),
                crate::contacts::Contact {
                    standing: crate::contacts::Standing::Blocked,
                    name: "Theo".into(),
                },
            )]),
        },
        ..Settings::default()
    }
}

#[test]
fn closing_quits_unless_told_otherwise_also_for_an_account_that_had_the_old_default() {
    assert_eq!(Settings::default().close_button, CloseButton::Quit);
    let closing = |close_button| Settings {
        close_button,
        ..Settings::default()
    };
    let taken = |copy: serde_json::Value, here| {
        let mut onto = closing(here);
        Synced::read(&copy).apply(&mut onto);
        onto.close_button
    };
    for here in CloseButton::ALL {
        let old = serde_json::json!({"close_button": "ask"});
        assert_eq!(taken(old, here), CloseButton::Quit);
        assert_eq!(taken(serde_json::json!({}), here), here);
        for choice in CloseButton::ALL {
            let copy = serde_json::to_value(Synced::from_settings(&closing(choice))).unwrap();
            assert_eq!(taken(copy, here), choice);
        }
    }
}

#[test]
fn synced_settings_round_trip_what_travels() {
    let from = travelling();
    let json = serde_json::to_value(Synced::from_settings(&from)).unwrap();
    assert_eq!(Synced::read(&json), Synced::from_settings(&from));
    let mut onto = Settings::default();
    Synced::read(&json).apply(&mut onto);
    assert_eq!(onto.nickname, "Sam");
    assert_eq!(onto.transmission, from.transmission);
    assert_eq!(onto.appearance, from.appearance);
    assert!(onto.footer_hidden);
    assert!(!onto.chat.popups);
    assert!(onto.chat.hidden, "each computer opens its own");
    assert_eq!(onto.close_button, CloseButton::HideToTray);
    assert!(!onto.sound_cues);
    assert!(!onto.hide_system_clients);
    assert!(onto.even_out_voices);
    assert!(onto.even_out_streams);
    assert!(onto.lower_streams);
    assert_eq!(onto.user_audio, from.user_audio);
    assert_eq!(onto.contacts, from.contacts);
    assert_eq!(onto.stream_volumes, from.stream_volumes);
    assert_eq!(onto.stream_muted, from.stream_muted);
    assert_eq!(onto.servers.len(), 2);
    assert!(onto.servers[0].auto_connect);
    assert_eq!(onto.servers[0].name, "Friends");
    assert_eq!(onto.servers[0].nickname, "Sammy");
    assert!(Synced::read(&json).matches(&onto));
}

#[test]
fn opening_or_folding_the_chat_changes_nothing_that_travels() {
    let folded = travelling();
    let mut open = folded.clone();
    open.chat.hidden = !folded.chat.hidden;
    assert_eq!(Synced::from_settings(&open), Synced::from_settings(&folded));
    // Neither does a copy from a version that sends it.
    let mut copy = Synced::from_settings(&folded);
    copy.chat = Some(open.chat);
    let mut onto = folded.clone();
    copy.apply(&mut onto);
    assert_eq!(onto.chat, folded.chat);
}

#[test]
fn passwords_never_travel_and_a_local_one_survives() {
    let from = travelling();
    let text = serde_json::to_string(&Synced::from_settings(&from)).unwrap();
    assert!(!text.contains("password"), "{text}");
    assert!(!text.contains("sealed-secret"), "{text}");
    // Neither does the identity chosen for a server: it is a file on this computer. And so
    // it is asked on each of them whether a server knows you by another.
    assert!(
        !text.contains("identity") && !text.contains("abab"),
        "{text}"
    );
    assert!(!text.contains("new_there"), "{text}");
    // This computer remembers a password for voice.example; the fetched list keeps it.
    let mut here = Settings {
        servers: vec![Server {
            password: "kept-here".into(),
            identity: "cd".repeat(20),
            new_there: true,
            ..Server::new(" voice.example ")
        }],
        ..Settings::default()
    };
    let fetched = Synced {
        servers: Some(vec![
            SyncedServer {
                name: "Renamed".into(),
                address: "voice.example".into(),
                auto_connect: false,
                default_channel: None,
                nickname: None,
                large_chat: None,
            },
            SyncedServer {
                address: "new.example".into(),
                ..SyncedServer::default()
            },
        ]),
        ..Synced::default()
    };
    fetched.apply(&mut here);
    assert_eq!(here.servers[0].password, "kept-here");
    assert_eq!(here.servers[0].identity, "cd".repeat(20));
    assert_eq!(
        here.servers[1].identity,
        "cd".repeat(20),
        "as one added here"
    );
    assert_eq!(here.servers[0].name, "Renamed");
    assert!(here.servers[0].new_there && !here.servers[1].new_there);
    assert_eq!(here.servers[1].password, "");
}

/// A version of the app from before nicknames for one server sends its list without them.
#[test]
fn a_servers_nickname_travels_and_an_older_version_doesnt_clear_it() {
    let nickname_after = |sent: Option<&str>| {
        let mut here = Settings {
            servers: vec![Server {
                nickname: "Sammy".into(),
                ..Server::new("voice.example")
            }],
            ..Settings::default()
        };
        let fetched = Synced {
            servers: Some(vec![SyncedServer {
                address: "voice.example".into(),
                nickname: sent.map(str::to_owned),
                ..SyncedServer::default()
            }]),
            ..Synced::default()
        };
        fetched.apply(&mut here);
        here.servers.remove(0).nickname
    };
    assert_eq!(nickname_after(Some(" Robin ")), "Robin");
    assert_eq!(nickname_after(Some("")), "", "back to the usual one");
    assert_eq!(nickname_after(None), "Sammy");
    assert_eq!(nickname_after(Some("x")), "Sammy", "no server takes it");
}

#[test]
fn a_servers_large_chat_travels_and_an_older_version_doesnt_switch_it() {
    for (here, sent, after) in [
        (false, Some(true), true),
        (true, Some(false), false),
        (true, None, true),
        (false, None, false),
    ] {
        let mut settings = Settings {
            servers: vec![Server {
                large_chat: here,
                ..Server::new("voice.example")
            }],
            ..Settings::default()
        };
        let fetched = Synced {
            servers: Some(vec![SyncedServer {
                address: "voice.example".into(),
                large_chat: sent,
                ..SyncedServer::default()
            }]),
            ..Synced::default()
        };
        fetched.apply(&mut settings);
        assert_eq!(settings.servers[0].large_chat, after, "{here} and {sent:?}");
    }
}

#[test]
fn a_server_whose_address_was_changed_elsewhere_keeps_its_identity_but_no_password() {
    let server = |name: &str, address: &str, identity: &str| Server {
        name: name.into(),
        password: "sealed".into(),
        identity: identity.into(),
        own_name: address.into(),
        icon: format!("{identity}.png"),
        ..Server::new(address)
    };
    let mut here = Settings {
        servers: vec![
            server("Guild", "old.example", "ab"),
            server("", "ts.example", "cd"),
            server("Gone", "gone.example", "ef"),
        ],
        ..Settings::default()
    };
    let there = |name: &str, address: &str| SyncedServer {
        name: name.into(),
        address: address.into(),
        ..SyncedServer::default()
    };
    let fetched = Synced {
        servers: Some(vec![
            there("Guild", "new.example"),
            there("Added", "added.example"),
            there("Named", "TS.example:9987"),
        ]),
        ..Synced::default()
    };
    fetched.apply(&mut here);
    let kept: Vec<_> = here
        .servers
        .iter()
        .map(|server| (server.identity.as_str(), server.password.as_str()))
        .collect();
    assert_eq!(kept, [("ab", ""), ("", ""), ("cd", "sealed")]);
    // So does its picture; what it calls itself was the old address's own.
    let looks: Vec<_> = here
        .servers
        .iter()
        .map(|server| (server.icon.as_str(), server.own_name.as_str()))
        .collect();
    assert_eq!(looks, [("ab.png", ""), ("", ""), ("cd.png", "ts.example")]);

    // Without a name, it is the one that differs where it stood.
    let list = || vec![server("", "a.example", "ab"), server("", "b.example", "cd")];
    for (addresses, identities) in [
        (&["moved.example", "b.example"][..], &["ab", "cd"][..]),
        (
            &["a.example", "b.example", "added.example"],
            &["ab", "cd", ""],
        ),
        (&["b.example", "added.example"], &["cd", ""]),
    ] {
        let mut here = Settings {
            servers: list(),
            ..Settings::default()
        };
        let servers = addresses.iter().map(|address| there("", address)).collect();
        let fetched = Synced {
            servers: Some(servers),
            ..Synced::default()
        };
        fetched.apply(&mut here);
        let kept: Vec<_> = here.servers.iter().map(|s| s.identity.as_str()).collect();
        assert_eq!(kept, identities, "{addresses:?}");
    }
}

#[test]
fn applying_leaves_what_stays_on_this_computer_alone() {
    let mut here = Settings {
        playback_volume_percent: 30,
        input_device_id: Some("input-id".into()),
        output_device_id: Some("output-id".into()),
        input_device_name: Some("Desk Microphone".into()),
        output_device_name: Some("Headset".into()),
        keybinds: Keybinds {
            toggle_mute: "F8".into(),
            ..Keybinds::default()
        },
        window: Some(WindowPlace {
            x: 1,
            y: 2,
            width: 800,
            height: 600,
            maximized: false,
        }),
        sidebar_width: Some(300),
        chat_height: Some(320),
        log_pane: LogPane {
            height: 200,
            collapsed: true,
        },
        share_viewers_open: true,
        collapsed_channels: BTreeMap::from([("voice.example".into(), BTreeSet::from([4]))]),
        open_sections: BTreeMap::from([("voice.example".into(), BTreeSet::from([5]))]),
        closed_sections: BTreeMap::from([("voice.example".into(), BTreeSet::from([6]))]),
        own_channel_only: BTreeSet::from(["voice.example".into()]),
        streaming: Streaming {
            hardware_av1: true,
            fast_capture: false,
        },
        skip_install_prompt: true,
        backend_session: Some("sealed".into()),
        settings_sync_version: 7,
        whisper: crate::whisper::Settings {
            reply_key: "F9".into(),
            ..Default::default()
        },
        ..Settings::default()
    };
    let before = here.clone();
    let text = serde_json::to_string(&Synced::from_settings(&here)).unwrap();
    for local in [
        "playback_volume",
        "input_device",
        "output_device",
        "keybinds",
        "window",
        "sidebar",
        "log_pane",
        "share_viewers",
        "collapsed",
        "open_sections",
        "closed_sections",
        "own_channel_only",
        "own_name",
        "icon",
        "streaming",
        "skip_install",
        "monster",
        "settings_sync",
        "whisper",
    ] {
        assert!(!text.contains(local), "{local} travelled: {text}");
    }
    Synced::from_settings(&travelling()).apply(&mut here);
    assert_eq!(here.nickname, "Sam");
    here.servers = before.servers.clone();
    here.nickname = before.nickname.clone();
    assert_eq!(here.playback_volume_percent, 30);
    assert_eq!(here.input_device_id, before.input_device_id);
    assert_eq!(here.output_device_id, before.output_device_id);
    assert_eq!(here.input_device_name, before.input_device_name);
    assert_eq!(here.output_device_name, before.output_device_name);
    assert_eq!(here.keybinds, before.keybinds);
    assert_eq!(here.whisper, before.whisper);
    assert_eq!(here.window, before.window);
    assert_eq!(here.sidebar_width, before.sidebar_width);
    assert_eq!(here.chat_height, before.chat_height);
    assert_eq!(here.log_pane, before.log_pane);
    assert!(here.share_viewers_open);
    assert_eq!(here.collapsed_channels, before.collapsed_channels);
    assert_eq!(here.open_sections, before.open_sections);
    assert_eq!(here.closed_sections, before.closed_sections);
    assert_eq!(here.own_channel_only, before.own_channel_only);
    assert_eq!(here.streaming, before.streaming);
    assert!(here.skip_install_prompt);
    assert_eq!(here.backend_session, before.backend_session);
    assert_eq!(here.settings_sync_version, 7);
}

#[test]
fn unknown_missing_and_unreadable_synced_fields_are_tolerated() {
    let mut here = Settings {
        nickname: "Here".into(),
        footer_hidden: true,
        ..Settings::default()
    };
    // From a newer version: a field this one doesn't know, a nickname, and a footer value
    // of a shape it can't read. Everything else is missing.
    let fetched = Synced::read(&serde_json::json!({
        "laser_mode": true,
        "nickname": "Sam",
        "footer_hidden": { "new": "shape" },
        "transmission": { "mode": "push_to_talk", "voice_threshold_db": 5, "ptt_release_ms": 9999 },
    }));
    assert_eq!(fetched.nickname.as_deref(), Some("Sam"));
    assert_eq!(fetched.footer_hidden, None);
    let before = here.clone();
    fetched.apply(&mut here);
    assert_eq!(here.nickname, "Sam");
    assert!(here.footer_hidden, "unreadable keeps this computer's");
    assert_eq!(
        here.transmission, before.transmission,
        "invalid keeps this computer's"
    );
    assert_eq!(
        here.servers, before.servers,
        "missing keeps this computer's"
    );
    assert_eq!(here.appearance, before.appearance);
    // Something that isn't an object at all changes nothing.
    let mut same = before.clone();
    Synced::read(&serde_json::json!([1, 2])).apply(&mut same);
    assert_eq!(same, before);
    // An empty server list or a blank nickname would make the settings invalid.
    let mut kept = before.clone();
    Synced::read(&serde_json::json!({ "servers": [], "nickname": "  " })).apply(&mut kept);
    assert_eq!(kept, before);
}
