//! The two data channels marks travel over, on the connection that carries picture and sound.
//! Both ends make them with numbers they agree on, so nothing is negotiated for them.

use anyhow::Result;
use libwebrtc::data_channel::{DataChannel, DataChannelInit, DataChannelState};
use libwebrtc::peer_connection::PeerConnection;

use super::wire;

/// A line pointers skip once this many bytes wait on it: what waits shows where they were.
const BEHIND: u64 = 1024;

pub struct Channels {
    /// Everything that has to arrive, in order.
    marks: DataChannel,
    /// Where a pointer is. The next one makes up for one that got lost.
    pointer: DataChannel,
}

impl Channels {
    /// The channels of a connection. `heard` gets every packet, and `opened` is called once
    /// they can be used, both on WebRTC's own threads.
    pub fn on(
        connection: &PeerConnection,
        heard: impl Fn(&[u8]) + Clone + Send + Sync + 'static,
        opened: impl Fn() + Send + Sync + 'static,
    ) -> Result<Self> {
        let channel = |label, id, ordered, max_retransmits| {
            let channel = connection.create_data_channel(
                label,
                DataChannelInit {
                    ordered,
                    max_retransmits,
                    negotiated: true,
                    id,
                    ..Default::default()
                },
            )?;
            let heard = heard.clone();
            channel.on_message(Some(Box::new(move |message| heard(message.data))));
            anyhow::Ok(channel)
        };
        let channels = Self {
            marks: channel("marks", 1, true, None)?,
            pointer: channel("pointer", 2, false, Some(0))?,
        };
        channels.marks.on_state_change(Some(Box::new(move |state| {
            if state == DataChannelState::Open {
                opened();
            }
        })));
        Ok(channels)
    }

    /// Whether the other end has them too, and the connection stands.
    pub fn are_open(&self) -> bool {
        self.marks.state() == DataChannelState::Open
    }

    /// Sends messages. What can't go now is lost, as it is with the connection.
    pub fn send(&self, marks: &[u8], pointer: &[u8]) {
        for packet in wire::packets(marks) {
            if let Err(error) = self.marks.send(packet, true) {
                tracing::debug!(target: "flexspeak::stream", "marks weren't sent: {error}");
            }
        }
        if !pointer.is_empty() && self.pointer.buffered_amount() < BEHIND {
            let _ = self.pointer.send(pointer, true);
        }
    }
}

impl Drop for Channels {
    fn drop(&mut self) {
        // Nothing of ours is called any more once this returns.
        for channel in [&self.marks, &self.pointer] {
            channel.on_message(None);
            channel.on_state_change(None);
        }
    }
}
