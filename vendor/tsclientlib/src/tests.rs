use once_cell::sync::Lazy;
use ts_bookkeeping::messages::s2c::InMessage;
use tsproto_packets::packets::{Direction, Flags, OutCommand, OutPacket, PacketType};

static TRACING: Lazy<()> = Lazy::new(|| tracing_subscriber::fmt().with_test_writer().init());

pub(crate) fn create_logger() {
	Lazy::force(&TRACING);
}

fn parse_msg(msg: &str) -> InMessage {
	let header = OutPacket::new_with_dir(Direction::S2C, Flags::empty(), PacketType::Command);

	InMessage::new(&header.header(), msg.as_bytes()).unwrap()
}

#[test]
fn an_error_reply_with_an_unknown_id_still_settles_its_command() {
	assert_eq!(
		crate::unknown_error_reply(b"error id=5635 msg=stream\\snot\\sfound return_code=17"),
		Some((17, 5635))
	);
	// One the library knows is parsed as usual, and other commands are left alone.
	assert_eq!(crate::unknown_error_reply(b"error id=0 msg=ok return_code=17"), None);
	assert_eq!(crate::unknown_error_reply(b"error id=5635 msg=no\\scode"), None);
	assert_eq!(crate::unknown_error_reply(b"notifystreamstopped id=5635"), None);
}

#[test]
fn the_return_code_goes_into_the_first_part() {
	let written = |parts: &[u16]| {
		let mut packet =
			OutCommand::new(Direction::C2S, Flags::empty(), PacketType::Command, "clientmove");
		packet.write_arg("cid", &4);
		for (index, part) in parts.iter().enumerate() {
			if index > 0 {
				packet.start_new_part();
			}
			packet.write_arg("clid", part);
		}
		crate::write_return_code(&mut packet, 17);
		String::from_utf8(packet.0.content().to_vec()).unwrap()
	};
	assert_eq!(written(&[1]), "clientmove cid=4 clid=1 return_code=17");
	assert_eq!(written(&[1, 2, 3]), "clientmove cid=4 clid=1 return_code=17|clid=2|clid=3");
}

/// How a server greets us. We are 1.
fn initserver(icon: &str) -> InMessage {
	parse_msg(&format!(
		r#"initserver virtualserver_name=TeamSpeak\s]I[\sServer virtualserver_welcomemessage=Welcome\sto\sTeamSpeak,\scheck\s[URL]www.teamspeak.com[\/URL]\sfor\slatest\sinformation virtualserver_platform=Linux virtualserver_version=3.11.0\s[Build:\s1578903157] virtualserver_maxclients=32 virtualserver_created=1571572631 virtualserver_codec_encryption_mode=2 virtualserver_hostmessage virtualserver_hostmessage_mode=0 virtualserver_default_server_group=8 virtualserver_default_channel_group=8 virtualserver_hostbanner_url virtualserver_hostbanner_gfx_url virtualserver_hostbanner_gfx_interval=0 virtualserver_priority_speaker_dimm_modificator=-18.0000 virtualserver_id=1 virtualserver_hostbutton_tooltip virtualserver_hostbutton_url virtualserver_hostbutton_gfx_url virtualserver_name_phonetic virtualserver_ip=0.0.0.0,\s:: virtualserver_ask_for_privilegekey=0 virtualserver_hostbanner_mode=0 virtualserver_channel_temp_delete_delay_default=0 virtualserver_nickname client_nickname=TeamSpeakUser client_version=3.?.?\s[Build:\s5680278000] client_platform=Windows client_input_muted=0 client_output_muted=0 client_outputonly_muted=0 client_input_hardware=1 client_output_hardware=1 client_default_channel client_default_channel_password client_server_password client_meta_data client_version_sign=DX5NIYLvfJEUjuIbCidnoeozxIDRRkpq3I9vVMBmE9L2qnekOoBzSenkzsg2lC9CMv8K5hkEzhr2TYUYSwUXCg== client_security_hash client_key_offset=354 client_away=0 client_away_message client_nickname_phonetic client_default_token client_badges client_myteamspeak_id client_integrations client_active_integrations_info client_myteamspeak_avatar client_signed_badges acn=TeamSpeakUser aclid=1 pv=7 client_talk_power=75 client_needed_serverquery_view_power=75 virtualserver_icon_id={}"#,
		icon
	))
}

