use super::*;
use std::collections::HashSet;

use anyhow::{Context, bail};
use futures::StreamExt;
use tsclientlib::prelude::*;
use tsclientlib::{
    ChannelId, ChannelPermissionHint, ClientId, Codec, Connection, Reason, StreamItem,
};
use tsproto_packets::packets::{AudioData, CodecType, OutPacket};
use tsproto_types::crypto::EccKeyPrivP256;

use super::activity::{arriving, leaving};
use super::connection::{ChannelPolls, close};
use super::identity::{new_identity, parse_identity};
use super::member_stats::{
    METADATA_PREFIX, StatsPart, StatsRequest, flexspeak_version, own_metadata, version_name,
};
use super::refusal::connection_error;
use super::requests::{channel_join_access, join_refusal};
use super::tree::{FullChannels, channel_title, order_channels, snapshot};
use super::voices::{
    Outgoing, Speakers, Whisperers, evened_out, music_bot, resolve_whisper, still_music_bot,
    whisper_nodes,
};
use crate::command_flow::{Flow, Operation};

#[test]
fn a_failed_reconnect_says_why_in_words() {
    use tsclientlib::{Error, TsError};
    let cause = |error: Error| Cause::of_attempt(&error);
    assert_eq!(
        cause(Error::ConnectTs(TsError::ServerIsBooting)),
        Cause::Restarting
    );
    assert_eq!(
        cause(Error::ConnectTs(TsError::ServerMaxclientsReached)),
        Cause::Full
    );
    assert_eq!(
        cause(Error::ConnectTs(TsError::ClientTooManyClonesConnected)),
        Cause::Refused
    );
    assert_eq!(cause(Error::InitserverTimeout), Cause::NoAnswer);
    assert_eq!(
        cause(Error::Io(std::io::Error::from_raw_os_error(10055))),
        Cause::Network
    );
    // A name that resolved to nothing, as while the internet is down.
    assert_eq!(
        cause(Error::ConnectFailed {
            address: "ts.example.org".into(),
            errors: Vec::new(),
        }),
        Cause::Lookup
    );
    // Each address failed its own way: the last one tried says it.
    assert_eq!(
        cause(Error::ConnectFailed {
            address: "ts.example.org".into(),
            errors: vec![
                Error::InitserverTimeout,
                Error::ConnectTs(TsError::ServerIsShuttingDown),
            ],
        }),
        Cause::Restarting
    );
    assert_eq!(
        Cause::of_loss(tsclientlib::TemporaryDisconnectReason::Serverstop),
        Cause::ServerStopped
    );
}

#[test]
fn a_frame_goes_to_whom_it_was_said_to_or_nowhere() {
    use crate::whisper::{Resolved, Target};
    use tsproto_packets::packets::PacketType;
    let person = |id: u16| {
        let uid = id.to_string();
        Some(Arc::new(Target::Person { id, uid }))
    };
    let voice = |to: &Option<Arc<Target>>, data: &[u8]| hub::Voice {
        codec: CodecType::OpusVoice,
        data: data.to_vec(),
        to: to.clone(),
    };
    // Client 9 is on the list but not on the server.
    let resolve = |target: &Target| match target {
        Target::Person { id, .. } if *id != 9 => Resolved::Listed {
            channels: Vec::new(),
            clients: vec![*id],
        },
        _ => Resolved::default(),
    };
    // To whom each packet goes, and how much of your voice is in it.
    let sent = |packets: Vec<OutPacket>| -> Vec<(Option<u8>, usize)> {
        let read = |packet: &OutPacket| {
            let content = packet.content();
            match packet.header().packet_type() {
                PacketType::Voice => (None, content.len() - 3),
                _ => (Some(content[6]), content.len() - 7),
            }
        };
        packets.iter().map(read).collect()
    };
    let mut outgoing = Outgoing::default();
    let mut say =
        |to: &Option<Arc<Target>>, data: &[u8]| sent(outgoing.packets(&voice(to, data), resolve));
    let (mara, away) = (person(3), person(9));
    assert_eq!(say(&None, &[1, 2]), [(None, 2)]);
    // The channel hears that you stopped, and nothing of the whisper.
    assert_eq!(say(&mara, &[1]), [(None, 0), (Some(3), 1)]);
    assert_eq!(say(&mara, &[1]), [(Some(3), 1)]);
    assert_eq!(say(&away, &[1]), [(Some(3), 0)]);
    assert_eq!(say(&away, &[1]), []);
    assert_eq!(say(&away, &[]), []);
    assert_eq!(say(&mara, &[1]), [(Some(3), 1)]);
    assert_eq!(say(&mara, &[]), [(Some(3), 0)]);
    assert_eq!(say(&None, &[]), [], "nothing was under way");
}

