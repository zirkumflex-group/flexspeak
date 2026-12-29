//! What the session makes of a server's own messages. The state it reads is filled from their
//! text, as the library fills it on a real connection.

use super::*;
use tsclientlib::events::Event as BookEvent;
use tsclientlib::{ChannelId, ClientId};
use tsclientlib::{InMessage, data};
use tsproto_packets::packets::{Direction, Flags, OutPacket, PacketType};

use super::activity::{activity, ban_length};
use super::requests::{move_each, move_together_packet, to_move};
use super::tree::{FullChannels, tree};
use super::voices::held_by_yourself;
use crate::batches::Batches;
use crate::command_flow::Flow;

/// How a server greets you. You are 1.
const WELCOME: &str = "initserver virtualserver_name=Zirkumflex virtualserver_welcomemessage \
    virtualserver_platform=Linux virtualserver_version=3.11.0\\s[Build:\\s1578903157] \
    virtualserver_maxclients=32 virtualserver_created=1571572631 \
    virtualserver_codec_encryption_mode=2 virtualserver_hostmessage virtualserver_hostmessage_mode=0 \
    virtualserver_default_server_group=8 virtualserver_default_channel_group=8 \
    virtualserver_hostbanner_url virtualserver_hostbanner_gfx_url \
    virtualserver_hostbanner_gfx_interval=0 virtualserver_priority_speaker_dimm_modificator=-18.0000 \
    virtualserver_id=1 virtualserver_hostbutton_tooltip virtualserver_hostbutton_url \
    virtualserver_hostbutton_gfx_url virtualserver_name_phonetic virtualserver_ip=0.0.0.0,\\s:: \
    virtualserver_ask_for_privilegekey=0 virtualserver_hostbanner_mode=0 \
    virtualserver_channel_temp_delete_delay_default=0 virtualserver_nickname client_nickname=Jan \
    client_version=3.?.? client_platform=Windows client_input_muted=0 client_output_muted=0 \
    client_outputonly_muted=0 client_input_hardware=1 client_output_hardware=1 \
    client_default_channel client_default_channel_password client_server_password client_meta_data \
    client_version_sign client_security_hash client_key_offset=354 client_away=0 client_away_message \
    client_nickname_phonetic client_default_token client_badges client_myteamspeak_id \
    client_integrations client_active_integrations_info client_myteamspeak_avatar \
    client_signed_badges acn=Jan aclid=1 pv=7 client_talk_power=75 \
    client_needed_serverquery_view_power=75 virtualserver_icon_id=0";

/// What the list of channels says of each, besides its number and name.
const CHANNEL: &str = "channel_topic channel_codec=4 channel_codec_quality=6 channel_maxclients=-1 \
    channel_maxfamilyclients=-1 channel_flag_permanent=1 channel_flag_semi_permanent=0 \
    channel_flag_default=0 channel_flag_password=0 channel_codec_latency_factor=1 \
    channel_codec_is_unencrypted=1 channel_delete_delay=0 channel_flag_maxclients_unlimited=1 \
    channel_flag_maxfamilyclients_unlimited=0 channel_flag_maxfamilyclients_inherited=1 \
    channel_needed_talk_power=0 channel_forced_silence=0 channel_name_phonetic channel_icon_id=0";

/// What is told of someone who comes into view, besides who they are.
const PERSON: &str = "client_database_id=9 client_type=0 client_flag_avatar client_description client_icon_id=0 \
    client_input_muted=0 client_output_muted=0 client_outputonly_muted=0 client_input_hardware=1 \
    client_output_hardware=1 client_meta_data client_is_recording=0 client_channel_group_id=8 \
    client_channel_group_inherited_channel_id=1 client_servergroups=8 client_talk_power=0 \
    client_talk_request=0 client_talk_request_msg client_is_talker=0 client_is_priority_speaker=0 \
    client_unread_messages=0 client_nickname_phonetic client_needed_serverquery_view_power=75 \
    client_is_channel_commander=0 client_country client_badges client_myteamspeak_id \
    client_integrations";

fn message(text: &str) -> InMessage {
    let header = OutPacket::new_with_dir(Direction::S2C, Flags::empty(), PacketType::Command);
    InMessage::new(&header.header(), text.as_bytes())
        .unwrap_or_else(|error| panic!("{error} in {text}"))
}

