//! TeamSpeak identities brought over from TeamSpeak, beside the one Flexspeak made for itself
//! (`client::identity_path`).
//!
//! A server knows you, and the groups it gave you, by your identity: a private key, and a
//! counter that proves some work was put into it (its security level). TeamSpeak 3 and 6 keep
//! theirs in a SQLite database, and TeamSpeak 3 exports one as a small text file. Both scramble
//! the key in a way that is public. Either is only read when the user asks, and never changed.
//!
//! Each identity gets a file of its own in [`folder`], named by the SHA-1 of its public key: the
//! first line is what TeamSpeak calls it unscrambled, `<counter>V<key>`, the second its name.
//! Flexspeak's own file is never touched. A key leaves this module only as the [`Identity`] a
//! connection or the account linking signs with: [`Kept`], which the interface and messages
//! carry, has none, and errors don't repeat what they couldn't read.

use crate::client;
use crate::ts6_import::{self, Field, fields};
use anyhow::{Context, Result, bail};
use base64::prelude::*;
use sha1::Digest;
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use tsclientlib::Identity;

/// What Flexspeak's own identity is called where one is chosen.
pub const OWN: &str = "Flexspeak's Own";
/// Said when TeamSpeak's settings could be read and hold none.
pub const NONE_THERE: &str = "TeamSpeak has no identity on this computer.";
/// The most taken from one place, and the longest name kept.
const MOST: usize = 64;
const NAME_CHARS: usize = 40;
/// An exported identity is a few hundred bytes; anything much larger is some other file.
const EXPORT_BYTES: u64 = 64 * 1024;

/// What TeamSpeak's bookmarks call one of its items by.
const ITEM_ID: u64 = 2;
/// The settings record holding an identity, and its fields.
const RECORD: u64 = 17;
const KEY: u64 = 1;
const NAME: u64 = 2;
const NICKNAME: u64 = 3;
/// Set on the one TeamSpeak uses where no other is chosen.
const DEFAULT: u64 = 5;

/// What TeamSpeak lays over a saved key, the same in every install.
const SCRAMBLE: &[u8; 128] = b"b9dfaa7bee6ac57ac7b65f1094a1c155e747327bc2fe5d51c512023fe54a2802\
01004e90ad1daaae1075d53b7d571c30e063b5a62a4a017bb394833aa0983e6e";

/// An identity on this computer, without its key.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Kept {
    /// What its file is named, and what a saved server refers to.
    pub id: String,
    pub name: String,
    /// The uid TeamSpeak 3 servers know it by.
    pub uid: String,
    pub level: u8,
}

/// An identity read from TeamSpeak, not kept yet.
pub struct Found {
    /// TeamSpeak's own ID of it, which its bookmarks name; empty in an exported file.
    item: String,
    name: String,
    /// TeamSpeak uses this one where no other is chosen.
    default: bool,
    identity: Identity,
}

/// What an import did, by the identities' ids.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Imported {
    /// New here.
    pub added: Vec<String>,
    /// Here already.
    pub known: Vec<String>,
    /// The one TeamSpeak uses where no other is chosen, or the only one found.
    pub usual: Option<String>,
    /// Our ids of all of these by TeamSpeak's, as its bookmarks name them.
    pub items: BTreeMap<String, String>,
}

/// The identities on this computer, and where the interface is with them.
#[derive(Debug, Default)]
pub struct Identities {
    /// Where they are kept. `None` in tests and tooling runs, which never see this computer's.
    pub folder: Option<PathBuf>,
    /// The settings databases of the TeamSpeak found here, to import from.
    pub teamspeak: Vec<PathBuf>,
    /// The ids of those brought over since the app started, by TeamSpeak's own.
    pub items: BTreeMap<String, String>,
    /// By name, without Flexspeak's own.
    pub kept: Vec<Kept>,
    pub importing: bool,
    /// How the last import or removal went, or why it didn't work.
    pub note: Option<Result<String, String>>,
    /// Remove was pressed once for this one; the second press removes it.
    pub removing: Option<(String, crate::armed::Armed)>,
}

