# Errors and server command pacing

Problems show as notice cards stacked under the title bar, and under the strip about the connection while there is one (`apps/desktop/src/ui/notices.rs`, fed by `apps/desktop/src/alerts.rs`), one per source: connection and audio failures, server command rejection, join failures, settings load and save, shortcut registration, trace recording and export, and streaming failures. A card has a title, a sentence or two and at most one action. Pokes, updates and questions use the same cards. Notices never cover the window or take the keyboard; everything behind them keeps working. Over Settings, which takes every press while it is open, they are handed to it (`notices::OVER_SETTINGS`), so their buttons work there too.

## Error lifetime

- A problem that is a state (a missing device, a shortcut another app holds) stays until it recovers, which clears it on its own. A one-off failure, such as a refused poke or message, fades after a few seconds. Any card can be closed, and a closed problem stays quiet until it recovers or the user retries that operation.
- There is one card per source. Repeated reports update it rather than adding cards; three show at once and the rest wait behind a count. Details are cut at 200 characters; the rest is in the log or the settings the card points to.
- What you ask for several people at once (`batches.rs`) is one thing with one card: once the server has answered for all of them, it names those it didn't work for, by reason.
- What fails on this computer, a file, a folder, a device or a download, is told in plain words too (`file_words.rs`): what didn't work and why, without the system's code, and in the system's own words only for the rare error the app has none for. The code goes to the log, where problem reports take it from.
- What a server refuses is told in plain words (`client::refusal`), the same in a card, a tooltip and the chat. The server's own name for it goes to the log's `request refused` line, which is where problem reports take it from. A connection that failed or ended is told the same way (`client::connection_error`), and the protocol library's words for it are only in the log and the Error Log.
- Recovery clears only the corresponding source. An unrelated successful command cannot clear a flood error. A poke, move, kick or group change that worked clears no card either, since a card that shows by then is about another one; asking for the next does. A failed server update cannot be presented as acknowledged.
- A kick or a ban says by whom, why and for how long, as far as the server says. What somebody typed, such as that reason or a nickname a server refused, is on the card and in the Error Log but never in the log file.
- Incorrect channel passwords stay inside the existing password prompt.
- While Settings is open the cards sit in the bottom corner, clear of its header. A settings file that can't be read has no card while **Settings → General** is open, which says the same with what to do about it (`notices::said_on_the_page`).
- Missing/stale peer telemetry and unsupported-platform capabilities remain status and tooltip information, not notices.

## Lost connections

