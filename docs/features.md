# Features

Flexspeak is a native desktop client for TeamSpeak voice servers, written in Rust. The interface uses [Rune](https://github.com/anomalyco/rune), audio uses CPAL and libopus, and the connection a [patched tsclientlib](../vendor/README.md).

## Servers

- Saved servers with a name, icon, password and nickname of their own.
- Several connections at once. You hear every server you haven't deafened, and every server you are unmuted on hears you; a rail on the left shows which.
- A dropped connection [comes back by itself](error-handling.md#lost-connections), after a server restart too.
- Setup and Settings bring over names, bookmarks, identities and audio devices from TeamSpeak 3 and 6. See [first launch](controls-and-settings.md#first-launch).
- Your own [TeamSpeak identity](controls-and-settings.md#teamspeak-identities) on each server, so you keep your groups.

## Voice

- Voice activation, push to talk or always on, with adjustable sensitivity and release delay. Speech detection needs Windows or macOS.
- Noise suppression: Standard (WebRTC, Windows and macOS) or Strong (RNNoise, everywhere, removes keyboard clicks too). Automatic gain and experimental echo cancellation on Windows and macOS. See [audio processing](controls-and-settings.md#audio-processing-options).
- Devices follow the system's default until you choose one. A local microphone test needs no server.
- Global shortcuts for mute, deafen and push to talk. On Windows they can be mouse buttons, push to talk can be Shift, Ctrl or Alt alone, and the game still gets its key. On Linux, global shortcuts need X11.
- A notice when you talk while muted.
- [Whisper lists](controls-and-settings.md#whispering) for people, channels or groups, with a held or toggled key, and a key to whisper back. TeamSpeak's lists can be imported.

## People and channels

- A channel tree with connection health, mute, deafen and away marks, topics and descriptions.
- Right-click to poke, move, mute, kick or ban people, or change their groups, as your permissions allow. Shift-click and Ctrl/⌘-click select several, dragging moves them, and **Move Everyone Here** brings your whole channel.
- [Friends and blocked people](controls-and-settings.md#friends-and-blocked-people), off until you turn it on.

## Chat

- Channel, server and private messages as tabs or one feed, searchable and saved on your computer. The chat lies over a stream and never resizes it. See [text chat](controls-and-settings.md#text-chat).
- Notifications for pokes, private messages and mentions.
- On a server connected to a Flexspeak backend: what was said in a channel before you joined, and files and folders sent as links that last 7 days.

## Streams

Windows and macOS, on TeamSpeak 6 servers. See [streaming](streaming.md).

- Share screens, windows and cameras, with or without your PC's sound.
- Watch up to five streams at once, in a grid or around one large stream.

## The app

- Searchable settings in a portable JSON file, which can sync through your account.
- An icon in the notification area (menu bar on macOS) for mute, deafen and disconnect. Not on Linux yet.
- [Statistics](statistics.md) for CPU, memory and connection, with traces.
- Installs itself from a download and [updates in the app](releases.md#in-app-updates).
- [Extras](controls-and-settings.md#extras) you can switch on or off: whispering, friends, a large chat for servers without streams, the [Monster collection](monster.md) and more.

## First voice session

Setup asks for a nickname and a server; everything else has a default.

1. Check your devices in **Settings → Audio**. Press **Test** beside **Input level**, allow the microphone, speak and watch the bar.
2. Press **Connect** on the home screen, then click a channel to join it.
3. Press **Unmute microphone**. It starts muted on every connection unless you change **Settings → Audio → When you connect**.

If something is missing:

- **Bluetooth headphones** must be connected to the computer and appear in its own sound settings first.
- **Voices arrive but you hear nothing:** check the output device's volume and mute in the system.
- **macOS denied the microphone:** allow Flexspeak in System Settings → Privacy & Security → Microphone and restart it. Started from a terminal, the permission belongs to the terminal.

## Data

- Your TeamSpeak identity is a private key in the app's data folder (`--identity-path` shows where). Back it up to stay the same person on your servers. On Unix only you can read the file; on Windows it has your account's permissions.
- Audio is never recorded.
- Usage data and problem reports are sent only after you agree. See [what they hold](usage-data.md).

## Not supported

myTeamSpeak, TeamSpeak's own file transfers, codecs other than Opus, and all of TeamSpeak 6's audio processing. A server can also refuse Flexspeak through its minimum client version or permissions.