#[test]
fn two_whisperers_are_told_once_and_the_last_to_start_is_the_one_to_answer() {
    let mut whisperers = Whisperers::default();
    let start = Instant::now();
    let told = |whisperers: &mut Whisperers, now| {
        let mut told = None;
        whisperers.report(now, |from, last| {
            told = Some((from.into_iter().collect::<Vec<_>>(), last));
            true
        });
        told
    };
    let mut now = start;
    whisperers.packet(1, now);
    assert_eq!(told(&mut whisperers, now), Some((vec![1], Some(1))));
    whisperers.packet(2, now);
    assert_eq!(told(&mut whisperers, now), Some((vec![1, 2], Some(2))));
    // Both go on: packet by packet nothing changes.
    for _ in 0..20 {
        now += Duration::from_millis(20);
        whisperers.packet(1, now);
        whisperers.packet(2, now);
        assert_eq!(told(&mut whisperers, now), None);
    }
    now += Whisperers::HOLD;
    assert_eq!(told(&mut whisperers, now), Some((vec![], Some(2))));
}

#[test]
fn a_server_uid_as_teamspeak_6_writes_it() {
    use base64::prelude::*;
    use sha2::Digest;
    let key = tsclientlib::Identity::create().key().to_pub();
    let uid = uid6(&key);
    assert_eq!(uid.len(), 44);
    assert_eq!(
        BASE64_STANDARD.decode(&uid).unwrap(),
        sha2::Sha256::digest(key.to_ts().as_bytes()).to_vec()
    );
    assert_ne!(uid, key.get_uid(), "not TeamSpeak 3's");
}

#[test]
fn a_refusal_says_why_in_words() {
    use tsclientlib::{CommandError, TsError};
    let refused = |error| CommandError {
        error,
        missing_permission: None,
    };
    let join = |error| join_refusal(&refused(error));
    assert_eq!(
        join(TsError::PermissionsClientInsufficient),
        "You don't have permission to join this channel."
    );
    assert_eq!(
        join(TsError::ChannelMaxclientsReached),
        "The channel is full."
    );
    // Whatever the error is called, a permission named with it is what was missing.
    let missing = CommandError {
        error: TsError::Undefined,
        missing_permission: Some(tsproto_types::Permission(142)),
    };
    assert!(denied(&missing));
    assert_eq!(refusal(&missing), "you don't have permission");
    for error in [
        TsError::ChannelInvalidPassword,
        TsError::ChannelMaxfamilyReached,
        TsError::ClientInvalidId,
        TsError::ClientIsFlooding,
        TsError::ParameterInvalidSize,
        TsError::ServerMaxclientsReached,
    ] {
        let words = refusal(&refused(error));
        assert_ne!(words, "the server refused", "{error} has words of its own");
        assert!(!sentence(words).contains(&error.to_string()), "{words}");
    }
    // Others go to the log by the server's name for them, which is no use to a person.
    for error in [TsError::Undefined, TsError::DatabaseConstraint] {
        assert_eq!(sentence(refusal(&refused(error))), "The server refused.");
    }
    // One wording from a channel's tooltip to the card.
    assert_eq!(JoinAccess::Denied.refusal(), Some(MAY_NOT_JOIN));
    assert_eq!(JoinAccess::Unknown.refusal(), None);
    assert!(JoinAccess::Unknown.can_request() && !JoinAccess::Denied.can_request());
}

#[test]
fn a_connection_that_failed_is_told_in_our_words_and_logged_in_the_librarys() {
    use tsclientlib::{Error, TsError};
    let attempts = |errors| Error::ConnectFailed {
        address: "ts.example.org".into(),
        errors,
    };
    for error in [
        Error::ConnectionGone,
        Error::NotConnected,
        Error::IdentityLevel(12),
        Error::IdentityLevelCorrupted {
            needed: 12,
            have: 12,
        },
        Error::InitserverTimeout,
        Error::InitserverParamsMissing,
        Error::Io(std::io::ErrorKind::NetworkUnreachable.into()),
        Error::ConnectTs(TsError::ServerMaxclientsReached),
        Error::ConnectTs(TsError::DatabaseConstraint),
        Error::ConnectTs(TsError::ClientNicknameInuse),
        Error::ConnectTs(TsError::PermissionsClientInsufficient),
        attempts(Vec::new()),
        attempts(vec![Error::ConnectTs(TsError::ClientVersionOutdated)]),
        attempts(vec![Error::InitserverTimeout]),
    ] {
        let theirs = error.to_string();
        let error = connection_error(error);
        let refusal = error.downcast_ref::<Refusal>();
        let ours = refusal.expect("it has words of ours").sentence();
        assert!(ours.ends_with('.') && !ours.contains(&theirs), "{ours}");
        assert!(format!("{error:#}").contains(&theirs), "{error:#}");
    }
}

