use super::*;
use std::path::Path;

use super::recordings::{decode, leveled, loudness, resampled, settled};
use super::settings::Legacy;
use crate::audio::RATE;

pub(super) fn wav(channels: u16, rate: u32, samples: &[i16]) -> Vec<u8> {
    let data: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
    let mut out = b"RIFF\0\0\0\0WAVEfmt ".to_vec();
    out.extend(16_u32.to_le_bytes());
    out.extend(1_u16.to_le_bytes());
    out.extend(channels.to_le_bytes());
    out.extend(rate.to_le_bytes());
    out.extend((rate * u32::from(channels) * 2).to_le_bytes());
    out.extend((channels * 2).to_le_bytes());
    out.extend(16_u16.to_le_bytes());
    // A chunk to skip, of odd length, as the real files have.
    out.extend(b"LIST");
    out.extend(3_u32.to_le_bytes());
    out.extend(b"abc\0");
    out.extend(b"data");
    out.extend((data.len() as u32).to_le_bytes());
    out.extend(data);
    out
}

#[test]
fn wav_files_decode_to_mono_at_the_app_rate() {
    let same = decode(&wav(1, RATE as u32, &[16384, -16384])).unwrap();
    assert_eq!(same, [0.5, -0.5]);
    let stereo = decode(&wav(2, RATE as u32, &[16384, 0])).unwrap();
    assert_eq!(stereo, [0.25]);
    let slower = decode(&wav(1, 24_000, &[0, 16384])).unwrap();
    assert_eq!(slower.len(), 4, "doubled to reach the app's rate");
    assert!((slower[1] - 0.25).abs() < 1e-3, "interpolated");
}

#[test]
fn anything_but_16_bit_pcm_wav_is_refused() {
    assert!(decode(b"not a wav").is_none());
    assert!(decode(b"RIFF\0\0\0\0WAVE").is_none());
    let mut float = wav(1, RATE as u32, &[1]);
    float[20] = 3;
    assert!(decode(&float).is_none());
    let truncated = wav(1, RATE as u32, &[1, 2, 3]);
    assert!(decode(&truncated[..truncated.len() - 7]).is_none_or(|s| s.len() < 3));
}

