# Flexspeak backend

The server behind Flexspeak's online features. It holds accounts and sign-in (codes by email, passkeys), linked TeamSpeak identities and synced settings, and for the Monster collection it rolls each can's card with a secret only it knows, stores collections and answers the leaderboard. It can also keep what is said in the channels of one TeamSpeak server, so someone who joins a channel later sees what was said there, and it answers the [website](../../apps/web/README.md). It is one Rust process with one SQLite file.

To host it, see [`DEPLOY.md`](DEPLOY.md): a step-by-step guide for a server owner, with the production setup in [`deploy/`](deploy/). This file is for working on the server.

Every call the app makes is specified in [`packages/api/src/lib.rs`](../api/src/lib.rs), and those only the website makes in [`src/site.rs`](src/site.rs); the Monster rules both sides share (flavours, rarities, the roll, the rankings) are in [`packages/api/src/monster.rs`](../api/src/monster.rs).

## Running it locally

```sh
cd packages/backend
DEV_CODE=123456 PASSKEYS=off PUBLIC_URL=http://localhost:8787 DATA_DIR=./data cargo run
```

With `DEV_CODE` every sign-in code is `123456` and no email is sent; with `PASSKEYS=off` the code alone signs in. Then, for example:

```sh
curl -i -X POST localhost:8787/v1/login/start -H 'content-type: application/json' -d '{"email":"sam@example.com"}'
curl -s -X POST localhost:8787/v1/login/finish -H 'content-type: application/json' -d '{"email":"sam@example.com","code":"123456"}'
# Take "session" from the answer:
curl -s -X POST localhost:8787/v1/cans -H "authorization: Bearer $SESSION" -H 'content-type: application/json' -d '{"flavour":"mango-loco","key":"first"}'
curl -s localhost:8787/v1/leaderboard -H "authorization: Bearer $SESSION"
```

