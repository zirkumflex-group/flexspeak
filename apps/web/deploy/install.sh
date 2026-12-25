#!/bin/sh
# Installs or updates Flexspeak's website on the Beelink. Build it first, as yourself (not root),
# then install, from apps/web:
#   pnpm install --frozen-lockfile && pnpm build && sudo sh deploy/install.sh
# Safe to run again. The name and the backend's SITE_URL are set up once, before the first time;
# see README.md.
set -eu
cd "$(dirname "$0")/.."

for page in index.html 404.html stats/index.html admin/index.html; do
    if [ ! -s "dist/$page" ]; then
        echo "No dist/$page: run 'pnpm build' first (as yourself, not root)." >&2
        exit 1
    fi
done
if [ -n "$(find src public astro.config.mjs pnpm-lock.yaml -newer dist/index.html | head -n 1)" ]; then
    echo "dist is older than the source: run 'pnpm build' again." >&2
    exit 1
fi

stamp=$(date -u +%Y%m%dT%H%M%SZ)
home=/srv/flexspeak-web
install -d -o root -g root -m 755 "$home" "$home/builds"
cp -R dist "$home/builds/$stamp"
chmod -R u=rwX,go=rX "$home/builds/$stamp"
# One rename, so a visitor gets the old site or the new one, whole.
ln -s "builds/$stamp" "$home/.site.new"
mv -T "$home/.site.new" "$home/site"
install -o root -g root -m 644 deploy/README.md "$home/OPERATIONS.md"
# The newest five stay, to go back to.
ls -1 "$home/builds" | sort | head -n -5 | while read -r old; do rm -rf "$home/builds/$old"; done

site=/etc/caddy/sites-enabled/flexspeak-web.caddy
if cmp -s deploy/flexspeak-web.caddy "$site"; then
    echo "Installed $home/builds/$stamp."
    exit 0
fi
backup=/srv/backups/host-updates/flexspeak-web-install-$stamp
install -d -m 700 "$backup"
if [ -e "$site" ]; then cp -p "$site" "$backup/"; fi
install -o root -g root -m 644 deploy/flexspeak-web.caddy "$site"
if ! caddy validate --config /etc/caddy/Caddyfile --adapter caddyfile >/dev/null 2>&1; then
    echo "Caddy rejects the configuration; restoring the previous site file." >&2
    if [ -e "$backup/flexspeak-web.caddy" ]; then
        cp -p "$backup/flexspeak-web.caddy" "$site"
    else
        rm -f "$site"
    fi
    caddy validate --config /etc/caddy/Caddyfile --adapter caddyfile
    exit 1
fi
systemctl reload caddy
echo "Installed $home/builds/$stamp and its Caddy site. Previous site file, if any: $backup"
