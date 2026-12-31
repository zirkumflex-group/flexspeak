# Errors and server command pacing

## Notice cards

Problems show as cards under the title bar, or in the bottom corner while Settings is open. They never cover the window or take the keyboard. A card has at most one action. The code is in `apps/desktop/src/alerts.rs` and `ui/notices.rs`.

- There is one card per source, such as the microphone, joining a channel or saving the settings. Repeated reports update it.
- Three cards show at once; the rest wait behind a count. Details are cut at 200 characters.
- A lasting problem, such as a missing device or a shortcut another app holds, stays until it is over and then clears by itself.
- A one-off failure, such as a refused poke, fades after 8 seconds.
- A closed card stays quiet until the problem is over or you try again.
- Only its own source clears a card, never another command that worked.

What the cards say:

- Refusals and failures are told in plain words. The server's or system's own code goes only to the log, where [problem reports](usage-data.md#problem-reports) take it from (`request refused`, `sharing trouble`). `client::refusal`, `client::connection_error` and `file_words.rs` hold the wording.
- An action on several people (`batches.rs`) gets one card, which names those it didn't work for, by reason.
- A kick or ban says by whom, why and for how long, as far as the server says.
- What people typed, such as a kick reason or a refused nickname, is on the card and in the Error Log, but never in the log file.

Some problems show in their own place and have no card:

- a wrong channel password, in the password prompt
- a group change refused while its dialog is open, in the dialog
- an unreadable settings file, while **Settings → General** is open
- an ended account session, on **Settings → Profile** and in the collection's place
- missing or old connection figures of other people, as a status or tooltip

## Lost connections

A dropped connection keeps its window. The last known channels stay, dimmed, under a strip that says **Connection lost**, why, and when the next attempt starts, with **Try Now** and **Disconnect**. Your microphone and sound buttons keep working.

- The drop plays its sound once and adds one line to the server log. Further attempts add nothing until one succeeds.
- Mute, deafen, nickname and away changes made meanwhile apply once you are back.
- A message, poke, move, kick or group change the server hadn't confirmed gets a notice. A message written just before the window noticed the drop goes back into its box.

### Attempts

Attempts go on for as long as it takes (`RECONNECT_DELAYS` in `vendor/tsclientlib`):

| Situation | Wait before an attempt |
| --- | --- |
| In general | 1, 2, 5, 10, 10, 10 and 15 s, then every 15 s |
| The server said it shuts down | 10 s before the first one |
| Dropped again within a minute of coming back | Carries on where the waits had got to |
| **Try Now** | None. It also restarts an attempt that has run for a second |

- Each wait is up to a quarter longer at random, so not everyone comes back at once after a restart.
- A server that is starting, stopping or full is asked again. A ban or a changed server identity ends the attempts with a card. A wrong password asks for the right one.
- **Reconnect Now**, in the **Connection unstable** strip, replaces a connection that has gone quiet.
- The last known address is tried at once while the name is looked up, and the server's identity is checked. Each step of the lookup gets 5 s.

### What comes back

- The channel you were in, also one with a password. The password stays in memory only while you are in the channel, and is never logged.
- Your nickname, once the server has let go of the old connection. Until then it has a number behind it.
- Your away status and message.
- Your shares, once you are back in their channel within two minutes ([details](streaming.md#when-a-share-ends)).
- Streams you watched, if they are live again within a minute ([details](streaming.md#several-servers)).

### Changed networks

`apps/desktop/src/network.rs` checks twice a second which address packets to the server leave from. Flexspeak reconnects without waiting for the 30 s timeout:

- when a new address has held for half a second and the server has answered nothing for two seconds
- when the server has answered nothing for two seconds after the computer woke up

A network that comes back during a wait starts the next attempt at once. Only answers to what the client sent count, not voice that still arrives.

### First connection

- Connecting by hand gives up after 40 seconds with a card.
- A server that connects by itself, at sign-in or after an update, keeps trying like a dropped one, with **Try Now** and **Cancel**. A wrong password, a ban or a refused identity still ends it.
- If a connection ends while the window is in the background, a system notification says so. There is one for each server, and it goes once you are back on the server or have looked at the window. Ending it yourself shows none.

## Missing devices

A missing device never refuses or ends a connection. Without a microphone you still hear everyone; without an output you can still read and watch. The server is told what is missing, so others see it beside your name. Only the microphone test needs both.

- A microphone that won't open counts as missing, for example when Windows' privacy settings block it.
- One card for all servers says what is missing, or which device stands in for the chosen one.
- `hub.rs` looks for a missing device every 1.5 s, and for the chosen device or a new system default every 2 s. After a change the card waits up to 2 s for the devices to settle.

## Audio buffer glitches

- A buffer underrun or overrun ([`ErrorKind::Xrun`](https://docs.rs/cpal/0.18.2/cpal/enum.ErrorKind.html#variant.Xrun) in CPAL) is not an error: the stream goes on, and so do voices and the microphone test. Any other stream error counts as a device that is gone.
- A panic on the audio thread is handled like a lost device. Connections stay up and the devices open again: at once after a minute of running well, otherwise after 1.5 s and then up to 15 s apart. The log has the panic (`flexspeak::crash`) and `Audio panicked; starting it over`.

## Sharing

| Card | Meaning |
| --- | --- |
| **Couldn't start sharing** | The share never went live |
| **Your share stopped** | It was live and broke off. Offers **Share Again** if the source is still there |
| **Your PC's sound isn't shared** | The share goes on without sound |
| **A viewer couldn't connect** | One viewer couldn't be let in; the share goes on for the others |

Going live clears the first two. A share that ended because you changed channels, were moved or the server ended it is no error; a card offers to share it again.

## Control commands

`apps/desktop/src/command_flow.rs` schedules every TeamSpeak command the app sends. Voice packets and keepalives bypass it.

| Limit | Value |
| --- | --- |
| Commands queued or unanswered | 56, plus 8 reserved for mute and deafen, device status, joining, subscribing and stopping a share |
| Connection candidates of streams | only while fewer than 40 commands are queued or unanswered |
| Unanswered at once | 8 |
| Pace | at least 250 ms between commands |
| Optional requests (statistics, stream discovery, publisher details, icons) | one a second, after a quiet second |
| Answer timeout | 10 s |

Order: the reserved kinds first, then everything else, then optional requests.

Mute and deafen:

- They take effect on this computer at once, whatever the scheduler does.
- The first change goes to the server ahead of the pace, at most once a second. Changes within 150 ms of each other are gathered, and only the last state is sent.
- One update is outstanding at a time. An unanswered one is sent again after ten seconds.
- The microphone sends only once the server has confirmed that you are neither muted nor deafened. Until then the buttons show the change as unconfirmed.

The log records only the kind of a command. Raw commands, channel passwords and streams' connection details (SDP and ICE) are never logged.

## Flood response

When the server answers `ClientIsFlooding`:

1. A cooldown of 10 seconds starts. It doubles to 20, 40 and at most 60 seconds if recovery fails. More refusals from the same burst don't extend it.
2. The pace doubles, up to 2 seconds between commands. It halves again for each minute the server stays content.
3. After the cooldown one command goes out as a probe. Only its success ends the incident; the others wait for its answer.

During the cooldown:

- Optional requests pause. Joining and watching report the cooldown instead of queueing.
- The latest mute or deafen state is still sent: after 1.5 seconds, then after 3, 6 and at most 10 seconds each time it is refused.
- What was refused says so on its card, with how long to wait. A refused chat message gives its text back.
- Refused joins and watch requests are not repeated by themselves. Press **Watch** again afterwards.

A permission error is never treated as flooding.
