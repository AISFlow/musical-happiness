#!/bin/sh
# Backs up the installation of docker/compose.yaml: its database (pg_dump's custom
# format), its files when they are kept in the volume (not those in S3: the bucket is
# the operator's to back up), and copies of its .env and compose files, into a folder
# of their own under --dir that only its owner can read. With --offsite, then copies
# them elsewhere with offsite.sh: with the files in S3 the bucket's first (`files`),
# then the folder (`backup`, without its env unless --offsite-env). Then removes this
# project's backups older than --keep-days. compose.yaml's header says more.
#
#   docker/backup.sh [-p project] [-f compose.yaml]... [--env-file .env]
#                    [--profile name]... [--dir folder] [--keep-days 14]
#                    [--offsite [--offsite-env] [--offsite-config rclone.conf]]
set -eu
script=backup
here=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)
# shellcheck source=docker/ops.sh
. "$here/ops.sh"

offsite=no
offsite_env=no
offsite_config=""
while [ $# -gt 0 ]; do
    shared_option "$@"
    if [ "$shift_by" -eq 0 ]; then
        case $1 in
        --offsite) offsite=yes ;;
        --offsite-env) offsite_env=yes ;;
        --offsite-config)
            offsite_config=${2:?$1 needs a value}
            shift_by=2
            ;;
        *) fail "unknown option $1" ;;
        esac
        [ "$shift_by" -gt 0 ] || shift_by=1
    fi
    shift "$shift_by"
done
if [ "$offsite" = no ]; then
    [ "$offsite_env" = no ] && [ -z "$offsite_config" ] || fail "--offsite-env and --offsite-config are for --offsite"
fi
check_shared_options
# Refuse a shell-overridden FVOCI_SECRET_KEY that differs from $env_file so the copied
# backup env never mismatches the active sealing key (compared only, never printed).
if [ -n "${FVOCI_SECRET_KEY+x}" ]; then
    effective_key=$(secret_key_from "$env_file") ||
        fail "compose cannot read FVOCI_SECRET_KEY from $env_file. Nothing was changed"
    file_key=$(
        unset FVOCI_SECRET_KEY
        secret_key_from "$env_file"
    ) || fail "compose cannot read FVOCI_SECRET_KEY from $env_file. Nothing was changed"
    key_mismatch=no
    [ "$effective_key" = "$file_key" ] || key_mismatch=yes
    unset effective_key file_key
    [ "$key_mismatch" = no ] ||
        fail "shell environment overrides FVOCI_SECRET_KEY with a value that differs from $env_file: backup's env copy would not match the active key (unset FVOCI_SECRET_KEY or update $env_file first). Nothing was changed"
fi
if [ "$offsite" = yes ]; then
    # Before anything is made: offsite.sh is given the same.
    [ -n "$offsite_config" ] || offsite_config=${FVOCI_OFFSITE_CONFIG:-${HOME:-.}/.config/fvoci/offsite.conf}
    check_offsite_config "$offsite_config"
fi
# Whenever fvoci is running, hash its live sealing key inside the container (using
# entrypoint.sh's exact normalization: strip \r and trailing \n, never printing key bytes)
# and verify it matches $env_file (with shell FVOCI_SECRET_KEY unset). Catches editing
# $env_file (or editing both shell and $env_file) without recreating the running container.
live_secret_key_sha256() {
    compose exec -T fvoci sh -eu <<'SH'
file=${FVOCI_SECRET_KEY_FILE:-/run/secrets/fvoci_secret_key}
if [ -n "${FVOCI_SECRET_KEY:-}" ]; then
    if perl -MDigest::SHA=sha256_hex -e 1 2>/dev/null; then
        perl -MDigest::SHA=sha256_hex -e 'print sha256_hex($ENV{FVOCI_SECRET_KEY}), "\n"'
    elif command -v sha256sum >/dev/null 2>&1; then
        perl -e 'print $ENV{FVOCI_SECRET_KEY}' | sha256sum | cut -d' ' -f1
    else
        perl -e 'print $ENV{FVOCI_SECRET_KEY}' | shasum -a 256 | cut -d' ' -f1
    fi
    exit 0
fi
[ -r "$file" ] || exit 2
if perl -MDigest::SHA=sha256_hex -e 1 2>/dev/null; then
    perl -MDigest::SHA=sha256_hex -e '
        my $f = shift;
        open my $fh, "<", $f or exit 2;
        local $/;
        my $v = <$fh>;
        close $fh;
        $v =~ s/\r//g;
        $v =~ s/\n+\z//;
        print sha256_hex($v), "\n";
    ' "$file"
elif command -v sha256sum >/dev/null 2>&1; then
    perl -e '
        my $f = shift;
        open my $fh, "<", $f or exit 2;
        local $/;
        my $v = <$fh>;
        close $fh;
        $v =~ s/\r//g;
        $v =~ s/\n+\z//;
        print $v;
    ' "$file" | sha256sum | cut -d' ' -f1
else
    perl -e '
        my $f = shift;
        open my $fh, "<", $f or exit 2;
        local $/;
        my $v = <$fh>;
        close $fh;
        $v =~ s/\r//g;
        $v =~ s/\n+\z//;
        print $v;
    ' "$file" | shasum -a 256 | cut -d' ' -f1
fi
SH
}
if running fvoci; then
    live_key_hash=$(live_secret_key_sha256) ||
        fail "cannot read FVOCI_SECRET_KEY from the running fvoci container to verify it matches $env_file. Nothing was changed"
    file_key_hash=$(
        unset FVOCI_SECRET_KEY
        secret_key_sha256_from "$env_file"
    ) || fail "compose cannot read FVOCI_SECRET_KEY from $env_file. Nothing was changed"
    if [ -z "$live_key_hash" ] || [ -z "$file_key_hash" ] || [ "$live_key_hash" != "$file_key_hash" ]; then
        unset live_key_hash file_key_hash
        fail "running fvoci container uses a different FVOCI_SECRET_KEY than $env_file: backup env copy would not match the active sealing key (recreate fvoci or align $env_file first). Nothing was changed"
    fi
    unset live_key_hash file_key_hash
