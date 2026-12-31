//! The contract between the Flexspeak app and its backend (`packages/backend`): everything the
//! two say to each other, JSON over HTTP under `/v1`. Both compile this crate, so a change here
//! changes both sides at once. The Monster collection's shared rules are in [`monster`], what its
//! cans are worth on the leaderboard in [`points`], what it has in common with other trackers in
//! [`tracker`], the rules for usage data in [`usage`] and those for problem reports in [`report`].
//!
//! After signing in, every call carries `Authorization: Bearer <session>`, except
//! `POST /v1/reports`, which never does. A call that fails answers with a 4xx or 5xx status and
//! a [`Problem`].
//!
//! | Call | Body | Answer |
//! | --- | --- | --- |
//! | `POST /v1/login/start` | [`LoginStart`] | 204, whether or not the address has an account |
//! | `POST /v1/login/finish` | [`LoginFinish`] | [`LoginFinished`] |
//! | `POST /v1/login/passkey` | none | [`Ticket`], to sign in with a passkey made earlier |
//! | `POST /v1/login/poll` | [`Ticket`] | [`Polled`] |
//! | `GET /v1/me` | | [`Me`] |
//! | `PATCH /v1/me` | [`UpdateMe`] | [`Me`] |
//! | `DELETE /v1/me` | | 204; the account and everything in it is gone |
//! | `DELETE /v1/session` | | 204 |
//! | `POST /v1/identities/challenge` | none | [`Challenge`] |
//! | `POST /v1/identities` | [`LinkIdentity`] | [`Me`] |
//! | `POST /v1/identities/unlink` | [`UnlinkIdentity`] | [`Me`] |
//! | `GET /v1/cans` | | [`Cans`], oldest first |
//! | `POST /v1/cans` | [`AddCan`] | [`Can`] |
//! | `DELETE /v1/cans/{id}` | | 204 |
//! | `POST /v1/cans/import` | [`Import`] | [`Imported`]; once for each account |
//! | `GET /v1/leaderboard?by=month` | | [`Leaderboard`], best first |
//! | `GET /v1/users/{id}/cans` | | [`Collection`]; 404 if that person is hidden |
//! | `GET /v1/trackers/{tracker}/items` | | [`Items`](tracker::Items), what can be added to that tracker; 404 if there is none by that [`id`](tracker::Tracker::id) |
//! | `POST /v1/caffeine` | [`CaffeineQuery`] | [`CaffeineLevels`]; hidden people are left out |
//! | `GET /v1/settings` | | [`SyncedSettings`]; 404 if nothing was saved yet |
//! | `PUT /v1/settings` | [`PutSettings`] | [`SettingsSaved`]; 409 `conflict` if another computer saved first |
//! | `GET /v1/chat/server` | | [`ChatServer`], with whether it takes files; 404 if this backend keeps no channel chat |
//! | `GET /v1/chat/lines?channel=…&identity=…` | | [`ChatLines`], oldest first; 403 `absent` unless that identity is yours and in that channel |
//! | `POST /v1/chat/lines` | [`SaveChatLines`] | [`ChatSaved`]; 403 `absent` as above |
//! | `POST /v1/chat/files` | [`NewChatFile`] | [`ChatFile`]; 403 `absent` as above, 429 `slow_down` past the day's allowance, 507 `full` while the room for chat files is taken; 404 if this backend takes no chat files |
//! | `GET /v1/usage` | | [`Usage`](usage::Usage) |
//! | `POST /v1/usage/agree` | [`AgreeUsage`](usage::AgreeUsage) | [`UsageAgreement`](usage::UsageAgreement), the one from before if there is one |
//! | `POST /v1/usage` | [`ReportUsage`](usage::ReportUsage) | [`UsageReported`](usage::UsageReported); 403 `withdrawn` unless its key is that of the account's agreement |
//! | `DELETE /v1/usage` | | 204; the usage data and the agreement are gone |
//! | `POST /v1/reports` | [`SendReports`](report::SendReports) | 204 |
//! | `GET /health` | | 200 |
//!
//! # Signing in
//!
//! 1. `login/start` emails a six-digit code. `login/finish` checks it, and answers
//!    [`LoginFinished::SignedIn`].
//! 2. A server that requires passkeys answers [`LoginFinished::Passkey`] with a ticket instead.
//!    The app opens [`passkey_page`] in the browser, where the person creates a passkey, and
//!    asks `login/poll` every second or two until it answers [`Polled::Done`].
//! 3. An account that has a passkey can do without the email: `login/passkey` gives a ticket
//!    for the same page, which signs in with the passkey alone.
//!
//! # Usernames
//!
//! An account's [`Me::name`] is all that others see of it; its email address goes to nobody
//! but the account itself. A new account is called `User` and its number, and says
//! [`Me::needs_name`] until someone picks a username with `PATCH /v1/me`. No two accounts can
//! have the same one, whatever its capitals: 409 `taken`. [`username`] is the rule for what
//! can be one.
//!
//! # Keeping settings the same on every computer
//!
//! The server keeps one copy of an account's settings as JSON it never looks inside; only the
//! app knows what is in it. Each save gets the next version number, from 1.
//!
//! - A computer remembers the last version it saw. To save, it sends that as
//!   [`PutSettings::base`] (0 if it has seen none).
//! - If `base` is still the server's version, the save is taken and answered with the new
//!   version. If another computer saved in between, the answer is 409 `conflict`: the app
//!   fetches the newer copy, keeps in it what was changed here since both had the same
//!   settings, and saves the result. Where both changed the same thing, the copy that was
//!   saved first wins.
//! - A computer that finds a version above the one it remembers takes that copy.
//!
//! # Linking a TeamSpeak identity
//!
//! The app asks for a [`Challenge`], signs [`link_message`] with the identity's private key
//! (ECDSA over P-256 with SHA-256, the signature DER-encoded, as `tsproto` signs), and sends
//! [`LinkIdentity`]. The server verifies it and works out the uid itself.
//!
//! # Saved channel chat
//!
//! A backend can keep what is said in the channels of one TeamSpeak server, its own, so someone
//! who joins a channel later sees what was said there before. TeamSpeak keeps no channel text,
//! so the apps in a channel send what they see; plain TeamSpeak users' lines are kept too.
//!
//! - [`ChatServer`] names the server, by the uid TeamSpeak 6 gives it. An app compares that
//!   with the server it is on and stays quiet anywhere else, so channel chat never tells
//!   the backend which other servers someone uses.
//! - Both calls take the identity the app is connected with. It must be linked to the account,
//!   and the backend asks the TeamSpeak server whether it is in that channel: right now to read,
//!   or within the last [`CHAT_SAVE_GRACE`] seconds to save, for lines sent just after leaving.
//! - A line is kept only if its writer is in the channel, or was lately, by the server's list;
//!   the name kept is the one the server gives. Every app there sends the same lines, and the
//!   backend keeps one copy: each app's copy matches a stored line at most once, so something
//!   said twice stays twice.
//! - Lines are kept [`CHAT_KEPT_SECONDS`], at most [`CHAT_KEPT_LINES`] for each channel.
//!
//! # Files sent in chat
//!
//! On the same server, a file sent in chat (to the channel, the whole server or one person)
//! goes to Zirkumflex Files, and the chat gets a link to it that anyone can open in a browser,
//! plain TeamSpeak users included.
//!
//! The app offers to send files only where [`ChatServer::files`] says the backend takes them.
//!
//! 1. The app asks for room with [`NewChatFile`]. The identity must be linked and in the
//!    channel it names now, as for reading lines, and the file must fit the account's
//!    allowance for the last day.
//! 2. The answer, [`ChatFile`], says where the bytes go. The app sends them straight to Files
//!    as tus 1.0.0 `PATCH`es of at most [`CHAT_FILE_CHUNK`] bytes, each with
//!    `Authorization: Bearer <upload_token>`, `Tus-Resumable: 1.0.0`, its `Upload-Offset`,
//!    `Content-Type: application/offset+octet-stream` and a `Content-Length`. `HEAD` says how
//!    much arrived, to carry on after a break; `DELETE` gives up. The token lasts a day.
//! 3. Once the last byte is in, the link works until [`ChatFile::expires_at`],
//!    [`CHAT_FILE_SECONDS`] after the room was given; the app then posts it where the file
//!    was sent.
//!
//! Chat files share one room on Files. When it is full, the oldest finished ones go first; a
//! file can't be given room while the files still being sent take it all (`full`).
//!
//! # Usage data
//!
//! Someone who says yes to it gets a recap of their time on Flexspeak. The app counts on the
//! computer and sends each day once it is over everywhere: totals by the hour, and the time spent
//! with each person and in each channel ([`usage::UsageDay`]).
//!
//! 1. `usage/agree` notes the yes: which terms, and when. Its answer has a key that every
//!    report carries. Without one, nothing is taken.
//! 2. A report is only ever about the account whose session sends it. Each day is kept once for
//!    each computer and never changed afterwards, so sending it again, changed or not, does
//!    nothing. A day that isn't over, or doesn't add up, isn't kept.
//! 3. Deleting the usage data ends the agreement. Another computer of that account still
//!    reporting under the old key gets `withdrawn`, stops counting and deletes what it has.
//!
//! `GET /v1/usage` gives an account its own days and nobody else's. The people in them didn't
//! agree to anything, so they are never shown to others.
//!
//! What a report says is still only what an app said. Someone can change their own app and
//! make up their own days, within what fits into a day, so a recap can show these numbers to
//! the person they are about but shouldn't rank people by them.