/// You are in the Lobby (1) with Mara (2) and Theo (3). Raids (2) is beside it.
struct Server(data::Connection);

impl Server {
    fn new() -> Self {
        let InMessage::InitServer(welcome) = message(WELCOME) else {
            panic!("not a greeting");
        };
        let key = tsproto_types::crypto::EccKeyPrivP256::create().to_pub();
        let mut server = Self(data::Connection::new(key, &welcome));
        for (id, after, name) in [(1, 0, "Lobby"), (2, 1, "Raids")] {
            server.says(&format!(
                "channellist cid={id} cpid=0 channel_name={name} channel_order={after} {CHANNEL}"
            ));
            server.says(&format!("notifychannelsubscribed cid={id}"));
        }
        for (id, name) in [(1, "Jan"), (2, "Mara"), (3, "Theo")] {
            server.comes(id, name, "client_away=0 client_away_message");
        }
        server
    }

    /// Takes a message in, and hands back what it changed.
    fn says(&mut self, text: &str) -> Vec<BookEvent> {
        self.0.handle_command(&message(text)).unwrap().0
    }

    fn comes(&mut self, id: u16, name: &str, away: &str) {
        self.comes_as(
            id,
            name,
            ["MA==", "MQ==", "Mg==", "Mw=="][id as usize % 4],
            away,
        );
    }

    fn comes_as(&mut self, id: u16, name: &str, uid: &str, away: &str) {
        self.says(&format!(
            "notifycliententerview reasonid=2 ctid=1 cfid=0 clid={id} client_nickname={name} \
             client_unique_identifier={uid} {away} {PERSON}"
        ));
    }

    /// Who did what, as a message has it, with what the library passed on about a kick.
    fn happens(&mut self, text: &str, given: Option<(u16, &str, Option<u64>)>) -> Vec<Activity> {
        let changes = self.says(text);
        let given = given.map(|(client, message, ban)| {
            (
                client,
                (Typed(message.into()), ban.map(Duration::from_secs)),
            )
        });
        let given = given.into_iter().collect();
        let changes = changes.iter();
        changes
            .filter_map(|change| activity(&self.0, change, &BTreeSet::new(), &given))
            .collect()
    }

    fn channel(&self, id: u64, full: &FullChannels) -> Channel {
        let mut channels = tree(&self.0, true, full).channels.into_iter();
        channels.find(|channel| channel.id == id).unwrap()
    }
}

/// What happened, and by whom, in the words the log ends its line with.
fn told(happened: &[Activity]) -> Vec<(ActivityKind, String)> {
    let one = |done: &Activity| (done.kind, done.by.words());
    happened.iter().map(one).collect()
}

const BY_MARA: &str = "invokerid=2 invokername=Mara invokeruid=dWlk";

#[test]
fn an_earlier_connection_of_yours_is_known_from_other_people() {
    let mut server = Server::new();
    let here = "client_away=0 client_away_message";
    server.comes_as(7, "Janus", "Mg==", here);
    assert!(!held_by_yourself(&server.0, "Janus"), "somebody else");
    server.comes_as(8, "Jan0", "MQ==", here);
    assert!(held_by_yourself(&server.0, "Jan0"));
    assert!(!held_by_yourself(&server.0, "Jan"), "that is this one");
    server.says("notifyclientleftview cfid=1 ctid=0 reasonid=3 reasonmsg clid=8");
    assert!(!held_by_yourself(&server.0, "Jan0"));
}

#[test]
fn whoever_moves_kicks_or_bans_someone_is_named() {
    use ActivityKind::*;
    let mut server = Server::new();
    let moved = server.happens(
        &format!("notifyclientmoved ctid=2 reasonid=1 {BY_MARA} clid=1"),
        None,
    );
    assert_eq!(told(&moved), [(Moved, " by Mara".into())]);
    assert!(moved[0].is_self && moved[0].channel == "Raids");
    // You moved someone yourself, and nobody moves someone who goes on their own.
    let moved = server.happens(
        "notifyclientmoved ctid=2 reasonid=1 invokerid=1 invokername=Jan invokeruid=dWlk clid=3",
        None,
    );
    assert_eq!(told(&moved), [(Moved, " by you".into())]);
    let went = server.happens("notifyclientmoved ctid=1 reasonid=0 clid=3", None);
    assert_eq!(told(&went), [(Switched, String::new())]);

    let kicked = server.happens(
        &format!("notifyclientmoved ctid=1 reasonid=4 {BY_MARA} reasonmsg=Shh clid=1"),
        Some((1, "Shh", None)),
    );
    assert_eq!(told(&kicked), [(KickedFromChannel, " by Mara: Shh".into())]);
    let banned = server.happens(
        &format!(
            "notifyclientleftview cfid=1 ctid=0 reasonid=6 reasonmsg=Spam {BY_MARA} bantime=7200 clid=3"
        ),
        Some((3, "Spam", Some(7200))),
    );
    assert_eq!(
        told(&banned),
        [(Banned, " by Mara for 2 hours: Spam".into())]
    );
    // By the server itself, without a word.
    let kicked = server.happens(
        "notifyclientleftview cfid=1 ctid=0 reasonid=5 reasonmsg invokerid=0 \
         invokername=Zirkumflex invokeruid clid=2",
        None,
    );
    assert_eq!(told(&kicked), [(KickedFromServer, String::new())]);
}

