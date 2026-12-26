use crate::settings::DefaultChannel;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Username,
    Server,
    /// Only where the system still has to be asked for something.
    Permissions,
    Devices,
    Chat,
    Hotkeys,
    /// Signing in to the backend, or skipping it. Setup is saved before it, so leaving here
    /// either way only closes setup. Builds without a backend never show it.
    Account,
}

impl Step {
    /// Every step there is, in order. A setup has those of them it has a use for
    /// (`App::setup_steps`).
    pub const ALL: [Self; 7] = [
        Self::Username,
        Self::Server,
        Self::Permissions,
        Self::Devices,
        Self::Chat,
        Self::Hotkeys,
        Self::Account,
    ];

    /// The step's name in the row of steps.
    pub fn label(self) -> &'static str {
        match self {
            Self::Username => "Nickname",
            Self::Server => "Server",
            Self::Permissions => "Permissions",
            Self::Devices => "Audio",
            Self::Chat => "Chat",
            Self::Hotkeys => "Shortcuts",
            Self::Account => "Account",
        }
    }
    /// What the step asks, over its fields.
    pub fn title(self) -> &'static str {
        match self {
            Self::Username => "What should people call you?",
            Self::Server => "Which server do you use?",
            Self::Permissions => "What may Flexspeak use?",
            Self::Devices => "What do you talk and listen with?",
            Self::Chat => "How should chat look?",
            Self::Hotkeys => "Which keys mute and deafen you?",
            Self::Account => "Do you want an account?",
        }
    }
    /// The step after this one among `steps`.
    pub fn next(self, steps: &[Self]) -> Option<Self> {
        let mut after = steps.iter().skip_while(|step| **step != self);
        after.nth(1).copied()
    }
    /// The one before it.
    pub fn previous(self, steps: &[Self]) -> Option<Self> {
        let before = steps.iter().take_while(|step| **step != self);
        before.last().copied()
    }
    pub fn validate(self, nickname: &str, address: &str) -> Result<(), &'static str> {
        match self {
            Self::Username => nickname_problem(nickname).map_or(Ok(()), Err),
            Self::Server if address.trim().is_empty() => {
                Err("Enter the server you want to connect to.")
            }
            Self::Server => normalize_address(address).map(drop),
            _ => Ok(()),
        }
    }
}

/// The fewest and most characters a TeamSpeak server accepts in a nickname.
pub const NICKNAME_LENGTH: std::ops::RangeInclusive<usize> = 3..=30;

/// What is wrong with a nickname, if anything, in a sentence for under its field.
pub fn nickname_problem(nickname: &str) -> Option<&'static str> {
    let length = nickname.trim().chars().count();
    if length == 0 {
        Some("Enter a nickname.")
    } else if length < *NICKNAME_LENGTH.start() {
        Some("A nickname needs at least 3 characters.")
    } else if length > *NICKNAME_LENGTH.end() {
        Some("A nickname can have at most 30 characters.")
    } else {
        None
    }
}

/// TeamSpeak's usual voice port, left off saved addresses.
const DEFAULT_PORT: u16 = 9987;

/// What two spellings of one server's address have in common, to compare them by.
pub fn address_key(address: &str) -> String {
    normalize_address(address).unwrap_or_else(|_| address.trim().to_lowercase())
}

/// Whether two addresses lead to the same computer, whatever their ports.
pub fn same_host(one: &str, other: &str) -> bool {
    let host = |address: &str| {
        let address = address_key(address);
        match address.rsplit_once(':') {
            // A bare IPv6 address has colons of its own.
            Some((host, _)) if !host.contains(':') || host.ends_with(']') => host.to_owned(),
            _ => address,
        }
    };
    host(one) == host(other)
}

/// How an invitation to a TeamSpeak server starts.
const LINK: &str = "ts3server://";

/// What an invitation to a server says, as TeamSpeak writes them:
/// `ts3server://host?port=9988&password=…&nickname=…&cid=7&channel=Lobby`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Link {
    /// As addresses are saved, with the port.
    pub address: String,
    pub password: String,
    /// Empty when there is none, or none a server would take.
    pub nickname: String,
    /// The channel to arrive in. A server is told that by the channel's ID, so one the link has
    /// only the name of is left out.
    pub channel: Option<DefaultChannel>,
}