fn test_iconid(input: &str, expected: u32) {
	create_logger();

	if let InMessage::InitServer(list) = initserver(input) {
		let cmd = list.iter().next().unwrap();
		assert_eq!(cmd.icon, ts_bookkeeping::IconId(expected));
	} else {
		panic!("Failed to parse as initserver");
	}
}

#[test]
fn normal_iconid() {
	test_iconid("96136942", 96136942);
}

#[test]
fn negative_iconid() {
	test_iconid("-96136942", 4198830354);
}

#[test]
fn big_iconid() {
	test_iconid("18446744073225738240", 3811153920);
}

fn network_error() -> tsproto::client::Error {
	// WSAENOBUFS: Windows ran out of UDP ports or socket buffers.
	tsproto::client::Error::TsProto(tsproto::Error::Network(std::io::Error::from_raw_os_error(
		10055,
	)))
}

#[test]
fn network_error_disconnects_temporarily() {
	assert!(matches!(
		crate::temporary_disconnect(&network_error()),
		Some(crate::TemporaryDisconnectReason::Network(_))
	));
	assert!(matches!(
		crate::temporary_disconnect(&tsproto::client::Error::TsProto(tsproto::Error::Timeout(
			"ping"
		))),
		Some(crate::TemporaryDisconnectReason::Timeout("ping"))
	));
	assert!(crate::temporary_disconnect(&tsproto::client::Error::ConnectionEnd).is_none());
}

#[test]
fn reconnect_retries_while_the_network_is_unusable() {
	let failed =
		|error| crate::Error::ConnectFailed { address: "server".into(), errors: vec![error] };
	assert!(crate::retry_reconnect(&failed(crate::Error::Connect(network_error()))));
	assert!(crate::retry_reconnect(&failed(crate::Error::Io(std::io::Error::from_raw_os_error(
		10055
	)))));
	assert!(crate::retry_reconnect(&failed(crate::Error::Connect(
		tsproto::client::Error::TsProto(tsproto::Error::Timeout("init"))
	))));
	// A server going down or coming up closes the connection or never sends initserver.
	assert!(crate::retry_reconnect(&failed(crate::Error::Connect(
		tsproto::client::Error::ConnectionEnd
	))));
	assert!(crate::retry_reconnect(&failed(crate::Error::InitserverTimeout)));
	// The name resolved to nothing, as DNS does while the internet is down: try again.
	assert!(crate::retry_reconnect(&crate::Error::ConnectFailed {
		address: "server".into(),
		errors: Vec::new()
	}));
}

#[test]
fn reconnect_retries_a_server_that_is_restarting_but_not_one_that_turned_us_away() {
	use crate::TsError;
	for answer in [
		TsError::ServerIsBooting,
		TsError::ServerIsNotRunning,
		TsError::ServerIsShuttingDown,
		TsError::AccountingNotStarted,
		TsError::ServerMaxclientsReached,
		// The connection we lost is still there until the server notices.
		TsError::ClientTooManyClonesConnected,
	] {
		assert!(crate::retry_reconnect(&crate::Error::ConnectTs(answer)), "{:?}", answer);
	}
	for answer in
		[TsError::ServerInvalidPassword, TsError::ConnectFailedBanned, TsError::BanFlooding]
	{
		assert!(!crate::retry_reconnect(&crate::Error::ConnectTs(answer)), "{:?}", answer);
	}
	assert!(!crate::retry_reconnect(&crate::Error::IdentityLevelCorrupted { needed: 9, have: 9 }));
	// One address refusing on purpose is enough to stop.
	assert!(!crate::retry_reconnect(&crate::Error::ConnectFailed {
		address: "server".into(),
		errors: vec![
			crate::Error::InitserverTimeout,
			crate::Error::ConnectTs(TsError::ServerInvalidPassword)
		],
	}));
}

