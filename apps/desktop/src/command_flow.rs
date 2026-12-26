//! Bounded, paced TeamSpeak control commands. Voice packets bypass this scheduler.
use anyhow::{Result, bail};
use std::{
    collections::{HashMap, VecDeque},
    time::{Duration, Instant},
};
use tsclientlib::{CommandError, Connection, MessageHandle, TsError, prelude::*};
use tsproto_packets::packets::OutCommand;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Ticket(u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Operation {
    Controls,
    /// The name you chose, or your own again once the connection that was lost no longer has it.
    Rename,
    /// That you are away, or back.
    Away,
    /// Whether you have a microphone, and anything to play through.
    Hardware,
    Subscribe,
    Join,
    Statistics,
    Discovery,
    StreamInfo,
    StreamJoin,
    StreamSignal,
    /// One connection candidate of a stream; see `streaming::signals`.
    StreamCandidate,
    StreamLeave,
    StreamStart,
    StreamStop,
    StreamAdmit,
    PublisherInfo,
    Poke,
    Chat,
    Move,
    Moderate,
    Groups,
    /// The names of the server's groups, which not every server sends unasked.
    GroupLists,
    /// Someone's Stats page in the member menu.
    MemberStats,
    /// A channel's description, for About Channel.
    ChannelDescription,
    /// The picture of a role.
    Icon,
}
impl Operation {
    pub fn label(self) -> &'static str {
        match self {
            Self::Controls => "mute/deafen update",
            Self::Rename => "name change",
            Self::Away => "away status",
            Self::Hardware => "device status",
            Self::Subscribe => "channel subscription",
            Self::Join => "channel join",
            Self::Statistics => "connection statistics",
            Self::Discovery => "stream discovery",
            Self::StreamInfo => "stream details",
            Self::StreamJoin => "request to watch",
            Self::StreamSignal => "video connection",
            Self::StreamCandidate => "video connection details",
            Self::StreamLeave => "request to stop watching",
            Self::StreamStart => "start sharing",
            Self::StreamStop => "stop sharing",
            Self::StreamAdmit => "viewer admission",
            Self::PublisherInfo => "publisher information",
            Self::Poke => "poke",
            Self::Chat => "message",
            Self::Move => "client move",
            Self::Moderate => "kick or ban",
            Self::Groups => "group change",
            Self::GroupLists => "group list request",
            Self::MemberStats => "stats request",
            Self::ChannelDescription => "channel description",
            Self::Icon => "icon request",
        }
    }
    pub fn optional(self) -> bool {
        matches!(
            self,
            Self::Statistics | Self::Discovery | Self::PublisherInfo | Self::Icon
        )
    }
    /// Whether Flexspeak sends this again by itself after the server refuses it, so a refusal
    /// needs no one's attention.
    pub fn retried(self) -> bool {
        matches!(
            self,
            Self::Controls
                | Self::Rename
                | Self::Away
                | Self::Hardware
                | Self::Subscribe
                | Self::StreamCandidate
        ) || self.optional()
    }
    fn priority(self) -> u8 {
        match self {
            Self::Controls | Self::Hardware | Self::Join | Self::Subscribe | Self::StreamStop => 0,
            _ if self.optional() => 2,
            _ => 1,
        }
    }
}
struct Queued {
    ticket: Ticket,
    operation: Operation,
    command: OutCommand,
}
struct Pending {
    ticket: Ticket,
    operation: Operation,
    sent: Instant,
}
pub struct Reply {
    pub ticket: Ticket,
    pub operation: Operation,
    pub result: std::result::Result<(), CommandError>,
    pub flooded: bool,
    pub recovered: bool,
}