#[test]
fn a_stats_request_is_done_once_both_questions_are_settled() {
    let mut asked = StatsRequest::default();
    assert!(!asked.complete());
    asked.answer(StatsPart::Connection);
    // The acknowledgement after an answer doesn't take the answer back.
    assert!(!asked.unanswered(StatsPart::Connection));
    asked.mark(StatsPart::Connection);
    assert_eq!(asked.connection, Some(true));
    assert!(!asked.complete());
    assert!(asked.unanswered(StatsPart::Variables));
    asked.mark(StatsPart::Variables);
    assert_eq!(asked.variables, Some(false));
    assert!(asked.complete());
}

#[test]
fn a_question_without_an_answer_is_no_refusal() {
    let mut asked = StatsRequest::default();
    asked.mark(StatsPart::Connection);
    asked.lose(StatsPart::Connection);
    assert!(!asked.lost, "the server had answered that one");
    asked.lose(StatsPart::Variables);
    assert!(asked.lost && asked.complete());
}

#[test]
fn a_client_version_loses_its_build() {
    assert_eq!(
        version_name("6.0.0-beta3 [Build: 1749556733]"),
        "6.0.0-beta3"
    );
    assert_eq!(version_name("3.6.2"), "3.6.2");
    assert_eq!(version_name(" "), "");
}

#[test]
fn flexspeak_names_its_build_in_the_metadata() {
    assert!(own_metadata().starts_with(METADATA_PREFIX));
    assert_eq!(
        flexspeak_version(&own_metadata())
            .as_deref()
            .map(|v| v.starts_with("Flexspeak ")),
        Some(true)
    );
    assert_eq!(
        flexspeak_version("flexspeak/0.1.0+412").as_deref(),
        Some("Flexspeak build 412")
    );
    assert_eq!(
        flexspeak_version("flexspeak/0.1.0").as_deref(),
        Some("Flexspeak 0.1.0")
    );
    assert_eq!(flexspeak_version(""), None);
    assert_eq!(flexspeak_version("some plugin data"), None);
    assert_eq!(flexspeak_version("flexspeak/"), None);
}

#[test]
fn spacer_names_become_dividers_only_at_the_top_level() {
    let spacer = |name: &str, parent| {
        Channel {
            name: name.into(),
            parent,
            ..Channel::default()
        }
        .spacer()
        .map(|spacer| (spacer.align, spacer.text.to_owned()))
    };
    assert_eq!(
        spacer("[cspacer]━━ Games ━━", 0),
        Some((SpacerAlign::Center, "━━ Games ━━".into()))
    );
    assert_eq!(
        spacer("[lspacer0]Text", 0),
        Some((SpacerAlign::Left, "Text".into()))
    );
    assert_eq!(
        spacer("[rspacer]Text", 0),
        Some((SpacerAlign::Right, "Text".into()))
    );
    assert_eq!(
        spacer("[*spacer1]─", 0),
        Some((SpacerAlign::Repeat, "─".into()))
    );
    assert_eq!(
        spacer("[spacer0]", 0),
        Some((SpacerAlign::Left, String::new()))
    );
    assert_eq!(
        spacer("[CSPACER2]Loud", 0),
        Some((SpacerAlign::Center, "Loud".into()))
    );
    // A subchannel keeps its name, as do names that only look a little like one.
    // It is called by its words, and by its whole name when it has none.
    assert_eq!(
        channel_title("[cspacer38] Entrance hall", 0),
        "Entrance hall"
    );
    assert_eq!(
        channel_title("[cspacer38] Entrance hall", 4),
        "[cspacer38] Entrance hall"
    );
    assert_eq!(channel_title("[spacer0]", 0), "[spacer0]");
    assert_eq!(spacer("[cspacer]Games", 4), None);
    assert_eq!(spacer("[clan] Raid", 0), None);
    assert_eq!(spacer("[spacer-x]Text", 0), None);
    assert_eq!(spacer("Lobby", 0), None);
}

#[test]
fn speakers_start_on_voice_and_stop_on_end_packet_or_silence() {
    fn report(
        speakers: &mut Speakers,
        sent: &mut Vec<BTreeSet<u16>>,
        at: Instant,
        delivered: bool,
    ) {
        speakers.report(at, |talking| {
            sent.push(talking);
            delivered
        });
    }
    let now = Instant::now();
    let ms = Duration::from_millis;
    let mut speakers = Speakers::default();
    let mut sent = Vec::new();
    report(&mut speakers, &mut sent, now, true);
    assert!(sent.is_empty(), "nothing changed, nothing to send");
    speakers.packet(2, false, now);
    speakers.packet(3, false, now);
    report(&mut speakers, &mut sent, now, true);
    assert_eq!(sent.pop(), Some(BTreeSet::from([2, 3])));
    report(&mut speakers, &mut sent, now + ms(20), true);
    assert!(sent.is_empty(), "an unchanged set is not resent");
    speakers.packet(2, true, now + ms(40));
    // A full queue keeps the change pending until it is delivered.
    report(&mut speakers, &mut sent, now + ms(40), false);
    report(&mut speakers, &mut sent, now + ms(50), true);
    assert_eq!(sent, [BTreeSet::from([3]), BTreeSet::from([3])]);
    sent.clear();
    report(&mut speakers, &mut sent, now + Speakers::HOLD, true);
    assert_eq!(sent.pop(), Some(BTreeSet::new()), "silence ends speech");
}