/// Reads an invitation, unless this isn't one or it leads nowhere.
pub fn link(text: &str) -> Option<Link> {
    let (_, says) = split_link(text)?;
    let said = |name: &str| {
        let text = crate::chat::unescape(value(says, name)?);
        let text: String = text.chars().filter(|c| !c.is_control()).collect();
        Some(text).filter(|text| !text.trim().is_empty())
    };
    let id = said("cid").and_then(|id| id.trim().parse().ok());
    Some(Link {
        address: normalize_address(text).ok()?,
        password: said("password").unwrap_or_default(),
        nickname: said("nickname")
            .map(|name| name.trim().to_owned())
            .filter(|name| nickname_problem(name).is_none())
            .unwrap_or_default(),
        channel: id.filter(|id| *id != 0).map(|id| DefaultChannel {
            id,
            name: said("channel").unwrap_or_else(|| format!("Channel {id}")),
        }),
    })
}

/// An invitation's host, and what it says after the question mark.
fn split_link(text: &str) -> Option<(&str, &str)> {
    let text = text.trim();
    let scheme = text.get(..LINK.len())?;
    let rest = &text[LINK.len()..];
    let (host, says) = rest.split_once('?').unwrap_or((rest, ""));
    scheme
        .eq_ignore_ascii_case(LINK)
        .then_some((host.trim_end_matches('/'), says))
}

/// One of the `name=value` pairs after an invitation's question mark.
fn value<'a>(says: &'a str, wanted: &str) -> Option<&'a str> {
    says.split('&')
        .filter_map(|pair| pair.split_once('='))
        .find(|(name, value)| name.eq_ignore_ascii_case(wanted) && !value.is_empty())
        .map(|(_, value)| value)
}

/// Whether an edit put several characters into a field at once, as pasting does and typing
/// doesn't.
pub fn pasted(before: &str, after: &str) -> bool {
    let same = |(a, b): &(char, char)| a == b;
    let start = before.chars().zip(after.chars()).take_while(same).count();
    let end = before.chars().rev().zip(after.chars().rev());
    let end = end.take_while(same).count();
    let (before, after) = (before.chars().count(), after.chars().count());
    after - (start + end).min(before).min(after) > 1
}

