//! TeamSpeak 3's other sound packs: the male voice it brings along, and those people download.
//!
//! A pack is a folder in one of TeamSpeak's `sound` folders, with a list (`settings.ini`) of the
//! file each event plays. Anybody can have made one, so nothing it names is read outside those
//! folders.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use super::recordings::{read_start, read_wav};
use super::{Heard, Sound, recorded_as};

/// The folder of the pack TeamSpeak plays unless told otherwise, `Pack::TeamSpeak` here.
const OWN: &str = "default";
/// What stands for `friend`, `blocked_user` or `neutral` in the name of a file.
const WHO: &str = "${clientType}";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ListedPack {
    /// Its folder's name, which tells it from the others.
    pub folder: String,
    /// What it calls itself.
    pub title: String,
    /// The file for each event it has one for, by TeamSpeak's name for the event.
    files: HashMap<String, String>,
    /// The `sound` folders, the one it is in first.
    roots: Vec<PathBuf>,
}

/// Every pack in the `sound` folders with a recording of its own for something that plays here,
/// by name.
pub(super) fn find(roots: &[PathBuf]) -> Vec<ListedPack> {
    let mut packs: Vec<ListedPack> = Vec::new();
    for root in roots {
        let others = roots.iter().filter(|other| *other != root);
        let roots: Vec<PathBuf> = [root].into_iter().chain(others).cloned().collect();
        for entry in std::fs::read_dir(root).into_iter().flatten().flatten() {
            let Ok(folder) = entry.file_name().into_string() else {
                continue;
            };
            if folder != OWN && packs.iter().all(|pack| pack.folder != folder) {
                packs.extend(ListedPack::read(folder, roots.clone()));
            }
        }
    }
    packs.sort_by_cached_key(|pack| pack.title.to_lowercase());
    packs
}

impl ListedPack {
    /// One with a name and nothing to play.
    pub fn named(folder: &str, title: &str) -> Self {
        Self {
            folder: folder.to_owned(),
            title: title.to_owned(),
            files: HashMap::new(),
            roots: Vec::new(),
        }
    }

    fn read(folder: String, roots: Vec<PathBuf>) -> Option<Self> {
        /// Far more than a list with every event takes.
        const MOST: u64 = 1 << 20;
        let own = roots.first()?.join(&folder);
        let list = read_start(&own.join("settings.ini"), MOST)?;
        let (title, files) = read_list(&String::from_utf8_lossy(&list));
        let pack = Self {
            title: title.unwrap_or_else(|| folder.clone()),
            folder,
            files,
            roots,
        };
        // The pack that reads everything out borrows the standard one's sound for a whisper,
        // which is no reason to choose it.
        let plays = |sound: &Sound| {
            let files = pack.recordings((*sound).into());
            let mut own = files.iter().filter(|file| file.starts_with(&own));
            own.any(|file| read_wav(file).is_some())
        };
        Sound::ALL.iter().any(plays).then_some(pack)
    }

    /// The files for something that happened, the best one first. As in TeamSpeak's own pack,
    /// somebody you marked coming or going has a recording that says so, or none.
    pub fn recordings(&self, heard: Heard) -> Vec<PathBuf> {
        let meant = heard.sound.about();
        let marked = heard.by.or(meant);
        let anyone = meant.is_none() && heard.listed() == heard.sound;
        let who = [marked.map(recorded_as), anyone.then_some("neutral")];
        let named = events(heard.sound)
            .iter()
            .filter_map(|event| self.files.get(*event));
        named
            .flat_map(|file| {
                let told_apart = file.contains(WHO);
                who.into_iter()
                    .flatten()
                    .filter(move |who| told_apart || *who == "neutral")
                    .map(move |who| file.replace(WHO, who))
            })
            .filter_map(|file| self.locate(&file))
            .collect()
    }

