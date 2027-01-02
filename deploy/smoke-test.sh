#!/usr/bin/env bash
# Runs the production stack (docker-compose.prod.yml, nginx.conf.template, backup.sh) as a server would, with
# throwaway secrets, a self-signed certificate and its own volumes, then checks what only the whole stack shows:
#   1. everything starts in order and becomes healthy (migrate, then API and worker, web, nginx);
#   2. nginx serves the web app over https and passes /webhooks/ to the API;
#   3. after the API container is made again (new address, as on an upgrade), nginx still finds it, no 502;
#   4. a backup is made, then restored over the running database, and everything comes back.
# Everything is removed at the end, volumes included. Nothing of a real deploy/.env, certs/ or backups/ is used.
#
#   deploy/smoke-test.sh                      images built with the stack (slow: Rust in release)
#   TAG=<tag> deploy/smoke-test.sh            images already there (mtm-api:<tag>, mtm-worker:<tag>, mtm-web:<tag>)
#   IMAGE_PREFIX=ghcr.io/<owner>/ TAG=<commit> deploy/smoke-test.sh   images CI pushed
# SMOKE_PORT (default 18443): the https port on 127.0.0.1, so that it does not clash with a server on 443.
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
port="${SMOKE_PORT:-18443}"
work="$(mktemp -d)"
# Docker on Windows (Git Bash) wants C:/... in a compose file.
host_path() { if command -v cygpath >/dev/null; then cygpath -m "$1"; else echo "$1"; fi; }
mkdir -p "$work/certs" "$work/backups"
chmod 777 "$work/backups"

secret() { head -c 18 /dev/urandom | od -An -tx1 | tr -d ' \n'; }
# The two passwords end in what `openssl rand -base64` gives and a URL cannot hold (/ + =), and @ and :, so a
# password put back into DATABASE_URL or REDIS_URL fails here.
cat >"$work/.env" <<EOF
DOMAIN=localhost
POSTGRES_PASSWORD=$(secret)/+=@:x
REDIS_PASSWORD=$(secret)/+=@:x
S3_ACCESS_KEY_ID=smoke$(secret | head -c 8)
S3_SECRET_ACCESS_KEY=$(secret)
CHANNEL_SECRET_KEY=$(head -c 32 /dev/urandom | base64)
CHANNELS=smoke-oa
TAG=${TAG:-smoke}
IMAGE_PREFIX=${IMAGE_PREFIX:-}
STICKERS=false
EOF

# Its own certificate, backups and port; never those of a server in the same folder.
cat >"$work/override.yml" <<EOF
services:
  nginx:
    ports: !override ["127.0.0.1:${port}:443"]
    volumes: !override
      - $(host_path "$here/nginx.conf.template"):/etc/nginx/templates/default.conf.template:ro
      - $(host_path "$work/certs"):/etc/nginx/certs:ro
  backup:
    volumes: !override
      - $(host_path "$here/backup.sh"):/backup.sh:ro
      - $(host_path "$work/backups"):/backups
EOF

# Made readable inside the container: on Linux the files belong to its root, and the host's user cannot chmod them.
MSYS_NO_PATHCONV=1 docker run --rm -v "$(host_path "$work/certs"):/c" --entrypoint sh alpine/openssl -c \
    'openssl req -x509 -newkey rsa:2048 -nodes -keyout /c/privkey.pem -out /c/fullchain.pem -days 1 -subj /CN=localhost \
     >/dev/null 2>&1 && chmod 644 /c/privkey.pem /c/fullchain.pem'

dc() {
    MSYS_NO_PATHCONV=1 docker compose -p mtmpage-smoke -f "$(host_path "$here/docker-compose.prod.yml")" \
        -f "$(host_path "$work/override.yml")" --env-file "$(host_path "$work/.env")" "$@"
}
done_ok=false
finish() {
    if [ "$done_ok" != true ]; then
        echo "--- smoke test FAILED; last logs:" >&2
        dc ps -a >&2 || true
        dc logs --tail 40 >&2 || true
    fi
    dc down -v --remove-orphans >/dev/null 2>&1 || true
    rm -rf "$work"
}
trap finish EXIT

step() { echo "--- $*"; }
status() { curl -sk -o /dev/null -w '%{http_code}' --max-time 10 "$@"; }
# The API answered (any answer of its own), not nginx failing to reach it (502, 504) or nothing at all.
api_reached() {
    code=$(status -X POST "https://localhost:$port/webhooks/zalo_oa" -H 'content-type: application/json' -d '{}')
    case "$code" in 2?? | 4??) echo "    /webhooks/zalo_oa: $code (from the API)" ;; *) echo "    /webhooks/zalo_oa: $code" >&2; return 1 ;; esac
}
web_reached() {
    code=$(status "https://localhost:$port/login")
    [ "$code" = 200 ] || { echo "    /login: $code" >&2; return 1; }
    echo "    /login: 200"
}

step "start (build: ${TAG:+no, tag $TAG})"
if [ -n "${TAG:-}" ]; then
    dc up -d --no-build --wait --wait-timeout 300
else
    dc up -d --build --wait --wait-timeout 1800
fi

step "https: web app and webhooks"
web_reached
api_reached

step "API made again: nginx finds its new address"
before=$(dc ps -q api | xargs docker inspect -f '{{range .NetworkSettings.Networks}}{{.IPAddress}}{{end}}')
# Something else takes the old address first, as happens when containers come and go on a server (Docker gives
# the lowest free address, so without this the new API would often get the old one back).
dc rm -sf api >/dev/null
dc run -d --rm --no-deps --entrypoint sleep migrate 300 >/dev/null
dc up -d --no-build --no-deps --wait --wait-timeout 120 api
after=$(dc ps -q api | xargs docker inspect -f '{{range .NetworkSettings.Networks}}{{.IPAddress}}{{end}}')
echo "    API address $before -> $after"
sleep 11 # past nginx's resolver cache (valid=10s)
api_reached

step "backup, then restore it over the running database"
dc exec -T backup /bin/sh /backup.sh now
file=$(dc exec -T backup sh -c 'ls -1t /backups/mtmpage-*.dump | head -1' | tr -d '\r')
dc stop api worker monitor
dc exec -T backup /bin/sh /backup.sh restore "$(basename "$file")" --yes
dc up -d --no-build --wait --wait-timeout 300
web_reached
api_reached

done_ok=true
step "smoke test passed"