pub mod monster;
pub mod points;
pub mod report;
pub mod tracker;
pub mod usage;

use serde::{Deserialize, Serialize};

use crate::monster::{Ranking, Rarity, Standing};

/// What a TeamSpeak identity signs to be linked: this, then the challenge. The prefix keeps
/// the signature from meaning anything to a TeamSpeak server.
pub const LINK_PREFIX: &str = "flexspeak-link-v1:";

/// The prefix apps signed before the backend was renamed. The server still takes it, so apps
/// released before then keep linking; nothing signs it any more.
pub const LEGACY_LINK_PREFIX: &str = "flexspeak-monster-link-v1:";

/// The bytes an identity signs for `challenge`.
pub fn link_message(challenge: &str) -> Vec<u8> {
    format!("{LINK_PREFIX}{challenge}").into_bytes()
}

/// Every message the server takes as signed for `challenge`: [`link_message`], then the one
/// older apps sign.
pub fn accepted_link_messages(challenge: &str) -> [Vec<u8>; 2] {
    [
        link_message(challenge),
        format!("{LEGACY_LINK_PREFIX}{challenge}").into_bytes(),
    ]
}

/// The page to open in the browser for a passkey, on the server at `base` (no trailing
/// slash). The ticket rides in the fragment, which browsers don't send or log.
pub fn passkey_page(base: &str, ticket: &str) -> String {
    format!("{}/passkey#ticket={ticket}", base.trim_end_matches('/'))
}

