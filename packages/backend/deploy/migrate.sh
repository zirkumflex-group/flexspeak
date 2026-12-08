#!/bin/sh
# Moves a server set up before the backend's rename to the current names, once, keeping
# every account and collection and the HTTPS certificates.
#
#   before   project flexspeak-monster, service "monster", volumes monster-data, caddy-data,
#            caddy-config, image ghcr.io/zirkumflex-group/flexspeak-monster
#   after    project flexspeak, service "backend", volumes backend-data, caddy-data,
#            caddy-config, image ghcr.io/zirkumflex-group/flexspeak-backend
#
# First put the new compose.yaml, Caddyfile, backup.sh and this file in the server's folder,
# next to its .env (DEPLOY.md, "Moving a server from before the rename"). Then:
#
#   sudo ./migrate.sh
#
# The old server stops, its volumes are copied to the new names, and the new server starts.
# The old volumes stay untouched, so going back is possible until you remove them; the
# script prints how. The backend renames its database file (monster.sqlite) on first start.

set -eu

PATH=/usr/local/bin:/usr/bin:/bin:$PATH
cd "$(dirname "$0")"

old=flexspeak-monster
new=flexspeak

fail() {
    printf '%s\n' "$*" >&2
    exit 1
}

[ -f .env ] || fail "No .env here. Run this in the server's folder, next to its .env."
grep -q 'flexspeak-backend' compose.yaml 2>/dev/null \
    || fail "compose.yaml is still the old one. Download the new files first (DEPLOY.md)."
if grep -q '^MONSTER_IMAGE=' .env; then
    fail "Your .env holds the server at one build with MONSTER_IMAGE. Remove that line, or rename it to BACKEND_IMAGE with an image of ghcr.io/zirkumflex-group/flexspeak-backend, then run this again."
fi
docker volume inspect "${old}_monster-data" >/dev/null 2>&1 \
    || fail "There is no volume ${old}_monster-data on this machine: nothing to move."
if docker volume inspect "${new}_backend-data" >/dev/null 2>&1; then
    fail "${new}_backend-data exists already, so this server was moved before. Nothing changed."
fi

# The new image first, so a failed download leaves the old server running.
docker compose pull

echo "Stopping the old server..."
# Its containers and network go; its volumes stay (no -v).
docker compose -p "$old" down --remove-orphans

# Copies one volume to its new name, made the way compose makes its own volumes, so compose
# takes it as one of them.
copy() {
    from="${old}_$1"
    to="${new}_$2"
    docker volume inspect "$from" >/dev/null 2>&1 || return 0
    echo "Copying $from to $to..."
    docker volume create \
        --label "com.docker.compose.project=$new" \
        --label "com.docker.compose.volume=$2" \
        "$to" >/dev/null
    docker run --rm -v "$from:/from:ro" -v "$to:/to" alpine:3 cp -a /from/. /to/
}
copy monster-data backend-data
copy caddy-data caddy-data
copy caddy-config caddy-config

echo "Starting the new server..."
docker compose up -d

cat <<EOF

Moved. Check that the app signs in and shows your collection. The old volumes are still
there, untouched:

    ${old}_monster-data  ${old}_caddy-data  ${old}_caddy-config

Once all is well, remove them:

    docker volume rm ${old}_monster-data ${old}_caddy-data ${old}_caddy-config

To go back instead (anything saved since is then lost): docker compose down, put the old
files back, and docker compose up -d.
EOF
