//! TeamSpeak's own recordings: found in its folders, read, and made as loud as each other.

use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use super::packs::{self, ListedPack};
use super::{Heard, LEVEL_DB, MAX_SECONDS, Pack, Sound};
use crate::audio::RATE;

/// Where TeamSpeak keeps its sounds: TeamSpeak 6 first, then TeamSpeak 3. The macOS and Windows
/// locations of TeamSpeak 6 have been confirmed, and TeamSpeak 3's in Program Files.
fn install_folders() -> Vec<PathBuf> {
    const SOUNDS: &str = "html/client_ui/sound/default";
    let mut folders = Vec::new();
    if cfg!(target_os = "macos") {
        const APP: &str = "TeamSpeak.app/Contents/Resources";
        folders.push(Path::new("/Applications").join(APP).join(SOUNDS));
        folders.extend(env("HOME").map(|home| home.join("Applications").join(APP).join(SOUNDS)));
    } else if cfg!(windows) {
        folders.extend(env("LOCALAPPDATA").map(|dir| dir.join("Programs/TeamSpeak").join(SOUNDS)));
        folders.extend(env("ProgramFiles").map(|dir| dir.join("TeamSpeak").join(SOUNDS)));
    } else {
        folders.push(Path::new("/opt/teamspeak").join(SOUNDS));
        folders.extend(env("HOME").map(|home| home.join(".local/share/TeamSpeak").join(SOUNDS)));
    }
    folders.extend(installs_of_3().map(|install| install.join("sound/default")));
    folders
}

/// Where TeamSpeak 3 may be installed.
fn installs_of_3() -> impl Iterator<Item = PathBuf> {
    let installs = if cfg!(target_os = "macos") {
        vec!["/Applications/TeamSpeak 3 Client.app/Contents/SharedSupport".into()]
    } else if cfg!(windows) {
        ["ProgramFiles", "LOCALAPPDATA"]
            .into_iter()
            .filter_map(env)
            .map(|dir| dir.join("TeamSpeak 3 Client"))
            .collect()
    } else {
        vec!["/opt/teamspeak3".into()]
    };
    installs.into_iter()
}

/// Where TeamSpeak 3 keeps its sound packs, each in a folder: the installs' own, then the
/// profile's, where the ones people download go.
fn pack_folders() -> Vec<PathBuf> {
    let profile = if cfg!(target_os = "macos") {
        env("HOME").map(|home| home.join("Library/Application Support/TeamSpeak 3"))
    } else if cfg!(windows) {
        env("APPDATA").map(|dir| dir.join("TS3Client"))
    } else {
        env("HOME").map(|home| home.join(".ts3client"))
    };
    installs_of_3()
        .chain(profile)
        .map(|folder| folder.join("sound"))
        .collect()
}

fn env(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).map(PathBuf::from)
}

/// The sounds TeamSpeak has on this computer, decoded at the app's sample rate.
#[derive(Debug, Default)]
pub struct Bank {
    /// Where the installs keep TeamSpeak's own, the one to look in first leading. Empty when
    /// TeamSpeak isn't installed.
    pub(super) folders: Vec<PathBuf>,
    /// TeamSpeak 3's other packs.
    pub(super) listed: Vec<ListedPack>,
    /// The sounds played so far. Each is read when it first plays: all of them take 10 MB, and
    /// the other packs use none.
    pub(super) read: Mutex<HashMap<Source, Arc<[f32]>>>,
}

/// A file, and whether it is raised for viewers. Some events share one, which is kept once.
pub(super) type Source = (String, bool);

impl Bank {
    /// Looks through the folders for them, which is for a thread that may wait. Empty when
    /// TeamSpeak isn't installed.
    pub fn installed() -> Self {
        Self {
            listed: packs::find(&pack_folders()),
            ..Self::from_folders(install_folders())
        }
    }

    /// The sounds in those of `folders` that have one that can be read.
    pub(super) fn from_folders(mut folders: Vec<PathBuf>) -> Self {
        folders.retain(|folder| {
            Sound::ALL
                .iter()
                .filter_map(|sound| sound.file_name())
                .any(|name| read_wav(&folder.join(name)).is_some())
        });
        Self {
            folders,
            ..Self::default()
        }
    }

    /// One that offers TeamSpeak's own pack and these, by folder and name, with nothing in them:
    /// for a picture of what can be chosen.
    pub fn offering(packs: &[(&str, &str)]) -> Self {
        Self {
            folders: vec![PathBuf::new()],
            listed: packs
                .iter()
                .map(|(folder, title)| ListedPack::named(folder, title))
                .collect(),
            ..Self::default()
        }
    }

