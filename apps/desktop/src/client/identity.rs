//! The identity file: made, read, recovered from TeamSpeak's own form and written.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;

use anyhow::{Context, Result};
use tsclientlib::Identity;
use tsproto_types::crypto::EccKeyPrivP256;

/// An identity on its way to a connection. It is a private key, which `Debug` leaves out.
pub struct NewIdentity(pub Identity);

impl std::fmt::Debug for NewIdentity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("NewIdentity")
    }
}

pub fn identity_path() -> Result<PathBuf> {
    let dirs = directories::ProjectDirs::from("io", "Venator", "TeamSpeakNative")
        .context("There is no folder to keep your identity in")?;
    Ok(dirs.data_local_dir().join("identity.txt"))
}

/// One identity file: two connections starting together must not race to create it.
static IDENTITY_FILE: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub(crate) fn load_identity() -> Result<Identity> {
    const UNREAD: &str = "Can't read your identity";
    const UNSAVED: &str = "Can't save your identity";
    let _guard = IDENTITY_FILE.lock().unwrap();
    let path = identity_path()?;
    match fs::read_to_string(&path) {
        Ok(value) => return parse_identity(&value),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error).context(UNREAD),
    }
    fs::create_dir_all(path.parent().context(UNSAVED)?).context(UNSAVED)?;
    let identity = new_identity();
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    match options.open(&path) {
        Ok(mut file) => {
            write!(file, "{}", encode_identity(&identity)).context(UNSAVED)?;
            file.sync_all().context(UNSAVED)?;
            Ok(identity)
        }
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            parse_identity(&fs::read_to_string(&path).context(UNREAD)?)
        }
        Err(error) => Err(error).context(UNSAVED),
    }
}

/// The saved form: the hash cash counter, `V`, and the key as TeamSpeak's base64 DER.
pub(crate) fn encode_identity(identity: &Identity) -> String {
    format!("{}V{}", identity.counter(), identity.key().to_ts())
}

/// A new identity whose saved form loads again. tsproto-types writes the private key as a
/// DER integer, which drops leading zero bytes, and then refuses to read anything shorter
/// than 32 bytes, so about one random key in 256 could never be loaded back.
pub(super) fn new_identity() -> Identity {
    loop {
        let identity = Identity::create();
        if Identity::new_from_ts_str(&encode_identity(&identity)).is_ok() {
            return identity;
        }
    }
}

pub(super) fn parse_identity(saved: &str) -> Result<Identity> {
    let saved = saved.trim();
    match Identity::new_from_ts_str(saved) {
        Ok(identity) => Ok(identity),
        // Identities saved before `new_identity` took care: the same key, read by hand.
        Err(error) => recover_identity(saved).ok_or(error).context(
            "identity.txt in Flexspeak's data folder is damaged. Move it away, and Flexspeak \
                 makes a new identity",
        ),
    }
}

/// Reads a saved identity whose private key lost its leading zero bytes. The key is
/// libtomcrypt's DER `SEQUENCE { BIT STRING flags, INTEGER 32, INTEGER x, INTEGER y,
/// INTEGER private }`, or TS3AudioBot's `{ BIT STRING, INTEGER 32, INTEGER private }`.
pub(crate) fn recover_identity(saved: &str) -> Option<Identity> {
    use base64::prelude::*;
    let (counter, key) = saved.split_once('V')?;
    let counter = counter.parse().ok()?;
    let der = BASE64_STANDARD.decode(key).ok()?;
    let (0x30, mut body, []) = der_element(&der)? else {
        return None;
    };
    let mut elements = Vec::new();
    while !body.is_empty() {
        let (tag, content, rest) = der_element(body)?;
        elements.push((tag, content));
        body = rest;
    }
    // A bit string starts with its count of unused bits; the first bit marks a private key.
    let (0x03, [unused, flags, ..]) = *elements.first()? else {
        return None;
    };
    if flags & 0x80 == 0 {
        return None;
    }
    let (index, has_public) = match unused {
        7 => (4, true),
        6 => (2, false),
        _ => return None,
    };
    let (0x02, scalar) = *elements.get(index)? else {
        return None;
    };
    if scalar.first()? & 0x80 != 0 {
        return None;
    }
    let scalar = &scalar[scalar.iter().position(|byte| *byte != 0)?..];
    let mut short = [0; 32];
    short
        .get_mut(32usize.checked_sub(scalar.len())?..)?
        .copy_from_slice(scalar);
    let key = EccKeyPrivP256::from_short(&short).ok()?;
    // The public key saved next to it must be this key's, so the user keeps their identity.
    if has_public && key.to_tomcrypt() != der {
        return None;
    }
    Some(Identity::new(key, counter))
}

/// Splits one DER element off the front: its tag, its content and what follows.
fn der_element(data: &[u8]) -> Option<(u8, &[u8], &[u8])> {
    let (&tag, rest) = data.split_first()?;
    let (&first, mut rest) = rest.split_first()?;
    let mut length = usize::from(first);
    if first >= 0x80 {
        let count = usize::from(first & 0x7f);
        if count == 0 || count > 2 {
            return None;
        }
        let bytes = rest.get(..count)?;
        length = bytes
            .iter()
            .fold(0, |sum, byte| sum << 8 | usize::from(*byte));
        rest = &rest[count..];
    }
    let content = rest.get(..length)?;
    Some((tag, content, &rest[length..]))
}