fn ladder(start: usize, steps: usize) -> Vec<u64> {
	std::iter::successors(Some(start), |&step| Some(crate::next_reconnect_step(step)))
		.take(steps)
		.map(crate::reconnect_delay)
		.map(|delay| delay.as_secs())
		.collect()
}

#[test]
fn reconnect_waits_longest_for_a_server_that_shut_down() {
	use std::time::Duration;
	let network = crate::first_reconnect_step(
		crate::TemporaryDisconnectReason::Network(std::io::ErrorKind::Other),
		None,
	);
	assert_eq!(crate::reconnect_delay(network), Duration::from_secs(1));
	assert_eq!(ladder(network, 6), [1, 2, 5, 10, 10, 10]);

	// A timeout came after half a minute without an answer, which was wait enough.
	let timeout =
		crate::first_reconnect_step(crate::TemporaryDisconnectReason::Timeout("ping"), None);
	assert_eq!(crate::reconnect_delay(timeout), Duration::from_secs(1));
	// A server that just shut down gets 10 seconds to come back.
	let stopped = crate::first_reconnect_step(crate::TemporaryDisconnectReason::Serverstop, None);
	assert_eq!(crate::reconnect_delay(stopped), Duration::from_secs(10));
}

#[test]
fn a_server_that_stays_down_is_asked_every_quarter_minute() {
	let start = crate::first_reconnect_step(crate::TemporaryDisconnectReason::Serverstop, None);
	assert_eq!(ladder(start, 7), [10, 10, 10, 15, 15, 15, 15]);
	// With what is added at random, no wait is longer than 20 seconds.
	assert!(crate::RECONNECT_DELAYS.iter().all(|delay| delay.mul_f64(1.25).as_secs() < 20));
}

#[test]
fn a_connection_that_drops_again_soon_goes_on_to_longer_delays() {
	use crate::TemporaryDisconnectReason::{Network, Requested, Serverstop, Timeout};
	// It came back at the last 10 s step and fell over within a minute: the next wait is longer.
	assert_eq!(
		crate::reconnect_delay(crate::first_reconnect_step(Serverstop, Some(5))).as_secs(),
		15
	);
	assert_eq!(
		crate::reconnect_delay(crate::first_reconnect_step(Timeout("ping"), Some(6))).as_secs(),
		15
	);
	// Back at the first try: the ladder still moves on rather than starting over.
	assert_eq!(crate::first_reconnect_step(Serverstop, Some(3)), 4);
	assert_eq!(crate::first_reconnect_step(Network(std::io::ErrorKind::Other), Some(0)), 1);
	// Asked for, it is at once.
	assert_eq!(crate::first_reconnect_step(Requested, Some(5)), 0);
	assert_eq!(crate::first_wait(Requested, 0), std::time::Duration::ZERO);
	assert!(crate::first_wait(Timeout("ping"), 0) >= crate::reconnect_delay(0));
}

#[test]
fn reconnecting_now_replaces_a_wait_or_an_attempt_but_not_one_that_just_began() {
	use std::time::{Duration, Instant};
	let now = Instant::now();
	assert!(crate::can_start_over(now + Duration::from_secs(9), now));
	assert!(!crate::can_start_over(now, now));
	assert!(!crate::can_start_over(now, now + Duration::from_millis(900)));
	assert!(crate::can_start_over(now, now + Duration::from_secs(1)));
}

/// What a stand-in for a server does with an attempt, and after how many milliseconds.
#[derive(Clone, Copy)]
enum Answer {
	Connects(u64),
	/// Another server lives at the address.
	Another(u64),
	Refuses(u64),
	Silent,
}

fn addr(last: u8) -> std::net::SocketAddr {
	std::net::SocketAddr::from(([10, 0, 0, last], 9987))
}