    #[cfg(test)]
    pub(super) fn from_folder(folder: PathBuf) -> Self {
        Self::from_folders(vec![folder])
    }

    /// What a pack of files plays for something that happened. `None` for Flexspeak's own packs,
    /// and where the file is missing or can't be read, which only loses that sound.
    pub(super) fn recording(&self, pack: &Pack, heard: Heard) -> Option<Arc<[f32]>> {
        match self.shown(pack) {
            Pack::Flexspeak | Pack::Soft => None,
            Pack::TeamSpeak => self.get(heard),
            Pack::Listed(folder) => {
                let pack = self.listed.iter().find(|pack| pack.folder == folder)?;
                pack.recordings(heard).into_iter().find_map(|file| {
                    let source = (file.to_string_lossy().into_owned(), false);
                    self.kept(source, || read_wav(&file).map(leveled))
                })
            }
        }
    }

    /// TeamSpeak's own sound, if its file can be read. Every sound comes out equally loud, and
    /// the viewer sounds are made from the stream sounds.
    pub fn get(&self, heard: impl Into<Heard>) -> Option<Arc<[f32]>> {
        let heard = heard.into();
        (heard.sources().into_iter()).find_map(|source| self.read(heard.sound, source))
    }

    pub(super) fn read(&self, sound: Sound, source: Source) -> Option<Arc<[f32]>> {
        self.kept(source.clone(), || {
            let mut files = self.folders.iter().map(|folder| folder.join(&source.0));
            let raw = files.find_map(|file| read_wav(&file))?;
            Some(match sound.stream_source() {
                Some((_, higher)) => settled(leveled(resampled(&raw, higher))),
                None => leveled(raw),
            })
        })
    }

    /// A sound that has played before, or what `read` finds.
    fn kept(&self, source: Source, read: impl FnOnce() -> Option<Vec<f32>>) -> Option<Arc<[f32]>> {
        let mut kept = self.read.lock().unwrap();
        if let Some(samples) = kept.get(&source) {
            return Some(samples.clone());
        }
        let samples: Arc<[f32]> = read()?.into();
        kept.insert(source, samples.clone());
        Some(samples)
    }

    /// The packs there are to choose from, by name.
    pub fn packs(&self) -> Vec<(Pack, &str)> {
        let mut packs = vec![(Pack::Flexspeak, "Flexspeak"), (Pack::Soft, "Soft")];
        if !self.folders.is_empty() {
            packs.push((Pack::TeamSpeak, "TeamSpeak"));
        }
        let listed = self.listed.iter();
        packs.extend(listed.map(|pack| (Pack::Listed(pack.folder.clone()), pack.title.as_str())));
        packs
    }

    /// The pack that plays for a choice. One whose folder is gone stays chosen for when it is
    /// back, and TeamSpeak's own plays until then; without TeamSpeak, that is Flexspeak's.
    pub fn shown(&self, pack: &Pack) -> Pack {
        match pack {
            Pack::Listed(folder) if self.listed.iter().any(|pack| pack.folder == *folder) => {
                pack.clone()
            }
            Pack::TeamSpeak | Pack::Listed(_) if self.folders.is_empty() => Pack::Flexspeak,
            Pack::TeamSpeak | Pack::Listed(_) => Pack::TeamSpeak,
            Pack::Flexspeak | Pack::Soft => pack.clone(),
        }
    }

    /// No sounds of TeamSpeak's are on this computer.
    pub fn is_empty(&self) -> bool {
        self.folders.is_empty() && self.listed.is_empty()
    }

    #[cfg(test)]
    pub fn with(sound: Sound, samples: Vec<f32>) -> Self {
        let source = Heard::from(sound).sources().remove(0);
        Self {
            folders: vec![PathBuf::new()],
            read: Mutex::new(HashMap::from([(source, samples.into())])),
            ..Self::default()
        }
    }
}

pub(super) fn read_wav(file: &Path) -> Option<Vec<f32>> {
    /// More than [`MAX_SECONDS`] of any recording.
    const MOST: u64 = 4 << 20;
    decode(&read_start(file, MOST)?)
}

/// A file, or its first `most` bytes: the packs people download may hold anything.
pub(super) fn read_start(file: &Path, most: u64) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    let file = std::fs::File::open(file).ok()?;
    file.take(most).read_to_end(&mut bytes).ok()?;
    Some(bytes)
}

