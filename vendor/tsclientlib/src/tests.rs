use once_cell::sync::Lazy;
use ts_bookkeeping::messages::s2c::InMessage;
use tsproto_packets::packets::{Direction, Flags, OutPacket, PacketType};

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

fn test_iconid(input: &str, expected: u32) {
	create_logger();

	let msg = parse_msg(&format!(
		r#"initserver virtualserver_name=TeamSpeak\s]I[\sServer virtualserver_welcomemessage=Welcome\sto\sTeamSpeak,\scheck\s[URL]www.teamspeak.com[\/URL]\sfor\slatest\sinformation virtualserver_platform=Linux virtualserver_version=3.11.0\s[Build:\s1578903157] virtualserver_maxclients=32 virtualserver_created=1571572631 virtualserver_codec_encryption_mode=2 virtualserver_hostmessage virtualserver_hostmessage_mode=0 virtualserver_default_server_group=8 virtualserver_default_channel_group=8 virtualserver_hostbanner_url virtualserver_hostbanner_gfx_url virtualserver_hostbanner_gfx_interval=0 virtualserver_priority_speaker_dimm_modificator=-18.0000 virtualserver_id=1 virtualserver_hostbutton_tooltip virtualserver_hostbutton_url virtualserver_hostbutton_gfx_url virtualserver_name_phonetic virtualserver_ip=0.0.0.0,\s:: virtualserver_ask_for_privilegekey=0 virtualserver_hostbanner_mode=0 virtualserver_channel_temp_delete_delay_default=0 virtualserver_nickname client_nickname=TeamSpeakUser client_version=3.?.?\s[Build:\s5680278000] client_platform=Windows client_input_muted=0 client_output_muted=0 client_outputonly_muted=0 client_input_hardware=1 client_output_hardware=1 client_default_channel client_default_channel_password client_server_password client_meta_data client_version_sign=DX5NIYLvfJEUjuIbCidnoeozxIDRRkpq3I9vVMBmE9L2qnekOoBzSenkzsg2lC9CMv8K5hkEzhr2TYUYSwUXCg== client_security_hash client_key_offset=354 client_away=0 client_away_message client_nickname_phonetic client_default_token client_badges client_myteamspeak_id client_integrations client_active_integrations_info client_myteamspeak_avatar client_signed_badges acn=TeamSpeakUser aclid=2 pv=7 client_talk_power=75 client_needed_serverquery_view_power=75 virtualserver_icon_id={}"#,
		input
	));
	if let InMessage::InitServer(list) = msg {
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
fn reconnect_waits_less_when_our_own_network_refused() {
	use std::time::Duration;
	let network = crate::first_reconnect_step(
		crate::TemporaryDisconnectReason::Network(std::io::ErrorKind::Other),
		None,
	);
	assert_eq!(crate::reconnect_delay(network), Duration::from_secs(1));
	assert_eq!(ladder(network, 6), [1, 2, 5, 10, 10, 10]);

	// The server not answering or shutting down keeps the old 10 seconds.
	for reason in [
		crate::TemporaryDisconnectReason::Timeout("ping"),
		crate::TemporaryDisconnectReason::Serverstop,
	] {
		assert_eq!(
			crate::reconnect_delay(crate::first_reconnect_step(reason, None)),
			Duration::from_secs(10)
		);
	}
}

#[test]
fn a_server_that_stays_down_is_asked_less_and_less_often() {
	let start = crate::first_reconnect_step(crate::TemporaryDisconnectReason::Serverstop, None);
	// Every 10 s while a restart is likely, then slower, then once a minute for good.
	assert_eq!(ladder(start, 12), [10, 10, 10, 15, 20, 30, 45, 60, 60, 60, 60, 60]);
}

#[test]
fn a_connection_that_drops_again_soon_goes_on_to_longer_delays() {
	use crate::TemporaryDisconnectReason::{Network, Requested, Serverstop, Timeout};
	// It came back at the 30 s step and fell over within a minute: the next wait is longer.
	assert_eq!(
		crate::reconnect_delay(crate::first_reconnect_step(Serverstop, Some(8))).as_secs(),
		45
	);
	assert_eq!(
		crate::reconnect_delay(crate::first_reconnect_step(Timeout("ping"), Some(10))).as_secs(),
		60
	);
	// Back at the first try: the ladder still moves on rather than starting over.
	assert_eq!(crate::first_reconnect_step(Serverstop, Some(3)), 4);
	assert_eq!(crate::first_reconnect_step(Network(std::io::ErrorKind::Other), Some(0)), 1);
	// Asked for, it is at once.
	assert_eq!(crate::first_reconnect_step(Requested, Some(9)), 0);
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
