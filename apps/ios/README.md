# Flexspeak for iPhone

A native iPhone app (iOS 17 or later) with a SwiftUI front end on the desktop app's Rust session. It is work in progress and only builds on a Mac. Paths below are relative to `apps/ios/` unless they start with `apps/` or `docs/`.

## Layout

| Path | Holds |
| --- | --- |
| `rust/` | The crate `flexspeak-ios`: a static library that compiles the desktop app's session sources by path and exposes a C interface (`src/bridge.rs`). Commands and events cross it as JSON |
| `project.yml` | The XcodeGen project. The generated `.xcodeproj` and `build/` are not committed |
| `Flexspeak/` | The app |
| `FlexspeakActivity/`, `Activity/` | The Live Activity, and what it shares with the app |
| `FlexspeakBroadcast/` | The ReplayKit extension for sharing the screen |
| `Shared/ScreenLink.swift` | The link between that extension and the app |
| `build-rust.sh` | Builds the Rust library; Xcode runs it before each build |
| `scripts/archive.sh` | Builds and uploads a TestFlight build |

The library is a member of the root Cargo workspace: it shares the desktop app's lock file, patches and `target/`.

## Building

You need Xcode, XcodeGen, and Rust with the iOS targets (`aarch64-apple-ios-sim` for the simulator, `aarch64-apple-ios` for a phone).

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

- Free signing runs out after 7 days; install again then.
- Before the first launch on a phone, trust the developer in Settings → General → VPN & Device Management.
- To sign over SSH, run `security unlock-keychain` and `xcodebuild` in the same `ssh` call. Otherwise `codesign` fails with `errSecInternalComponent`.
- `build-rust.sh` runs Cargo under `env -i`, because Xcode's environment breaks `ring` (`TargetConditionals.h` not found). It sets `CMAKE_POLICY_VERSION_MINIMUM=3.5`, which Opus needs with CMake 4.

### Preview scenes

A debug build can open demo screens without a server:

```sh
xcrun simctl launch <sim> io.zirkumflex.flexspeak --scene sharing --appearance light --theme ember
```

