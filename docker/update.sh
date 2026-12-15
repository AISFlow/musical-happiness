#!/bin/sh
# Brings the installation of docker/compose.yaml to the version its files and .env now
# name (the new docker/ in place, FVOCI_IMAGE set): checks them before anything changes,
# pulls the images, asks the new image whether it can open the database as it is
# (`fvoci-server --migrate --check`), backs up (backup.sh), stops fvoci, starts
# everything (`up`, whose migrate brings the schema up), and checks that fvoci is ready
# and runs the commit expected. Says how long fvoci was down, and, when it fails after
# the stop, what is left and how to go back. compose.yaml's header says more.
#
#   docker/update.sh [-p project] [-f compose.yaml]... [--env-file .env]
#                    [--profile name]... [--dir folder] [--keep-days 14]
#                    [--no-pull] [--commit sha]
#
# --no-pull: the images are on this machine already (built here, or loaded).
# --commit: the commit fvoci must say it is; else the image's label says it.
set -eu
script=update
here=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)
# shellcheck source=docker/ops.sh
. "$here/ops.sh"

pull=yes
expected=""
while [ $# -gt 0 ]; do
    shared_option "$@"
    if [ "$shift_by" -gt 0 ]; then
        shift "$shift_by"
        continue
    fi
    case $1 in
    --no-pull) pull=no ;;
    --commit)
        expected=${2:?--commit needs a value}
        case $expected in
        [0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f]*) ;;
        *) fail "--commit takes a commit of 7 or more hexadecimal digits" ;;
        esac
        shift
        ;;
    *) fail "unknown option $1" ;;
    esac
    shift
done
check_shared_options

