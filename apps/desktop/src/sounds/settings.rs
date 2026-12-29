//! Which sounds play, from which pack and how loud, and what older versions saved of that.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::{Group, Pack, Sound, VOLUME_RANGE_DB};

/// Which sounds play: one pack for all of them, and a switch for each group and each sound.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "Saved", into = "Saved")]
pub struct Settings {
    /// 0 to 100 in even steps of loudness, with 0 silent and 100 the sounds as they are.
    pub volume: u8,
    pub pack: Pack,
    /// Whole groups switched off. The switches inside one are kept for when it comes back, and
    /// a sound added to it later is off with the rest.
    pub(super) off_groups: BTreeSet<Group>,
    /// Single sounds switched off.
    pub(super) off: BTreeSet<Sound>,
    /// Sounds switched on of those that only play then ([`Sound::on_request`]).
    pub(super) on: BTreeSet<Sound>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            // Full volume is far louder than a sound over a call should be.
            volume: 50,
            pack: Pack::default(),
            off_groups: BTreeSet::new(),
            off: BTreeSet::new(),
            on: BTreeSet::new(),
        }
    }
}

impl Settings {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// What the volume multiplies every sound by.
    pub fn gain(&self) -> f32 {
        if self.volume == 0 {
            return 0.0;
        }
        let below_full = 1.0 - f32::from(self.volume.min(100)) / 100.0;
        10_f32.powf(-VOLUME_RANGE_DB * below_full / 20.0)
    }

    /// The volume that sounds the same as an old one, from when the slider was a plain
    /// percentage and the packs weren't yet equally loud.
    fn volume_from(percent: u8, pack: &Pack) -> u8 {
        if percent == 0 {
            return 0;
        }
        let gain = f32::from(percent.min(100)) / 100.0 / pack.gain();
        let volume = 100.0 * (1.0 + 20.0 * gain.log10() / VOLUME_RANGE_DB);
        volume.round().clamp(1.0, 100.0) as u8
    }

    /// Whether this event makes a sound: its group is on, and so is it.
    pub fn plays(&self, sound: Sound) -> bool {
        self.group_on(sound.group()) && self.sound_on(sound)
    }

    pub fn group_on(&self, group: Group) -> bool {
        !self.off_groups.contains(&group)
    }

    /// The sound's own switch, which only counts while its group is on.
    pub fn sound_on(&self, sound: Sound) -> bool {
        if sound.on_request() {
            self.on.contains(&sound)
        } else {
            !self.off.contains(&sound)
        }
    }

    pub fn set_group(&mut self, group: Group, on: bool) {
        if on {
            self.off_groups.remove(&group);
        } else {
            self.off_groups.insert(group);
        }
    }

    pub fn set_sound(&mut self, sound: Sound, on: bool) {
        // Each list has only what isn't as at first.
        let (changed, list) = if sound.on_request() {
            (on, &mut self.on)
        } else {
            (!on, &mut self.off)
        };
        if changed {
            list.insert(sound);
        } else {
            list.remove(&sound);
        }
    }
}

impl From<Saved> for Settings {
    /// Per-sound packs become the one pack most sounds used, and the sounds that were off stay
    /// off: a group that was off entirely as the group, the rest one by one. An old volume
    /// becomes the one that sounds the same with that pack.
    fn from(saved: Saved) -> Self {
        let mut settings = Self::packed(&saved);
        settings.volume = match (saved.volume, saved.volume_percent) {
            (Some(volume), _) => volume.min(100),
            (None, Some(percent)) => Self::volume_from(percent, &settings.pack),
            (None, None) => Self::default().volume,
        };
        settings
    }
}

