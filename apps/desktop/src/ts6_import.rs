//! What comes over from TeamSpeak 3 and 6 on this computer: your name, the server bookmarks, the
//! audio devices and how you talk.
//!
//! Both programs keep their settings in a SQLite database, and both write a bookmark the same
//! way. Only what is named above is read, and only when the user asks. TeamSpeak 6's display name
//! shares a record with login data: that field alone is copied out, and the rest is never kept or
//! logged. Server passwords are not copied. Identities come over separately (`identities.rs`),
//! and so do friends and blocked people (`contacts.rs`) and whisper lists (`ts3_import.rs`).
//!
//! TeamSpeak documents neither format, so anything that doesn't look as expected is skipped. Its
//! level for voice activation is left where it is: that runs from -50 to 50 on a scale of its
//! own, and nothing says which of our decibels one of those is.

use crate::identities;
use crate::onboarding::{address_key, nickname_problem, normalize_address};
use crate::transmission::Mode;
use anyhow::Result;
use rusqlite::{Connection, OpenFlags};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// TeamSpeak 6's settings, below the folder this system keeps preferences in.
const SIX: &str = "TeamSpeak/Default/settings.db";
const DEFAULT_PORT: u64 = 9987;
/// Far more bookmarks than anybody has, so that a damaged file can't fill the list.
const MOST: usize = 256;
/// The bookmark field holding a plain server, among the other bookmark kinds.
const SERVER_BOOKMARK: u64 = 16;
const BOOKMARK_NAME: u64 = 1;
const BOOKMARK_ADDRESS: u64 = 2;
const BOOKMARK_PORT: u64 = 3;
/// The item ID of the identity chosen for it. Not there for one that uses the default.
const BOOKMARK_IDENTITY: u64 = 6;
const ACCOUNT_DISPLAY_NAME: u64 = 4;
const NAME_CHARS: usize = 64;
/// The longest our push to talk can wait before it lets go.
const LONGEST_RELEASE_MS: u64 = 500;

/// The program something came over from, the newer one first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Program {
    Six,
    Three,
}

impl Program {
    /// Whose settings these are, by where they are kept.
    pub fn of(database: &Path) -> Self {
        if database.ends_with(SIX) {
            Self::Six
        } else {
            Self::Three
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Six => "TeamSpeak 6",
            Self::Three => "TeamSpeak 3",
        }
    }
}

/// A server bookmark.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Bookmark {
    /// As the app saves addresses, whatever way it was typed there.
    pub address: String,
    /// Empty when it has none, or only its address again.
    pub name: String,
    /// TeamSpeak's ID of the identity it uses there; empty when that isn't known.
    pub identity: String,
}

impl Bookmark {
    /// What to call it: its name, or its address without one.
    pub fn title(&self) -> &str {
        if self.name.is_empty() {
            &self.address
        } else {
            &self.name
        }
    }
}

/// A microphone or speakers, by name: the two programs and this app each number them their way.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Device {
    /// Whatever the system uses.
    Default,
    Named(String),
}

impl Device {
    fn read(id: Option<&str>, name: Option<&str>) -> Option<Self> {
        let default =
            |text: Option<&str>| text.is_some_and(|text| text.eq_ignore_ascii_case("default"));
        let (id, name) = (id.map(str::trim), name.map(str::trim));
        if id == Some("") || default(id) || default(name) {
            return Some(Self::Default);
        }
        name.filter(|name| !name.is_empty())
            .map(|name| Self::Named(name.to_owned()))
    }
}

/// How TeamSpeak decides when you are heard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Talk {
    pub mode: Mode,
    /// How long push to talk goes on after its key is let go; 0 in the other modes.
    pub release_ms: u16,
}

impl Talk {
    fn mode(mode: Mode) -> Self {
        Self {
            mode,
            release_ms: 0,
        }
    }

    fn push_to_talk(release_ms: u64) -> Self {
        Self {
            mode: Mode::PushToTalk,
            release_ms: release_ms.min(LONGEST_RELEASE_MS) as u16,
        }
    }
}

/// What was found, each thing with the program it is from.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Imported {
    pub nickname: Option<(Program, String)>,
    /// Each server once.
    pub bookmarks: Vec<(Program, Bookmark)>,
    pub input: Option<(Program, Device)>,
    pub output: Option<(Program, Device)>,
    pub talk: Option<(Program, Talk)>,
}