# The new files and .env, before anything changes: compose reads the variable of an
# environment secret only when it starts the service, so `config` passes a .env that
# lacks one, and `up` would stop half-way.
needed=$(printf '%s\n' "$installation" | awk '
    /^[^ ]/ { secrets = ($1 == "secrets:") }
    secrets && index($0, "    environment: ") == 1 { print $2 }')
# The variables compose sees (.env and the shell's), names only: the values are
# printed nowhere.
defined=$(compose config --environment) ||
    fail "compose cannot list the variables it sees (config --environment needs a newer compose). Nothing was changed"
defined=$(printf '%s\n' "$defined" | sed 's/=.*//')
lacking=""
for name in $needed; do
    printf '%s\n' "$defined" | grep -qx -- "$name" || lacking="$lacking $name"
done
unset defined
[ -z "$lacking" ] ||
    fail "the .env ($env_file) lacks$lacking: add the line (empty when unused; .env.example says what each is). Nothing was changed"

running fvoci || fail "fvoci does not run: start it first (docker compose up -d), or restore. Nothing was changed"
# A service that runs and that compose does not see has its profile off here: `up`
# would leave it on its old image.
seen=$(checked_config --services)
runs=$(docker ps --filter "label=com.docker.compose.project=$project" \
    --format '{{.Label "com.docker.compose.service"}}')
for service in $runs; do
    printf '%s\n' "$seen" | grep -qx -- "$service" && continue
    # Compose with the new files does not know a service they no longer have.
    names=$(docker ps --filter "label=com.docker.compose.project=$project" \
        --filter "label=com.docker.compose.service=$service" --format '{{.Names}}' |
        tr '\n' ' ')
    names=${names% }
    fail "$service runs, but compose does not see it here: its profile is off (give --profile, or COMPOSE_PROFILES in the .env), or the new files no longer have it (remove it first: docker rm --force $names). Nothing was changed"
done
# The name check_image_names took for fvoci's.
image=$fvoci_image
[ -n "$image" ] || fail "compose names no image for fvoci. Nothing was changed"
old_container=$(compose ps --quiet fvoci)
old_image=$(docker inspect --format '{{.Image}}' "$old_container")

# Resolves effective storage backend, S3 bucket, and normalized S3 key_prefix on both the
# live running fvoci container (live env + mounted config if any) and the new compose
# config (new env + mounted config if any), refusing any change without a manual file
# migration.
resolve_live_storage() {
    live_storage=local
    live_bucket=""
    live_prefix=""
    live_has_opt_mount=no
    live_has_etc_mount=no
    if command -v jq >/dev/null 2>&1; then
        live_inspect=$(docker inspect "$old_container") ||
            fail "cannot inspect the running fvoci container. Nothing was changed"
        live_targets=$(printf '%s\n' "$live_inspect" | jq -r '
            (.[0].Mounts // [])[] | (.Destination // "" | sub("/+$"; "")) |
            select(. == "/opt/fvoci/config.json" or . == "/opt/fvoci" or
                   . == "/etc/fvoci/config.json" or . == "/etc/fvoci")
        ')
    else
        live_targets=$(docker inspect --format '{{range .Mounts}}{{println .Destination}}{{end}}' "$old_container" |
            awk '{ sub(/\/+$/, ""); if ($0 == "/opt/fvoci/config.json" || $0 == "/opt/fvoci" || $0 == "/etc/fvoci/config.json" || $0 == "/etc/fvoci") print }') ||
            fail "cannot inspect the running fvoci container. Nothing was changed"
    fi
    for t in $live_targets; do
        case $t in
        /opt/fvoci | /opt/fvoci/config.json) live_has_opt_mount=yes ;;
        /etc/fvoci | /etc/fvoci/config.json) live_has_etc_mount=yes ;;
        esac
    done
    if [ "$live_has_opt_mount" = yes ] || [ "$live_has_etc_mount" = yes ]; then
        command -v jq >/dev/null 2>&1 ||
            fail "running fvoci mounts a config file, and jq is unavailable to verify effective storage settings. Nothing was changed"
        if [ "$live_has_opt_mount" = yes ]; then
            live_cfg_fields=$(docker exec "$old_container" cat /opt/fvoci/config.json 2>/dev/null |
                read_config_storage_fields -) ||
                fail "cannot read mounted /opt/fvoci/config.json inside running fvoci container to verify effective storage settings. Nothing was changed"
            parse_config_storage_fields "$live_cfg_fields" ||
                fail "running fvoci mounted /opt/fvoci/config.json has unexpected storage fields. Nothing was changed"
            [ -z "$cfg_storage" ] || live_storage=$cfg_storage
            live_bucket=$cfg_bucket
            live_prefix=$cfg_prefix
            unset live_cfg_fields
        fi
    fi
    if command -v jq >/dev/null 2>&1; then
        # shellcheck disable=SC2016 # jq variables, not the shell's.
        live_env_fields=$(printf '%s\n' "$live_inspect" | jq -r '
            (.[0].Config.Env // []) |
            map(
                (index("=")) as $eq |
                if $eq == null then empty
                else {key: .[0:$eq], value: .[$eq+1:]}
                end
            ) | from_entries |
            def chk($k):
                if has($k) then
                    (.[$k] | if test("[\r\n]") then error("multiline") else "1:" + . end)
                else "0:"
                end;
            "cfg:" + chk("FVOCI_CONFIG"),
            "storage:" + chk("FVOCI_FILE_STORAGE"),
            "bucket:" + chk("FVOCI_FILE_STORAGE_S3_BUCKET"),
            "prefix:" + chk("FVOCI_FILE_STORAGE_S3_KEY_PREFIX")
        ' 2>/dev/null) ||
            fail "running fvoci container has unreadable or multiline storage environment variables. Nothing was changed"
        unset live_inspect
        [ "$(printf '%s\n' "$live_env_fields" | wc -l)" -eq 4 ] ||
            fail "cannot parse running fvoci storage environment variables. Nothing was changed"
        _e1=$(printf '%s\n' "$live_env_fields" | sed -n '1p')
        _e2=$(printf '%s\n' "$live_env_fields" | sed -n '2p')
        _e3=$(printf '%s\n' "$live_env_fields" | sed -n '3p')
        _e4=$(printf '%s\n' "$live_env_fields" | sed -n '4p')
        unset live_env_fields
        case $_e1 in cfg:1:?*) fail "running fvoci sets FVOCI_CONFIG; cannot verify effective storage settings. Nothing was changed" ;; esac
        case $_e2 in storage:1:*) live_storage=${_e2#storage:1:} ;; esac
        case $_e3 in bucket:1:*) live_bucket=${_e3#bucket:1:} ;; esac
        case $_e4 in prefix:1:*) live_prefix=${_e4#prefix:1:} ;; esac
        unset _e1 _e2 _e3 _e4
    else
        live_env=$(docker inspect --format '{{range .Config.Env}}{{println .}}{{end}}' "$old_container") ||
            fail "cannot inspect the running fvoci container. Nothing was changed"
        live_cfg_env=$(printf '%s\n' "$live_env" | awk -F= '$1 == "FVOCI_CONFIG" { print substr($0, index($0, "=") + 1); exit }')
        [ -z "$live_cfg_env" ] ||
            fail "running fvoci sets FVOCI_CONFIG; cannot verify effective storage settings. Nothing was changed"
        if printf '%s\n' "$live_env" | grep -q '^FVOCI_FILE_STORAGE='; then
            live_storage=$(printf '%s\n' "$live_env" | awk -F= '$1 == "FVOCI_FILE_STORAGE" { print substr($0, index($0, "=") + 1); exit }')
        fi
        if printf '%s\n' "$live_env" | grep -q '^FVOCI_FILE_STORAGE_S3_BUCKET='; then
            live_bucket=$(printf '%s\n' "$live_env" | awk -F= '$1 == "FVOCI_FILE_STORAGE_S3_BUCKET" { print substr($0, index($0, "=") + 1); exit }')
        fi
        if printf '%s\n' "$live_env" | grep -q '^FVOCI_FILE_STORAGE_S3_KEY_PREFIX='; then
            live_prefix=$(printf '%s\n' "$live_env" | awk -F= '$1 == "FVOCI_FILE_STORAGE_S3_KEY_PREFIX" { print substr($0, index($0, "=") + 1); exit }')
        fi
        unset live_env live_cfg_env
    fi
    if [ "$live_storage" = s3 ]; then live_storage=s3; else live_storage=local; fi
    live_prefix=$(normalize_s3_prefix "$live_prefix")
}

resolve_new_storage() {
    new_cfg_env=$(fvoci_setting FVOCI_CONFIG)
    [ -z "$new_cfg_env" ] ||
        fail "new compose config sets FVOCI_CONFIG; cannot verify effective storage settings. Nothing was changed"
    new_storage=local
    new_bucket=""
    new_prefix=""
    new_mounts=$(fvoci_config_mounts)
    if [ -n "$new_mounts" ]; then
        tab=$(printf '\t')
        while IFS="$tab" read -r mtype msource mtarget; do
            [ -n "$mtarget" ] || continue
            if [ "$mtype" != bind ] || [ -z "$msource" ]; then
                fail "new compose config mounts $mtarget via $mtype; cannot verify effective storage settings. Nothing was changed"
            fi
            case $mtarget in
            /opt/fvoci)
                cfg_host=$msource/config.json
                ;;
            /etc/fvoci)
                cfg_host=$msource/config.json
                [ -e "$cfg_host" ] || continue
                ;;
            *) cfg_host=$msource ;;
            esac
            [ -f "$cfg_host" ] && [ -r "$cfg_host" ] ||
                fail "new compose config mounts $mtarget from $cfg_host, which cannot be read to verify effective storage settings. Nothing was changed"
            command -v jq >/dev/null 2>&1 ||
                fail "new compose config mounts $mtarget, and jq is unavailable to verify effective storage settings. Nothing was changed"
            new_cfg_fields=$(read_config_storage_fields "$cfg_host") ||
                fail "new compose config mounts $mtarget, which cannot be parsed safely to verify effective storage settings. Nothing was changed"
            parse_config_storage_fields "$new_cfg_fields" ||
                fail "new compose config mounts $mtarget with unexpected storage fields. Nothing was changed"
            unset new_cfg_fields
            case $mtarget in
            /opt/fvoci | /opt/fvoci/config.json)
                [ -z "$cfg_storage" ] || new_storage=$cfg_storage
                new_bucket=$cfg_bucket
                new_prefix=$cfg_prefix
                ;;
            esac
        done <<END