A connection that drops keeps its window: the last known channels, the log and the stage stay, dimmed and out of reach, under one strip that says Connection lost, why (the server shut down, is restarting, isn't answering, is full or can't be found; the network changed or isn't available), and when it is tried next, with Try Now and Disconnect. The buttons for your microphone and your sound stay as they are under the channels, and work. The drop plays its sound once and adds one line to the server log; the attempts after it add no card, sound or line, and Reconnected says when one gets through. Mute, deafen, nickname and away changes made meanwhile apply once it's back.

The protocol library schedules the attempts on its own (`vendor/tsclientlib`, `RECONNECT_DELAYS`), for as long as it takes:

- The waits are 1, 2, 5, 10, 10, 10 and 15 s, then 15 s each time. A server that said it shuts down is given 10 s before the first try; after 30 s without an answer, or once the network refused a packet, it starts at 1 s.
- Each wait is up to a quarter longer at random, so everyone a restart dropped doesn't come back in the same second.
- A connection that drops again within a minute of coming back carries on up the ladder instead of starting over.
- A server that answers it is starting, stopping or full is asked again later. A ban or a server whose identity changed ends it with the usual card, since asking again can't help. A wrong password asks for the right one, and the connection made with it takes you back like any other here; servers that ask at the same time are asked about one after the other.
- Try Now skips the wait, or starts an attempt over that has been under way for a second. Reconnect Now, in the Connection unstable strip, drops a connection that has gone quiet and tries a new one at once, with nothing to explain on the strip but "Reconnecting…".
- An attempt tries the address the server had last time at once, while the name is looked up beside it, and checks that the same server answers there. The steps of the lookup run side by side and get 5 s each, so a name server that doesn't answer holds up nothing.
- You come back to the channel you were in, one with a password included. The password is kept in memory for as long as you stay there, and never logged.
- What you shared goes live again as it was, once you are back in the channel it ran in within two minutes, as after an update's restart ([what comes back and what doesn't](releases.md)). With **Share again by itself** off, or after a longer break, a notice says that the share is over. What you watched opens again if it is back within a minute. The same goes for a stream whose streamer dropped out while you watched ([streaming](streaming.md#several-servers)).
- Until the server notices that the old connection is gone it puts a number behind your name. The client asks for the name itself again once it is free.
- If you were away, the server is told again, with your message.

A new network, a VPN going up or down, or the computer waking from sleep ends a connection without either side being told. `apps/desktop/src/network.rs` compares the address packets to the server leave from twice a second. When another one has held for half a second and the server has answered nothing for two, or two seconds after waking without an answer, the client connects anew instead of waiting out the 30 s. While it waits between attempts, a network that comes back starts the next one at once. "No answer" means just that: voice that still arrives doesn't count, only answers to what the client sends.

A connection that is over while the window is in the background (a kick, a ban, a refused password, a first one that didn't get through) also shows a system notification, in the words of its card, or saying that the server asks for a password. Each server has one at a time, which goes again once you are back on it or have looked at the window. What you end yourself shows none.

Connecting by hand gives up after 40 seconds with a card. A server that connects by itself, at sign-in or after an update's restart, keeps trying like a dropped one, since the internet may not be up yet and nobody may be there to press Connect: its place says why it isn't there yet and when it is tried next, with Try Now and Cancel. A server that turns it away (a wrong password, a ban, an identity it doesn't take) still ends it.

## Missing devices

Nothing about devices refuses or ends a connection. Without a microphone you hear everyone, and with nothing to play through you read and watch. The server is told which of the two is missing, so others see it beside your name as they do of people on TeamSpeak. A microphone that is there but won't open, as when Windows' privacy settings keep it from Flexspeak, counts as missing. Only the microphone test needs both.

One card for all servers says what is missing, or which device stands in for a chosen one, and leads to the page where that one is chosen; it goes by itself. `hub.rs` looks for what is missing every 1.5 s, and for a chosen device to come back or another default in the system every 2 s. The devices it finds open on a thread of their own while those in use play on. After one went or came, the card waits up to 2 s for that to settle: the system still lists a device for a moment after it is gone, and a headset comes back in two parts. What the system itself says about a failure goes to the log and the Error Log, never on the card.

## Audio buffer glitches

CPAL's `ErrorKind::Xrun` reports a buffer underrun/overrun while the audio stream continues. On Windows, WASAPI emits it for a capture-buffer discontinuity. Input and output callbacks keep `Xrun` out of the fatal-error queue, so a glitch stops neither the voices nor the local microphone test. Repeated glitches cannot fill that queue or crowd out a later device failure. Device removal, stream invalidation, permission errors and other failures count as a device that is gone. This does not eliminate audio dropouts caused by device or scheduling delays. See [CPAL's error categories](https://docs.rs/cpal/0.18.2/cpal/enum.ErrorKind.html#variant.Xrun).

A panic on the audio thread is treated like a lost device: every connection stays up, voices and streams start over, and the devices open again, at once after a minute of running well, otherwise after 1.5 s and then up to 15 s apart. The log has the panic (`flexspeak::crash`) and `Audio panicked; starting it over`.

What goes wrong with a share has a notice source for each kind, so a card never says more than what happened: it never went live (Couldn't start sharing), it was live and ended against your will (Screen sharing stopped), it goes on without your PC's sound, or one viewer couldn't be let in, which passes by itself, since the share goes on for everyone else. Going live clears the first two. Each says in plain words what to do; what was behind it is the `sharing trouble` line in the log. A share that ended because you changed channels, were moved or the server ended it is no error: a card offers to share it again where you are. Stopping capture does not wait for a server acknowledgement. Publishing commands use the same scheduler; a late start notification after cancellation is taken down instead of restarting capture.

## Control commands

`apps/desktop/src/command_flow.rs` schedules application-issued TeamSpeak control commands. Voice packets and protocol keepalives bypass it.

- At most 64 queued/in-flight commands, with eight slots reserved for controls, joining and subscription. At most eight are in flight.
- Initially at least 250 ms between control commands. Interactive commands precede stream signaling, which precedes optional statistics/discovery/publisher metadata.
- Optional producers share one slot, send at most once per second, and wait for a quiet second after other commands. Existing per-client refresh intervals also apply.
- Mute/deafen changes apply to local protection immediately after delivery to the audio worker. The first change goes to the server at once, ahead of the 250 ms pace; that is allowed once a second, so pressing the button over and over can't look like flooding. A change that follows within 150 ms waits until no more do, and only the latest desired state is sent. Only one combined audio-state command is outstanding; unsent obsolete updates are cancelled. One left unanswered for ten seconds is sent again.
- The UI keeps local choices and acknowledged server state separate, showing pending/unconfirmed server updates when they differ. Unmuted microphone transmission requires acknowledgement of the current unmuted/undeafened state as well as the protocol's permission check. Muting is never delayed by the scheduler.
- Acknowledgement tracking records only the operation kind. Raw commands, channel passwords, SDP and ICE data are not logged.

## Flood response

A `ClientIsFlooding` reply identifies which scheduled operation failed. It starts a 10-second cooldown, doubling to 20/40/60 seconds if recovery attempts are also rejected. Additional rejected replies from the same burst do not repeatedly extend the cooldown. The ongoing command interval also doubles after flood feedback, up to two seconds, until reconnecting.

During cooldown, optional requests pause. Local mute/deafen choices remain effective, with only their latest unsent state retained. That state is the one thing sent before the cooldown ends, because the microphone stays closed until the server confirms an unmute: 1.5 seconds after the refusal, then after 3, 6 and at most 10 seconds each time it is refused again. Its success confirms the mute or unmute but doesn't end the cooldown for the rest. New joins and viewing requests report the cooldown instead of accumulating delayed actions. What was refused for flooding says so on its own card (a message in the chat gives its text back), with how long to wait. Rejected joins and video negotiation are not automatically replayed. A flood-rejected active video attempt stops locally; use Watch again afterward.

After cooldown, only one command is allowed through as a recovery probe. Other commands wait for its acknowledgement. Only a successful new probe clears the flood incident; old replies and elapsed time alone do not. Sent commands time out after ten seconds, releasing their tracking slot without treating a late reply as recovery. Permission failures retain their own behavior rather than being mistaken for flooding.

These are application-side controls, not a claim to know the server's command weights or configured thresholds. Server permissions and anti-flood settings are unchanged. Continued rejection still produces a dismissible, deduplicated incident.
