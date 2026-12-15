#!/bin/sh
# Restores a folder that backup.sh made into an installation of docker/compose.yaml that
# has no fvoci container and whose database and files' volume are empty (new volumes):
# refuses otherwise, changing nothing. Starts PostgreSQL alone, restores the database in
# one transaction and the files, runs pending migrations (full-text search is stored in
# the database and comes back with it), verifies files in a closed-ingress loopback-only
# temporary fvoci container (no published ports, detached from edge, metrics disabled),
# tears it down, and only then opens the full stack. compose.yaml's header says more.
#
# <backup folder> is trusted input: pg_restore runs SQL as PostgreSQL's superuser,
# and tar extracts members from files.tar.
#
#   docker/restore.sh [-p project] [-f compose.yaml]... [--env-file .env]
#                     [--profile name]... [--key-not-checked] [--other-project]
#                     [--reconcile-timeout 600] <backup folder>
#   docker/restore.sh [-p project] [-f compose.yaml]... [--env-file .env]
#                     [--profile name]... [--key-not-checked]
#                     [--reconcile-timeout 600] --verify-only <backup folder>
#
# --key-not-checked: proceed when <backup>/env is absent or has no FVOCI_SECRET_KEY.
# --other-project: proceed when <backup>/made names a different compose project.
# --reconcile-timeout: seconds (60..3600, default 600) to wait for files/reconcile.
# --verify-only: verify an already-restored stopped stack behind closed ingress (after
#                checking FVOCI_SECRET_KEY against <backup>/env) and open ingress only
#                after files/reconcile succeeds.
set -eu
script=restore
here=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)
# shellcheck source=docker/ops.sh
. "$here/ops.sh"

backup=""
key_not_checked=no
other_project=no
verify_only=no
reconcile_timeout=600
while [ $# -gt 0 ]; do
    shared_option "$@"
    if [ "$shift_by" -gt 0 ]; then
        shift "$shift_by"
        continue
    fi
    case $1 in
    --key-not-checked)
        key_not_checked=yes
        shift
        ;;
    --other-project)
        other_project=yes
        shift
        ;;
    --verify-only)
        verify_only=yes
        shift
        ;;
    --reconcile-timeout)
        reconcile_timeout=${2:?$1 needs a value}
        shift 2
        ;;
    -*) fail "unknown option $1" ;;
    *)
        [ -z "$backup" ] || fail "one backup folder, not two"
        backup=$1
        shift
        ;;
    esac
done
case $reconcile_timeout in
'' | *[!0-9]* | 0* | ?????*)
    fail "--reconcile-timeout takes an integer number of seconds between 60 and 3600"
    ;;
esac
if [ "$reconcile_timeout" -lt 60 ] || [ "$reconcile_timeout" -gt 3600 ]; then
    fail "--reconcile-timeout takes an integer number of seconds between 60 and 3600"
fi
if [ "$verify_only" = yes ]; then
    [ "$other_project" = no ] ||
        fail "--other-project does not apply with --verify-only"
fi
check_shared_options

started=$(now_ms)
storage=$(file_storage)

if [ "$verify_only" = no ]; then
    [ -n "$backup" ] || fail "which backup folder? (one that backup.sh made)"
    [ -f "$backup/db.dump" ] || fail "$backup has no db.dump: not a folder backup.sh made"

    if [ -f "$backup/made" ]; then
        made_project=$(awk -v key="project=" 'index($0, key) == 1 { v = substr($0, length(key) + 1); sub(/\r$/, "", v); print v; exit }' <"$backup/made")
        made_storage=$(awk -v key="file_storage=" 'index($0, key) == 1 { v = substr($0, length(key) + 1); sub(/\r$/, "", v); print v; exit }' <"$backup/made")
        if [ -n "$made_project" ] && [ "$made_project" != "$project" ]; then
            if [ "$other_project" = yes ]; then
                say "warning: $backup was made for project $made_project, restoring into project $project (--other-project)"
            else
                fail "$backup was made for project $made_project, not $project (pass --other-project to restore into another project). Nothing was changed"
            fi
        fi
        if [ -n "$made_storage" ] && [ "$made_storage" != "$storage" ]; then
            fail "$backup was made with file_storage=$made_storage, while this installation uses file_storage=$storage. Nothing was changed"
        fi
    fi
    if [ "$storage" = local ]; then
        [ -f "$backup/files.tar" ] ||
            fail "$backup has no files.tar (its files were in S3) while this installation keeps them in its volume. Nothing was changed"
    elif [ -f "$backup/files.tar" ]; then
        say "the files of $backup/files.tar are not restored: this installation keeps its files in S3"
    fi