impl Imported {
    /// Adds what another program has and this one hasn't.
    fn fill(&mut self, other: Self) {
        self.nickname = self.nickname.take().or(other.nickname);
        self.input = self.input.take().or(other.input);
        self.output = self.output.take().or(other.output);
        self.talk = self.talk.take().or(other.talk);
        for (program, bookmark) in other.bookmarks {
            self.add(program, bookmark);
        }
    }

    /// Adds a bookmark. One of a server that is here already only fills in what that one lacks.
    fn add(&mut self, program: Program, bookmark: Bookmark) {
        let here = self
            .bookmarks
            .iter_mut()
            .find(|(_, here)| here.address == bookmark.address);
        match here {
            Some((_, here)) => {
                if here.name.is_empty() {
                    here.name = bookmark.name;
                }
                if here.identity.is_empty() {
                    here.identity = bookmark.identity;
                }
            }
            None => self.bookmarks.push((program, bookmark)),
        }
    }
}

/// Where TeamSpeak 6 keeps its settings.
pub fn path() -> Option<PathBuf> {
    Some(directories::BaseDirs::new()?.preference_dir().join(SIX))
}

/// What these settings databases have. What both programs have is taken from TeamSpeak 6, the
/// newer one. Also names the programs whose settings couldn't be read.
pub fn read(databases: &[PathBuf]) -> (Imported, Vec<Program>) {
    let mut databases: Vec<_> = databases
        .iter()
        .map(|path| (Program::of(path), path))
        .collect();
    databases.sort_by_key(|(program, _)| *program);
    let mut found = Imported::default();
    let mut usual = Vec::new();
    let mut unread = Vec::new();
    for (program, path) in databases {
        match read_database(path, program) {
            Ok((more, identity)) => {
                found.fill(more);
                usual.extend(identity.map(|identity| (program, identity)));
            }
            Err(error) => {
                tracing::warn!(path = %path.display(), "TeamSpeak's settings can't be read: {error:#}");
                unread.push(program);
            }
        }
    }
    // Only now, so that an identity chosen for a server in one program counts for more than
    // the default it would get in the other.
    for (program, bookmark) in &mut found.bookmarks {
        if bookmark.identity.is_empty()
            && let Some((_, identity)) = usual.iter().find(|(whose, _)| whose == program)
        {
            bookmark.identity.clone_from(identity);
        }
    }
    (found, unread)
}

/// What reading TeamSpeak's settings failed at, whoever reads them.
pub const UNREADABLE: &str = "Can't read TeamSpeak's settings file";

/// The database TeamSpeak 3 and 6 keep their settings in, opened to look only.
pub fn open_settings(path: &Path) -> Result<Connection> {
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let db = Connection::open_with_flags(path, flags)?;
    // TeamSpeak may be running and writing.
    db.busy_timeout(Duration::from_secs(1))?;
    Ok(db)
}

/// Whether it has a table: one that was never used, or an old TeamSpeak's, has fewer.
pub fn has_table(db: &Connection, name: &str) -> Result<bool> {
    let count = db.query_row(
        "select count(*) from sqlite_master where type = 'table' and name = ?1",
        [name],
        |row| row.get::<_, i64>(0),
    )?;
    Ok(count > 0)
}

/// Where the identities, servers, whisper lists and shortcuts are.
pub const ITEMS: &str = "ProtobufItems";