/// How loud a sound is to the ear, in dB: the level of its loudest fifth of a second, weighted
/// the way hearing is (the filter of ITU-R BS.1770, whose numbers are for 48 kHz).
pub(super) fn loudness(samples: &[f32]) -> Option<f32> {
    const _: () = assert!(RATE == 48_000);
    let mut filter = flexspeak_leveler::K_WEIGHTING;
    let power: Vec<f64> = samples
        .iter()
        .map(|&sample| {
            let weighted = flexspeak_leveler::k_weighted(&mut filter, sample);
            weighted * weighted
        })
        .collect();
    let window = power.len().min(RATE / 5);
    let mut sum: f64 = power[..window].iter().sum();
    let mut loudest = sum;
    for at in window..power.len() {
        sum += power[at] - power[at - window];
        loudest = loudest.max(sum);
    }
    (loudest > 0.0).then(|| (10.0 * (loudest / window as f64).log10()) as f32)
}

/// A sound without the silence around it, at the loudness every sound is played at.
///
/// TeamSpeak's files differ by about 8 dB: the newer ones (streams, whispers) are much quieter
/// than the rest, and one volume slider can't suit both. The level is where most of its files
/// already are, so they stay as they were and the quiet ones come up to them.
pub(super) fn leveled(mut samples: Vec<f32>) -> Vec<f32> {
    /// A file that is nearly silent stays quiet rather than becoming noise.
    const MOST_DB: f32 = 9.0;
    const PEAK: f32 = 0.9;
    /// What is kept before the sound and after it, faded so the cut isn't heard.
    const LEAD: usize = RATE / 200;
    const TAIL: usize = RATE * 3 / 100;
    let peak = samples.iter().fold(0.0_f32, |peak, s| peak.max(s.abs()));
    // The files end in a faint hiss rather than nothing, so silence is 40 dB under the peak.
    let audible = |sample: &f32| sample.abs() > peak * 0.01;
    let Some(first) = samples.iter().position(audible) else {
        return samples;
    };
    let last = samples.iter().rposition(audible).unwrap_or(first);
    samples.truncate((last + 1 + TAIL).min(samples.len()));
    for (index, sample) in samples[last + 1..].iter_mut().enumerate() {
        *sample *= 1.0 - (index + 1) as f32 / TAIL as f32;
    }
    let lead = first.min(LEAD);
    samples.drain(..first - lead);
    for (index, sample) in samples[..lead].iter_mut().enumerate() {
        *sample *= index as f32 / lead as f32;
    }
    let Some(loudness) = loudness(&samples) else {
        return samples;
    };
    let gain = 10_f32
        .powf((LEVEL_DB - loudness).min(MOST_DB) / 20.0)
        .min(PEAK / peak);
    samples.iter_mut().for_each(|sample| *sample *= gain);
    samples
}

/// The sound played `ratio` times as fast: higher by that much and shorter by the same, as a
/// recording sped up. A windowed-sinc filter takes out what would otherwise fold back down as
/// distortion.
pub(super) fn resampled(samples: &[f32], ratio: f32) -> Vec<f32> {
    const WIDTH: isize = 24;
    let cutoff = 0.5 / ratio.max(1.0);
    // Both waves turn by the same angle from each sample to the next, so they are worked out
    // once per sound sample and turned from there: a tenth of the time.
    let turned = |(sin, cos): (f32, f32), (by_sin, by_cos): (f32, f32)| {
        (sin * by_cos - cos * by_sin, cos * by_cos + sin * by_sin)
    };
    let sinc_step = (std::f32::consts::TAU * cutoff).sin_cos();
    let window_step = (std::f32::consts::PI / WIDTH as f32).sin_cos();
    let length = (samples.len().saturating_sub(1) as f32 / ratio).ceil() as usize;
    (0..length)
        .map(|index| {
            let position = index as f32 * ratio;
            let centre = position as isize;
            let (mut sum, mut weights) = (0.0_f32, 0.0_f32);
            let first = centre - WIDTH + 1;
            let farthest = position - first as f32;
            let mut sinc_wave = (std::f32::consts::TAU * cutoff * farthest).sin_cos();
            let mut window_wave = (std::f32::consts::PI * farthest / WIDTH as f32).sin_cos();
            for at in first..=(centre + WIDTH) {
                let distance = position - at as f32;
                let x = std::f32::consts::TAU * cutoff * distance;
                let sinc = if x.abs() < 1e-3 { 1.0 } else { sinc_wave.0 / x };
                let window = 0.5 + 0.5 * window_wave.1;
                sinc_wave = turned(sinc_wave, sinc_step);
                window_wave = turned(window_wave, window_step);
                let Some(&sample) = usize::try_from(at).ok().and_then(|at| samples.get(at)) else {
                    continue;
                };
                sum += sample * sinc * window;
                weights += sinc * window;
            }
            if weights == 0.0 { 0.0 } else { sum / weights }
        })
        .collect()
}

