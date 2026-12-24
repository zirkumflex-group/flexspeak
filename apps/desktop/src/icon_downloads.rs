//! Fetches the icons a server keeps for its roles, one at a time and at most one a second, in
//! turn with the other requests nobody waits for (`command_flow`): each counts against the
//! server's flood limit, and your voice shares the connection.

use crate::command_flow::{Flow, Operation, Ticket};
use std::{
    collections::{HashSet, VecDeque},
    time::{Duration, Instant},
};
use tokio::io::AsyncReadExt;
use tsclientlib::{ChannelId, FileDownloadResult, FiletransferHandle, messages::c2s};
use tsproto_packets::packets::OutCommand;

/// How long an icon may take, to be offered and then to arrive.
const PATIENCE: Duration = Duration::from_secs(15);
/// More than any icon a server takes.
const LARGEST: u64 = 1024 * 1024;
/// Below this, an icon is one of the few every client brings along and no server has.
const FIRST_UPLOADED: u32 = 1000;

/// Whether a server has a picture under this number. An icon's number is the checksum of its
/// picture, so what was fetched once holds for good.
pub fn uploaded(icon: u32) -> bool {
    icon >= FIRST_UPLOADED
}

/// Icons to fetch, in the order they are needed.
#[derive(Default)]
pub struct Downloads {
    queue: VecDeque<u32>,
    waiting: Option<Waiting>,
    /// The number of the last transfer.
    transfer: u16,
}

/// An icon asked for.
struct Waiting {
    icon: u32,
    request: Ticket,
    transfer: u16,
    since: Instant,
}

impl Downloads {
    /// Lines an icon up, before those that are only wanted at some point if it is `soon`.
    pub fn want(&mut self, icon: u32, soon: bool) {
        if !uploaded(icon) || self.waiting.as_ref().is_some_and(|one| one.icon == icon) {
            return;
        }
        let queued = self.queue.iter().position(|queued| *queued == icon);
        match (queued, soon) {
            (Some(0), _) | (Some(_), false) => return,
            (Some(place), true) => {
                self.queue.remove(place);
            }
            (None, _) => {}
        }
        if soon {
            self.queue.push_front(icon);
        } else {
            self.queue.push_back(icon);
        }
    }

    /// Drops what isn't wanted any more.
    pub fn only(&mut self, wanted: &HashSet<u32>) {
        self.queue.retain(|icon| wanted.contains(icon));
    }

    /// What was asked for won't be answered: the connection is gone, or the server was too busy.
    pub fn again(&mut self) {
        if let Some(waiting) = self.waiting.take() {
            self.queue.push_front(waiting.icon);
        }
    }

    /// Asks for the next icon once it is its turn. Returns one that isn't coming.
    pub fn tick(&mut self, flow: &mut Flow, now: Instant) -> Option<u32> {
        if let Some(waiting) = &mut self.waiting {
            if flow.queued(waiting.request) {
                waiting.since = now;
            }
            let late = now.saturating_duration_since(waiting.since) >= PATIENCE;
            return late
                .then(|| self.waiting.take().map(|one| one.icon))
                .flatten();
        }
        if !flow.optional_ready(Operation::Icon, now) {
            return None;
        }
        let icon = self.queue.pop_front()?;
        self.transfer = self.transfer.wrapping_add(1);
        let Ok(request) = flow.enqueue(request(icon, self.transfer), Operation::Icon) else {
            self.queue.push_front(icon);
            return None;
        };
        self.waiting = Some(Waiting {
            icon,
            request,
            transfer: self.transfer,
            since: now,
        });
        None
    }

    /// Whether this was the request for the icon waited for.
    pub fn asked(&self, request: Ticket) -> bool {
        self.waiting
            .as_ref()
            .is_some_and(|waiting| waiting.request == request)
    }

    /// The server won't give the icon waited for. Returns which that is.
    pub fn refused(&mut self) -> Option<u32> {
        self.waiting.take().map(|waiting| waiting.icon)
    }

    /// The icon a transfer is for and the request for it, once the server has answered that
    /// either way.
    pub fn answered(&mut self, handle: FiletransferHandle) -> Option<(u32, Ticket)> {
        self.waiting
            .take_if(|waiting| waiting.transfer == handle.0)
            .map(|waiting| (waiting.icon, waiting.request))
    }
}

fn request(icon: u32, transfer: u16) -> OutCommand {
    c2s::OutInitDownloadMessage::new(&mut std::iter::once(c2s::OutInitDownloadPart {
        client_filetransfer_id: transfer,
        name: format!("/icon_{icon}").into(),
        // Icons are the server's own, in no channel.
        channel_id: ChannelId(0),
        channel_password: "".into(),
        seek_position: 0,
        protocol: 1,
    }))
}

/// Reads an icon the server offered.
pub async fn read(file: FileDownloadResult) -> std::io::Result<Vec<u8>> {
    if file.size > LARGEST {
        return Err(std::io::Error::other(format!(
            "{} bytes is too large",
            file.size
        )));
    }
    let mut bytes = vec![0; file.size as usize];
    let mut stream = file.stream;
    tokio::time::timeout(PATIENCE, stream.read_exact(&mut bytes)).await??;
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_is_answered_refused_or_given_up_on() {
        let start = Instant::now();
        let at = |seconds| start + Duration::from_secs(seconds);
        let mut flow = Flow::default();
        let mut downloads = Downloads::default();
        downloads.want(2001, false);
        downloads.want(2002, false);
        assert_eq!(downloads.tick(&mut flow, at(0)), None);
        let first = downloads.waiting.as_ref().expect("asked for").request;
        assert!(flow.queued(first) && downloads.asked(first));
        // Held back while the server wants fewer commands, it isn't late.
        assert_eq!(downloads.tick(&mut flow, at(60)), None);
        // Too many commands: the same one again, in its turn.
        flow.cancel(first);
        downloads.again();
        assert_eq!(downloads.tick(&mut flow, at(61)), None);
        let second = downloads.waiting.as_ref().expect("asked again");
        assert_eq!(second.icon, 2001);
        let (second, transfer) = (second.request, second.transfer);
        assert!(!downloads.asked(first));
        flow.cancel(second);
        // The first try's file is nothing to this one.
        assert_eq!(downloads.answered(FiletransferHandle(transfer - 1)), None);
        let answered = downloads.answered(FiletransferHandle(transfer));
        assert_eq!(answered, Some((2001, second)));
        // No answer at all.
        assert_eq!(downloads.tick(&mut flow, at(62)), None);
        let third = downloads.waiting.as_ref().expect("the next").request;
        flow.cancel(third);
        assert_eq!(downloads.tick(&mut flow, at(70)), None);
        assert_eq!(downloads.tick(&mut flow, at(77)), Some(2002));
        assert_eq!(downloads.refused(), None);
    }

    #[test]
    fn what_is_needed_soon_goes_first_and_nothing_twice() {
        let mut downloads = Downloads::default();
        for icon in [2001, 2002, 2003, 2002, 100] {
            downloads.want(icon, false);
        }
        assert_eq!(downloads.queue, [2001, 2002, 2003], "100 is no server's");
        downloads.want(2003, true);
        downloads.want(2004, true);
        downloads.want(2003, false);
        assert_eq!(downloads.queue, [2004, 2003, 2001, 2002]);
        downloads.only(&HashSet::from([2001, 2004, 2009]));
        assert_eq!(downloads.queue, [2004, 2001]);
    }
}
