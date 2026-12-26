//! What went wrong with a file, in words to show. The system's own come in the computer's
//! language, run long and end in a number.

use std::io;

/// Why a file couldn't be read or written, for the end of a sentence: "another program is using
/// it". The system's number for it goes to the log, where problem reports take it from
/// (`reports.rs`).
pub fn why(error: &io::Error) -> String {
    use io::ErrorKind as Kind;
    let (kind, code) = (error.kind(), error.raw_os_error());
    tracing::info!(?kind, code, "a file couldn't be read or written");
    // Windows has these without a kind: a file or a part of one that is taken, and one that its
    // virus scanner blocks or has taken away.
    match code {
        Some(32 | 33) if cfg!(windows) => return "another program is using it".into(),
        Some(225 | 226) if cfg!(windows) => return "your virus scanner blocks it".into(),
        _ => {}
    }
    match kind {
        Kind::NotFound => "it isn't there any more".into(),
        Kind::PermissionDenied => "this computer doesn't allow it".into(),
        Kind::StorageFull | Kind::QuotaExceeded => "the disk is full".into(),
        // Rare enough to stay as they are, without the number.
        _ => {
            let words = error.to_string();
            let words = words.split(" (os error").next().unwrap_or(&words);
            words.trim_end_matches('.').to_owned()
        }
    }
}

/// What didn't work, as our own code calls it, and why, as a sentence for the window: "Can't read
/// mail.pst: it isn't there any more." What else a system or a library says about it goes to the
/// log.
pub fn sentence(error: &anyhow::Error) -> String {
    tracing::info!(error = format!("{error:#}"), "said in other words");
    let tried = error.to_string();
    let tried = tried.trim_end_matches('.');
    match error.chain().find_map(reason) {
        Some(why) => format!("{tried}: {why}."),
        None => format!("{tried}."),
    }
}

/// Why, if this is one of the errors we have words for.
fn reason(cause: &(dyn std::error::Error + 'static)) -> Option<String> {
    use rusqlite::ErrorCode as Code;
    if let Some(error) = cause.downcast_ref() {
        return Some(why(error));
    }
    let error = cause.downcast_ref::<rusqlite::Error>()?;
    let why = match error.sqlite_error_code()? {
        Code::DatabaseBusy | Code::DatabaseLocked => "another program is using it",
        Code::DatabaseCorrupt | Code::NotADatabase => "it is damaged",
        Code::DiskFull => "the disk is full",
        Code::PermissionDenied | Code::ReadOnly => "this computer doesn't allow it",
        _ => return None,
    };
    Some(why.into())
}

/// The same for an error with more said around it: the file's part of it, or all of it where no
/// file is to blame. What was said around it goes to the log.
pub fn why_any(error: &anyhow::Error) -> String {
    match error.chain().find_map(|cause| cause.downcast_ref()) {
        Some(cause) => {
            tracing::info!(error = format!("{error:#}"), "said in other words");
            why(cause)
        }
        None => format!("{error:#}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Context;

    #[test]
    fn a_file_error_is_said_without_the_systems_own_words() {
        let missing = std::fs::read("a file that isn't there").unwrap_err();
        assert_eq!(why(&missing), "it isn't there any more");
        let around = Err::<(), _>(missing).context("Cannot save settings.json");
        assert_eq!(why_any(&around.unwrap_err()), "it isn't there any more");
        assert_eq!(why(&io::ErrorKind::StorageFull.into()), "the disk is full");
        #[cfg(windows)]
        assert_eq!(
            why(&io::Error::from_raw_os_error(32)),
            "another program is using it"
        );
        #[cfg(windows)]
        assert_eq!(
            why(&io::Error::from_raw_os_error(225)),
            "your virus scanner blocks it"
        );
        // One nobody has thought of keeps its words.
        let odd = io::Error::from_raw_os_error(if cfg!(windows) { 1117 } else { 5 });
        let words = why(&odd);
        assert!(!words.is_empty() && !words.contains("os error") && !words.ends_with('.'));
        assert_eq!(why_any(&anyhow::anyhow!("Enter a name")), "Enter a name");
    }

    #[test]
    fn a_sentence_is_ours_and_ends_in_the_reason() {
        let missing = std::fs::read("a file that isn't there").unwrap_err();
        let error = Err::<(), _>(missing).context("Can't read mail.pst");
        assert_eq!(
            sentence(&error.unwrap_err()),
            "Can't read mail.pst: it isn't there any more."
        );
        assert_eq!(sentence(&anyhow::anyhow!("Not a list.")), "Not a list.");
        // What a database says is as good as nothing to most.
        let path = std::env::temp_dir().join(format!("flexspeak-words-{}.db", std::process::id()));
        std::fs::write(&path, "not a database, whatever its name says").unwrap();
        let error = rusqlite::Connection::open(&path)
            .and_then(|db| db.query_row("pragma user_version", [], |row| row.get::<_, i64>(0)))
            .context("Can't read it")
            .unwrap_err();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(sentence(&error), "Can't read it: it is damaged.");
        let error = rusqlite::Connection::open_in_memory()
            .and_then(|db| db.query_row("select * from nothing", [], |row| row.get::<_, i64>(0)))
            .context("Can't read it")
            .unwrap_err();
        assert_eq!(sentence(&error), "Can't read it.");
    }
}
