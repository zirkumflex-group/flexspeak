//! Where the app was when Restart installed an update: the relaunched build reads it once and
//! reconnects to the same servers and channels with the same microphone state and page, shares
//! there again what you were sharing, and opens the streams you were watching.
//!
//! The file sits beside `settings.json`, readable only by its owner, and holds the sessions'
//! server and channel passwords so a protected server or channel needs no re-entry. It's deleted
//! as soon as it's read and ignored once it's [`MAX_AGE`] old, so a later ordinary launch never
//! reconnects on its own.

use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};

use crate::{
    audio::DeviceChoice,
    streaming::publishing::{Access, Quality, ShareSource, SourceKind},
};

pub const MAX_AGE: Duration = Duration::from_secs(10 * 60);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Page {
    #[default]
    Home,
    Statistics,
    Monster,
    Settings,
}

/// A share to take up again in the channel it ran in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Share {
    pub source: ShareSource,
    /// The monitor a screen was on, as the system names it ([`crate::streaming::monitor`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub monitor: Option<String>,
    pub access: Access,
    pub quality: Quality,
    /// The output this computer's sound was taken from; without one it ran silent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sound: Option<DeviceChoice>,
    /// Whether it showed a game, whose quality is kept apart from other windows'.
    #[serde(default)]
    pub game: bool,
}

impl Share {
    /// What it showed, if that is still there. A window or camera is known by its id, which
    /// outlives a restart of the app. A screen's is only its place in the list, which another
    /// one can take when one is unplugged, so its monitor has to be the same as well, by what
    /// `monitor` says of the place: nothing is ever shown that wasn't before.
    pub fn find<'a>(
        &self,
        sources: &'a [ShareSource],
        monitor: impl Fn(u64) -> Option<String>,
    ) -> Option<&'a ShareSource> {
        sources.iter().find(|source| {
            source.kind == self.source.kind
                && match source.kind {
                    SourceKind::Screen(Some(screen)) => {
                        self.monitor.is_some() && monitor(screen) == self.monitor
                    }
                    SourceKind::Screen(None) => false,
                    SourceKind::Window(_) | SourceKind::Camera(_) => true,
                }
        })
    }
}

/// One server to reconnect to.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Server {
    pub address: String,
    pub password: String,
    pub channel: Option<u64>,
    pub channel_password: String,
    pub muted: bool,
    pub deafened: bool,
    /// It hadn't got through even once: `muted` and `deafened` say nothing, and the microphone
    /// starts there as on any new connection.
    pub untouched: bool,
    /// The message you were away with, which can be empty; `None` if you weren't.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub away: Option<String>,
    /// What you shared there, the oldest first. Empty with Settings > Streaming > Share
    /// again by itself switched off.
    #[serde(deserialize_with = "readable", skip_serializing_if = "Vec::is_empty")]
    pub shares: Vec<Share>,
    /// The people whose streams you watched there, by identity: a stream has another ID once
    /// its streamer has restarted for the same update.
    #[serde(deserialize_with = "readable", skip_serializing_if = "Vec::is_empty")]
    pub watching: Vec<String>,
}

/// The shares, or the people watched, that can be read. The build before the update wrote them,
/// and one it knew more or less about must not cost you the way back to your servers.
fn readable<'de, D, T>(deserializer: D) -> Result<Vec<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::de::DeserializeOwned,
{
    let values = Vec::<serde_json::Value>::deserialize(deserializer)?;
    Ok(values
        .into_iter()
        .filter_map(|value| {
            serde_json::from_value(value)
                .map_err(|error| tracing::warn!("A stream can't be taken up again: {error}"))
                .ok()
        })
        .collect())
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Resume {
    /// Seconds since the Unix epoch.
    pub written_at: u64,
    pub page: Page,
    /// Every server that was connected, oldest first.
    pub servers: Vec<Server>,
    /// The address of the one that was active.
    pub active: Option<String>,
    /// Your voice went to every server you were unmuted on. Builds before that sent it to the
    /// active one alone, whatever the others said.
    everywhere: bool,
    // Older builds wrote one server's fields straight on the file: still read, no longer written.
    #[serde(skip_serializing)]
    server_address: Option<String>,
    #[serde(skip_serializing)]
    server_password: String,
    #[serde(skip_serializing)]
    channel: Option<u64>,
    #[serde(skip_serializing)]
    channel_password: String,
    #[serde(skip_serializing)]
    muted: bool,
    #[serde(skip_serializing)]
    deafened: bool,
}

impl Resume {
    /// When Restart was pressed.
    pub fn restarted(&self) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(self.written_at)
    }

    pub fn new(page: Page, servers: Vec<Server>, active: Option<String>) -> Self {
        Self {
            page,
            servers,
            active,
            everywhere: true,
            ..Self::default()
        }
    }

    /// Moves a file from an older build, with its single server, onto the list. A server that
    /// build left unmuted out of sight never heard you, so it doesn't start to by itself.
    fn upgraded(mut self) -> Self {
        if self.servers.is_empty()
            && let Some(address) = self.server_address.take()
        {
            self.active = Some(address.clone());
            self.servers.push(Server {
                address,
                password: std::mem::take(&mut self.server_password),
                channel: self.channel.take(),
                channel_password: std::mem::take(&mut self.channel_password),
                muted: self.muted,
                deafened: self.deafened,
                ..Server::default()
            });
        }
        if !self.everywhere {
            for server in &mut self.servers {
                server.muted |= self.active.as_ref() != Some(&server.address);
            }
        }
        self
    }
}