/// One of TeamSpeak's older codecs: you can be put there, but have no voice.
#[test]
fn a_channel_with_an_old_codec_doesnt_let_you_talk() {
    use super::voices::silenced;
    let mut server = Server::new();
    assert!(!silenced(&server.0));
    let edit =
        |codec| format!("notifychanneledited cid=1 reasonid=10 {BY_MARA} channel_codec={codec}");
    for old in 0..4 {
        server.says(&edit(old));
        assert!(silenced(&server.0), "{old}");
    }
    for opus in [4, 5] {
        server.says(&edit(opus));
        assert!(!silenced(&server.0), "{opus}");
    }
}

#[test]
fn several_people_are_moved_in_one_command() {
    let mut server = Server::new();
    let ids = [2, 3, 99];
    let going = |server: &Server| -> Vec<ClientId> {
        let mut going: Vec<_> = (to_move(&server.0, &ids, ChannelId(2)).iter())
            .map(|client| client.id)
            .collect();
        going.sort_by_key(|id| id.0);
        going
    };
    let both = going(&server);
    assert_eq!(both, [ClientId(2), ClientId(3)], "99 is gone");
    let packet = move_together_packet(&both, ChannelId(2)).into_packet();
    assert_eq!(packet.content(), b"clientmove cid=2 clid=2|clid=3");
    // The server stopped after Mara: only Theo is asked for again.
    server.says(
        "notifyclientmoved ctid=2 reasonid=1 invokerid=1 invokername=Jan invokeruid=dWlk clid=2",
    );
    assert_eq!(going(&server), [ClientId(3)]);
    let mut flow = Flow::default();
    let mut batches = Batches::new(1);
    let batch = move_each(&server.0, &mut flow, &ids, ChannelId(2));
    assert_eq!(batches.add(batch), None);
    server.says(
        "notifyclientmoved ctid=2 reasonid=1 invokerid=1 invokername=Jan invokeruid=dWlk clid=3",
    );
    let batch = move_each(&server.0, &mut flow, &ids, ChannelId(2));
    assert_eq!(batches.add(batch).unwrap().problem, None, "all are there");
}

#[test]
fn a_kick_or_ban_says_by_whom_and_why() {
    let by = |name: &str, reason: &str, ban: Option<u64>| By {
        name: name.into(),
        reason: Typed(reason.into()),
        ban: ban.map(Duration::from_secs),
    };
    for (refusal, sentence) in [
        (
            Refusal::Kicked(by("Mara", "Take a break", None)),
            "You were kicked by Mara: Take a break.",
        ),
        (
            Refusal::Kicked(by("Mara", "", None)),
            "You were kicked by Mara.",
        ),
        (
            Refusal::Kicked(by("", "Too quiet!", None)),
            "You were kicked from the server: Too quiet!",
        ),
        (
            Refusal::Kicked(By::default()),
            "You were kicked from the server.",
        ),
        (
            Refusal::Banned(by("Mara", "Spam", Some(7200))),
            "You were banned by Mara for 2 hours: Spam.",
        ),
        (
            Refusal::Banned(by("Mara", "", Some(0))),
            "You were banned by Mara forever.",
        ),
        (
            Refusal::Banned(by("", "", Some(600))),
            "You were banned from this server for 10 minutes.",
        ),
        // Turned away on the way in: the server doesn't say more.
        (
            Refusal::Banned(By::default()),
            "You are banned from this server.",
        ),
    ] {
        assert_eq!(refusal.sentence(), sentence);
        // The log has none of what a person typed.
        let logged = format!("{refusal} {refusal:?}");
        for typed in ["Take a break", "Spam", "quiet"] {
            assert!(!logged.contains(typed), "{logged}");
        }
    }
    for (seconds, words) in [
        (1, " for 1 second"),
        (90, " for 90 seconds"),
        (3_600, " for 1 hour"),
        (5_400, " for 90 minutes"),
        (86_400, " for 1 day"),
        (100_000, " for 28 hours"),
        (2_592_000, " for 30 days"),
    ] {
        assert_eq!(ban_length(Duration::from_secs(seconds)), words);
    }
}