#[test]
fn leaving_tells_kicks_and_bans_from_going_out_of_view() {
    use ActivityKind::*;
    assert_eq!(leaving(Some(Reason::KickServer)), Some(KickedFromServer));
    assert_eq!(leaving(Some(Reason::KickServerBan)), Some(Banned));
    assert_eq!(leaving(Some(Reason::LostConnection)), Some(LostConnection));
    assert_eq!(leaving(Some(Reason::Clientdisconnect)), Some(Disconnected));
    assert_eq!(
        leaving(Some(Reason::Subscription)),
        None,
        "only out of view"
    );
    assert_eq!(leaving(Some(Reason::Moved)), Some(MovedAway));
    assert_eq!(
        leaving(Some(Reason::None)),
        Some(SwitchedAway),
        "still on the server"
    );
    assert_eq!(arriving(Some(Reason::None), false), Some(Connected));
    assert_eq!(
        arriving(Some(Reason::None), true),
        Some(Switched),
        "from a channel out of view"
    );
    assert_eq!(arriving(Some(Reason::Moved), true), Some(Moved));
    assert_eq!(
        arriving(Some(Reason::KickChannel), true),
        Some(KickedFromChannel)
    );
    assert_eq!(
        arriving(Some(Reason::Subscription), true),
        None,
        "only came into view"
    );
}

#[test]
fn transmit_status_retries_a_full_ui_queue_and_does_not_need_meter_sampling() {
    let (events, mut receiver) = mpsc::channel(1);
    events.try_send(Event::Status("busy".into())).unwrap();
    let mut reported = false;
    report_transmission(&events, &mut reported, true);
    assert!(!reported);
    receiver.try_recv().unwrap();
    report_transmission(&events, &mut reported, true);
    assert!(matches!(receiver.try_recv(), Ok(Event::Transmitting(true))));
    report_transmission(&events, &mut reported, true);
    assert!(receiver.try_recv().is_err());
    report_transmission(&events, &mut reported, false);
    assert!(matches!(
        receiver.try_recv(),
        Ok(Event::Transmitting(false))
    ));
}

#[test]
fn channel_health_polling_rotates_fairly_and_stops_retrying_denied_peers() {
    let now = Instant::now();
    let mut polls = ChannelPolls::default();
    polls.sync(
        Some(ChannelId(1)),
        [ClientId(2), ClientId(3), ClientId(4)].into_iter(),
    );
    for (second, id) in [(0, 2), (1, 3), (2, 4)] {
        let at = now + Duration::from_secs(second);
        assert_eq!(polls.next_due(at), Some(ClientId(id)));
        polls.requested(ClientId(id), at);
    }
    assert_eq!(polls.next_due(now + Duration::from_secs(4)), None);
    assert_eq!(
        polls.next_due(now + Duration::from_secs(5)),
        Some(ClientId(2))
    );
    assert!(!polls.disable(ClientId(2), Some(ChannelId(9))));
    assert!(polls.disable(ClientId(2), Some(ChannelId(1))));
    assert_eq!(
        polls.next_due(now + Duration::from_secs(6)),
        Some(ClientId(3))
    );
    // A departed client is removed; a new channel resets denials and schedules fresh samples.
    polls.sync(Some(ChannelId(1)), [ClientId(2), ClientId(4)].into_iter());
    assert_eq!(
        polls.next_due(now + Duration::from_secs(20)),
        Some(ClientId(4))
    );
    polls.sync(Some(ChannelId(2)), [ClientId(2), ClientId(5)].into_iter());
    assert_eq!(
        polls.next_due(now + Duration::from_secs(20)),
        Some(ClientId(2))
    );
    assert!(!polls.disable(ClientId(2), Some(ChannelId(1))));
    polls.sync(None, std::iter::empty());
    assert!(polls.peers.is_empty());
    assert_eq!(polls.next_due(now), None);
}