/// Connects with `known` as the last address, a lookup that finds `found` (each after so many
/// milliseconds) and servers at some addresses. Returns the address that worked, how many
/// milliseconds everything took, and the addresses that were tried.
async fn connect_among(
	known: Option<u8>,
	found: &[(u64, u8)],
	servers: &[(u8, Answer)],
) -> (crate::Result<u8>, u128, Vec<(u8, bool)>) {
	use futures::prelude::*;
	use std::time::Duration;
	use tokio::time::{sleep, sleep_until, Instant};
	let start = Instant::now();
	let resolved = futures::stream::iter(found.to_vec()).then(move |(ms, last)| async move {
		sleep_until(start + Duration::from_millis(ms)).await;
		Ok(addr(last))
	});
	let tried = std::cell::RefCell::new(Vec::new());
	let res =
		crate::try_addresses("server".into(), known.map(addr), resolved, |address, at_known| {
			let last = (1..=9).find(|&last| addr(last) == address).unwrap();
			tried.borrow_mut().push((last, at_known));
			let answer = servers.iter().find(|(server, _)| *server == last).unwrap().1;
			async move {
				match answer {
					Answer::Connects(ms) => {
						sleep(Duration::from_millis(ms)).await;
						Ok(last)
					}
					Answer::Another(ms) => {
						sleep(Duration::from_millis(ms)).await;
						if at_known {
							Err(crate::Error::ServerUidMismatch(crate::UidBuf(Vec::new())))
						} else {
							Ok(last)
						}
					}
					Answer::Refuses(ms) => {
						sleep(Duration::from_millis(ms)).await;
						Err(crate::Error::ConnectTs(crate::TsError::ServerInvalidPassword))
					}
					Answer::Silent => {
						sleep(Duration::from_secs(5)).await;
						Err(crate::Error::InitserverTimeout)
					}
				}
			}
		})
		.await;
	(res, start.elapsed().as_millis(), tried.into_inner())
}

#[tokio::test(start_paused = true)]
async fn the_last_address_is_tried_without_waiting_for_the_lookup() {
	let (res, took, tried) =
		connect_among(Some(1), &[(4000, 1)], &[(1, Answer::Connects(30))]).await;
	assert_eq!((res.unwrap(), took), (1, 30));
	assert_eq!(tried, [(1, true)]);
	// Without one, the lookup comes first.
	let (res, took, _) = connect_among(None, &[(4000, 1)], &[(1, Answer::Connects(30))]).await;
	assert_eq!((res.unwrap(), took), (1, 4030));
}

#[tokio::test(start_paused = true)]
async fn a_server_that_moved_is_found_at_its_new_address() {
	let servers = [(1, Answer::Silent), (2, Answer::Connects(30))];
	let (res, took, tried) = connect_among(Some(1), &[(20, 2)], &servers).await;
	assert_eq!((res.unwrap(), took), (2, 20 + 1500 + 30));
	assert_eq!(tried, [(1, true), (2, false)]);
}

#[tokio::test(start_paused = true)]
async fn another_server_at_the_last_address_is_left_alone() {
	let servers = [(1, Answer::Another(30)), (2, Answer::Connects(30))];
	let (res, _, tried) = connect_among(Some(1), &[(100, 2)], &servers).await;
	assert_eq!(res.unwrap(), 2);
	assert_eq!(tried, [(1, true), (2, false)]);
	// Set up again at the same address, the lookup leads to it, and that is the user's server.
	let (res, _, tried) = connect_among(Some(1), &[(100, 1)], &servers).await;
	assert_eq!(res.unwrap(), 1);
	assert_eq!(tried, [(1, true), (1, false)]);
}

#[tokio::test(start_paused = true)]
async fn an_address_that_did_not_answer_is_not_tried_twice() {
	let (res, took, tried) = connect_among(Some(1), &[(20, 1)], &[(1, Answer::Silent)]).await;
	assert!(crate::retry_reconnect(&res.unwrap_err()));
	assert_eq!(took, 5000);
	assert_eq!(tried, [(1, true)]);
	// Nor does a name server that is gone make it any longer.
	let (res, took, _) = connect_among(Some(1), &[], &[(1, Answer::Silent)]).await;
	assert!(matches!(res, Err(crate::Error::ConnectFailed { errors, .. }) if errors.len() == 1));
	assert_eq!(took, 5000);
}