#[test]
fn an_install_gives_only_the_sounds_it_can_read() {
    let folder = std::env::temp_dir().join(format!("flexspeak-sounds-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(
        folder.join(Sound::Poke.file_name().unwrap()),
        wav(1, RATE as u32, &[16384]),
    )
    .unwrap();
    std::fs::write(folder.join(Sound::MicOn.file_name().unwrap()), b"not a wav").unwrap();
    let bank = Bank::from_folder(folder.clone());

    assert_eq!(bank.get(Sound::Poke).map(|samples| samples.len()), Some(1));
    assert!(bank.get(Sound::MicOn).is_none(), "unreadable");
    assert!(bank.get(Sound::MicOff).is_none(), "missing");
    assert_eq!(bank.shown(&Pack::TeamSpeak), Pack::TeamSpeak);
    std::fs::remove_dir_all(&folder).unwrap();
    assert!(bank.get(Sound::Poke).is_some(), "kept once it has played");
    let none = Bank::from_folder("/no/such/folder".into());
    assert!(none.is_empty());
    assert_eq!(none.shown(&Pack::TeamSpeak), Pack::Flexspeak);
    assert_eq!(none.shown(&Pack::Soft), Pack::Soft);
}

#[test]
fn what_one_teamspeak_lacks_comes_from_the_other() {
    let root = std::env::temp_dir().join(format!("flexspeak-both-{}", std::process::id()));
    let (six, three) = (root.join("six"), root.join("three"));
    for folder in [&six, &three] {
        std::fs::create_dir_all(folder).unwrap();
    }
    wav_file(&six, Sound::PersonJoinedChannel, 600.0);
    wav_file(&three, Sound::PersonJoinedChannel, 900.0);
    wav_file(&three, Sound::FriendJoinedChannel, 1200.0);
    let both = Bank::from_folders(vec![root.join("gone"), six.clone(), three]);
    let heard = |bank: &Bank, sound| bank.get(sound).map(|samples| pitch(&samples).round());
    assert_eq!(both.folders.len(), 2);
    let anyone = heard(&both, Sound::PersonJoinedChannel).unwrap();
    assert!(
        (anyone - 600.0).abs() < 8.0,
        "the newer one's, not {anyone}"
    );
    let friend = heard(&both, Sound::FriendJoinedChannel).unwrap();
    assert!((friend - 1200.0).abs() < 8.0, "{friend}");
    // Without TeamSpeak 3 a friend is still told apart, by Flexspeak's own sound.
    let alone = Bank::from_folder(six);
    assert!(alone.get(Sound::FriendJoinedChannel).is_none());
    assert_eq!(
        samples(&Pack::TeamSpeak, Sound::FriendJoinedChannel, &alone),
        samples(&Pack::Flexspeak, Sound::FriendJoinedChannel, &alone)
    );
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn only_coming_and_going_sounds_different_for_people_you_marked() {
    use Standing::{Blocked, Friend};
    for sound in Sound::ALL {
        assert_eq!(sound.by(None).listed(), sound);
    }
    for arrived in [
        Sound::PersonJoinedChannel,
        Sound::PersonConnected,
        Sound::PersonMovedIn,
        Sound::PersonKickedIntoChannel,
    ] {
        assert_eq!(
            arrived.by(Some(Friend)).listed(),
            Sound::FriendJoinedChannel
        );
        assert_eq!(
            arrived.by(Some(Blocked)).listed(),
            Sound::BlockedJoinedChannel
        );
    }
    for left in [
        Sound::PersonLeftChannel,
        Sound::PersonDisconnected,
        Sound::PersonMovedOut,
    ] {
        assert_eq!(left.by(Some(Friend)).listed(), Sound::FriendLeftChannel);
        assert_eq!(left.by(Some(Blocked)).listed(), Sound::BlockedLeftChannel);
    }
    for other in [
        Sound::PersonBanned,
        Sound::PersonLostConnection,
        Sound::PersonRecordingStarted,
    ] {
        assert_eq!(other.by(Some(Friend)).listed(), other);
    }
}

#[test]
fn teamspeaks_recordings_say_what_happened_whoever_it_was() {
    let names = |sound: Sound, by| -> Vec<String> {
        (sound.by(by).sources().into_iter())
            .map(|(name, _)| name)
            .collect()
    };
    let friend = Some(Standing::Friend);
    let blocked = Some(Standing::Blocked);
    for (sound, event) in [
        (Sound::PersonJoinedChannel, "switched_tocurrentchannel"),
        (Sound::PersonLeftChannel, "switched_awayfromcurrentchannel"),
        (Sound::PersonMovedIn, "moved_tocurrentchannel"),
        (Sound::PersonMovedOut, "moved_awayfromcurrentchannel"),
        (
            Sound::PersonConnected,
            "connection_connected_currentchannel",
        ),
        (
            Sound::PersonDisconnected,
            "connection_disconnected_currentchannel",
        ),
        (
            Sound::PersonKickedIntoChannel,
            "kicked_channel_tocurrentchannel",
        ),
    ] {
        assert_eq!(names(sound, None), [format!("neutral_{event}.wav")]);
        assert_eq!(names(sound, friend), [format!("friend_{event}.wav")]);
        assert_eq!(names(sound, blocked), [format!("blocked_user_{event}.wav")]);
    }
    // These keep their own place in Settings, so without TeamSpeak 3 anyone's will do.
    for (sound, event) in [
        (
            Sound::PersonLostConnection,
            "connection_connectionlost_currentchannel",
        ),
        (
            Sound::PersonKickedFromChannel,
            "kicked_channel_awayfromcurrentchannel",
        ),
        (
            Sound::PersonKickedFromServer,
            "kicked_server_currentchannel",
        ),
        (Sound::PersonBanned, "banned_server_currentchannel"),
    ] {
        assert_eq!(names(sound, None), [format!("neutral_{event}.wav")]);
        assert_eq!(
            names(sound, friend),
            [
                format!("friend_{event}.wav"),
                format!("neutral_{event}.wav")
            ]
        );
    }
    assert_eq!(names(Sound::Poke, friend), ["you_were_poked.wav"]);
    assert_eq!(
        names(Sound::WhisperReceived, None),
        ["whisper_received.wav", "whisper_notify.wav"]
    );
    // One arriving as another is moved in is two sounds, not one repeated.
    assert_ne!(
        Sound::PersonMovedIn.by(friend).id(),
        Sound::PersonJoinedChannel.by(friend).id()
    );
    assert_ne!(
        Sound::PersonMovedIn.by(friend).id(),
        Sound::PersonMovedIn.by(blocked).id()
    );
}

/// Every recording the pack names is there, in the TeamSpeak installs of this computer.
#[test]
#[ignore = "needs TeamSpeak 3 and TeamSpeak 6 installed"]
fn the_installed_teamspeaks_have_every_recording() {
    let bank = Bank::installed();
    for sound in Sound::ALL {
        for by in [None, Some(Standing::Friend), Some(Standing::Blocked)] {
            let sources = sound.by(by).sources();
            let Some(source) = sources.first() else {
                assert_eq!(sound, Sound::WatchRequested);
                continue;
            };
            // Nobody's recording is told apart by who it was.
            if by.is_some() && source.0.contains("recording") {
                continue;
            }
            assert!(
                bank.read(sound, source.clone()).is_some(),
                "{sound:?} {by:?}: {}",
                source.0
            );
        }
    }
}

fn tone(amplitude: f32, hertz: f32, length: usize) -> Vec<f32> {
    (0..length)
        .map(|i| amplitude * (std::f32::consts::TAU * hertz * i as f32 / RATE as f32).sin())
        .collect()
}

fn peak(samples: &[f32]) -> f32 {
    samples.iter().fold(0.0, |peak, s| peak.max(s.abs()))
}

#[test]
fn teamspeak_sounds_all_come_out_equally_loud_and_without_silence() {
    let quiet = leveled(tone(0.1, 1000.0, RATE / 2));
    let loud = leveled(tone(0.7, 1000.0, RATE / 2));
    assert!((peak(&quiet) - peak(&loud)).abs() < 0.005);
    assert!(
        (loudness(&quiet).unwrap() + 14.0).abs() < 0.1,
        "{:?}",
        loudness(&quiet)
    );
    // To the ear a high note is louder than a lower one of the same size, so it gets less.
    assert!(peak(&leveled(tone(0.7, 4000.0, RATE / 2))) < peak(&loud) * 0.85);

    // TeamSpeak's stream sounds end in half a second of nothing, which would hold up the
    // next sound.
    let padded = [
        vec![0.0; RATE / 10],
        tone(0.3, 1000.0, RATE / 4),
        vec![0.0; RATE / 2],
    ]
    .concat();
    let trimmed = leveled(padded);
    assert!(
        trimmed.len() >= RATE / 4 && trimmed.len() < RATE / 4 + RATE / 20,
        "{}",
        trimmed.len()
    );

    // Nothing is raised without limit, pushed into clipping, or made out of silence.
    let faint = leveled(tone(0.001, 1000.0, RATE / 2));
    assert!(peak(&faint) < 0.003, "{}", peak(&faint));
    let mut click = vec![0.0; RATE / 2];
    click[100] = 0.5;
    assert!(peak(&leveled(click)) <= 0.9 + 1e-6);
    assert!(leveled(vec![0.0; 64]).iter().all(|sample| *sample == 0.0));
    assert!(leveled(Vec::new()).is_empty());
}

/// Cycles a second, from the crossings of zero going up.
fn pitch(samples: &[f32]) -> f32 {
    let crossings = samples
        .windows(2)
        .filter(|pair| pair[0] < 0.0 && pair[1] >= 0.0)
        .count();
    crossings as f32 * RATE as f32 / samples.len() as f32
}

fn wav_file(folder: &Path, sound: Sound, hertz: f32) {
    let samples: Vec<i16> = tone(0.2, hertz, RATE / 2)
        .iter()
        .map(|sample| (sample * 32767.0) as i16)
        .collect();
    std::fs::write(
        folder.join(sound.file_name().unwrap()),
        wav(1, RATE as u32, &samples),
    )
    .unwrap();
}

#[test]
fn viewers_hear_teamspeaks_stream_sounds_a_little_higher() {
    let folder = std::env::temp_dir().join(format!("flexspeak-viewers-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    wav_file(&folder, Sound::StreamStarted, 622.0);
    wav_file(&folder, Sound::StreamStopped, 659.0);
    let bank = Bank::from_folder(folder.clone());

    // TeamSpeak plays the same file whoever starts the stream.
    assert_eq!(
        bank.get(Sound::PersonStreamStarted),
        bank.get(Sound::StreamStarted)
    );
    // It has no sound for viewers, so they get its stream sounds raised.
    assert!(Sound::ViewerJoined.file_name().is_none());
    let joined = &bank.get(Sound::ViewerJoined).expect("from stream started");
    let left = &bank.get(Sound::ViewerLeft).expect("from stream stopped");
    let tone_up = 622.0 * 2_f32.powf(2.0 / 12.0);
    let semitone_up = 659.0 * 2_f32.powf(1.0 / 12.0);
    assert!((pitch(joined) - tone_up).abs() < 8.0, "{}", pitch(joined));
    assert!((pitch(left) - semitone_up).abs() < 8.0, "{}", pitch(left));
    // Shorter by as much as it is higher, and as loud as the rest before the volume.
    let stream = &bank.get(Sound::StreamStarted).unwrap();
    assert!(joined.len() < stream.len() * 9 / 10);
    assert!((loudness(joined).unwrap() - LEVEL_DB).abs() < 0.3);
    for viewer in [joined, left] {
        assert!(viewer[0].abs() < 0.01 && viewer[viewer.len() - 1].abs() < 0.01);
    }
    std::fs::remove_dir_all(&folder).unwrap();

    // Without the stream sound there is nothing to make it from.
    let folder = std::env::temp_dir().join(format!("flexspeak-viewer-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    wav_file(&folder, Sound::StreamStarted, 622.0);
    let bank = Bank::from_folder(folder.clone());
    assert!(bank.get(Sound::ViewerJoined).is_some());
    assert!(bank.get(Sound::ViewerLeft).is_none());
    std::fs::remove_dir_all(&folder).unwrap();
    assert!(Bank::from_folder("/no/such/folder".into()).is_empty());
}

#[test]
fn a_sped_up_sound_keeps_its_level_and_nothing_folds_back() {
    let sped = resampled(&tone(0.5, 1000.0, RATE / 2), 1.5);
    assert!((pitch(&sped) - 1500.0).abs() < 8.0, "{}", pitch(&sped));
    assert!((peak(&sped[100..sped.len() - 100]) - 0.5).abs() < 0.02);
    assert!(sped.len().abs_diff(RATE / 3) <= 1);
    // A tone above what the higher speed can hold is filtered out, not folded back down.
    let high = resampled(&tone(0.5, 20_000.0, RATE / 2), 1.5);
    assert!(peak(&high[100..high.len() - 100]) < 0.05, "{}", peak(&high));
}

#[test]
fn the_room_is_cut_short_after_the_notes_and_the_notes_are_left_whole() {
    // A note, then a room ringing on 30 dB down for a second.
    let note = tone(0.5, 600.0, RATE / 4);
    let room: Vec<f32> = tone(0.016, 600.0, RATE)
        .iter()
        .enumerate()
        .map(|(index, sample)| sample * (-(index as f32) / RATE as f32 * 2.0).exp())
        .collect();
    let sound = [note.clone(), room].concat();
    let settled = settled(sound.clone());
    assert_eq!(settled[..note.len()], note[..], "the note is untouched");
    let after = settled.len() - note.len();
    assert!(after > RATE / 50 && after < RATE / 3, "{after}");
    assert!(settled[settled.len() - 1].abs() < 1e-4, "it ends faded out");
    // A sound that never falls away is left as it is.
    let steady = tone(0.5, 600.0, RATE / 4);
    assert_eq!(
        super::recordings::settled(steady.clone()).len(),
        steady.len()
    );
    assert!(super::recordings::settled(Vec::new()).is_empty());
}

#[test]
fn every_pack_is_as_loud_as_the_others_and_none_clips() {
    let bank = Bank::default();
    for pack in [Pack::Flexspeak, Pack::Soft] {
        let mut levels: Vec<f32> = Sound::ALL
            .into_iter()
            .map(|sound| {
                let made = samples(&pack, sound, &bank);
                assert!(peak(&made) > 0.05, "{pack:?} {sound:?} is too quiet");
                assert!(peak(&made) <= 0.9, "{pack:?} {sound:?} is too loud");
                // As loud as the rest, but for the sounds meant to be quieter.
                loudness(&made).unwrap() + sound.under_db()
            })
            .collect();
        levels.sort_by(f32::total_cmp);
        let middle = (levels[levels.len() / 2 - 1] + levels[levels.len() / 2]) / 2.0;
        // A changed recipe moves this: put the difference into `Pack::gain`.
        assert!(
            (middle - LEVEL_DB).abs() < 0.3,
            "{pack:?} plays at {middle}"
        );
        assert!(
            levels[levels.len() - 1] - levels[0] < 12.0,
            "{pack:?} keeps its sounds within reach of each other"
        );
    }
    // Without TeamSpeak its pack is Flexspeak's, and with it a missing file is too.
    assert_eq!(
        samples(&Pack::TeamSpeak, Sound::Poke, &bank),
        samples(&Pack::Flexspeak, Sound::Poke, &bank)
    );
    let installed = Bank::with(Sound::Poke, vec![0.25]);
    assert_eq!(samples(&Pack::TeamSpeak, Sound::Poke, &installed), [0.25]);
    // Viewers are 6 dB under the rest in every pack.
    let viewer = Bank::with(Sound::ViewerJoined, vec![0.25]);
    let under = samples(&Pack::TeamSpeak, Sound::ViewerJoined, &viewer)[0];
    assert!((20.0 * (under / 0.25).log10() + 6.0).abs() < 1e-3);
    for pack in [Pack::Flexspeak, Pack::Soft] {
        let quieter = loudness(&samples(&pack, Sound::ViewerJoined, &bank)).unwrap();
        let made = match pack {
            Pack::Soft => soft_samples(Sound::ViewerJoined.soft()),
            _ => cue_samples(Sound::ViewerJoined.cue()),
        };
        let full = loudness(&made).unwrap() + 20.0 * pack.gain().log10();
        assert!((full - quieter - 6.0).abs() < 0.01, "{pack:?}");
    }
    assert_eq!(
        samples(&Pack::TeamSpeak, Sound::MicOn, &installed),
        samples(&Pack::Flexspeak, Sound::MicOn, &bank)
    );
}

#[test]
fn the_volume_moves_in_even_steps_and_starts_in_the_middle() {
    let at = |volume| Settings {
        volume,
        ..Settings::default()
    };
    assert_eq!(Settings::default().volume, 50);
    assert_eq!(at(0).gain(), 0.0, "off");
    assert!(
        (at(100).gain() - 1.0).abs() < 1e-6,
        "the sounds as they are"
    );
    assert!((at(50).gain() - 0.1).abs() < 1e-6, "20 dB under full");
    for volume in (10..=90).step_by(10) {
        let step = at(volume + 10).gain() / at(volume).gain();
        assert!((20.0 * step.log10() - 4.0).abs() < 1e-3, "{volume}");
    }
    assert!(at(1).gain() > 0.01, "the quietest setting is still heard");
    assert_eq!(at(200).gain(), at(100).gain());
}

#[test]
fn an_older_volume_becomes_the_one_that_sounds_the_same() {
    let read = |json: &str| serde_json::from_str::<Settings>(json).unwrap();
    // A tenth of full scale with TeamSpeak's sounds is the middle of the new slider.
    let quiet = read(r#"{"volume_percent":10,"pack":"team_speak"}"#);
    assert_eq!(quiet.volume, 50);
    assert!((quiet.gain() - 0.1).abs() < 1e-6);
    assert_eq!(
        read(r#"{"volume_percent":100,"pack":"team_speak"}"#).volume,
        100
    );
    // The other packs got louder, so the same loudness is a lower setting.
    for (pack, name) in [(Pack::Flexspeak, "flexspeak"), (Pack::Soft, "soft")] {
        for percent in [100_u8, 40, 10] {
            let old = read(&format!(
                r#"{{"volume_percent":{percent},"pack":"{name}"}}"#
            ));
            let now = old.gain() * pack.gain();
            let then = f32::from(percent) / 100.0;
            assert!(
                (20.0 * (now / then).log10()).abs() < 0.25,
                "{pack:?} at {percent}: {now} for {then}"
            );
        }
    }
    assert_eq!(read(r#"{"volume_percent":0}"#).volume, 0, "off stays off");
    assert_eq!(
        read(r#"{"volume_percent":1}"#).volume,
        1,
        "and quiet stays on"
    );
    // The new setting is read as it is, and a file without one starts in the middle.
    assert_eq!(read(r#"{"volume":30,"volume_percent":90}"#).volume, 30);
    assert_eq!(read(r#"{"pack":"soft"}"#).volume, 50);
    assert_eq!(read(r#"{"volume":250}"#).volume, 100);
}

#[test]
fn every_soft_sound_has_its_own_recipe() {
    for (index, sound) in Sound::ALL.iter().enumerate() {
        for other in &Sound::ALL[index + 1..] {
            assert_ne!(sound.soft(), other.soft(), "{sound:?} and {other:?}");
        }
    }
}

#[test]
fn every_sound_is_in_one_group_and_every_group_has_sounds() {
    let grouped: usize = Group::ALL.iter().map(|group| group.sounds().count()).sum();
    assert_eq!(grouped, Sound::ALL.len());
    for group in Group::ALL {
        assert!(group.sounds().count() >= 2, "{group:?}");
        assert!(group.sounds().all(|sound| sound.group() == group));
    }
}

#[test]
fn a_group_switch_silences_its_sounds_and_keeps_their_own_switches() {
    let mut settings = Settings::default();
    let silent: Vec<_> = (Sound::ALL.into_iter())
        .filter(|sound| !settings.plays(*sound))
        .collect();
    assert_eq!(
        silent,
        [Sound::TalkingWhileMuted],
        "only once it is asked for"
    );

    settings.set_sound(Sound::ViewerLeft, false);
    assert!(!settings.plays(Sound::ViewerLeft));
    assert!(settings.plays(Sound::ViewerJoined));

    settings.set_group(Group::Streams, false);
    assert!(Group::Streams.sounds().all(|sound| !settings.plays(sound)));
    assert!(settings.plays(Sound::Poke), "other groups carry on");
    assert!(
        settings.sound_on(Sound::ViewerJoined),
        "its own switch is as it was"
    );

    settings.set_group(Group::Streams, true);
    assert!(settings.plays(Sound::ViewerJoined));
    assert!(!settings.plays(Sound::ViewerLeft), "still off by itself");
    settings.set_sound(Sound::ViewerLeft, true);
    assert!(settings.is_default());
}

#[test]
fn only_what_was_changed_is_written() {
    let mut settings = Settings::default();
    assert_eq!(
        serde_json::to_string(&settings).unwrap(),
        r#"{"volume":50}"#
    );
    settings.pack = Pack::TeamSpeak;
    settings.set_group(Group::People, false);
    settings.set_sound(Sound::Poke, false);
    let json = serde_json::to_string(&settings).unwrap();
    assert_eq!(
        json,
        r#"{"volume":50,"pack":"team_speak","off_groups":["people"],"off":["poke"]}"#
    );
    let read: Settings = serde_json::from_str(&json).unwrap();
    assert_eq!(read, settings);
    assert!(serde_json::from_str::<Settings>(r#"{"packs":1}"#).is_err());
}

/// Build 182 played it to everybody, and wrote it down only for those who switched it off.
#[test]
fn the_sound_for_talking_while_muted_waits_until_it_is_switched_on() {
    for before in [
        r#"{"volume":50}"#,
        r#"{"volume":50,"off":["talking_while_muted"]}"#,
    ] {
        let mut settings: Settings = serde_json::from_str(before).unwrap();
        assert!(!settings.plays(Sound::TalkingWhileMuted), "{before}");
        assert!(settings.is_default(), "{before}");

        settings.set_sound(Sound::TalkingWhileMuted, true);
        assert!(settings.plays(Sound::TalkingWhileMuted));
        let json = serde_json::to_string(&settings).unwrap();
        assert_eq!(json, r#"{"volume":50,"on":["talking_while_muted"]}"#);
        assert_eq!(serde_json::from_str::<Settings>(&json).unwrap(), settings);
        // Off with its group, it is back with it.
        settings.set_group(Group::Controls, false);
        assert!(!settings.plays(Sound::TalkingWhileMuted));
        settings.set_group(Group::Controls, true);
        assert!(settings.plays(Sound::TalkingWhileMuted));

        settings.set_sound(Sound::TalkingWhileMuted, false);
        assert!(settings.is_default());
    }
    // The list is only for sounds that wait to be asked for.
    let odd: Settings = serde_json::from_str(r#"{"on":["poke","robot_joined"]}"#).unwrap();
    assert!(odd.is_default());
}

/// What the versions read that know TeamSpeak's own pack alone.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Before {
    volume: u8,
    pack: Legacy,
    #[serde(rename = "folder")]
    _folder: Option<String>,
}

#[test]
fn another_pack_of_teamspeaks_is_kept_and_older_versions_play_teamspeaks_own() {
    let settings = Settings {
        pack: Pack::Listed("default_male".into()),
        ..Settings::default()
    };
    let json = serde_json::to_string(&settings).unwrap();
    assert_eq!(serde_json::from_str::<Settings>(&json).unwrap(), settings);
    let before: Before = serde_json::from_str(&json).unwrap();
    assert_eq!((before.volume, before.pack), (50, Legacy::TeamSpeak));

    // From when the folder was typed in, it is a path, and with another pack it says nothing.
    for old in [
        r#"{"pack":"team_speak","folder":"C:/TeamSpeak/sound/default_male"}"#,
        r#"{"pack":"team_speak","folder":"D:\\sound\\default"}"#,
        r#"{"pack":"team_speak","folder":""}"#,
    ] {
        let read: Settings = serde_json::from_str(old).unwrap();
        assert_eq!(read.pack, Pack::TeamSpeak, "{old}");
    }
    let soft: Settings = serde_json::from_str(r#"{"pack":"soft","folder":"x"}"#).unwrap();
    assert_eq!(soft.pack, Pack::Soft);
}

#[test]
fn what_a_later_version_added_costs_nothing_else() {
    let read: Settings = serde_json::from_str(
        r#"{"volume":30,"pack":"orchestra","off_groups":["people","robots"],
                "off":["poke","robot_joined",7]}"#,
    )
    .unwrap();
    assert_eq!((read.volume, &read.pack), (30, &Pack::Flexspeak));
    assert!(!read.group_on(Group::People) && !read.sound_on(Sound::Poke));
    assert!(read.group_on(Group::Messages) && read.sound_on(Sound::MicOff));
}

#[test]
fn per_sound_choices_from_older_files_become_one_pack_and_switches() {
    // The TeamSpeak pack as the old menu saved it: only the sounds others followed.
    let old: Settings = serde_json::from_str(
        r#"{"volume_percent":10,"folder":"/no-longer-installed/sound/default","sources":{
                "mic_off":"team_speak","mic_on":"team_speak","deafened":"team_speak",
                "undeafened":"team_speak","poke":"team_speak","joined_channel":"team_speak",
                "moved_channel":"team_speak","person_joined_channel":"team_speak",
                "person_left_channel":"off","person_banned":"team_speak",
                "viewer_joined":"soft","viewer_left":"off",
                "stream_started":"team_speak","stream_stopped":"team_speak",
                "connected":"off","disconnected":"off","connection_lost":"off",
                "reconnected":"off","kicked":"team_speak","banned":"team_speak"}}"#,
    )
    .unwrap();
    assert_eq!(old.volume, 50, "as loud as a tenth of full scale was");
    assert_eq!(old.pack, Pack::TeamSpeak, "what most sounds used");
    assert!(!old.group_on(Group::Connection), "all of it was off");
    assert!(old.group_on(Group::People) && old.group_on(Group::Streams));
    // Sounds without a choice of their own had followed an older one.
    for sound in [
        Sound::PersonLeftChannel,
        Sound::PersonDisconnected,
        Sound::ViewerLeft,
    ] {
        assert!(!old.plays(sound), "{sound:?}");
    }
    for sound in [
        Sound::PersonBanned,
        Sound::PersonConnected,
        Sound::ViewerJoined,
    ] {
        assert!(old.plays(sound), "{sound:?}");
    }
    let json = serde_json::to_string(&old).unwrap();
    assert!(
        !json.contains("sources") && !json.contains("folder"),
        "{json}"
    );
    assert_eq!(serde_json::from_str::<Settings>(&json).unwrap(), old);

    // A tie goes to Flexspeak's own, and so does a file with everything off.
    let none: Settings = serde_json::from_str(r#"{"sources":{"mic_off":"off"}}"#).unwrap();
    assert_eq!(none.pack, Pack::Flexspeak);
    assert!(!none.plays(Sound::MicOff) && !none.plays(Sound::TalkPowerRevoked));
    assert!(none.plays(Sound::MicOn));
    let defaults: Settings = serde_json::from_str(r#"{"folder":"/missing"}"#).unwrap();
    assert!(defaults.is_default());
}