#[tokio::test]
#[ignore = "Explicit network-only QA; set NATIVE_VOICE_TEST_SERVER"]
async fn server_tree_probe_stays_muted_in_lobby() -> Result<()> {
    let address = std::env::var("NATIVE_VOICE_TEST_SERVER")?;
    let mut connection = Connection::build(address)
        .name("Flexspeak Tree Check")
        .identity(Identity::create())
        .channel_id(ChannelId(1))
        .input_muted(true)
        .output_muted(true)
        .connect()?;
    let result = tokio::time::timeout(Duration::from_secs(20), async {
        let mut flow = Flow::default();
        let mut pending = HashSet::new();
        let mut initialized = false;
        let mut tick = tokio::time::interval(Duration::from_millis(25));
        loop {
            let event = {
                let mut stream = connection.events();
                tokio::select! {
                    event = stream.next() => Some(event),
                    _ = tick.tick() => None,
                }
            };
            let Some(event) = event else {
                flow.flush(&mut connection, Instant::now())?;
                continue;
            };
            match event {
                Some(Ok(StreamItem::BookEvents(_))) if !initialized => {
                    let state = connection.get_state()?;
                    if let Some(own) = state.clients.get(&state.own_client) {
                        assert_eq!(own.channel, ChannelId(1));
                        pending.insert(
                            flow.enqueue(
                                state
                                    .client_update()
                                    .set_input_muted(true)
                                    .set_output_muted(true)
                                    .to_packet(),
                                Operation::Controls,
                            )?,
                        );
                        pending.insert(
                            flow.enqueue(state.server.set_subscribed(true), Operation::Subscribe)?,
                        );
                        pending.insert(
                            flow.enqueue(own.connection_info().to_packet(), Operation::Statistics)?,
                        );
                        initialized = true;
                    }
                }
                Some(Ok(StreamItem::MessageResult(handle, result))) => {
                    if let Some(reply) = flow.result(handle, result, Instant::now()) {
                        reply.result?;
                        assert!(pending.remove(&reply.ticket));
                        println!("Paced acknowledgement: {}", reply.operation.label());
                        if pending.is_empty() {
                            let server = &connection.get_state()?.server;
                            println!(
                                "Server version: {} · platform: {} · protocol: {}",
                                server.version, server.platform, server.protocol_version
                            );
                            return snapshot(&connection, false, &FullChannels::default());
                        }
                    }
                }
                Some(Err(error)) => return Err(error.into()),
                None => bail!("Disconnected before receiving paced command acknowledgements"),
                _ => {}
            }
        }
    })
    .await
    .context("Server tree probe timed out")
    .and_then(|result| result);
    close(&mut connection).await;
    let state = result?;
    assert_eq!(state.current.as_ref().map(|channel| channel.id), Some(1));
    let own = state
        .channels
        .iter()
        .flat_map(|channel| &channel.members)
        .find(|member| member.is_self)
        .context("Own client missing")?;
    assert!(own.mic_muted && own.sound_muted);
    // Flexspeak never switches its own microphone off, so the server mustn't say it has.
    assert!(!own.mic_deactivated);
    println!(
        "Tree probe: {} channels, {} visible clients, {} subscribed channels; join hints: {} allowed / {} denied / {} unavailable. Muted/deafened in Lobby; no audio devices opened.",
        state.channels.len(),
        state
            .channels
            .iter()
            .map(|channel| channel.members.len())
            .sum::<usize>(),
        state
            .channels
            .iter()
            .filter(|channel| channel.members_visible)
            .count(),
        state
            .channels
            .iter()
            .filter(|channel| channel.join_access == JoinAccess::Allowed)
            .count(),
        state
            .channels
            .iter()
            .filter(|channel| channel.join_access == JoinAccess::Denied)
            .count(),
        state
            .channels
            .iter()
            .filter(|channel| channel.join_access == JoinAccess::Unknown)
            .count()
    );
    Ok(())
}

/// Drives every connection for a while. Returns how much of `from`'s voice each one got, as
/// their channel's and whispered.
async fn heard_by(
    connections: &mut [Connection],
    from: u16,
    time: Duration,
) -> Result<Vec<(usize, usize)>> {
    let listening = connections.iter_mut().map(|connection| async move {
        let mut heard = (0, 0);
        let until = tokio::time::Instant::now() + time;
        loop {
            let mut events = connection.events();
            let Ok(event) = tokio::time::timeout_at(until, events.next()).await else {
                return Ok(heard);
            };
            let event = event.context("Disconnected")??;
            let StreamItem::Audio(packet) = event else {
                continue;
            };
            match packet.data().data() {
                AudioData::S2C {
                    from: who, data, ..
                } if *who == from => {
                    heard.0 += usize::from(!data.is_empty());
                }
                AudioData::S2CWhisper {
                    from: who, data, ..
                } if *who == from => {
                    heard.1 += usize::from(!data.is_empty());
                }
                _ => {}
            }
        }
    });
    futures::future::join_all(listening)
        .await
        .into_iter()
        .collect()
}

