# iOS app: handoff notes

Status as of 2026-12-08: **it builds again**, for the simulator and for a phone, from `main`'s
sources. Started on `feature/ios-app` (commit `77fa4e1`, 2026-11-10) and copied here when the
repository moved to `apps/` and `packages/`; the desktop changes that commit carried were ported
onto the current sources in issue #113. Paths below are relative to `apps/ios/` unless they say
otherwise.

Checked on 2026-12-08 in the simulator (iPhone 18 Pro, iOS 27) against `ts.zirkumflex.io`:
launch, connect, channel tree, Statistics, disconnect. A Release build for `generic/platform=iOS`
links. Later the same day it was installed on an iPhone 17 Pro Max, and its owner went through
voice with the microphone on, watching a stream, Monster sign-in, sharing the screen, and the
Live Activity and notifications on the Lock Screen, and reported all of it working. The
sections below say what was checked in the simulator; "Tested vs not tested" is the state
before that run and is kept for the cases nobody has tried (several viewers of a phone's
share, official TeamSpeak clients watching one, AirPods and route changes).

## What this is

A native iPhone app built on the Flexspeak Rust core, with a SwiftUI front end.

- `apps/ios/rust` (crate `flexspeak-ios`): a static library that pulls desktop modules in with `#[path]`
  (audio, chat, client, hub, streaming and so on) and exposes a small C ABI in `src/bridge.rs`.
  Commands and events cross it as JSON (`flexspeak_connect`, `flexspeak_command`,
  `flexspeak_disconnect`, `flexspeak_frame`, `flexspeak_push_screen`).
  This is the "prove it works" stage; the plan is to split a proper `flexspeak-core` crate later.
  It is a member of the root Cargo workspace: it shares the desktop app's lock file and patches,
  and builds into the root `target/`.
