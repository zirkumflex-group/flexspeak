# Update mirror

GitHub serves each release download at a few hundred KiB/s. This mirror serves the same files faster, and the app falls back to GitHub when it can't. It also tells every open app the moment a release is out.

| What | Where |
| --- | --- |
| Public URL | `https://updates.zirkumflex.io/flexspeak/<tag>/<asset>`, behind Cloudflare |
| Files | `/srv/flexspeak-updates/public/flexspeak/<tag>/`, the newest 3 releases |
| Service | `flexspeak-mirror.service`, listening on `127.0.0.1:3350` as the user `flexspeak-mirror` |
| Release news | `GET /flexspeak/live` for the apps, `POST /flexspeak/released` for the release workflow; Caddy passes both on |
| State | `/var/lib/flexspeak-mirror/latest.tag` |
| Caddy site | `/etc/caddy/sites-enabled/flexspeak-updates.caddy` |

## How a release arrives

1. The release workflow posts the tag to `/flexspeak/released?tag=<tag>`. This needs no secret, since it only means "look now". Looks are at least 10 s apart, and the service also looks every 2 min by itself.
2. The service finds the latest release through GitHub's `releases/latest` redirect, which has no API limit. For 5 min after the post, the named release counts as soon as its files are published, if it is newer than every release seen so far.
3. It copies and checks the files, then sends the tag to every open `/flexspeak/live` connection (server-sent events, a comment every 30 s, closed after 30 min and reopened by the app). If copying fails it sends the tag anyway, because the app can download from GitHub.
4. The app checks GitHub for the release and downloads the file from here.

## Why it can't ship a bad build

- The app takes the release and its checksums from GitHub, and only the bytes from here. It discards a file that doesn't match and downloads it from GitHub (`apps/desktop/src/updater/download.rs`). A compromised mirror can only be slow.
- A release is published only after every file matches `SHA256SUMS.txt` and GitHub's digest, and in one rename, so a partial release is never served.
- A tag on `/flexspeak/live` only makes the app check GitHub sooner.
- There are no credentials. The service reads public GitHub endpoints, and nothing pushes files or programs to the host.
- The service can write only its public and state folders, not its own code. Caddy serves only `/flexspeak/<build tag>/Flexspeak-*`, without listings.

## Everyday commands

```sh
systemctl status flexspeak-mirror.service
journalctl -u flexspeak-mirror.service -n 50
curl -fsS -d '' https://updates.zirkumflex.io/flexspeak/released   # look now (?tag=<tag>: for this one)
curl -N https://updates.zirkumflex.io/flexspeak/live               # what the apps are told
ss -tn state established sport = :3350 | tail -n +2 | wc -l        # open apps
ls /srv/flexspeak-updates/public/flexspeak/
```

A new release logs `published <tag>`, `removed <old tag>`, then `checked <url>` for each file fetched back through Cloudflare. A look that finds nothing new logs nothing.

## Install or update

Build on the host as your own user, never as root. You need rustup and a C compiler.

```sh
cd infra/mirror
cargo test --locked
cargo build --release --locked
sudo ./install.sh
```

`install.sh` refuses a program that is missing or older than the source. It backs up the previous files to `/srv/backups/host-updates/flexspeak-mirror-install-<UTC>`, installs the user, program, unit and Caddy site, restarts the service and reloads Caddy. If Caddy rejects the site file, the old one is restored. Open apps reconnect within minutes.

DNS needs one proxied `A` record for `updates.zirkumflex.io` with the host's public IPv4.

## Turning it off

- **For everyone:** change `MIRROR` in `apps/desktop/src/updater.rs`. Older builds keep trying it and fall back to GitHub within seconds.
- **On the host:** `sudo systemctl disable --now flexspeak-mirror.service`, remove the Caddy site file and reload Caddy.
- **For one installation:** set `FLEXSPEAK_UPDATE_MIRROR=` (empty).

## Development

```sh
cd infra/mirror
cargo test
cargo clippy --all-targets -- -D warnings
cargo run -- --root /tmp/m/flexspeak --state /tmp/m/state --public http://127.0.0.1:8000/flexspeak
```

The last command mirrors the real latest release into `/tmp/m`. For its final check to pass, first serve that folder with `python3 -m http.server -d /tmp/m 8000`. With `--live 127.0.0.1:3350` it keeps running, as the service does.

The mirror has its own `Cargo.lock`, so the app's dependencies never move with it.