/// What one program has, and the ID of the identity it uses where no other is chosen.
fn read_database(path: &Path, program: Program) -> Result<(Imported, Option<String>)> {
    let db = open_settings(path)?;
    // It is waited for once: what follows is one look.
    let db = db.unchecked_transaction()?;
    let mut found = Imported::default();
    let (mut usual, mut called) = (None, None);
    // Values aren't always valid UTF-8 despite the column type, so they're read as bytes.
    let mut items = has_table(&db, ITEMS)?
        .then(|| db.prepare("select value from ProtobufItems where key <> 'Checksum'"))
        .transpose()?;
    let mut rows = items.as_mut().map(|items| items.query([])).transpose()?;
    let mut left_out = 0;
    while let Some(row) = rows.as_mut().map_or(Ok(None), |rows| rows.next())? {
        let Ok(item) = row.get_ref(0)?.as_bytes() else {
            continue;
        };
        if let Some(bookmark) = bookmark(item) {
            if found.bookmarks.len() < MOST {
                found.add(program, bookmark);
            } else {
                left_out += 1;
            }
        } else if usual.is_none()
            && let Some((id, nickname)) = identities::usual(item)
        {
            (usual, called) = (Some(id), nickname);
        }
    }
    if left_out > 0 {
        tracing::warn!(taken = MOST, left_out, "too many TeamSpeak bookmarks");
    }
    let value = |table, key: &str| value(&db, table, key);
    let nickname = match program {
        Program::Six => {
            let audio = value("json_blobs", "audio_settings")
                .and_then(|json| serde_json::from_slice::<Value>(&json).ok())
                .unwrap_or_default();
            (found.output, found.input) = (
                device_in_six(&audio["0"]).map(|device| (program, device)),
                device_in_six(&audio["1"]).map(|device| (program, device)),
            );
            found.talk = talk_in_six(&audio["1"]).map(|talk| (program, talk));
            value("AccountData", "Account").and_then(|account| display_name(&account))
        }
        Program::Three => {
            // TeamSpeak 3 has several profiles for each side, and one of them in use.
            let profile = |side: &str| {
                text(value("Profiles", &format!("Default{side}Profile")))
                    .map(|name| name.trim().to_owned())
                    .filter(|name| !name.is_empty())
                    .unwrap_or_else(|| "Default".into())
            };
            let device = |side: &str| {
                let lines = text(value("Profiles", &format!("{side}/{}", profile(side))))?;
                Device::read(line(&lines, "Device"), line(&lines, "DeviceDisplayName"))
            };
            (found.output, found.input) = (
                device("Playback").map(|device| (program, device)),
                device("Capture").map(|device| (program, device)),
            );
            found.talk = text(value(
                "Profiles",
                &format!("Capture/{}/PreProcessing", profile("Capture")),
            ))
            .and_then(|lines| talk_in_three(&lines))
            .map(|talk| (program, talk));
            text(value("Connecting", "LastUsedServerNickName")).and_then(|name| nickname(&name))
        }
    };
    found.nickname = nickname
        .or_else(|| called.as_deref().and_then(self::nickname))
        .map(|name| (program, name));
    Ok((found, usual))
}

/// What one of the tables of keys and values has. A table that isn't there has nothing.
fn value(db: &Connection, table: &str, key: &str) -> Option<Vec<u8>> {
    db.query_row(
        &format!("select value from {table} where key = ?1"),
        [key],
        |row| Ok(row.get_ref(0)?.as_bytes().ok().map(<[u8]>::to_vec)),
    )
    .ok()
    .flatten()
}

fn text(value: Option<Vec<u8>>) -> Option<String> {
    value.map(|value| String::from_utf8_lossy(&value).into_owned())
}

/// The value of a `key=value` line, as TeamSpeak 3 writes its profiles.
fn line<'a>(lines: &'a str, wanted: &str) -> Option<&'a str> {
    lines.lines().find_map(|line| {
        let (key, value) = line.split_once('=')?;
        (key.trim() == wanted).then(|| value.trim())
    })
}

/// A name this app would take as a nickname.
fn nickname(name: &str) -> Option<String> {
    let name = name.trim();
    let fine = nickname_problem(name).is_none() && !name.chars().any(char::is_control);
    fine.then(|| name.to_owned())
}

/// The device in use on one side, which is no device at all while that is the system's default.
fn device_in_six(side: &Value) -> Option<Device> {
    let device = side.get("device")?;
    if device.is_null() {
        return Some(Device::Default);
    }
    Device::read(device["id"].as_str(), device["name"].as_str())
}

fn talk_in_six(side: &Value) -> Option<Talk> {
    let ptt = &side["ptt"];
    if ptt["active"].as_bool()? {
        let delay = &ptt["releaseDelay"];
        let on = delay["active"].as_bool().unwrap_or(false);
        let ms = delay["ms"].as_u64().filter(|_| on);
        return Some(Talk::push_to_talk(ms.unwrap_or(0)));
    }
    Some(Talk::mode(match voice_activation_in_six(side) {
        Some(false) => Mode::Continuous,
        _ => Mode::VoiceActivation,
    }))
}

/// Whether voice activation is on for the microphone in use: TeamSpeak 6 remembers that for each
/// one. `None` when it says nothing about this one, which leaves it on.
fn voice_activation_in_six(side: &Value) -> Option<bool> {
    let chosen = side["device"]["id"].as_str()?;
    let device = match &side["devices"] {
        Value::Object(devices) => devices.get(chosen)?,
        Value::Array(devices) => devices.iter().find(|device| device["id"] == chosen)?,
        _ => return None,
    };
    let vad = &device["vad"];
    vad.as_bool().or_else(|| vad["active"].as_bool())
}