else
    [ -n "$backup" ] || fail "--verify-only requires the backup folder (so FVOCI_SECRET_KEY can be checked against <backup>/env)"
    [ -d "$backup" ] || fail "$backup is not a backup folder"
fi

# The key that seals the sign-in providers' secrets must be the backup's, or they do
# not open. Both are read as compose reads an .env (quotes, escapes, a $ and the
# variables it names, multiline values): the value compose gives fvoci now (the shell's
# wins over the .env's), against the backup's .env read alone (the shell's
# FVOCI_SECRET_KEY left out, which would win over it too). Compared here, printed nowhere.
current_key=$(secret_key_from "$env_file") ||
    fail "compose cannot read FVOCI_SECRET_KEY from $env_file. Nothing was changed"
backup_key=""
if [ -f "$backup/env" ]; then
    # What compose says of the backup's .env is not shown (it may quote a secret); a
    # warning (a $ read as a variable not set) is how compose read it then too.
    backup_key=$(
        unset FVOCI_SECRET_KEY
        secret_key_from "$backup/env"
    ) || fail "compose cannot read $backup/env (COMPOSE_FILE='$COMPOSE_FILE' docker compose --env-file '$backup/env' config -q says why, quoting it). Nothing was changed"
fi
if [ -n "$backup_key" ]; then
    [ "$backup_key" = "$current_key" ] ||
        fail "FVOCI_SECRET_KEY is not the backup's ($backup/env has it): the sign-in providers' secrets would not open. Nothing was changed"
elif [ "$key_not_checked" = yes ]; then
    say "warning: $backup/env does not say FVOCI_SECRET_KEY (--key-not-checked): the .env's must be the one the backup was made with"
else
    fail "$backup/env does not say FVOCI_SECRET_KEY (pass --key-not-checked if you verified that this .env has the backup's FVOCI_SECRET_KEY). Nothing was changed"
fi
unset backup_key current_key

if [ "$verify_only" = no ]; then
    fvoci_containers=$(compose ps --all --quiet fvoci) || fail "compose cannot list the containers of $project"
    [ -z "$fvoci_containers" ] ||
        fail "fvoci has a container: a restore goes into an installation without one (docker compose down, and remove its volumes postgres-data and fvoci-data). Nothing was changed"
else
    if running fvoci; then
        fail "fvoci is already running: --verify-only verifies an already-restored stopped stack (stop fvoci first). Nothing was changed"
    fi
fi

has_local_s3=no
if checked_config --services | grep -qx s3; then
    has_local_s3=yes
fi

verify_override=""
verify_active=no
verify_egress_net=no
verify_cleanup_failed=no
verify_preserved_override=""
reconcile_hint=no
sh_quote() {
    printf "'%s'" "$(printf '%s' "$1" | sed "s/'/'\\\\''/g")"
}
verify_compose() {
    COMPOSE_FILE="$COMPOSE_FILE:$verify_override" docker compose --env-file "$env_file" "$@"
}
manual_cleanup_cmd() {
    _files=$COMPOSE_FILE
    if [ -n "$verify_preserved_override" ]; then
        _files="$COMPOSE_FILE:$verify_preserved_override"
    fi
    _cmd="COMPOSE_FILE=$(sh_quote "$_files") COMPOSE_PROJECT_NAME=$(sh_quote "$project")"
    if [ -n "${COMPOSE_PROFILES:-}" ]; then
        _cmd="$_cmd COMPOSE_PROFILES=$(sh_quote "$COMPOSE_PROFILES")"
    fi
    _cmd="$_cmd docker compose --env-file $(sh_quote "$env_file") rm --stop --force fvoci"
    if [ "$verify_egress_net" = yes ]; then
        _cmd="$_cmd && docker network rm $(sh_quote "${project}_restore_verify_egress")"
    fi
    if [ -n "$verify_preserved_override" ]; then
        _cmd="$_cmd && rm -f -- $(sh_quote "$verify_preserved_override")"
    fi
    printf '%s\n' "$_cmd"
    unset _files _cmd
}
verify_resume_cmd() {
    _cmd="docker/restore.sh -p $(sh_quote "$project")"
    set -f
    _old_ifs=$IFS
    IFS=:
    for _f in $COMPOSE_FILE; do
        [ -n "$_f" ] || continue
        _cmd="$_cmd -f $(sh_quote "$_f")"
    done
    IFS=,
    for _prof in ${COMPOSE_PROFILES:-}; do
        [ -n "$_prof" ] || continue
        _cmd="$_cmd --profile $(sh_quote "$_prof")"
    done
    IFS=$_old_ifs
    set +f
    _cmd="$_cmd --env-file $(sh_quote "$env_file")"
    if [ "$key_not_checked" = yes ]; then
        _cmd="$_cmd --key-not-checked"
    fi
    _cmd="$_cmd --reconcile-timeout <60..3600> --verify-only $(sh_quote "$backup")"
    printf '%s\n' "$_cmd"
    unset _cmd _old_ifs _f _prof
}
cleanup_verify() {
    verify_cleanup_failed=no
    verify_preserved_override=""
    if [ "$verify_active" = yes ]; then
        if [ -n "$verify_override" ] && [ -f "$verify_override" ]; then
            if verify_compose rm --stop --force fvoci >/dev/null 2>&1; then
                verify_active=no
            else
                verify_cleanup_failed=yes
                verify_preserved_override=$verify_override
            fi
        else
            verify_cleanup_failed=yes
        fi
    fi
    if [ "$verify_egress_net" = yes ] && [ "$verify_cleanup_failed" = no ]; then
        docker network rm "${project}_restore_verify_egress" >/dev/null 2>&1 || true
        verify_egress_net=no
    fi
    if [ -n "$verify_override" ] && [ "$verify_cleanup_failed" = no ]; then
        rm -f -- "$verify_override"
        verify_override=""
    fi
    [ "$verify_cleanup_failed" = no ]
}