#[tokio::test(start_paused = true)]
async fn a_refusal_at_the_last_address_is_final() {
	let servers = [(1, Answer::Refuses(30)), (2, Answer::Connects(30))];
	let (res, _, tried) = connect_among(Some(1), &[(100, 2)], &servers).await;
	assert!(!crate::retry_reconnect(&res.unwrap_err()));
	assert_eq!(tried, [(1, true)]);
}

/// A connection that tries `address` and is polled for `time`, and what it yields.
async fn poll_first_connect(
	address: &str,
	keep_trying: bool,
	items: usize,
) -> Vec<crate::Result<crate::StreamItem>> {
	use futures::prelude::*;
	create_logger();
	let mut con = crate::Connection::build(address.to_string())
		.identity(crate::Identity::create())
		.keep_trying(keep_trying)
		.connect()
		.unwrap();
	let events = con.events().take(items).collect::<Vec<_>>().await;
	events
}

/// Port 1 on this computer: nothing listens there, so every attempt times out.
#[tokio::test(start_paused = true)]
async fn a_first_connect_is_tried_again_when_asked_to() {
	use crate::StreamItem::NextReconnect;
	let events = poll_first_connect("127.0.0.1:1", true, 3).await;
	let waits: Vec<_> = events
		.iter()
		.map(|event| match event {
			Ok(NextReconnect { delay, failed: Some(_) }) => delay.as_secs(),
			other => panic!("{:?}", other),
		})
		.collect();
	assert!(waits[0] >= 2 && waits[1] >= 5 && waits[2] >= 10, "{:?}", waits);

	let events = poll_first_connect("127.0.0.1:1", false, 1).await;
	assert!(matches!(events[..], [Err(crate::Error::ConnectFailed { .. })]));
	// Asking again can't help with an address that is none.
	let events = poll_first_connect("server:port", true, 1).await;
	assert!(matches!(events[..], [Err(crate::Error::ResolveAddress(_))]));
}

#[test]
fn a_first_connect_that_was_turned_away_is_not_tried_again() {
	use crate::{turned_away, Error, TsError};
	for error in [
		TsError::ServerIsBooting,
		TsError::ServerMaxclientsReached,
		TsError::ClientTooManyClonesConnected,
	] {
		assert!(!turned_away(&Error::ConnectTs(error)), "{}", error);
	}
	assert!(!turned_away(&Error::InitserverTimeout));
	assert!(!turned_away(&Error::ConnectFailed { address: "a".into(), errors: Vec::new() }));
	let refused = || Error::ConnectTs(TsError::ServerInvalidPassword);
	assert!(turned_away(&refused()));
	assert!(turned_away(&Error::ConnectFailed {
		address: "a".into(),
		errors: vec![Error::InitserverTimeout, refused()],
	}));
}

#[test]
fn a_channel_password_is_kept_only_for_its_channel() {
	use crate::ChannelId;
	let mut options = crate::Connection::build("server").channel("Lobby").channel_password("a");
	options.move_to(ChannelId(4));
	assert_eq!(options.get_channel(), Some("/4"));
	assert_eq!(options.get_channel_password(), None);

	options.channel_password = Some("b".into());
	options.move_to(ChannelId(4));
	assert_eq!(options.get_channel_password(), Some("b"));
	options.move_to(ChannelId(5));
	assert_eq!(options.get_channel(), Some("/5"));
	assert_eq!(options.get_channel_password(), None);
}

#[test]
fn every_wait_is_its_delay_and_up_to_a_quarter_more() {
	for step in 0..crate::RECONNECT_DELAYS.len() {
		let delay = crate::reconnect_delay(step);
		for _ in 0..50 {
			let wait = crate::reconnect_wait(step);
			assert!(wait >= delay && wait < delay.mul_f64(1.25), "{}: {:?}", step, wait);
		}
	}
}

