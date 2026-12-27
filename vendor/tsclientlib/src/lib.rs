//! tsclientlib is a library which makes it simple to create TeamSpeak clients
//! and bots.
//!
//! For a full client application, you might want to have a look at [Qint].
//!
//! If more power over the internals of a connection is needed, the `unstable` feature can be
//! enabled. Beware that functionality behind this feature may change on any minor release.
//!
//! The base class of this library is the [`Connection`]. One instance of this
//! struct manages a single connection to a server.
//!
//! [Qint]: https://github.com/ReSpeak/Qint
// Needed for futures on windows.
#![recursion_limit = "128"]
// Keep upstream error/API and resolver behavior unchanged for the streaming hook.
#![allow(
	clippy::result_large_err,
	clippy::unnecessary_filter_map,
	clippy::large_enum_variant,
	clippy::explicit_auto_deref,
	clippy::let_underscore_future
)]

use std::any::Any;
use std::borrow::Cow;
use std::collections::VecDeque;
use std::convert::TryInto;
use std::iter;
use std::mem;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use base64::prelude::*;
use futures::prelude::*;
use rand::RngExt;
use thiserror::Error;
use time::OffsetDateTime;
use tokio::io::{AsyncWriteExt, ReadBuf};
use tokio::net::{TcpStream, UdpSocket};
use tokio::sync::oneshot;
use tracing::{debug, info, info_span, warn, Instrument, Span};
use ts_bookkeeping::messages::c2s;
use ts_bookkeeping::messages::OutMessageTrait;
use tsproto::client;
use tsproto::connection::{Socket, StreamItem as ProtoStreamItem};
use tsproto::resend::ResenderState;
use tsproto_packets::commands::{CommandItem, CommandParser};
#[cfg(feature = "audio")]
use tsproto_packets::packets::InAudioBuf;
use tsproto_packets::packets::{InCommandBuf, OutCommand, OutPacket, PacketType};

#[cfg(feature = "audio")]
pub mod audio;
pub mod prelude;
pub mod resolver;
pub mod sync;

// The build environment of tsclientlib.
git_testament::git_testament!(TESTAMENT);

#[cfg(test)]
mod tests;

// Reexports
pub use ts_bookkeeping::messages::s2c::InMessage;
// TODO This is bad because it re-exports ConnectOptions
pub use ts_bookkeeping::*;
pub use tsproto::resend::{ConnectionStats, PacketStat};
pub use tsproto::Identity;
pub use tsproto_types::errors::Error as TsError;

/// Wait this time for initserver, in seconds.
const INITSERVER_TIMEOUT: u64 = 5;

type Result<T> = std::result::Result<T, Error>;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct MessageHandle(pub u16);
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct FiletransferHandle(pub u16);

#[derive(Clone, Debug, Error, Eq, Hash, PartialEq)]
#[error("{}", error)]
pub struct CommandError {
	#[source]
	pub error: TsError,
	pub missing_permission: Option<Permission>,
}

