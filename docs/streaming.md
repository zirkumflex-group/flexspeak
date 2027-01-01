# Streaming

Watch other people's streams and share your screen, a window or a camera over the TeamSpeak 6 server you are connected to. Streaming is experimental.

- It works on **macOS and Windows**. Linux has voice and shows who streams, but can neither watch nor share.
- It needs a TeamSpeak 6 server, and only covers streams in your current channel.
- Media goes from person to person. Streams sent through the server (SFU) can't be played; their button says so. There is no TURN relay, so a strict NAT or firewall can keep a stream from connecting.
- You can watch and share at the same time.

| Limit | Value |
| --- | --- |
| Streams you watch at once | 5 |
| Your own shares at once, on each server | 3 |
| Viewers of each share | 4 |
| Volume of a watched stream | up to 300% |

## Watching several streams

Press **Watch** on a stream, or anywhere on its box. The streamer may have to let you in. **Stop watching** closes one stream, **Stop Watching All** in the stage's **⋯** menu closes all. Changing channels, switching to another server or disconnecting stops viewing too.

### Layout

- The first stream fills the stage. Further ones, and your own preview, start small below or beside it until you choose the grid.
- Three buttons in the header switch between the grid, the others below the large stream, and the others beside it.
- A click on a stream makes it the large one; the two trade places. When the large stream ends, the next one takes its place.
- Drag a stream onto another to trade their places.
- The **crossed-out eye** on a stream hides it; its sound plays on. **1 hidden** among the stage's tools brings it back; with several hidden it opens a list with **Show All**.
- The **handle** on the line between the large and the small streams folds the small ones away. Press it again, or Escape, to bring them back.
- The layout and **Stream Details** are saved between launches.

Streams you don't watch appear as boxes with **Watch**: up to four beside watched streams, the rest as **Also live** buttons. **Hide streams you don't watch** (**Settings → Streaming** and the **⋯** menus) turns all of them into buttons.

### Controls

| Input | What it does |
| --- | --- |
| Double-click, or **full screen** in the large stream's bar | That stream alone in full screen |
| F, or **full screen** in the stage's header | All streams in full screen, as laid out |
| Escape | Leaves full screen, then brings folded streams back, then returns to the grid |
| Mouse wheel over a stream | Volume, 5% a notch. A grid too full to fit scrolls instead |
| ↑ and ↓ | The same for the stream under the pointer, or the large one in full screen |
| M | Mutes that stream |
| Right-click, or **⋯** | A menu with the bar's actions and more |
| Tab | Shows a stream's bar |

A stream's name and controls show while the pointer is over it and hide after 3 seconds without movement.

### Sound

- Every stream has its own volume and mute, on top of the app volume. The slider marks 100% and returns to it on a double-click. Deafen silences streams too.
- Volume and mute are remembered for each streamer. While several of their streams with sound play, a change is remembered only once all of them have the same volume.
- **Even out streams** brings each stream to one level, 3 dB under the level **Even out voices** uses for voices. It changes a stream by at most 20 dB. **Even Out Sound** in a stream's **⋯** menu changes it for that stream until the share ends.
- **Lower streams while someone talks** turns streams down by 10 dB while you hear somebody speak, and back up half a second after the last word. Steady background noise, music bots, people you muted and servers you deafened don't count.

### Trouble and reconnecting

- A sign on the picture says where the fault is: your connection or computer, the streamer's connection, or the way between. **Streamer's frame rate is low** means the streamer's app sends fewer pictures, because of its capture, its encoder or its estimate of the connection.
- A stream that breaks off by itself says **Reconnecting** and is tried again after 3, 10 and 30 seconds. Then it closes with a notice that gives the reason. The tries start over once it has run five minutes without failing.
- A streamer who let you in by hand is asked only once more. An answer that takes 1.5 seconds or longer counts as given by hand.
- A request nobody answers fails after 45 seconds. A stream that shows no picture within 30 seconds fails too.
- **Always Watch**, in a person's right-click menu, opens every stream they start in your channel. It also retries a watch that fails before its first picture. A request that was declined or not answered is never sent again by itself.

## Several servers

- Watched streams run only on the server on screen. They stop when you switch away and come back when you return, if they are listed within ten seconds. Streams you were let into by hand don't come back by themselves.
- After a lost connection or an update of your app, watched streams have one minute to come back, in the same layout. The same goes for a streamer who left the channel, for example because their app restarts. You are told that they left only if they aren't back within five seconds.
- A stream that you or the streamer stopped stays closed.
- Your own shares keep running when you switch servers.
- Opening Statistics or the Monster page stops neither watching nor sharing.