/// A server address as it is saved: trimmed, without a `ts3server://` link around it, the host
/// in lower case and the default port left off, so the same server is always written the same.
pub fn normalize_address(address: &str) -> Result<String, &'static str> {
    let (rest, says) = split_link(address).unwrap_or((address.trim(), ""));
    let port = value(says, "port").map(str::to_owned);
    if rest.is_empty() {
        return Err("Enter the server's address.");
    }
    if rest.chars().any(char::is_whitespace) {
        return Err("A server address can't contain spaces.");
    }
    // `[v6]:port`, `host:port`, or a bare IPv6 address, which has colons of its own.
    let (host, inline_port) = if let Some(bracketed) = rest.strip_prefix('[') {
        let (host, after) = bracketed
            .split_once(']')
            .ok_or("This address is missing its closing bracket.")?;
        (format!("[{host}]"), after.strip_prefix(':'))
    } else if rest.matches(':').count() == 1 {
        let (host, port) = rest.split_once(':').unwrap();
        (host.to_owned(), Some(port))
    } else {
        (rest.to_owned(), None)
    };
    if host.is_empty() || host == "[]" {
        return Err("Enter the server's address.");
    }
    let port = match inline_port.map(str::to_owned).or(port) {
        None => None,
        Some(port) => match port.parse::<u16>() {
            Ok(0) | Err(_) => return Err("The port must be a number from 1 to 65535."),
            Ok(port) => Some(port),
        },
    };
    let host = host.to_lowercase();
    Ok(match port {
        Some(port) if port != DEFAULT_PORT => format!("{host}:{port}"),
        _ => host,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn setup_requires_identity_and_server_and_visits_every_step_in_order() {
        let mut step = Step::Username;
        assert!(step.validate("   ", "server").is_err());
        assert!(step.previous(&Step::ALL).is_none());
        for expected in Step::ALL.iter().skip(1) {
            let next = step.next(&Step::ALL).unwrap();
            assert_eq!(next, *expected);
            assert_eq!(next.previous(&Step::ALL), Some(step));
            step = next;
        }
        assert!(step.next(&Step::ALL).is_none());
        // A setup without a step goes past it both ways.
        let fewer = [Step::Username, Step::Server, Step::Devices];
        assert_eq!(Step::Server.next(&fewer), Some(Step::Devices));
        assert_eq!(Step::Devices.previous(&fewer), Some(Step::Server));
        assert_eq!(Step::Devices.next(&fewer), None);
        assert!(Step::Server.validate("Alex", "").is_err());
        assert!(Step::Server.validate("Alex", "voice.example:9987").is_ok());
        assert!(Step::Server.validate("Alex", "voice.example:port").is_err());
    }

    #[test]
    fn nicknames_are_checked_against_what_servers_accept() {
        assert!(Step::Username.validate("Al", "").is_err());
        assert!(Step::Username.validate("  Alex  ", "").is_ok());
        assert_eq!(nickname_problem(""), Some("Enter a nickname."));
        assert!(nickname_problem(&"x".repeat(30)).is_none());
        assert!(nickname_problem(&"x".repeat(31)).is_some());
        // Characters, not bytes.
        assert!(nickname_problem("Zoë").is_none());
    }

    #[test]
    fn an_invitation_is_read_whole() {
        let read = |text: &str| link(text).unwrap();
        assert_eq!(
            read(
                "ts3server://Voice.Example.org?port=9988&password=a%20b%26c+d&nickname=Zo%C3%AB\
                 &cid=7&channel=Lobby%2FQuiet&token=secret"
            ),
            Link {
                address: "voice.example.org:9988".into(),
                password: "a b&c+d".into(),
                nickname: "Zoë".into(),
                channel: Some(DefaultChannel {
                    id: 7,
                    name: "Lobby/Quiet".into(),
                }),
            }
        );
        let address = |address: &str| Link {
            address: address.into(),
            ..Link::default()
        };
        // Whatever it lacks or can't be used is left empty.
        assert_eq!(
            read(" ts3server://voice.example "),
            address("voice.example")
        );
        assert_eq!(
            read("TS3Server://voice.example:1234/?password=&nickname=Al&channel=Lobby&cid=x"),
            address("voice.example:1234")
        );
        assert_eq!(
            read("ts3server://voice.example?Port=1").address,
            "voice.example:1"
        );
        assert_eq!(
            read("ts3server://voice.example?port=").address,
            "voice.example"
        );
        assert_eq!(
            read("ts3server://a?cid=7").channel.unwrap().name,
            "Channel 7"
        );
        assert_eq!(read("ts3server://a?password=x%0Ay").password, "xy");
        for no in [
            "voice.example",
            "https://voice.example?password=x",
            "ts3server://",
            "ts3server://?port=1",
            "ts3server://voice.example?port=99999",
            "",
            "ünïcödë link",
        ] {
            assert_eq!(link(no), None, "{no}");
        }
    }

    #[test]
    fn pasting_is_told_from_typing() {
        let mut typed = String::new();
        for letter in "ts3server://voice.example?port=1".chars() {
            let before = typed.clone();
            typed.push(letter);
            assert!(!pasted(&before, &typed));
            assert!(!pasted(&typed, &before), "nor is deleting");
        }
        assert!(pasted("", "ts"));
        assert!(pasted("old.example", "ts3server://new.example"));
        assert!(pasted("ts3server://a", "ts3server://voice.example"));
        assert!(!pasted("aa", "aaa") && !pasted("same", "same"));
        assert!(!pasted("voice.example", ""));
    }

    #[test]
    fn addresses_are_saved_in_one_form() {
        let ok = |address| normalize_address(address).unwrap();
        assert_eq!(ok("  Voice.Example.ORG  "), "voice.example.org");
        assert_eq!(ok("voice.example.org:9987"), "voice.example.org");
        assert_eq!(ok("voice.example.org:10011"), "voice.example.org:10011");
        assert_eq!(ok("ts3server://Voice.Example.org"), "voice.example.org");
        assert_eq!(ok("TS3SERVER://voice.example.org/"), "voice.example.org");
        assert_eq!(
            ok("ts3server://voice.example.org?port=9988&nickname=Alex"),
            "voice.example.org:9988"
        );
        assert_eq!(
            ok("ts3server://voice.example.org?nickname=Alex&port=9987"),
            "voice.example.org"
        );
        assert_eq!(ok("10.0.0.5:9987"), "10.0.0.5");
        assert_eq!(ok("[2001:DB8::1]:9988"), "[2001:db8::1]:9988");
        assert_eq!(ok("[2001:db8::1]:9987"), "[2001:db8::1]");
        assert_eq!(ok("2001:DB8::1"), "2001:db8::1");
        assert!(normalize_address("   ").is_err());
        assert!(normalize_address("ts3server://").is_err());
        assert!(normalize_address("voice example").is_err());
        assert!(normalize_address("voice.example:0").is_err());
        assert!(normalize_address("voice.example:99999").is_err());
        assert!(normalize_address("[::1").is_err());
    }
}
