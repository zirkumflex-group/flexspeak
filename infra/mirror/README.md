# Flexspeak update mirror

GitHub's release CDN serves each connection at a few hundred KiB/s. The Beelink serves the same
files over a 300 Mbit/s upload, behind Cloudflare, so the app downloads updates from here first and
from GitHub when this mirror can't help.

| What | Where |
| --- | --- |
| Public URL | `https://updates.zirkumflex.io/flexspeak/<tag>/<asset>` (Cloudflare-proxied, origin-locked) |
| Files | `/srv/flexspeak-updates/public/flexspeak/<tag>/`, owner `flexspeak-mirror`; the newest 3 releases |
| Sync | `flexspeak-mirror.timer` every 2 min → `flexspeak-mirror.service` (`/srv/flexspeak-updates/flexspeak-mirror`, root-owned, runs as `flexspeak-mirror`) |
| State | `/var/lib/flexspeak-mirror/latest.etag` |
| Caddy | `/etc/caddy/sites-enabled/flexspeak-updates.caddy` |
| DNS | A `updates.zirkumflex.io` proxied, kept current by `beeroot-ddns` |
| Source | `infra/mirror/` in `zirkumflex-group/flexspeak`: a small Rust program, its own Cargo workspace |

## Why it can't ship a bad build

- The app gets the release, `SHA256SUMS.txt` and GitHub's per-file digest from GitHub, and only the
  bytes from here. A file that doesn't match is discarded and downloaded from GitHub instead
  (`apps/desktop/src/updater.rs`, `download_into`). The worst a broken or compromised mirror can do is be slow.
- The sync publishes a release only after every file matches both `SHA256SUMS.txt` and GitHub's
  digest, and only with one rename of a complete directory, so a half-copied release is never served.
- No credentials anywhere: the sync reads public GitHub endpoints and nothing pushes to the box. CI,
  including the Windows runner VM, has no access to it. The binary is built on the box from a
  checkout, with the lock file (`--locked`), so no build artifact is ever copied in.
- The service can write only `/srv/flexspeak-updates/public` and its state directory, and can't change
  its own code. Caddy serves only paths shaped like `/flexspeak/<build tag>/Flexspeak-*`, no listings.

## Everyday commands

```sh
systemctl list-timers flexspeak-mirror.timer
journalctl -u flexspeak-mirror.service -n 50
sudo systemctl start flexspeak-mirror.service       # sync now
ls /srv/flexspeak-updates/public/flexspeak/
curl -fsSI https://updates.zirkumflex.io/flexspeak/<tag>/Flexspeak-windows-x64.zip
```

A run with nothing new prints nothing. A new release logs `published <tag>`, `removed <old tag>`,
then `checked <url> (… s, cache …)` for each file fetched back through Cloudflare.

## Install or update

The sync is built on the Beelink itself (x86-64), as your own user, never as root. It needs
rustup, which picks up the toolchain pinned in the repository's `rust-toolchain.toml`, and a C
compiler for aws-lc (TLS and SHA-256). From a checkout of the repository on the Beelink:

```sh
cd infra/mirror
cargo test --locked
cargo build --release --locked
sudo ./install.sh
```

`install.sh` refuses a binary that is missing or older than the source. It keeps the previous
files under `/srv/backups/host-updates/flexspeak-mirror-install-<UTC>`, installs the user, the
binary (renamed into place, so a run the timer starts meanwhile gets one version whole), the
units and the Caddy site, validates Caddy (and restores the old site file if that fails),
reloads Caddy and enables the timer. It also removes `sync.py`, the Python version this
replaced; the backup keeps it.

DNS, once: `~/codex/cloudflare-dns upsert` for `updates.zirkumflex.io` (A, proxied, the WAN IPv4),
then add the name to `records` in `/etc/beeroot-ddns.json` and in the beeroot-ddns `config.json`.

## Turning it off

- For everyone, from the app side: change `MIRROR` in `apps/desktop/src/updater.rs`. Builds already out keep
  trying it, and fall back to GitHub within seconds once it's gone.
- On the box: `sudo systemctl disable --now flexspeak-mirror.timer`, remove the Caddy site file and
  reload Caddy. The app then downloads from GitHub.
- For one installation: `FLEXSPEAK_UPDATE_MIRROR=` (empty) in the environment.

## Development

```sh
cd infra/mirror
cargo test
cargo clippy --all-targets -- -D warnings
cargo run -- --root /tmp/m/flexspeak --state /tmp/m/state --public http://127.0.0.1:8000/flexspeak
```

The last one mirrors the real latest release into `/tmp/m`; serve `/tmp/m` on port 8000 first
(`python3 -m http.server -d /tmp/m 8000`) for the final check to pass. It isn't in the root Cargo
workspace and has its own `Cargo.lock`, so the app's dependencies never move with it.
Dependencies, each for a reason: `ureq` (a blocking HTTP client, rustls with aws-lc-rs and
Mozilla's roots compiled in, no gzip), `aws-lc-rs` (SHA-256, the library ureq already uses for
TLS) and `serde_json` (GitHub's release JSON).