/// A sound whose notes are left whole and whose room is cut short after them: once it has
/// fallen 20 dB from its loudest it dies away 50 dB a second faster, and it ends where that is
/// too quiet to hear, so it doesn't hold up the sound after it.
pub(super) fn settled(samples: Vec<f32>) -> Vec<f32> {
    const WINDOW: usize = RATE / 100;
    const AFTER_DB: f32 = -20.0;
    const RATE_DB: f32 = 50.0;
    const FLOOR_DB: f32 = -45.0;
    let levels: Vec<f32> = samples
        .as_chunks::<WINDOW>()
        .0
        .iter()
        .map(|chunk| (chunk.iter().map(|s| s * s).sum::<f32>() / WINDOW as f32).sqrt())
        .collect();
    let Some(top) = levels.iter().copied().reduce(f32::max) else {
        return samples;
    };
    let loudest = levels.iter().position(|level| *level == top).unwrap_or(0);
    let threshold = top * 10_f32.powf(AFTER_DB / 20.0);
    let fallen = levels[loudest..]
        .iter()
        .position(|level| *level <= threshold)
        .map_or(levels.len(), |after| loudest + after);
    let start = (fallen * WINDOW).min(samples.len());
    let peak = samples.iter().fold(0.0_f32, |peak, s| peak.max(s.abs()));
    let mut out = samples;
    for (index, sample) in out[start..].iter_mut().enumerate() {
        *sample *= 10_f32.powf(-RATE_DB * index as f32 / RATE as f32 / 20.0);
    }
    let floor = peak * 10_f32.powf(FLOOR_DB / 20.0);
    let end = out[start..]
        .iter()
        .rposition(|sample| sample.abs() >= floor)
        .map_or(start, |last| start + last + 1);
    out.truncate(end);
    let fade = (RATE / 50).min(out.len() - start);
    let length = out.len();
    for (index, sample) in out[length - fade..].iter_mut().enumerate() {
        *sample *= 1.0 - (index + 1) as f32 / fade as f32;
    }
    out
}

/// PCM WAV to mono samples at the app's rate. `None` for anything else.
pub(super) fn decode(bytes: &[u8]) -> Option<Vec<f32>> {
    if bytes.get(..4)? != b"RIFF" || bytes.get(8..12)? != b"WAVE" {
        return None;
    }
    let mut format = None;
    let mut data = None;
    let mut at = 12;
    while let Some(header) = bytes.get(at..at + 8) {
        let size = u32::from_le_bytes(header[4..8].try_into().ok()?) as usize;
        let start = at + 8;
        let end = start.saturating_add(size).min(bytes.len());
        let body = &bytes[start..end];
        match &header[..4] {
            b"fmt " => format = Some(body),
            b"data" => data = Some(body),
            _ => {}
        }
        at = start.saturating_add(size).saturating_add(size & 1);
    }
    let format = format?;
    let number = |at: usize| Some(u16::from_le_bytes(format.get(at..at + 2)?.try_into().ok()?));
    let channels = usize::from(number(2)?);
    let rate = u32::from_le_bytes(format.get(4..8)?.try_into().ok()?) as usize;
    if number(0)? != 1 || number(14)? != 16 || channels == 0 || rate == 0 {
        return None;
    }
    let frames: Vec<f32> = data?
        .chunks_exact(2 * channels)
        .take(rate.checked_mul(MAX_SECONDS)?)
        .map(|frame| {
            let sum: f32 = frame
                .as_chunks::<2>()
                .0
                .iter()
                .map(|sample| f32::from(i16::from_le_bytes(*sample)) / 32768.0)
                .sum();
            sum / channels as f32
        })
        .collect();
    if frames.is_empty() {
        return None;
    }
    let step = rate as f64 / RATE as f64;
    let length = (frames.len() as f64 / step) as usize;
    Some(
        (0..length)
            .map(|i| {
                let position = i as f64 * step;
                let first = position as usize;
                let next = frames.get(first + 1).copied().unwrap_or(frames[first]);
                frames[first] + (next - frames[first]) * (position - first as f64) as f32
            })
            .collect(),
    )
}