#[test]
fn a_lost_connection_is_reported_before_anything_queued_from_it() {
	use crate::{AudioEvent, StreamItem};
	use std::time::Duration;
	let mut queue = std::collections::VecDeque::new();
	// What a server's shutdown queues: our own client leaving, then a result for a command.
	queue.push_back(Ok(StreamItem::BookEvents(Vec::new())));
	queue.push_back(Ok(StreamItem::MessageResult(crate::MessageHandle(7), Ok(()))));
	crate::lost_items(
		&mut queue,
		crate::TemporaryDisconnectReason::Serverstop,
		Duration::from_secs(11),
		true,
		true,
	);
	let items: Vec<_> = queue.into_iter().map(Result::unwrap).collect();
	assert!(matches!(
		items.as_slice(),
		[
			StreamItem::DisconnectedTemporarily(crate::TemporaryDisconnectReason::Serverstop),
			StreamItem::NextReconnect { delay, failed: None },
			StreamItem::AudioChange(AudioEvent::CanSendAudio(false)),
			StreamItem::AudioChange(AudioEvent::CanReceiveAudio(false)),
		] if *delay == Duration::from_secs(11)
	));

	// Audio that wasn't allowed before isn't reported as stopping.
	let mut queue = std::collections::VecDeque::new();
	crate::lost_items(
		&mut queue,
		crate::TemporaryDisconnectReason::Timeout("ping"),
		Duration::from_secs(10),
		false,
		false,
	);
	assert_eq!(queue.len(), 2);
}

/// Who a message sends away, with what words, and how many seconds a ban lasts.
fn sent_away(msg: &str) -> Vec<(u16, String, Option<i64>)> {
	let item = |item| match item {
		crate::StreamItem::SentAway { client, message, ban_time } => {
			(client.0, message, ban_time.map(|time| time.whole_seconds()))
		}
		_ => panic!("something else"),
	};
	crate::sent_away(&parse_msg(msg)).into_iter().map(item).collect()
}

#[test]
fn what_a_kick_or_ban_came_with_is_passed_on() {
	let by = |rest: &str| {
		let by = "invokerid=2 invokername=Mara invokeruid=dWlk";
		sent_away(&format!("notifyclientleftview cfid=1 ctid=0 {} {}", by, rest))
	};
	assert_eq!(
		by("reasonid=5 reasonmsg=Take\\sa\\sbreak clid=3"),
		[(3, "Take a break".to_string(), None)]
	);
	assert_eq!(
		by("reasonid=6 reasonmsg=Spam bantime=7200 clid=3"),
		[(3, "Spam".to_string(), Some(7200))]
	);
	// Without a word, and without an end.
	assert_eq!(by("reasonid=6 reasonmsg bantime=0 clid=3"), [(3, String::new(), Some(0))]);
	// The event has it all already.
	assert_eq!(by("reasonid=5 reasonmsg clid=3"), []);
	// Someone who leaves on their own says goodbye the same way.
	assert_eq!(sent_away("notifyclientleftview cfid=1 ctid=0 reasonid=8 reasonmsg=bye clid=3"), []);

	let moved = |reason: u8| {
		let by = "invokerid=2 invokername=Mara invokeruid=dWlk";
		sent_away(&format!(
			"notifyclientmoved ctid=1 reasonid={} {} reasonmsg=Shh clid=3",
			reason, by
		))
	};
	assert_eq!(moved(4), [(3, "Shh".to_string(), None)], "kicked out of a channel");
	assert_eq!(moved(1), [], "only moved");
}