# Closed-ingress temporary Compose override: clears all published host ports, detaches
# fvoci from `edge` (keeping only internal `backend`, plus an isolated egress-only
# network for external S3), binds fvoci to loopback only, and disables the metrics
# listener (which otherwise rejects 0.0.0.0:9092 under FVOCI_LISTEN_LOOPBACK_ONLY=true).
# Built and validated via `config -q` before PostgreSQL or volumes are touched.
trap 'cleanup_verify || true' EXIT
trap 'exit 129' HUP
trap 'exit 130' INT
trap 'exit 143' TERM

old_umask=$(umask)
umask 077
verify_override=$(mktemp "${TMPDIR:-/tmp}/fvoci-restore-verify.XXXXXX")
umask "$old_umask"
case $verify_override in
*:*) fail "temporary override path $verify_override contains ':' and cannot be appended to COMPOSE_FILE" ;;
esac
if [ "$storage" = s3 ] && [ "$has_local_s3" = no ]; then
    cat >"$verify_override" <<'YAML'
services:
  fvoci:
    ports: !reset []
    networks: !override
      - backend
      - restore_verify_egress
    environment:
      FVOCI_LISTEN_LOOPBACK_ONLY: "true"
      FVOCI_METRICS_ADDRESS: ""
    restart: "no"
networks:
  restore_verify_egress: {}
YAML
else
    cat >"$verify_override" <<'YAML'
services:
  fvoci:
    ports: !reset []
    networks: !override
      - backend
    environment:
      FVOCI_LISTEN_LOOPBACK_ONLY: "true"
      FVOCI_METRICS_ADDRESS: ""
    restart: "no"
YAML
fi
if ! verify_compose config -q >/dev/null 2>&1; then
    fail "docker compose does not support the closed-ingress verification override (!reset / !override requires Docker Compose v2.24+). Nothing was changed"
fi

stage="starting PostgreSQL"
said_where_it_stopped() {
    status=$?
    if [ "$verify_cleanup_failed" = no ]; then
        cleanup_verify || true
    fi
    if [ "$status" -ne 0 ]; then
        printf '%s\n' "restore: stopped while $stage." >&2
        if [ "$verify_cleanup_failed" = yes ]; then
            printf '%s\n' \
                "restore: WARNING: failed to remove the closed-ingress verification container; ingress was NOT opened." >&2
            if [ -n "$verify_preserved_override" ]; then
                printf '%s\n' \
                    "restore: the temporary override file was preserved at $verify_preserved_override." >&2
            fi
            printf '%s\n' \
                "restore: remove it manually with:" \
                "  $(manual_cleanup_cmd)" >&2
        elif [ "$reconcile_hint" = yes ]; then
            printf '%s\n' \
                "restore: the closed-ingress verification container was removed and ingress was NOT opened." >&2
        fi
        if [ "$reconcile_hint" = yes ]; then
            printf '%s\n' \
                "restore: after restoring any missing files or increasing --reconcile-timeout, resume with:" \
                "  $(verify_resume_cmd)" >&2
        fi
    fi
}
trap said_where_it_stopped EXIT

say "starting PostgreSQL alone"
compose up --detach --wait --wait-timeout 300 postgres

