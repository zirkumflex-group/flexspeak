//! What a release writes into the finished program: its build number, and the notes of the builds
//! `CHANGELOG.md` doesn't have yet.
//!
//! Neither is known while a pull request's checks run, and that is when the release is compiled
//! (docs/releases.md). So the program carries an empty space, and `stamp()` in
//! `scripts/release.py` fills it in once the change is on `main`: a mark to find it by, how many
//! bytes follow, then the build number on a line of its own and the notes under it. A build made
//! by hand keeps it empty, and has no number.

use std::sync::LazyLock;

/// How long the mark at the start is.
const MARK: usize = 32;
/// The whole space, the mark included. `scripts/release.py` leaves out the oldest notes when they
/// no longer fit; moving some into `CHANGELOG.md` makes room.
const ROOM: usize = 256 * 1024;

/// The mark is written out only here: `release.py` refuses a program that has it twice.
#[used]
static SPACE: [u8; ROOM] = {
    let mark: &[u8; MARK] = b"flexspeak release stamp, v1 ->\0\0";
    let mut space = [0; ROOM];
    let mut at = 0;
    while at < MARK {
        space[at] = mark[at];
        at += 1;
    }
    space
};

static STAMP: LazyLock<Option<(&'static str, &'static str)>> = LazyLock::new(|| {
    // The compiler knows what the space holds as it compiles, and could work out today that it is
    // empty. It can't look behind an address that comes from a volatile read.
    let space: *const [u8; ROOM] = &raw const SPACE;
    // SAFETY: the pointer read is the local above, which points to a static.
    let space: &'static [u8; ROOM] = unsafe { &*std::ptr::read_volatile(&raw const space) };
    read(space)
});

/// The build number and the notes in a space, or nothing in an empty one.
fn read(space: &[u8]) -> Option<(&str, &str)> {
    let (length, text) = space.get(MARK..)?.split_first_chunk::<4>()?;
    let text = text.get(..u32::from_le_bytes(*length) as usize)?;
    let (number, notes) = std::str::from_utf8(text).ok()?.split_once('\n')?;
    Some((number, notes))
}

/// This build's number, or nothing in one made by hand.
pub fn build() -> Option<&'static str> {
    STAMP.map(|(number, _)| number)
}

/// The notes of this build and of those before it that `CHANGELOG.md` doesn't have, written the
/// way that file is.
pub fn changelog() -> &'static str {
    STAMP.map_or("", |(_, notes)| notes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn space(text: &str) -> Vec<u8> {
        let mut space = SPACE.to_vec();
        space[MARK..MARK + 4].copy_from_slice(&(text.len() as u32).to_le_bytes());
        space[MARK + 4..MARK + 4 + text.len()].copy_from_slice(text.as_bytes());
        space
    }

    #[test]
    fn a_build_made_by_hand_has_no_number() {
        assert_eq!(read(&SPACE), None);
        assert_eq!(build(), None);
        assert_eq!(changelog(), "");
    }

    #[test]
    fn a_release_reads_its_number_and_its_notes() {
        let notes = "# v0.1.0-build.180 · 2026-12-25\n\n## New\n\n- Größer\n\n";
        let stamped = space(&format!("180\n{notes}"));
        assert_eq!(read(&stamped), Some(("180", notes)));
        assert_eq!(read(&space("180\n")), Some(("180", "")));
    }

    #[test]
    fn a_broken_stamp_is_no_stamp() {
        assert_eq!(read(b"short"), None);
        let mut endless = space("180\n");
        endless[MARK..MARK + 4].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(read(&endless), None);
        assert_eq!(read(&space("180")), None);
    }
}
