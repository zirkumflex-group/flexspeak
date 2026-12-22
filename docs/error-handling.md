# Errors and server command pacing

Problems show as notice cards stacked under the title bar (`apps/desktop/src/ui/notices.rs`, fed by `apps/desktop/src/alerts.rs`), one per source: connection and audio failures, server command rejection, join failures, settings load and save, shortcut registration, trace recording and export, and streaming failures. A card has a title, a sentence or two and at most one action. Notices never cover the window or take the keyboard; everything behind them keeps working. Over Settings, which takes every press while it is open, they are handed to it (`notices::OVER_SETTINGS`), so their buttons work there too.

## Error lifetime

- A problem that is a state (a missing device, a shortcut another app holds) stays until it recovers, which clears it on its own. A one-off failure, such as a refused poke or message, fades after a few seconds. Any card can be closed, and a closed problem stays quiet until it recovers or the user retries that operation.
- There is one card per source. Repeated reports update it rather than adding cards; three show at once and the rest wait behind a count. Details are cut at 200 characters; the rest is in the log or the settings the card points to.
- Recovery clears only the corresponding source. An unrelated successful command cannot clear a flood error. A failed server update cannot be presented as acknowledged.
- Incorrect channel passwords stay inside the existing password prompt.
- While Settings is open the cards sit in the bottom corner, clear of its header.
- Missing/stale peer telemetry and unsupported-platform capabilities remain status and tooltip information, not notices.

## Lost connections

A connection that drops keeps its window: the last known channels and chat stay, dimmed, under one strip that says Connection lost, why (the server shut down, is restarting, isn't answering, is full; the network or the server's address is unreachable), and when it is tried next, with Try Now and Disconnect. The drop plays its sound once and adds one line to the server log; the attempts after it add no card, sound or line, and Reconnected says when one gets through. Mute and deafen changes made meanwhile apply once it's back.

The protocol library schedules the attempts on its own (`vendor/tsclientlib`, `RECONNECT_DELAYS`), for as long as it takes:

- After a server shutdown or a server that stopped answering, the first try waits 10 s, then 10, 10, 15, 20, 30 and 45 s, then once a minute. After the network refused a packet it starts at 1 s.
- Each wait is up to a quarter longer at random, so everyone a restart dropped doesn't come back in the same second.
- A connection that drops again within a minute of coming back carries on up the ladder instead of starting over.
- A server that answers it is starting, stopping or full is asked again later. A wrong password, a ban or a server whose identity changed ends it with the usual card, since asking again can't help.
- Try Now skips the wait. Reconnect Now, in the Connection unstable band, drops a connection that has gone quiet and tries a new one after a second, with nothing to explain on the strip but "Reconnecting…".

Only a connection that was up retries indefinitely. A first connect that gets nowhere still gives up after 40 seconds with a card.

## Audio buffer glitches

CPAL's `ErrorKind::Xrun` reports a buffer underrun/overrun while the audio stream continues. On Windows, WASAPI emits it for a capture-buffer discontinuity. Input and output callbacks keep `Xrun` out of the fatal-error queue, so a glitch does not stop the voice session or local microphone test with **Audio unavailable**. Repeated glitches cannot fill that queue or crowd out a later device failure. Device removal, stream invalidation, permission errors and other failures still use the existing stop/error path. This prevents a recoverable glitch from disconnecting the session; it does not eliminate audio dropouts caused by device or scheduling delays. See [CPAL's error categories](https://docs.rs/cpal/0.18.2/cpal/enum.ErrorKind.html#variant.Xrun).

Screen-sharing capture and publishing errors use their own notice source. Stopping capture does not wait for a server acknowledgement. Publishing commands use the same scheduler; a late start notification after cancellation is taken down instead of restarting capture.

## Control commands

`apps/desktop/src/command_flow.rs` schedules application-issued TeamSpeak control commands. Voice packets and protocol keepalives bypass it.

- At most 64 queued/in-flight commands, with eight slots reserved for controls, joining and subscription. At most eight are in flight.
- Initially at least 250 ms between control commands. Interactive commands precede stream signaling, which precedes optional statistics/discovery/publisher metadata.
- Optional producers share one slot, send at most once per second, and wait for a quiet second after other commands. Existing per-client refresh intervals also apply.
- Mute/deafen changes apply to local protection immediately after delivery to the audio worker. A 150 ms coalescing window combines rapid toggles into the latest desired state. Only one combined audio-state command is outstanding; unsent obsolete updates are cancelled.
- The UI keeps local choices and acknowledged server state separate, showing pending/unconfirmed server updates when they differ. Unmuted microphone transmission requires acknowledgement of the current unmuted/undeafened state as well as the protocol's permission check. Muting is never delayed by the scheduler.
- Acknowledgement tracking records only the operation kind. Raw commands, channel passwords, SDP and ICE data are not logged.

## Flood response

A `ClientIsFlooding` reply identifies which scheduled operation failed. It starts a 10-second cooldown, doubling to 20/40/60 seconds if recovery attempts are also rejected. Additional rejected replies from the same burst do not repeatedly extend the cooldown. The ongoing command interval also doubles after flood feedback, up to two seconds, until reconnecting.

During cooldown, optional requests pause. Local mute/deafen choices remain effective, with only their latest unsent state retained. New joins and viewing requests report the cooldown instead of accumulating delayed actions. Rejected joins and video negotiation are not automatically replayed. A flood-rejected active video attempt stops locally; use Watch again afterward.

After cooldown, only one command is allowed through as a recovery probe. Other commands wait for its acknowledgement. Only a successful new probe clears the flood incident; old replies and elapsed time alone do not. Sent commands time out after ten seconds, releasing their tracking slot without treating a late reply as recovery. Permission failures retain their own behavior rather than being mistaken for flooding.

These are application-side controls, not a claim to know the server's command weights or configured thresholds. Server permissions and anti-flood settings are unchanged. Continued rejection still produces a dismissible, deduplicated incident.