## Start sharing

**Share** goes live at once with your main screen, and with your PC's sound if the speaker beside it is lit. For everything else:

1. Join the channel you want to share in.
2. Press the sliders beside **Share**, or **Share Options…** on the empty stage.
3. Pick a screen, a window or a camera. On a Mac, pick **Screen or window**; the system's picker opens after **Go Live**.
4. Choose who may watch, the sound and the quality.
5. Press **Go Live** and grant the system's capture permissions if it asks.

The stream is announced only once capture runs, as "Screen share" or "Camera". A window's title is never sent.

### Quality

| Preset | Resolution | Frame rate | Video bitrate | When the connection struggles |
| --- | --- | --- | --- | --- |
| **Performance** | 720p | 30 fps | 3,000 kbit/s | **Keep It Smooth** |
| **Smooth** | 1080p | 60 fps | 7,000 kbit/s | **Keep It Smooth** |
| **Quality** | up to 1440p | 30 fps | 8,000 kbit/s | **Keep It Sharp** |
| **Camera** (cameras only) | 1080p | 30 fps | 3,000 kbit/s | **Keep It Smooth** |

All presets send sound at 128 kbit/s. **Advanced** sets each value by itself; the line under the presets then says **Custom**:

| Setting | Range |
| --- | --- |
| **Resolution** | 480p, 720p, 1080p, 1440p, 2160p (4K), or Source |
| **Frame rate** | 5–60 fps |
| **Video bitrate per viewer** | 250–20,000 kbit/s |
| **Sound bitrate per viewer** | 32–320 kbit/s; mono below 48 |
| **When the connection struggles** | **Keep It Sharp** (fewer frames) or **Keep It Smooth** (a smaller picture) |

- Resolution and frame rate are ceilings. Pictures are never enlarged.
- Bitrates are per viewer, so your upload grows with every viewer.
- The choice is kept for each kind of source. Screens and windows start with **Quality**, cameras with **Camera**. A window known to be a game starts with **Smooth**, unless you chose another quality for screens and windows.

### Your PC's sound

**Include your PC's sound** sends everything your PC plays except Flexspeak, notifications and calls in other apps included. Your microphone is separate. For a camera the switch starts off.

**A single window on Windows** sends only the sound of its app, and the switch reads **Include this app's sound**. That covers every window of the app and the programs it started, on whichever output they play. It needs Windows build 20348 or later. Where the app can't be recorded by itself, as with File Explorer, the share has no sound rather than everything else's, and a notice says so. On macOS a window still sends everything.

**Take the sound from**, under **Advanced**, chooses the output to record for everything but such a window. It is remembered on this computer; at first it is the system's default output.

- **Windows:** if that output is the one Flexspeak plays to, every other app is recorded and Flexspeak is left out. This needs Windows build 20348 or later; older versions record the whole output, so viewers also hear the voices in your channel and the streams you watch. If you choose another output, only that one is recorded.
- **macOS:** that output is recorded without Flexspeak's own sound. It must not have a microphone of its own; use the built-in speakers, for example. Flexspeak refuses other outputs, so it can't record a microphone by accident. macOS may ask for the Screen Recording and System Audio Recording permissions.

If the output goes away, the share continues and records the system's current output. If none works, a **Your PC's sound isn't shared** notice says so, and Flexspeak looks again for about ten minutes.

### Who may watch