#[test]
fn the_tree_says_who_is_away_and_what_a_channel_says_of_itself() {
    let mut server = Server::new();
    server.comes(4, "Ines", "client_away=1 client_away_message=back\\sat\\s8");
    let none = FullChannels::default();
    let away = |server: &Server, id: u16| {
        let lobby = server.channel(1, &none);
        let member = lobby.members.into_iter().find(|member| member.id == id);
        member.unwrap().away
    };
    assert_eq!(away(&server, 4), Some(Typed("back at 8".into())));
    assert_eq!(away(&server, 2), None);
    server.says("notifyclientupdated clid=2 client_away=1 client_away_message");
    assert_eq!(
        away(&server, 2),
        Some(Typed::default()),
        "away without a word"
    );
    server.says("notifyclientupdated clid=4 client_away=0 client_away_message");
    assert_eq!(away(&server, 4), None);

    let raids = server.channel(2, &none);
    assert!(raids.topic.is_empty() && raids.limit.is_none() && !raids.has_password);
    server.says(
        "notifychanneledited cid=2 reasonid=10 invokerid=2 invokername=Mara invokeruid=dWlk \
         channel_topic=Wednesdays\\nat\\s8 channel_maxclients=5 \
         channel_flag_maxclients_unlimited=0",
    );
    let raids = server.channel(2, &none);
    assert_eq!(&*raids.topic, "Wednesdays at 8", "on one line");
    assert_eq!(raids.limit, Some(5));
    // The log gets the tree's size, not its words.
    assert!(!format!("{raids:?}").contains("Wednesdays"));
}

#[test]
fn people_are_listed_by_name_with_the_talk_power_they_have_now() {
    let mut server = Server::new();
    server.says("notifyclientupdated clid=3 client_talk_power=75");
    let listed = |server: &Server| -> Vec<(String, i32)> {
        let members = server.channel(1, &FullChannels::default()).members;
        let one = |member: Member| (member.name, member.talk_power);
        members.into_iter().map(one).collect()
    };
    let people = |theo: i32| {
        [("Jan", 0), ("Mara", 0), ("Theo", theo)].map(|(name, power)| (name.to_owned(), power))
    };
    assert_eq!(listed(&server), people(75));
    server.says("notifyclientupdated clid=3 client_talk_power=-1");
    assert_eq!(listed(&server), people(-1));
}

#[test]
fn a_full_channel_is_closed_only_once_it_turned_you_away() {
    let mut server = Server::new();
    server.says(
        "notifychanneledited cid=2 reasonid=10 channel_maxclients=1 \
         channel_flag_maxclients_unlimited=0",
    );
    server.says("notifyclientmoved ctid=2 reasonid=0 clid=3");
    let mut full = FullChannels::default();
    let access = |server: &Server, full: &FullChannels| server.channel(2, full).join_access;
    // Some people get in all the same, and nothing says whether you are one of them.
    assert_eq!(access(&server, &full), JoinAccess::Unknown);
    full.turned_away(&server.0, ChannelId(2));
    assert_eq!(access(&server, &full), JoinAccess::Full);
    assert!(!JoinAccess::Full.can_request() && JoinAccess::Full.open_to_you());
    // Room for more, or somebody leaves.
    server.says("notifychanneledited cid=2 reasonid=10 channel_maxclients=2");
    assert_eq!(access(&server, &full), JoinAccess::Unknown);
    server.says("notifychanneledited cid=2 reasonid=10 channel_maxclients=1");
    assert_eq!(access(&server, &full), JoinAccess::Full);
    server.says("notifyclientmoved ctid=1 reasonid=0 clid=3");
    assert_eq!(access(&server, &full), JoinAccess::Unknown);
}