/// A server with us in its only channel.
fn book() -> crate::data::Connection {
	let key = tsproto_types::crypto::EccKeyPrivP256::create().to_pub();
	let mut book = match initserver("0") {
		InMessage::InitServer(msg) => crate::data::Connection::new(key, &msg),
		_ => panic!("Failed to parse as initserver"),
	};
	for msg in [
		"channellist cid=1 cpid=0 channel_name=Lobby channel_order=0 channel_topic channel_codec=4 channel_codec_quality=6 channel_maxclients=-1 channel_maxfamilyclients=-1 channel_flag_permanent=1 channel_flag_semi_permanent=0 channel_flag_default=0 channel_flag_password=0 channel_codec_latency_factor=1 channel_codec_is_unencrypted=1 channel_delete_delay=0 channel_flag_maxclients_unlimited=1 channel_flag_maxfamilyclients_unlimited=0 channel_flag_maxfamilyclients_inherited=1 channel_needed_talk_power=0 channel_forced_silence=0 channel_name_phonetic channel_icon_id=0",
		"notifycliententerview reasonid=2 ctid=1 cfid=0 clid=1 client_nickname=TeamSpeakUser client_unique_identifier=dWlk client_away=0 client_away_message client_database_id=9 client_type=0 client_flag_avatar client_description client_icon_id=0 client_input_muted=0 client_output_muted=0 client_outputonly_muted=0 client_input_hardware=1 client_output_hardware=1 client_meta_data client_is_recording=0 client_channel_group_id=8 client_channel_group_inherited_channel_id=1 client_servergroups=8 client_talk_power=0 client_talk_request=0 client_talk_request_msg client_is_talker=0 client_is_priority_speaker=0 client_unread_messages=0 client_nickname_phonetic client_needed_serverquery_view_power=75 client_is_channel_commander=0 client_country client_badges client_myteamspeak_id client_integrations",
	] {
		book.handle_command(&parse_msg(msg)).unwrap();
	}
	book
}

/// Takes in what a server says of us, as a connection does, and returns how much of it was new.
fn updated(book: &mut crate::data::Connection, what: &str) -> usize {
	let msg = parse_msg(&format!("notifyclientupdated clid=1 {}", what));
	let mut events = book.handle_command(&msg).unwrap().0;
	crate::follow_away_messages(book, &msg, &mut events);
	events.len()
}

#[test]
fn a_new_away_message_reaches_the_book() {
	let mut book = book();
	let mut away = |what: &str| {
		let new = updated(&mut book, what);
		(new, book.clients[&book.own_client].away_message.clone())
	};
	assert_eq!(away("client_away=1 client_away_message=lunch"), (1, Some("lunch".to_string())));
	assert_eq!(
		away("client_away=1 client_away_message=back\\sat\\s8"),
		(1, Some("back at 8".to_string()))
	);
	// Said once more, and an update about something else.
	assert_eq!(
		away("client_away=1 client_away_message=back\\sat\\s8"),
		(0, Some("back at 8".to_string()))
	);
	assert_eq!(away("client_input_muted=1"), (1, Some("back at 8".to_string())));
	assert_eq!(away("client_away=1 client_away_message"), (1, Some(String::new())));
	assert_eq!(away("client_away=0 client_away_message"), (1, None));
}

#[test]
fn the_channel_we_start_in_is_subscribed_with_all_the_others() {
	let mut book = book();
	let start = crate::ChannelId(1);
	assert!(!book.channels[&start].subscribed, "the server doesn't say so");
	crate::subscribe_own_channel(&mut book);
	assert!(book.channels[&start].subscribed);
	// What the server says later still counts.
	book.handle_command(&parse_msg("notifychannelunsubscribed cid=1")).unwrap();
	assert!(!book.channels[&start].subscribed);
}

#[test]
fn being_away_does_not_mute_you() {
	let options = crate::Connection::build("127.0.0.1").away("lunch");
	let can_talk = |book: &_| crate::Connection::intern_can_send_audio(book, &options);
	let mut book = book();
	assert!(can_talk(&book));
	updated(&mut book, "client_away=1 client_away_message=lunch");
	assert!(can_talk(&book));
	updated(&mut book, "client_input_muted=1");
	assert!(!can_talk(&book));
	// Before the server has told us of ourselves, what we connect with counts.
	let own = book.own_client;
	book.clients.remove(&own);
	assert!(can_talk(&book));
}