- Scenes: `server`, `talking`, `sharing`, `watch`, `chat`, `statistics`, `settings`, `share`, `lost`, `unstable`, `monster`. A new state gets a new scene in `Scenes.swift`.
- Themes: `flexspeak`, `grove`, `ocean`, `ember`, `iris`. Appearance: `system`, `light`, `dark`.
- `monster` shows what the collection server holds: the one in `FLEXSPEAK_BACKEND_URL` (`.cargo/config.toml` at the repository's root). `--backend http://localhost:8787` picks another server in a debug build. Start one in `packages/backend` with `DEV_CODE=123456 PASSKEYS=off PUBLIC_URL=http://localhost:8787 cargo run`. Passkeys can't be tried there: they need the real host name.

### A server to test against

Test chat, pokes and reconnecting on a server of your own. The official `teamspeaksystems/teamspeak6-server` image works in Docker (`TSSERVER_LICENSE_ACCEPTED=accept`, voice on UDP 9987).

- Drive it through its Web Query on port 10080 (`clientpoke`, `sendtextmessage`, `clientmove`, `clientkick`) with the API key from its first-start log.
- Its flood protection bans the Docker gateway after a dozen quick queries, unless that address is in `query_ip_allowlist.txt`.
- A client killed without disconnecting stays for a while, and the server refuses the next one as a clone.
- In the simulator, send taps on a notification or the Dynamic Island to SpringBoard, not to the app.

## Checks

- `.github/workflows/ios.yml` lints the Rust library and builds the app, but only while `ios` is on in `.github/platforms.json`. It is off. To run it anyway: `gh workflow run ios.yml --ref <branch> -f build-anyway=true`.
- The workflow only reacts to changes under `apps/ios`. A change to the session's sources in `apps/desktop/src` can break the app unnoticed.
- `cargo check -p flexspeak-ios` on Linux checks the bridge without the iOS-only parts (WebRTC and the broadcast). It fails on Windows. On a Mac, check everything:

```sh
cargo check -p flexspeak-ios --target aarch64-apple-ios-sim   # needs `rustup target add` once
```

## TestFlight

A merge to `main` builds nothing here. On a Mac signed in to the team's Apple developer account:

1. Set `MARKETING_VERSION` in `project.yml`, once for each target. The build number is the UTC date and time.
2. Run `apps/ios/scripts/archive.sh --upload`. Without `--upload` it only exports.
3. Answer **Missing Compliance** on App Store Connect's website (TestFlight, **Manage** next to the build): standard algorithms in addition to Apple's, not available in France. The API refuses this answer. Apple then records `usesNonExemptEncryption = false`, and no documents are needed.
4. Wait until the build is VALID and says IN_BETA_TESTING.
5. Only then expire the build before it, with the `asc` tool: `asc builds expire --build-id … --confirm`. This can't be undone.

- The app brings its own encryption (the TeamSpeak protocol, TLS and WebRTC), so it can't claim to use only what iOS has. An App Store release would have to leave France out.
- Keep the privacy manifest `Flexspeak/PrivacyInfo.xcprivacy` true when the app starts to collect something or uses another of Apple's listed APIs.
- Keep the camera text in `project.yml`: WebRTC refers to the camera, and Apple refuses an upload without it, though the app doesn't use the camera.

## What works

| Area | Behaviour |
| --- | --- |
| Voice | Connecting, the channel tree, talking, mute, deafen, and choosing microphone and output |
| Chat | Your channel, the server and private conversations. Nothing is kept after you disconnect. A private conversation can only be written to while the person is on the server |
| Notifications | Made by the app itself while it stays connected in the background; there is no push server. One switch for each kind. A private message can be answered, and a watch request allowed or denied, from the notification |
| Live Activity | The channel, who is heard, and mute and deafen on the Lock Screen and in the Dynamic Island. Or the caffeine estimate, marked "≈" once it is over 15 minutes old |
| Saved channels | **Add to Shortcuts** saves a server, nickname and channel; passwords go into the Keychain. The channel then shows on the Connect screen, in the Shortcuts app and for Siri. An icon on the Home Screen can only be made from the Shortcuts app |
| Watching | One stream at a time, with zoom, volume and Picture in Picture. AV1, VP8 and VP9 are decoded in software. AirPlay works only through screen mirroring |
| Sharing the screen | VP8 at up to 15 fps, **Balanced · 720p** or **Data saver · 480p**, picture only. iOS always shares the whole screen, notifications included |
| Monster | Sign-in with code and passkey, linking the identity, adding and opening cans, your board, the leaderboard and caffeine beside names |

### Lost connections

The session reconnects as [on desktop](../../docs/error-handling.md#lost-connections) and returns to your channel and the stream you watched. In addition:

- A session that ended with an error is started again after 2, 4, 8, 15, then 30 s. One the server turned away is not.
- When the network changes or the app comes to the front, a waiting attempt starts at once. A connection without an answer for 3 s is replaced.
- After the app was killed, the server may refuse the next connection as a clone. The app says so and retries for a minute.
- After a route change, a call or a reset of the phone's audio services, the audio opens again. `Watchdog` in `apps/desktop/src/audio/watchdog.rs` reopens streams that made no callback for 2 s.

## Untested or missing

Not tested on a phone:

- a share with several viewers, or watched by official TeamSpeak clients
- real AirPods, other route changes and a real call
- a change from Wi-Fi to cellular
- while watching: Picture in Picture, the stream's sound and volume, a stream turned sideways, heat and battery use

Missing compared with the desktop app:

- sound with a share, camera sharing, several servers at once, chat history across connections
- push-to-talk, voice activation, echo cancellation and noise suppression
- the extra themes and settings sync
- on the Monster page: unlinking an identity, the switch that keeps new cards from your channel, the **Flavours** tab and a flavour's page, the year heatmap, and cans without an account

## Rules to keep

### Sources shared with the desktop app

- A desktop module the session starts to use goes into `rust/src/lib.rs`, and a crate it uses into `rust/Cargo.toml`, in the same version as in `apps/desktop/Cargo.toml`.
- The session's modules must not use app-only ones (`settings`, `chat_store`, `ui` and so on). Move the type they need into the session's module and re-export it from the old place.
- A file `lib.rs` names by path must name each of its own modules by path too, tests included: `#[path = "client/tree.rs"] mod tree;` in `client.rs`. Modules under `streaming/mod.rs` don't need this.
- Differences for iOS stay behind `cfg`, so the desktop app doesn't change: a 60 ms playback queue instead of 20 ms, route changes that aren't errors, a high priority for the audio thread, and no `ProcessMonitor`, because `sysinfo` doesn't compile for iOS.
- Flavours, rarities, the caffeine curve and the board's figures come from Rust (`rust/src/collection.rs`). Swift only draws them.

### Design

- The app follows [`docs/design-system.md`](../../docs/design-system.md) with larger rows and controls. Views take colours from `Palette` and never name one themselves. A new or changed desktop palette goes into `ThemeName.tones` by hand.
- Liquid Glass (a material before iOS 26) is only for what floats over the content and for a screen's default action. Lists, rows and cards stay flat, and nothing glass sits on glass.

### Traps

- The broadcast extension may use about 50 MB. It only shrinks frames and hands them on; the app encodes them.
- A free Personal Team can't use App Groups. The extension therefore reaches the app over TCP on 127.0.0.1, with a random 32-byte token and the port shared through the Keychain group `$(AppIdentifierPrefix)io.zirkumflex.flexspeak.shared`.
- Install the notification delegate in `FlexspeakApp.init`. Use its completion-handler callbacks: the `async` ones crash when iOS calls them off the main thread.
- Stop `StreamPlayer` before the session is freed; it reads from it on another thread.
- The account session is kept in a file beside the identity, not in the Keychain, which would be the better place.
- Two addresses of one server count as two servers.