    /// Where a file the list names is. It may be another pack's (`../default/x.wav`), which a
    /// downloaded one means in the install, where TeamSpeak's own are.
    fn locate(&self, file: &str) -> Option<PathBuf> {
        let mut inside = PathBuf::from(&self.folder);
        for part in file.split(['/', '\\']) {
            match part {
                "" | "." => {}
                ".." if inside.pop() => {}
                // Out of the `sound` folder, or onto another drive.
                ".." => return None,
                part if part.contains(':') => return None,
                part => inside.push(part),
            }
        }
        self.roots.iter().find_map(|root| {
            let file = root.join(&inside);
            // A link in there may lead anywhere.
            let real = |path: &Path| path.canonicalize().ok();
            real(&file)?.starts_with(real(root)?).then_some(file)
        })
    }
}

/// What a pack calls itself, and the file for each event. Events it reads out with the
/// computer's voice (`say`), or has nothing for, are left out.
fn read_list(list: &str) -> (Option<String>, HashMap<String, String>) {
    let (mut title, mut files) = (None, HashMap::new());
    let mut section = "";
    for line in list.trim_start_matches('\u{feff}').lines().map(str::trim) {
        if let Some(name) = line.strip_prefix('[') {
            section = name.trim_end_matches(']').trim();
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let (key, value) = (key.trim(), value.trim());
        if section == "info" && key == "name" {
            let name = value.trim_matches('"').trim();
            title = (!name.is_empty()).then(|| name.to_owned());
        } else if section == "soundfiles"
            && let Some(file) = played(value)
        {
            files.insert(key.to_owned(), file.to_owned());
        }
    }
    (title, files)
}

/// The file in `play("file.wav")`.
fn played(value: &str) -> Option<&str> {
    let named = value.strip_prefix("play")?.trim_start().strip_prefix('(')?;
    let (file, _) = named.trim_start().strip_prefix('"')?.split_once('"')?;
    (!file.is_empty()).then_some(file)
}

/// TeamSpeak 3's names for what this sound is for, the likeliest to have a file first. Older
/// packs know some by another name.
fn events(sound: Sound) -> &'static [&'static str] {
    match sound {
        Sound::MicOff => &["SOUND_CAPTURE_MUTED"],
        Sound::MicOn => &["SOUND_CAPTURE_UNMUTED"],
        Sound::Deafened => &["SOUND_PLAYBACK_MUTED"],
        Sound::Undeafened => &["SOUND_PLAYBACK_UNMUTED"],
        Sound::TalkingWhileMuted => &["SPECIAL_TALKING_WHILE_MUTED", "OTHER_TALK_WHILE_MUTED"],
        Sound::Poke => &["OTHER_RECEIVED_POKE"],
        Sound::JoinedChannel => &["YOU_SWITCHED_CHANNEL"],
        Sound::MovedChannel => &["YOU_WERE_MOVED_TO_DIFFERENT_CHANNEL"],
        Sound::PersonJoinedChannel | Sound::FriendJoinedChannel | Sound::BlockedJoinedChannel => &[
            "CLIENT_SWITCHED_TO_CURRENT_CHANNEL_STAYS",
            "CLIENT_SWITCHED_TO_CURRENT_CHANNEL_APPEARS",
        ],
        Sound::PersonLeftChannel | Sound::FriendLeftChannel | Sound::BlockedLeftChannel => &[
            "CLIENT_SWITCHED_FROM_CURRENT_CHANNEL_STAYS",
            "CLIENT_SWITCHED_FROM_CURRENT_CHANNEL_DISAPPEARS",
        ],
        Sound::PersonConnected => &["CLIENT_CONNECTION_CONNECTED_CURRENT_CHANNEL"],
        Sound::PersonDisconnected => &["CLIENT_CONNECTION_DISCONNECTED_CURRENT_CHANNEL"],
        Sound::PersonLostConnection => &["CLIENT_CONNECTION_LOST_CONNECTION_CURRENT_CHANNEL"],
        Sound::PersonMovedIn => &[
            "CLIENT_MOVED_TO_CURRENT_CHANNEL_STAYS",
            "CLIENT_MOVED_TO_CURRENT_CHANNEL_APPEARS",
        ],
        Sound::PersonMovedOut => &[
            "CLIENT_MOVED_FROM_CURRENT_CHANNEL_STAYS",
            "CLIENT_MOVED_FROM_CURRENT_CHANNEL_DISAPPEARS",
        ],
        Sound::PersonKickedIntoChannel => &[
            "CLIENT_WAS_KICKED_FROM_CHANNEL_TO_CURRENT_CHANNEL_STAYS",
            "CLIENT_WAS_KICKED_FROM_CHANNEL_TO_CURRENT_CHANNEL_APPEARS",
        ],
        Sound::PersonKickedFromChannel => &[
            "CLIENT_WAS_KICKED_FROM_CHANNEL_FROM_CURRENT_CHANNEL_STAYS",
            "CLIENT_WAS_KICKED_FROM_CHANNEL_FROM_CURRENT_CHANNEL_DISAPPEARS",
        ],
        Sound::PersonKickedFromServer => &["CLIENT_WAS_KICKED_FROM_SERVER_CURRENT_CHANNEL"],
        Sound::PersonBanned => &["CLIENT_WAS_BANNED_CURRENT_CHANNEL"],
        Sound::PersonRecordingStarted => &["CLIENT_RECORDING_START"],
        Sound::PersonRecordingStopped => &["CLIENT_RECORDING_STOP"],
        Sound::Connected | Sound::Reconnected => &["CONNECTION_CONNECTED"],
        Sound::Disconnected => &["CONNECTION_DISCONNECTED"],
        Sound::ConnectionLost => &["CONNECTION_LOST_CONNECTION"],
        Sound::Kicked => &["YOU_WERE_KICKED_FROM_SERVER"],
        Sound::KickedFromChannel => &["YOU_WERE_KICKED_FROM_CHANNEL"],
        Sound::Banned => &["YOU_WERE_BANNED"],
        Sound::TalkPowerGranted => &["YOU_WERE_GRANTED_TALK_POWER"],
        Sound::TalkPowerRevoked => &["YOU_WERE_REVOKED_TALK_POWER"],
        Sound::WhisperReceived => &["SPECIAL_WHISPER_NOTIFY"],
        Sound::PrivateMessage => &["CHAT_RECEIVED_MESSAGE_CLIENT", "CHAT_RECEIVED_MESSAGE"],
        Sound::InsufficientPermissions => &["SERVER_INSUFFICIENT_PERMISSIONS"],
        Sound::ServerGroupAssigned => &[
            "YOU_SERVERGROUP_ADDED_BY_USER",
            "YOU_SERVERGROUP_ADDED_BY_SERVER",
        ],
        Sound::ServerGroupRevoked => &[
            "YOU_SERVERGROUP_REMOVED_BY_USER",
            "YOU_SERVERGROUP_REMOVED_BY_SERVER",
        ],
        Sound::ChannelGroupChanged => &[
            "YOU_CHANNELGROUP_CHANGED_BY_USER",
            "YOU_CHANNELGROUP_CHANGED_BY_SERVER",
        ],
        // TeamSpeak 3 had no streams.
        Sound::StreamStarted
        | Sound::StreamStopped
        | Sound::PersonStreamStarted
        | Sound::PersonStreamStopped
        | Sound::ViewerJoined
        | Sound::ViewerLeft
        | Sound::WatchRequested => &[],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::RATE;
    use crate::contacts::Standing::{Blocked, Friend};
    use crate::sounds::{Bank, Pack, samples, tests::wav};

    /// An install and a profile, in a folder of their own that goes with them.
    struct TeamSpeak(PathBuf);

    impl TeamSpeak {
        fn new(name: &str) -> Self {
            let root =
                std::env::temp_dir().join(format!("flexspeak-packs-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            for folder in ["install/sound", "profile/sound"] {
                std::fs::create_dir_all(root.join(folder)).unwrap();
            }
            Self(root)
        }

        fn roots(&self) -> Vec<PathBuf> {
            ["install/sound", "profile/sound"]
                .map(|folder| self.0.join(folder))
                .into()
        }

        /// A file with one sample of this size, so that a sound says which file it is from.
        fn file(&self, path: &str, sample: i16) -> &Self {
            let path = self.0.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, wav(1, RATE as u32, &[sample])).unwrap();
            self
        }

        fn list(&self, folder: &str, list: &str) -> &Self {
            let folder = self.0.join(folder);
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(folder.join("settings.ini"), list).unwrap();
            self
        }

        fn bank(&self) -> Bank {
            Bank {
                listed: find(&self.roots()),
                ..Bank::from_folders(vec![self.0.join("install/sound/default")])
            }
        }
    }

    impl Drop for TeamSpeak {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn listed(folder: &str) -> Pack {
        Pack::Listed(folder.into())
    }

    /// The names of the files a pack has for something, without their folders.
    fn names(pack: &ListedPack, heard: impl Into<Heard>) -> Vec<String> {
        let files = pack.recordings(heard.into());
        let name = |file: PathBuf| file.file_name().unwrap().to_string_lossy().into_owned();
        files.into_iter().map(name).collect()
    }

    #[test]
    fn a_list_names_the_pack_and_the_file_of_each_event() {
        let (title, files) = read_list(
            "\u{feff}[info]\r\nname     = Clean sounds & Short TTS\r\nauthor = name\r\n\r\n\
             [soundfiles]\r\n# SOUND_CAPTURE_MUTED = play(\"old.wav\")\r\n\
             SOUND_CAPTURE_MUTED       = play(\"mic_muted.wav\")\r\n\
             SOUND_CAPTURE_UNMUTED=play( \"../default/on.wav\" ) # louder\r\n\
             YOU_WERE_BANNED = say(\"You were banned\")\r\nname = play(\"no.wav\")\r\n\
             OTHER_RECEIVED_POKE = \r\nCONNECTION_CONNECTED = play(\"\")\r\nnonsense",
        );
        assert_eq!(title.as_deref(), Some("Clean sounds & Short TTS"));
        let file = |event: &str| files.get(event).map(String::as_str);
        assert_eq!(file("SOUND_CAPTURE_MUTED"), Some("mic_muted.wav"));
        assert_eq!(file("SOUND_CAPTURE_UNMUTED"), Some("../default/on.wav"));
        for silent in [
            "YOU_WERE_BANNED",
            "OTHER_RECEIVED_POKE",
            "CONNECTION_CONNECTED",
        ] {
            assert_eq!(file(silent), None, "{silent}");
        }
        assert_eq!(read_list("[info]\nname =\n"), (None, HashMap::new()));
        assert_eq!(read_list("\u{fffd}\0 not a list ="), (None, HashMap::new()));
    }

    #[test]
    fn every_pack_with_something_to_play_is_offered_by_its_own_name() {
        let teamspeak = TeamSpeak::new("offered");
        teamspeak
            .file("install/sound/default/mic_muted.wav", 1000)
            .list(
                "install/sound/default",
                "[info]\nname = Default Sound Pack (Female)\n[soundfiles]\n\
                 SOUND_CAPTURE_MUTED = play(\"mic_muted.wav\")",
            )
            .file("install/sound/default_male/mic_muted.wav", 2000)
            .list(
                "install/sound/default_male",
                "[info]\nname = Default Sound Pack (Male)\n[soundfiles]\n\
                 SOUND_CAPTURE_MUTED = play(\"mic_muted.wav\")",
            )
            .file("profile/sound/Miku\u{2dc}/poke.wav", 3000)
            .list(
                "profile/sound/Miku\u{2dc}",
                "[soundfiles]\nOTHER_RECEIVED_POKE = play(\"poke.wav\")",
            )
            // The same folder in both is the install's.
            .file("profile/sound/default_male/mic_muted.wav", 4000)
            .list(
                "profile/sound/default_male",
                "[info]\nname = Another\n[soundfiles]\nSOUND_CAPTURE_MUTED = play(\"mic_muted.wav\")",
            )
            // Nothing in these would ever play here.
            .list("install/sound/nosounds", "[info]\nname = Sounds deactivated")
            .list(
                "install/sound/default_speech",
                "[info]\nname = Text to Speech\n[soundfiles]\nSOUND_CAPTURE_MUTED = say(\"Muted\")\n\
                 SPECIAL_WHISPER_NOTIFY = play(\"../default/mic_muted.wav\")",
            )
            .list(
                "profile/sound/empty",
                "[info]\nname = Files gone\n[soundfiles]\nSOUND_CAPTURE_MUTED = play(\"gone.wav\")",
            )
            .list(
                "profile/sound/other",
                "[soundfiles]\nOTHER_FILETRANSFER_COMPLETE = play(\"../default/mic_muted.wav\")",
            );
        std::fs::write(teamspeak.0.join("profile/sound/readme.txt"), "a file").unwrap();
        let bank = teamspeak.bank();
        let names: Vec<_> = bank.packs().into_iter().map(|(_, name)| name).collect();
        assert_eq!(
            names,
            [
                "Flexspeak",
                "Soft",
                "TeamSpeak",
                "Default Sound Pack (Male)",
                "Miku\u{2dc}"
            ]
        );
        assert_eq!(bank.packs()[4].0, listed("Miku\u{2dc}"));
        let male = samples(&listed("default_male"), Sound::MicOff, &bank);
        assert_eq!(
            male,
            crate::sounds::recordings::leveled(vec![2000.0 / 32768.0]),
            "its own file, not the profile's"
        );
    }

    #[test]
    fn an_event_without_a_file_plays_flexspeaks_sound() {
        let teamspeak = TeamSpeak::new("missing");
        teamspeak
            .file("install/sound/default/you_were_poked.wav", 1000)
            .file("profile/sound/clean/mic_muted.wav", 2000)
            .list(
                "profile/sound/clean",
                "[soundfiles]\nSOUND_CAPTURE_MUTED = play(\"mic_muted.wav\")\n\
                 OTHER_RECEIVED_POKE = play(\"gone.wav\")",
            );
        let bank = teamspeak.bank();
        let clean = listed("clean");
        for sound in [
            Sound::Poke,
            Sound::Connected,
            Sound::StreamStarted,
            Sound::ViewerJoined,
        ] {
            assert_eq!(
                samples(&clean, sound, &bank),
                samples(&Pack::Flexspeak, sound, &bank),
                "{sound:?}"
            );
        }
        assert_ne!(
            samples(&clean, Sound::MicOff, &bank),
            samples(&Pack::Flexspeak, Sound::MicOff, &bank)
        );
    }

    #[test]
    fn a_pack_that_is_gone_plays_as_teamspeaks_own_until_it_is_back() {
        let teamspeak = TeamSpeak::new("gone");
        teamspeak
            .file("profile/sound/clean/mic_muted.wav", 2000)
            .list(
                "profile/sound/clean",
                "[soundfiles]\nSOUND_CAPTURE_MUTED = play(\"mic_muted.wav\")",
            );
        let chosen = listed("clean");
        assert_eq!(teamspeak.bank().shown(&chosen), chosen);
        let (here, away) = (
            teamspeak.0.join("profile/sound/clean"),
            teamspeak.0.join("elsewhere"),
        );
        std::fs::rename(&here, &away).unwrap();
        assert_eq!(teamspeak.bank().shown(&chosen), Pack::Flexspeak);
        teamspeak.file("install/sound/default/mic_muted.wav", 1000);
        let bank = teamspeak.bank();
        assert_eq!(bank.shown(&chosen), Pack::TeamSpeak);
        assert_eq!(
            samples(&chosen, Sound::MicOff, &bank),
            samples(&Pack::TeamSpeak, Sound::MicOff, &bank)
        );
        std::fs::rename(&away, &here).unwrap();
        assert_eq!(teamspeak.bank().shown(&chosen), chosen);
    }

    #[test]
    fn nothing_outside_teamspeaks_sound_folders_is_read() {
        let teamspeak = TeamSpeak::new("inside");
        teamspeak
            .file("install/sound/default/stop_talking.wav", 1000)
            .file("install/secret.wav", 2000)
            .file("profile/secret.wav", 2000)
            .file("profile/sound/pack/sub/mic_muted.wav", 3000)
            .list(
                "profile/sound/pack",
                "[soundfiles]\nSPECIAL_TALKING_WHILE_MUTED = play(\"../default/stop_talking.wav\")\n\
                 SOUND_CAPTURE_MUTED = play(\"sub\\mic_muted.wav\")",
            );
        let packs = find(&teamspeak.roots());
        let [pack] = &packs[..] else {
            panic!("{packs:?}");
        };
        // A neighbour is meant wherever TeamSpeak has it, the install's as well.
        assert_eq!(names(pack, Sound::TalkingWhileMuted), ["stop_talking.wav"]);
        assert_eq!(names(pack, Sound::MicOff), ["mic_muted.wav"]);
        let absolute = teamspeak.0.join("install/secret.wav");
        for outside in [
            "../../secret.wav",
            "../../../install/secret.wav",
            "sub/../../../secret.wav",
            "..\\..\\secret.wav",
            absolute.to_str().unwrap(),
            "C:secret.wav",
            "sub/mic_muted.wav:stream",
            "../..",
            "..",
            "",
            "NUL",
        ] {
            let found = pack.locate(outside);
            let read = found.as_deref().and_then(read_wav);
            assert_eq!(read, None, "{outside}: {found:?}");
        }
    }

    #[test]
    fn somebody_you_marked_has_a_recording_of_their_own_or_none() {
        let teamspeak = TeamSpeak::new("marked");
        for who in ["neutral", "friend", "blocked_user"] {
            teamspeak
                .file(&format!("profile/sound/pack/{who}_switched.wav"), 1000)
                .file(&format!("profile/sound/pack/{who}_banned.wav"), 1000);
        }
        teamspeak.file("profile/sound/pack/moved.wav", 1000).list(
            "profile/sound/pack",
            "[soundfiles]\n\
             CLIENT_SWITCHED_TO_CURRENT_CHANNEL_APPEARS = play(\"${clientType}_switched.wav\")\n\
             CLIENT_WAS_BANNED_CURRENT_CHANNEL = play(\"${clientType}_banned.wav\")\n\
             CLIENT_MOVED_TO_CURRENT_CHANNEL_STAYS = play(\"moved.wav\")",
        );
        let packs = find(&teamspeak.roots());
        let joined = Sound::PersonJoinedChannel;
        assert_eq!(names(&packs[0], joined), ["neutral_switched.wav"]);
        for (by, listed, file) in [
            (Friend, Sound::FriendJoinedChannel, "friend_switched.wav"),
            (
                Blocked,
                Sound::BlockedJoinedChannel,
                "blocked_user_switched.wav",
            ),
        ] {
            assert_eq!(names(&packs[0], joined.by(Some(by))), [file]);
            assert_eq!(names(&packs[0], listed), [file], "heard in Settings");
        }
        // A ban says enough by itself, so anyone's will do.
        assert_eq!(
            names(&packs[0], Sound::PersonBanned.by(Some(Friend))),
            ["friend_banned.wav", "neutral_banned.wav"]
        );
        // This one can't tell a friend from anybody, which Flexspeak's own sound does.
        assert_eq!(names(&packs[0], Sound::PersonMovedIn), ["moved.wav"]);
        assert!(names(&packs[0], Sound::PersonMovedIn.by(Some(Friend))).is_empty());
    }

    /// The packs of this computer's TeamSpeak 3, and what each has. Reads files alone.
    #[test]
    #[ignore = "needs TeamSpeak 3 installed"]
    fn the_male_voice_has_every_sound_teamspeak_3_knows() {
        let bank = Bank::installed();
        for pack in &bank.listed {
            let missing: Vec<_> = Sound::ALL
                .into_iter()
                .filter(|sound| {
                    let files = pack.recordings((*sound).into());
                    files.iter().all(|file| read_wav(file).is_none())
                })
                .collect();
            println!("{:?} ({}): without {missing:?}", pack.title, pack.folder);
            if pack.folder == "default_male" {
                assert!(
                    missing.iter().all(|sound| events(*sound).is_empty()),
                    "{missing:?}"
                );
            }
        }
        assert!(bank.packs().len() > 3);
        let speech = |pack: &ListedPack| pack.folder == "default_speech";
        assert!(!bank.listed.iter().any(speech), "it reads everything out");
    }
}