fi
# find would take a folder named -x or ! for a part of its expression.
case $backup_dir in
/* | ./*) ;;
*) backup_dir=./$backup_dir ;;
esac

started=$(now_ms)
storage=$(file_storage)
running postgres || fail "PostgreSQL of the project $project does not run (docker compose up -d postgres)"

umask 077
if [ -d "$backup_dir" ]; then
    # Someone else's folder keeps its mode; one that others may read is said. -H: the
    # folder a link names, not the link.
    open=$(find -H "$backup_dir" -maxdepth 0 -perm /077)
    [ -z "$open" ] || say "warning: $backup_dir may be read by others than its owner, and a backup holds every secret"
else
    mkdir -p -- "$backup_dir"
    chmod 700 -- "$backup_dir"
fi
stamp=$(date -u +%Y%m%dT%H%M%SZ)
name="$project-$stamp"
# Made under a name of its own and renamed once whole: a folder of the final name is a
# whole backup, and two backups of the same second do not share one.
work=$(mktemp -d "$backup_dir/.$name.XXXXXX")
snap_pid=""
cleanup_work() {
    exec 3>&- 2>/dev/null || true
    exec 4<&- 2>/dev/null || true
    if [ -n "$snap_pid" ]; then
        kill "$snap_pid" 2>/dev/null || true
        wait "$snap_pid" 2>/dev/null || true
        snap_pid=""
    fi
    rm -rf -- "$work"
}
trap cleanup_work EXIT
trap 'exit 129' HUP
trap 'exit 130' INT
trap 'exit 143' TERM

# The database first (capturing db.dump and files.manifest from the exact same
# PostgreSQL REPEATABLE READ snapshot via pg_export_snapshot() + pg_dump --snapshot=...),
# then the files: a file uploaded in between stays in files.tar without a DB row, whereas
# a permanent purge between pg_dump and tar can omit a DB-referenced file. Stop/quiesce
# fvoci for a strictly atomic local backup, and verify any live backup after restore via
# POST /api/v1/admin/files/reconcile (restore.sh runs this automatically before opening
# ingress). For S3 backups, offsite.sh verifies every path in files.manifest is present
# in offsite:files before publishing offsite:backups/$name/made.
mkfifo "$work/.snap.in" "$work/.snap.out"
compose exec -T postgres psql --username=postgres --dbname=fvoci --no-psqlrc \
    --quiet --no-align --tuples-only --set ON_ERROR_STOP=1 \
    <"$work/.snap.in" >"$work/.snap.out" &
snap_pid=$!
exec 3>"$work/.snap.in"
exec 4<"$work/.snap.out"
cat >&3 <<'SQL'
BEGIN TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY;
SET LOCAL idle_in_transaction_session_timeout = 0;
SELECT pg_export_snapshot();
SQL
if ! IFS= read -r snapshot_id <&4; then
    fail "PostgreSQL did not export a snapshot for pg_dump"
fi
case $snapshot_id in
'' | *[!0-9A-Za-z-]*)
    fail "PostgreSQL returned an unexpected snapshot identifier"
    ;;
esac
compose exec -T postgres pg_dump --username=postgres --dbname=fvoci \
    --format=custom --snapshot="$snapshot_id" >"$work/db.dump"
# Query the exact 4 recorded-path sources from crates/store/src/files.rs::recorded_paths_after
# inside the same REPEATABLE READ snapshot transaction.
cat >&3 <<'SQL'
SELECT path FROM (
    SELECT path FROM public.files
        WHERE NOT (blob_id IS NOT NULL AND size = 0)
    UNION
    SELECT f->>'path' AS path
        FROM public.deleted_containers AS d, jsonb_array_elements(d.files) AS f
        WHERE f->>'path' IS NOT NULL AND f->>'path' <> ''
    UNION
    SELECT path FROM public.file_versions
        WHERE NOT (blob_id IS NOT NULL AND size = 0)
    UNION
    SELECT ('blobs/' || blob_id::text) AS path
        FROM public.blobs
        WHERE ref_count > 0 AND size > 0
) AS recorded
ORDER BY path COLLATE "C";
COMMIT;
\q
SQL
exec 3>&-
cat <&4 >"$work/files.manifest.raw"
exec 4<&-
if ! wait "$snap_pid"; then
    snap_pid=""
    fail "PostgreSQL failed while capturing files.manifest from the backup snapshot"
fi
snap_pid=""
LC_ALL=C sort -u "$work/files.manifest.raw" >"$work/files.manifest"
rm -f -- "$work/files.manifest.raw" "$work/.snap.in" "$work/.snap.out"
if [ "$storage" = local ]; then
    # GNU tar exits 1 when a file changed or vanished while reading (concurrent upload or
    # purge) and >1 on a fatal archive error. Warn loudly on 1 so the operator knows a
    # concurrent purge may have left a DB-referenced file missing from files.tar, and
    # fail cleanly on >1.
    # shellcheck disable=SC2016 # the container's shell expands it.
    set -- -c 'tar "$@"; status=$?
        if [ "$status" -eq 1 ]; then
            echo "backup: warning: a file changed or vanished while archiving after pg_dump; a concurrent purge may have left a DB-referenced file missing from files.tar (quiesce writes for an atomic local backup, or verify with POST /api/v1/admin/files/reconcile after restore)" >&2
            exit 0
        fi
        exit "$status"' tar --create --file=- --directory=/data \
        --warning=no-file-changed --warning=no-file-removed \
        --exclude=files/.tmp --exclude=files/.fvoci-ready files
    if running fvoci; then
        compose exec -T fvoci sh "$@" >"$work/files.tar"
    else
        # The volume through fvoci's image and user, as it is here: nothing is pulled
        # or built.
        compose run --rm --no-deps -T --pull never --entrypoint sh fvoci "$@" >"$work/files.tar"
    fi
    files_said="its files"
else
    files_said="no files: they are in S3, whose bucket is yours to back up"
fi
# What it was made with; the .env holds every secret, as the folder's mode says.
cp -- "$env_file" "$work/env"
n=0
set -f
old_ifs=$IFS
IFS=:
for file in $COMPOSE_FILE; do
    n=$((n + 1))
    cp -- "$file" "$work/compose-$n-$(basename -- "$file")"
done
IFS=$old_ifs
set +f
commit=unknown
if running fvoci; then
    ping=$(fvoci_request http GET /api/v1/ping) || ping=""
    commit=$(printf '%s' "$ping" | sed -n 's/.*"commit":"\([^"]*\)".*/\1/p')
    commit=${commit:-unknown}