Checks, all from this folder: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`.

## Environment

| Variable | Default | What it does |
| --- | --- | --- |
| `PORT` | `8787` | Port to listen on, on all interfaces. |
| `DATA_DIR` | `/data` | Folder for `flexspeak.sqlite`; created if missing. A `monster.sqlite` from before the rename is renamed to it on start. |
| `PUBLIC_URL` | `http://localhost:$PORT` | The server's own origin as people's browsers reach it, such as `https://collection.example.com`. Passkeys are tied to its host name, so changing it later makes existing passkeys stop working. |
| `SITE_URL` | | Turns on the website's calls: its origin, such as `https://flexspeak.example.com`. It must be `https`, or `http://localhost`. See [The website](#the-website). |
| `PASSKEYS` | `required` | `required`: a sign-in code leads to creating a passkey, which then signs in. `off`: a code alone signs in, and passkey sign-in is turned off. |
| `RESEND_API_KEY` | | Sends sign-in codes through [Resend](https://resend.com). Needs `MAIL_FROM`. |
| `MAIL_FROM` | | The sender, such as `Flexspeak <flexspeak@example.com>`, on a domain verified with Resend. |
| `DEV_CODE` | | Six digits that every sign-in code is, with no email sent. For local use only: anyone can sign in as anyone. |
| `RUST_LOG` | `info` | Log filter. |
| `TEAMSPEAK_WEBQUERY_URL` | | Turns on saved channel chat: the WebQuery of the TeamSpeak 6 server to keep it for, ending in the virtual server's number, such as `http://127.0.0.1:10080/1`. See [Saved channel chat](#saved-channel-chat). |
| `TEAMSPEAK_WEBQUERY_SOCKET` | | A Unix socket to reach the WebQuery through, such as a proxy's; the URL's host is then only a name. Linux and macOS only. |
| `TEAMSPEAK_WEBQUERY_KEY` | | A WebQuery API key, sent as `x-api-key`. Leave it out when a proxy in front adds the key. |
| `CHAT_FILES_URL` | | Turns on files sent in chat: the Zirkumflex Files server to give them room on, such as `https://files.zirkumflex.io`. Needs `TEAMSPEAK_WEBQUERY_URL`. See [Files sent in chat](#files-sent-in-chat). |
| `CHAT_FILES_SOCKET` | | A Unix socket to reach Files through, such as a proxy's; the URL's host is then only a name. Linux and macOS only. |
| `CHAT_FILES_KEY` | | Files' chat service key, sent as `Authorization: Bearer`. Leave it out when a proxy in front adds it. |
| `CHAT_FILES_DAILY_GB` | `50` | How many GB of files one account may send in a day, twice Files' largest file. |

Exactly one of `RESEND_API_KEY` and `DEV_CODE` must be set; the server refuses to start otherwise.

Behind a proxy (as on most hosts), the server reads the caller's address from the last entry of `X-Forwarded-For` for its per-address limits. Don't expose it directly to the internet without one, or that header can be made up.

## Saved channel chat

TeamSpeak keeps no channel text, so the apps in a channel send the backend what they see, and someone who joins later reads it back (`/v1/chat/*`; the rules are in [`packages/api/src/lib.rs`](../api/src/lib.rs)). Who may read or send is asked of the TeamSpeak server itself: the identity must be linked to the account and be in that channel. So it works for one server only, the one `TEAMSPEAK_WEBQUERY_URL` names, and an app compares that server's uid with the server it is on before it sends anything.

The backend makes two WebQuery calls, both in the `read` scope: `clientlist?-uid` (who is in which channel, asked at most every 2 seconds and again when someone isn't found) and `whoami` (the server's own uid, asked hourly). Make a key for it with the server's API key: `apikeyadd?scope=read&lifetime=0` (lifetime 0 never runs out).

Without the variables, the chat calls answer 404. If the WebQuery can't be reached, they answer 503 and the rest of the server works as before, so the server starts even when the socket or the TeamSpeak server isn't there yet.

Keep the key out of the container where you can: let a proxy on the host listen on a Unix socket, pass only `GET /1/clientlist` (rewritten to `?-uid`) and `GET /1/whoami`, and add `x-api-key` itself. Then mount only that socket's folder into the container, readable by user 10001, and set `TEAMSPEAK_WEBQUERY_SOCKET` with a URL such as `http://webquery/1`.

## Files sent in chat

On the same server, a file sent in chat (to the channel, the whole server or one person) goes to Zirkumflex Files, and the chat gets a link to it. The app asks `POST /v1/chat/files` for room, with the same check as reading lines (an identity linked to the account, in the channel the app is in now). The backend asks Files for room (`POST /api/v1/chat/uploads`, with the chat service key and the account's id), and the app sends the bytes straight to Files with the upload token that comes back. Files keeps a chat file 7 days in a room of its own, the oldest finished ones going first when it is full.

`GET /v1/chat/server` says `"files": true` while `CHAT_FILES_URL` is set, and the app offers to send files only then, so an app released before the backend has Files offers none.

Each account may ask for room for 500 files and `CHAT_FILES_DAILY_GB` GB in a day, and for 20 files a minute. Room Files refuses doesn't count. A full room answers 507 `full`, Files being away 503. Without `CHAT_FILES_URL`, the call answers 404.

As with the WebQuery, keep the key out of the container: a proxy on the host listens on a Unix socket, passes only `POST /api/v1/chat/uploads` and adds the key itself. Mount that socket's folder, readable by user 10001, and set `CHAT_FILES_SOCKET` with a URL such as `http://files-chat`. The backend never sees a file's bytes, and logs neither its name nor the upload token or link.

## The website

[`apps/web`](../../apps/web/README.md) is static pages on a name of their own. Their web server passes `/v1/*` and `/download` on to this one, so a browser sees one origin and there is no CORS. Without `SITE_URL` the calls below answer 404 and no cookie signs anyone in.

- **Signing in** works as in the app, with the same accounts, codes and passkeys. The session is in a cookie no script can read, and counts only on requests the browser says the website's own pages made. Passkeys belong to `PUBLIC_URL`'s name; `/.well-known/webauthn` there tells browsers that the website may use them too, and browsers that don't ask are sent to the passkey page here.
- **`GET /v1/site/numbers`**, for anyone, has the few numbers on the front page and the newest release. A number is left out until it is worth showing (25 people, 500 hours, 100 cans, 50 releases), and people and hours are rounded down to two digits.
- **`GET /v1/site/overview`**, for admins, has everyone's totals by day. Usage is only added up where at least three people are in it, and nothing in it says who. The sums of both are kept for five minutes.
- **`GET /download`** leads to the newest Windows build, on the update mirror if that has it and on GitHub otherwise, and counts one more for the day.

An admin is made on the server, with `flexspeak-backend admin <email>`; `off` after it takes it back, and without an address it lists them. No call can do that.

## Docker

The image is built from the repository root, since it needs the shared crate:

```sh
docker build -f packages/backend/Dockerfile -t flexspeak-backend .
docker run -p 8787:8787 -v backend-data:/data \
  -e PUBLIC_URL=http://localhost:8787 -e DEV_CODE=123456 -e PASSKEYS=off \
  flexspeak-backend
```

It runs as an unprivileged user (uid 10001) and keeps everything in the `/data` volume. A host that mounts a volume owned by root must make it writable for that user, or run the container as root. The health check runs `flexspeak-backend healthcheck`, which asks the server for `/health`.

[`compose.yaml`](compose.yaml) is an example for trying it out locally, with a named volume: `docker compose up --build` from this folder. The production setup (the published image, Caddy for HTTPS, Watchtower for updates) is in [`deploy/`](deploy/).

## Publishing

On every push to `main` that touches `packages/backend/`, `packages/api/` or the workflow, [`backend.yml`](../../.github/workflows/backend.yml) lints, tests and test-builds the image, then publishes it as `ghcr.io/<owner>/flexspeak-backend:latest` and `:<commit sha>`. Pull requests never publish. Hosts running [`deploy/compose.yaml`](deploy/compose.yaml) pick up `:latest` within minutes.

## Backups

`flexspeak-backend backup <file>` writes a consistent copy of the database in `DATA_DIR` to `<file>` while the server keeps running (SQLite's `VACUUM INTO`, which includes what is still in the write-ahead log), refuses to overwrite a file, and checks that the copy opens. The image has no `sqlite3` tool, so this is how [`deploy/backup.sh`](deploy/backup.sh) takes its nightly copy.

## What it stores

Everything is in `flexspeak.sqlite`:

| Table | Holds |
| --- | --- |
| `users` | Email address, username (made up until the person picks one, never from the address) and whether it was picked, when the account was made, whether it is hidden, whether local cans were imported, the account's secret roll key, its passkey user handle, the last can number handed out, and whether it is an admin's. |
| `login_codes` | For each address with a pending code: the code's SHA-256 hash, when it runs out (10 minutes), and the tries left (5). |
| `hits` | One row each time a rate-limited thing happens (a code sent to an address, a code or passkey sign-in asked for from a network address, a settings save by an account, a read or save of channel chat or room for a chat file asked for by an account, usage data sent or read by an account, runs in the problem reports sent from a network address, a download from the website by a network address), kept for an hour. |
| `sessions` | The SHA-256 of each session token, whose it is, and when it runs out (30 days after it was last used). |
| `tickets` | The SHA-256 of each passkey ticket, its kind, whose it is once known, and whether the passkey page finished it. 15 minutes, used once. |
| `passkeys` | Each passkey's credential id and public key, as `webauthn-rs` stores it, with when it was made and last used. |
| `challenges` | Identity-linking challenges: whose, and when they run out (5 minutes, used once). |
| `identities` | Linked TeamSpeak identities: uid, public key, where it was found, when it was linked. Never a private key. |
| `cans` | Every can: its number in the collection, flavour, time, rarity and seed, whether it was imported (`legacy`), when it was removed, and the app's key for retrying an add. Removed cans stay, so their numbers are never reused, but are never listed or counted. |
| `settings` | One row per account: the app's settings as the JSON text it sent (an object, at most 256 KB), the version (counts saves from 1) and when it was last saved. The server never looks inside or logs it; only the app knows what is in it. |
| `chat_lines` | Saved channel chat: the TeamSpeak server's uid, the channel, when it was said (by the backend's clock), the writer's uid and name as the server listed them, the text, and the account whose app sent it first. Writers include people who never use Flexspeak. Kept 30 days, at most 500 lines per channel. |
| `chat_claims` | Which identity's app sent which line, under the key the app gave it, so each app's copy is matched once and a resent line isn't kept twice. Kept an hour. |
| `chat_files` | When an account was given room for a chat file on Files, and its size, to hold it to its allowance. No name, token or link. Kept a day. |
| `usage_agreements` | Who said yes to usage data, to which terms and when, and the key their apps report under. |
| `usage_days` | What one computer of an account counted on one day, as JSON: totals by the hour, and the time with each person and in each channel, by id and name. The people include some who never use Flexspeak, so only the account itself ever gets it back. The website shows totals of the hours over at least three people. Kept until the person deletes it. |
| `reports` | Crashes and problems in runs of the app, as JSON, under a random number for each computer. No account, names or servers. Kept 90 days, at most 20 000. |
| `site_downloads` | How many downloads the website counted on each day. A number and nothing else. |

`flexspeak-backend reports [days]` prints the problem reports of the last days, one JSON line each.

Sign-in codes, session tokens and tickets are only stored as hashes, and none of them, nor email bodies, nor settings, nor chat, nor usage data, are logged. `DELETE /v1/me` removes the account's row and, with it, everything above that belongs to it, including the chat lines its identities said; lines its app sent for others stay, no longer tied to it.

Backups are copies of this file; see [Backups](#backups) above and [`DEPLOY.md`](DEPLOY.md).