#[derive(Default)]
pub struct Flow {
    next: u64,
    queue: VecDeque<Queued>,
    pending: HashMap<MessageHandle, Pending>,
    last_send: Option<Instant>,
    last_control: Option<Instant>,
    last_move: Option<Instant>,
    last_optional: Option<Instant>,
    cooldown: Option<Instant>,
    backoff: u64,
    pace_ms: u64,
    /// When the server last asked to slow down, or the pace last eased since.
    slowed: Option<Instant>,
    probe: Option<Ticket>,
    /// How many mute or deafen updates in a row were refused since the cooldown began.
    controls_refused: u32,
}
/// Commands waiting or unanswered, past which ordinary ones are turned away.
const LIMIT: usize = 56;
/// How many of those a stream's connection candidates may take up, so what you ask for
/// always finds room.
const CANDIDATE_ROOM: usize = 40;
/// How long the server must stay content before the pace it slowed halves again.
const EASE: Duration = Duration::from_secs(60);
/// How often a mute or deafen may go out without waiting for its turn: enough for a person at
/// the button, too little for one who keeps pressing it to look like flooding.
const CONTROL_PACE: Duration = Duration::from_secs(1);
/// How soon a mute or deafen may go out during a cooldown, doubling each time the server
/// refuses it again. Nobody hears you until an unmute is confirmed, so it can't wait as long as
/// the rest.
const CONTROL_RETRY: Duration = Duration::from_millis(1500);
const CONTROL_RETRY_MAX: Duration = Duration::from_secs(10);
impl Flow {
    pub fn enqueue(&mut self, command: OutCommand, operation: Operation) -> Result<Ticket> {
        let limit = if operation.priority() == 0 {
            LIMIT + 8
        } else {
            LIMIT
        };
        if self.queue.len() + self.pending.len() >= limit {
            tracing::warn!(
                target: "flexspeak::connection",
                operation = operation.label(),
                queued = self.queue.len(),
                unanswered = self.pending.len(),
                pace_ms = self.pace_ms.max(250),
                slowed = self.cooldown.is_some(),
                "command queue full"
            );
            bail!("Too many pending server commands; wait before trying again");
        }
        self.next += 1;
        let ticket = Ticket(self.next);
        self.queue.push_back(Queued {
            ticket,
            operation,
            command,
        });
        Ok(ticket)
    }
    pub fn cancel(&mut self, ticket: Ticket) -> bool {
        let before = self.queue.len();
        self.queue.retain(|item| item.ticket != ticket);
        before != self.queue.len()
    }
    /// Whether this command still waits to be sent.
    pub fn queued(&self, ticket: Ticket) -> bool {
        self.queue.iter().any(|item| item.ticket == ticket)
    }
    /// Whether a stream's connection candidate may join the queue.
    pub fn has_room(&self) -> bool {
        self.queue.len() + self.pending.len() < CANDIDATE_ROOM
    }
    pub fn cooling_down(&self, now: Instant) -> bool {
        self.cooldown.is_some_and(|until| now < until)
    }
    fn optional_due(&self, now: Instant) -> bool {
        self.last_optional
            .is_none_or(|at| now.saturating_duration_since(at) >= Duration::from_secs(1))
            && self
                .last_send
                .is_none_or(|at| now.saturating_duration_since(at) >= Duration::from_secs(1))
    }
    pub fn optional_ready(&self, operation: Operation, now: Instant) -> bool {
        // One queued request per optional producer lets FIFO scheduling give each a turn.
        // Requiring an empty queue lets the first producer starve all the others.
        operation.optional()
            && self
                .queue
                .iter()
                .all(|item| item.operation.optional() && item.operation != operation)
            && self.pending.len() < 8
            && !self.cooling_down(now)
            && self.probe.is_none()
            && self.optional_due(now)
    }
    /// Whether a mute or deafen may go out although the server wants less of everything.
    fn control_due(&self, now: Instant) -> bool {
        let wait = (CONTROL_RETRY * 2u32.pow(self.controls_refused.min(8)))
            .min(CONTROL_RETRY_MAX)
            .max(Duration::from_millis(self.pace_ms));
        self.slowed
            .max(self.last_control)
            .is_none_or(|at| now.saturating_duration_since(at) >= wait)
    }
    fn next_ready(&self, now: Instant) -> Option<usize> {
        if self.probe.is_some() || self.pending.len() >= 8 {
            return None;
        }
        let control = || {
            self.queue
                .iter()
                .position(|item| item.operation == Operation::Controls)
        };
        if self.cooling_down(now) {
            return self.control_due(now).then(control).flatten();
        }
        let pace = Duration::from_millis(self.pace_ms.max(250));
        let within = |at: Option<Instant>, time| {
            at.is_some_and(|at| now.saturating_duration_since(at) < time)
        };
        if within(self.last_send, pace) {
            // Your voice waits for the server to confirm an unmute, so that one goes ahead of
            // its turn.
            let ahead = pace.max(CONTROL_PACE);
            let control = (!within(self.last_control, ahead)).then(control);
            // People you take along go right behind you, not a turn later.
            let along = || (self.queue.iter()).position(|item| item.operation == Operation::Move);
            let along = (!within(self.last_move, ahead)).then(along);
            return control.flatten().or(along.flatten());
        }
        self.queue
            .iter()
            .enumerate()
            .filter(|(_, item)| !item.operation.optional() || self.optional_due(now))
            .min_by_key(|(_, item)| item.operation.priority())
            .map(|(index, _)| index)
    }
    pub fn flush(&mut self, connection: &mut Connection, now: Instant) -> Result<()> {
        let Some(index) = self.next_ready(now) else {
            return Ok(());
        };
        let item = self.queue.remove(index).unwrap();
        let handle = item.command.send_with_result(connection)?;
        // A mute sent during the cooldown says nothing about whether the rest may go on.
        if self.cooldown.is_some() && !self.cooling_down(now) {
            self.probe = Some(item.ticket);
        }
        self.last_send = Some(now);
        if item.operation == Operation::Controls {
            self.last_control = Some(now);
        }
        if item.operation == Operation::Move {
            self.last_move = Some(now);
        }
        if item.operation.optional() {
            self.last_optional = Some(now);
        }
        self.pending.insert(
            handle,
            Pending {
                ticket: item.ticket,
                operation: item.operation,
                sent: now,
            },
        );
        Ok(())
    }
    fn feedback(&mut self, ticket: Ticket, flooded: bool, success: bool, now: Instant) -> bool {
        let was_probe = self.probe == Some(ticket);
        if was_probe {
            self.probe = None;
        }
        if flooded {
            if !self.cooling_down(now) {
                self.pace_ms = (self.pace_ms.max(250) * 2).min(2000);
                self.backoff = if self.backoff == 0 {
                    10
                } else {
                    (self.backoff * 2).min(60)
                };
                self.cooldown = Some(now + Duration::from_secs(self.backoff));
            }
            self.slowed = Some(now);
            return false;
        }
        let recovered = was_probe && success;
        if recovered {
            self.cooldown = None;
            self.backoff = 0;
            self.controls_refused = 0;
        }
        // The slower pace is for a server that is short of patience now, not for the rest of
        // the connection: it eases while the server keeps taking commands.
        if success
            && self.cooldown.is_none()
            && self.pace_ms > 250
            && self
                .slowed
                .is_none_or(|at| now.saturating_duration_since(at) >= EASE)
        {
            self.pace_ms = (self.pace_ms / 2).max(250);
            self.slowed = Some(now);
        }
        recovered
    }
    pub fn result(
        &mut self,
        handle: MessageHandle,
        result: std::result::Result<(), CommandError>,
        now: Instant,
    ) -> Option<Reply> {
        let item = self.pending.remove(&handle)?;
        let flooded = result
            .as_ref()
            .is_err_and(|error| error.error == TsError::ClientIsFlooding);
        if item.operation == Operation::Controls {
            // The refusal that starts a cooldown isn't one of a retry.
            self.controls_refused = if flooded && self.cooldown.is_some() {
                self.controls_refused + 1
            } else {
                0
            };
        }
        let recovered = self.feedback(item.ticket, flooded, result.is_ok(), now);
        if flooded {
            tracing::debug!(
                target: "flexspeak::connection",
                operation = item.operation.label(),
                wait_s = self.wait_seconds(now),
                pace_ms = self.pace_ms,
                controls_refused = self.controls_refused,
                "refused as flooding"
            );
        }
        Some(Reply {
            ticket: item.ticket,
            operation: item.operation,
            result,
            flooded,
            recovered,
        })
    }
    /// Notes that a command was answered by what it asked for: a reply of its own may not come,
    /// and it would be waited for in vain. Says whether that ended a cooldown.
    pub fn answered(&mut self, ticket: Ticket, now: Instant) -> bool {
        let before = self.pending.len();
        self.pending.retain(|_, item| item.ticket != ticket);
        self.pending.len() < before && self.feedback(ticket, false, true, now)
    }
    pub fn expired(&mut self, now: Instant) -> Vec<(Ticket, Operation)> {
        let mut expired = Vec::new();
        self.pending.retain(|_, item| {
            let keep = now.saturating_duration_since(item.sent) < Duration::from_secs(10);
            if !keep {
                expired.push((item.ticket, item.operation));
            }
            keep
        });
        if expired
            .iter()
            .any(|(ticket, _)| Some(*ticket) == self.probe)
        {
            self.probe = None;
        }
        expired
    }
    pub fn flood_detail(&self, operation: Operation, now: Instant) -> String {
        format!(
            "The server asked Flexspeak to slow down, so the {} wasn't sent. Try again in about {} seconds.",
            operation.label(),
            self.wait_seconds(now)
        )
    }
    pub fn wait_seconds(&self, now: Instant) -> u64 {
        self.cooldown.map_or(0, |until| {
            until
                .saturating_duration_since(now)
                .as_secs()
                .saturating_add(1)
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioState {
    pub muted: bool,
    pub deafened: bool,
}
pub struct Controls {
    pub desired: AudioState,
    pub confirmed: Option<AudioState>,
    pub pending: Option<(Ticket, AudioState)>,
    changed: Instant,
    /// When the change may be sent.
    due: Instant,
    blocked: bool,
}
/// Changes that follow each other this closely are toggling: only where it ends is sent.
const TOGGLING: Duration = Duration::from_millis(150);
impl Controls {
    pub fn new(now: Instant) -> Self {
        Self {
            desired: AudioState {
                muted: true,
                deafened: false,
            },
            confirmed: None,
            pending: None,
            changed: now - Duration::from_secs(1),
            due: now,
            blocked: false,
        }
    }
    /// The first change goes out at once, as the microphone stays closed until the server has
    /// confirmed it. Another one right behind it waits until no more follow.
    pub fn changed(&mut self, flow: &mut Flow, now: Instant) {
        let toggling = now.saturating_duration_since(self.changed) < TOGGLING;
        self.due = if toggling { now + TOGGLING } else { now };
        self.changed = now;
        self.blocked = false;
        if self.pending.is_some_and(|(ticket, _)| flow.cancel(ticket)) {
            self.pending = None;
        }
    }
    pub fn needs_send(&self, now: Instant) -> bool {
        self.pending.is_none()
            && !self.blocked
            && self.confirmed != Some(self.desired)
            && now >= self.due
    }
    pub fn capture_allowed(&self) -> bool {
        !self.desired.muted && !self.desired.deafened && self.confirmed == Some(self.desired)
    }
    pub fn reply(&mut self, ticket: Ticket, success: bool, retry: bool) -> bool {
        let Some((pending, sent)) = self.pending else {
            return false;
        };
        if pending != ticket {
            return false;
        }
        self.pending = None;
        if success {
            self.confirmed = Some(sent);
        } else {
            self.blocked = !retry && self.desired == sent;
        }
        true
    }
    /// No answer came in time. The server may have taken it or not, so it is told once more.
    pub fn unanswered(&mut self, ticket: Ticket) -> bool {
        let ours = self.reply(ticket, false, true);
        if ours {
            self.confirmed = None;
        }
        ours
    }
    pub fn reconnect(&mut self, now: Instant) {
        self.confirmed = None;
        self.pending = None;
        self.blocked = false;
        self.changed = now - Duration::from_secs(1);
        self.due = now;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn command() -> OutCommand {
        use tsproto_packets::packets::{Direction, Flags, PacketType};
        OutCommand::new(Direction::C2S, Flags::empty(), PacketType::Command, "test")
    }
    #[test]
    fn queued_work_is_paced_prioritized_and_reserves_space_for_controls() {
        let now = Instant::now();
        let mut flow = Flow::default();
        let info = flow.enqueue(command(), Operation::Statistics).unwrap();
        assert!(
            !flow.optional_ready(Operation::Statistics, now),
            "Do not pile up requests from the same optional producer"
        );
        assert_eq!(
            flow.next_ready(now),
            Some(0),
            "An admitted optional command must dispatch"
        );
        let control = flow.enqueue(command(), Operation::Controls).unwrap();
        assert_eq!(flow.queue[flow.next_ready(now).unwrap()].ticket, control);
        flow.last_send = Some(now);
        flow.last_control = Some(now);
        assert!(flow.next_ready(now + Duration::from_millis(249)).is_none());
        assert_eq!(flow.next_ready(now + Duration::from_millis(250)), Some(1));
        flow.cancel(control);
        assert!(flow.next_ready(now + Duration::from_millis(500)).is_none());
        assert_eq!(flow.next_ready(now + Duration::from_secs(1)), Some(0));
        flow.cancel(info);
        for _ in 0..56 {
            flow.enqueue(command(), Operation::StreamSignal).unwrap();
        }
        assert!(flow.enqueue(command(), Operation::Discovery).is_err());
        for _ in 0..8 {
            flow.enqueue(command(), Operation::Controls).unwrap();
        }
        assert!(flow.enqueue(command(), Operation::Controls).is_err());
    }
    #[test]
    fn a_mute_goes_ahead_of_its_turn_once_a_second() {
        let now = Instant::now();
        let ms = Duration::from_millis;
        let mut flow = Flow::default();
        flow.enqueue(command(), Operation::StreamSignal).unwrap();
        flow.last_send = Some(now);
        assert_eq!(flow.next_ready(now), None);
        flow.enqueue(command(), Operation::Controls).unwrap();
        assert_eq!(flow.next_ready(now), Some(1));
        // Toggled again right after, it waits for its turn like the rest.
        flow.last_control = Some(now);
        assert_eq!(flow.next_ready(now + ms(100)), None);
        assert_eq!(flow.next_ready(now + ms(250)), Some(1));
        flow.last_send = Some(now + ms(900));
        assert_eq!(flow.next_ready(now + ms(999)), None);
        assert_eq!(flow.next_ready(now + ms(1000)), Some(1));
        // Never while the server wants less of everything, or owes us eight answers.
        flow.pace_ms = 2000;
        assert_eq!(flow.next_ready(now + ms(1000)), None);
        flow.pace_ms = 0;
        flow.cooldown = Some(now + ms(5000));
        assert_eq!(flow.next_ready(now + ms(1000)), None);
        flow.cooldown = None;
        for handle in 0..8 {
            flow.pending.insert(
                MessageHandle(handle),
                Pending {
                    ticket: Ticket(100),
                    operation: Operation::StreamSignal,
                    sent: now,
                },
            );
        }
        assert_eq!(flow.next_ready(now + ms(1000)), None);
    }

    #[test]
    fn people_you_take_along_go_right_behind_you() {
        let now = Instant::now();
        let ms = Duration::from_millis;
        let mut flow = Flow::default();
        flow.enqueue(command(), Operation::Chat).unwrap();
        flow.enqueue(command(), Operation::Move).unwrap();
        flow.last_send = Some(now);
        assert_eq!(flow.next_ready(now), Some(1));
        // Another one right after it keeps to the pace.
        flow.last_move = Some(now);
        assert_eq!(flow.next_ready(now + ms(100)), None);
        assert_eq!(flow.next_ready(now + ms(250)), Some(0));
        // Never while the server wants less of everything.
        flow.last_move = None;
        flow.cooldown = Some(now + ms(5000));
        assert_eq!(flow.next_ready(now + ms(100)), None);
    }

    fn sent(flow: &mut Flow, handle: u16, operation: Operation, now: Instant) {
        let ticket = Ticket(1000 + u64::from(handle));
        let pending = Pending {
            ticket,
            operation,
            sent: now,
        };
        flow.pending.insert(MessageHandle(handle), pending);
        flow.last_send = Some(now);
        if operation == Operation::Controls {
            flow.last_control = Some(now);
        }
    }
    fn refused() -> std::result::Result<(), CommandError> {
        Err(CommandError {
            error: TsError::ClientIsFlooding,
            missing_permission: None,
        })
    }

    /// Nobody hears you until the server has confirmed an unmute, so ten seconds are too long.
    #[test]
    fn an_unmute_refused_as_flooding_is_tried_again_soon_and_alone() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut flow = Flow::default();
        sent(&mut flow, 1, Operation::Controls, start);
        assert!(flow.result(MessageHandle(1), refused(), start).is_some());
        flow.enqueue(command(), Operation::Join).unwrap();
        assert_eq!(flow.next_ready(at(9_999)), None, "The rest waits");
        flow.enqueue(command(), Operation::Controls).unwrap();
        assert_eq!(flow.next_ready(at(1_499)), None);
        assert_eq!(flow.next_ready(at(1_500)), Some(1));
        // Refused again, it waits twice as long, and the others no longer than before.
        sent(&mut flow, 2, Operation::Controls, at(1_500));
        flow.result(MessageHandle(2), refused(), at(1_500));
        assert_eq!(flow.next_ready(at(4_499)), None);
        assert_eq!(flow.next_ready(at(4_500)), Some(1));
        assert!(flow.cooling_down(at(9_999)) && !flow.cooling_down(at(10_000)));
        // Taken, it doesn't end the cooldown for the others.
        sent(&mut flow, 3, Operation::Controls, at(4_500));
        let reply = flow.result(MessageHandle(3), Ok(()), at(4_500)).unwrap();
        assert!(!reply.recovered && flow.cooling_down(at(4_500)));
        // Pressed again meanwhile, it still keeps its distance.
        assert_eq!(flow.next_ready(at(5_999)), None);
        assert_eq!(flow.next_ready(at(6_000)), Some(1));
    }

    /// The server counts what it refuses as well, and shuts out an address that goes on.
    #[test]
    fn an_unmute_refused_on_and_on_is_tried_less_and_less_often() {
        let start = Instant::now();
        let mut flow = Flow::default();
        flow.enqueue(command(), Operation::Controls).unwrap();
        let mut tries = Vec::new();
        for ms in (0..60_000).step_by(10) {
            let now = start + Duration::from_millis(ms);
            if flow.next_ready(now).is_some() {
                let handle = tries.len() as u16;
                sent(&mut flow, handle, Operation::Controls, now);
                if flow.cooldown.is_some() && !flow.cooling_down(now) {
                    flow.probe = Some(Ticket(1000 + u64::from(handle)));
                }
                flow.result(MessageHandle(handle), refused(), now);
                tries.push(ms);
            }
        }
        assert_eq!(tries[..3], [0, 1_500, 4_500]);
        assert!(
            tries[2..].windows(2).all(|two| two[1] - two[0] >= 5_000),
            "{tries:?}"
        );
    }

    /// Someone hammering the mute button sends no more than the pace every command keeps to.
    #[test]
    fn toggling_on_and_on_stays_within_the_pace() {
        let start = Instant::now();
        let mut flow = Flow::default();
        let mut controls = Controls::new(start);
        controls.confirmed = Some(controls.desired);
        let mut sent = Vec::new();
        for ms in (0..10_000).step_by(10) {
            let now = start + Duration::from_millis(ms);
            if ms % 160 == 0 {
                controls.desired.muted = !controls.desired.muted;
                controls.changed(&mut flow, now);
            }
            if controls.needs_send(now) {
                let ticket = flow.enqueue(command(), Operation::Controls).unwrap();
                controls.pending = Some((ticket, controls.desired));
            }
            if let Some(index) = flow.next_ready(now) {
                let item = flow.queue.remove(index).unwrap();
                flow.last_send = Some(now);
                flow.last_control = Some(now);
                sent.push(now);
                // The server answers at once.
                controls.reply(item.ticket, true, false);
            }
        }
        assert!(sent.len() > 10);
        assert!(
            sent.windows(2)
                .all(|two| two[1] - two[0] >= Duration::from_millis(250))
        );
    }

    #[test]
    fn only_requests_flexspeak_resends_itself_count_as_retried() {
        for operation in [
            Operation::Controls,
            Operation::Rename,
            Operation::Subscribe,
            Operation::Statistics,
            Operation::Discovery,
            Operation::PublisherInfo,
            Operation::StreamCandidate,
        ] {
            assert!(operation.retried(), "{operation:?}");
        }
        for operation in [
            Operation::Join,
            Operation::Poke,
            Operation::Chat,
            Operation::Move,
            Operation::Moderate,
            Operation::Groups,
            Operation::MemberStats,
            Operation::StreamJoin,
            Operation::StreamStart,
        ] {
            assert!(!operation.retried(), "{operation:?}");
        }
    }

    #[test]
    fn real_reply_tracking_and_expiry_never_mistake_an_old_ack_for_recovery() {
        let now = Instant::now();
        let mut flow = Flow::default();
        flow.pending.insert(
            MessageHandle(10),
            Pending {
                ticket: Ticket(1),
                operation: Operation::Controls,
                sent: now,
            },
        );
        let reply = flow
            .result(
                MessageHandle(10),
                Err(CommandError {
                    error: TsError::ClientIsFlooding,
                    missing_permission: None,
                }),
                now,
            )
            .unwrap();
        assert!(reply.flooded && !reply.recovered);
        assert_eq!(reply.operation, Operation::Controls);
        flow.pending.insert(
            MessageHandle(11),
            Pending {
                ticket: Ticket(2),
                operation: Operation::Statistics,
                sent: now,
            },
        );
        assert!(
            !flow
                .result(MessageHandle(11), Ok(()), now + Duration::from_secs(1))
                .unwrap()
                .recovered
        );
        flow.probe = Some(Ticket(3));
        flow.pending.insert(
            MessageHandle(12),
            Pending {
                ticket: Ticket(3),
                operation: Operation::Statistics,
                sent: now + Duration::from_secs(10),
            },
        );
        assert_eq!(
            flow.expired(now + Duration::from_secs(20)),
            vec![(Ticket(3), Operation::Statistics)]
        );
        assert!(flow.probe.is_none() && flow.cooldown.is_some());
        assert!(
            flow.result(MessageHandle(12), Ok(()), now + Duration::from_secs(21))
                .is_none()
        );
        assert_eq!(
            flow.pace_ms, 500,
            "Flood feedback reduces the ongoing command rate"
        );
    }
    /// The line was gone for longer than an answer is waited for, and came back.
    #[test]
    fn a_file_on_its_way_is_an_answer_and_ends_a_cooldown() {
        let now = Instant::now();
        let mut flow = Flow::default();
        let (icon, other) = (Ticket(1), Ticket(2));
        for (handle, ticket) in [(1, icon), (2, other)] {
            let pending = Pending {
                ticket,
                operation: Operation::Icon,
                sent: now,
            };
            flow.pending.insert(MessageHandle(handle), pending);
        }
        flow.cooldown = Some(now);
        flow.probe = Some(icon);
        assert!(flow.answered(icon, now));
        assert!(flow.cooldown.is_none() && flow.probe.is_none());
        assert_eq!(flow.pending.len(), 1);
        // A reply that comes after all has nothing left to say.
        assert!(!flow.answered(icon, now));
        assert!(flow.result(MessageHandle(1), Ok(()), now).is_none());
    }

    #[test]
    fn an_unmute_without_an_answer_is_sent_again() {
        let now = Instant::now();
        let mut flow = Flow::default();
        let mut controls = Controls::new(now);
        controls.confirmed = Some(controls.desired);
        controls.desired.muted = false;
        controls.changed(&mut flow, now);
        controls.pending = Some((Ticket(1), controls.desired));
        assert!(controls.unanswered(Ticket(1)));
        assert!(!controls.capture_allowed());
        assert!(controls.needs_send(now), "Nobody presses the button again");
        // Muted again before that: the server may have taken the unmute, so it is told too.
        let unmuted = std::mem::replace(&mut controls.desired.muted, true);
        assert!(!unmuted && controls.needs_send(now));
        controls.desired.muted = false;
        controls.pending = Some((Ticket(2), controls.desired));
        assert!(!controls.unanswered(Ticket(1)), "Only the latest counts");
        controls.reply(Ticket(2), true, false);
        assert!(controls.capture_allowed());
    }
    #[test]
    fn returning_to_confirmed_state_cancels_unsent_toggles() {
        let now = Instant::now();
        let mut flow = Flow::default();
        let mut controls = Controls::new(now);
        controls.confirmed = Some(controls.desired);
        controls.desired.muted = false;
        let ticket = flow.enqueue(command(), Operation::Controls).unwrap();
        controls.pending = Some((ticket, controls.desired));
        controls.desired.muted = true;
        controls.changed(&mut flow, now);
        assert!(flow.queue.is_empty() && controls.pending.is_none());
        assert!(!controls.needs_send(now + Duration::from_secs(1)));
        assert!(!controls.capture_allowed());
    }
    #[test]
    fn cooldown_waits_for_one_new_probe_and_ignores_old_successes() {
        let now = Instant::now();
        let mut flow = Flow::default();
        assert!(!flow.feedback(Ticket(1), true, false, now));
        assert!(flow.cooling_down(now + Duration::from_secs(9)));
        flow.feedback(Ticket(2), true, false, now + Duration::from_secs(1));
        assert!(!flow.cooling_down(now + Duration::from_secs(10)));
        assert!(!flow.feedback(Ticket(3), false, true, now + Duration::from_secs(11)));
        assert!(flow.cooldown.is_some());
        flow.probe = Some(Ticket(4));
        assert!(!flow.optional_ready(Operation::Statistics, now + Duration::from_secs(12)));
        flow.feedback(Ticket(4), true, false, now + Duration::from_secs(12));
        assert!(flow.cooling_down(now + Duration::from_secs(31)));
        flow.probe = Some(Ticket(5));
        assert!(flow.feedback(Ticket(5), false, true, now + Duration::from_secs(33)));
        assert!(flow.cooldown.is_none());
    }
    #[test]
    fn a_slowed_pace_eases_once_the_server_is_content_again() {
        let now = Instant::now();
        let mut flow = Flow::default();
        flow.feedback(Ticket(1), true, false, now);
        flow.probe = Some(Ticket(2));
        flow.feedback(Ticket(2), true, false, now + Duration::from_secs(11));
        assert_eq!(flow.pace_ms, 1000);
        flow.probe = Some(Ticket(3));
        let later = now + Duration::from_secs(40);
        assert!(flow.feedback(Ticket(3), false, true, later));
        assert_eq!(flow.pace_ms, 1000, "Not straight after a slow-down");
        assert!(!flow.feedback(Ticket(4), false, false, later + EASE));
        assert_eq!(flow.pace_ms, 1000, "A refusal is no sign of patience");
        flow.feedback(Ticket(5), false, true, later + EASE);
        assert_eq!(flow.pace_ms, 500);
        flow.feedback(
            Ticket(6),
            false,
            true,
            later + EASE + Duration::from_secs(1),
        );
        assert_eq!(flow.pace_ms, 500, "One step a minute");
        flow.feedback(Ticket(7), false, true, later + EASE * 2);
        flow.feedback(Ticket(8), false, true, later + EASE * 3);
        assert_eq!(flow.pace_ms, 250);
    }
    #[test]
    fn toggles_coalesce_and_old_acknowledgements_cannot_unmute_newer_intent() {
        let now = Instant::now();
        let mut flow = Flow::default();
        let mut controls = Controls::new(now);
        controls.confirmed = Some(controls.desired);
        controls.desired.muted = false;
        controls.changed(&mut flow, now);
        assert!(
            controls.needs_send(now),
            "The first change waits for nothing"
        );
        assert!(!controls.capture_allowed());
        controls.pending = Some((Ticket(1), controls.desired));
        controls.desired.muted = true;
        controls.changed(&mut flow, now + Duration::from_millis(50));
        controls.reply(Ticket(1), true, false);
        assert!(!controls.capture_allowed());
        assert!(
            !controls.needs_send(now + Duration::from_millis(199)),
            "One right behind it waits for more"
        );
        assert!(controls.needs_send(now + Duration::from_millis(200)));
        controls.pending = Some((Ticket(2), controls.desired));
        controls.reply(Ticket(2), false, true);
        assert!(controls.needs_send(now + Duration::from_secs(1)));
    }
}