- `apps/ios/`: the XcodeGen project (`project.yml`; the generated `.xcodeproj` and `build/` are gitignored).
  - `Flexspeak/`: the app (connect, channel tree, streams, statistics, settings, share sheet).
    `Palette.swift` holds the desktop's five themes, light and dark; `Controls.swift` the shared
    pieces and the Liquid Glass helpers; `Scenes.swift` the preview scenes; `ChatView.swift` text
    chat; `Notifier.swift` system notifications; `LiveActivity.swift` the app's half of the Live
    Activity; `Places.swift` saved channels and the Shortcuts action; `Network.swift` which
    network the phone is on. The app's icon is the desktop's (`apps/desktop/assets/icon`).
  - `FlexspeakActivity/`: the widget extension that draws the Live Activity, and `Activity/`
    what it shares with the app (the activity's contents and its two buttons).
  - `FlexspeakBroadcast/`: the ReplayKit Broadcast Upload Extension for screen sharing.
  - `Shared/ScreenLink.swift`: the link between the extension and the app.
  - `build-rust.sh`: Xcode pre-build step that builds the Rust library.

## Building

```sh
cd apps/ios
xcodegen generate
# Simulator
xcodebuild -project Flexspeak.xcodeproj -scheme Flexspeak -destination 'platform=iOS Simulator,name=<sim>' -derivedDataPath build build
# Phone (free Personal Team)
xcodebuild -project Flexspeak.xcodeproj -scheme Flexspeak -configuration Release \
  -destination 'generic/platform=iOS' -derivedDataPath build \
  DEVELOPMENT_TEAM=<team id> CODE_SIGN_STYLE=Automatic -allowProvisioningUpdates build
xcrun devicectl device install app --device <udid> build/Build/Products/Release-iphoneos/Flexspeak.app
xcrun devicectl device process launch --terminate-existing --device <udid> io.zirkumflex.flexspeak
```

## TestFlight

Nothing builds this by itself; a merge to `main` reaches no phone. On a Mac signed in to the RIDR
GmbH team, `apps/ios/scripts/archive.sh --upload` archives and uploads (without `--upload` it only
exports). The build number is the UTC date and time. The version is `MARKETING_VERSION` in
`project.yml`, once per target. Then, with `asc`:

1. Wait until the build is VALID, and see that it says IN_BETA_TESTING.
2. Only then expire the build before it (`asc builds expire --build-id … --confirm`, which can't
   be undone), so testers have one build.

The privacy manifest is `Flexspeak/PrivacyInfo.xcprivacy`: keep it true when the app starts to
collect something or uses another of Apple's listed APIs. The app brings its own encryption
(the TeamSpeak protocol, TLS and WebRTC), so it can't claim to use only what iOS has.
Each new build stays at Missing Compliance until that is answered on App Store Connect's website
(TestFlight, Manage next to the build): standard algorithms in addition to Apple's, not available
in France. The API can't: it refuses a declaration for that combination. Apple then records
`usesNonExemptEncryption = false`, meaning no documents are needed. An App Store release would
have to leave France out.

The first build in testing is 0.1.0 (20261222.1435), app id 6850714723. An upload is also refused
without a text for the camera, which WebRTC refers to though the app doesn't use it.

## Design

The app follows [`docs/design-system.md`](../../docs/design-system.md), made for a phone: the same
tokens, themes and meanings of colour, with larger rows and controls. Views take colours from
`Palette` and never name one themselves; a new or changed desktop palette goes into
`ThemeName.tones` by hand. The connected screen is the desktop's sidebar: the current channel on
`raised` with its name in the accent, a voice column before every name (a quiet dot, a green one
while heard, or a two-tone struck glyph), and the one red for what is live.

Liquid Glass (iOS 26 and later; a material before that) is for what floats over the content and
for a screen's one default action: the voice bar, a notice above it, a watched stream's bar,
toolbar buttons, Connect and Start Broadcast. Lists, rows and cards stay flat surfaces, and
nothing glass sits on glass.

**Preview scenes.** A debug build opens on made-up people with no connection behind it, as the
desktop's `--scene` does, so a state can be looked at in the simulator without joining a real
server:

```sh
xcrun simctl launch <sim> io.zirkumflex.flexspeak --scene sharing --appearance light --theme ember
```

Scenes: `server`, `talking`, `sharing`, `watch`, `chat`, `statistics`, `settings`, `share`, `lost`, `unstable`,
`monster` (which shows what the collection server holds, not made-up cans); without
`--scene` the app starts on Connect. A new state gets a new scene in `Scenes.swift`.

## Chat, notifications, Live Activity

- **Chat** (`ChatView.swift`): your channel, the server and private conversations as tabs, pokes
  kept as history lines, unread counts on the toolbar's bubble. Nothing is kept past the
  connection. A private conversation is filed under the person's identity, as the session files
  it (`chat_key`), and can only be written to while they are on the server.
- **Reconnecting** (`Voice.swift`): see "Poor connections" below.
- **Notifications** (`Notifier.swift`): local ones, made by the app while it stays connected in
  the background; there is no push server, so nothing arrives once iOS has suspended the app.
  One switch per kind in Settings; permission is asked from an offer above the voice bar or from
  Settings, never at launch. Nothing is posted while the app is in front. A tap opens the
  conversation or the stream; a private message can be answered from the notification, and a
  watch request allowed or denied. The delegate has to be installed in `FlexspeakApp.init`, and
  its callbacks use completion handlers: the `async` forms crash when iOS calls them off the
  main thread.
- **Live Activity** (`LiveActivity.swift`, `FlexspeakActivity/`): the connected channel, who is
  heard, and mute and deafen as buttons that work without opening the app (`LiveActivityIntent`
  runs in the app's process and posts to it). Needs no App Group and no paid team. Updates are
  gathered to one a second. The other choice is the caffeine estimate (below): the level, cans
  today, and a countdown to sleep-ready that the system runs by itself. Its figure is only as
  fresh as the app's last run and is marked "≈" after a quarter of an hour.

## Saved channels and Shortcuts

`Places.swift`. Hold a channel in the tree (or use the ⋯ menu for the one you are in) and choose
Add to Shortcuts: the server, nickname and channel are saved, their passwords in the Keychain.
A saved channel is listed on the Connect screen, and in the Shortcuts app by itself, one entry
each under Flexspeak (`FlexspeakShortcuts`, an `AppShortcutsProvider`; `updateAppShortcutParameters`
tells Shortcuts of a change). Holding the entry there offers Add to Home Screen, which is the only
way to such an icon: iOS lets no app put one there itself. The action, Connect to Channel
(`ConnectIntent`), also works in automations and with Siri. It opens the app and calls
`Voice.go(to:)`, which joins the channel on the server you are on, or leaves that server for the
other one. The channel goes to the server with the connection, so you arrive in it; when the
server can't put you there, the app joins it, asks for its password, or says it is gone.

Saving a channel again updates it and keeps its identity, so an icon made for it still works.
Two addresses for one server count as two servers.

## Poor connections

- **A dropped connection** is brought back by the session itself, as on desktop
  (`docs/error-handling.md`); its `reconnecting` event says why and when. The tree stays, dimmed,
  under a strip with Try Now. Only a session that ended with an error is made afresh by Swift
  (after 2, 4, 8, 15, then 30 s). Either way you go back to your channel, with its password, and
  to the stream you were watching. One the server turned away is not retried.
- **Another network** (`Network.swift`): when the path changes, or the app comes to the front, a
  waiting reconnect is tried at once, and a connection the server has said nothing on for 3 s
  within the next 6 is replaced, instead of after the 30 s it takes to time out.
- **A connection the server still holds**: after the app was killed or lost its network, a server
  may refuse the next one as a clone until the old one times out. The app says so and retries for
  a minute. Swiped away, it says goodbye first (`flexspeak_leave_all`).
- **AirPods and calls** (`AudioRoutes.swift`): the session opens its audio again once a route
  change has settled for 0.7 s on other devices or another sample rate, after a call whether or
  not iOS suggests resuming, and after the phone's audio services were reset. The microphone
  chosen in Settings is taken again when it comes back. Under it all, `Watchdog` in the desktop's
  `audio.rs` reopens streams that ran no callback for 2 s, which iOS doesn't report as an error.

Checked in the simulator on 2026-12-22 against the throwaway server: a server restart, silence of
9 and 33 s, coming to the front during silence, a killed app, and the notifications of a call and
of an audio reset posted with the debugger while counting audio callbacks. Not checked, for want
of a phone: real AirPods, a real call, and Wi-Fi handing over to cellular.

## Watching a stream

`StreamPlayer.swift` asks the library for the newest picture on its own queue
(`flexspeak_frame_peek`, `flexspeak_frame_nv12`), has it copied straight into an NV12 pixel
buffer, and hands that to an `AVSampleBufferDisplayLayer`: no conversion to RGB, nothing on the
main thread, and the layer is what Picture in Picture needs. `WatchView.swift` puts it in a
scroll view for two-finger zoom (a double tap zooms on a spot), turns with the phone, and floats
the stream's name, figures (codec, size, frame rate, bitrate), its own volume, Picture in
Picture, and a menu of the channel's other streams over it. The player must be stopped before
the session is freed: it reads from it on another thread.

Checked in the simulator on a real 2560×1440 AV1 stream at 30 fps: the picture, its figures,
landscape and zoom. Not checked: Picture in Picture (the simulator never offered it), the
stream's sound and its volume, heat and battery on a phone, and a stream turned sideways.
AV1, VP8 and VP9 are decoded in software; one stream is watched at a time. AirPlay only
through screen mirroring, and a viewer can't ask for a lower quality: the publisher sends one.

## Monster and signing in

The page is the desktop's, underneath: `rust/src/collection.rs` compiles the desktop's
`monster.rs` (the rules, the sign-in state machine in `monster/online.rs`) and `backend_api.rs`
(the collection server's client) into the library and runs what the tracker asks for, as
`app/monster_page.rs` does on desktop. Swift sends it JSON commands
(`flexspeak_collection_command`) and draws the JSON state it answers with (`Monster.swift`,
`MonsterView.swift`, `SignInView.swift`).
Flavours, rarities, the caffeine curve and the board's figures all come from Rust, so the phone
never works one out differently.

- Signing in: email and code, then the passkey page in an in-app Safari sheet (the app asks
  the server until the page is done, as desktop does), then linking Flexspeak's own TeamSpeak
  identity. The page asks for an ordinary discoverable passkey with no attestation, so iOS
  offers whichever passkey provider the phone has turned on (iCloud Keychain, 1Password, …). The session is kept in a file beside the identity, as on desktop outside Windows;
  the Keychain would be the better place.
- The page: the caffeine in you with its curve, Add a Can (search, favourites, popular), the
  card opening, your board's ten figures, your cards, the leaderboard and other people's
  boards, and the estimate's three options. Cards are drawn plainly: no 3D can, no shaders.
- Outside the page: caffeine beside names in the tree (yours from your cans, others' from the
  server), the card you open announced in your channel when the identity is linked, a low
  caffeine notification set by the system's clock, and the caffeine Live Activity.
- Not there: settings sync (the desktop's `settings.rs` is its whole settings file, and the
  phone has few of them), a button for unlinking an identity and the switch that keeps new
  cards from your channel, the Flavours tab and a flavour's page, the year heatmap, lighting a
  row when someone else opens a card, and cans kept on the phone without an account.

The server is the one the build was made for (`FLEXSPEAK_BACKEND_URL` in `.cargo/config.toml`).
A debug build takes another with `--backend http://localhost:8787`; run one beside the
simulator with `DEV_CODE=123456 PASSKEYS=off PUBLIC_URL=http://localhost:8787 cargo run` in
`packages/backend`, and `--scene monster` opens the page on it. Passkeys were not tried: they
need the real host name.

**A server to test against.** Don't test chat, pokes or reconnecting on the real server. A
throwaway TeamSpeak 6 server does it: the official `teamspeaksystems/teamspeak6-server` image
in Docker (`TSSERVER_LICENSE_ACCEPTED=accept`, voice on UDP 9987), driven through its Web Query
on port 10080 (`clientpoke`, `sendtextmessage`, `clientmove`, `clientkick`) with the API key from
its first-start log. Its flood protection bans the Docker gateway after a dozen quick query
calls unless that address is in `query_ip_allowlist.txt`. A client killed without disconnecting
lingers for a while, and the server then refuses the next one as a clone. When driving the
simulator, a tap on a notification or the Dynamic Island has to be sent to SpringBoard: a tool
bound to the app brings the app forward first and taps inside it.

## Checks

`.github/workflows/ios.yml` lints the Rust library for the simulator and builds the app, on a
macOS runner, while `ios` is on in `.github/platforms.json`. It has been off since 2026-12-24, so
nothing on GitHub builds the app: tick **Also build it** on a run started by hand
(`gh workflow run ios.yml --ref <branch> -f build-anyway=true`), or turn it on there. It is not a
required check, and while it is on it runs only when something under `apps/ios` changes
(or by hand from the Actions tab), since a macOS runner costs ten times a Linux one. A change
to the session's sources in `apps/desktop/src` does not start it; see below.

**Keeping it building.** The library compiles the desktop app's own source files, so a desktop
change can break it. `cargo check -p flexspeak-ios` from the repository root, on any computer,
compiles the bridge against the session as it is now (on Linux and Windows without the
iOS-only parts: the libwebrtc paths and the broadcast). Only a Mac compiles the rest:

```sh
cargo check -p flexspeak-ios --target aarch64-apple-ios-sim   # needs `rustup target add` once
```

A desktop module the session starts to use has to be added to `rust/src/lib.rs`, and a crate it
uses to `rust/Cargo.toml` (same version as `apps/desktop/Cargo.toml`). The session's modules
must not reach into app-only ones (`settings`, `chat_store`, `ui`, …); move the type they need
into the session's module and re-export it from the old place.

The library names those files by path (`#[path = "…/client.rs"] mod client;`), and Rust then looks
for their own modules beside them rather than in a folder of their name. So a file named there says
where each of its modules is: `#[path = "client/tree.rs"] mod tree;` in `client.rs`, for its tests
too. Only the ones named by path need that; what is under `streaming/mod.rs` doesn't.

Signing from an SSH session needs the login keychain unlocked in that same session
(`security unlock-keychain` and `xcodebuild` in one `ssh` call): unlocked in another session,
`codesign` still fails with `errSecInternalComponent`.

Gotchas found along the way:

- `build-rust.sh` runs cargo under `env -i`, because Xcode's environment breaks `ring`
  (`TargetConditionals.h` not found).
- Opus needs `CMAKE_POLICY_VERSION_MINIMUM=3.5` with CMake 4.
- `sysinfo` doesn't compile for iOS, so `ProcessMonitor` in `src/usage.rs` is gated off there.
- A free Personal Team can't use App Groups. So the extension reaches the app over TCP on
  127.0.0.1, with a random 32-byte token and the port shared through a Keychain access group
  (`$(AppIdentifierPrefix)io.zirkumflex.flexspeak.shared`).
- Free signing expires after 7 days; reinstall after that.
- The first launch on a phone needs the developer trusted in Settings → General → VPN & Device Management.

## What the desktop sources do for iOS

All in `apps/desktop/src`, gated so desktop behaviour stays the same:

- `audio.rs`: 60 ms playback queue on iOS (20 ms on desktop); "Audio route changed" isn't
  treated as a fatal error on iOS; the playback callback's size is kept for Statistics.
- `hub.rs`: audio hub thread gets user-interactive priority on iOS, and a microphone that stops
  has the playback opened again with it: a phone's are one device.
- `usage.rs`: no `ProcessMonitor` on iOS.
- `streaming/*`: watching and publishing enabled on iOS; `broadcast.rs` hands pictures
  from the extension to the running share; `publish_media/native/pictures.rs` converts them from
  NV12 and turns the size limit with the phone.
- `audio_processing.rs`: WebRTC's echo cancellation, noise suppression and voice activation
  (`native_audio.rs`, `native/audio.cpp`) are built for Mac and Windows only, so on iOS they are
  off, as on Linux.

## Screen sharing from the phone

The app is in the channel, the user taps the share button, picks access and quality, then starts
Apple's broadcast. The extension (about 50 MB memory cap) only shrinks NV12 frames with vImage
and forwards them; the app encodes VP8 at up to 15 fps (720p, or 480p in saver mode) and runs
the normal publishing path. Video only: no sound, no camera.

### Earlier fix: share stopped when a second viewer joined

> **Not carried over.** `main` has since fixed this its own way: a viewer who can't be offered a
> connection leaves alone (`leave` in `publish_media/native/viewers.rs`), and connection details go
> out one a viewer at a time (`publishing/share.rs`, tests
> `viewers_who_join_the_moment_a_share_starts_cannot_end_it` and
> `a_full_command_queue_costs_a_viewer_their_turn_and_not_the_share`). `CandidateFilter`
> and `Output::Rejected` below exist only on `feature/ios-app`. If a phone's many addresses
> still crowd the queue with real viewers, the filter is the thing to bring back.

Cause, found from the code (no crash report on the phone): every viewer needs the phone's
network addresses (ICE candidates), and each one was a separate server command, paced at four
a second from a queue of 56. A phone has many addresses, so two viewers could overflow the queue
or make the server reply ClientIsFlooding, and either one stopped the whole share.

Fix:

- A full queue, a flooding reply or a failed negotiation now drops only that viewer
  (`Output::Rejected`, and the flood branch in `Publisher::result`).
- `CandidateFilter` sends only first-section UDP candidates, at most 8 host plus 4 others per
  viewer, so four viewers fit in the queue at once.

Tests: `a_burst_of_connection_details_never_ends_the_share`,
`a_viewer_who_cannot_be_offered_a_connection_leaves_alone`,
`the_server_limiting_viewer_signalling_keeps_the_share_running`,
`a_failed_negotiation_removes_only_that_viewer`,
`only_usable_connection_details_are_sent_and_reflexive_ones_are_never_crowded_out`.
The ignored real-WebRTC test `publisher_sends_generated_video_and_stereo_audio` still passes with
the filter (video and audio decoded).

**Not yet confirmed on a phone with two real viewers.** That's the first thing to test.

## Tested vs not tested

Tested in the simulator against `ts.zirkumflex.io` in November, on `feature/ios-app`: connect and disconnect, channel tree,
statistics, deafen, Poke/Move menu (opens, nothing sent), settings, switching output and mic
while connected, share sheet.

Not tested yet:

- Real voice in and out (the mic stayed muted in every test) and joining channels.
- Watching a real stream on the phone.
- Voice in the background or on the lock screen; AirPods and real route changes.
- A full broadcast with several viewers, and broadcasting while the app is in the background.
- Whether official TeamSpeak clients can watch a phone share.

Waiting on feedback: whether playback is still choppy on the phone (Statistics shows
"Playback gaps" and "callback" size), and what exactly looked wrong with audio device discovery.

## Still missing compared with desktop

Sound with screen sharing, camera sharing, several servers at once, push-to-talk, voice activation, the
bundled extra themes (More Themes), settings sync, and chat history across connections.

## Rules to keep

- Never push or merge to `main` without being asked: a push to `main` publishes a release.
- The repository is public: TeamSpeak WAV assets must never be committed.
- Don't poke, move or unmute on the real server without being asked.