impl Settings {
    /// The pack and switches of a saved file, with the volume still to come.
    fn packed(saved: &Saved) -> Self {
        fn was(sources: &BTreeMap<Sound, Legacy>, sound: Sound) -> Legacy {
            sources.get(&sound).copied().unwrap_or_else(|| {
                sound
                    .follows()
                    .map_or(Legacy::Flexspeak, |older| was(sources, older))
            })
        }
        let folder = saved.folder.as_deref();
        let mut settings = Self {
            volume: Self::default().volume,
            pack: match saved.pack {
                SavedPack::Flexspeak | SavedPack::Unknown => Pack::Flexspeak,
                SavedPack::Soft => Pack::Soft,
                SavedPack::TeamSpeak => folder
                    .filter(|folder| !folder.is_empty() && !folder.contains(['/', '\\']))
                    .map_or(Pack::TeamSpeak, |folder| Pack::Listed(folder.to_owned())),
            },
            off_groups: saved.off_groups.clone(),
            off: saved.off.clone(),
            on: saved.on.clone(),
        };
        settings.off.retain(|sound| !sound.on_request());
        settings.on.retain(|sound| sound.on_request());
        if saved.sources.is_empty() {
            return settings;
        }
        let was = Sound::ALL.map(|sound| (sound, was(&saved.sources, sound)));
        // The last of equals wins, so a tie goes to the first pack there was.
        settings.pack = [
            (Legacy::TeamSpeak, Pack::TeamSpeak),
            (Legacy::Soft, Pack::Soft),
            (Legacy::Flexspeak, Pack::Flexspeak),
        ]
        .into_iter()
        .max_by_key(|(legacy, _)| was.iter().filter(|(_, choice)| choice == legacy).count())
        .map_or_else(Pack::default, |(_, pack)| pack);
        settings.off.extend(
            was.iter()
                .filter(|(sound, choice)| *choice == Legacy::Off && !sound.on_request())
                .map(|(sound, _)| *sound),
        );
        for group in Group::ALL {
            if group.sounds().all(|sound| !settings.sound_on(sound)) {
                settings.off_groups.insert(group);
                settings.off.retain(|sound| sound.group() != group);
            }
        }
        settings
    }
}

/// What a sound was set to when each one chose its own pack.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Legacy {
    Flexspeak,
    Soft,
    TeamSpeak,
    Off,
}

/// A pack as the file names it: one of TeamSpeak 3's others is TeamSpeak's with a folder.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum SavedPack {
    #[default]
    Flexspeak,
    Soft,
    TeamSpeak,
    /// One from a later version, which plays as Flexspeak's own.
    #[serde(other, skip_serializing)]
    Unknown,
}

impl SavedPack {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// The settings as written to the file, by this version or an older one.
#[derive(Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Saved {
    #[serde(skip_serializing_if = "Option::is_none")]
    volume: Option<u8>,
    /// From when the volume was a plain percentage of full scale.
    #[serde(skip_serializing)]
    volume_percent: Option<u8>,
    #[serde(skip_serializing_if = "SavedPack::is_default")]
    pack: SavedPack,
    /// The folder of the pack chosen from TeamSpeak 3's others. It was the path of TeamSpeak's
    /// sounds once, and versions since then have passed over it: they play TeamSpeak's own.
    #[serde(skip_serializing_if = "Option::is_none")]
    folder: Option<String>,
    #[serde(deserialize_with = "known", skip_serializing_if = "BTreeSet::is_empty")]
    off_groups: BTreeSet<Group>,
    #[serde(deserialize_with = "known", skip_serializing_if = "BTreeSet::is_empty")]
    off: BTreeSet<Sound>,
    /// Those that stay silent until they are asked for. Build 182 played them unless they were in
    /// `off`, so what it wrote says nothing about whether anybody wants them.
    #[serde(deserialize_with = "known", skip_serializing_if = "BTreeSet::is_empty")]
    on: BTreeSet<Sound>,
    /// From when each sound chose its own pack, or none.
    #[serde(skip_serializing)]
    sources: BTreeMap<Sound, Legacy>,
}

impl From<Settings> for Saved {
    fn from(settings: Settings) -> Self {
        let (pack, folder) = match settings.pack {
            Pack::Flexspeak => (SavedPack::Flexspeak, None),
            Pack::Soft => (SavedPack::Soft, None),
            Pack::TeamSpeak => (SavedPack::TeamSpeak, None),
            Pack::Listed(folder) => (SavedPack::TeamSpeak, Some(folder)),
        };
        Self {
            volume: Some(settings.volume),
            pack,
            folder,
            off_groups: settings.off_groups,
            off: settings.off,
            on: settings.on,
            ..Self::default()
        }
    }
}

/// The values in a list that this version knows. One that a later version added must not cost
/// you all the other settings.
fn known<'de, D, T>(deserializer: D) -> Result<BTreeSet<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::de::DeserializeOwned + Ord,
{
    let values = Vec::<serde_json::Value>::deserialize(deserializer)?;
    let known = |value| serde_json::from_value(value).ok();
    Ok(values.into_iter().filter_map(known).collect())
}
