# Flexspeak update mirror

GitHub's release CDN serves each connection at a few hundred KiB/s. The Beelink serves the same
files over a 300 Mbit/s upload, behind Cloudflare, so the app downloads updates from here first and
from GitHub when this mirror can't help. It also tells every open app the moment a release is out,
so the app doesn't have to keep asking.

| What | Where |
| --- | --- |
| Public URL | `https://updates.zirkumflex.io/flexspeak/<tag>/<asset>` (Cloudflare-proxied, origin-locked) |
| Files | `/srv/flexspeak-updates/public/flexspeak/<tag>/`, owner `flexspeak-mirror`; the newest 3 releases |
| Service | `flexspeak-mirror.service`, always running (`/srv/flexspeak-updates/flexspeak-mirror --live 127.0.0.1:3350`, root-owned, runs as `flexspeak-mirror`) |
| Word of a release | `https://updates.zirkumflex.io/flexspeak/live` to the apps, `POST …/flexspeak/released` from the release workflow; Caddy passes both to port 3350 |
| State | `/var/lib/flexspeak-mirror/latest.tag` |
| Caddy | `/etc/caddy/sites-enabled/flexspeak-updates.caddy` |
| DNS | A `updates.zirkumflex.io` proxied, kept current by `beeroot-ddns` |
| Source | `infra/mirror/` in `zirkumflex-group/flexspeak`: a small Rust program, its own Cargo workspace |

## How a release arrives

1. The release workflow publishes the release and posts its tag to `/flexspeak/released?tag=<tag>`.
   That needs no secret: it only means "look now, and for this one". Looks are at least 10 s apart
   however often it's called, and without it the service looks every 2 min.
2. The service asks GitHub which release is latest: where `releases/latest` redirects to, which
   doesn't count against the API's 60 anonymous requests an hour for this network (the API counts
   unchanged answers too). GitHub can go on naming the release before it there for 3 min and more,
   so for 5 min after the post the named release counts as soon as its files are published, if it's
   newer than every release seen so far. If the release is new, it copies and checks the files.
3. It sends the tag down every open `/flexspeak/live` connection (server-sent events, a comment
   every 30 s, each connection closed after 30 min and made again by the app). If the files
   couldn't be copied it says so anyway, since the app can get them from GitHub.
4. The app asks GitHub for the latest release, as in any other check, and downloads the file from
   here. While this mirror is away, the app still checks at launch and every 6 h.

## Why it can't ship a bad build

- The app gets the release, `SHA256SUMS.txt` and GitHub's per-file digest from GitHub, and only the
  bytes from here. A file that doesn't match is discarded and downloaded from GitHub instead
  (`download_into` in `apps/desktop/src/updater/download.rs`). The worst a broken or compromised mirror can do is be slow.
- The sync publishes a release only after every file matches both `SHA256SUMS.txt` and GitHub's
  digest, and only with one rename of a complete directory, so a half-copied release is never served.
- A release named on `/flexspeak/live` only makes the app check GitHub sooner. It installs what
  GitHub marks latest, whatever is named here.
- No credentials anywhere: the sync reads public GitHub endpoints and nothing pushes files to the
  box. CI, including the Windows runner VM, can only say "look now, for this tag", and anyone else
  who says it gets no further: the release has to be on GitHub, and one that was already out and
  taken back isn't named again. The binary is built on the box from a
  checkout, with the lock file (`--locked`), so no build artifact is ever copied in.
- The service can write only `/srv/flexspeak-updates/public` and its state directory, and can't change
  its own code. Caddy serves only paths shaped like `/flexspeak/<build tag>/Flexspeak-*`, no listings,
  and passes only the two calls above to the service, which listens on this machine alone.

## Everyday commands

```sh
systemctl status flexspeak-mirror.service
journalctl -u flexspeak-mirror.service -n 50
curl -fsS -d '' https://updates.zirkumflex.io/flexspeak/released   # look now (?tag=<tag>: for this one)
curl -N https://updates.zirkumflex.io/flexspeak/live               # what the apps are told
ss -tn state established sport = :3350 | tail -n +2 | wc -l        # open apps
ls /srv/flexspeak-updates/public/flexspeak/
curl -fsSI https://updates.zirkumflex.io/flexspeak/<tag>/Flexspeak-windows-x64.zip
```

A look that finds nothing new prints nothing. A new release logs `published <tag>`, `removed <old tag>`,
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
binary (renamed into place, so a restart meanwhile gets one version whole), the unit and the
Caddy site, restarts the service, validates Caddy (and restores the old site file if that fails)
and reloads Caddy. It also removes what earlier versions used, `sync.py` and the timer; the
backup keeps them. Open apps lose their connection and are back within seconds to minutes.

DNS, once: `~/codex/cloudflare-dns upsert` for `updates.zirkumflex.io` (A, proxied, the WAN IPv4),
then add the name to `records` in `/etc/beeroot-ddns.json` and in the beeroot-ddns `config.json`.

## Turning it off

- For everyone, from the app side: change `MIRROR` in `apps/desktop/src/updater.rs`. Builds already out keep
  trying it, and fall back to GitHub within seconds once it's gone.
- On the box: `sudo systemctl disable --now flexspeak-mirror.service`, remove the Caddy site file and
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
(`python3 -m http.server -d /tmp/m 8000`) for the final check to pass. With
`--live 127.0.0.1:3350` it keeps running, as the service does. It isn't in the root Cargo
workspace and has its own `Cargo.lock`, so the app's dependencies never move with it.
Dependencies, each for a reason: `ureq` (a blocking HTTP client, rustls with aws-lc-rs and
Mozilla's roots compiled in, no gzip), `aws-lc-rs` (SHA-256, the library ureq already uses for
TLS) and `serde_json` (GitHub's release JSON).