impl Identities {
    pub fn open(&mut self, folder: PathBuf) {
        self.kept = list(&folder);
        self.folder = Some(folder);
        self.teamspeak = databases();
    }

    /// The name of the identity with this id: Flexspeak's own for an empty one, `None` for one
    /// that isn't here.
    pub fn name(&self, id: &str) -> Option<String> {
        if id.is_empty() {
            return Some(OWN.into());
        }
        let index = self.kept.iter().position(|kept| kept.id == id)?;
        names(&self.kept).into_iter().nth(index)
    }

    /// The identity a saved server names, to connect with.
    pub fn load(&self, id: &str) -> Result<Identity> {
        let folder = self.folder.as_deref().context("No identities are kept")?;
        load(folder, id)
    }

    /// The identity one of TeamSpeak's bookmarks uses, by TeamSpeak's ID of it, if it was
    /// brought over.
    pub fn of_bookmark(&self, item: &str) -> Option<&String> {
        self.items.get(item)
    }
}

/// Where the identities are kept: beside Flexspeak's own.
pub fn folder() -> Result<PathBuf> {
    Ok(client::identity_path()?.with_file_name("identities"))
}

/// The settings databases TeamSpeak has on this computer. TeamSpeak 6's comes first: it is the
/// newer one, so the identity it uses is the one offered first.
pub fn databases() -> Vec<PathBuf> {
    let ts3 = directories::BaseDirs::new().map(|dirs| {
        if cfg!(target_os = "macos") {
            dirs.data_dir().join("TeamSpeak 3/settings.db")
        } else if cfg!(windows) {
            dirs.config_dir().join("TS3Client/settings.db")
        } else {
            dirs.home_dir().join(".ts3client/settings.db")
        }
    });
    [crate::ts6_import::path(), ts3]
        .into_iter()
        .flatten()
        .filter(|path| path.is_file())
        .collect()
}

/// Every identity in these databases. One that can't be read is an error only when nothing was
/// found in the others.
pub fn from_databases(databases: &[PathBuf]) -> Result<Vec<Found>> {
    let mut found = Vec::new();
    let mut problem = None;
    for path in databases {
        match read_database(path).context(ts6_import::UNREADABLE) {
            Ok(more) => found.extend(more),
            Err(error) => {
                tracing::warn!(path = %path.display(), "TeamSpeak's identities can't be read: {error:#}");
                problem = Some(error);
            }
        }
    }
    match problem {
        Some(error) if found.is_empty() => Err(error),
        _ => Ok(found),
    }
}

fn read_database(path: &Path) -> Result<Vec<Found>> {
    let db = ts6_import::open_settings(path)?;
    if !ts6_import::has_table(&db, ts6_import::ITEMS)? {
        return Ok(Vec::new());
    }
    let mut items = db.prepare("select value from ProtobufItems where key <> 'Checksum'")?;
    let mut rows = items.query([])?;
    let mut found = Vec::new();
    while let Some(row) = rows.next()?
        && found.len() < MOST
    {
        if let Ok(item) = row.get_ref(0)?.as_bytes() {
            found.extend(record(item));
        }
    }
    Ok(found)
}

/// The first of these fields with this number that holds bytes.
fn bytes<'a>(fields: &[(u64, Field<'a>)], wanted: u64) -> Option<&'a [u8]> {
    fields.iter().find_map(|(number, field)| match field {
        Field::Bytes(value) if *number == wanted => Some(*value),
        _ => None,
    })
}