pub fn path(settings: &Path) -> PathBuf {
    settings.with_file_name("resume.json")
}

fn seconds(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or_default()
}

pub fn save(path: &Path, resume: &Resume, now: SystemTime) -> std::io::Result<()> {
    let resume = Resume {
        written_at: seconds(now),
        ..resume.clone()
    };
    let _ = fs::remove_file(path);
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    file.write_all(&serde_json::to_vec(&resume)?)?;
    file.sync_all()
}

/// Reads and deletes the file. Only a fresh one is returned.
pub fn take(path: &Path, now: SystemTime) -> Option<Resume> {
    let json = fs::read(path).ok()?;
    let _ = fs::remove_file(path);
    let resume: Resume = serde_json::from_slice(&json).ok()?;
    let age = seconds(now).checked_sub(resume.written_at)?;
    (age <= MAX_AGE.as_secs()).then(|| resume.upgraded())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fresh_file_is_read_once_and_a_stale_one_is_ignored() {
        let dir = std::env::temp_dir().join(format!(
            "flexspeak-resume-{}-{}",
            std::process::id(),
            seconds(SystemTime::now())
        ));
        fs::create_dir_all(&dir).unwrap();
        let path = path(&dir.join("settings.json"));
        assert_eq!(path, dir.join("resume.json"));
        let resume = Resume::new(
            Page::Statistics,
            vec![
                Server {
                    address: "one.example".into(),
                    password: "secret".into(),
                    channel: Some(4),
                    muted: false,
                    deafened: true,
                    away: Some("back at 8".into()),
                    ..Server::default()
                },
                Server {
                    address: "two.example".into(),
                    channel: Some(9),
                    channel_password: "lock".into(),
                    muted: true,
                    // Away without a message isn't the same as being there.
                    away: Some(String::new()),
                    ..Server::default()
                },
            ],
            Some("two.example".into()),
        );
        let now = SystemTime::now();
        save(&path, &resume, now).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        let read = take(&path, now + Duration::from_secs(5)).unwrap();
        assert_eq!(read.page, Page::Statistics);
        assert_eq!(read.servers, resume.servers);
        assert_eq!(read.active.as_deref(), Some("two.example"));
        assert!(!path.exists(), "read once");
        assert_eq!(take(&path, now), None);

        save(&path, &resume, now).unwrap();
        assert_eq!(take(&path, now + MAX_AGE + Duration::from_secs(1)), None);
        assert!(!path.exists(), "a stale file is removed too");
        save(&path, &resume, now).unwrap();
        assert_eq!(
            take(&path, now - Duration::from_secs(60)),
            None,
            "from the future"
        );
        // A build that sent your voice to the active server alone says nothing of the others.
        let mut old = serde_json::to_value(&resume).unwrap();
        old.as_object_mut().unwrap().remove("everywhere");
        old["written_at"] = seconds(now).into();
        old["servers"][1]["muted"] = false.into();
        // Nor did it know about being away.
        for server in old["servers"].as_array_mut().unwrap() {
            assert!(server.as_object_mut().unwrap().remove("away").is_some());
        }
        fs::write(&path, old.to_string()).unwrap();
        let read = take(&path, now).unwrap();
        let muted: Vec<_> = read.servers.iter().map(|server| server.muted).collect();
        assert_eq!(muted, [true, false], "only the active one heard you");
        assert!(read.servers.iter().all(|server| server.away.is_none()));
        fs::write(&path, "{ not json").unwrap();
        assert_eq!(take(&path, now), None);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_file_from_an_older_build_reconnects_its_one_server() {
        let dir = std::env::temp_dir().join(format!(
            "flexspeak-resume-old-{}-{}",
            std::process::id(),
            seconds(SystemTime::now())
        ));
        fs::create_dir_all(&dir).unwrap();
        let path = path(&dir.join("settings.json"));
        let now = SystemTime::now();
        let old = serde_json::json!({
            "written_at": seconds(now),
            "page": "Home",
            "server_address": "ts.example",
            "server_password": "secret",
            "channel": 4,
            "channel_password": "lock",
            "muted": false,
            "deafened": true,
        });
        fs::write(&path, old.to_string()).unwrap();
        let read = take(&path, now).unwrap();
        assert_eq!(read.active.as_deref(), Some("ts.example"));
        assert_eq!(
            read.servers,
            [Server {
                address: "ts.example".into(),
                password: "secret".into(),
                channel: Some(4),
                channel_password: "lock".into(),
                muted: false,
                deafened: true,
                ..Server::default()
            }]
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_share_finds_the_same_source_again_and_never_another_one() {
        let source = |kind, name: &str| ShareSource {
            kind,
            name: name.into(),
        };
        let desk = |place: u64| (place < 2).then(|| format!("monitor {place}"));
        let share = |source: &ShareSource| Share {
            source: source.clone(),
            monitor: match source.kind {
                SourceKind::Screen(Some(place)) => desk(place),
                _ => None,
            },
            access: Access::Public,
            quality: Quality::default(),
            sound: None,
            game: false,
        };
        let screen = source(SourceKind::Screen(Some(0)), "Main screen");
        let second = source(SourceKind::Screen(Some(1)), "Screen 2");
        let notes = source(SourceKind::Window(7), "Notes");
        let camera = source(SourceKind::Camera("desk".into()), "Camera · Desk");
        let all = [
            screen.clone(),
            second.clone(),
            notes.clone(),
            camera.clone(),
        ];
        for one in &all {
            assert_eq!(share(one).find(&all, desk), Some(one));
        }
        // A window's title follows what it shows; it is the same window.
        let renamed = [source(SourceKind::Window(7), "Notes, edited")];
        assert_eq!(share(&notes).find(&renamed, desk), Some(&renamed[0]));
        // So is a screen that is the main one now.
        let main = [source(SourceKind::Screen(Some(1)), "Main screen")];
        assert_eq!(share(&second).find(&main, desk), Some(&main[0]));
        assert_eq!(share(&screen).find(&main, desk), None);
        assert_eq!(share(&camera).find(&main, desk), None);
        // With the main screen unplugged, the other one has its place and its name.
        let left = [screen.clone()];
        assert_eq!(share(&screen).find(&left, |_| desk(1)), None);
        assert_eq!(share(&screen).find(&left, |_| None), None);
        // One whose monitor couldn't be told is never taken for another.
        let unknown = Share {
            monitor: None,
            ..share(&screen)
        };
        assert_eq!(unknown.find(&left, |_| None), None);

        // It reads back from the file as it was written.
        let loud = Share {
            sound: Some(DeviceChoice {
                id: "speakers".into(),
                name: "Speakers".into(),
            }),
            ..share(&notes)
        };
        let server = Server {
            shares: vec![share(&screen), loud, share(&camera)],
            ..Server::default()
        };
        let text = serde_json::to_string(&server).unwrap();
        assert_eq!(serde_json::from_str::<Server>(&text).unwrap(), server);
        let none = serde_json::to_string(&Server::default()).unwrap();
        assert!(!none.contains("share"), "{none}");

        // One that can't be read is left out, and the rest still counts.
        let mut value = serde_json::to_value(&server).unwrap();
        value["shares"][0]["quality"]["later"] = true.into();
        let read: Server = serde_json::from_value(value).unwrap();
        assert_eq!(read.shares, server.shares[1..]);
    }

    /// A build that doesn't know them yet wrote no list, and a later one may write more than an
    /// identity: neither costs you the way back to the server.
    #[test]
    fn the_people_you_watched_are_read_as_far_as_they_can_be() {
        let server = Server {
            address: "ts.example".into(),
            watching: vec!["mara".into(), "theo".into()],
            ..Server::default()
        };
        let mut value = serde_json::to_value(&server).unwrap();
        let read = |value: &serde_json::Value| Server::deserialize(value).unwrap();
        assert_eq!(read(&value), server);
        value["watching"][0] = serde_json::json!({ "uid": "mara" });
        assert_eq!(read(&value).watching, ["theo"]);
        value.as_object_mut().unwrap().remove("watching");
        let old = read(&value);
        assert_eq!(
            (old.address.as_str(), old.watching.len()),
            ("ts.example", 0)
        );
        let none = serde_json::to_string(&Server::default()).unwrap();
        assert!(!none.contains("watching"), "{none}");
    }

    #[test]
    fn the_old_single_server_fields_are_not_written_any_more() {
        let json = serde_json::to_string(&Resume {
            server_address: Some("ts.example".into()),
            ..Resume::default()
        })
        .unwrap();
        assert!(!json.contains("server_address"), "{json}");
    }
}
