# Flexspeak backend

The server behind Flexspeak's online features, as one Rust process with one SQLite file:

- accounts (sign-in by emailed code or passkey), linked TeamSpeak identities, synced settings and usage data
- the Monster collection: it rolls each can's card with a secret only it knows, stores collections and ranks the leaderboard
- problem reports from the app
- optionally, the chat of one TeamSpeak server's channels, and files sent there

To host it, follow [`DEPLOY.md`](DEPLOY.md). This file is for working on the server.

[`packages/api/src/lib.rs`](../api/src/lib.rs) specifies every call the app makes. The Monster rules both sides share are in [`monster.rs`](../api/src/monster.rs) (flavours, rarities, the roll, the rankings) and [`points.rs`](../api/src/points.rs) (what a can is worth on the leaderboard).

## Running it locally

```sh
cd packages/backend
DEV_CODE=123456 PUBLIC_URL=http://localhost:8787 DATA_DIR=./data cargo run
```

With `DEV_CODE`, every sign-in code is `123456` and no email is sent. For example:

```sh
curl -i -X POST localhost:8787/v1/login/start -H 'content-type: application/json' -d '{"email":"sam@example.com"}'
curl -s -X POST localhost:8787/v1/login/finish -H 'content-type: application/json' -d '{"email":"sam@example.com","code":"123456"}'
# Take "session" from the answer:
curl -s -X POST localhost:8787/v1/cans -H "authorization: Bearer $SESSION" -H 'content-type: application/json' -d '{"flavour":"mango-loco","key":"first"}'
curl -s localhost:8787/v1/leaderboard -H "authorization: Bearer $SESSION"
```

