#!/bin/sh
# Backups of the database, run by the `backup` service of deploy/docker-compose.prod.yml (deploy/README.md).
#   backup.sh                  every day at BACKUP_TIME_UTC: a backup, then only the newest BACKUP_KEEP are kept
#   backup.sh now              one backup at once
#   backup.sh list             the backups there are
#   backup.sh restore FILE --yes   replace the whole database with FILE (stop the API and the worker first); the
#                              database before is kept as mtmpage_before_<time> until dropped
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
    # Into a new database first, whole or not at all: a damaged file or a full disk halfway leaves the database
    # in use as it was. Only then the names are swapped, and the old one is kept under another name.
    new="${PGDATABASE}_restoring"
    old="${PGDATABASE}_before_$(date -u +%Y%m%d_%H%M%S)"
    sql() { psql -X -q -v ON_ERROR_STOP=1 -d postgres -c "$1"; }
    log "restoring $(basename "$file") into $new"
    dropdb --if-exists --force --maintenance-db=postgres "$new"
    createdb --maintenance-db=postgres "$new"
    if ! pg_restore --no-owner --exit-on-error --single-transaction -d "$new" "$file"; then
        dropdb --force --maintenance-db=postgres "$new"
        log "ERROR: restore failed; $PGDATABASE was not touched"
        exit 1
    fi
    # No one may come back between the last connection ended and the rename. Whatever happens next, the database
    # in use must not stay closed: a failed swap opens it again, so the service is as it was.
    sql "ALTER DATABASE \"$PGDATABASE\" WITH ALLOW_CONNECTIONS false"
    trap 'sql "ALTER DATABASE \"$PGDATABASE\" WITH ALLOW_CONNECTIONS true" || true; log "ERROR: names not swapped; $PGDATABASE is open again as it was, the restored copy is $new"' EXIT
    swapped=false
    for attempt in 1 2 3 4 5; do
        sql "SELECT pg_terminate_backend(pid) FROM pg_stat_activity WHERE datname = '$PGDATABASE' AND pid <> pg_backend_pid()" >/dev/null || true
        # pg_terminate_backend returns before the connection is gone, and the rename fails while one is still
        # closing: wait until none is left.
        for _ in 1 2 3 4 5 6 7 8 9 10; do
            [ "$(psql -X -At -d postgres -c "SELECT count(*) FROM pg_stat_activity WHERE datname = '$PGDATABASE'")" = 0 ] && break
            sleep 0.5
        done
        if sql "ALTER DATABASE \"$PGDATABASE\" RENAME TO \"$old\""; then
            swapped=true
            break
        fi
        log "still in use, trying again ($attempt/5)"
        sleep 2
    done
    [ "$swapped" = true ] || exit 1
    if ! sql "ALTER DATABASE \"$new\" RENAME TO \"$PGDATABASE\""; then
        # The old one back under its name; the trap opens it again.
        sql "ALTER DATABASE \"$old\" RENAME TO \"$PGDATABASE\""
        exit 1
    fi
    trap - EXIT
    # The old one can be looked at, or renamed back, without another step.
    sql "ALTER DATABASE \"$old\" WITH ALLOW_CONNECTIONS true"
    log "restored $(basename "$file"); start api and worker again"
    log "the database before it is kept as $old (it takes disk space): once the restore is checked,"
    log "  docker compose -f deploy/docker-compose.prod.yml --env-file deploy/.env exec postgres dropdb -U mtm $old"
    ;;
*)
    echo "Use: backup.sh [schedule | now | list | restore FILE --yes]"
    exit 1
    ;;
esac