if [ "$verify_only" = no ]; then
    # Empty: no table, view or sequence of the database's own, no file in the volume.
    stage="looking whether the database and the volume are empty (nothing was changed)"
    relations=$(sql "SELECT count(*) FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace
        WHERE n.nspname NOT IN ('pg_catalog', 'information_schema') AND n.nspname NOT LIKE 'pg\_%'
          AND c.relkind IN ('r', 'p', 'v', 'm', 'S', 'f')")
    [ "$relations" = 0 ] ||
        fail "the database holds $relations tables and the like: a restore goes into an empty one (docker compose down, then remove the project's volume postgres-data). Nothing was changed: PostgreSQL alone was started"
    if [ "$storage" = local ]; then
        present=$(compose run --rm --no-deps -T --pull never --entrypoint find fvoci /data/files \
            -mindepth 1 -not -path '/data/files/.tmp*' -not -name .fvoci-ready -print -quit)
        [ -z "$present" ] ||
            fail "the files' volume holds files: a restore goes into an empty one (remove the project's volume fvoci-data). Nothing was changed: PostgreSQL alone was started"
    fi

    stage="setting the role fvoci (the database is still empty)"
    compose run --rm --no-deps -T roles >/dev/null
    say "restoring the database"
    # One transaction: a restore that fails leaves the database empty, to be tried again.
    stage="restoring the database (in one transaction: it is still empty)"
    compose exec -T postgres pg_restore --username=postgres --dbname=fvoci \
        --exit-on-error --single-transaction <"$backup/db.dump"
    if [ "$storage" = local ]; then
        say "restoring the files"
        stage="restoring the files: the database is restored; remove the volumes before trying again"
        compose run --rm --no-deps -T --pull never --entrypoint tar fvoci \
            --extract --no-same-owner --file=- --directory=/data -- files <"$backup/files.tar"
    fi
else
    stage="checking that the database is restored before --verify-only"
    relations=$(sql "SELECT count(*) FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace
        WHERE n.nspname NOT IN ('pg_catalog', 'information_schema') AND n.nspname NOT LIKE 'pg\_%'
          AND c.relkind IN ('r', 'p', 'v', 'm', 'S', 'f')")
    [ "$relations" != 0 ] ||
        fail "the database is empty: nothing to verify with --verify-only (run restore.sh <backup folder> first)"
    stage="setting the role fvoci"
    compose run --rm --no-deps -T roles >/dev/null
fi

say "running migrations and starting fvoci in a closed-ingress verification container"
stage="running migrations (the database and files are restored)"
compose run --rm --no-deps -T migrate
if [ "$has_local_s3" = yes ]; then
    stage="starting s3 for file verification"
    compose up --detach --no-build --no-deps --wait --wait-timeout 300 s3
fi

stage="starting closed-ingress verification fvoci container (docker compose logs fvoci)"
verify_active=yes
if [ "$storage" = s3 ] && [ "$has_local_s3" = no ]; then
    verify_egress_net=yes
fi
reconcile_hint=yes
verify_compose up --detach --no-build --no-deps --wait --wait-timeout 300 fvoci
say "schema $(schema_version), $(row_counts)"

# A comparison of the files with the records, which changes nothing, inside the
# closed-ingress container before any host port or ingress (proxy/tunnel) opens.
stage="comparing the files with the records before opening ingress (POST /api/v1/admin/files/reconcile, timeout ${reconcile_timeout}s)"
answer=$(COMPOSE_FILE="$COMPOSE_FILE:$verify_override" fvoci_request admin POST /api/v1/admin/files/reconcile "$reconcile_timeout")
case $answer in
200*) ;;
*) fail "the files were not compared with the records ($(first_line "$answer"))" ;;
esac
missing=$(printf '%s' "$answer" | sed -n 's/.*"missing":{"count":\([0-9]*\).*/\1/p')
[ -n "$missing" ] || fail "the comparison of the files answered what this script does not read: $(printf '%s' "$answer" | tail -n +2)"
if [ "$storage" = s3 ]; then where="the bucket"; else where="the volume"; fi
[ "$missing" = 0 ] ||
    fail "verification failed: $missing files the records name are not in $where (ingress was not opened)"
reconcile_hint=no
say "every file the records name is in $where"

# Tear down the closed-ingress verification container cleanly before opening normal ingress.
stage="tearing down closed-ingress verification container"
cleanup_verify ||
    fail "could not remove the closed-ingress verification container; ingress was not opened"

say "opening the full installation"
stage="opening the full installation: the database and files are verified (docker compose logs)"
compose up --detach --no-build --wait --wait-timeout 300
check_trusted_edge
trap - EXIT
if [ "$verify_only" = yes ]; then
    say "verified and opened the installation in $(seconds $(($(now_ms) - started)))"
else
    say "restored $backup in $(seconds $(($(now_ms) - started)))"
fi
