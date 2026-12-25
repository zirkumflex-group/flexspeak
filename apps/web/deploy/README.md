# The website on its server

The pages are files that the Beelink's Caddy serves itself. The backend's calls go through the same name, so a browser sees one origin and the sign-in cookie works. Nothing here updates by itself: a merge only checks the website, and someone installs it.

| What | Where |
| --- | --- |
| Public URL | `https://flexspeak.zirkumflex.io` (Cloudflare-proxied, origin-locked) |
| Files | `/srv/flexspeak-web/builds/<UTC>/`, the newest five; `/srv/flexspeak-web/site` links to the one shown |
| `/v1/*`, `/download` | Passed on to the backend on `127.0.0.1:8787` |
| Caddy | `/etc/caddy/sites-enabled/flexspeak-web.caddy` |
| DNS | A `flexspeak.zirkumflex.io` proxied, kept current by `beeroot-ddns` |
| Source | `apps/web/` in `zirkumflex-group/flexspeak` |

## Once, before the first install

In this order, because each step needs the one before.

1. **The backend.** Run a build that has the website's calls, and tell it the address: add `SITE_URL: https://flexspeak.zirkumflex.io` under `environment` in `/srv/flexspeak-monster/compose.yaml`, then `sudo /srv/flexspeak-monster/scripts/update.sh <commit>`. Without `SITE_URL` it answers none of them, and the download button would lead nowhere. To see that it worked:

   ```sh
   curl -s http://127.0.0.1:8787/v1/site/numbers
   curl -s https://collection.zirkumflex.io/.well-known/webauthn   # names the website
   ```

2. **The name.** `~/codex/cloudflare-dns upsert` for `flexspeak.zirkumflex.io` (A, proxied, the WAN IPv4). Then add the name to `records` in `/etc/beeroot-ddns.json` and in the beeroot-ddns `config.json`. Do this before anyone opens the address: a name that isn't there yet is remembered as missing for a while.

3. **Who runs the site.** Fill in `LEGAL` in `src/lib/site.ts` and read the privacy page. Until then the site has no imprint and no privacy page. The Beelink keeps Caddy's log for 30 days (`MaxRetentionSec` in journald's settings), which is `logDays`.

4. **Admins.** They need an account first, by signing in once in the app or on the website:

   ```sh
   cd /srv/flexspeak-monster
   sudo docker compose exec monster flexspeak-backend admin person@example.com
   ```

   With `off` after the address it is taken back, and without an address it lists them.

## Install or update

From a checkout of the repository on the Beelink:

```sh
cd apps/web
pnpm install --frozen-lockfile
pnpm build
sudo sh deploy/install.sh
```

`install.sh` refuses a build that is missing or older than the source. It copies the build beside the ones before it and switches the link, so a visitor gets one of them whole. If the Caddy site changed, it keeps the previous file under `/srv/backups/host-updates/flexspeak-web-install-<UTC>`, validates Caddy (and restores the old file if that fails) and reloads it.

When the website and the backend change together, update the backend first.

## Going back

```sh
ls /srv/flexspeak-web/builds
sudo ln -sfn builds/<UTC> /srv/flexspeak-web/site
```

## Turning it off

Remove the Caddy site file and reload Caddy. The app doesn't use the website, so nothing else notices.