/// Needs the channels Lobby > Raid night and AFK, and makes no sound anywhere.
#[tokio::test]
#[ignore = "Explicit network-only QA; set NATIVE_VOICE_TEST_SERVER to a server of your own"]
async fn a_server_brings_whispers_to_whom_the_app_says_and_to_nobody_else() -> Result<()> {
    use crate::whisper::{self, Entry, Group, GroupKind, List, Resolved, Scope, Target, Whom};
    /// What it is, who speaks, to whom, and who gets it unless the app has to say.
    type Case = (String, usize, Option<Target>, Option<Vec<usize>>);
    let address = std::env::var("NATIVE_VOICE_TEST_SERVER")?;
    // One after another, slowly: a server bans an address that connects too often.
    let settle = Duration::from_secs(6);
    let mut connections = Vec::new();
    let mut rooms = Vec::new();
    // You and a neighbour in the lobby, two in the raid below it, and one who is away.
    for (name, room) in [
        ("You", 0),
        ("Neighbour", 0),
        ("Mara", 1),
        ("Theo", 1),
        ("Away", 2),
    ] {
        let mut build = Connection::build(address.clone())
            .name(format!("Whisper {name}"))
            .identity(Identity::create());
        if let Some(room) = rooms.get(room) {
            build = build.channel_id(ChannelId(*room));
        }
        connections.push(build.connect()?);
        heard_by(&mut connections, 0, settle).await?;
        if rooms.is_empty() {
            let channels = &connections[0].get_state()?.channels;
            for name in ["Lobby", "Raid night", "AFK"] {
                let channel = channels.values().find(|channel| channel.name == name);
                rooms.push(channel.with_context(|| format!("no {name}"))?.id.0);
            }
            let state = connections[0].get_state()?;
            state
                .server
                .set_subscribed(true)
                .send(&mut connections[0])?;
        }
    }
    for connection in &mut connections {
        let subscribe = connection.get_state()?.server.set_subscribed(true);
        subscribe.send(connection)?;
    }
    heard_by(&mut connections, 0, settle).await?;

    let ids: Vec<u16> = connections
        .iter()
        .map(|connection| Ok(connection.get_state()?.own_client.0))
        .collect::<Result<_>>()?;
    let uid = |connections: &[Connection], who: usize| -> Result<String> {
        let state = connections[0].get_state()?;
        let client = state.clients.get(&ClientId(ids[who])).context("not seen")?;
        Ok(uid_key(&client.uid.as_ref().context("no identity")?.0))
    };
    let listed = |entries: Vec<Entry>| {
        Target::List(List {
            to: Whom::Listed(entries),
            ..List::new("live".into(), "Live".into())
        })
    };
    let channel = |path: &str, subchannels| Entry::Channel {
        path: path.into(),
        subchannels,
    };
    let mara = uid(&connections, 2)?;
    let mut cases: Vec<Case> = vec![
        ("your channel".into(), 0, None, Some(vec![1])),
        (
            "one person".into(),
            0,
            Some(Target::Person {
                id: ids[2],
                uid: mara.clone(),
            }),
            Some(vec![2]),
        ),
        (
            "a person and a channel".into(),
            0,
            Some(listed(vec![
                Entry::Client {
                    uid: mara,
                    name: String::new(),
                },
                channel("AFK", false),
            ])),
            Some(vec![2, 4]),
        ),
        (
            "a channel and those below".into(),
            4,
            Some(listed(vec![channel("Lobby", true)])),
            Some(vec![0, 1, 2, 3]),
        ),
        (
            "nobody".into(),
            0,
            Some(listed(vec![channel("Gone", false)])),
            Some(vec![]),
        ),
    ];
    for sender in [0, 2] {
        for scope in Scope::ALL {
            let group = Group {
                kind: GroupKind::Everyone,
                id: 0,
                scope,
            };
            let target = Target::List(List {
                to: Whom::Group(group),
                ..List::new("live".into(), "Live".into())
            });
            cases.push((format!("everyone, {scope:?}"), sender, Some(target), None));
        }
    }
    let mut wrong = Vec::new();
    for (name, sender, target, expected) in cases {
        let mut outgoing = Outgoing::default();
        let state = connections[sender].get_state()?;
        // What the app's window says about who hears it.
        let expected = expected.unwrap_or_else(|| {
            let (channels, clients) = whisper_nodes(state);
            let own = state.own_client.0;
            let to = whisper::resolve(target.as_ref().unwrap(), &channels, &clients, own);
            let hearers = whisper::hearers(&to, &channels, &clients, own).unwrap();
            (0..ids.len())
                .filter(|who| hearers.contains(&ids[*who]))
                .collect()
        });
        let to = target.map(Arc::new);
        let mut packets = Vec::new();
        for data in [&[1u8, 2, 3][..]; 5].into_iter().chain([&[][..]]) {
            let voice = hub::Voice {
                codec: CodecType::OpusVoice,
                data: data.to_vec(),
                to: to.clone(),
            };
            packets.extend(outgoing.packets(&voice, |target| resolve_whisper(state, target)));
        }
        for packet in packets {
            connections[sender].send_audio(packet)?;
        }
        let heard = heard_by(&mut connections, ids[sender], Duration::from_millis(600)).await?;
        let whispered = to.is_some();
        let got: Vec<usize> = (0..ids.len()).filter(|who| heard[*who] != (0, 0)).collect();
        let as_said = heard.iter().all(|(voice, whisper)| {
            if whispered {
                *voice == 0
            } else {
                *whisper == 0
            }
        });
        println!("from {sender}, {name}: heard by {got:?}, expected {expected:?}");
        if got != expected || !as_said {
            wrong.push(name);
        }
    }
    // The longest one the app sends: only channels, the last of them real. TeamSpeak 6 took
    // 100 as well (6.0.0-beta14), so the limit is TeamSpeak 3's.
    let mut channels: Vec<u64> = (1..whisper::MOST_TARGETS as u64)
        .map(|n| 5000 + n)
        .collect();
    channels.push(rooms[1]);
    let to = Resolved::Listed {
        channels,
        clients: Vec::new(),
    };
    connections[0].send_audio(whisper::voice_packet(
        Some(&to),
        CodecType::OpusVoice,
        &[7; 160],
    ))?;
    let heard = heard_by(&mut connections, ids[0], Duration::from_millis(600)).await?;
    if heard[2].1 != 1 {
        wrong.push("the longest".into());
    }
    for connection in &mut connections {
        close(connection).await;
    }
    assert!(wrong.is_empty(), "{wrong:?}");
    Ok(())
}