/// Why a call failed. `error` is one of the codes in [`problem`]; `message` says it in words
/// fit to show.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Problem {
    pub error: String,
    pub message: String,
    /// After a wrong sign-in code: how many more tries that code allows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tries_left: Option<u32>,
}

/// The codes a [`Problem`] carries.
pub mod problem {
    /// 401: no session, or one that has ended. The app signs in again.
    pub const SIGNED_OUT: &str = "signed_out";
    /// 401: the sign-in code doesn't match.
    pub const WRONG_CODE: &str = "wrong_code";
    /// 410: the code or ticket has run out, or was used up by wrong tries.
    pub const EXPIRED: &str = "expired";
    /// 429: too many tries; wait before the next.
    pub const SLOW_DOWN: &str = "slow_down";
    /// 400: something in the request isn't valid; `message` says what.
    pub const INVALID: &str = "invalid";
    /// 404.
    pub const NOT_FOUND: &str = "not_found";
    /// 409: the identity is linked to another account, or the cans were imported before.
    pub const TAKEN: &str = "taken";
    /// 409: another computer saved the settings first. Fetch them and start from those.
    pub const CONFLICT: &str = "conflict";
    /// 403: that identity isn't linked to the account, or isn't in that channel on the
    /// backend's TeamSpeak server.
    pub const ABSENT: &str = "absent";
    /// 403: the account has no agreement to usage data under that key, because the data was
    /// deleted from another computer.
    pub const WITHDRAWN: &str = "withdrawn";
    /// 503: the backend can't ask its TeamSpeak server, or Zirkumflex Files, just now.
    pub const UNAVAILABLE: &str = "unavailable";
    /// 507: the room for chat files is taken by files still being sent. Try again later.
    pub const FULL: &str = "full";
    /// 5xx.
    pub const SERVER: &str = "server";
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoginStart {
    pub email: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoginFinish {
    pub email: String,
    /// The six digits from the email.
    pub code: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "next", rename_all = "snake_case")]
pub enum LoginFinished {
    /// A passkey comes next: open [`passkey_page`] with this ticket, then poll. `has_passkey`
    /// when the account has one already: the page then uses it, and offers to make a new one
    /// only for someone who lost theirs. Servers from before it leave it out.
    Passkey {
        ticket: String,
        #[serde(default)]
        has_passkey: bool,
    },
    SignedIn {
        session: String,
        me: Me,
    },
}

/// A short-lived, single-use stand-in for a sign-in that a passkey has yet to finish.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ticket {
    pub ticket: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum Polled {
    /// The passkey page isn't done yet.
    Pending,
    Done {
        session: String,
        me: Me,
    },
}

/// The account signed in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Me {
    pub id: i64,
    /// The username: what others see on the leaderboard and over the collection. Never made
    /// from the email address.
    pub name: String,
    /// Nobody picked the username yet, so `name` is one the server made up. Servers from
    /// before it leave it out.
    #[serde(default)]
    pub needs_name: bool,
    /// Only ever sent to the account itself.
    pub email: String,
    /// Off the leaderboard, and closed to everyone else.
    pub hidden: bool,
    /// Whether the cans kept on this person's computer were uploaded already.
    pub imported: bool,
    pub identities: Vec<LinkedIdentity>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkedIdentity {
    /// The TeamSpeak uid: base64 of the SHA-1 of the public key as TeamSpeak writes it.
    pub uid: String,
    /// The app it was found in, such as `Flexspeak`.
    pub source: String,
    /// Unix seconds.
    pub linked_at: i64,
}

/// The longest username, in characters.
pub const USERNAME_CHARS: usize = 32;

/// `typed` as a username, without the spaces around it, or why it can't be one.
pub fn username(typed: &str) -> Result<&str, String> {
    let name = typed.trim();
    if name.is_empty() || name.chars().count() > USERNAME_CHARS {
        Err(format!("A username is 1 to {USERNAME_CHARS} characters."))
    } else if name.chars().any(char::is_control) {
        Err("A username can't hold control characters.".into())
    } else if name.contains('@') {
        Err("A username can't hold an @, so nobody shows their email address.".into())
    } else {
        Ok(name)
    }
}

/// Only the fields present change.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateMe {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hidden: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Challenge {
    pub challenge: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkIdentity {
    pub challenge: String,
    /// The public key as TeamSpeak writes it: base64 of its tomcrypt DER export
    /// (`EccKeyPubP256::to_ts`).
    pub public_key: String,
    /// Base64 of the DER-encoded ECDSA signature over [`link_message`].
    pub signature: String,
    pub source: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnlinkIdentity {
    pub uid: String,
}

/// A can in someone's collection, with the card it rolled.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Can {
    /// Its number in that person's collection, from 1, never reused.
    pub id: i64,
    /// A `Flavour::id`.
    pub flavour: String,
    /// When it was drunk, in Unix seconds.
    pub at: i64,
    pub rarity: Rarity,
    /// Varies the card's art between cans of a flavour.
    pub seed: u16,
    /// Uploaded from a computer, with the card it rolled there. Kept and shown, but not
    /// counted on the leaderboard, since the server didn't roll it.
    #[serde(default)]
    pub legacy: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddCan {
    /// A `Flavour::id`. The server sets the time and rolls the card.
    pub flavour: String,
    /// Made up by the app for this one can, so sending it again after a lost answer returns
    /// the same can and doesn't add another.
    pub key: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cans {
    pub cans: Vec<Can>,
}

/// The cans kept on a computer before it first signed in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Import {
    pub cans: Vec<ImportedCan>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportedCan {
    pub flavour: String,
    pub at: i64,
    pub rarity: Rarity,
    pub seed: u16,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Imported {
    pub imported: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LeaderboardQuery {
    #[serde(default)]
    pub by: Ranking,
}

/// Everyone who isn't hidden, best first by the ranking asked for. Ties come in the order
/// the accounts were made.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Leaderboard {
    pub rows: Vec<LeaderboardRow>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LeaderboardRow {
    pub user: i64,
    pub name: String,
    /// The account asking.
    pub you: bool,
    /// Counted from the cans the server rolled; legacy cans are left out.
    pub standing: Standing,
    /// The points of each month there are any in, oldest first, from the same cans.
    #[serde(default)]
    pub months: Vec<points::MonthScore>,
}

impl LeaderboardRow {
    /// What this ranking goes by; `now` is the month it is.
    pub fn score(&self, by: Ranking, now: points::Month) -> usize {
        monster::score(self.standing, &self.months, by, now)
    }
}

/// Someone's collection, for their board.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Collection {
    pub user: i64,
    pub name: String,
    /// Oldest first.
    pub cans: Vec<Can>,
}

/// The most TeamSpeak uids one [`CaffeineQuery`] can carry.
pub const CAFFEINE_UIDS: usize = 200;
/// How far back a can still counts toward someone's caffeine, in seconds. Past this it has
/// under a hundredth of its caffeine left.
pub const CAFFEINE_REACH: i64 = 40 * 3600;

/// The people the app can see on a TeamSpeak server, asked about by their uids, so their
/// caffeine can show beside their names.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CaffeineQuery {
    /// TeamSpeak uids as the TeamSpeak server shows them: base64 of the SHA-1 of the key on
    /// TeamSpeak 3, as [`LinkedIdentity::uid`] writes them, or of its SHA-256 on TeamSpeak 6.
    /// At most [`CAFFEINE_UIDS`].
    pub uids: Vec<String>,
}

/// The recent cans of those asked about who have that identity linked and aren't hidden. The
/// account asking is included even when hidden. Anyone else is simply absent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CaffeineLevels {
    pub people: Vec<CaffeinePerson>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CaffeinePerson {
    /// The uid as it was asked for.
    pub uid: String,
    /// When each can of the last [`CAFFEINE_REACH`] was drunk, in Unix seconds, oldest first.
    /// Empty when there are none.
    pub opened: Vec<i64>,
}

/// The most settings an account can keep, as JSON text. Far above what the app sends.
pub const SETTINGS_BYTES: usize = 256 * 1024;

/// The account's settings as last saved from any computer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncedSettings {
    /// Counts saves, from 1.
    pub version: i64,
    /// Unix seconds.
    pub updated_at: i64,
    /// Whatever the app saved. The server keeps it as it came.
    pub data: serde_json::Value,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PutSettings {
    /// The version this computer last saw; 0 if none.
    pub base: i64,
    /// A JSON object, at most [`SETTINGS_BYTES`] as text.
    pub data: serde_json::Value,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SettingsSaved {
    pub version: i64,
    pub updated_at: i64,
}

/// How long a channel's lines are kept, in seconds.
pub const CHAT_KEPT_SECONDS: i64 = 30 * 24 * 3600;
/// The most lines kept for a channel; the oldest go first.
pub const CHAT_KEPT_LINES: usize = 500;
/// The most lines one [`SaveChatLines`] carries.
pub const CHAT_SAVE_LINES: usize = 50;
/// How long after seeing a line an app may still save it, in milliseconds.
pub const CHAT_SAVE_WITHIN_MS: u32 = 10 * 60 * 1000;
/// How long after leaving a channel an app may still save what was said there, in seconds.
pub const CHAT_SAVE_GRACE: i64 = 120;
/// The longest line, in bytes: TeamSpeak's own limit for a message.
pub const CHAT_LINE_BYTES: usize = 1024;

/// The TeamSpeak server whose channels this backend keeps.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatServer {
    /// Its uid as TeamSpeak 6 writes it: base64 of the SHA-256 of its public key as TeamSpeak
    /// writes that (`EccKeyPubP256::to_ts`).
    pub uid: String,
    /// Whether it takes files sent in chat ([`NewChatFile`]). A backend from before files
    /// leaves it out: it takes none.
    #[serde(default)]
    pub files: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatLinesQuery {
    /// The channel's id on that server.
    pub channel: u64,
    /// The identity the app is connected with: its uid as [`LinkedIdentity::uid`] writes it,
    /// or as the server shows it.
    pub identity: String,
}

/// A channel's kept lines, oldest first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatLines {
    pub lines: Vec<ChatLine>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatLine {
    /// The line's own number, which never changes; [`ChatSaved`] answers it too.
    pub id: i64,
    /// When it was said, in Unix milliseconds by the backend's clock.
    pub at: i64,
    /// Who said it: their uid as the server shows it.
    pub uid: String,
    /// Their name on the server then.
    pub name: String,
    pub text: String,
}

/// Lines an app saw said in the channel it is in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SaveChatLines {
    pub channel: u64,
    /// As in [`ChatLinesQuery::identity`].
    pub identity: String,
    /// At most [`CHAT_SAVE_LINES`], in the order they were said.
    pub lines: Vec<NewChatLine>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewChatLine {
    /// Made up by the app for this line (1 to 64 characters), so sending it again after a lost
    /// answer doesn't keep it twice.
    pub key: String,
    /// How long before sending the app saw it, in milliseconds. The backend dates the line by
    /// its own clock from this, so computers whose clocks disagree still agree on the line.
    pub ago_ms: u32,
    /// The writer's uid as the server shows it; empty when the app can't tell, and then the
    /// name finds them.
    pub uid: String,
    /// The writer's name as the app saw it.
    pub name: String,
    /// At most [`CHAT_LINE_BYTES`].
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatSaved {
    /// For each line sent, in order: the kept line's id, a line kept before when another app
    /// sent it first; or nothing when it isn't kept, because its writer isn't in the channel
    /// and wasn't lately, or it was seen too long ago.
    pub ids: Vec<Option<i64>>,
}

/// How long a file sent in chat is kept, in seconds.
pub const CHAT_FILE_SECONDS: i64 = 7 * 24 * 3600;
/// The largest file that can be sent, in bytes: Zirkumflex Files' own limit.
pub const CHAT_FILE_BYTES: u64 = 25_000_000_000;
/// The most bytes one upload `PATCH` carries.
pub const CHAT_FILE_CHUNK: u64 = 16 * 1024 * 1024;
/// The longest file name, in characters.
pub const CHAT_FILE_NAME_CHARS: usize = 255;

/// A file to send in chat.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewChatFile {
    /// The channel the app is in, wherever the file goes: the identity must be there now.
    pub channel: u64,
    /// As in [`ChatLinesQuery::identity`].
    pub identity: String,
    /// The file's name, without folders: 1 to [`CHAT_FILE_NAME_CHARS`] characters.
    pub name: String,
    /// Its size in bytes: 1 to [`CHAT_FILE_BYTES`].
    pub size: u64,
}

/// Room for one file on Zirkumflex Files.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatFile {
    /// Where the bytes go: an absolute `https` URL on Files.
    pub upload_url: String,
    /// Sent with each upload request, for this one file only. A secret: never logged.
    pub upload_token: String,
    /// The page to post in the chat once the upload is done. A secret too, until it is posted.
    pub link: String,
    /// When Files deletes the file and the link stops working, in Unix seconds.
    pub expires_at: i64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_finished_login_says_what_comes_next() {
        let next = LoginFinished::Passkey {
            ticket: "abc".into(),
            has_passkey: true,
        };
        assert_eq!(
            serde_json::to_string(&next).unwrap(),
            r#"{"next":"passkey","ticket":"abc","has_passkey":true}"#
        );
        // A server from before `has_passkey` leaves it out: then there is none to use.
        let older: LoginFinished =
            serde_json::from_str(r#"{"next":"passkey","ticket":"abc"}"#).unwrap();
        assert_eq!(
            older,
            LoginFinished::Passkey {
                ticket: "abc".into(),
                has_passkey: false,
            }
        );
        assert_eq!(
            serde_json::to_string(&Polled::Pending).unwrap(),
            r#"{"status":"pending"}"#
        );
    }

    #[test]
    fn the_passkey_page_keeps_the_ticket_out_of_the_request() {
        assert_eq!(
            passkey_page("https://example.com/", "t1"),
            "https://example.com/passkey#ticket=t1"
        );
    }

    #[test]
    fn a_can_from_an_older_server_isnt_legacy() {
        let can: Can = serde_json::from_str(
            r#"{"id":1,"flavour":"original","at":5,"rarity":"rare","seed":9}"#,
        )
        .unwrap();
        assert!(!can.legacy);
        assert_eq!(can.rarity, Rarity::Rare);
    }

    #[test]
    fn a_save_says_which_lines_were_kept() {
        let saved = ChatSaved {
            ids: vec![Some(7), None],
        };
        assert_eq!(
            serde_json::to_string(&saved).unwrap(),
            r#"{"ids":[7,null]}"#
        );
        let line: NewChatLine =
            serde_json::from_str(r#"{"key":"a1","ago_ms":1500,"uid":"","name":"Max","text":"hi"}"#)
                .unwrap();
        assert_eq!(line.ago_ms, 1500);
        assert!(line.uid.is_empty());
    }

    #[test]
    fn the_link_message_starts_with_the_prefix() {
        assert_eq!(link_message("xyz"), b"flexspeak-link-v1:xyz");
        assert_eq!(
            accepted_link_messages("xyz"),
            [
                b"flexspeak-link-v1:xyz".to_vec(),
                b"flexspeak-monster-link-v1:xyz".to_vec()
            ]
        );
    }
}
