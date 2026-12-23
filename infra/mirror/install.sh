#!/bin/sh
# Installs or updates the Flexspeak update mirror on the Beelink. Build and test first, as
# yourself (not root), then install, from this directory:
#   cargo test --locked && cargo build --release --locked && sudo ./install.sh
# Safe to run again. DNS (updates.zirkumflex.io, proxied) is set up separately; see README.md.
set -eu
cd "$(dirname "$0")"

binary=target/release/flexspeak-mirror
if [ ! -x "$binary" ]; then
    echo "No $binary: run 'cargo build --release --locked' first (as yourself, not root)." >&2
    exit 1
fi
if [ -n "$(find src Cargo.toml Cargo.lock -newer "$binary" | head -n 1)" ]; then
    echo "$binary is older than the source: run 'cargo build --release --locked' again." >&2
    exit 1
fi

stamp=$(date -u +%Y%m%dT%H%M%SZ)
backup=/srv/backups/host-updates/flexspeak-mirror-install-$stamp
install -d -m 700 "$backup"
# sync.py is the Python version this binary replaced; kept in the backup, removed below.
for f in /srv/flexspeak-updates/flexspeak-mirror /srv/flexspeak-updates/sync.py \
         /etc/systemd/system/flexspeak-mirror.service /etc/systemd/system/flexspeak-mirror.timer \
         /etc/caddy/sites-enabled/flexspeak-updates.caddy; do
    if [ -e "$f" ]; then cp -p "$f" "$backup/"; fi
done

if ! id flexspeak-mirror >/dev/null 2>&1; then
    useradd --system --no-create-home --home-dir /nonexistent --shell /usr/sbin/nologin flexspeak-mirror
fi
install -d -o root -g root -m 755 /srv/flexspeak-updates
install -d -o flexspeak-mirror -g flexspeak-mirror -m 755 /srv/flexspeak-updates/public
# Root-owned: the service runs this program but can't change it. Copied beside it and renamed
# into place, so a restart meanwhile gets the old binary or the new one, whole.
install -o root -g root -m 755 "$binary" /srv/flexspeak-updates/.flexspeak-mirror.new
mv -f /srv/flexspeak-updates/.flexspeak-mirror.new /srv/flexspeak-updates/flexspeak-mirror
rm -f /srv/flexspeak-updates/sync.py
install -o root -g root -m 644 README.md /srv/flexspeak-updates/OPERATIONS.md
# The timer ran the sync every two minutes before the service kept running by itself.
if [ -e /etc/systemd/system/flexspeak-mirror.timer ]; then
    systemctl disable --now flexspeak-mirror.timer
    rm -f /etc/systemd/system/flexspeak-mirror.timer /var/lib/flexspeak-mirror/latest.etag
fi
install -o root -g root -m 644 flexspeak-mirror.service /etc/systemd/system/
systemctl daemon-reload
systemd-analyze verify /etc/systemd/system/flexspeak-mirror.service
systemctl enable flexspeak-mirror.service
systemctl restart flexspeak-mirror.service

install -o root -g root -m 644 flexspeak-updates.caddy /etc/caddy/sites-enabled/flexspeak-updates.caddy
if ! caddy validate --config /etc/caddy/Caddyfile --adapter caddyfile >/dev/null 2>&1; then
    echo "Caddy rejects the configuration; restoring the previous site file." >&2
    if [ -e "$backup/flexspeak-updates.caddy" ]; then
        cp -p "$backup/flexspeak-updates.caddy" /etc/caddy/sites-enabled/
    else
        rm -f /etc/caddy/sites-enabled/flexspeak-updates.caddy
    fi
    caddy validate --config /etc/caddy/Caddyfile --adapter caddyfile
    exit 1
fi
systemctl reload caddy
systemctl is-active --quiet flexspeak-mirror.service || {
    echo "flexspeak-mirror.service isn't running: journalctl -u flexspeak-mirror.service" >&2
    exit 1
}
echo "Installed. Previous files: $backup"