Checks, from this folder: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`.

## The flavours, and other lists

What can be added to a tracker (for Monster, the flavours) is a list built into the app and the backend, in [`monster.rs`](../api/src/monster.rs). The backend can add to it and correct it without a release:

```sh
flexspeak-backend items monster                    # the list, one JSON object on each line
flexspeak-backend items monster add ultra-teal "Ultra Teal" Ultra 062a2c 12c4c4 b0fff6 0a5a6a "Teal Zero"
flexspeak-backend items monster remove ultra-teal  # refused once somebody has added one
```

- `add` takes an id that never changes, the name, one of the existing lines, four colours (dark base, main, highlight, second) and any other names. An id that is on the list corrects that item.
- The server has a change at once. Apps fetch the list (`GET /v1/trackers/monster/items`) at launch and keep it for the next one.
- In the container: `docker exec <container> flexspeak-backend items monster`.

## Environment

| Variable | Default | What it does |
| --- | --- | --- |
| `PORT` | `8787` | Port to listen on, on all interfaces. |
| `DATA_DIR` | `/data` | Folder for `flexspeak.sqlite`; created if missing. A `monster.sqlite` from before the rename is renamed on start. |
| `PUBLIC_URL` | `http://localhost:$PORT` | The server's own origin, such as `https://collection.example.com`. Passkeys are tied to its host name and stop working when it changes. |
| `PASSKEYS` | `optional` | `optional`: a code alone signs in, and so does a passkey the account already has. `required`: a code leads to creating a passkey, which then signs in. This adds no protection, since whoever reads the email can make a new passkey. `off`: only codes sign in. |
| `RESEND_API_KEY` | | Sends sign-in codes through [Resend](https://resend.com). Needs `MAIL_FROM`. |
| `MAIL_FROM` | | The sender, such as `Flexspeak <flexspeak@example.com>`, on a domain verified with Resend. |
| `DEV_CODE` | | Six digits that every sign-in code is; no email is sent. For local use only: anyone can sign in as anyone. |
| `RUST_LOG` | `info` | Log filter. |
| `TEAMSPEAK_WEBQUERY_URL` | | Turns on [saved channel chat](#saved-channel-chat): the WebQuery of the TeamSpeak 6 server, ending in the virtual server's number, such as `http://127.0.0.1:10080/1`. |
| `TEAMSPEAK_WEBQUERY_SOCKET` | | A Unix socket to reach the WebQuery through, such as a proxy's; the URL's host is then only a name. Linux and macOS only. |
| `TEAMSPEAK_WEBQUERY_KEY` | | A WebQuery API key, sent as `x-api-key`. Leave it out when a proxy adds the key. |
| `CHAT_FILES_URL` | | Turns on [files sent in chat](#files-sent-in-chat): the Zirkumflex Files server, such as `https://files.zirkumflex.io`. Needs `TEAMSPEAK_WEBQUERY_URL`. |
| `CHAT_FILES_SOCKET` | | A Unix socket to reach Files through, as for the WebQuery. Linux and macOS only. |
| `CHAT_FILES_KEY` | | Files' chat service key, sent as `Authorization: Bearer`. Leave it out when a proxy adds it. |
| `CHAT_FILES_DAILY_GB` | `50` | How many GB of files one account may send in a day. |

- Set exactly one of `RESEND_API_KEY` and `DEV_CODE`, or the server refuses to start.
- [`deploy/compose.yaml`](deploy/compose.yaml) passes on only `RESEND_API_KEY`, `MAIL_FROM`, `RUST_LOG`, `TEAMSPEAK_WEBQUERY_URL` and `TEAMSPEAK_WEBQUERY_KEY`. Add others to its `environment:`.
- Don't expose the server to the internet without a proxy. Its limits per network address use the last entry of `X-Forwarded-For`, which callers could otherwise make up.

## Saved channel chat

TeamSpeak keeps no channel text. The apps in a channel therefore send the backend what they see, and someone who joins later reads it back (`/v1/chat/*`).

- The backend asks the TeamSpeak server who may read or send: the identity must be linked to the account and be in that channel.
- It works only for the server `TEAMSPEAK_WEBQUERY_URL` names. An app compares that server's uid with the server it is on before it sends anything.
- Without the variables, the chat calls answer 404. If the WebQuery can't be reached, they answer 503 and the rest of the server works.

The backend makes two WebQuery calls: `clientlist?-uid` (who is in which channel, at most every 2 seconds, and again when someone isn't found) and `whoami` (the server's own uid, hourly). Both need only the `read` scope. Make a key with the server's API key: `apikeyadd?scope=read&lifetime=0` (lifetime 0 never runs out).

Keep the key out of the container where you can:

1. Let a proxy on the host listen on a Unix socket, pass only `GET /1/clientlist` (rewritten to `?-uid`) and `GET /1/whoami`, and add `x-api-key` itself.
2. Mount only that socket's folder into the container, readable by user 10001.
3. Set `TEAMSPEAK_WEBQUERY_SOCKET`, with a URL such as `http://webquery/1`.

## Files sent in chat

On the same server, a file sent in chat (to the channel, the whole server or one person) goes to Zirkumflex Files, and the chat gets a link. The app offers this only while `GET /v1/chat/server` says `"files": true`, that is, while `CHAT_FILES_URL` is set.

1. The app asks `POST /v1/chat/files` for room, with the same check as for reading lines.
2. The backend asks Files for room (`POST /api/v1/chat/uploads`, with the chat service key and the account's id).
3. The app sends the bytes straight to Files with the upload token that comes back.

- Files keeps a chat file 7 days in a room of its own. When the room is full, the oldest finished files go first.
- An account may ask for room for 20 files a minute, and for 500 files and `CHAT_FILES_DAILY_GB` GB a day. Room that Files refuses doesn't count.
- A full room answers 507 `full`; Files out of reach, 503; no `CHAT_FILES_URL`, 404.
- The backend never sees a file's bytes, and logs neither its name nor the upload token or link.

Keep this key out of the container in the same way: the proxy passes only `POST /api/v1/chat/uploads` and adds the key. Set `CHAT_FILES_SOCKET`, with a URL such as `http://files-chat`.

## Docker

Build the image from the repository root, since it needs the shared crate:

```sh
docker build -f packages/backend/Dockerfile -t flexspeak-backend .
docker run -p 8787:8787 -v backend-data:/data \
  -e PUBLIC_URL=http://localhost:8787 -e DEV_CODE=123456 \
  flexspeak-backend
```

- It runs as an unprivileged user (uid 10001) and keeps everything in `/data`. Make a volume owned by root writable for that user, or run the container as root.
- The health check runs `flexspeak-backend healthcheck`, which asks the server for `/health`.
- [`compose.yaml`](compose.yaml) is an example for trying it out: `docker compose up --build` from this folder. The production setup is in [`deploy/`](deploy/).

## Publishing

On every push to `main` that touches `packages/backend/`, `packages/api/`, `.dockerignore` or the workflow, [`backend.yml`](../../.github/workflows/backend.yml) runs the checks, builds the image and publishes it as `ghcr.io/<owner>/flexspeak-backend:latest` and `:<commit sha>`. Pull requests never publish. Hosts running [`deploy/compose.yaml`](deploy/compose.yaml) pick up `:latest` within minutes.

## Backups

`flexspeak-backend backup <file>` writes a consistent copy of the database in `DATA_DIR` while the server keeps running (SQLite's `VACUUM INTO`, write-ahead log included). It refuses to overwrite a file, and checks the copy. [`deploy/backup.sh`](deploy/backup.sh) uses it for the nightly copy.

## What it stores

Everything is in `flexspeak.sqlite`:

| Table | Holds |
| --- | --- |
| `users` | Email address, username (made up until the person picks one, never from the address) and whether it was picked, when the account was made, whether it is hidden, whether local cans were imported, its secret roll key, its passkey user handle, and the last can number handed out. |
| `login_codes` | For each address with a pending code: the code's SHA-256 hash, when it runs out (10 minutes), and the tries left (5). |
| `hits` | One row for each rate-limited action, kept an hour. By email address: codes sent. By network address: codes and passkey sign-ins asked for, runs in problem reports. By account: settings saves, channel chat reads and saves, room asked for chat files, usage data sent or read. |
| `sessions` | The SHA-256 of each session token, whose it is, and when it runs out (30 days after it was last used). |
| `tickets` | The SHA-256 of each passkey ticket, its kind, whose it is once known, and whether the passkey page finished it. 15 minutes, used once. |
| `passkeys` | Each passkey's credential id and public key, and when it was made and last used. |
| `challenges` | Identity-linking challenges: whose, and when they run out (5 minutes, used once). |
| `identities` | Linked TeamSpeak identities: uid, public key, where it was found, when it was linked. Never a private key. |
| `cans` | Every can: its number, flavour, time, rarity and seed, whether it was imported (`legacy`), when it was removed, and the app's key for retrying an add. Removed cans stay, so their numbers are never reused, but are never listed or counted. |
| `tracker_items` | What the owner added to or corrected on a tracker's list. Nobody's data. |
| `settings` | One row per account: the app's settings as JSON (at most 256 KB), the version (counts saves from 1) and when it was last saved. The server never looks inside or logs it. |
| `chat_lines` | Saved channel chat: the TeamSpeak server's uid, the channel, the time by the backend's clock, the writer's uid and name, the text, and the account whose app sent it first. Writers include people who never use Flexspeak. Kept 30 days, at most 500 lines per channel. |
| `chat_claims` | Which identity's app sent which line, so none is kept twice. Kept an hour. |
| `chat_files` | When an account was given room for a chat file, and its size. No name, token or link. Kept a day. |
| `usage_agreements` | Who said yes to usage data, to which terms and when, and the key their apps report under. |
| `usage_days` | What one computer of an account counted on one day: totals by the hour, and the time with each person and in each channel, by id and name. The people include some who never use Flexspeak, so only the account itself ever gets it back. Kept until the person deletes it. |
| `reports` | Crashes and problems in runs of the app, under a random number for each computer. No account, names or servers. Kept 90 days, at most 20 000. |

- `flexspeak-backend reports [days]` prints the problem reports of the last days (7 by default), one JSON line each.
- Sign-in codes, session tokens and tickets are stored only as hashes. None of them is logged, nor are email bodies, settings, chat or usage data.
- `DELETE /v1/me` removes the account and everything above that belongs to it, including the chat lines its identities said. Lines its app sent for others stay, no longer tied to it. [Backups](#backups) are copies of this file, so older ones still hold what was deleted.