/// One of these fields as a line of text.
fn words(fields: &[(u64, Field<'_>)], wanted: u64) -> Option<String> {
    tidy(std::str::from_utf8(bytes(fields, wanted)?).ok()?)
}

/// Whether an identity's record says it is the one used where no other is chosen.
fn is_default(record: &[(u64, Field<'_>)]) -> bool {
    record
        .iter()
        .any(|(number, field)| *number == DEFAULT && matches!(field, Field::Number(1)))
}

/// The identity a settings record holds, if it is one and its key is whole.
fn record(item: &[u8]) -> Option<Found> {
    let item = fields(item)?;
    let record = fields(bytes(&item, RECORD)?)?;
    Some(Found {
        item: words(&item, ITEM_ID).unwrap_or_default(),
        name: words(&record, NAME)
            .or_else(|| words(&record, NICKNAME))
            .unwrap_or_default(),
        default: is_default(&record),
        identity: read_key(std::str::from_utf8(bytes(&record, KEY)?).ok()?)?,
    })
}

/// TeamSpeak's ID of the identity it uses where no other is chosen, and the nickname kept with
/// it, if this settings record is that one. Its key isn't looked at.
pub fn usual(item: &[u8]) -> Option<(String, Option<String>)> {
    let item = fields(item)?;
    let record = fields(bytes(&item, RECORD)?)?;
    is_default(&record).then_some(())?;
    Some((words(&item, ITEM_ID)?, words(&record, NICKNAME)))
}

/// Those of these identities that TeamSpeak has under one of these IDs.
pub fn with_items(mut found: Vec<Found>, items: &BTreeSet<String>) -> Vec<Found> {
    found.retain(|found| items.contains(&found.item));
    found
}

/// The identities in files TeamSpeak 3 exported (Tools > Identities > Export).
pub fn from_files(files: &[PathBuf]) -> Result<Vec<Found>> {
    let mut found = Vec::new();
    for path in files.iter().take(MOST) {
        let file = path.file_name().unwrap_or_default().to_string_lossy();
        let size = fs::metadata(path).with_context(|| format!("Can't read {file}"))?;
        let exported = (size.len() <= EXPORT_BYTES)
            .then(|| fs::read(path).with_context(|| format!("Can't read {file}")))
            .transpose()?
            .and_then(|text| exported(&String::from_utf8_lossy(&text)));
        match exported {
            Some(mut identity) => {
                if identity.name.is_empty() {
                    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
                    identity.name = tidy(&stem).unwrap_or_default();
                }
                found.push(identity);
            }
            None => bail!("{file} isn't an identity TeamSpeak exported"),
        }
    }
    Ok(found)
}

/// An exported identity: `id=` its name, `identity="<counter>V<key>"`, `nickname=`.
fn exported(text: &str) -> Option<Found> {
    let value = |wanted: &str| {
        text.lines().find_map(|line| {
            let (key, value) = line.split_once('=')?;
            (key.trim() == wanted).then(|| value.trim().trim_matches('"'))
        })
    };
    Some(Found {
        item: String::new(),
        name: value("id")
            .and_then(tidy)
            .or_else(|| value("nickname").and_then(tidy))
            .unwrap_or_default(),
        default: false,
        identity: read_key(value("identity")?)?,
    })
}

/// Reads `<counter>V<key>` with the key scrambled, as TeamSpeak writes it, or plain.
fn read_key(saved: &str) -> Option<Identity> {
    let saved = saved.trim();
    let (counter, key) = saved.split_once('V')?;
    unscramble(key)
        .and_then(|key| client::recover_identity(&format!("{counter}V{key}")))
        .or_else(|| client::recover_identity(saved))
}

/// Takes TeamSpeak's scrambling off a saved key. What is under it is the key as text.
fn unscramble(key: &str) -> Option<String> {
    let mut data = BASE64_STANDARD.decode(key).ok()?;
    let rest = data.get(20..)?;
    let end = rest.iter().position(|byte| *byte == 0);
    let hash = sha1::Sha1::digest(&rest[..end.unwrap_or(rest.len())]);
    for (byte, over) in data.iter_mut().zip(hash) {
        *byte ^= over;
    }
    for (byte, over) in data.iter_mut().take(100).zip(SCRAMBLE) {
        *byte ^= over;
    }
    String::from_utf8(data).ok()
}

fn tidy(name: &str) -> Option<String> {
    let name: String = name
        .chars()
        .filter(|c| !c.is_control())
        .take(NAME_CHARS)
        .collect();
    let name = name.trim();
    (!name.is_empty()).then(|| name.to_owned())
}

/// An identity's id: the digest its uid is made of, as hexadecimal.
fn id(identity: &Identity) -> String {
    use std::fmt::Write;
    let digest = sha1::Sha1::digest(identity.key().to_pub().to_ts().as_bytes());
    digest.iter().fold(String::new(), |mut id, byte| {
        let _ = write!(id, "{byte:02x}");
        id
    })
}

/// The file of the identity with this id. An id comes out of the settings file, which can hold
/// anything, so only the shape [`id`] gives is made into a path.
fn file(folder: &Path, id: &str) -> Option<PathBuf> {
    let valid = id.len() == 40
        && id
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'));
    valid.then(|| folder.join(format!("{id}.txt")))
}

fn read(path: &Path) -> Option<(Identity, String)> {
    let saved = fs::read_to_string(path).ok()?;
    let mut lines = saved.lines();
    let identity = client::recover_identity(lines.next()?.trim())?;
    let name = lines.next().and_then(tidy).unwrap_or_default();
    Some((identity, name))
}

/// Keeps what was found. An identity that is here already stays as it is, except that a higher
/// security level replaces a lower one.
pub fn keep(folder: &Path, found: Vec<Found>) -> Result<Imported> {
    let mut imported = Imported::default();
    for found in found {
        let id = id(&found.identity);
        if found.default && imported.usual.is_none() {
            imported.usual = Some(id.clone());
        }
        if !found.item.is_empty() {
            imported.items.insert(found.item, id.clone());
        }
        let path = file(folder, &id).context("An identity has no file name")?;
        let name = match read(&path) {
            Some((here, name)) => {
                if !imported.added.contains(&id) && !imported.known.contains(&id) {
                    imported.known.push(id);
                }
                if here.level() >= found.identity.level() {
                    continue;
                }
                name
            }
            None => {
                imported.added.push(id);
                found.name
            }
        };
        write(&path, &found.identity, &name)?;
    }
    if let ([only], []) | ([], [only]) = (&imported.added[..], &imported.known[..]) {
        imported.usual = Some(only.clone());
    }
    Ok(imported)
}

fn write(path: &Path, identity: &Identity, name: &str) -> Result<()> {
    let folder = path.parent().context("An identity has no folder")?;
    fs::create_dir_all(folder).context("Can't create the folder for identities")?;
    let temporary = path.with_extension(format!("{}.tmp", std::process::id()));
    let result = (|| -> std::io::Result<()> {
        let mut options = OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&temporary)?;
        writeln!(file, "{}\n{name}", client::encode_identity(identity))?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temporary, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result.context("Can't save an identity")
}

/// The identities kept here, by name.
pub fn list(folder: &Path) -> Vec<Kept> {
    let mut kept: Vec<Kept> = fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let named = name.strip_suffix(".txt")?;
            let path = file(folder, named)?;
            let Some((identity, name)) = read(&path).filter(|(identity, _)| id(identity) == named)
            else {
                tracing::warn!(id = named, "A kept identity can't be read");
                return None;
            };
            Some(Kept {
                id: named.to_owned(),
                name: if name.is_empty() {
                    "TeamSpeak".into()
                } else {
                    name
                },
                uid: identity.key().to_pub().get_uid(),
                level: identity.level(),
            })
        })
        .collect();
    kept.sort_by(|a, b| (a.name.to_lowercase(), &a.id).cmp(&(b.name.to_lowercase(), &b.id)));
    kept
}

/// The identity with this id, to connect with. One that is gone is an error: connecting with
/// another in its place would make you a stranger to the server.
pub fn load(folder: &Path, wanted: &str) -> Result<Identity> {
    file(folder, wanted)
        .and_then(|path| read(&path))
        .map(|(identity, _)| identity)
        .filter(|identity| id(identity) == wanted)
        .context("The identity's file is missing or damaged")
}

pub fn remove(folder: &Path, id: &str) -> Result<()> {
    let path = file(folder, id).context("There is no such identity")?;
    fs::remove_file(path).context("Can't remove the identity")
}

/// The names to choose from, each told apart: identities of the same name also get the start of
/// their uid.
pub fn names(kept: &[Kept]) -> Vec<String> {
    kept.iter()
        .map(|identity| {
            let twin = identity.name.eq_ignore_ascii_case(OWN)
                || kept
                    .iter()
                    .any(|other| other.id != identity.id && other.name == identity.name);
            if twin {
                let start: String = identity.uid.chars().take(6).collect();
                format!("{} ({start}…)", identity.name)
            } else {
                identity.name.clone()
            }
        })
        .collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use tsproto_types::crypto::EccKeyPrivP256;

    fn folder(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!(
            "flexspeak-identities-{name}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        folder
    }

    /// An identity made for a test, always the same one for a number. Its private key is short:
    /// it starts with a zero byte, which the library can't read back by itself.
    pub fn made(number: u8, counter: u64) -> Identity {
        let mut scalar = [number; 32];
        scalar[0] = 0;
        Identity::new(EccKeyPrivP256::from_short(&scalar).unwrap(), counter)
    }

    /// As TeamSpeak scrambles it, the other way round.
    pub fn scrambled(identity: &Identity) -> String {
        let mut data = identity.key().to_ts().into_bytes();
        for (byte, over) in data.iter_mut().take(100).zip(SCRAMBLE) {
            *byte ^= over;
        }
        let end = data[20..].iter().position(|byte| *byte == 0);
        let hash = sha1::Sha1::digest(&data[20..end.map_or(data.len(), |end| 20 + end)]);
        for (byte, over) in data.iter_mut().zip(hash) {
            *byte ^= over;
        }
        format!("{}V{}", identity.counter(), BASE64_STANDARD.encode(data))
    }

    pub fn found(name: &str, identity: Identity) -> Found {
        Found {
            item: String::new(),
            name: name.into(),
            default: false,
            identity,
        }
    }

    fn field(number: u64, value: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        for mut part in [number << 3 | 2, value.len() as u64] {
            while part > 0x7f {
                out.push(part as u8 | 0x80);
                part >>= 7;
            }
            out.push(part as u8);
        }
        out.extend_from_slice(value);
        out
    }

    /// A settings record; an empty name marks TeamSpeak's default here, which has a nickname.
    fn record_of(key: &str, name: &str, nickname: &str) -> Vec<u8> {
        record_with("record-id", key, name, nickname, name.trim().is_empty())
    }

    /// A settings record with TeamSpeak's ID of it.
    pub fn record_with(id: &str, key: &str, name: &str, nickname: &str, default: bool) -> Vec<u8> {
        let mut inner = field(KEY, key.as_bytes());
        inner.extend(field(NAME, name.as_bytes()));
        inner.extend(field(NICKNAME, nickname.as_bytes()));
        inner.extend([(DEFAULT << 3) as u8, u8::from(default)]);
        let mut item = field(ITEM_ID, id.as_bytes());
        item.extend(field(RECORD, &inner));
        item
    }

    fn database(path: &Path, items: &[Vec<u8>]) {
        let db = rusqlite::Connection::open(path).unwrap();
        db.execute_batch(
            "create table ProtobufItems (timestamp integer, key varchar, value varchar)",
        )
        .unwrap();
        for (n, item) in items.iter().enumerate() {
            db.execute(
                "insert into ProtobufItems values (0, ?1, ?2)",
                rusqlite::params![n.to_string(), item],
            )
            .unwrap();
        }
    }

    /// The library's own reading of a scrambled key is the reference; it fails on short keys,
    /// which is why it isn't used.
    #[test]
    fn the_scrambling_is_taken_off_as_the_library_takes_it_off() {
        let identity = Identity::create();
        let text = scrambled(&identity);
        let (_, key) = text.split_once('V').unwrap();
        if let Ok(theirs) = EccKeyPrivP256::from_ts_obfuscated(key) {
            assert_eq!(theirs.to_short(), identity.key().to_short());
        }
        let ours = read_key(&text).unwrap();
        assert_eq!(ours.key().to_short(), identity.key().to_short());
        assert_eq!(ours.counter(), identity.counter());
    }

    #[test]
    fn identities_come_over_from_teamspeak_with_their_name_key_and_level() {
        let root = folder("database");
        let path = root.join("settings.db");
        let (one, two) = (made(1, 7), made(2, 9000));
        database(
            &path,
            &[
                record_of(&scrambled(&one), "Work\u{7}", "Sam"),
                record_of(&scrambled(&two), "  ", "Sam at home"),
                // A key that was cut off, one that isn't its public half's, and other records.
                record_of("7Vabc", "Broken", ""),
                field(16, b"\x0a\x03abc"),
                vec![0xff, 0xff],
            ],
        );
        let before = fs::read(&path).unwrap();
        let found = from_databases(std::slice::from_ref(&path)).unwrap();
        assert_eq!(
            fs::read(&path).unwrap(),
            before,
            "TeamSpeak's file is only read"
        );
        let kept = root.join("kept");
        let imported = keep(&kept, found).unwrap();
        assert_eq!(imported.added.len(), 2);
        assert!(imported.known.is_empty());
        let list = list(&kept);
        assert_eq!(
            imported.usual.as_ref(),
            Some(&list[0].id),
            "TeamSpeak's default"
        );
        let names: Vec<_> = list.iter().map(|kept| kept.name.as_str()).collect();
        assert_eq!(names, ["Sam at home", "Work"]);
        assert_eq!(list[1].uid, one.key().to_pub().get_uid());
        assert_eq!(list[1].level, one.level());
        // Read back it is the same key and counter, short as the key is.
        let again = load(&kept, &list[1].id).unwrap();
        assert_eq!(again.key().to_short(), one.key().to_short());
        assert_eq!(again.counter(), 7);
        let _ = fs::remove_dir_all(root);
    }

    /// A bookmark names its identity by TeamSpeak's ID, which has to lead to ours, whether the
    /// identity is new here, was here before or is in both programs' settings.
    #[test]
    fn teamspeaks_ids_lead_to_the_identities_kept() {
        let root = folder("items");
        let path = root.join("settings.db");
        let (one, two) = (made(1, 7), made(2, 0));
        database(
            &path,
            &[
                record_with("usual-id", &scrambled(&one), "", "Sam", true),
                record_with("clan-id", &scrambled(&two), "Clan", "Sam [NVR]", false),
                record_with("again-id", &scrambled(&two), "Clan", "Sam [NVR]", false),
                record_with("broken-id", "7Vabc", "Broken", "", false),
            ],
        );
        let kept = root.join("kept");
        keep(&kept, vec![found("Work", two.clone())]).unwrap();
        for _ in 0..2 {
            let found = from_databases(std::slice::from_ref(&path)).unwrap();
            let items = keep(&kept, found).unwrap().items;
            let is = |identity: &Identity| Some(id(identity));
            assert_eq!(items.get("usual-id").cloned(), is(&one));
            assert_eq!(items.get("clan-id").cloned(), is(&two));
            assert_eq!(items.get("again-id").cloned(), is(&two));
            assert_eq!(items.len(), 3, "a key that can't be read leads nowhere");
        }
        // The one used where no other is chosen, without its key.
        let item = |id: &str, default| record_with(id, "secret", "", " Sam ", default);
        assert_eq!(
            usual(&item("usual-id", true)),
            Some(("usual-id".into(), Some("Sam".into())))
        );
        assert_eq!(usual(&item("usual-id", false)), None);
        assert_eq!(usual(&item("", true)), None);
        assert_eq!(usual(&field(16, b"\x0a\x03abc")), None);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn a_database_that_cant_be_read_only_matters_when_nothing_else_was_found() {
        let root = folder("two-databases");
        let (good, bad) = (root.join("good.db"), root.join("bad.db"));
        database(&good, &[record_of(&scrambled(&made(1, 0)), "Work", "")]);
        fs::write(&bad, b"not sqlite").unwrap();
        assert_eq!(from_databases(&[bad.clone(), good]).unwrap().len(), 1);
        assert!(from_databases(&[bad]).is_err());
        assert!(from_databases(&[]).unwrap().is_empty());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn an_exported_file_is_read_and_any_other_is_named_as_wrong() {
        let root = folder("exported");
        let one = made(3, 12);
        let path = root.join("Holiday.ini");
        let text = format!(
            "[Identity]\r\nid=\r\nidentity=\"{}\"\r\nnickname=\r\nphonetic_nickname=\r\n",
            scrambled(&one)
        );
        fs::write(&path, text).unwrap();
        let found = from_files(std::slice::from_ref(&path)).unwrap();
        assert_eq!(found[0].name, "Holiday");
        assert_eq!(found[0].identity.key().to_short(), one.key().to_short());
        let wrong = root.join("notes.txt");
        fs::write(&wrong, "identity=\"12Vsecretsecret\"").unwrap();
        let error = format!("{:#}", from_files(&[path, wrong]).err().unwrap());
        assert!(error.contains("notes.txt") && !error.contains("secret"));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn importing_again_adds_nothing_and_keeps_the_higher_level() {
        let root = folder("twice");
        let low = made(4, 0);
        let mut high = made(4, 0);
        high.upgrade_level(low.level() + 4);
        keep(&root, vec![found("Work", low.clone())]).unwrap();
        // Both TeamSpeak versions usually have the same ones.
        let both = vec![
            found("Other name", high.clone()),
            found("Work", low.clone()),
        ];
        let imported = keep(&root, both).unwrap();
        assert!(imported.added.is_empty());
        assert_eq!(imported.known.len(), 1);
        let kept = list(&root);
        assert_eq!(kept.len(), 1);
        assert_eq!(
            (kept[0].name.as_str(), kept[0].level),
            ("Work", high.level())
        );
        // One import with it twice counts it once.
        let _ = fs::remove_dir_all(&root);
        let both = vec![found("Work", low), found("Work", high)];
        let imported = keep(&root, both).unwrap();
        assert_eq!((imported.added.len(), imported.known.len()), (1, 0));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn an_identity_that_is_gone_damaged_or_swapped_is_an_error() {
        let root = folder("gone");
        let imported = keep(&root, vec![found("A", made(5, 0)), found("B", made(6, 0))]).unwrap();
        let [a, b] = &imported.added[..] else {
            panic!("{imported:?}")
        };
        let file = |id: &str| root.join(format!("{id}.txt"));
        assert!(load(&root, a).is_ok());
        // Another identity under this one's name isn't this one.
        fs::copy(file(b), file(a)).unwrap();
        assert!(load(&root, a).is_err());
        assert_eq!(list(&root).len(), 1);
        fs::write(file(b), "nothing").unwrap();
        assert!(load(&root, b).is_err());
        remove(&root, b).unwrap();
        assert!(load(&root, b).is_err());
        // The settings file can name anything; only an id is ever looked for.
        for id in ["", "../identity", "..", &"A".repeat(40), &"é".repeat(20)] {
            assert!(load(&root, id).is_err());
            assert!(remove(&root, id).is_err());
        }
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn identities_of_the_same_name_are_told_apart() {
        let kept = |id: &str, name: &str| Kept {
            id: id.into(),
            name: name.into(),
            uid: format!("{id}uidxyz"),
            level: 8,
        };
        assert_eq!(
            names(&[
                kept("a", "Work"),
                kept("b", "Default"),
                kept("c", "Default")
            ]),
            ["Work", "Default (buidxy…)", "Default (cuidxy…)"]
        );
    }

    /// Counts what this computer's TeamSpeak has, and prints nothing that is in it:
    /// `cargo test -p flexspeak identities::tests::on_this_computer -- --ignored --nocapture`.
    #[test]
    #[ignore = "reads this computer's TeamSpeak settings"]
    fn on_this_computer() {
        for path in databases() {
            let db = rusqlite::Connection::open_with_flags(
                &path,
                rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
            )
            .unwrap();
            let mut items = db.prepare("select value from ProtobufItems").unwrap();
            let records = items
                .query_map([], |row| {
                    Ok(row.get_ref(0)?.as_bytes().ok().map(<[u8]>::to_vec))
                })
                .unwrap()
                .flatten()
                .flatten()
                .filter(|item| {
                    fields(item).is_some_and(|fields| fields.iter().any(|(n, _)| *n == RECORD))
                })
                .count();
            let read = read_database(&path).unwrap();
            println!("{records} identity records, {} read", read.len());
            assert_eq!(records, read.len());
        }
    }
}
