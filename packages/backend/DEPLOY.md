# Hosting the Flexspeak backend

For the person who runs the server. You need to be comfortable with a Linux shell over SSH; you don't need to know Rust.

Replace `collection.example.com` with your server's name and `example.com` with your domain everywhere.

## 1. What this is, and what you need

The backend keeps people's Flexspeak accounts, their synced settings and their Monster collections. It runs as three Docker containers:

- **backend**: the server. It keeps everything in one database file.
- **Caddy**: the web server in front of it, and the only part reachable from the internet. It gets and renews the HTTPS certificate by itself.
- **Watchtower**: checks every 5 minutes for a new version of the server and installs it.

You need:

1. **A Linux machine with Docker** that is always on and has a public IP address. A small virtual server is enough.
2. **A domain name** whose DNS records you can change.
3. **An account with Resend** (resend.com), which sends the emails with sign-in codes.

If your server was set up before the backend was renamed (folder `/opt/flexspeak-monster`, a service called `monster`), go to [section 11](#11-moving-a-server-from-before-the-rename).

## 2. Point a name at the machine (DNS)

1. Find the machine's public IP address. Run this on it, or look it up at your hosting provider:

   ```sh
   curl -4 https://ifconfig.me
   ```

2. Add a record in your domain's DNS settings:

   | Type | Name | Value |
   | --- | --- | --- |
   | `A` | `collection` | the IP address from step 1 |

   This makes `collection.example.com`. You can choose another name, but **it must never change later**: the app is built with it, and passkeys are tied to it (see [Troubleshooting](#passkeys-stop-working-after-the-address-changed)).

3. Wait until the name answers with your IP address. This takes from minutes to a few hours:

   ```sh
   nslookup collection.example.com
   ```

## 3. Set up email sending with Resend

If Resend's menus look different, check its current documentation.

1. Create an account at https://resend.com.
2. Open **Domains**, choose **Add Domain** and enter the domain the emails should come from, such as `example.com`.
3. Add every DNS record Resend shows (usually a few `TXT` and one `MX`), exactly as shown, in that domain's DNS settings. They prove that Resend may send for your domain.
4. Start the verification on the domain's page. Wait until the domain shows as **Verified**, which takes from minutes to a few hours.
5. On the same page, turn **click tracking** off, and open tracking too. It rewrites the links in emails.
6. Open **API Keys** and choose **Create API Key**. Name it, for example `flexspeak-collection`, set its permission to **Sending access**, and if offered, limit it to your domain.
7. Copy the key. It starts with `re_` and is shown only once. It goes into `.env` in section 4.
8. Choose a sender address on the verified domain, such as `collection@example.com`. It doesn't need a mailbox.

Each sign-in with a code sends one email; a passkey sends none. Resend's free plan has a daily limit, about 100 emails when this was written.

## 4. First start on the machine

Run all commands on the machine.

1. Install Docker Engine with its Compose plugin as https://docs.docker.com/engine/install/ says for your distribution. Check both:

   ```sh
   sudo docker version
   sudo docker compose version
   ```

2. Allow incoming TCP on ports 80 and 443, also in your provider's firewall. Port 80 is needed for the certificate. UDP on 443 is optional and makes HTTPS a little faster.

3. Make a folder for the server and go into it:

   ```sh
   sudo mkdir -p /opt/flexspeak
   cd /opt/flexspeak
   ```

4. Download the four files of the setup:

   ```sh
   base=https://raw.githubusercontent.com/zirkumflex-group/flexspeak/main/packages/backend/deploy
   sudo curl -fsSL -o compose.yaml "$base/compose.yaml"
   sudo curl -fsSL -o Caddyfile "$base/Caddyfile"
   sudo curl -fsSL -o .env.example "$base/.env.example"
   sudo curl -fsSL -o backup.sh "$base/backup.sh"
   sudo chmod +x backup.sh
   ```

5. Make your settings file. Only administrators may read it, since it holds your Resend key:

   ```sh
   sudo cp .env.example .env
   sudo chmod 600 .env
   ```

6. Fill it in:

   ```sh
   sudo nano .env
   ```

   | Setting | Value |
   | --- | --- |
   | `DOMAIN` | The name from section 2, such as `collection.example.com`, without `https://` |
   | `ACME_EMAIL` | Your own email address. The certificate authority writes to it only if something is wrong with the certificate |
   | `RESEND_API_KEY` | The key from section 3, step 7 |
   | `MAIL_FROM` | A name and the sender address from section 3, step 8, in double quotes, such as `"Flexspeak <collection@example.com>"` |

   In nano, save with Ctrl+O and Enter, and leave with Ctrl+X.

7. Start everything. The first time, this downloads the images:

   ```sh
   sudo docker compose up -d
   ```

   If it fails with "pull access denied" or "unauthorized", the server's image isn't public; see section 5.

8. Check that all three containers run. `backend` says `healthy` after about half a minute, and Caddy starts only then:

   ```sh
   sudo docker compose ps
   ```

9. Check the server from any computer:

   ```sh
   curl -i https://collection.example.com/health
   ```

   The first line should be `HTTP/2 200`. The certificate can take a minute after the first start. If it keeps failing, see [Troubleshooting](#the-https-certificate-isnt-issued).

10. Set up nightly backups now ([section 8](#8-backups)).

## 5. Access to the server's image

The machine downloads the server from `ghcr.io/zirkumflex-group/flexspeak-backend`. Whether that needs a password depends on the package's visibility on GitHub.

**Option A, recommended: make the package public.** An administrator of the `zirkumflex-group` organisation does this once, after the first image was published:

1. On GitHub, open the organisation, then **Packages**, then `flexspeak-backend`.
2. Open **Package settings**.
3. Under **Danger Zone**, choose **Change visibility** and set it to **Public**.

If public packages aren't offered, the organisation's settings may forbid them (**Settings**, then **Packages**). A public package can be downloaded by anyone but not changed.

**Option B: keep it private and give the machine a read-only token.**

1. A GitHub user with access to the package creates a personal access token (classic) with only the `read:packages` permission: **Settings**, **Developer settings**, **Personal access tokens**, **Tokens (classic)**.
2. Sign Docker in on the machine. Replace `GITHUB_USER` with that user's name, and paste the token as the password:

   ```sh
   sudo docker login ghcr.io -u GITHUB_USER
   ```

3. Watchtower needs the same sign-in. In `compose.yaml`, under `watchtower:` and its `volumes:`, add this line below the existing one (check Watchtower's documentation if updates still fail):

   ```yaml
         - /root/.docker/config.json:/config.json:ro
   ```

4. Apply it:

   ```sh
   cd /opt/flexspeak
   sudo docker compose up -d
   ```

## 6. Point the app at it

The address is built into Flexspeak and can't be changed in the app. It is set in `.cargo/config.toml` at the top of the repository:

```toml
[env]
FLEXSPEAK_BACKEND_URL = "https://collection.zirkumflex.io"
```

- Write it with `https://` and nothing after the name, not even a slash.
- Every build reads it, in CI and for releases too. A moved server needs a change there and a new release.
- An environment variable wins over the file: `FLEXSPEAK_BACKEND_URL=https://collection.example.com cargo run`.
- Set to nothing, the build keeps the cans on the computer and never goes online.

## 7. How updates arrive

Updates install themselves:

1. A change to the server is merged into `main` on GitHub. A workflow tests it and publishes a new image with two names: `latest` and the commit's ID (its SHA).
2. Watchtower sees the new `latest` at its next check, downloads it, restarts the server and deletes the old image.

This usually takes less than half an hour. The server is away for a few seconds during the restart. To see what Watchtower did:

```sh
cd /opt/flexspeak
sudo docker compose logs --tail 50 watchtower
```

### Updating by hand

To get the newest version at once:

```sh
cd /opt/flexspeak
sudo docker compose pull backend
sudo docker compose up -d backend
```

Caddy and Watchtower don't update themselves. Every few months, run:

```sh
cd /opt/flexspeak
sudo docker compose pull
sudo docker compose up -d
```

### Going back to an earlier version

You can run the build of any earlier commit.

1. Find the commit's full SHA: on the package page (organisation, **Packages**, `flexspeak-backend`), where it is a tag, or in the repository's commit list.
2. Take a backup:

   ```sh
   sudo /opt/flexspeak/backup.sh
   ```

3. Open `.env`:

   ```sh
   sudo nano /opt/flexspeak/.env
   ```

   Add this line at the end, with the SHA in place of `<commit sha>`:

   ```
   BACKEND_IMAGE=ghcr.io/zirkumflex-group/flexspeak-backend:<commit sha>
   ```

4. Apply it:

   ```sh
   cd /opt/flexspeak
   sudo docker compose up -d backend
   ```

The server stays on that version. To follow new versions again, delete the `BACKEND_IMAGE` line and run `sudo docker compose up -d backend` again.

A newer version may have changed the database in a way the older one doesn't understand. If the older version doesn't start, [restore](#restoring-a-backup) a backup taken before the newer version first ran; what was saved since is then lost.

## 8. Backups

All accounts, collections and settings are in one database file in the Docker volume `flexspeak_backend-data`. Without backups, losing the disk loses everything.

`backup.sh` asks the running server for a consistent copy and saves it as a dated file, such as `backups/flexspeak-2026-11-12-031500.sqlite`. It deletes copies older than 14 days. Don't copy the database file directly while the server runs: that copy can be broken.

### Taking a backup by hand

```sh
sudo /opt/flexspeak/backup.sh
```

It prints where it saved the copy. For another folder: `sudo /opt/flexspeak/backup.sh /path/to/folder`. To keep copies longer than 14 days: `sudo KEEP_DAYS=30 /opt/flexspeak/backup.sh`.

### Every night, automatically

1. Open the administrator's scheduled tasks. If it asks for an editor, choose `nano`:

   ```sh
   sudo crontab -e
   ```

2. Add this line at the end. It takes a backup every night at 03:15, machine time, and writes a log:

   ```
   15 3 * * * /opt/flexspeak/backup.sh >> /opt/flexspeak/backup.log 2>&1
   ```

3. Save and leave (in nano: Ctrl+O, Enter, Ctrl+X).

4. Check the next day that it worked:

   ```sh
   sudo tail /opt/flexspeak/backup.log
   sudo ls -l /opt/flexspeak/backups
   ```

Copy the `backups` folder to another place regularly, for example with your provider's snapshots or `scp`: backups on the same machine are lost with it. The copies hold every account's email address, so keep them private.

### Restoring a backup

This replaces everything on the server. Whatever happened after the backup is lost.

1. See which copies you have:

   ```sh
   cd /opt/flexspeak
   sudo ls backups
   ```

2. Stop the server:

   ```sh
   sudo docker compose stop backend
   ```

3. Put the copy in place. Replace `flexspeak-2026-11-12-031500.sqlite` with the file you chose; a copy named `monster-…`, from before the rename, works the same. This removes the database's working files and gives the copy to the server's user:

   ```sh
   sudo docker compose run --rm --no-deps --user root -v "$PWD/backups:/backups:ro" backend \
     sh -c "rm -f /data/flexspeak.sqlite-wal /data/flexspeak.sqlite-shm && cp /backups/flexspeak-2026-11-12-031500.sqlite /data/flexspeak.sqlite && chown backend:backend /data/flexspeak.sqlite"
   ```

4. Start the server again and check it:

   ```sh
   sudo docker compose up -d backend
   curl -i https://collection.example.com/health
   ```

## 9. What the server stores about people

For each account:

- the email address, which no other user sees, and a username, which they do. It is `User` and a number until the person picks one
- passkeys: their public key and when they were made and last used. The private part never leaves the person's device
- linked TeamSpeak identities: their ID and public key, never a private key
- the person's collection
- usage data, if the person has it switched on: for each day, totals such as time in calls by the hour, and with whom and in which channels, by name and TeamSpeak ID. The people named may not use Flexspeak. Only the account's owner can fetch it, and they can delete it in the app
- the app's settings, which the server never looks inside
- sessions and sign-in codes, only as hashes that can't be read back. They run out after 30 days and 10 minutes

If you turn on saved channel chat (the `TEAMSPEAK_WEBQUERY_*` settings in `.env`; see [`README.md`](README.md#saved-channel-chat)), it also keeps what is said in your TeamSpeak server's channels: the text, when, and the writer's name and ID, including people who don't use Flexspeak. Lines are kept 30 days, at most 500 per channel. Backups keep their copies for as long as the backups are kept.

Not tied to any account:

- reports of crashes and problems from people's apps, kept 90 days: the app's version, the operating system, processor and memory size, and what failed where in the code, under a random number for each computer
- for rate limits (for example, at most 5 sign-in codes per address per hour), records naming an email address or an IP address, kept about an hour

To read the reports of the last 7 days:

```sh
cd /opt/flexspeak
sudo docker compose exec backend flexspeak-backend reports 7
```

The server's log lists each request's method, path and result, never settings, codes or session tokens. Caddy, as set up here, keeps no access log.

### Deleting someone's data on request

People can delete their account in Flexspeak. If someone asks you instead, run this with their email address; the server keeps running:

```sh
cd /opt/flexspeak
sudo docker compose exec backend flexspeak-backend delete-account person@example.com
```

It answers `deleted the account of ... and everything in it`, or `there is no account with the address ...`. It removes the account, the collection, the usage data, the settings, the passkeys, the linked identities, the sessions and the saved chat lines those identities wrote.

Backups from before still contain the account until they are deleted after 14 days (or whatever `KEEP_DAYS` is). Tell the person so, or delete older backups by hand.

## 10. Troubleshooting

Read the logs first:

```sh
cd /opt/flexspeak
sudo docker compose logs --tail 100 backend
sudo docker compose logs --tail 100 caddy
sudo docker compose logs --tail 100 watchtower
```

### The server doesn't start

Run `sudo docker compose up -d` again and read the message. "Set DOMAIN in .env" (or another name) means that value is missing from `.env`. Otherwise, the server's log says why on a line starting with `not starting:`.

### The HTTPS certificate isn't issued

Caddy's log mentions `certificate` or `acme` with an error. Check in this order:

1. `nslookup collection.example.com` shows the machine's IP address.
2. Ports 80 and 443 are open, in the provider's firewall and on the machine, and only Docker uses them: `sudo ss -tlnp | grep -E ':(80|443) '`.
3. `DOMAIN` in `.env` is exactly the name, without `https://` and without a slash.

Then restart Caddy with `sudo docker compose restart caddy`. After many tries, the certificate authority may make you wait up to an hour.

### Sign-in emails don't arrive

1. Ask the person to look in their spam folder.
2. Look for the email in Resend's dashboard (**Emails** or **Logs**). If it was delivered, the problem is on the receiving side. If it bounced, Resend says why.
3. If it isn't listed, look in the server's log for `sign-in code not sent`. Common causes: a wrong or deleted API key, a `MAIL_FROM` address outside the verified domain, a domain that isn't verified, or Resend's daily limit.
4. After changing `.env`, apply it with `sudo docker compose up -d backend`.

The server sends one address at most one code a minute and 5 an hour.

### Passkeys stop working after the address changed

Passkeys are tied to the server's name (`DOMAIN`) and can't be moved to a new one, so keep the name. If it has to change, everyone signs in with an emailed code; accounts and collections are kept.

### "permission denied" or "unable to open database file" in the server's log

The server runs as user ID 10001, not as root, and must be able to write to `/data`. The volume in this setup is right by itself. The problem appears when `/data` is a folder of the machine that root owns. Go back to the named volume, or give the folder to that user:

```sh
sudo chown -R 10001:10001 /path/to/the/folder
```

## 11. Moving a server from before the rename

The backend used to be called the Monster server: compose project `flexspeak-monster`, service `monster`, volumes `flexspeak-monster_monster-data`, `…_caddy-data` and `…_caddy-config`, and the image `ghcr.io/zirkumflex-group/flexspeak-monster`, which gets no new versions. `migrate.sh` moves it to the current names once. Accounts, collections, settings and the HTTPS certificate come along, and the old volumes stay untouched until you remove them.

1. Make sure the machine can download the new image, `flexspeak-backend` (section 5). It is a new package on GitHub with a visibility of its own.
2. Take a backup:

   ```sh
   sudo /opt/flexspeak-monster/backup.sh
   ```

3. Replace the setup's files with the new ones. `.env` stays as it is:

   ```sh
   cd /opt/flexspeak-monster
   base=https://raw.githubusercontent.com/zirkumflex-group/flexspeak/main/packages/backend/deploy
   for file in compose.yaml Caddyfile backup.sh migrate.sh .env.example; do
     sudo curl -fsSL -o "$file" "$base/$file"
   done
   sudo chmod +x backup.sh migrate.sh
   ```

4. If `.env` has a `MONSTER_IMAGE` line, delete it.
5. Run the move. It stops the old server, copies its volumes to the new names and starts the new one, which renames its database file:

   ```sh
   sudo ./migrate.sh
   ```

6. Check the server as in section 4, steps 8 and 9, and that the app still signs in and shows your collection.
7. Then remove the old volumes:

   ```sh
   sudo docker volume rm flexspeak-monster_monster-data flexspeak-monster_caddy-data flexspeak-monster_caddy-config
   ```

The folder can keep its old name, and your nightly backup line in cron keeps working. In this guide's commands, use `/opt/flexspeak-monster` instead of `/opt/flexspeak`. New backups are named `flexspeak-….sqlite`; `backup.sh` cleans up old `monster-….sqlite` copies too.

To go back before step 7: `sudo docker compose down`, put the old files back, and `sudo docker compose up -d`. The old server runs on its untouched volume, without anything saved since the move.

## Hosting on Railway instead

Railway (railway.com) builds and runs the server for you. You need no machine, Caddy or Watchtower: it provides HTTPS and redeploys on every push to `main`. It costs money depending on use. Check its current documentation where a step looks different.

1. Create a Railway project and add a service from the GitHub repository `zirkumflex-group/flexspeak`.
2. Set the Dockerfile path to `packages/backend/Dockerfile`. The build must use the repository's root folder, not `packages/backend/`, because it needs a shared folder outside it.
3. Add a volume, mounted at `/data`.
4. Set **watch paths** so that only server changes cause a deploy: `packages/backend/**` and `packages/api/**`.
5. Give the service a domain: Railway's own, or yours with the DNS record Railway shows. Decide once: passkeys are tied to the name.
6. Set the variables:
   - `PUBLIC_URL`: `https://` followed by that domain, such as `https://collection.example.com`
   - `RESEND_API_KEY` and `MAIL_FROM`, as in section 3
   - not `PORT`. The server listens on the port in `PORT`, or `8787` if there is none. Make sure Railway's networking settings send traffic to that port
7. If the volume is owned by root, the server can't write to it. Then set `RAILWAY_RUN_UID=0` to run it as root.
8. Deploy, and check `https://<your domain>/health` as in section 4, step 9.

Railway doesn't use the image GitHub publishes, and `backup.sh` doesn't apply there. Use Railway's volume backups, if your plan includes them.