- **Private** (the dialog's default): you answer each request with **Allow** or **Deny**. After a **Deny** they can ask again in a minute; a second one holds until the share ends. A **Deny** while four people watch doesn't count.
- **Public**: anyone in the channel can watch. When four people watch, further requests wait for a free place.
- One-press shares are public until you pick **Private** in the dialog yourself, and from then on private until you pick **Public**. A share added while a private one runs is always private.
- Flexspeak itself enforces access, channel membership and the viewer limit.

Requests show under the live bar, or as a notice card with **Allow** and **Deny** while the bar isn't in view. A request plays the sound **Someone asked to watch your stream**. If Flexspeak isn't in front, it also shows a desktop notification and flashes the taskbar button.

### While you share

- A red **Live** bar replaces **Share**, with a line for each share. Its eye shows your own picture, its speaker switches the PC's sound, and **Stop** ends the share.
- Press **Live** or a share's name to see who watches and to open **Share Options…**, where sound and quality can change while the share runs.
- **+** adds another screen, the game you play or a camera at once. **A Window…** there opens the dialog (**Share Options…** on a Mac).
- In the channel list, a small eye marks everyone who watches you.

### When a share ends

- **Stop**, changing channels and disconnecting end a share.
- After a lost connection or an update, it goes live again by itself, if you are back in its channel within two minutes ([what comes back](releases.md)). Until then **Live again when connected** stands in place of **Share**; its **Stop** calls this off. If the window is minimized, it waits until you open it; closing the notice about that calls it off too. Later than two minutes, or with **Share again by itself** off, a notice says the share is over.
- If you change channels or are moved, or the server ends the share, a card offers **Share Again** in your current channel with the same settings.
- If the server never confirmed the start of a share, reconnect before you share again.

## Settings

**Settings → Streaming**:

| Setting | Default | What it does |
| --- | --- | --- |
| **Hide streams you don't watch** | off | They wait as buttons under the stage |
| **Even out streams** | off | How every stream starts; changing it applies to all watched streams |
| **Lower streams while someone talks** | off | See [Sound](#sound) |
| **Share again by itself** | on | Shares go live again after an update or a lost connection |
| **Hardware AV1 encoding** | on | Windows only. Needs an NVIDIA RTX 40 series card or newer; everything else uses VP8 |
| **Fast capture** | on | Windows only. Captures screens and windows on the graphics card |

The last two apply from the next share on. The live bar's tooltip says which codec and capture a share uses.

## How it works

The code is in `apps/desktop/src/streaming`; the first line of each file says what is in it. Media uses native `libwebrtc`, pinned in `apps/desktop/Cargo.toml`. WebRTC never opens a microphone or a playback device: voice and sound output stay with CPAL.

### Codecs

- With **Hardware AV1 encoding** and a card that has it, a share offers AV1 first, then VP8. Otherwise it offers VP8 only, as on every Mac. The build has no software AV1 encoder, because it is slower than VP8.
- Every viewer has their own connection and encoder. A graphics card runs a limited number of encoders, other apps' included; a viewer beyond that gets VP8.
- The NVENC encoders come from a `webrtc-sys` fork, [zirkumflex-group/rust-sdks](https://github.com/zirkumflex-group/rust-sdks). The revision is in `[patch.crates-io]` in the root `Cargo.toml`. The NVIDIA driver is loaded at run time, so computers without one still start.
- Always offer **RTX** (`video_codecs` in `publish_media/native/viewers.rs`). Without it libwebrtc puts padding into the video stream, and a lost padding packet freezes an AV1 viewer for 3 seconds (`No decodable frame in 3000 ms` in the log). `rtx: false` in a viewer's `watch offer` log line means the publisher doesn't offer it.

### Session descriptions

`sdp.rs` changes what libwebrtc writes:

- `stereo=1` and `nack` for Opus. libwebrtc supports both but doesn't ask for them.
- Up to eight connection candidates travel inside the description, public addresses first, gathered for at most 150 ms. The rest follow one by one, because each is a server command that waits its turn.

On Windows, candidates of virtual machine adapters without a gateway are not sent (`adapters.rs`).

### Weak connections

`pace.rs` decides for each viewer alone:

- libwebrtc's estimate of the bandwidth can drop to almost nothing after a few late packets. It therefore has a floor of 600 kbit/s, or three quarters of a lower cap. A line that has carried twice what the picture needs gets that need plus 10% as its floor.
- For a viewer who loses packets or whose round trip keeps growing, the floor falls to the sound plus 200 kbit/s. It returns after half a minute without trouble, if the connection carries that much.
- After about six seconds of a weak connection the picture gives way: down to 5 fps with **Keep It Sharp**, or to a third of each side with **Keep It Smooth**. It returns after ten seconds with room to spare; a lowered frame rate returns after four on a line with plenty.
- A screen that doesn't change is sent at the full rate for 1.5 seconds, then about seven times a second (fast capture only).

### Capture

- **Fast capture** (`wgc.rs`) takes the newest Windows Graphics Capture frame, converts it to NV12 on the GPU and never waits for the GPU. WebRTC's own capture blocks while a game keeps the GPU busy.
- If it can't start, fails, or a readback takes longer than 2 seconds, the share continues with the standard capture. Only the live bar's tooltip and the log say so. Only the captured screen or window going away ends the share.
- Cameras use AVFoundation on a Mac and WebRTC's camera module on Windows.
- Surround sound is mixed to stereo: the front pair as it is, center and back at −3 dB, the subwoofer left out.

### Pictures

- Only the newest picture of a stream is kept and drawn; older ones are dropped. AV1 is decoded on at most four threads.
- A new picture only wakes the window, and `poll` has to ask for the next frame, or a watched stream stutters. The test `a_new_picture_on_screen_asks_for_the_next_frame` guards this; check it after a Rune update.
- A stream nobody has seen for 10 seconds (minimized window, another page, hidden) stops being decoded (`set_video_decoding` in the fork); its sound continues. When it is seen again, the receiver asks for a keyframe. The log says `nobody sees it, decoding rests` and `seen again, decoding goes on`.
- Enlarged pictures are drawn with a Catmull-Rom filter (`ui/video.wgsl`).

### Sound and sync

- `playout.rs` keeps about 25 ms of sound queued for each stream and plays it up to 0.3% faster or slower, because libwebrtc's clock and the sound card's never run at the same speed.
- `apps/desktop/leveler` evens out streams (its `STREAMS` tuning), and `duck.rs` lowers them while someone talks.
- `sync.rs` holds the picture back until its sound reaches the ear. A stream that is silent or muted for 30 seconds holds nothing back.
- Never steer the sync by how far picture and sound are apart: libwebrtc delays the sound for a late picture, so each would wait for the other.

### Log

Each watch writes a `stats` line (`flexspeak::stream`):

| Field | Meaning |
| --- | --- |
| `decoded_frames`, `shown_frames` | Pictures decoded and drawn. Far fewer shown than decoded, on a stream in view, means they never reach the screen |
| `frames_dropped`, `resting` | Frames thrown away, also while decoding rests, and whether it rests |
| `freeze_seconds` | Gaps of three times the usual one and at least 150 ms over it |
| `lost`, `retransmitted`, `packets` | With RTX, `lost` also counts packets a resend replaced. The other two include padding |
| `audio_holes`, `audio_skips`, `audio_queue_ms` | The playout queue: how often it ran empty or was cut short, and what waits in it |
| `audio_lost`, `audio_concealed_ms`, `audio_buffer_ms` | libwebrtc's lost packets, the sound it made up, and the wait in its own buffer |
| `audio_behind_ms`, `picture_hold_ms` | How much later than the picture the sound is heard (negative is earlier), and how long the picture waits |

Other lines: `offer ready` (candidates and sizes), `viewer's limits changed` (a viewer's picture gave way or returned), and `levels` once a second with debug logging on (`flexspeak::voice`; its `streams` list each stream's level, peak, volume and gain).

Session descriptions, ICE credentials, client addresses and pictures are never saved by the receiver.

### Measuring

- Drawing a stream without a server: `cargo run --release --locked --features tooling -- --scene stream-playing`
- Picture and sound sync over simulated lines: `cargo test --locked -p flexspeak -- --ignored --nocapture a_flash_and_its_beep`
- Cost of enlarging a picture: `cargo test --locked -p flexspeak -- --ignored --nocapture an_enlarged_picture`; `WGPU_ADAPTER_NAME` picks the GPU.

## Protocol patch and builds

- `vendor/tsclientlib` is based on ReSpeak revision `ee3bc6f45a7137db7793ba5593a321df400d53e5`. It adds TS6 stream notifications and streaming-flag updates; protocol dependencies, handshake and crypto keep the original pin. See the [patch notes](../vendor/tsclientlib/FLEXSPEAK-PATCH.md).
- The commands follow the MIT-licensed [WebSpeak3 implementation](https://github.com/WebSpeak3/webspeak3/tree/10ae24a99f4b397460f078798480a5527ea0f706).
- The stream protocol comes from inspected third-party code, not from TeamSpeak's documentation, so a server or client update can break it; servers were also reported to forward watch requests despite a stream's private and limit settings, so a client must enforce both itself.
- Builds for Mac and Windows download the pinned WebRTC SDK. `build.rs` adds `-ObjC` on a Mac, which WebRTC's Objective-C categories need. Releases carry the licenses of WebRTC and the protocol libraries in `THIRD-PARTY-LICENSES.txt`.
- The release profile leaves build dependencies unstripped (`[profile.release.build-override]` in the root `Cargo.toml`): macOS 27 refuses stripped procedural-macro libraries with `mis-aligned LINKEDIT string pool`.
