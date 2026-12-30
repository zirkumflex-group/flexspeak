# What Flexspeak does

Flexspeak is a native Rust desktop client for TeamSpeak voice servers. The UI uses [Rune](https://github.com/anomalyco/rune) and rune-kit, pinned in `apps/desktop/Cargo.toml`; audio uses CPAL and native libopus; connectivity and incoming jitter buffering use a vendored [ReSpeak/tsclientlib](https://github.com/ReSpeak/tsclientlib) based on `ee3bc6f45a7137db7793ba5593a321df400d53e5`, with a narrow TS6 streaming-notification hook (see [streaming](streaming.md#protocol-patch-and-builds)).

## Features

- Saved servers with address, name, icon, a nickname of their own and optional server password. The server's name in the title bar lists them, each one click from connected. Connect to several at once; a rail down the left then shows them all. You hear every server you haven't deafened, and every server you are unmuted on hears you; the rail shows which those are, and one press there changes one.
- Native microphone and playback device selection that follows the system's default until you choose, and a local microphone-to-speaker test that makes no server connection. Without a microphone you listen, and with nothing to play through you read and watch.
- Opus microphone transmission and incoming voice playback, by voice activation, push to talk or always on, with a release delay and a sensitivity to set. Speech detection needs Mac or Windows; global push-to-talk also works on Linux X11.
- Noise suppression, Standard (WebRTC, Mac and Windows) or Strong (RNNoise, everywhere, keyboard clicks too), and automatic gain and experimental echo cancellation on Mac and Windows.
- A channel and client tree with health dots, mute, deafen and away marks, clickable channel headings, password prompts, and each channel's topic and description.
- Mute, deafen, a microphone level meter and an app-only playback volume, with editable global mute, deafen and push-to-talk shortcuts. On Windows each can be a mouse button, and push-to-talk leaves its key to the game and can be Shift, Ctrl or Alt alone. A notice says so when you talk while muted, or, once you switch it on, a sound while the window is out of sight.
- **Whisper lists**: talk to chosen people, channels or a group while nobody else hears you, with a held or toggled key, or from the menu on a person or channel, which also makes a list of them in two key presses, and whisper back to whoever whispered last. Lists come over from TeamSpeak. See [whispering](controls-and-settings.md#whispering).
- A notification-area icon (menu bar on macOS) like TeamSpeak's: a ring while your microphone is on that lights up while you talk, and a struck microphone or headphones while muted or deafened, with a dot while a message for you is unread. While a connection is coming back it says so. Click it to bring the window forward; its menu mutes, deafens or disconnects you on the server on screen, or quits. The icon itself stands for every server you are on. Switch it off in **Settings → General**. Not on Linux yet.
- **Text chat** over the stage's bottom right corner, in the window and in full screen, for your channel, the whole server and single people, as tabs or as one feed. It lies over a stream rather than beside it, so opening it never resizes the picture. Fold it with ⇧⌘C (Ctrl+Shift+C) and a new message still shows there for a moment. Pokes are kept in the conversation, and conversations are saved on this computer; ⌘F (Ctrl+F) searches all of them at once. On your account's own server, a channel also shows what was said there before you joined, and files and folders dropped, pasted or picked wait in the message box until you send it, then are shared as links to Zirkumflex Files, kept 7 days (a folder as a zip). See [text chat](controls-and-settings.md#text-chat).
- Right-click anyone in the channel tree to **poke** them or **move** them to another channel or straight into yours (with the server's move permission). Shift-click selects everyone up to somebody and ⌘/Ctrl-click adds one more, to poke, mute or move them together, and **Move Everyone Here** on a channel takes your whole channel there; drag a person or the selection onto a channel to move them, or yourself to join it. A selection moves all at once. A poke you receive plays a short chime, shows a system notification and a card with its message in the window's top corner, where you can answer without opening the chat. Private messages and mentions show one too while the window is out of sight, and on Windows a click on it opens the conversation.
- Screen, window and camera sharing and watching up to five streams at once, on Mac and Windows, each one hidden and brought back with a press. See [streaming](streaming.md).
- **Drawing on streams**, an extra: point something out, draw, erase and write on what somebody shares, and it stands on their real screen, over the game. Whoever shares lets viewers draw or not with one press. See [drawing on streams](controls-and-settings.md#drawing-on-streams).
- A searchable Settings window (⌘,) backed by a portable JSON file, with what few people change folded under **Advanced** on each page. **Settings → General → Run setup again** goes through setup over what is saved; Cancel keeps everything as it was.
- A Statistics page with CPU and memory history, connection metrics, on-demand traces and a memory breakdown, and your connection's health in the title bar, with the readings a hover away. See [statistics](statistics.md).
- Notices for connection, audio, command and streaming problems, with duplicate suppression and adaptive server-command pacing. See [error handling](error-handling.md).
- A release opened from Downloads, a disk image or an unpacked ZIP offers to **install itself**, so updates replace the installed copy, and in-app updates from GitHub Releases. After one you are back in your channels, and what you were sharing is live again. See [releases](releases.md#installing-from-a-download).
- Coming from **TeamSpeak 3 or 6**, setup brings over your name, server bookmarks, identities, audio devices and how you talk with one button, and Settings the bookmarks later on. See [first launch](controls-and-settings.md#first-launch).
- A persistent local TeamSpeak identity, and your own from TeamSpeak 3 or 6. A server that has you as a guest asks whether you used TeamSpeak there, and one press brings your identity over and your groups back; each server can have a different one. See [identities](controls-and-settings.md#teamspeak-identities).
- **Extras**: whispering, friends and blocked people, drawing on streams, the Monster page, a large chat for servers without streams and what Flexspeak knows about LiveYourLife each have a switch, and one that is off shows nowhere. See [extras](controls-and-settings.md#extras).
- **Friends and blocked people**, off until you turn it on: their names are green and red, they come and go with sounds of their own, and blocking someone mutes them. They come over from TeamSpeak 3. See [friends and blocked people](controls-and-settings.md#friends-and-blocked-people).
- A dropped connection comes back by itself, after a server restart too, asking less often while the server stays away. See [lost connections](error-handling.md#lost-connections).

The microphone starts muted on every connection, unless you have it start as you left it (**Settings → Audio → When you connect**). A new install starts with Strong noise suppression, automatic gain, voice activation and evened-out voices; echo cancellation starts off. See [audio controls and platform limits](controls-and-settings.md#audio-processing-options).

## First voice session

A missing settings file opens setup: your nickname and a server, your microphone and headphones, and an account if you want one. Everything else has a default. Existing valid settings go straight to your servers.

1. Flexspeak uses the microphone and the output your system does. Choose others in **Settings → Audio**.
2. Press **Test** beside **Input level** there, approve microphone permission, speak, and watch the bar. Stop the test.
3. On the home screen, use the saved server's **Connect** button. Click a channel heading in the sidebar to join; protected channels prompt for a password.
4. Click **Unmute microphone** to speak.
5. **Deafen** stops playback and transmission. **Disconnect** releases the audio devices.

Microphone input is downmixed to mono; incoming Opus Music can play in stereo. Only Opus Voice and Music channels are supported.

If AirPods or other Bluetooth headphones are missing, connect them to the computer first and check that they appear in the operating system's sound output list. They then show up in **Settings → Audio** by themselves. With **System default** chosen there Flexspeak moves along when the system's output changes; one you choose from the list stays until you change it. If other people's voices arrive but playback is silent, check the selected device's system volume and mute setting, then use the microphone test to check the output path.

On macOS, click **Allow** when asked for microphone access. If it was denied, enable Flexspeak in System Settings → Privacy & Security → Microphone and restart the app. When running from a terminal, the permission may belong to that terminal instead; the app bundle from `scripts/macos-app.sh` avoids that.

## Data and scope

The app stores a TeamSpeak identity under the operating system's per-user application-data directory (`--identity-path` shows the location). It is a private key, saved with owner-only file permissions on Unix. Back it up to keep the same server identity. Identities you import from TeamSpeak are kept the same way in the `identities` folder beside it. Windows uses the account's inherited application-data permissions. Audio is neither recorded nor stored on disk.

Usage statistics for a recap, and crash and problem reports, go to the Flexspeak server once you press OK on the card about them. The [README](../README.md#usage-data-and-problem-reports) lists what they hold.

Flexspeak covers voice, screen sharing and text chat. It does not implement myTeamSpeak, TeamSpeak's own file transfers (files sent in chat go to Zirkumflex Files instead), or full TS6 audio-processing parity. Server acceptance also depends on minimum client-version rules and permissions, so the protocol library's compatibility must be tested against each target server.