fi
{
    echo "project=$project"
    echo "made=$stamp"
    echo "file_storage=$storage"
    echo "schema=$(schema_version)"
    echo "commit=$commit"
} >"$work/made"
chmod 600 -- "$work"/*
chmod 700 -- "$work"
# -T: never into a folder of that name made meanwhile.
mv -T -- "$work" "$backup_dir/$name" || fail "$backup_dir/$name is there already"
trap - EXIT

size=$(du -sk -- "$backup_dir/$name" | cut -f1)
say "made $backup_dir/$name (${size} KiB: the database, $files_said) in $(seconds $(($(now_ms) - started)))"

# The bucket right after the dump, so that the files it names are copied before fvoci
# removes those deleted for good meanwhile (within the hour); the old ones are kept.
# Never publish offsite:backups/$name/made if copying S3 files failed.
offsite_status=0
if [ "$offsite" = yes ]; then
    set -- -p "$project" --env-file "$env_file" --config "$offsite_config"
    if [ "$storage" = s3 ]; then
        "$here/offsite.sh" "$@" files || offsite_status=1
    fi
    if [ "$offsite_status" -eq 0 ]; then
        [ "$offsite_env" = no ] || set -- "$@" --with-env
        "$here/offsite.sh" "$@" backup "$backup_dir/$name" || offsite_status=1
    else
        say "skipping offsite backup upload for $backup_dir/$name because copying S3 files failed; the local backup is kept for retry" >&2
    fi
fi

if [ "$keep_days" -gt 0 ]; then
    # This project's backups, and what a backup that was killed left, and nothing else.
    stamp_glob="[0-9][0-9][0-9][0-9][0-9][0-9][0-9][0-9]T[0-9][0-9][0-9][0-9][0-9][0-9]Z"
    # -H: into the folder a link names. find hands the names over itself: a name may
    # hold any byte, a line end too.
    # shellcheck disable=SC2016 # the inner shell's.
    find -H "$backup_dir" -mindepth 1 -maxdepth 1 -type d \
        \( -name "$project-$stamp_glob" -o -name ".$project-$stamp_glob.*" \) \
        -mmin +$((keep_days * 1440)) -exec sh -c '
            days=$1
            shift
            status=0
            for gone; do
                if rm -rf -- "$gone"; then
                    printf "%s: removed %s, older than %s days\n" "$0" "$gone" "$days"
                else
                    status=1
                fi
            done
            exit "$status"' "$script" "$keep_days" {} +
fi
[ "$offsite_status" -eq 0 ] ||
    fail "$backup_dir/$name is made, but it, or the bucket, was not all copied offsite (above)"