fn talk_in_three(lines: &str) -> Option<Talk> {
    let on = |key| line(lines, key).map(|value| value == "true");
    if on("continous_transmission") == Some(true) {
        return Some(Talk::mode(Mode::Continuous));
    }
    // It can also wait for a voice while the key is held, which is still push to talk.
    if on("vad")? && on("vad_over_ptt") != Some(true) {
        return Some(Talk::mode(Mode::VoiceActivation));
    }
    let ms = line(lines, "delay_ptt_msecs").and_then(|ms| ms.parse().ok());
    let delay = ms.filter(|_| on("delay_ptt") == Some(true));
    Some(Talk::push_to_talk(delay.unwrap_or(0)))
}

pub(crate) enum Field<'a> {
    Number(u64),
    Bytes(&'a [u8]),
}

fn varint(bytes: &mut &[u8]) -> Option<u64> {
    let mut value = 0_u64;
    for shift in (0..64).step_by(7) {
        let (first, rest) = bytes.split_first()?;
        *bytes = rest;
        value |= u64::from(first & 0x7f) << shift;
        if first & 0x80 == 0 {
            return Some(value);
        }
    }
    None
}

/// A protobuf message's fields, or `None` if it isn't one.
pub(crate) fn fields(mut bytes: &[u8]) -> Option<Vec<(u64, Field<'_>)>> {
    let mut found = Vec::new();
    while !bytes.is_empty() {
        let tag = varint(&mut bytes)?;
        let value = match tag & 7 {
            0 => Field::Number(varint(&mut bytes)?),
            1 => {
                bytes = bytes.get(8..)?;
                continue;
            }
            2 => {
                let length = usize::try_from(varint(&mut bytes)?).ok()?;
                let value = bytes.get(..length)?;
                bytes = &bytes[length..];
                Field::Bytes(value)
            }
            5 => {
                bytes = bytes.get(4..)?;
                continue;
            }
            _ => return None,
        };
        found.push((tag >> 3, value));
    }
    Some(found)
}

fn display_name(account: &[u8]) -> Option<String> {
    let fields = fields(account)?;
    let name = fields.iter().find_map(|(number, field)| match field {
        Field::Bytes(name) if *number == ACCOUNT_DISPLAY_NAME => Some(*name),
        _ => None,
    })?;
    // Never the address somebody signs in with, which this record also has.
    nickname(std::str::from_utf8(name).ok()?).filter(|name| !name.contains('@'))
}

/// The server bookmark in one of TeamSpeak's items, if it is one and its address is.
pub(crate) fn bookmark(item: &[u8]) -> Option<Bookmark> {
    let top = fields(item)?;
    let bookmark = top.iter().find_map(|(number, field)| match field {
        Field::Bytes(bookmark) if *number == SERVER_BOOKMARK => Some(*bookmark),
        _ => None,
    })?;
    let (mut name, mut typed, mut identity) = (None, None, None);
    let mut port = DEFAULT_PORT;
    for (number, field) in fields(bookmark)? {
        match (number, field) {
            (BOOKMARK_NAME, Field::Bytes(value)) => name = std::str::from_utf8(value).ok(),
            (BOOKMARK_ADDRESS, Field::Bytes(value)) => typed = std::str::from_utf8(value).ok(),
            (BOOKMARK_IDENTITY, Field::Bytes(value)) => identity = std::str::from_utf8(value).ok(),
            (BOOKMARK_PORT, Field::Number(value)) => port = value,
            _ => {}
        }
    }
    let address = address(typed?.trim(), port)?;
    let name: String = name
        .unwrap_or_default()
        .chars()
        .filter(|c| !c.is_control())
        .take(NAME_CHARS)
        .collect();
    let name = name.trim();
    Some(Bookmark {
        // Named after its own address, it has no name worth showing.
        name: if address_key(name) == address {
            String::new()
        } else {
            name.to_owned()
        },
        address,
        identity: identity.unwrap_or_default().trim().to_owned(),
    })
}

