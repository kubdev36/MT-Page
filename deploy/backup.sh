#!/bin/sh
# Backups of the database, run by the `backup` service of deploy/docker-compose.prod.yml (deploy/README.md).
#   backup.sh                  every day at BACKUP_TIME_UTC: a backup, then only the newest BACKUP_KEEP are kept
#   backup.sh now              one backup at once
#   backup.sh list             the backups there are
#   backup.sh restore FILE --yes   replace the whole database with FILE (stop the API and the worker first)
# A backup is pg_dump's custom format (compressed), checked with pg_restore --list before it counts: a file that
# cannot be read is removed, and the error is logged. Files are readable by their owner only: they hold everything.
set -eu

DIR=/backups
KEEP="${BACKUP_KEEP:-14}"
AT="${BACKUP_TIME_UTC:-19:00}" # 02:00 in Vietnam
export PGHOST="${PGHOST:-postgres}" PGUSER="${PGUSER:-mtm}" PGDATABASE="${PGDATABASE:-mtmpage}"
umask 077

log() { echo "$(date -u +%Y-%m-%dT%H:%M:%SZ) backup: $*"; }

backup() {
    name="mtmpage-$(date -u +%Y%m%d-%H%M%S).dump"
    tmp="$DIR/.partial-$name"
    started=$(date +%s)
    if pg_dump -Fc -f "$tmp" && pg_restore --list "$tmp" >/dev/null; then
        mv "$tmp" "$DIR/$name"
        log "ok $name $(du -h "$DIR/$name" | cut -f1) in $(($(date +%s) - started))s"
    else
        rm -f "$tmp"
        log "ERROR: backup failed, nothing kept this time"
        return 1
    fi
    # Newest first; everything after the first KEEP goes.
    ls -1t "$DIR"/mtmpage-*.dump 2>/dev/null | tail -n +"$((KEEP + 1))" | while read -r old; do
        rm -f "$old"
        log "removed $(basename "$old") (keeping $KEEP)"
    done
}

# Seconds from now until the next AT (UTC), counted on the clock of the day: no date parsing needed.
until_next() {
    h=${AT%%:*}
    m=${AT##*:}
    # "09" would be read as octal: drop the leading zero.
    h=${h#0}
    m=${m#0}
    target=$((h * 3600 + m * 60))
    now=$(($(date -u +%s) % 86400))
    wait=$(((target - now + 86400) % 86400))
    [ "$wait" -eq 0 ] && wait=86400
    echo "$wait"
}

case "${1:-schedule}" in
schedule)
    case "$AT" in
    [0-2][0-9]:[0-5][0-9]) ;;
    *) log "ERROR: BACKUP_TIME_UTC must be HH:MM, got '$AT'"; exit 1 ;;
    esac
    log "every day at $AT UTC, keeping $KEEP, into $DIR"
    while true; do
        wait=$(until_next)
        log "next in $((wait / 3600))h$((wait % 3600 / 60))m"
        sleep "$wait"
        # A failed backup is logged and tried again the next day; the service keeps running.
        backup || true
    done
    ;;
now)
    backup
    ;;
list)
    ls -lt "$DIR"/mtmpage-*.dump 2>/dev/null || echo "no backups yet"
    ;;
restore)
    file="${2:-}"
    [ -n "$file" ] && [ "${3:-}" = "--yes" ] || {
        echo "Use: backup.sh restore mtmpage-YYYYMMDD-HHMMSS.dump --yes  (the database is replaced: stop api and worker first)"
        exit 1
    }
    case "$file" in /*) ;; *) file="$DIR/$file" ;; esac
    pg_restore --list "$file" >/dev/null
    log "restoring $(basename "$file"): the database $PGDATABASE is dropped and made again"
    dropdb --force --maintenance-db=postgres "$PGDATABASE"
    createdb --maintenance-db=postgres "$PGDATABASE"
    pg_restore --no-owner -d "$PGDATABASE" "$file"
    log "restored $(basename "$file"); start api and worker again"
    ;;
*)
    echo "Use: backup.sh [schedule | now | list | restore FILE --yes]"
    exit 1
    ;;
esac