#[derive(Debug, Error)]
#[non_exhaustive]
pub enum Error {
	/// A command return an error.
	#[error(transparent)]
	CommandError(#[from] CommandError),
	#[error("Failed to connect: {0}")]
	Connect(#[source] tsproto::client::Error),
	#[error("Failed to connect to server at {address:?}: {errors:?}")]
	ConnectFailed { address: String, errors: Vec<Error> },
	#[error("Connection aborted: {0}")]
	ConnectionFailed(#[source] tsproto::client::Error),
	/// The connection was destroyed.
	#[error("Connection does not exist anymore")]
	ConnectionGone,
	#[error("Server refused connection: {0}")]
	ConnectTs(#[source] tsproto_types::errors::Error),
	#[error("File transfer failed: {0}")]
	FiletransferIo(#[source] std::io::Error),
	#[error("Failed to create identity: {0}")]
	IdentityCreate(#[source] tsproto::Error),
	#[error("The server needs an identity of level {0}, please increase your identity level")]
	IdentityLevel(u8),
	#[error(
		"The server requested an identity of level {needed}, but we already have level {have}"
	)]
	IdentityLevelCorrupted { needed: u8, have: u8 },
	#[error("Failed to increase identity level: Thread died")]
	IdentityLevelIncreaseFailedThread,
	#[error("We should be connected but the connection params do not exist")]
	InitserverParamsMissing,
	#[error("Failed to parse initserver: {0}")]
	InitserverParse(#[source] ts_bookkeeping::messages::ParseError),
	#[error("Timeout while waiting for initserver")]
	InitserverTimeout,
	#[error("Failed to receive initserver: {0}")]
	InitserverWait(#[source] tsproto::client::Error),
	#[error("Io error: {0}")]
	Io(#[source] tokio::io::Error),
	/// The connection is currently not connected to a server but is in the process of connecting.
	#[error("Currently not connected")]
	NotConnected,
	#[error("Failed to resolve address: {0}")]
	ResolveAddress(#[source] Box<resolver::Error>),
	#[error("Failed to send clientinit: {0}")]
	SendClientinit(#[source] tsproto::client::Error),
	#[error("Failed to send packet: {0}")]
	SendPacket(#[source] tsproto::client::Error),
	#[error("The server changed its identity")]
	ServerUidMismatch(UidBuf),
}

/// Gives a new socket and the server's address to the app, which may mark the socket's packets
/// for the network. What it returns is dropped right before the socket closes.
pub type SocketHook = fn(&UdpSocket, SocketAddr) -> Option<Box<dyn Any + Send + Sync>>;

/// The socket of one connection, with what [`ConnectOptions::on_socket`] returned for it.
struct HookedSocket {
	// Declared first, so it is dropped first.
	_hooked: Option<Box<dyn Any + Send + Sync>>,
	socket: UdpSocket,
}

impl Socket for HookedSocket {
	fn poll_recv_from(
		&self,
		cx: &mut Context,
		buf: &mut ReadBuf,
	) -> Poll<std::io::Result<SocketAddr>> {
		self.socket.poll_recv_from(cx, buf)
	}

	fn poll_send_to(
		&self,
		cx: &mut Context,
		buf: &[u8],
		target: SocketAddr,
	) -> Poll<std::io::Result<usize>> {
		self.socket.poll_send_to(cx, buf, target)
	}

	fn local_addr(&self) -> std::io::Result<SocketAddr> {
		self.socket.local_addr()
	}
}

/// The reason for a temporary disconnect.
#[derive(Clone, Copy, Debug)]
pub enum TemporaryDisconnectReason {
	/// Timed out because the server did not respond to packets in time.
	Timeout(&'static str),
	/// The server terminated our connection because it shut down.
	///
	/// This corresponds to the `Serverstop` and `ClientdisconnectServerShutdown` reasons.
	/// This often happens on server restarts, so the connection will try to reconnect.
	Serverstop,
	/// The network refused to send or receive a packet, for example because Windows briefly ran
	/// out of UDP ports or socket buffers (os error 10055). Reconnecting opens a new socket.
	Network(std::io::ErrorKind),
	/// The user asked to reconnect, see [`Connection::reconnect`].
	Requested,
}

/// Whether an error on an established connection only interrupts it, so a reconnect should
/// follow instead of giving up.
fn temporary_disconnect(error: &client::Error) -> Option<TemporaryDisconnectReason> {
	match error {
		client::Error::TsProto(tsproto::Error::Timeout(reason)) => {
			Some(TemporaryDisconnectReason::Timeout(reason))
		}
		client::Error::TsProto(tsproto::Error::Network(error)) => {
			Some(TemporaryDisconnectReason::Network(error.kind()))
		}
		_ => None,
	}
}

/// How long each reconnect attempt waits before sending its first packet. Later attempts keep
/// the last delay: a server that stays down is asked a few times a minute with a handful of
/// small packets, and one that is back is not left waiting for long.
const RECONNECT_DELAYS: [Duration; 7] = [
	Duration::from_secs(1),
	Duration::from_secs(2),
	Duration::from_secs(5),
	Duration::from_secs(10),
	Duration::from_secs(10),
	Duration::from_secs(10),
	Duration::from_secs(15),
];

/// Where the delays start for a server that said it shuts down: a restart takes a few seconds,
/// and asking sooner only adds packets.
const SERVER_DOWN_STEP: usize = 3;

/// How long the address the server had last time gets for itself once the lookup finds another
/// one. A server that is still there answers well within that.
const KNOWN_ADDRESS_GRACE: Duration = Duration::from_millis(1500);

/// [`Connection::reconnect`] leaves an attempt alone that started less than this ago: the answer
/// to it is likely on its way.
const YOUNG_ATTEMPT: Duration = Duration::from_secs(1);

/// A connection that held this long counts as back: when it drops again, the delays start over
/// instead of going on from where the last reconnect got through.
const STABLE_CONNECTION: Duration = Duration::from_secs(60);

fn reconnect_delay(step: usize) -> Duration {
	RECONNECT_DELAYS[step.min(RECONNECT_DELAYS.len() - 1)]
}

/// The delay of `step` and up to a quarter more, so the clients a server restart sent away
/// don't all come back in the same instant.
fn reconnect_wait(step: usize) -> Duration {
	reconnect_delay(step).mul_f64(1.0 + rand::rng().random_range(0.0..0.25))
}

/// How long the first attempt after `reason` waits. One that was asked for doesn't.
fn first_wait(reason: TemporaryDisconnectReason, step: usize) -> Duration {
	match reason {
		TemporaryDisconnectReason::Requested => Duration::ZERO,
		_ => reconnect_wait(step),
	}
}

/// Whether asking for a reconnect replaces the attempt whose first packet leaves, or left, at
/// `first_packet`.
fn can_start_over(first_packet: Instant, now: Instant) -> bool {
	first_packet > now || now.duration_since(first_packet) >= YOUNG_ATTEMPT
}

fn next_reconnect_step(step: usize) -> usize {
	(step + 1).min(RECONNECT_DELAYS.len() - 1)
}

/// Where the reconnect delays start. When our own network refused packets, the server is most
/// likely fine and a new socket works at once. A timeout means half a minute without an answer,
/// which was time enough for the server or the network to come back. When the server just shut
/// down, trying again right away only adds packets.
///
/// `previous` is the step the last reconnect got through at, when the connection it made lasted
/// less than [`STABLE_CONNECTION`]: a server that keeps falling over is asked less often each
/// time, rather than every few seconds forever. A reconnect asked for starts at once.
fn first_reconnect_step(reason: TemporaryDisconnectReason, previous: Option<usize>) -> usize {
	let start = match reason {
		TemporaryDisconnectReason::Requested => return 0,
		TemporaryDisconnectReason::Network(_) | TemporaryDisconnectReason::Timeout(_) => 0,
		TemporaryDisconnectReason::Serverstop => SERVER_DOWN_STEP,
	};
	previous.map_or(start, |step| start.max(next_reconnect_step(step)))
}

/// Whether a failed reconnect attempt should be tried again. It is, unless the server turned us
/// away on purpose or the attempt can't work as it is. While a server restarts it can answer
/// with silence, a closed connection or "booting" before it takes clients again, and while the
/// internet is down there is no name resolution, no socket or a refused send.
fn retry_reconnect(error: &Error) -> bool {
	match error {
		Error::ConnectTs(error) => !matches!(
			error,
			TsError::ServerInvalidPassword | TsError::ConnectFailedBanned | TsError::BanFlooding
		),
		// Every address failed. None at all is what DNS answers while the internet is down.
		Error::ConnectFailed { errors, .. } => errors.iter().all(retry_reconnect),
		// The server is another one now, or our identity can't be made to fit.
		Error::ServerUidMismatch(_)
		| Error::IdentityCreate(_)
		| Error::IdentityLevel(_)
		| Error::IdentityLevelCorrupted { .. }
		| Error::IdentityLevelIncreaseFailedThread
		// The address is no address. A name that isn't found is a failed connect instead.
		| Error::ResolveAddress(_) => false,
		_ => true,
	}
}

/// Whether the server itself refused us, for a reason that asking again won't change. A dropped
/// connection had been welcome before, so it asks again all the same; a first one gives up.
fn turned_away(error: &Error) -> bool {
	match error {
		Error::ConnectTs(error) => !matches!(
			error,
			TsError::ServerIsBooting
				| TsError::ServerIsNotRunning
				| TsError::ServerIsShuttingDown
				| TsError::ServerDeploymentActive
				| TsError::AccountingNotStarted
				| TsError::ServerMaxclientsReached
				// The connection from before a crash can still be there for half a minute.
				| TsError::ClientTooManyClonesConnected
		),
		Error::ConnectFailed { errors, .. } => errors.iter().any(turned_away),
		_ => false,
	}
}

/// Tries the addresses of a server one after another until `attempt` gets through to it.
///
/// `known` is the address the server had when the connection was lost. It is tried at once,
/// while the lookup runs, so a slow or dead name server holds up nothing. `attempt` is told so,
/// and must make sure that the same server answers there (`true`).
async fn try_addresses<T, F: Future<Output = Result<T>>>(
	address: String,
	known: Option<SocketAddr>,
	resolved: impl Stream<Item = std::result::Result<SocketAddr, resolver::Error>>,
	attempt: impl Fn(SocketAddr, bool) -> F,
) -> Result<T> {
	pin_utils::pin_mut!(resolved);
	let mut resolved = resolved.fuse();
	let mut errors = Vec::new();
	// What the lookup found while the known address was tried
	let mut found = VecDeque::new();
	let mut tried = None;

	if let Some(known) = known {
		let attempt = attempt(known, true);
		pin_utils::pin_mut!(attempt);
		let mut grace = None;
		loop {
			let grace_over = async {
				match grace {
					Some(until) => tokio::time::sleep_until(until).await,
					None => future::pending().await,
				}
			};
			tokio::select! {
				biased;
				res = &mut attempt => {
					match res {
						Ok(res) => return Ok(res),
						Err(e @ Error::IdentityLevel(_)) | Err(e @ Error::ConnectTs(_)) => {
							return Err(e);
						}
						// Another server lives there now, or this one was set up again. The
						// lookup decides, and may well return the same address.
						Err(error @ Error::ServerUidMismatch(_)) => {
							info!(%error, "Not the same server at the last address");
						}
						Err(error) => {
							info!(%error, "Connecting to the last address failed");
							tried = Some(known);
							errors.push(error);
						}
					}
					break;
				}
				res = resolved.next(), if !resolved.is_done() => {
					if let Some(addr) = res {
						found.push_back(addr.map_err(|e| Error::ResolveAddress(Box::new(e)))?);
						if found[0] != known && grace.is_none() {
							grace = Some(tokio::time::Instant::now() + KNOWN_ADDRESS_GRACE);
						}
					}
				}
				_ = grace_over => {
					info!("No answer from the last address, trying the one the lookup found");
					break;
				}
			}
		}
	}

	loop {
		let addr = match found.pop_front() {
			Some(addr) => addr,
			None => match resolved.next().await {
				Some(addr) => addr.map_err(|e| Error::ResolveAddress(Box::new(e)))?,
				None => return Err(Error::ConnectFailed { address, errors }),
			},
		};
		if tried == Some(addr) {
			continue;
		}
		match attempt(addr, false).await {
			Ok(res) => return Ok(res),
			Err(e @ Error::IdentityLevel(_)) | Err(e @ Error::ConnectTs(_)) => {
				// Either increase identity level or the server refused us
				return Err(e);
			}
			Err(error) => {
				info!(%error, "Connecting failed, trying next address");
				errors.push(error);
			}
		}
	}
}

/// Replaces what was queued from a lost connection with the news that it was lost and how long
/// until the next attempt, then the audio it no longer allows. Whatever was queued described the
/// lost connection: a consumer reading it would look for a state that is gone.
fn lost_items(
	queue: &mut VecDeque<Result<StreamItem>>,
	reason: TemporaryDisconnectReason,
	delay: Duration,
	could_send: bool,
	could_receive: bool,
) {
	queue.clear();
	queue.push_back(Ok(StreamItem::DisconnectedTemporarily(reason)));
	queue.push_back(Ok(StreamItem::NextReconnect { delay, failed: None }));
	if could_send {
		queue.push_back(Ok(StreamItem::AudioChange(AudioEvent::CanSendAudio(false))));
	}
	if could_receive {
		queue.push_back(Ok(StreamItem::AudioChange(AudioEvent::CanReceiveAudio(false))));
	}
}

/// What the kicks and bans in a message came with, which their book events leave out.
fn sent_away(msg: &InMessage) -> Vec<StreamItem> {
	let item = |client, message: &Option<String>, ban_time: Option<time::Duration>| {
		let message = message.clone().unwrap_or_default();
		(!message.is_empty() || ban_time.is_some()).then_some(StreamItem::SentAway {
			client,
			message,
			ban_time,
		})
	};
	match msg {
		InMessage::ClientLeftView(msg) => msg
			.iter()
			.filter(|msg| {
				matches!(
					msg.reason,
					Some(Reason::KickChannel | Reason::KickServer | Reason::KickServerBan)
				)
			})
			.filter_map(|msg| item(msg.client_id, &msg.reason_message, msg.ban_time))
			.collect(),
		InMessage::ClientMoved(msg) => msg
			.iter()
			.filter(|msg| msg.reason == Reason::KickChannel)
			.filter_map(|msg| item(msg.client_id, &msg.reason_message, None))
			.collect(),
		_ => Vec::new(),
	}
}

/// Has the server answer this command with `code`. That goes into the first part of a command with
/// several, as everything does that is about all of them.
fn write_return_code(packet: &mut OutCommand, code: u16) {
	let end = packet.0.content().len();
	packet.write_arg("return_code", &code);
	let content = packet.0.content_mut();
	let written = content.len() - end;
	// A pipe in a value is escaped as \p.
	if let Some(first_end) = content[..end].iter().position(|byte| *byte == b'|') {
		content[first_end..].rotate_right(written);
	}
}

/// The server doesn't say that we are subscribed to the channel we are in, and the book only
/// knows it of one we move to. With a subscription to every channel, the one we started in has
/// to count as well, or it reads as closed to us once we have left it.
fn subscribe_own_channel(book: &mut data::Connection) {
	let own = book.clients.get(&book.own_client).map(|client| client.channel);
	if let Some(channel) = own.and_then(|channel| book.channels.get_mut(&channel)) {
		channel.subscribed = true;
	}
}

/// Takes in the new message of someone who was away already. The book leaves the old one where
/// an update says once more that they are away.
fn follow_away_messages(
	book: &mut data::Connection,
	msg: &InMessage,
	events: &mut Vec<events::Event>,
) {
	let msg = match msg {
		InMessage::ClientUpdated(msg) => msg,
		_ => return,
	};
	for msg in msg.iter().filter(|msg| msg.is_away == Some(true)) {
		let message = match &msg.away_message {
			Some(message) => message,
			None => continue,
		};
		if let Some(away) = book.clients.get_mut(&msg.client_id).map(|c| &mut c.away_message) {
			if away.as_ref().is_some_and(|before| before != message) {
				events.push(events::Event::PropertyChanged {
					id: events::PropertyId::ClientAwayMessage(msg.client_id),
					old: events::PropertyValue::OptionString(away.replace(message.clone())),
					invoker: msg.get_invoker(),
					extra: Default::default(),
				});
			}
		}
	}
}

pub trait OutCommandExt {
	/// Adds a `return_code` to the command and returns if the corresponding
	/// answer is received. If an error occurs, the future will return an error.
	fn send_with_result(self, con: &mut Connection) -> Result<MessageHandle>;

	/// Sends the command without asking for an answer.
	fn send(self, con: &mut Connection) -> Result<()>;
}

/// The result of a download request.
///
/// A file download can be started by [`Connection::download_file`].
#[derive(Debug)]
pub struct FileDownloadResult {
	/// The size of the requested file.
	// TODO The rest of the size when a seek_position is specified?
	pub size: u64,
	/// The stream where the file can be downloaded.
	pub stream: TcpStream,
}

/// The result of an upload request.
///
/// A file upload can be started by [`Connection::upload_file`].
#[derive(Debug)]
pub struct FileUploadResult {
	/// The size of the already uploaded part when `resume` was set to `true`
	/// in [`Connection::upload_file`].
	pub seek_position: u64,
	/// The stream where the file can be uploaded.
	pub stream: TcpStream,
}

/// Signals audio related changes.
#[derive(Debug)]
pub enum AudioEvent {
	/// If this client can send audio or is muted.
	///
	/// If the client is muted, the server will drop any sent audio packets. A client counts as
	/// muted if input or output is muted or the talk power is less than the needed talk power in
	/// the current channel, but not for being away. Temporary disconnects also count as mutes.
	///
	/// Every time the mute state changes, this event is emitted.
	CanSendAudio(bool),
	/// If this client can receive audio or the output is muted.
	///
	/// Audio packets might still be received but should not be played.
	///
	/// Every time the mute state changes, this event is emitted.
	CanReceiveAudio(bool),
}

/// An event that gets returned by the connection.
///
/// A stream of these events is returned by [`Connection::events`].
#[derive(Debug)]
pub enum StreamItem {
	/// All the incoming book events.
	///
	/// If a connection to the server was established this will contain an added event of a server.
	BookEvents(Vec<events::Event>),
	/// This client, whom the next [`BookEvents`](Self::BookEvents) add, was on the server already
	/// and comes from a channel we aren't subscribed to. Someone connecting has the same reason.
	CameFromChannel(ClientId),
	/// What the kick or ban in the next [`BookEvents`](Self::BookEvents) came with for this
	/// client: the message they were given, and how long a ban lasts, which is zero for one
	/// without an end. The event itself says who did it.
	SentAway { client: ClientId, message: String, ban_time: Option<time::Duration> },
	/// All incoming messages that are not related to the book.
	///
	/// This contains messages like `ChannelListFinished` or `ClientChatComposing`.
	/// All events related to channels or clients are returned as events in the `BookEvents`
	/// variant. Other messages handled by tsclientlib, e.g. for filetransfer are also not included
	/// in these events.
	MessageEvent(InMessage),
	/// TS6 stream notifications and streaming-flag updates, still TS-escaped.
	StreamCommand { name: String, content: String },
	/// Received an audio packet.
	///
	/// Audio packets can be handled by the [`AudioHandler`](audio::AudioHandler), which builds a
	/// queue per client and handles packet loss and jitter.
	#[cfg(feature = "audio")]
	Audio(InAudioBuf),
	/// The needed level.
	IdentityLevelIncreasing(u8),
	/// This event may occur without an `IdentityLevelIncreasing` event before
	/// if a new identity is created because no identity was supplied.
	IdentityLevelIncreased,
	/// The connection timed out or the server shut down. The connection will be
	/// rebuilt automatically.
	///
	/// Nothing queued from the lost connection comes after it: the next items are a
	/// [`NextReconnect`](Self::NextReconnect) and the audio changes the loss brought.
	DisconnectedTemporarily(TemporaryDisconnectReason),
	/// A reconnect waits `delay` before its next attempt, after the attempt before it failed with
	/// `failed`, if one did. It follows every [`DisconnectedTemporarily`](Self::DisconnectedTemporarily)
	/// and every failed attempt, and comes with no delay when [`Connection::reconnect`] cut a wait
	/// short.
	NextReconnect { delay: Duration, failed: Option<Error> },
	/// The result of sending a message.
	///
	/// The [`MessageHandle`] is the return value of [`OutCommandExt::send_with_result`].
	MessageResult(MessageHandle, std::result::Result<(), CommandError>),
	/// A file download succeeded. This event contains the `TcpStream` where the
	/// file can be downloaded.
	///
	/// The [`FiletransferHandle`] is the return value of [`Connection::download_file`].
	FileDownload(FiletransferHandle, FileDownloadResult),
	/// A file upload succeeded. This event contains the `TcpStream` where the
	/// file can be uploaded.
	///
	/// The [`FiletransferHandle`] is the return value of [`Connection::upload_file`].
	FileUpload(FiletransferHandle, FileUploadResult),
	/// A file download or upload failed.
	///
	/// This can happen if either the TeamSpeak server denied the file transfer or the tcp
	/// connection failed.
	///
	/// The [`FiletransferHandle`] is the return value of [`Connection::download_file`] or
	/// [`Connection::upload_file`].
	FiletransferFailed(FiletransferHandle, Error),
	/// The network statistics were updated.
	///
	/// This means e.g. the packet loss got a new value. Clients with audio probably want to update
	/// the packet loss option of opus.
	NetworkStatsUpdated,
	/// A change related to audio.
	AudioChange(AudioEvent),
}

/// The `Connection` is the main interaction point with this library.
///
/// It represents a connection to a TeamSpeak server. It will reconnect automatically when the
/// connection times out. It will not reconnect which the client is kicked or banned from the
/// server.
pub struct Connection {
	state: ConnectionState,
	span: Span,
	options: ConnectOptions,
	stream_items: VecDeque<Result<StreamItem>>,
	/// When the connection that is up was made, and the reconnect step it got through at
	/// (`None` for the first connect).
	connected: Option<(Instant, Option<usize>)>,
	/// When the reconnect that is waiting sends its first packet, or the one under way did.
	retry_at: Option<Instant>,
	/// Where the server was when we last connected, and its identity.
	known: Option<(SocketAddr, UidBuf)>,
}

struct ConnectedConnection {
	client: client::Client,
	cur_return_code: u16,
	cur_filetransfer_id: u16,
	/// If we are subscribed to the server. This will automatically subscribe to new channels.
	subscribed: bool,
	/// If a file stream can be opened, it gets put in here until the tcp
	/// connection is ready and the key is sent.
	///
	/// Afterwards we can directly return a `TcpStream` in the event stream.
	filetransfers: Vec<future::BoxFuture<'static, StreamItem>>,
	connection_time: time::OffsetDateTime,
}

enum ConnectionState {
	/// The future that resolves to a connection, and the reconnect step if this is a reconnect.
	///
	/// With `None`, the connection aborts on error. With `Some(step)`, a failed attempt is tried
	/// again after the next delay in [`RECONNECT_DELAYS`]. A first connect has a step as well
	/// with [`ConnectOptions::keep_trying`].
	Connecting(
		future::BoxFuture<'static, Result<(client::Client, data::Connection)>>,
		Option<usize>,
	),
	IdentityLevelIncreasing {
		/// We get the improved identity here.
		recv: oneshot::Receiver<Identity>,
		state: Arc<Mutex<IdentityIncreaseLevelState>>,
		/// The reconnect step it interrupted, so the attempt after it is still a reconnect.
		reconnect: Option<usize>,
	},
	Connected {
		con: ConnectedConnection,
		book: data::Connection,
	},
}

/// A wrapper to poll events from a connection. This is used so a user can drop
/// and filter the stream of events without problems.
struct EventStream<'a>(&'a mut Connection);

enum IdentityIncreaseLevelState {
	Computing,
	/// Set to this state to cancel the computation.
	Canceled,
}

/// The main type of this crate, which represents a connection to a server.
///
/// After creating a connection with [`Connection::new`], the main way to interact with it is
/// [`get_state`](Connection::get_state). It stores currently visible clients and channels on the
/// server.  The setter methods e.g. for the nickname or channel create a command that can be send
/// to the server. The send method returns a handle which can then be used to check if
/// the action succeeded or not.
///
/// The second way of interaction is polling with [`events()`](Connection::events), which returns a
/// stream of [`StreamItem`]s.
///
/// The connection will not do anything unless the event stream is polled. Even
/// sending packets will only happen while polling. Make sure to always wait for
/// events when awaiting other futures.
///
/// # Examples
/// This will open a connection to the TeamSpeak server at `localhost`.
///
/// ```no_run
/// use futures::prelude::*;
/// use tsclientlib::{Connection, StreamItem};
///
/// #[tokio::main]
/// async fn main() {
///     let mut con = Connection::build("localhost").connect().unwrap();
///     // Wait until connected
///     con.events()
///         // We are connected when we receive the first BookEvents
///         .try_filter(|e| future::ready(matches!(e, StreamItem::BookEvents(_))))
///         .next()
///         .await
///         .unwrap();
/// }
/// ```
impl Connection {
	/// Start creating the configuration of a new connection.
	///
	/// # Arguments
	/// The address of the server has to be supplied. The address can be a
	/// [`SocketAddr`](std::net::SocketAddr), a string or directly a [`ServerAddress`]. A string
	/// will automatically be resolved from all formats supported by TeamSpeak.
	/// For details, see [`resolver::resolve`].
	///
	/// # Examples
	/// This will open a connection to the TeamSpeak server at `localhost`.
	///
	/// ```no_run
	/// # use futures::prelude::*;
	/// # use tsclientlib::{Connection, StreamItem};
	///
	/// # #[tokio::main]
	/// # async fn main() {
	///     let mut con = Connection::build("localhost").connect().unwrap();
	///     // Wait until connected
	///     con.events()
	///         // We are connected when we receive the first BookEvents
	///         .try_filter(|e| future::ready(matches!(e, StreamItem::BookEvents(_))))
	///         .next()
	///         .await
	///         .unwrap();
	/// # }
	/// ```
	#[inline]
	pub fn build<A: Into<ServerAddress>>(address: A) -> ConnectOptions {
		ConnectOptions {
			address: address.into(),
			local_address: None,
			identity: None,
			server: None,
			name: "TeamSpeakUser".into(),
			version: Version::Windows_3_X_X__1,
			hardware_id: "923f136fb1e22ae6ce95e60255529c00,d13231b1bc33edfecfb9169cc7a63bcc".into(),
			metadata: "".into(),
			channel: None,
			channel_password: None,
			password: None,
			input_muted: false,
			output_muted: false,
			input_hardware_enabled: true,
			output_hardware_enabled: true,
			away: None,
			log_commands: false,
			log_packets: false,
			log_udp_packets: false,
			keep_trying: false,
			on_socket: None,
		}
	}

	/// Create a connection
	///
	/// This function opens a new connection to a server. The returned future
	/// resolves, when the connection is established successfully.
	///
	/// Settings like nickname of the user can be set using the
	/// [`ConnectOptions`] parameter.
	///
	/// # Examples
	/// This will open a connection to the TeamSpeak server at `localhost`.
	///
	/// ```no_run
	/// # use futures::prelude::*;
	/// # use tsclientlib::{Connection, ConnectOptions, StreamItem};
	///
	/// # #[tokio::main]
	/// # async fn main() {
	///     let mut con = Connection::new(ConnectOptions::new("localhost")).unwrap();
	///     // Wait until connected
	///     con.events()
	///         // We are connected when we receive the first BookEvents
	///         .try_filter(|e| future::ready(matches!(e, StreamItem::BookEvents(_))))
	///         .next()
	///         .await
	///         .unwrap();
	/// # }
	/// ```
	// TODO Remove
	#[deprecated(since = "0.2.0", note = "ConnectOptions::connect should be used instead")]
	pub fn new(options: ConnectOptions) -> Result<Self> {
		options.connect()
	}

	/// Get the options which were used to create this connection.
	///
	/// The identity of the options is updated while connecting if the identity
	/// level needs to be improved.
	pub fn get_options(&self) -> &ConnectOptions {
		&self.options
	}

	/// Get a stream of events. The event stream needs to be polled, otherwise
	/// nothing will happen in a connection, not even sending packets will work.
	///
	/// The returned stream can be dropped and recreated if needed.
	pub fn events(&mut self) -> impl Stream<Item = Result<StreamItem>> + '_ {
		EventStream(self)
	}

	/// Connect to a server after `delay`: a reconnect waits, so it does not spam packets while the
	/// internet or the server is down. `known` is where the server was before.
	async fn connect(
		options: ConnectOptions,
		known: Option<(SocketAddr, UidBuf)>,
		delay: Duration,
	) -> Result<(client::Client, data::Connection)> {
		if !delay.is_zero() {
			tokio::time::sleep(delay).await;
		}

		let resolved = match &options.address {
			ServerAddress::SocketAddr(a) => stream::once(future::ok(*a)).left_stream(),
			ServerAddress::Other(s) => resolver::resolve(s.into()).right_stream(),
		};
		let (known, uid) = match (&options.address, known) {
			// There is nothing to look up.
			(ServerAddress::SocketAddr(_), _) | (_, None) => (None, None),
			(_, Some((addr, uid))) => (Some(addr), Some(uid)),
		};
		try_addresses(options.address.to_string(), known, resolved, |addr, known| {
			Self::connect_to(&options, addr, uid.as_ref().filter(|_| known))
		})
		.await
	}

	/// `known` is the identity the server at this address must have, besides the one that
	/// [`ConnectOptions::server`] asks for.
	async fn connect_to(
		options: &ConnectOptions,
		addr: SocketAddr,
		known: Option<&UidBuf>,
	) -> Result<(client::Client, data::Connection)> {
		let counter = options.identity.as_ref().unwrap().counter();
		let socket = UdpSocket::bind(options.local_address.unwrap_or_else(|| {
			if addr.is_ipv4() {
				"0.0.0.0:0".parse().unwrap()
			} else {
				"[::]:0".parse().unwrap()
			}
		}))
		.await
		.map_err(Error::Io)?;
		let _hooked = options.on_socket.and_then(|hook| hook(&socket, addr));
		let socket = Box::new(HookedSocket { _hooked, socket });
		let mut client =
			client::Client::new(addr, socket, options.identity.as_ref().unwrap().key().clone());

		// Logging
		tsproto::log::add_logger(
			options.log_commands,
			options.log_packets,
			options.log_udp_packets,
			&mut *client,
		);

		// Create a connection
		debug!(address = %addr, "Connecting");
		client.connect().await.map_err(Error::Connect)?;

		for server_uid in options.server.iter().chain(known) {
			let params = if let Some(r) = &client.params {
				r
			} else {
				return Err(Error::InitserverParamsMissing);
			};
			let real_uid = UidBuf(params.public_key.get_uid_no_base64());
			if real_uid != *server_uid {
				return Err(Error::ServerUidMismatch(real_uid));
			}
		}

		// Create clientinit packet
		let client_version = options.version.get_version_string();
		let client_platform = options.version.get_platform();
		let client_version_sign = BASE64_STANDARD.encode(options.version.get_signature());

		let default_channel_password = options
			.channel_password
			.as_ref()
			.map(|p| tsproto_types::crypto::encode_password(p.as_bytes()))
			.unwrap_or_default();
		let password = options
			.password
			.as_ref()
			.map(|p| tsproto_types::crypto::encode_password(p.as_bytes()))
			.unwrap_or_default();
		let packet = c2s::OutClientInitMessage::new(&mut iter::once(c2s::OutClientInitPart {
			name: Cow::Borrowed(options.name.as_ref()),
			version: Cow::Borrowed(client_version),
			platform: Cow::Borrowed(client_platform),
			input_muted: if options.input_muted { Some(true) } else { None },
			output_muted: if options.output_muted { Some(true) } else { None },
			input_hardware_enabled: options.input_hardware_enabled,
			output_hardware_enabled: options.output_hardware_enabled,
			is_away: if options.away.is_some() { Some(true) } else { None },
			away_message: options.away.as_deref().map(Cow::Borrowed),
			default_channel: Cow::Borrowed(options.channel.as_deref().unwrap_or_default()),
			default_channel_password: Cow::Borrowed(default_channel_password.as_ref()),
			password: Cow::Borrowed(password.as_ref()),
			metadata: Cow::Borrowed(options.metadata.as_ref()),
			version_sign: Cow::Borrowed(client_version_sign.as_ref()),
			client_key_offset: counter,
			phonetic_name: "".into(),
			default_token: "".into(),
			hardware_id: Cow::Borrowed(options.hardware_id.as_ref()),
			badges: None,
			signed_badges: None,
			integrations: None,
			active_integrations_info: None,
			my_team_speak_avatar: None,
			my_team_speak_id: None,
			security_hash: None,
		}));

		client.send_packet(packet.into_packet()).map_err(Error::SendClientinit)?;

		match tokio::time::timeout(
			Duration::from_secs(INITSERVER_TIMEOUT),
			Self::wait_initserver(client),
		)
		.await
		{
			Ok(r) => r,
			Err(_) => Err(Error::InitserverTimeout),
		}
	}

	async fn wait_initserver(
		mut client: client::Client,
	) -> Result<(client::Client, data::Connection)> {
		// Wait until we received the initserver packet.
		loop {
			let cmd = client
				.filter_commands(|_, cmd| Ok(Some(cmd)))
				.await
				.map_err(Error::InitserverWait)?;
			let msg = InMessage::new(cmd.data().packet().header(), cmd.data().packet().content())
				.map_err(Error::InitserverParse);

			match msg {
				Ok(InMessage::CommandError(e)) => {
					let e = e.iter().next().unwrap();
					if e.id == ts_bookkeeping::TsError::ClientCouldNotValidateIdentity {
						if let Some(needed) =
							e.extra_message.as_ref().and_then(|m| m.parse::<u8>().ok())
						{
							return Err(Error::IdentityLevel(needed));
						}
					}
					return Err(Error::ConnectTs(e.id));
				}
				Ok(InMessage::InitServer(initserver)) => {
					let public_key = {
						let params = if let Some(r) = &client.params {
							r
						} else {
							return Err(Error::InitserverParamsMissing);
						};

						params.public_key.clone()
					};

					// Create connection
					let data = data::Connection::new(public_key, &initserver);

					return Ok((client, data));
				}
				Ok(msg) => {
					// TODO Save instead of drop
					warn!(message = ?msg, "Expected initserver, dropping command");
				}
				Err(error) => {
					warn!(%error, "Expected initserver, failed to parse command");
				}
			}
		}
	}

	/// If this returns `None`, the level was increased and we should try
	/// connecting again. `reconnect` is the reconnect step the attempt that asked for it was at.
	fn increase_identity_level(&mut self, needed: u8, reconnect: Option<usize>) -> Result<()> {
		if needed > 20 {
			return Err(Error::IdentityLevel(needed));
		}

		let identity = self.options.identity.as_ref().unwrap().clone();
		let level = identity.level();
		if level >= needed {
			return Err(Error::IdentityLevelCorrupted { needed, have: level });
		}

		// Increase identity level
		let state = Arc::new(Mutex::new(IdentityIncreaseLevelState::Computing));
		let (send, recv) = oneshot::channel();
		// TODO Use tokio::blocking
		// TODO Time estimate
		std::thread::spawn(move || {
			let mut identity = identity;
			// TODO Check if canceled in between
			identity.upgrade_level(needed);
			let _ = send.send(identity);
		});

		self.state = ConnectionState::IdentityLevelIncreasing { recv, state, reconnect };
		Ok(())
	}

	/// Makes the attempt of reconnect step `step`, after `delay`.
	fn schedule_reconnect(&mut self, step: usize, delay: Duration) {
		let fut = Self::connect(self.options.clone(), self.known.clone(), delay);
		self.state = ConnectionState::Connecting(Box::pin(fut.in_current_span()), Some(step));
		self.retry_at = Some(Instant::now() + delay);
	}

	/// The connection is lost and a new one is on its way: the first thing the event stream
	/// yields is that it was lost, and nothing queued from it comes after. Returns how long the
	/// first attempt waits.
	fn lose_connection(
		&mut self,
		reason: TemporaryDisconnectReason,
		could_send: bool,
		could_receive: bool,
	) -> Duration {
		let previous = self
			.connected
			.take()
			.filter(|(at, _)| at.elapsed() < STABLE_CONNECTION)
			.and_then(|(_, step)| step);
		let step = first_reconnect_step(reason, previous);
		let delay = first_wait(reason, step);
		self.schedule_reconnect(step, delay);
		lost_items(&mut self.stream_items, reason, delay, could_send, could_receive);
		delay
	}

	/// Adds a `return_code` to the command and returns if the corresponding
	/// answer is received. If an error occurs, the future will return an error.
	fn send_command_with_result(&mut self, packet: OutCommand) -> Result<MessageHandle> {
		self.update_on_outgoing_command(&packet);
		if let ConnectionState::Connected { con, .. } = &mut self.state {
			con.send_command_with_result(packet)
		} else {
			Err(Error::NotConnected)
		}
	}

	fn send_command(&mut self, packet: OutCommand) -> Result<()> {
		self.update_on_outgoing_command(&packet);
		if let ConnectionState::Connected { con, .. } = &mut self.state {
			con.send_command(packet)
		} else {
			Err(Error::NotConnected)
		}
	}

	/// Update for outgoing commands.
	///
	/// Updates subscription and muted state.
	///
	/// Muted state needs to be handled at the following places:
	/// - Outgoing packet to change mute/away state: Immediately apply and add book event, update
	///   CanTalk, save in ConnectOptions
	/// - Incoming event to change channel/own name, edit current channel/own client permissions,
	///   server settings: Update CanTalk/Play, save in ConnectOptions
	/// - Incoming packet to change mute/away state: Ignore for own client
	/// - Connect, temporary disconnect: Update CanTalk/Play
	fn update_on_outgoing_command(&mut self, cmd: &OutCommand) {
		if let ConnectionState::Connected { con, book } = &mut self.state {
			let (cmd_name, parser) = CommandParser::new(cmd.0.content());

			if cmd_name == b"channelsubscribeall" {
				con.subscribed = true;
				subscribe_own_channel(book);
			} else if cmd_name == b"channelunsubscribeall" {
				con.subscribed = false;
			} else if cmd_name == b"clientupdate" {
				let prev_can_send = Self::intern_can_send_audio(book, &self.options);
				let prev_can_receive = Self::intern_can_receive_audio(book, &self.options);
				let mut own_client = book.clients.get_mut(&book.own_client);
				let mut has_away_message = false;
				let mut has_is_away = false;
				let mut events = Vec::new();

				for arg in parser {
					if let CommandItem::Argument(arg) = arg {
						macro_rules! set_prop {
							($prop:ident, $event:ident, $event_value:ident) => {
								self.options.$prop = arg.value().get_raw() == b"1";
								if let Some(own_client) = &mut own_client {
									if own_client.$prop != self.options.$prop {
										let old = own_client.$prop;
										own_client.$prop = self.options.$prop;
										events.push(events::Event::PropertyChanged {
											id: events::PropertyId::$event(own_client.id),
											old: events::PropertyValue::$event_value(old),
											invoker: None,
											extra: Default::default(),
										});
									}
								}
							};
						}

						match arg.name() {
							b"client_input_muted" => {
								set_prop!(input_muted, ClientInputMuted, Bool);
							}
							b"client_output_muted" => {
								set_prop!(output_muted, ClientOutputMuted, Bool);
							}
							b"client_away" => {
								if arg.value().get_raw() == b"1" {
									if !has_away_message {
										self.options.away = Some("".into());
									}
								} else {
									self.options.away = None;
								}
								has_is_away = true;
							}
							b"client_away_message" => {
								if has_is_away && self.options.away.is_some() {
									match arg.value().get_str() {
										Ok(r) => self.options.away = Some(r.to_string().into()),
										Err(error) => {
											warn!(%error, message = ?arg.value(),
												"Failed to parse sent away message");
										}
									}
									has_away_message = true;
								}
							}
							b"client_input_hardware" => {
								set_prop!(input_hardware_enabled, ClientInputHardwareEnabled, Bool);
							}
							b"client_output_hardware" => {
								set_prop!(
									output_hardware_enabled,
									ClientOutputHardwareEnabled,
									Bool
								);
							}
							_ => {}
						}
						if let Some(own_client) = &mut own_client {
							if own_client.away_message.as_deref()
								!= self.options.away.as_ref().map(|s| s.as_ref())
							{
								let old = mem::replace(
									&mut own_client.away_message,
									self.options.away.as_ref().map(|s| s.to_string()),
								);
								events.push(events::Event::PropertyChanged {
									id: events::PropertyId::ClientAwayMessage(own_client.id),
									old: events::PropertyValue::OptionString(old),
									invoker: None,
									extra: Default::default(),
								});
							}
						}
					}
				}

				if !events.is_empty() {
					self.stream_items.push_back(Ok(StreamItem::BookEvents(events)));
				}

				let new_can_send = Self::intern_can_send_audio(book, &self.options);
				let new_can_receive = Self::intern_can_receive_audio(book, &self.options);
				if new_can_send != prev_can_send {
					self.stream_items.push_back(Ok(StreamItem::AudioChange(
						AudioEvent::CanSendAudio(new_can_send),
					)));
				}
				if new_can_receive != prev_can_receive {
					self.stream_items.push_back(Ok(StreamItem::AudioChange(
						AudioEvent::CanReceiveAudio(new_can_receive),
					)));
				}
			}
		}
	}

	/// Cancels the computation to increase the identity level.
	///
	/// This function initiates the cancellation and immediately returns. It
	/// does not wait until the background thread quits.
	///
	/// Does nothing if the identity level is currently not increased.
	pub fn cancel_identity_level_increase(&mut self) {
		if let ConnectionState::IdentityLevelIncreasing { state, .. } = &mut self.state {
			*state.lock().unwrap() = IdentityIncreaseLevelState::Canceled;
		}
	}

	/// Get access to the raw connection.
	///
	/// Fails if the connection is currently not connected to the server.
	#[cfg(feature = "unstable")]
	pub fn get_tsproto_client(&self) -> Result<&client::Client> {
		if let ConnectionState::Connected { con, .. } = &self.state {
			Ok(&con.client)
		} else {
			Err(Error::NotConnected)
		}
	}

	/// Get access to the raw connection.
	///
	/// Fails if the connection is currently not connected to the server.
	#[cfg(feature = "unstable")]
	pub fn get_tsproto_client_mut(&mut self) -> Result<&mut client::Client> {
		if let ConnectionState::Connected { con, .. } = &mut self.state {
			Ok(&mut con.client)
		} else {
			Err(Error::NotConnected)
		}
	}

	/// Returns the public key of the server, fails if disconnected.
	#[cfg(feature = "unstable")]
	pub fn get_server_key(&self) -> Result<tsproto_types::crypto::EccKeyPubP256> {
		self.get_tsproto_client().and_then(|c| {
			if let Some(params) = &c.params {
				Ok(params.public_key.clone())
			} else {
				Err(Error::NotConnected)
			}
		})
	}

	/// Get the current state of clients and channels of this connection.
	///
	/// Fails if the connection is currently not connected to the server.
	pub fn get_state(&self) -> Result<&data::Connection> {
		if let ConnectionState::Connected { book, .. } = &self.state {
			Ok(book)
		} else {
			Err(Error::NotConnected)
		}
	}

	/// Disconnect from the server.
	///
	/// # Arguments
	/// - `options`: Either `None` or `DisconnectOptions`.
	///
	/// # Examples
	///
	/// Use default options:
	///
	/// ```no_run
	/// # use futures::prelude::*;
	/// # use tsclientlib::{Connection, DisconnectOptions, StreamItem};
	///
	/// # #[tokio::main]
	/// # async fn main() {
	/// let mut con = Connection::build("localhost").connect().unwrap();
	/// // Wait until connected
	/// con.events()
	///     // We are connected when we receive the first BookEvents
	///     .try_filter(|e| future::ready(matches!(e, StreamItem::BookEvents(_))))
	///     .next()
	///     .await
	///     .unwrap();
	///
	/// // Disconnect
	/// con.disconnect(DisconnectOptions::new()).unwrap();
	/// con.events().for_each(|_| future::ready(())).await;
	/// # }
	/// ```
	///
	/// Specify a reason and a quit message:
	///
	/// ```no_run
	/// # use futures::prelude::*;
	/// # use tsclientlib::{Connection, DisconnectOptions, Reason, StreamItem};
	///
	/// # #[tokio::main]
	/// # async fn main() {
	/// let mut con = Connection::build("localhost").connect().unwrap();
	/// // Wait until connected
	/// con.events()
	///     // We are connected when we receive the first BookEvents
	///     .try_filter(|e| future::ready(matches!(e, StreamItem::BookEvents(_))))
	///     .next()
	///     .await
	///     .unwrap();
	///
	/// // Disconnect
	/// let options = DisconnectOptions::new()
	///     .reason(Reason::Clientdisconnect)
	///     .message("Away for a while");
	/// con.disconnect(options).unwrap();
	/// con.events().for_each(|_| future::ready(())).await;
	/// # }
	/// ```
	pub fn disconnect(&mut self, options: DisconnectOptions) -> Result<()> {
		if let ConnectionState::Connected { con, book } = &mut self.state {
			let packet = book.disconnect(options);
			con.client.send_packet(packet.into_packet()).map_err(Error::SendPacket)?;
		}
		Ok(())
	}

	/// Drop the current connection and connect again with a new socket, for when packets aren't
	/// getting through and waiting for the timeout would take longer. The server is told we left,
	/// as far as that one packet gets there, so it doesn't keep showing us twice.
	///
	/// Yields [`StreamItem::DisconnectedTemporarily`] with
	/// [`TemporaryDisconnectReason::Requested`]. While a reconnect waits for its next attempt,
	/// makes that attempt now instead and yields a [`StreamItem::NextReconnect`] with no delay.
	/// An attempt that is under way starts over the same way, unless it only just began.
	/// Does nothing during a first connect without [`ConnectOptions::keep_trying`].
	pub fn reconnect(&mut self) {
		match &mut self.state {
			ConnectionState::Connected { con, book } => {
				let could_send = Self::intern_can_send_audio(book, &self.options);
				let could_receive = Self::intern_can_receive_audio(book, &self.options);
				let packet = book.disconnect(DisconnectOptions::new());
				if con.client.send_packet(packet.into_packet()).is_ok() {
					// Give the packet one chance to leave before the socket closes.
					let mut cx = std::task::Context::from_waker(futures::task::noop_waker_ref());
					let _ = con.client.poll_next_unpin(&mut cx);
				}
				let delay = self.lose_connection(
					TemporaryDisconnectReason::Requested,
					could_send,
					could_receive,
				);
				info!(retry_in = ?delay, "Reconnecting on request");
			}
			ConnectionState::Connecting(_, Some(step))
				if self.retry_at.is_none_or(|at| can_start_over(at, Instant::now())) =>
			{
				let step = *step;
				info!("Reconnecting now instead of waiting on");
				self.schedule_reconnect(step, Duration::ZERO);
				self.stream_items.push_back(Ok(StreamItem::NextReconnect {
					delay: Duration::ZERO,
					failed: None,
				}));
			}
			_ => {}
		}
	}

	/// Be `identity` on the server from the next connection on, which [`Connection::reconnect`]
	/// makes at once.
	pub fn set_identity(&mut self, identity: Identity) {
		self.options.identity = Some(identity);
	}

	/// Send audio to the server.
	///
	/// This function does only accept `Voice` and `VoiceWhisper` packets. Commands should be send
	/// with [`command.send(&mut connection)`](OutCommandExt::send) or
	/// [`command.send_with_result(&mut connection)`](OutCommandExt::send_with_result).
	///
	/// # Examples
	///
	/// ```no_run
	/// # let con: tsclientlib::Connection = panic!();
	/// use tsproto_packets::packets::{AudioData, CodecType, OutAudio};
	/// let codec = CodecType::OpusVoice;
	/// // Send an empty packet to signal audio end
	/// let packet = OutAudio::new(&AudioData::C2S { id: 0, codec, data: &[] });
	/// con.send_audio(packet).unwrap();
	/// ```
	pub fn send_audio(&mut self, packet: OutPacket) -> Result<()> {
		assert!(
			[PacketType::Voice, PacketType::VoiceWhisper].contains(&packet.header().packet_type()),
			"Can only send audio packets with send_audio"
		);
		if let ConnectionState::Connected { con, book } = &mut self.state {
			// A whisper gets out of a channel we may not talk in.
			if packet.header().packet_type() == PacketType::Voice
				&& !Self::intern_can_send_audio(book, &self.options)
			{
				// The packet that ends what was being said goes out after the mute.
				let span = self.span.clone();
				debug!(parent: span, "Sending audio while muted");
			}
			con.client.send_packet(packet).map_err(Error::SendPacket)?;
			Ok(())
		} else {
			Err(Error::NotConnected)
		}
	}

	/// Download a file from a channel of the connected TeamSpeak server.
	///
	/// Returns the size of the file and a tcp stream of the requested file.
	///
	/// # Examples
	/// Download an icon.
	///
	/// ```no_run
	/// # use tsclientlib::ChannelId;
	/// # let con: tsclientlib::Connection = panic!();
	/// # let id = 0;
	/// let handle_future = con.download_file(ChannelId(0), &format!("/icon_{}", id), None, None);
	/// # // TODO Show rest of download
	/// ```
	pub fn download_file(
		&mut self,
		channel_id: ChannelId,
		path: &str,
		channel_password: Option<&str>,
		seek_position: Option<u64>,
	) -> Result<FiletransferHandle> {
		if let ConnectionState::Connected { con, .. } = &mut self.state {
			con.download_file(channel_id, path, channel_password, seek_position)
		} else {
			Err(Error::NotConnected)
		}
	}

	/// Upload a file to a channel of the connected TeamSpeak server.
	///
	/// Returns the size of the part which is already uploaded (when resume is
	/// specified) and a tcp stream where the requested file should be uploaded.
	///
	/// # Examples
	/// Upload an avatar.
	///
	/// ```no_run
	/// # use tsclientlib::ChannelId;
	/// # let con: tsclientlib::Connection = panic!();
	/// # let size = 0;
	/// let handle_future = con.upload_file(ChannelId(0), "/avatar", None, size, true, false);
	/// # // TODO Show rest of upload
	/// ```
	pub fn upload_file(
		&mut self,
		channel_id: ChannelId,
		path: &str,
		channel_password: Option<&str>,
		size: u64,
		overwrite: bool,
		resume: bool,
	) -> Result<FiletransferHandle> {
		if let ConnectionState::Connected { con, .. } = &mut self.state {
			con.upload_file(channel_id, path, channel_password, size, overwrite, resume)
		} else {
			Err(Error::NotConnected)
		}
	}

	/// Get statistics about the network connection.
	///
	/// # Example
	/// Get the fraction of packets that are currently lost.
	///
	/// ```no_run
	/// # let con: tsclientlib::Connection = panic!();
	/// let loss: f32 = con.get_network_stats().unwrap().get_packetloss();
	/// ```
	///
	/// # Error
	/// Returns an error if currently not connected.
	pub fn get_network_stats(&self) -> Result<&ConnectionStats> {
		if let ConnectionState::Connected { con, .. } = &self.state {
			Ok(&con.client.resender.stats)
		} else {
			Err(Error::NotConnected)
		}
	}

	/// Where the server is, or was when we last connected.
	pub fn get_server_address(&self) -> Option<SocketAddr> {
		self.known.as_ref().map(|(addr, _)| *addr)
	}

	/// We entered `channel` with this password: use it when we come back there after a lost
	/// connection. It is forgotten when we leave the channel.
	pub fn remember_channel_password<S: Into<Cow<'static, str>>>(
		&mut self,
		channel: ChannelId,
		password: S,
	) {
		self.options.channel = Some(format!("/{}", channel.0).into());
		self.options.channel_password = Some(password.into());
	}

	/// How long ago the server last answered something. It answers a ping every second, so a few
	/// seconds of silence mean packets are not getting through, well before the connection
	/// times out. Voice and events it sends in the meantime don't count: they can still arrive
	/// while nothing of ours does.
	///
	/// # Error
	/// Returns an error if currently not connected.
	pub fn get_server_silence(&self) -> Result<Duration> {
		if let ConnectionState::Connected { con, .. } = &self.state {
			Ok(con.client.resender.silent_for())
		} else {
			Err(Error::NotConnected)
		}
	}

	/// If this client can send audio or is muted.
	///
	/// If the client is muted, the server will drop any sent audio packets. A client counts as
	/// muted if input or output is muted or the talk power is less than the needed talk power in
	/// the current channel, but not for being away. Temporary disconnects also count as mutes.
	///
	/// If this changes, the [`AudioEvent::CanSendAudio`] event is emitted.
	pub fn can_send_audio(&self) -> bool {
		if let ConnectionState::Connected { book, .. } = &self.state {
			Self::intern_can_send_audio(book, &self.options)
		} else {
			false
		}
	}

	fn intern_can_send_audio(book: &data::Connection, options: &ConnectOptions) -> bool {
		if let Some(own_client) = book.clients.get(&book.own_client) {
			if own_client.input_muted
				|| !own_client.input_hardware_enabled
				|| own_client.output_muted
				|| !own_client.output_hardware_enabled
			{
				return false;
			}
			if let Some(own_channel) = book.channels.get(&own_client.channel) {
				if let Some(needed_talk_power) = own_channel.needed_talk_power {
					return own_client.talk_power_granted
						|| own_client.talk_power >= needed_talk_power;
				}
			}
			true
		} else {
			!options.input_muted
				&& options.input_hardware_enabled
				&& !options.output_muted
				&& options.output_hardware_enabled
		}
	}

	/// If this client can receive audio or the output is muted.
	///
	/// This will return `false` if the client is currently not connected to the server.
	/// Audio packets might still be received but should not be played.
	///
	/// If this changes, the [`AudioEvent::CanReceiveAudio`] event is emitted.
	pub fn can_receive_audio(&self) -> bool {
		if let ConnectionState::Connected { book, .. } = &self.state {
			Self::intern_can_receive_audio(book, &self.options)
		} else {
			false
		}
	}

	fn intern_can_receive_audio(book: &data::Connection, options: &ConnectOptions) -> bool {
		if let Some(own_client) = book.clients.get(&book.own_client) {
			!own_client.output_muted
				&& !own_client.output_only_muted
				&& own_client.output_hardware_enabled
		} else {
			!options.output_muted && options.output_hardware_enabled
		}
	}

	/// If the current channel (and server) allow unencrypted voice packets.
	///
	/// For whisper packets, only the server setting is checked.
	#[cfg(feature = "audio")]
	fn intern_can_receive_unencrypted_audio(book: &data::Connection, whisper: bool) -> bool {
		match book.server.codec_encryption_mode {
			CodecEncryptionMode::ForcedOn => false,
			CodecEncryptionMode::ForcedOff => true,
			CodecEncryptionMode::PerChannel => {
				if whisper {
					return true;
				}
				if let Some(own_client) = book.clients.get(&book.own_client) {
					if let Some(own_channel) = book.channels.get(&own_client.channel) {
						return own_channel.is_unencrypted.unwrap_or(true);
					}
				}
				true
			}
		}
	}

	fn poll_next(&mut self, cx: &mut Context) -> Poll<Option<Result<StreamItem>>> {
		let _span = self.span.clone().entered();
		if let Some(item) = self.stream_items.pop_front() {
			return Poll::Ready(Some(item));
		}
		match &mut self.state {
			ConnectionState::Connecting(fut, reconnect) => match fut.poll_unpin(cx) {
				Poll::Pending => Poll::Pending,
				Poll::Ready(Err(Error::IdentityLevel(level))) => {
					let reconnect = *reconnect;
					if let Err(e) = self.increase_identity_level(level, reconnect) {
						return Poll::Ready(Some(Err(e)));
					}
					Poll::Ready(Some(Ok(StreamItem::IdentityLevelIncreasing(level))))
				}
				Poll::Ready(Err(e)) => {
					if let Some(step) = *reconnect {
						if retry_reconnect(&e) && (self.known.is_some() || !turned_away(&e)) {
							let next = next_reconnect_step(step);
							let delay = reconnect_wait(next);
							// A warning, as the drop was, so the app's log has the server's own
							// words: at most one line a minute once the waits are long.
							warn!(error = %e, retry_in = ?delay, "Reconnect failed, trying again");
							self.schedule_reconnect(next, delay);
							return Poll::Ready(Some(Ok(StreamItem::NextReconnect {
								delay,
								failed: Some(e),
							})));
						}
					}
					self.retry_at = None;
					Poll::Ready(Some(Err(e)))
				}
				Poll::Ready(Ok((client, book))) => {
					self.connected = Some((Instant::now(), *reconnect));
					self.retry_at = None;
					self.known = client.params.as_ref().map(|params| {
						(client.address, UidBuf(params.public_key.get_uid_no_base64()))
					});
					let con = ConnectedConnection {
						client,
						cur_return_code: 0,
						cur_filetransfer_id: 0,
						subscribed: false,
						filetransfers: Default::default(),
						connection_time: OffsetDateTime::now_utc(),
					};
					if Self::intern_can_send_audio(&book, &self.options) {
						self.stream_items
							.push_back(Ok(StreamItem::AudioChange(AudioEvent::CanSendAudio(true))));
					}
					if Self::intern_can_receive_audio(&book, &self.options) {
						self.stream_items.push_back(Ok(StreamItem::AudioChange(
							AudioEvent::CanReceiveAudio(true),
						)));
					}
					self.state = ConnectionState::Connected { con, book };
					Poll::Ready(Some(Ok(StreamItem::BookEvents(vec![
						events::Event::PropertyAdded {
							id: events::PropertyId::Server,
							invoker: None,
							extra: Default::default(),
						},
					]))))
				}
			},
			ConnectionState::IdentityLevelIncreasing { recv, reconnect, .. } => {
				match recv.poll_unpin(cx) {
					Poll::Pending => Poll::Pending,
					Poll::Ready(Err(_)) => {
						Poll::Ready(Some(Err(Error::IdentityLevelIncreaseFailedThread)))
					}
					Poll::Ready(Ok(identity)) => {
						let reconnect = *reconnect;
						self.options.identity = Some(identity);
						let fut =
							Self::connect(self.options.clone(), self.known.clone(), Duration::ZERO);
						self.state =
							ConnectionState::Connecting(Box::pin(fut.in_current_span()), reconnect);
						Poll::Ready(Some(Ok(StreamItem::IdentityLevelIncreased)))
					}
				}
			}
			ConnectionState::Connected { con, book } => match loop {
				match con.client.poll_next_unpin(cx) {
					Poll::Pending => break Poll::Pending,
					Poll::Ready(None) => break Poll::Ready(None),
					Poll::Ready(Some(Err(e))) => {
						// Check if we were disconnecting
						let state = con.client.resender.get_state();
						if state == ResenderState::Disconnected
							|| state == ResenderState::Disconnecting
						{
							break Poll::Ready(None);
						}

						if let Some(reason) = temporary_disconnect(&e) {
							// Reconnect on a timeout or a network error
							let could_send = Self::intern_can_send_audio(book, &self.options);
							let could_receive = Self::intern_can_receive_audio(book, &self.options);
							let delay = self.lose_connection(reason, could_send, could_receive);
							warn!(error = %e, retry_in = ?delay, "Connection failed, reconnecting");
							return Poll::Ready(self.stream_items.pop_front());
						} else {
							break Poll::Ready(Some(Err(Error::ConnectionFailed(e))));
						}
					}
					Poll::Ready(Some(Ok(item))) => match item {
						ProtoStreamItem::Error(error) => {
							warn!(%error, "Connection got a non-fatal error");
						}
						#[cfg(feature = "audio")]
						ProtoStreamItem::Audio(audio) => {
							if !Self::intern_can_receive_audio(book, &self.options) {
								info!("Received audio packet while output is muted, ignoring");
							} else {
								let encrypted = !audio
									.data()
									.packet()
									.header()
									.flags()
									.contains(tsproto_packets::packets::Flags::UNENCRYPTED);
								let whisper = audio.data().packet().header().packet_type()
									== PacketType::VoiceWhisper;
								if encrypted
									|| Self::intern_can_receive_unencrypted_audio(book, whisper)
								{
									return Poll::Ready(Some(Ok(StreamItem::Audio(audio))));
								} else {
									info!(
										"Received unencrypted audio packet but only encrypted \
										 packets are allowed, ignoring"
									);
								}
							}
						}
						ProtoStreamItem::Command(cmd) => {
							let prev_can_send = Self::intern_can_send_audio(book, &self.options);
							let prev_can_receive =
								Self::intern_can_receive_audio(book, &self.options);
							if let Some(reason) = con.handle_command(
								book,
								&mut self.stream_items,
								&mut self.options,
								cmd,
							) {
								// What the shutdown queued (our own client leaving, everyone
								// else's) went with it.
								let delay =
									self.lose_connection(reason, prev_can_send, prev_can_receive);
								warn!(retry_in = ?delay, "Server shut down, reconnecting");
								return Poll::Ready(self.stream_items.pop_front());
							}

							let new_can_send = Self::intern_can_send_audio(book, &self.options);
							let new_can_receive =
								Self::intern_can_receive_audio(book, &self.options);
							if new_can_send != prev_can_send {
								self.stream_items.push_back(Ok(StreamItem::AudioChange(
									AudioEvent::CanSendAudio(new_can_send),
								)));
							}
							if new_can_receive != prev_can_receive {
								self.stream_items.push_back(Ok(StreamItem::AudioChange(
									AudioEvent::CanReceiveAudio(new_can_receive),
								)));
							}
							if let Some(item) = self.stream_items.pop_front() {
								break Poll::Ready(Some(item));
							}
						}
						ProtoStreamItem::NetworkStatsUpdated => {
							return Poll::Ready(Some(Ok(StreamItem::NetworkStatsUpdated)));
						}
						_ => {}
					},
				}
			} {
				Poll::Ready(r) => Poll::Ready(r),
				Poll::Pending => {
					// Check file transfers
					let ft = con.filetransfers.iter_mut().enumerate().find_map(|(i, ft)| match ft
						.poll_unpin(cx)
					{
						Poll::Pending => None,
						Poll::Ready(r) => Some((i, r)),
					});
					if let Some((i, res)) = ft {
						let _ = con.filetransfers.remove(i);
						Poll::Ready(Some(Ok(res)))
					} else {
						Poll::Pending
					}
				}
			},
		}
	}
}

impl<T: OutMessageTrait> OutCommandExt for T {
	fn send_with_result(self, con: &mut Connection) -> Result<MessageHandle> {
		con.send_command_with_result(self.to_packet())
	}

	fn send(self, con: &mut Connection) -> Result<()> {
		con.send_command(self.to_packet())
	}
}

impl Drop for Connection {
	fn drop(&mut self) {
		self.cancel_identity_level_increase();
	}
}

impl<'a> Stream for EventStream<'a> {
	type Item = Result<StreamItem>;
	fn poll_next(mut self: Pin<&mut Self>, ctx: &mut Context) -> Poll<Option<Self::Item>> {
		self.0.poll_next(ctx)
	}
}

/// The return code and error id of an `error` reply whose id isn't in [`TsError`], which
/// `InMessage` can't parse. `None` for anything else, or a reply without a return code.
fn unknown_error_reply(raw: &[u8]) -> Option<(u16, u32)> {
	let text = std::str::from_utf8(raw).ok()?;
	let mut parts = text.split(' ');
	if parts.next()? != "error" {
		return None;
	}
	let (mut return_code, mut id) = (None, None);
	for part in parts {
		if let Some(value) = part.strip_prefix("return_code=") {
			return_code = value.parse().ok();
		} else if let Some(value) = part.strip_prefix("id=") {
			id = value.parse().ok();
		}
	}
	let id: u32 = id?;
	let known = <TsError as num_traits::FromPrimitive>::from_u32(id).is_some();
	if known {
		return None;
	}
	Some((return_code?, id))
}

impl ConnectedConnection {
	fn handle_command(
		&mut self,
		book: &mut data::Connection,
		stream_items: &mut VecDeque<Result<StreamItem>>,
		options: &mut ConnectOptions,
		cmd: InCommandBuf,
	) -> Option<TemporaryDisconnectReason> {
		let raw = cmd.data().packet().content();
		let name = raw.split(|byte| *byte == b' ').next().unwrap_or_default();
		let stream_command = name.starts_with(b"notifystream")
			|| name == b"notifyrespondjoinstreamrequest"
			|| name == b"notifyjoinstreamrequest";
		let streaming_flag = matches!(name, b"notifycliententerview" | b"notifyclientupdated")
			&& raw
				.windows(b"client_is_streaming=".len())
				.any(|part| part == b"client_is_streaming=");
		if (stream_command || streaming_flag) && raw.len() <= 128 * 1024 {
			if let (Ok(name), Ok(content)) = (std::str::from_utf8(name), std::str::from_utf8(raw)) {
				stream_items.push_back(Ok(StreamItem::StreamCommand {
					name: name.into(),
					content: content.into(),
				}));
			}
		}
		if stream_command {
			return None;
		}
		let msg = match InMessage::new(cmd.data().packet().header(), cmd.data().packet().content())
		{
			Ok(r) => r,
			Err(error) => {
				// TeamSpeak 6 answers with error ids this library doesn't list (0x1603 for a
				// stream that is already gone). The reply still settles the command it answers,
				// as a failure, instead of leaving it to wait until it times out.
				if let Some((return_code, id)) = unknown_error_reply(raw) {
					warn!(
						id,
						return_code, "Command failed with an error id this library doesn't know"
					);
					let result =
						Err(CommandError { error: TsError::Undefined, missing_permission: None });
					stream_items.push_back(Ok(StreamItem::MessageResult(
						MessageHandle(return_code),
						result,
					)));
				} else {
					warn!(%error, "Failed to parse message");
				}
				return None;
			}
		};

		let mut handled = true;
		if let InMessage::CommandError(msg) = &msg {
			// Handle error messages
			for msg in msg.iter() {
				if let Some(ret_code) = msg.return_code.as_ref().and_then(|r| r.parse().ok()) {
					let res = if msg.id == TsError::Ok {
						Ok(())
					} else {
						Err(CommandError {
							error: msg.id,
							missing_permission: msg.missing_permission_id,
						})
					};
					stream_items
						.push_back(Ok(StreamItem::MessageResult(MessageHandle(ret_code), res)));
				} else {
					handled = false;
				}
			}
		} else if let InMessage::FileDownload(msg) = &msg {
			for msg in msg.iter() {
				let ft_id = FiletransferHandle(msg.client_filetransfer_id);
				let ip = msg.ip.unwrap_or_else(|| self.client.address.ip());
				let addr = SocketAddr::new(ip, msg.port);
				let key = msg.filetransfer_key.clone();
				let size = msg.size;

				let fut = Box::new(async move {
					let addr = addr;
					let key = key;
					let mut stream =
						TcpStream::connect(&addr).await.map_err(Error::FiletransferIo)?;
					stream.write_all(key.as_bytes()).await.map_err(Error::FiletransferIo)?;
					stream.flush().await.map_err(Error::FiletransferIo)?;
					Ok(stream)
				})
				.map(move |res| match res {
					Ok(stream) => {
						StreamItem::FileDownload(ft_id, FileDownloadResult { size, stream })
					}
					Err(e) => StreamItem::FiletransferFailed(ft_id, e),
				});

				self.filetransfers.push(Box::pin(fut));
			}
		} else if let InMessage::FileUpload(msg) = &msg {
			for msg in msg.iter() {
				let ft_id = FiletransferHandle(msg.client_filetransfer_id);
				let ip = msg.ip.unwrap_or_else(|| self.client.address.ip());
				let addr = SocketAddr::new(ip, msg.port);
				let key = msg.filetransfer_key.clone();
				let seek_position = msg.seek_position;

				let fut = Box::new(async move {
					let addr = addr;
					let key = key;
					let mut stream =
						TcpStream::connect(&addr).await.map_err(Error::FiletransferIo)?;
					stream.write_all(key.as_bytes()).await.map_err(Error::FiletransferIo)?;
					stream.flush().await.map_err(Error::FiletransferIo)?;
					Ok(stream)
				})
				.map(move |res| match res {
					Ok(stream) => {
						StreamItem::FileUpload(ft_id, FileUploadResult { seek_position, stream })
					}
					Err(e) => StreamItem::FiletransferFailed(ft_id, e),
				});

				self.filetransfers.push(Box::pin(fut));
			}
		} else if let InMessage::FiletransferStatus(msg) = &msg {
			for msg in msg.iter() {
				let ft_id = FiletransferHandle(msg.client_filetransfer_id);
				let err = CommandError { error: msg.status, missing_permission: None };
				stream_items.push_back(Ok(StreamItem::FiletransferFailed(ft_id, err.into())));
			}
		} else if let InMessage::ClientConnectionInfoUpdateRequest(_) = &msg {
			// Answer with connection stats
			let stats = &self.client.resender.stats;
			let last_second_bytes = stats.get_last_second_bytes();
			let last_minute_bytes = stats.get_last_minute_bytes();
			let packet = c2s::OutSetConnectionInfoMessage::new(&mut iter::once(
				c2s::OutSetConnectionInfoPart {
					ping: stats.rtt.try_into().unwrap_or_else(|_| time::Duration::seconds(1)),
					ping_deviation: stats
						.rtt_dev
						.try_into()
						.unwrap_or_else(|_| time::Duration::seconds(1)),
					packets_sent_speech: stats.total_packets[PacketStat::OutSpeech as usize],
					packets_sent_keepalive: stats.total_packets[PacketStat::OutKeepalive as usize],
					packets_sent_control: stats.total_packets[PacketStat::OutControl as usize],
					bytes_sent_speech: stats.total_bytes[PacketStat::OutSpeech as usize],
					bytes_sent_keepalive: stats.total_bytes[PacketStat::OutKeepalive as usize],
					bytes_sent_control: stats.total_bytes[PacketStat::OutControl as usize],
					packets_received_speech: stats.total_packets[PacketStat::InSpeech as usize],
					packets_received_keepalive: stats.total_packets
						[PacketStat::InKeepalive as usize],
					packets_received_control: stats.total_packets[PacketStat::InControl as usize],
					bytes_received_speech: stats.total_bytes[PacketStat::InSpeech as usize],
					bytes_received_keepalive: stats.total_bytes[PacketStat::InKeepalive as usize],
					bytes_received_control: stats.total_bytes[PacketStat::InControl as usize],
					server_to_client_packetloss_speech: stats.get_packetloss_s2c_speech(),
					server_to_client_packetloss_keepalive: stats.get_packetloss_s2c_keepalive(),
					server_to_client_packetloss_control: stats.get_packetloss_s2c_control(),
					server_to_client_packetloss_total: stats.get_packetloss_s2c_total(),
					bandwidth_sent_last_second_speech: last_second_bytes
						[PacketStat::OutSpeech as usize]
						as u64,
					bandwidth_sent_last_second_keepalive: last_second_bytes
						[PacketStat::OutKeepalive as usize]
						as u64,
					bandwidth_sent_last_second_control: last_second_bytes
						[PacketStat::OutControl as usize]
						as u64,
					bandwidth_sent_last_minute_speech: last_minute_bytes
						[PacketStat::OutSpeech as usize]
						/ 60,
					bandwidth_sent_last_minute_keepalive: last_minute_bytes
						[PacketStat::OutKeepalive as usize]
						/ 60,
					bandwidth_sent_last_minute_control: last_minute_bytes
						[PacketStat::OutControl as usize]
						/ 60,
					bandwidth_received_last_second_speech: last_second_bytes
						[PacketStat::InSpeech as usize]
						as u64,
					bandwidth_received_last_second_keepalive: last_second_bytes
						[PacketStat::InKeepalive as usize]
						as u64,
					bandwidth_received_last_second_control: last_second_bytes
						[PacketStat::InControl as usize]
						as u64,
					bandwidth_received_last_minute_speech: last_minute_bytes
						[PacketStat::InSpeech as usize]
						/ 60,
					bandwidth_received_last_minute_keepalive: last_minute_bytes
						[PacketStat::InKeepalive as usize]
						/ 60,
					bandwidth_received_last_minute_control: last_minute_bytes
						[PacketStat::InControl as usize]
						/ 60,
				},
			));

			if let Err(e) = self.client.send_packet(packet.into_packet()) {
				stream_items.push_back(Err(Error::SendPacket(e)));
			}
		} else {
			let (mut events, book_handled) = match book.handle_command(&msg) {
				Ok(r) => r,
				Err(error) => {
					warn!(%error, "Failed to handle message");
					(Vec::new(), false)
				}
			};

			if let InMessage::ClientConnectionInfo(msg) = &msg {
				for msg in msg.iter() {
					if msg.client_id == book.own_client && msg.connected_time.is_none() {
						if let Some(own_client) = book.clients.get_mut(&book.own_client) {
							if let Some(connection_data) = &mut own_client.connection_data {
								connection_data.connected_time =
									Some(OffsetDateTime::now_utc() - self.connection_time);
							}
						}
					}
				}
			}

			handled = book_handled;
			self.client.hand_back_buffer(cmd.into_buffer());
			follow_away_messages(book, &msg, &mut events);
			if !events.is_empty() {
				// Ignore mute state update for own client
				let own_id = book.own_client;
				if let Some(own_client) = book.clients.get_mut(&own_id) {
					events.retain(|e| {
						if let events::Event::PropertyChanged { id, old, .. } = e {
							macro_rules! reset {
								($msg:ident, $obj:ident) => {
									if *id == events::PropertyId::$msg(own_id) {
										if let events::PropertyValue::Bool(b) = old {
											own_client.$obj = *b;
										}
										return false;
									}
								};
							}

							reset!(ClientInputMuted, input_muted);
							reset!(ClientOutputMuted, output_muted);
							reset!(ClientInputHardwareEnabled, input_hardware_enabled);
							reset!(ClientOutputHardwareEnabled, output_hardware_enabled);
							reset!(ClientOutputOnlyMuted, output_only_muted);

							if *id == events::PropertyId::ClientAwayMessage(own_id) {
								if let events::PropertyValue::OptionString(s) = old {
									own_client.away_message = s.clone();
								}
								return false;
							}
						}
						true
					});
				}

				if let InMessage::ClientEnterView(msg) = &msg {
					for msg in msg.iter().filter(|msg| msg.source_channel_id.0 != 0) {
						stream_items.push_back(Ok(StreamItem::CameFromChannel(msg.client_id)));
					}
				}
				stream_items.extend(sent_away(&msg).into_iter().map(Ok));
				stream_items.push_back(Ok(StreamItem::BookEvents(events)));
			}
		}

		if let InMessage::ChannelCreated(msg) = &msg {
			// Handle subscriptions
			// - If the client (server groups or permissions) change, he stays subscribed (even if he
			//   does not have the power anymore).
			// - If the channel is edited, the subscription status gets updated.
			// - If we enter a channel, we get subscribed but there is no notification that we are
			//   subscribed.
			// - If we leave a channel, there is a notification that we unsubscribed.
			// - If a new channel is created, we are not automatically subscribed.
			if self.subscribed {
				// Subscribe to new channels
				let packet = c2s::OutChannelSubscribeMessage::new(
					&mut msg
						.iter()
						.map(|msg| c2s::OutChannelSubscribePart { channel_id: msg.channel_id }),
				);
				if let Err(error) = self.client.send_packet(packet.into_packet()) {
					warn!(%error, "Failed to send channel subscribe packet");
				}
			}
		} else if let InMessage::ClientLeftView(msg) = &msg {
			// Handle server restarts
			for msg in msg.iter() {
				if msg.client_id == book.own_client
					&& matches!(
						msg.reason,
						Some(Reason::Serverstop) | Some(Reason::ClientdisconnectServerShutdown)
					) {
					return Some(TemporaryDisconnectReason::Serverstop);
				}
			}
		} else if let InMessage::ClientMoved(msg) = &msg {
			// Save channel switches in options
			for msg in msg.iter() {
				if msg.client_id == book.own_client && msg.target_channel_id.0 != 0 {
					options.move_to(msg.target_channel_id);
					break;
				}
			}
		} else if let InMessage::ClientUpdated(msg) = &msg {
			// Save name change in options
			for msg in msg.iter() {
				if msg.client_id == book.own_client {
					if let Some(name) = &msg.name {
						options.name = name.to_string().into();
					}
				}
			}
		}

		if !handled {
			stream_items.push_back(Ok(StreamItem::MessageEvent(msg)));
		}
		None
	}

	fn send_command_with_result(&mut self, mut packet: OutCommand) -> Result<MessageHandle> {
		let code = self.cur_return_code;
		self.cur_return_code += 1;
		write_return_code(&mut packet, code);

		self.send_command(packet).map(|_| MessageHandle(code))
	}

	fn send_command(&mut self, packet: OutCommand) -> Result<()> {
		self.client.send_packet(packet.into_packet()).map(|_| ()).map_err(Error::SendPacket)
	}

	fn download_file(
		&mut self,
		channel_id: ChannelId,
		path: &str,
		channel_password: Option<&str>,
		seek_position: Option<u64>,
	) -> Result<FiletransferHandle> {
		let ft_id = self.cur_filetransfer_id;
		self.cur_filetransfer_id += 1;
		let pass = channel_password
			.map(|p| tsproto_types::crypto::encode_password(p.as_bytes()))
			.unwrap_or_default();
		let packet = c2s::OutInitDownloadMessage::new(&mut iter::once(c2s::OutInitDownloadPart {
			client_filetransfer_id: ft_id,
			name: Cow::Borrowed(path),
			channel_id,
			channel_password: Cow::Borrowed(&pass),
			seek_position: seek_position.unwrap_or_default(),
			protocol: 1,
		}));

		self.send_command_with_result(packet).map(|_| FiletransferHandle(ft_id))
	}

	fn upload_file(
		&mut self,
		channel_id: ChannelId,
		path: &str,
		channel_password: Option<&str>,
		size: u64,
		overwrite: bool,
		resume: bool,
	) -> Result<FiletransferHandle> {
		let ft_id = self.cur_filetransfer_id;
		self.cur_filetransfer_id += 1;

		let pass = channel_password
			.map(|p| tsproto_types::crypto::encode_password(p.as_bytes()))
			.unwrap_or_default();
		let packet = c2s::OutInitUploadMessage::new(&mut iter::once(c2s::OutInitUploadPart {
			client_filetransfer_id: ft_id,
			name: Cow::Borrowed(path),
			channel_id,
			channel_password: Cow::Borrowed(&pass),
			overwrite,
			resume,
			size,
			protocol: 1,
		}));

		self.send_command_with_result(packet).map(|_| FiletransferHandle(ft_id))
	}
}

/// The configuration for creating a new connection.
///
/// # Example
///
/// ```
/// # use tsclientlib::Connection;
/// let config = Connection::build("localhost")
///     .name("MyUser")
///     .channel("Default Channel/Nested");
///
/// let con = Connection::new(config);
/// ```
#[derive(Clone, Debug)]
pub struct ConnectOptions {
	address: ServerAddress,
	local_address: Option<SocketAddr>,
	identity: Option<Identity>,
	server: Option<UidBuf>,
	name: Cow<'static, str>,
	version: Version,
	hardware_id: Cow<'static, str>,
	metadata: Cow<'static, str>,
	channel: Option<Cow<'static, str>>,
	channel_password: Option<Cow<'static, str>>,
	password: Option<Cow<'static, str>>,
	input_muted: bool,
	output_muted: bool,
	input_hardware_enabled: bool,
	output_hardware_enabled: bool,
	away: Option<Cow<'static, str>>,
	log_commands: bool,
	log_packets: bool,
	log_udp_packets: bool,
	keep_trying: bool,
	on_socket: Option<SocketHook>,
}

impl ConnectOptions {
	/// We are in this channel now. The password belonged to the one we came from.
	fn move_to(&mut self, channel: ChannelId) {
		let channel = format!("/{}", channel.0);
		if self.channel.as_deref() != Some(channel.as_str()) {
			self.channel_password = None;
		}
		self.channel = Some(channel.into());
	}

	/// Start creating the configuration of a new connection.
	///
	/// # Arguments
	/// The address of the server has to be supplied. The address can be a
	/// [`SocketAddr`](std::net::SocketAddr), a string or directly a [`ServerAddress`]. A string
	/// will automatically be resolved from all formats supported by TeamSpeak.
	/// For details, see [`resolver::resolve`].
	#[inline]
	// TODO Remove
	#[deprecated(since = "0.2.0", note = "Connection::build should be used instead")]
	pub fn new<A: Into<ServerAddress>>(address: A) -> Self {
		Connection::build(address)
	}

	/// Create the connection object from these options.
	///
	/// This function opens a new connection to a server. The connection needs to be polled for
	/// events to do something.
	///
	/// # Examples
	/// This will open a connection to the TeamSpeak server at `localhost`.
	///
	/// ```no_run
	/// # use futures::prelude::*;
	/// # use tsclientlib::{Connection, StreamItem};
	///
	/// # #[tokio::main]
	/// # async fn main() {
	///     let mut con = Connection::build("localhost").connect().unwrap();
	///     // Wait until connected
	///     con.events()
	///         // We are connected when we receive the first BookEvents
	///         .try_filter(|e| future::ready(matches!(e, StreamItem::BookEvents(_))))
	///         .next()
	///         .await
	///         .unwrap();
	/// # }
	/// ```
	pub fn connect(mut self) -> Result<Connection> {
		let span = info_span!("connection", addr = %self.address).entered();

		#[cfg(debug_assertions)]
		let profile = "Debug";
		#[cfg(not(debug_assertions))]
		let profile = "Release";

		info!(
			version = git_testament::render_testament!(TESTAMENT).as_str(),
			profile,
			tsproto_version = git_testament::render_testament!(tsproto::get_testament()).as_str(),
			"tsclientlib"
		);

		let mut stream_items = VecDeque::new();
		self.identity = Some(self.identity.take().unwrap_or_else(|| {
			// Create new ECDH key
			let id = Identity::create();
			// Send event
			stream_items.push_back(Ok(StreamItem::IdentityLevelIncreased));
			id
		}));

		// Try all addresses
		let fut = Connection::connect(self.clone(), None, Duration::ZERO);
		let step = self.keep_trying.then_some(0);

		Ok(Connection {
			state: ConnectionState::Connecting(Box::pin(fut.in_current_span()), step),
			span: span.exit(),
			options: self,
			stream_items,
			connected: None,
			retry_at: Some(Instant::now()),
			known: None,
		})
	}

	/// The address for the socket of our client
	///
	/// # Default
	/// The default is `0.0.0:0` when connecting to an IPv4 address and `[::]:0`
	/// when connecting to an IPv6 address.
	#[inline]
	pub fn local_address(mut self, local_address: SocketAddr) -> Self {
		self.local_address = Some(local_address);
		self
	}

	/// Set the identity of the user.
	///
	/// # Default
	/// A new identity is generated when connecting.
	#[inline]
	pub fn identity(mut self, identity: Identity) -> Self {
		self.identity = Some(identity);
		self
	}

	/// Check the identity of the server to be equal with the given uid.
	///
	/// If the public key of the server does not match this uid, the connection will be aborted.
	///
	/// # Default
	/// Allow the server to have any identity.
	#[inline]
	pub fn server(mut self, server: UidBuf) -> Self {
		self.server = Some(server);
		self
	}

	/// The name of the user.
	///
	/// # Default
	/// `TeamSpeakUser`
	#[inline]
	pub fn name<S: Into<Cow<'static, str>>>(mut self, name: S) -> Self {
		self.name = name.into();
		self
	}

	/// The displayed version of the client.
	///
	/// # Default
	/// `3.2.1 on Linux`
	#[inline]
	pub fn version(mut self, version: Version) -> Self {
		self.version = version;
		self
	}

	/// The client's metadata (`client_meta_data`), which other clients can read.
	///
	/// # Default
	/// Empty
	#[inline]
	pub fn metadata<S: Into<Cow<'static, str>>>(mut self, metadata: S) -> Self {
		self.metadata = metadata.into();
		self
	}

	/// The hardware ID (HWID) of the client.
	///
	/// # Default
	/// `923f136fb1e22ae6ce95e60255529c00,d13231b1bc33edfecfb9169cc7a63bcc`
	#[inline]
	pub fn hardware_id<S: Into<Cow<'static, str>>>(mut self, hwid: S) -> Self {
		self.hardware_id = hwid.into();
		self
	}

	/// Connect to a specific channel.
	///
	/// # Example
	/// ```
	/// # use tsclientlib::Connection;
	/// let opts = Connection::build("localhost").channel("Default Channel");
	/// ```
	///
	/// Connecting to a channel further down in the hierarchy.
	/// ```
	/// # use tsclientlib::Connection;
	/// let opts = Connection::build("localhost").channel("Default Channel/Nested");
	/// ```
	#[inline]
	pub fn channel<S: Into<Cow<'static, str>>>(mut self, path: S) -> Self {
		self.channel = Some(path.into());
		self
	}

	/// Connect to a specific channel.
	///
	/// Setting the channel id is equal to connecting to the channel `/<id>`.
	///
	/// # Example
	/// ```
	/// # use tsclientlib::{ChannelId, Connection};
	/// let opts = Connection::build("localhost").channel_id(ChannelId(2));
	/// ```
	#[inline]
	pub fn channel_id(mut self, channel: ChannelId) -> Self {
		self.channel = Some(format!("/{}", channel.0).into());
		self
	}

	/// Use a password for the given channel when connecting.
	///
	/// # Example
	/// ```
	/// # use tsclientlib::Connection;
	/// let opts = Connection::build("localhost")
	///     .channel("Secret Channel")
	///     .channel_password("My secret password");
	/// ```
	#[inline]
	pub fn channel_password<S: Into<Cow<'static, str>>>(mut self, pwd: S) -> Self {
		self.channel_password = Some(pwd.into());
		self
	}

	/// Use a server password when connecting.
	///
	/// # Example
	/// ```
	/// # use tsclientlib::Connection;
	/// let opts = Connection::build("localhost").password("My secret password");
	/// ```
	#[inline]
	pub fn password<S: Into<Cow<'static, str>>>(mut self, pwd: S) -> Self {
		self.password = Some(pwd.into());
		self
	}

	/// Connect to the server in a muted state.
	///
	/// # Example
	/// ```
	/// # use tsclientlib::Connection;
	/// let opts = Connection::build("localhost").input_muted(true);
	/// ```
	#[inline]
	pub fn input_muted(mut self, input_muted: bool) -> Self {
		self.input_muted = input_muted;
		self
	}

	/// Connect to the server with the output muted.
	///
	/// # Example
	/// ```
	/// # use tsclientlib::Connection;
	/// let opts = Connection::build("localhost").output_muted(true);
	/// ```
	#[inline]
	pub fn output_muted(mut self, output_muted: bool) -> Self {
		self.output_muted = output_muted;
		self
	}

	/// Connect to the server with input hardware disabled state.
	///
	/// # Example
	/// ```
	/// # use tsclientlib::Connection;
	/// let opts = Connection::build("localhost").input_hardware_enabled(true);
	/// ```
	#[inline]
	pub fn input_hardware_enabled(mut self, input_hardware_enabled: bool) -> Self {
		self.input_hardware_enabled = input_hardware_enabled;
		self
	}

	/// Connect to the server with output hardware disabled stat.
	///
	/// # Example
	/// ```
	/// # use tsclientlib::Connection;
	/// let opts = Connection::build("localhost").output_hardware_enabled(true);
	/// ```
	#[inline]
	pub fn output_hardware_enabled(mut self, output_hardware_enabled: bool) -> Self {
		self.output_hardware_enabled = output_hardware_enabled;
		self
	}

	/// Connect to the server with an away message.
	///
	/// # Example
	/// ```
	/// # use tsclientlib::Connection;
	/// let opts = Connection::build("localhost").away("Buying groceries");
	/// ```
	#[inline]
	pub fn away<S: Into<Cow<'static, str>>>(mut self, message: S) -> Self {
		self.away = Some(message.into());
		self
	}

	/// If the content of all commands should be written to the logger.
	///
	/// # Default
	/// `false`
	#[inline]
	pub fn log_commands(mut self, log_commands: bool) -> Self {
		self.log_commands = log_commands;
		self
	}

	/// If the content of all packets in high-level form should be written to
	/// the logger.
	///
	/// # Default
	/// `false`
	#[inline]
	pub fn log_packets(mut self, log_packets: bool) -> Self {
		self.log_packets = log_packets;
		self
	}

	/// If the content of all udp packets in byte-array form should be written
	/// to the logger.
	///
	/// # Default
	/// `false`
	#[inline]
	pub fn log_udp_packets(mut self, log_udp_packets: bool) -> Self {
		self.log_udp_packets = log_udp_packets;
		self
	}

	/// Whether a first connect that fails is tried again like a reconnect, with the same waits
	/// and a [`StreamItem::NextReconnect`] each time. A server that turns us away on purpose
	/// still ends it.
	///
	/// # Default
	/// `false`
	#[inline]
	pub fn keep_trying(mut self, keep_trying: bool) -> Self {
		self.keep_trying = keep_trying;
		self
	}

	/// Called with each new socket before anything is sent on it.
	#[inline]
	pub fn on_socket(mut self, hook: SocketHook) -> Self {
		self.on_socket = Some(hook);
		self
	}

	#[inline]
	pub fn get_address(&self) -> &ServerAddress {
		&self.address
	}
	#[inline]
	pub fn get_local_address(&self) -> Option<&SocketAddr> {
		self.local_address.as_ref()
	}
	#[inline]
	pub fn get_identity(&self) -> Option<&Identity> {
		self.identity.as_ref()
	}
	#[inline]
	pub fn get_server(&self) -> Option<&Uid> {
		self.server.as_deref()
	}
	#[inline]
	pub fn get_name(&self) -> &str {
		&self.name
	}
	#[inline]
	pub fn get_version(&self) -> &Version {
		&self.version
	}
	#[inline]
	pub fn get_hardware_id(&self) -> &str {
		&self.hardware_id
	}
	#[inline]
	pub fn get_channel(&self) -> Option<&str> {
		self.channel.as_ref().map(AsRef::as_ref)
	}
	#[inline]
	pub fn get_channel_password(&self) -> Option<&str> {
		self.channel_password.as_ref().map(AsRef::as_ref)
	}
	#[inline]
	pub fn get_password(&self) -> Option<&str> {
		self.password.as_ref().map(AsRef::as_ref)
	}
	#[inline]
	pub fn get_input_muted(&self) -> bool {
		self.input_muted
	}
	#[inline]
	pub fn get_output_muted(&self) -> bool {
		self.output_muted
	}
	#[inline]
	pub fn get_input_hardware_enabled(&self) -> bool {
		self.input_hardware_enabled
	}
	#[inline]
	pub fn get_output_hardware_enabled(&self) -> bool {
		self.output_hardware_enabled
	}
	#[inline]
	pub fn get_away(&self) -> Option<&str> {
		self.away.as_ref().map(AsRef::as_ref)
	}
	#[inline]
	pub fn get_log_commands(&self) -> bool {
		self.log_commands
	}
	#[inline]
	pub fn get_log_packets(&self) -> bool {
		self.log_packets
	}
	#[inline]
	pub fn get_log_udp_packets(&self) -> bool {
		self.log_udp_packets
	}
}