/// A bookmark's address as the app saves one, with its port unless that is the usual one.
fn address(typed: &str, port: u64) -> Option<String> {
    let plausible = typed.len() <= 255
        && typed
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '.' | '-' | '_' | ':' | '[' | ']'));
    if !plausible {
        return None;
    }
    let bare_v6 = !typed.starts_with('[') && typed.matches(':').count() > 1;
    let has_port = typed.contains("]:") || typed.matches(':').count() == 1;
    let address = match u16::try_from(port) {
        Ok(port) if port != 0 && u64::from(port) != DEFAULT_PORT && !has_port => {
            if bare_v6 {
                format!("[{typed}]:{port}")
            } else {
                format!("{typed}:{port}")
            }
        }
        _ => typed.to_owned(),
    };
    normalize_address(&address).ok()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::identities::tests::{made, record_with, scrambled};
    use std::collections::BTreeSet;

    /// Where a program would keep its settings, had it this folder for its own.
    pub fn path_in(root: &Path, program: Program) -> PathBuf {
        root.join(match program {
            Program::Six => SIX,
            Program::Three => "TS3Client/settings.db",
        })
    }

    /// Makes a settings database with these values, by table and key.
    pub fn database(root: &Path, program: Program, values: &[(&str, &str, Vec<u8>)]) -> PathBuf {
        let path = path_in(root, program);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let _ = std::fs::remove_file(&path);
        let mut db = Connection::open(&path).unwrap();
        let db = db.transaction().unwrap();
        let mut tables = BTreeSet::from([
            "ProtobufItems",
            "json_blobs",
            "AccountData",
            "Profiles",
            "Connecting",
        ]);
        // Others are only there once there is something in them.
        tables.extend(values.iter().map(|(table, ..)| *table));
        for table in tables {
            db.execute_batch(&format!(
                "create table {table} (timestamp integer, key varchar, value varchar)"
            ))
            .unwrap();
        }
        for (table, key, value) in values {
            db.execute(
                &format!("insert into {table} values (0, ?1, ?2)"),
                rusqlite::params![key, value],
            )
            .unwrap();
        }
        db.commit().unwrap();
        path
    }

    pub fn field(number: u64, value: &[u8]) -> Vec<u8> {
        let mut out = numbers(&[number << 3 | 2, value.len() as u64]);
        out.extend_from_slice(value);
        out
    }

    fn numbers(values: &[u64]) -> Vec<u8> {
        let mut out = Vec::new();
        for mut value in values.iter().copied() {
            while value > 0x7f {
                out.push(value as u8 | 0x80);
                value >>= 7;
            }
            out.push(value as u8);
        }
        out
    }

    /// A bookmark as TeamSpeak writes it; `identity` is an item ID, or empty for the default.
    pub fn bookmark_of(name: &str, address: &str, port: u16, identity: &str) -> Vec<u8> {
        let mut inner = field(BOOKMARK_NAME, name.as_bytes());
        inner.extend(field(BOOKMARK_ADDRESS, address.as_bytes()));
        inner.extend(numbers(&[BOOKMARK_PORT << 3, port.into()]));
        inner.extend(field(4, b"not read"));
        if !identity.is_empty() {
            inner.extend(field(BOOKMARK_IDENTITY, identity.as_bytes()));
        }
        let mut item = field(2, b"bookmark-id");
        item.extend(field(SERVER_BOOKMARK, &inner));
        item
    }

    fn folder(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("flexspeak-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    fn server(name: &str, address: &str, identity: &str) -> Bookmark {
        Bookmark {
            address: address.into(),
            name: name.into(),
            identity: identity.into(),
        }
    }

    const CAPTURE: &str = "Capture/Headset/PreProcessing";

    /// TeamSpeak 3 with two identities, three bookmarks and a second capture profile in use.
    fn three(root: &Path) -> PathBuf {
        let key = |number| scrambled(&made(number, 0));
        database(
            root,
            Program::Three,
            &[
                (
                    "ProtobufItems",
                    "1",
                    record_with("usual-id", &key(1), "", "Marlow", true),
                ),
                (
                    "ProtobufItems",
                    "2",
                    record_with("clan-id", &key(2), "Clan", "Marlow [NVR]", false),
                ),
                (
                    "ProtobufItems",
                    "3",
                    bookmark_of("Night Raiders", "Raiders.Example.ORG", 9987, "clan-id"),
                ),
                (
                    "ProtobufItems",
                    "4",
                    bookmark_of("Racing", "racing.example.org", 9988, ""),
                ),
                (
                    "ProtobufItems",
                    "5",
                    bookmark_of("127.0.0.1", "127.0.0.1", 9987, ""),
                ),
                ("Connecting", "LastUsedServerNickName", b"Marlow".to_vec()),
                ("Profiles", "DefaultCaptureProfile", b"Headset".to_vec()),
                (
                    "Profiles",
                    "Capture/Headset",
                    b"Mode=Windows Audio Session\nDevice={0.0.1}\nDeviceDisplayName=Desk Mic\n"
                        .to_vec(),
                ),
                (
                    "Profiles",
                    "Capture/Default",
                    b"Device={0.0.1}\nDeviceDisplayName=Another\n".to_vec(),
                ),
                (
                    "Profiles",
                    "Playback/Default",
                    b"Device=\nDeviceDisplayName=Default\n".to_vec(),
                ),
                (
                    "Profiles",
                    CAPTURE,
                    b"vad=false\nvad_over_ptt=false\ncontinous_transmission=false\n\
                      delay_ptt=true\ndelay_ptt_msecs=300\nvoiceactivation_level=-22\n"
                        .to_vec(),
                ),
            ],
        )
    }

    fn six(root: &Path, audio: &str) -> PathBuf {
        let mut account = field(1, b"person@example.org");
        account.extend(field(2, b"secret-login-value"));
        account.extend(field(3, b"1234-uuid"));
        account.extend(field(ACCOUNT_DISPLAY_NAME, b"Display Name"));
        database(
            root,
            Program::Six,
            &[
                ("json_blobs", "audio_settings", audio.as_bytes().to_vec()),
                ("AccountData", "Account", account),
                (
                    "ProtobufItems",
                    "1",
                    bookmark_of("A name", "voice.example.org", 9987, ""),
                ),
                (
                    "ProtobufItems",
                    "2",
                    bookmark_of("A name", "games.example.org", 1234, ""),
                ),
                (
                    "ProtobufItems",
                    "3",
                    bookmark_of("Again", "voice.example.org", 9987, ""),
                ),
                (
                    "ProtobufItems",
                    "4",
                    bookmark_of("", "raiders.example.org", 9987, ""),
                ),
                // Not protobuf, a bookmark of another kind, and the checksum row: all skipped.
                ("ProtobufItems", "5", vec![0xff, 0xff, 0xff]),
                ("ProtobufItems", "6", field(17, b"\x0a\x03abc")),
                ("ProtobufItems", "Checksum", vec![1, 2, 3]),
            ],
        )
    }

    const AUDIO: &str = r#"{
        "0": {"device": {"id": "x", "name": "Studio Speakers"}},
        "1": {"device": {"id": "y", "name": "Desk Mic"},
              "ptt": {"active": true, "releaseDelay": {"active": true, "ms": 900}}}
    }"#;

    #[test]
    fn teamspeak_6_brings_its_name_servers_devices_and_push_to_talk() {
        let root = folder("ts6-import");
        let (found, unread) = read(&[six(&root, AUDIO)]);
        assert!(unread.is_empty());
        let everything = format!("{found:?}");
        assert!(!everything.contains("secret") && !everything.contains("person@"));
        let from = Program::Six;
        assert_eq!(
            found,
            Imported {
                nickname: Some((from, "Display Name".into())),
                bookmarks: vec![
                    (from, server("A name", "voice.example.org", "")),
                    (from, server("A name", "games.example.org:1234", "")),
                    (from, server("", "raiders.example.org", "")),
                ],
                input: Some((from, Device::Named("Desk Mic".into()))),
                output: Some((from, Device::Named("Studio Speakers".into()))),
                talk: Some((from, Talk::push_to_talk(500))),
            }
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn teamspeak_3_brings_what_teamspeak_6_does_and_the_identity_of_each_bookmark() {
        let root = folder("ts3-import");
        let path = three(&root);
        let before = std::fs::read(&path).unwrap();
        let (found, unread) = read(std::slice::from_ref(&path));
        assert!(unread.is_empty());
        assert_eq!(std::fs::read(&path).unwrap(), before, "it is only read");
        let from = Program::Three;
        assert_eq!(
            found,
            Imported {
                nickname: Some((from, "Marlow".into())),
                bookmarks: vec![
                    (
                        from,
                        server("Night Raiders", "raiders.example.org", "clan-id")
                    ),
                    (
                        from,
                        server("Racing", "racing.example.org:9988", "usual-id")
                    ),
                    // Named after its address, which says nothing.
                    (from, server("", "127.0.0.1", "usual-id")),
                ],
                input: Some((from, Device::Named("Desk Mic".into()))),
                output: Some((from, Device::Default)),
                talk: Some((from, Talk::push_to_talk(300))),
            }
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn with_both_the_servers_are_merged_and_the_rest_is_teamspeak_6s() {
        let root = folder("ts-both");
        // Found the other way round, the newer one still counts first.
        let paths = [three(&root), six(&root, AUDIO)];
        let (found, unread) = read(&paths);
        assert!(unread.is_empty());
        let (new, old) = (Program::Six, Program::Three);
        assert_eq!(
            found.bookmarks,
            [
                (new, server("A name", "voice.example.org", "")),
                (new, server("A name", "games.example.org:1234", "")),
                // Bookmarked in both: the name and the identity were only in TeamSpeak 3.
                (
                    new,
                    server("Night Raiders", "raiders.example.org", "clan-id")
                ),
                (old, server("Racing", "racing.example.org:9988", "usual-id")),
                (old, server("", "127.0.0.1", "usual-id")),
            ]
        );
        assert_eq!(found.nickname, Some((new, "Display Name".into())));
        assert_eq!(found.output.unwrap().0, new);
        assert_eq!(found.talk.unwrap().1.release_ms, 500);
        // Installed and hardly used, TeamSpeak 6 leaves the rest to TeamSpeak 3.
        database(&root, new, &[]);
        let (found, _) = read(&paths);
        assert_eq!(found.nickname, Some((old, "Marlow".into())));
        assert_eq!(found.input, Some((old, Device::Named("Desk Mic".into()))));
        assert_eq!(found.talk, Some((old, Talk::push_to_talk(300))));
        assert_eq!(found.bookmarks.len(), 3);
        // Its file is no database: TeamSpeak 3 still comes over, and it says which one didn't.
        std::fs::write(&paths[1], b"not sqlite").unwrap();
        let (again, unread) = read(&paths);
        assert_eq!((again, unread), (found, vec![new]));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn an_empty_or_foreign_database_carries_nothing_over() {
        let root = folder("ts-empty");
        for program in [Program::Six, Program::Three] {
            let path = database(&root, program, &[]);
            assert_eq!(read(&[path]), (Imported::default(), Vec::new()));
        }
        let missing = root.join("nowhere/settings.db");
        assert_eq!(
            read(&[missing]),
            (Imported::default(), vec![Program::Three])
        );
        assert_eq!(read(&[]), (Imported::default(), Vec::new()));
        let _ = std::fs::remove_dir_all(root);
    }

    /// A program that was never used, or an old one, has fewer tables; the rest of it counts.
    #[test]
    fn settings_without_a_table_have_nothing_in_it() {
        let root = folder("fewer-tables");
        let path = six(&root, AUDIO);
        let db = Connection::open(&path).unwrap();
        db.execute_batch("drop table ProtobufItems").unwrap();
        drop(db);
        let (found, unread) = read(std::slice::from_ref(&path));
        assert!(unread.is_empty());
        assert!(found.bookmarks.is_empty());
        assert!(found.input.is_some());
        assert!(
            identities::from_databases(std::slice::from_ref(&path))
                .unwrap()
                .is_empty()
        );
        assert!(crate::ts3_import::read_settings(&path).unwrap().is_empty());
        assert!(crate::contacts::read(&path).unwrap().is_empty());
        // What isn't a database at all is said in words that make sense.
        std::fs::write(&path, "not a database, whatever its name says").unwrap();
        for error in [
            // A key is in what it finds, so that has no way to be printed.
            identities::from_databases(std::slice::from_ref(&path)).err(),
            crate::contacts::read(&path).err(),
        ] {
            assert_eq!(
                crate::file_words::sentence(&error.expect("damaged")),
                "Can't read TeamSpeak's settings file: it is damaged."
            );
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn addresses_come_over_as_the_app_saves_them() {
        let read = |address: &str, port| {
            bookmark(&bookmark_of("Name", address, port, "")).map(|bookmark| bookmark.address)
        };
        let is = |address: &str| Some(address.to_owned());
        assert_eq!(read(" TS.MyClan.de ", 9987), is("ts.myclan.de"));
        assert_eq!(read("ts.myclan.de", 0), is("ts.myclan.de"));
        assert_eq!(read("my_clan.example", 1234), is("my_clan.example:1234"));
        // A port typed with the address is the one that counts.
        assert_eq!(read("ts.myclan.de:1234", 9987), is("ts.myclan.de:1234"));
        assert_eq!(read("ts.myclan.de:1234", 5678), is("ts.myclan.de:1234"));
        assert_eq!(read("2001:DB8::1", 9987), is("2001:db8::1"));
        assert_eq!(read("2001:DB8::1", 1234), is("[2001:db8::1]:1234"));
        assert_eq!(read("[2001:DB8::1]", 1234), is("[2001:db8::1]:1234"));
        assert_eq!(read("[2001:DB8::1]:1234", 9987), is("[2001:db8::1]:1234"));
        for nothing in ["", "two words", "a/b", "ts.example.org:port", "[::1"] {
            assert_eq!(read(nothing, 9987), None, "{nothing}");
        }
        // The same server written in two ways is one bookmark, with the name either has.
        let mut found = Imported::default();
        for (name, address) in [
            ("TS.MyClan.de", "TS.MyClan.de"),
            ("My Clan", "ts.myclan.de"),
        ] {
            let item = bookmark_of(name, address, 9987, "");
            found.add(Program::Three, bookmark(&item).unwrap());
        }
        assert_eq!(
            found.bookmarks,
            [(Program::Three, server("My Clan", "ts.myclan.de", ""))]
        );
    }

    #[test]
    fn how_you_talk_is_read_from_either_program() {
        let six = |audio: &str| talk_in_six(&serde_json::from_str(audio).unwrap());
        let voice = Some(Talk::mode(Mode::VoiceActivation));
        let continuous = Some(Talk::mode(Mode::Continuous));
        assert_eq!(six("{}"), None);
        assert_eq!(six(r#"{"ptt": {"active": false}}"#), voice);
        assert_eq!(
            six(r#"{"ptt": {"active": true, "releaseDelay": {"active": false, "ms": 200}}}"#),
            Some(Talk::push_to_talk(0))
        );
        // Voice activation is switched off for the microphone in use, not for the other one.
        let devices = |chosen: &str| {
            format!(
                r#"{{"device": {{"id": "{chosen}"}}, "ptt": {{"active": false}},
                    "devices": {{"a": {{"vad": false}}, "b": {{"vad": true}}}}}}"#
            )
        };
        assert_eq!(six(&devices("a")), continuous);
        assert_eq!(six(&devices("b")), voice);
        assert_eq!(six(&devices("c")), voice);
        assert_eq!(
            six(r#"{"device": {"id": "a"}, "ptt": {"active": false},
                    "devices": [{"id": "a", "vad": {"active": false}}]}"#),
            continuous
        );

        assert_eq!(talk_in_three("voiceactivation_level=-22\n"), None);
        assert_eq!(talk_in_three("vad=true\nvad_over_ptt=false\n"), voice);
        assert_eq!(
            talk_in_three("vad=false\ncontinous_transmission=true\n"),
            continuous
        );
        assert_eq!(
            talk_in_three("vad=false\ndelay_ptt=false\ndelay_ptt_msecs=300\n"),
            Some(Talk::push_to_talk(0))
        );
        // Waiting for a voice while the key is held is push to talk.
        assert_eq!(
            talk_in_three("vad=true\nvad_over_ptt=true\ndelay_ptt=true\ndelay_ptt_msecs=9000\n"),
            Some(Talk::push_to_talk(500))
        );
    }

    #[test]
    fn a_device_is_named_or_the_systems_own() {
        let named = Some(Device::Named("Desk Mic".into()));
        assert_eq!(Device::read(Some("{0.0.1}"), Some(" Desk Mic ")), named);
        assert_eq!(Device::read(None, Some("Desk Mic")), named);
        for (id, name) in [
            (Some(""), Some("")),
            (Some(""), None),
            (Some("default"), Some("Desk Mic")),
            (Some("{0.0.1}"), Some("Default")),
        ] {
            assert_eq!(Device::read(id, name), Some(Device::Default));
        }
        assert_eq!(Device::read(None, None), None);
        assert_eq!(Device::read(Some("{0.0.1}"), Some("")), None);

        let six = |audio: &str| device_in_six(&serde_json::from_str(audio).unwrap());
        assert_eq!(six(r#"{"device": {"id": "y", "name": "Desk Mic"}}"#), named);
        for default in [
            r#"{"device": null}"#,
            r#"{"device": {"id": "", "name": "Default device"}}"#,
        ] {
            assert_eq!(six(default), Some(Device::Default), "{default}");
        }
        for unsaid in ["null", "{}", r#"{"device": {}}"#] {
            assert_eq!(six(unsaid), None, "{unsaid}");
        }
    }

    #[test]
    fn a_name_is_only_taken_if_a_server_would() {
        assert_eq!(nickname(" Marlow "), Some("Marlow".into()));
        assert_eq!(nickname("Marlow@home"), Some("Marlow@home".into()));
        for bad in ["", "Al", "Mar\u{7}low", &"x".repeat(31)] {
            assert_eq!(nickname(bad), None);
        }
        let account = |name: &str| field(ACCOUNT_DISPLAY_NAME, name.as_bytes());
        assert_eq!(display_name(&account("Marlow")), Some("Marlow".into()));
        assert_eq!(display_name(&account("person@example.org")), None);
    }
}
