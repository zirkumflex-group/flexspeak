//! Why a connection didn't come about, in words.

use super::activity::{By, Cause};

/// Why a connection ended, as one plain sentence for the notice. The library's own words stay
/// in the error chain beneath it, for the Error Log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    HostNotFound,
    TimedOut,
    /// The server password was missing or wrong.
    Password,
    Full,
    /// The server lets an identity connect only so often at the same time.
    IdentityInUse,
    /// Kicked from the server.
    Kicked(By),
    /// Banned just now, or before you came: then nothing says by whom.
    Banned(By),
    /// Anything else, in words of ours. The library's stay in the log.
    Other(&'static str),
}

/// [`Refusal::IdentityInUse`] with an identity brought over from TeamSpeak.
pub const IDENTITY_ELSEWHERE: &str = "This server has your identity connected already: in \
     TeamSpeak, or from an earlier connection that hasn't ended there yet. Disconnect in \
     TeamSpeak, or try again in half a minute.";

impl Refusal {
    /// What the notice says, with who sent you away and why.
    pub fn sentence(&self) -> String {
        let said = match self {
            Self::Kicked(by) if by.name.is_empty() => {
                format!("You were kicked from the server{}", by.words())
            }
            Self::Kicked(by) => format!("You were kicked{}", by.words()),
            Self::Banned(by) if *by == By::default() => return self.plain().to_owned(),
            Self::Banned(by) if by.name.is_empty() => {
                format!("You were banned from this server{}", by.words())
            }
            Self::Banned(by) => format!("You were banned{}", by.words()),
            Self::Other(said) => (*said).to_owned(),
            _ => return self.plain().to_owned(),
        };
        if said.ends_with(['.', '!', '?', '…']) {
            said
        } else {
            said + "."
        }
    }

    /// The same without anything a person typed, as the log has it.
    fn plain(&self) -> &'static str {
        match self {
            Self::HostNotFound => {
                "The server's address wasn't found. Check its spelling, or enter an IP address."
            }
            Self::TimedOut => {
                "The server didn't answer. Check the address and port, or try again later."
            }
            Self::Password => "The server password is wrong.",
            Self::Full => "The server is full. Try again when someone leaves.",
            Self::IdentityInUse => {
                "This server has you connected already. An earlier connection may not have ended \
                 there yet: try again in half a minute."
            }
            Self::Kicked(_) => "You were kicked from the server.",
            Self::Banned(_) => "You are banned from this server.",
            Self::Other(said) => said,
        }
    }

    /// The server sent you away on purpose, so connecting straight back isn't offered.
    pub fn deliberate(&self) -> bool {
        matches!(self, Self::Kicked(_) | Self::Banned(_))
    }

    /// Reads the cause out of what the library reported; `None` for one without advice of its
    /// own.
    fn of(error: &tsclientlib::Error) -> Option<Self> {
        use tsclientlib::{Error, TsError};
        Some(match error {
            Error::ConnectFailed { errors, .. } if errors.is_empty() => Self::HostNotFound,
            Error::ConnectFailed { errors, .. } => return errors.iter().find_map(Self::of),
            Error::ResolveAddress(_) => Self::HostNotFound,
            Error::InitserverTimeout => Self::TimedOut,
            Error::ConnectTs(TsError::ServerInvalidPassword) => Self::Password,
            Error::ConnectTs(TsError::ServerMaxclientsReached) => Self::Full,
            Error::ConnectTs(TsError::ClientTooManyClonesConnected) => Self::IdentityInUse,
            Error::ConnectTs(TsError::ConnectFailedBanned | TsError::BanFlooding) => {
                Self::Banned(By::default())
            }
            other => {
                let text = other.to_string().to_lowercase();
                if text.contains("timeout") || text.contains("timed out") {
                    Self::TimedOut
                } else {
                    return None;
                }
            }
        })
    }
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.plain())
    }
}

/// Why a server that answered wouldn't have you, where more can be said than that.
pub(super) fn turned_away(error: &tsclientlib::Error) -> Option<&'static str> {
    use tsclientlib::{Error, TsError};
    let answer = match error {
        Error::ConnectTs(answer) => answer,
        Error::ConnectFailed { errors, .. } => return errors.iter().find_map(turned_away),
        _ => return None,
    };
    Some(match answer {
        TsError::ClientNicknameInuse => {
            "Somebody there is already called what you are. Change your nickname, then connect again"
        }
        TsError::ClientCouldNotValidateIdentity => "The server doesn't accept your identity",
        TsError::ClientVersionOutdated => "The server asks for a newer TeamSpeak app",
        TsError::ClientLoginNotPermitted
        | TsError::PermissionsClientInsufficient
        | TsError::Permissions => "You don't have permission to be on this server",
        _ => return None,
    })
}

/// What the library's error means, with the library's own words for the log behind it.
pub(super) fn connection_error(error: tsclientlib::Error) -> anyhow::Error {
    use tsclientlib::Error;
    let refusal = Refusal::of(&error).unwrap_or_else(|| {
        Refusal::Other(match &error {
            Error::ConnectionFailed(_)
            | Error::ConnectionGone
            | Error::NotConnected
            | Error::SendPacket(_) => "The connection broke off",
            Error::IdentityLevel(_)
            | Error::IdentityLevelCorrupted { .. }
            | Error::IdentityLevelIncreaseFailedThread => {
                "The server asks for an identity with a higher security level"
            }
            // An attempt that failed, as the strip says it while another one follows.
            attempt => {
                turned_away(attempt).unwrap_or_else(|| Cause::of_attempt(attempt).sentence())
            }
        })
    });
    anyhow::Error::from(error).context(refusal)
}