$new_mounts
END
    fi
    if fvoci_has_setting FVOCI_FILE_STORAGE; then
        new_storage=$(fvoci_setting FVOCI_FILE_STORAGE)
    fi
    if fvoci_has_setting FVOCI_FILE_STORAGE_S3_BUCKET; then
        new_bucket=$(fvoci_setting FVOCI_FILE_STORAGE_S3_BUCKET)
    fi
    if fvoci_has_setting FVOCI_FILE_STORAGE_S3_KEY_PREFIX; then
        new_prefix=$(fvoci_setting FVOCI_FILE_STORAGE_S3_KEY_PREFIX)
    fi
    if [ "$new_storage" = s3 ]; then new_storage=s3; else new_storage=local; fi
    new_prefix=$(normalize_s3_prefix "$new_prefix")
}

resolve_live_storage
resolve_new_storage
if [ "$live_storage" != "$new_storage" ]; then
    fail "fvoci is running with effective file_storage=$live_storage, while the new compose config uses file_storage=$new_storage: switching storage modes requires a manual file migration (do not run update.sh across a local <-> s3 switch). Nothing was changed"
fi
if [ "$live_storage" = s3 ]; then
    if [ "$live_bucket" != "$new_bucket" ]; then
        fail "fvoci is running with effective S3 bucket \"$live_bucket\", while the new compose config uses \"$new_bucket\": changing the S3 bucket requires a manual file migration. Nothing was changed"
    fi
    if [ "$live_prefix" != "$new_prefix" ]; then
        fail "fvoci is running with effective S3 key_prefix \"$live_prefix\", while the new compose config uses \"$new_prefix\": changing the S3 key_prefix requires a manual file migration. Nothing was changed"
    fi