#[test]
fn tree_preserves_parent_hierarchy_and_linked_sibling_order() {
    let channels = [
        (3, 0, 7),
        (2, 10, 8),
        (4, 2, 0),
        (7, 0, 10),
        (8, 10, 0),
        (10, 0, 0),
    ]
    .into_iter()
    .map(|(id, parent, order)| Channel {
        id,
        parent,
        order,
        ..Channel::default()
    })
    .collect();
    let ordered = order_channels(channels);
    assert_eq!(
        ordered
            .iter()
            .map(|channel| (channel.id, channel.depth))
            .collect::<Vec<_>>(),
        [(10, 0), (8, 1), (2, 1), (4, 2), (7, 0), (3, 0)]
    );
}

#[test]
fn tree_keeps_orphans_and_cycles_once_without_recursing() {
    let channels = [(1, 2, 2), (2, 1, 1), (3, 999, 777), (4, 0, 4)]
        .into_iter()
        .map(|(id, parent, order)| Channel {
            id,
            parent,
            order,
            ..Channel::default()
        })
        .collect();
    let ordered = order_channels(channels);
    let mut ids: Vec<_> = ordered.iter().map(|channel| channel.id).collect();
    ids.sort_unstable();
    assert_eq!(ids, [1, 2, 3, 4]);
}

#[test]
fn voices_are_evened_out_unless_switched_off_or_a_music_bot() {
    use CodecType::{OpusMusic, OpusVoice};
    let voice_channel = Some(Codec::OpusVoice);
    assert!(evened_out(true, true, OpusVoice, voice_channel));
    assert!(!evened_out(false, true, OpusVoice, voice_channel), "off");
    assert!(
        !evened_out(true, false, OpusVoice, voice_channel),
        "not them"
    );
    // A bot sends music into a voice channel; a person never does.
    assert!(!evened_out(true, true, OpusMusic, voice_channel));
    assert!(!evened_out(true, true, OpusMusic, None));
    assert!(music_bot(OpusMusic, voice_channel) && !music_bot(OpusVoice, voice_channel));
    assert!(!music_bot(OpusMusic, Some(Codec::OpusMusic)));
    // Taken for one on the way out of a music channel, a person is none a packet later.
    assert!(still_music_bot(false, false, OpusMusic, || true));
    assert!(still_music_bot(true, false, OpusMusic, || false));
    assert!(still_music_bot(true, true, OpusVoice, || false));
    assert!(!still_music_bot(true, false, OpusVoice, || true));
    assert!(!still_music_bot(false, true, OpusMusic, || true));
    // In a music channel everyone sends the music codec.
    assert!(evened_out(true, true, OpusMusic, Some(Codec::OpusMusic)));
}

#[test]
fn join_access_requires_a_positive_server_hint_and_supported_codec() {
    let mut channel: tsclientlib::data::Channel = serde_json::from_value(serde_json::json!({
        "id": 1, "parent": 0, "name": "Lobby", "order": 0, "codec": "OpusVoice",
        "channel_type": "Permanent", "forced_silence": false, "subscribed": true
    }))
    .unwrap();
    assert_eq!(channel_join_access(&channel), JoinAccess::Unknown);
    channel.permission_hints = Some(ChannelPermissionHint::SUBSCRIBE);
    assert_eq!(channel_join_access(&channel), JoinAccess::Denied);
    channel.permission_hints = Some(ChannelPermissionHint::JOIN);
    assert_eq!(channel_join_access(&channel), JoinAccess::Allowed);
    channel.codec = Codec::SpeexNarrowband;
    assert_eq!(channel_join_access(&channel), JoinAccess::UnsupportedCodec);
}

