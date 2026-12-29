//! What is in a zip, read off its end without the rest of it.

use super::fetching::read;
use super::{Body, Failure, Grant, ZIP_DIRECTORY, ZIP_LISTED, ZIP_TAIL};

/// A zip's list of files, read from its central directory at the end of the file.
pub(super) async fn zip(client: &reqwest::Client, grant: &Grant) -> Result<Body, Failure> {
    let tail = ZIP_TAIL.min(grant.size);
    let (partial, bytes) = read(client, grant, Some(format!("bytes=-{tail}")), tail).await?;
    // The whole file came instead of its end: only a small zip's is the end too.
    if !partial && (bytes.len() as u64) < grant.size {
        return Ok(Body::None);
    }
    let Some(end) = zip_end(&bytes, grant.size) else {
        return Ok(Body::None);
    };
    if end.size == 0 {
        return Ok(Body::Zip {
            files: Vec::new(),
            count: 0,
        });
    }
    let tail_start = grant.size - bytes.len() as u64;
    let directory = if end.offset >= tail_start {
        let from = (end.offset - tail_start) as usize;
        bytes
            .get(from..from + end.size as usize)
            .map(<[u8]>::to_vec)
    } else {
        let length = end.size.min(ZIP_DIRECTORY);
        let range = format!("bytes={}-{}", end.offset, end.offset + length - 1);
        Some(read(client, grant, Some(range), length).await?.1)
    };
    Ok(match directory {
        Some(directory) => {
            let (files, count) = zip_files(&directory, end.entries);
            // Past what was read only the count is known, which takes in the few folders too.
            let count = if end.size > directory.len() as u64 {
                count.max(usize::try_from(end.entries).unwrap_or(usize::MAX))
            } else {
                count
            };
            Body::Zip { files, count }
        }
        None => Body::None,
    })
}

/// Where a zip's central directory is, and how many entries it holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct ZipEnd {
    pub(super) offset: u64,
    pub(super) size: u64,
    pub(super) entries: u64,
}

fn u16_at(bytes: &[u8], at: usize) -> Option<u64> {
    Some(u64::from(u16::from_le_bytes(
        bytes.get(at..at.checked_add(2)?)?.try_into().ok()?,
    )))
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u64> {
    Some(u64::from(u32::from_le_bytes(
        bytes.get(at..at.checked_add(4)?)?.try_into().ok()?,
    )))
}

fn u64_at(bytes: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(
        bytes.get(at..at.checked_add(8)?)?.try_into().ok()?,
    ))
}

/// Finds the end-of-central-directory record in a zip's last bytes (`tail`, of a file `size`
/// bytes long), following it to the ZIP64 record when the zip needs one.
pub(super) fn zip_end(tail: &[u8], size: u64) -> Option<ZipEnd> {
    let at = (0..tail.len().saturating_sub(21))
        .rev()
        .find(|&at| tail[at..].starts_with(&[0x50, 0x4b, 0x05, 0x06]))?;
    let mut end = ZipEnd {
        entries: u16_at(tail, at + 10)?,
        size: u32_at(tail, at + 12)?,
        offset: u32_at(tail, at + 16)?,
    };
    if end.entries == 0xffff || end.size == 0xffff_ffff || end.offset == 0xffff_ffff {
        // The ZIP64 locator sits just before the record and says where the ZIP64 record is.
        let locator = at.checked_sub(20)?;
        if !tail[locator..].starts_with(&[0x50, 0x4b, 0x06, 0x07]) {
            return None;
        }
        let record = u64_at(tail, locator + 8)?;
        let tail_start = size.checked_sub(tail.len() as u64)?;
        let record = usize::try_from(record.checked_sub(tail_start)?).ok()?;
        if !tail.get(record..)?.starts_with(&[0x50, 0x4b, 0x06, 0x06]) {
            return None;
        }
        end = ZipEnd {
            entries: u64_at(tail, record + 32)?,
            size: u64_at(tail, record + 40)?,
            offset: u64_at(tail, record + 48)?,
        };
    }
    (end.offset.checked_add(end.size)? <= size).then_some(end)
}

/// The files a central directory lists, folders left out: the first [`ZIP_LISTED`] with their
/// sizes, and how many files there are.
pub(super) fn zip_files(directory: &[u8], entries: u64) -> (Vec<(String, u64)>, usize) {
    let mut files = Vec::new();
    let mut count = 0;
    let mut at = 0usize;
    for _ in 0..entries {
        if !directory
            .get(at..)
            .is_some_and(|rest| rest.starts_with(&[0x50, 0x4b, 0x01, 0x02]))
        {
            break;
        }
        let (Some(mut size), Some(name_len), Some(extra_len), Some(comment_len)) = (
            u32_at(directory, at + 24),
            u16_at(directory, at + 28),
            u16_at(directory, at + 30),
            u16_at(directory, at + 32),
        ) else {
            break;
        };
        let name_at = at + 46;
        let Some(name) = directory.get(name_at..name_at + name_len as usize) else {
            break;
        };
        // A size too big for 32 bits is in the ZIP64 extra field, first in it.
        if size == 0xffff_ffff {
            let extra = name_at + name_len as usize;
            let mut field = extra;
            while field + 4 <= extra + extra_len as usize {
                let (Some(id), Some(length)) =
                    (u16_at(directory, field), u16_at(directory, field + 2))
                else {
                    break;
                };
                if id == 1 {
                    size = u64_at(directory, field + 4).unwrap_or(size);
                    break;
                }
                field += 4 + length as usize;
            }
        }
        let name = String::from_utf8_lossy(name);
        if !name.ends_with('/') {
            count += 1;
            if files.len() < ZIP_LISTED {
                files.push((name.into_owned(), size));
            }
        }
        at = name_at + (name_len + extra_len + comment_len) as usize;
    }
    (files, count)
}