fi
schema_before=$(schema_version)
rows_before=$(row_counts)

# The images first: a slow pull does not stand between the backup and the stop.
if [ "$pull" = yes ]; then
    compose pull ||
        fail "the images were not pulled (--no-pull if they are on this machine): fvoci still runs, nothing was changed"
fi
# Every image `up` will start must be here before fvoci stops.
images=$(checked_config --images)
for wanted in $images; do
    docker image inspect "$wanted" >/dev/null 2>&1 ||
        fail "the image $wanted is not on this machine: fvoci still runs, nothing was changed"
done
# The new server reads the database while the old one serves it, and changes nothing: a
# database it would refuse is found before anything stops.
checked=$(compose run --rm --no-deps -T --pull never migrate --migrate --check 2>&1) ||
    fail "the new image would not open the database (fvoci still runs, nothing was changed): $(printf '%s\n' "$checked" | tail -n 3)"
say "$(printf '%s\n' "$checked" | sed -n 's/.*\(the migration would [^"]*\).*/\1/p' | tail -n 1)"
unset checked

# The image that runs now keeps a unique name of its own: the pull may have moved
# its tag, and a second update must not overwrite the tag of the image before the first.
tag_stamp=$(date -u +%Y%m%dT%H%M%SZ)
kept_tag="fvoci-server:before-update-$project-$tag_stamp"
suffix=1
while docker image inspect "$kept_tag" >/dev/null 2>&1; do
    suffix=$((suffix + 1))
    kept_tag="fvoci-server:before-update-$project-$tag_stamp-$suffix"
done
docker tag "$old_image" "$kept_tag"