#[tokio::test]
async fn cancelling_an_unconnected_session_does_not_drive_the_handshake() -> Result<()> {
    let address: std::net::SocketAddr = "127.0.0.1:0".parse()?;
    let mut connection = Connection::build(address)
        .identity(Identity::create())
        .connect()?;
    tokio::time::timeout(Duration::from_millis(50), close(&mut connection)).await?;
    Ok(())
}

/// What a build before the fix wrote for a private key starting with a zero byte
/// (00 a1 a2 ... bf), and that key's public half. Made outside this code, with
/// plain P-256 arithmetic and DER, so it does not depend on what it tests.
const BROKEN_IDENTITY: &str = "41VMG4DAgeAAgEgAiBGcYBL7WNUI2ncYyoBOnJFCYa2Rd3FemxQ7gzdMiAe3gIhAJoOjdLQpGfvPBG0eJvjnMM7FTlAi1Ee8PGU29INDrGqAiAAoaKjpKWmp6ipqqusra6vsLGys7S1tre4ubq7vL2+vw==";
const BROKEN_IDENTITY_PUBLIC_KEY: &str = "MEwDAgcAAgEgAiBGcYBL7WNUI2ncYyoBOnJFCYa2Rd3FemxQ7gzdMiAe3gIhAJoOjdLQpGfvPBG0eJvjnMM7FTlAi1Ee8PGU29INDrGq";

fn public_key(identity: &Identity) -> String {
    identity.key().to_pub().to_ts()
}

#[test]
fn identity_roundtrip_keeps_the_same_public_identity() -> Result<()> {
    // A plain `Identity::create()` cannot be loaded back about once in 256 times.
    let identity = new_identity();
    let restored = parse_identity(&encode_identity(&identity))?;
    assert_eq!(public_key(&identity), public_key(&restored));
    assert_eq!(identity.counter(), restored.counter());
    Ok(())
}

#[test]
fn a_key_with_leading_zero_bytes_saves_and_loads_as_the_same_identity() -> Result<()> {
    // One and two zero bytes, and a second byte whose high bit makes DER add a sign
    // byte, so the saved integer is 32 bytes long and still one short once read.
    for start in [&[0, 0x12][..], &[0, 0, 0x34], &[0, 0x80]] {
        let mut scalar = [0x5a; 32];
        scalar[..start.len()].copy_from_slice(start);
        let identity = Identity::new(EccKeyPrivP256::from_short(&scalar)?, 7);
        let encoded = encode_identity(&identity);
        for restored in [
            recover_identity(&encoded).context("not recovered")?,
            parse_identity(&format!("{encoded}\n"))?,
        ] {
            assert_eq!(&restored.key().to_short()[..], scalar);
            assert_eq!(public_key(&restored), public_key(&identity));
            assert_eq!(restored.counter(), 7);
        }
    }
    Ok(())
}

#[test]
fn an_identity_file_written_before_the_fix_is_recovered() -> Result<()> {
    // If tsclientlib ever loads this itself, `recover_identity` has done its job.
    assert!(Identity::new_from_ts_str(BROKEN_IDENTITY).is_err());
    let restored = parse_identity(BROKEN_IDENTITY)?;
    assert_eq!(public_key(&restored), BROKEN_IDENTITY_PUBLIC_KEY);
    assert_eq!(restored.counter(), 41);
    Ok(())
}

#[test]
fn recovery_reads_the_short_ts3audiobot_form() -> Result<()> {
    use base64::prelude::*;
    // SEQUENCE { BIT STRING (2 bits) 0b11, INTEGER 32, INTEGER 31-byte private key }
    let mut der = vec![0x30, 40, 0x03, 2, 6, 0xc0, 0x02, 1, 32, 0x02, 31];
    der.extend([0x5a; 31]);
    let restored =
        recover_identity(&format!("3V{}", BASE64_STANDARD.encode(der))).context("not recovered")?;
    let mut scalar = [0x5a; 32];
    scalar[0] = 0;
    assert_eq!(&restored.key().to_short()[..], scalar);
    assert_eq!(restored.counter(), 3);
    Ok(())
}

#[test]
fn a_damaged_identity_is_rejected_rather_than_read_as_another_key() -> Result<()> {
    use base64::prelude::*;
    let (counter, key) = BROKEN_IDENTITY.split_once('V').unwrap();
    let der = BASE64_STANDARD.decode(key)?;
    // A changed private key no longer belongs to the saved public key.
    let mut changed = der.clone();
    *changed.last_mut().unwrap() ^= 1;
    for damaged in [&changed[..], &der[..der.len() - 1], &der[..2], &[]] {
        let saved = format!("{counter}V{}", BASE64_STANDARD.encode(damaged));
        assert!(recover_identity(&saved).is_none());
        assert!(parse_identity(&saved).is_err());
    }
    assert!(parse_identity(key).is_err());
    assert!(parse_identity("").is_err());
    Ok(())
}