# The dump holds what was written before it began.
backed_up=$(date -u +%Y-%m-%dT%H:%M:%SZ)
backup_said=$("$here/backup.sh" -p "$project" --env-file "$env_file" --dir "$backup_dir" \
    --keep-days "$keep_days") ||
    fail "the backup failed: fvoci still runs, nothing was changed"
printf '%s\n' "$backup_said"
backup=$(printf '%s\n' "$backup_said" | sed -n 's/^backup: made \(.*\) ([0-9]* KiB: .*/\1/p')
[ -n "$backup" ] || fail "backup.sh did not say which backup it made: fvoci still runs, nothing was changed"

if [ -z "$expected" ]; then
    expected=$(docker image inspect --format \
        '{{index .Config.Labels "org.opencontainers.image.revision"}}' "$image")
fi

# From here on fvoci is down until it is ready again.
since=$(date -u +%Y-%m-%dT%H:%M:%SZ)
stopped=$(now_ms)
after_the_stop() {
    status=$?
    [ "$status" -ne 0 ] || return 0
    printf '%s\n' \
        "update: failed after fvoci was stopped ($since), before it was ready. What is left:" \
        "  - the backup $backup, made at $backed_up: what was written between it and the" \
        "    stop is not in it, and its env and compose copies are the new version's" \
        "    (going back needs the docker/ and .env that ran before)" \
        "  - the image that ran before: $old_image, tagged $kept_tag" \
        "  - the schema: $(schema_version) (it was $schema_before)" \
        "  docker compose logs migrate fvoci says why. There are no migrations down: if the" \
        "  schema moved, going back is restoring the backup into new volumes with the image" \
        "  that ran before (FVOCI_IMAGE=$kept_tag; docker compose down; remove the volumes" \
        "  postgres-data and fvoci-data; docker/restore.sh <backup>). If it did not move," \
        "  FVOCI_IMAGE=$kept_tag and docker compose up -d bring the old version back." >&2
    exit "$status"
}
trap after_the_stop EXIT
trap 'exit 129' HUP
trap 'exit 130' INT
trap 'exit 143' TERM

say "stopping fvoci, then starting $image"
compose stop fvoci
compose up --detach --no-build --wait --wait-timeout 300
ready=$(fvoci_request http GET /api/v1/ready)
case $ready in
200*) ;;
*) fail "fvoci is up but not ready ($(first_line "$ready"))" ;;
esac
down=$(($(now_ms) - stopped))
# fvoci serves people again: what goes wrong now is not undone by a restore, which
# would lose what they write.
trap - EXIT
check_trusted_edge

ping=$(fvoci_request http GET /api/v1/ping) || ping=""
commit=$(printf '%s' "$ping" | sed -n 's/.*"commit":"\([^"]*\)".*/\1/p')
logs=$(compose logs --no-color --since "$since" migrate fvoci 2>&1) || logs=""
errors=$(printf '%s\n' "$logs" | grep -cw ERROR) || errors=0
warnings=$(printf '%s\n' "$logs" | grep -cw WARN) || warnings=0
unset logs
say "fvoci was down $(seconds "$down") and is ready"
say "schema $schema_before -> $(schema_version)"
say "rows before: $rows_before; now: $(row_counts)"
say "since the stop fvoci and migrate logged $errors ERROR and $warnings WARN lines"
say "the image that ran before is tagged $kept_tag"
if [ -z "$expected" ]; then
    say "commit unknown: the image was built without its commit (ping says \"${commit}\")"
else
    # A commit given short, or without the -dirty of a build from a changed checkout. An
    # image that knows its commit says it in ping: none said is no match.
    case $commit in
    "$expected"*) say "fvoci runs the commit $commit" ;;
    *) fail "fvoci is ready and serving, but ping says the commit \"$commit\", not $expected: FVOCI_IMAGE names another build, or ping did not answer. Going back to the image that ran before ($kept_tag) is safe while the schema did not move; a restore of the backup would lose what was written since $since" ;;
    esac
fi
