# shellcheck shell=sh disable=SC2034,SC2154 # set here, read by the scripts that source it; and the reverse.
# Sourced by backup.sh, restore.sh, update.sh and offsite.sh (docker/compose.yaml's header
# says how to use them): the options they share, compose on the installation they name,
# and the helpers they share. Nothing here prints a secret.

# Bytes, whatever the locale: sed and awk leave a line that is not of its encoding
# unchanged, which would print it whole.
LC_ALL=C
export LC_ALL

# The installation: compose's project, its files and its .env, as the options say.
project=""
compose_files=""
env_file=""
profiles=""
# Where backups go, and how many days they are kept.
backup_dir=${FVOCI_BACKUP_DIR:-${HOME:-.}/fvoci-backups}
keep_days=14

say() { printf '%s: %s\n' "$script" "$*"; }
fail() {
    printf '%s: %s\n' "$script" "$*" >&2
    exit 1
}

# Reads one of the shared options from "$1" and "$2", and sets `shift_by` to how many
# it took (0 when "$1" is none of them).
shared_option() {
    shift_by=2
    case $1 in
    -p | --project-name) project=${2:?$1 needs a value} ;;
    -f | --file) compose_files="$compose_files${compose_files:+:}${2:?$1 needs a value}" ;;
    --env-file) env_file=${2:?$1 needs a value} ;;
    --profile) profiles="$profiles${profiles:+,}${2:?$1 needs a value}" ;;
    --dir) backup_dir=${2:?$1 needs a value} ;;
    --keep-days) keep_days=${2:?$1 needs a value} ;;
    *) shift_by=0 ;;
    esac
}

# Checks the shared options once they are read, fixes compose's files, and reads them
# with the .env through checked_config before compose is asked anything else.
check_shared_options() {
    # Decimal, as the shell's arithmetic reads it (no leading 0, which is octal there),
    # and of at most five digits.
    case $keep_days in
    0) ;;
    '' | *[!0-9]* | 0* | ??????*) fail "--keep-days takes a number of days, 0 to 99999 (0 keeps every backup)" ;;
    esac
    # compose.yaml beside these scripts unless -f (or COMPOSE_FILE, as compose reads it)
    # names others; .env beside the first.
    [ -n "$compose_files" ] || compose_files=${COMPOSE_FILE:-$here/compose.yaml}
    first_file=${compose_files%%:*}
    [ -n "$env_file" ] || env_file="$(dirname -- "$first_file")/.env"
    [ -r "$env_file" ] || fail "$env_file cannot be read (give --env-file)"
    if [ -n "$project" ]; then
        case $project in
        *[!a-z0-9_-]* | [_-]*) fail "the project name \"$project\" is not one compose takes" ;;
        esac
        COMPOSE_PROJECT_NAME=$project
        export COMPOSE_PROJECT_NAME
    fi
    COMPOSE_FILE=$compose_files
    # --profile, else COMPOSE_PROFILES of the environment or the .env, as compose reads.
    if [ -n "$profiles" ]; then
        COMPOSE_PROFILES=$profiles
        export COMPOSE_PROFILES
    fi
    # compose's own separator of COMPOSE_FILE is ':' here: a file whose name holds one
    # cannot be given.
    COMPOSE_PATH_SEPARATOR=:
    export COMPOSE_FILE COMPOSE_PATH_SEPARATOR
    installation=$(checked_config --format yaml) || exit 1
    installation_json=""
    if command -v jq >/dev/null 2>&1; then
        installation_json=$(compose config --format json 2>/dev/null) || installation_json=""
    fi
    check_image_names
    # Without -p, the project as compose names it: COMPOSE_PROJECT_NAME of the
    # environment or the .env, else the files' name.
    if [ -z "$project" ]; then
        project=$(printf '%s\n' "$installation" | sed -n 's/^name: //p' | head -n 1)
        # YAML quotes a name that would read as something else ("123", 'yes').
        case $project in
        \"*\" | \'*\') project=${project#?}; project=${project%?} ;;
        esac
        case $project in
        '' | *[!a-z0-9_-]*) fail "compose names no project this script can use" ;;
        esac
        COMPOSE_PROJECT_NAME=$project
        export COMPOSE_PROJECT_NAME
    fi
}

compose() { docker compose --env-file "$env_file" "$@"; }

# Milliseconds since the epoch (whole seconds where date has no %N).
now_ms() {
    ns=$(date +%s%N)
    case $ns in
    *N) echo $(($(date +%s) * 1000)) ;;
    *) echo $((ns / 1000000)) ;;
    esac
}

# "12.3 s" from a number of milliseconds.
seconds() { printf '%d.%d s' $(($1 / 1000)) $(($1 % 1000 / 100)); }

# Whether the container of a service runs. Fails, saying so, if compose cannot tell.
running() {
    containers=$(compose ps --quiet --status running "$1") || fail "compose cannot list the containers of $project"
    [ -n "$containers" ]
}

# Prints `compose config "$@"`, if compose says nothing besides. What it says besides
# (why it refuses its files or .env, or a warning) is shown as compose_said shows it,
# and stops the script: compose reads the files and .env anew at each call and would
# say it again, unhidden, at every later one (`ps`, `pull`, `up`...). A warning is no
# less a stop: the commonest, a variable not set, is a `$` in a value of the .env,
# which compose reads as the start of a variable (and gives the services a value
# other than the one written).
checked_config() {
    # What compose says besides is kept in memory, never in a file: it may quote a secret.
    refused=no
    complaint=$(compose config "$@" 2>&1 >/dev/null) || refused=yes
    if [ "$refused" = yes ] || [ -n "$complaint" ]; then
        shown=$(printf '%s\n' "$complaint" | compose_said)
        printf '%s\n' "$shown" >&2
        case $shown in
        *"compose: warning: The <hidden> variable is not set. Defaulting to a blank string."*)
            say "a \$ in a value of the .env starts a variable, which compose replaces (with nothing when it is not set): the services get the value without it. To keep what they get, take the \$ and the name after it out of the value; to give them the \$, write \$\$ or put the value in single quotes (a secret key or a password changed so no longer opens what it sealed)" >&2
            ;;
        esac
        unset complaint shown
        said_as_is="COMPOSE_FILE='$COMPOSE_FILE' docker compose --env-file '$env_file' config -q shows all of it as compose writes it, values and all"
        [ "$refused" = no ] ||
            fail "compose refuses its files or .env (above, without what it quotes of them; $said_as_is). Nothing was changed"
        fail "compose warns of its files or .env (above, without what it quotes of them; $said_as_is). Nothing was changed"
    fi
    # The same files and .env, which compose has just read without a word.
    compose config "$@" 2>/dev/null ||
        fail "compose read its files or .env once and not twice: were they changed meanwhile? Nothing was changed"
}

# What compose wrote on stderr, read on stdin, as lines it is known to write with
# everything taken from the files or .env left out: a line number at most. Any other
# line is counted, not shown: what compose quotes of a value pasted wrong (a key's
# lines, a quote never closed, a ${...} whose message is the value) may be a secret.
compose_said() {
    awk '
        function said(text) { if (!(text in shown)) { shown[text] = 1; print "compose: " text } }
        /^[ \t]*$/ { next }
        match($0, /^failed to read [^:]*: line [0-9]+: /) {
            rest = substr($0, RLENGTH + 1)
            line = substr($0, 1, RLENGTH - 2)
            sub(/^.*: /, "", line)
            if (rest ~ /^unterminated quoted value /) { said(line ": unterminated quoted value <hidden>"); next }
            if (rest ~ /^unexpected character /) { said(line ": unexpected character <hidden> in variable name <hidden>"); next }
            if (rest == "key cannot contain a space") { said(line ": key cannot contain a space"); next }
        }
        /^failed to read [^:]*: Invalid template: / { said("Invalid template: <hidden>"); next }
        /^failed to read [^:]*: required variable / { said("required variable <hidden> is missing a value"); next }
        /^invalid project name ".*": must consist only of lowercase alphanumeric characters, hyphens, and underscores as well as start with a letter or number$/ {
            said("invalid project name <hidden>: lowercase letters, digits, - and _, starting with a letter or digit"); next
        }
        /^time="[^"]*" level=warning msg="The \\"[A-Za-z0-9_]*\\" variable is not set\. Defaulting to a blank string\."$/ ||
        /^WARN\[[0-9]*\] The "[A-Za-z0-9_]*" variable is not set\. Defaulting to a blank string\.$/ {
            said("warning: The <hidden> variable is not set. Defaulting to a blank string."); next
        }
        { hidden++ }
        END {
            if (hidden) print "compose: " hidden " line(s) hidden: they may quote a value of the .env"
        }'
}

# compose writes its YAML two spaces a level: a service at two, its settings at four,
# its environment's variables at six. A value that holds line ends is written deeper
# (`KEY: |-` and its lines below), and its lines may read like a setting: only a line
# at its own depth is read. A value longer than the line is folded at a space, the rest
# on the lines below, deeper.

# Fails, without showing it, if an image the files and .env name is not a name: compose
# takes a line such as FVOCI_IMAGE=<pasted> ghcr.io/..., which `pull`, `run` and this
# script's messages would then say. Sets fvoci_image to the service fvoci's. A name
# folded on lines below held a space: it is marked so, whatever its first line reads.
check_image_names() {
    names=$(printf '%s\n' "$installation" | awk '
        held != "" && /^     / { held = held " (folded)"; next }
        held != "" { print held; held = "" }
        /^[^ ]/ { top = $1 }
        /^  [^ ]/ { service = $1; sub(/:$/, "", service) }
        top == "services:" && index($0, "    image: ") == 1 { held = service " " substr($0, 12) }
        END { if (held != "") print held }')
    fvoci_image=""
    while IFS=' ' read -r service name; do
        [ -n "$service" ] || continue
        name=${name#[\"\']}
        name=${name%[\"\']}
        case $name in
        '' | *[!A-Za-z0-9._/:@-]*)
            fail "an image named by the files or .env (FVOCI_IMAGE...) is not a name of letters, digits and ._/:@- (it is not shown: it may hold what was pasted beside it). Nothing was changed"
            ;;
        esac
        [ "$service" != fvoci ] || fvoci_image=$name
    done <<END
$names
END
    unset names service name
}

# A variable of the service fvoci's environment as compose reads its files and .env.
# Prefers compose's JSON config via jq when available; its awk fallback only unquotes a
# matching outer YAML quote pair (never deleting interior quotes) and treats unquoted
# null/~ as unset. Empty when absent or null.
fvoci_setting() {
    if [ -n "${installation_json:-}" ] && command -v jq >/dev/null 2>&1; then
        printf '%s\n' "$installation_json" |
            jq -r --arg k "$1" '(.services.fvoci.environment // {})[$k] | if . == null then empty else tostring end'
        return
    fi
    printf '%s\n' "$installation" | awk -v line="      $1:" '
        function unquote_yaml(s,    n, first, last, inner, out, i, c, nextc) {
            n = length(s)
            if (n >= 2) {
                first = substr(s, 1, 1)
                last = substr(s, n, 1)
                if (first == "\047" && last == "\047") {
                    inner = substr(s, 2, n - 2)
                    gsub(/\047\047/, "\047", inner)
                    return inner
                }
                if (first == "\"" && last == "\"") {
                    inner = substr(s, 2, n - 2)
                    out = ""
                    for (i = 1; i <= length(inner); i++) {
                        c = substr(inner, i, 1)
                        if (c == "\\" && i < length(inner)) {
                            i++
                            nextc = substr(inner, i, 1)
                            if (nextc == "\"") out = out "\""
                            else if (nextc == "\\") out = out "\\"
                            else if (nextc == "n") out = out "\n"
                            else if (nextc == "r") out = out "\r"
                            else if (nextc == "t") out = out "\t"
                            else out = out "\\" nextc
                        } else {
                            out = out c
                        }
                    }
                    return out
                }
            }
            return s
        }
        found && /^       / { sub(/^ */, ""); value = value " " $0; next }
        found { exit }
        /^[^ ]/ { top = $1 }
        /^  [^ ]/ { service = $1 }
        /^    [^ ]/ { setting = $1 }
        top == "services:" && service == "fvoci:" && setting == "environment:" &&
        index($0 " ", line " ") == 1 {
            value = substr($0, length(line) + 1); sub(/^ */, "", value)
            found = 1
        }
        END {
            if (!found) exit
            if (value == "" || value == "null" || value == "~") exit
            print unquote_yaml(value)
        }'
}

# Whether a variable is set (non-null, even when empty string "") in service fvoci's
# environment as compose reads its files and .env.
fvoci_has_setting() {
    if [ -n "${installation_json:-}" ] && command -v jq >/dev/null 2>&1; then
        printf '%s\n' "$installation_json" |
            jq -e --arg k "$1" '(.services.fvoci.environment // {}) | has($k) and .[$k] != null' >/dev/null
        return
    fi
    printf '%s\n' "$installation" | awk -v line="      $1:" '
        found && /^       / { next }
        found { exit }
        /^[^ ]/ { top = $1 }
        /^  [^ ]/ { service = $1 }
        /^    [^ ]/ { setting = $1 }
        top == "services:" && service == "fvoci:" && setting == "environment:" &&
        index($0 " ", line " ") == 1 {
            value = substr($0, length(line) + 1); sub(/^ */, "", value)
            found = 1
        }
        END { exit !(found && value != "" && value != "null" && value != "~") }'
}

# Volumes mounted on service fvoci that target a configuration file or directory
# (/opt/fvoci/config.json, /etc/fvoci/config.json, /opt/fvoci, /etc/fvoci), printed as
# tab-separated `type<TAB>source<TAB>target` lines.
fvoci_config_mounts() {
    if [ -n "${installation_json:-}" ] && command -v jq >/dev/null 2>&1; then
        printf '%s\n' "$installation_json" | jq -r '
            (.services.fvoci.volumes // [])[] |
            (.target // "" | sub("/+$"; "")) as $t |
            select($t == "/opt/fvoci/config.json" or $t == "/etc/fvoci/config.json" or
                   $t == "/opt/fvoci" or $t == "/etc/fvoci") |
            "\(.type // "")\t\(.source // "")\t\($t)"
        '
        return
    fi
    printf '%s\n' "$installation" | awk '
        function unquote(s) {
            sub(/^[ \t]+/, "", s)
            sub(/[ \t]+$/, "", s)
            if (length(s) >= 2 && ((substr(s, 1, 1) == "\"" && substr(s, length(s), 1) == "\"") ||
                (substr(s, 1, 1) == "\047" && substr(s, length(s), 1) == "\047"))) {
                s = substr(s, 2, length(s) - 2)
            }
            return s
        }
        function flush_vol(    t) {
            t = vol_target
            sub(/\/+$/, "", t)
            if (t == "/opt/fvoci/config.json" || t == "/etc/fvoci/config.json" ||
                t == "/opt/fvoci" || t == "/etc/fvoci") {
                print vol_type "\t" vol_source "\t" t
            }
            vol_type = ""; vol_source = ""; vol_target = ""
        }
        /^[^ ]/ { if (in_vols) { flush_vol(); in_vols = 0 } top = $1 }
        /^  [^ ]/ { if (in_vols) { flush_vol(); in_vols = 0 } service = $1 }
        /^    [^ ]/ {
            if (in_vols) { flush_vol(); in_vols = 0 }
            in_vols = (top == "services:" && service == "fvoci:" && $1 == "volumes:")
            next
        }
        in_vols && /^      - / {
            flush_vol()
            rest = substr($0, 9)
            if (index(rest, "type:") == 1) vol_type = unquote(substr(rest, 6))
            else if (index(rest, "source:") == 1) vol_source = unquote(substr(rest, 8))
            else if (index(rest, "target:") == 1) vol_target = unquote(substr(rest, 8))
            next
        }
        in_vols && /^        [^ ]/ {
            rest = substr($0, 9)
            if (index(rest, "type:") == 1) vol_type = unquote(substr(rest, 6))
            else if (index(rest, "source:") == 1) vol_source = unquote(substr(rest, 8))
            else if (index(rest, "target:") == 1) vol_target = unquote(substr(rest, 8))
        }
        END { if (in_vols) flush_vol() }'
}

# Reads storage settings from a JSON config file ("$1", or "-" for stdin) via jq.
# Validates each field is null or a single-line string (no \r or \n) and emits three
# tagged non-empty lines (storage:..., bucket:..., prefix:...) so shell command
# substitution never drops empty trailing fields.
read_config_storage_fields() {
    # shellcheck disable=SC2016 # jq variables, not the shell's.
    _jq_prog='
        def optstr:
            if . == null then ""
            elif type == "string" then
                if test("[\r\n]") then error("multiline") else . end
            else error("non-string")
            end;
        if type != "object" then error("not object") else . end |
        (if .file_storage_s3 == null then {}
         elif (.file_storage_s3 | type) == "object" then .file_storage_s3
         else error("bad s3") end) as $s3 |
        "storage:" + (.file_storage | optstr),
        "bucket:" + ($s3.bucket | optstr),
        "prefix:" + ($s3.key_prefix | optstr)
    '
    if [ "$1" = - ]; then
        jq -r "$_jq_prog" 2>/dev/null
    else
        jq -r "$_jq_prog" "$1" 2>/dev/null
    fi
}

# Parses the 3 tagged lines returned by read_config_storage_fields into cfg_storage,
# cfg_bucket, and cfg_prefix.
parse_config_storage_fields() {
    [ "$(printf '%s\n' "$1" | wc -l)" -eq 3 ] || return 1
    _l1=$(printf '%s\n' "$1" | sed -n '1p')
    _l2=$(printf '%s\n' "$1" | sed -n '2p')
    _l3=$(printf '%s\n' "$1" | sed -n '3p')
    case $_l1 in storage:*) cfg_storage=${_l1#storage:} ;; *) return 1 ;; esac
    case $_l2 in bucket:*) cfg_bucket=${_l2#bucket:} ;; *) return 1 ;; esac
    case $_l3 in prefix:*) cfg_prefix=${_l3#prefix:} ;; *) return 1 ;; esac
    unset _l1 _l2 _l3
}

# Trims leading and trailing slashes from an S3 key_prefix, matching storage/s3.rs.
normalize_s3_prefix() {
    printf '%s' "$1" | sed 's|^/*||; s|/*$||'
}

# FVOCI_SECRET_KEY as compose resolves it from "$1" (and the shell's environment, unless
# the caller unset FVOCI_SECRET_KEY), as one JSON-encoded string value so line ends and
# inner NAME= lines inside a multiline value are never split. Prints nothing when it is
# unset or empty; fails if compose refuses the .env.
secret_key_from() {
    json=$(
        unset COMPOSE_FILE COMPOSE_PROJECT_NAME COMPOSE_PROFILES COMPOSE_ENV_FILES
        docker compose --project-name fvoci-key-check --env-file "$1" -f - config --format json 2>/dev/null <<'YAML'
services:
  k:
    image: scratch
    environment:
      FVOCI_SECRET_KEY:
YAML
    ) || return 1
    printf '%s\n' "$json" | awk '
        /"FVOCI_SECRET_KEY":[ \t]*"/ {
            sub(/^.*"FVOCI_SECRET_KEY":[ \t]*"/, "")
            sub(/"[ \t]*,?[ \t]*$/, "")
            if ($0 != "") print
        }'
    unset json
}

# SHA-256 hex digest of FVOCI_SECRET_KEY from "$1" (and the shell env unless the caller
# unset FVOCI_SECRET_KEY), JSON-decoded and normalized identically to
# docker/fvoci/entrypoint.sh (strip \r and trailing \n). Prints nothing when unset or
# empty; never prints the key itself.
secret_key_sha256_from() {
    json=$(
        unset COMPOSE_FILE COMPOSE_PROJECT_NAME COMPOSE_PROFILES COMPOSE_ENV_FILES
        docker compose --project-name fvoci-key-check --env-file "$1" -f - config --format json 2>/dev/null <<'YAML'
services:
  k:
    image: scratch
    environment:
      FVOCI_SECRET_KEY:
YAML
    ) || return 1
    if command -v jq >/dev/null 2>&1; then
        if ! printf '%s\n' "$json" | jq -e '
            (.services.k.environment.FVOCI_SECRET_KEY // "") |
            type == "string" and (gsub("\r"; "") | sub("\n+\\z"; "") | length > 0)
        ' >/dev/null 2>&1; then
            unset json
            return 0
        fi
        if command -v sha256sum >/dev/null 2>&1; then
            printf '%s\n' "$json" | jq -j '.services.k.environment.FVOCI_SECRET_KEY | gsub("\r"; "") | sub("\n+\\z"; "")' |
                sha256sum | cut -d' ' -f1
        elif command -v shasum >/dev/null 2>&1; then
            printf '%s\n' "$json" | jq -j '.services.k.environment.FVOCI_SECRET_KEY | gsub("\r"; "") | sub("\n+\\z"; "")' |
                shasum -a 256 | cut -d' ' -f1
        else
            printf '%s\n' "$json" | jq -j '.services.k.environment.FVOCI_SECRET_KEY | gsub("\r"; "") | sub("\n+\\z"; "")' |
                perl -MDigest::SHA=sha256_hex -e 'local $/; print sha256_hex(<STDIN>), "\n"'
        fi
        unset json
        return 0
    fi
    # Fallback without jq: decode JSON, normalize, and hash via perl.
    printf '%s\n' "$json" | perl -MJSON::PP=decode_json -MDigest::SHA=sha256_hex -e '
        local $/;
        my $data = decode_json(<STDIN>);
        my $v = $data->{services}{k}{environment}{FVOCI_SECRET_KEY};
        exit 0 if !defined($v) || $v eq "";
        $v =~ s/\r//g;
        $v =~ s/\n+\z//;
        exit 0 if $v eq "";
        print sha256_hex($v), "\n";
    '
    unset json
}

# Resolves the effective Docker network name for `edge` from compose config
# (.networks.edge.name), falling back to `${project}_edge`.
edge_network_name() {
    net=""
    if [ -n "${installation_json:-}" ] && command -v jq >/dev/null 2>&1; then
        net=$(printf '%s\n' "$installation_json" | jq -r '.networks.edge.name // empty')
    else
        net=$(printf '%s\n' "$installation" | awk '
            /^[^ ]/ { top = $1; section = "" }
            /^  [^ ]/ { section = $1 }
            top == "networks:" && section == "edge:" && /^    name: / {
                v = substr($0, 11)
                sub(/^[ \t]+/, "", v); sub(/[ \t]+$/, "", v)
                if (length(v) >= 2 && ((substr(v, 1, 1) == "\"" && substr(v, length(v), 1) == "\"") ||
                    (substr(v, 1, 1) == "\047" && substr(v, length(v), 1) == "\047"))) {
                    v = substr(v, 2, length(v) - 2)
                }
                print v
                exit
            }')
    fi
    printf '%s\n' "${net:-${project}_edge}"
}

# Returns 0 when CIDR "$1" (IPv4 or IPv6) is covered by any entry in the comma-separated
# CIDR/IP list "$2" (prefix containment for IPv4 and IPv6), 1 otherwise.
cidr_covered_by() {
    awk -v target="$1" -v list="$2" '
        function parse_ipv4(ip,    parts, n, i, v, acc) {
            n = split(ip, parts, ".")
            if (n != 4) return -1
            acc = 0
            for (i = 1; i <= 4; i++) {
                if (parts[i] !~ /^[0-9]+$/) return -1
                v = parts[i] + 0
                if (v < 0 || v > 255) return -1
                acc = acc * 256 + v
            }
            return acc
        }
        function hex_to_int(s,    i, ch, pos, val) {
            s = tolower(s)
            if (s == "" || length(s) > 4 || s ~ /[^0-9a-f]/) return -1
            val = 0
            for (i = 1; i <= length(s); i++) {
                ch = substr(s, i, 1)
                pos = index("0123456789abcdef", ch)
                val = val * 16 + (pos - 1)
            }
            return val
        }
        function parse_ipv6(ip, out,    idx, left, right, lp, rp, ln, rn, i, v, v4, hi, lo, fill, pos) {
            delete out
            # Reject multiple "::"
            idx = index(ip, "::")
            if (idx > 0) {
                left = substr(ip, 1, idx - 1)
                right = substr(ip, idx + 2)
                if (index(right, "::") > 0) return 0
                ln = (left == "" ? 0 : split(left, lp, ":"))
                rn = (right == "" ? 0 : split(right, rp, ":"))
            } else {
                ln = split(ip, lp, ":")
                rn = 0
            }
            # Optional embedded IPv4 in final group
            if (rn > 0 && index(rp[rn], ".") > 0) {
                v4 = parse_ipv4(rp[rn])
                if (v4 < 0) return 0
                hi = int(v4 / 65536); lo = v4 % 65536
                rp[rn] = sprintf("%x", hi); rp[rn + 1] = sprintf("%x", lo); rn++
            } else if (idx == 0 && ln > 0 && index(lp[ln], ".") > 0) {
                v4 = parse_ipv4(lp[ln])
                if (v4 < 0) return 0
                hi = int(v4 / 65536); lo = v4 % 65536
                lp[ln] = sprintf("%x", hi); lp[ln + 1] = sprintf("%x", lo); ln++
            }
            if (idx > 0) {
                if (ln + rn >= 8) return 0
                fill = 8 - ln - rn
            } else {
                if (ln != 8) return 0
                fill = 0
            }
            pos = 0
            for (i = 1; i <= ln; i++) {
                v = hex_to_int(lp[i]); if (v < 0) return 0
                out[++pos] = v
            }
            for (i = 1; i <= fill; i++) out[++pos] = 0
            for (i = 1; i <= rn; i++) {
                v = hex_to_int(rp[i]); if (v < 0) return 0
                out[++pos] = v
            }
            return (pos == 8)
        }
        function parse_cidr(spec, res,    slash, addr, pstr, p, v4) {
            delete res
            sub(/^[ \t]+/, "", spec); sub(/[ \t]+$/, "", spec)
            if (spec == "") return 0
            slash = index(spec, "/")
            if (slash > 0) {
                addr = substr(spec, 1, slash - 1)
                pstr = substr(spec, slash + 1)
                if (pstr !~ /^[0-9]+$/) return 0
                p = pstr + 0
            } else {
                addr = spec
                p = -1
            }
            if (index(addr, ":") > 0) {
                if (p < 0) p = 128
                if (p < 0 || p > 128) return 0
                if (!parse_ipv6(addr, res)) return 0
                if (res[1] == 0 && res[2] == 0 && res[3] == 0 && res[4] == 0 && res[5] == 0 && res[6] == 65535) {
                    if (p < 96) return 0
                    res["family"] = 4
                    res["prefix"] = p - 96
                    res["v4"] = res[7] * 65536 + res[8]
                    return 1
                }
                res["family"] = 6
                res["prefix"] = p
                return 1
            }
            v4 = parse_ipv4(addr)
            if (v4 < 0) return 0
            if (p < 0) p = 32
            if (p < 0 || p > 32) return 0
            res["family"] = 4
            res["prefix"] = p
            res["v4"] = v4
            return 1
        }
        function covers(sup, sub_c,    p, shift, full, rem, i) {
            if (sup["family"] != sub_c["family"]) return 0
            p = sup["prefix"]
            if (p > sub_c["prefix"]) return 0
            if (p == 0) return 1
            if (sup["family"] == 4) {
                shift = 2 ^ (32 - p)
                return int(sup["v4"] / shift) == int(sub_c["v4"] / shift)
            }
            full = int(p / 16)
            rem = p % 16
            for (i = 1; i <= full; i++) {
                if (sup[i] != sub_c[i]) return 0
            }
            if (rem > 0) {
                shift = 2 ^ (16 - rem)
                if (int(sup[full + 1] / shift) != int(sub_c[full + 1] / shift)) return 0
            }
            return 1
        }
        BEGIN {
            if (!parse_cidr(target, tgt)) exit 1
            n = split(list, entries, ",")
            for (k = 1; k <= n; k++) {
                if (parse_cidr(entries[k], cand) && covers(cand, tgt)) exit 0
            }
            exit 1
        }'
}

# Warns when the project runs an ingress proxy (cloudflared or Traefik) on `edge` and
# the subnet of `edge` is not covered by FVOCI_TRUSTED_PROXIES: a new network
# (after `down`) may get another range, and every client behind the proxy would then be
# counted as the proxy container's address.
check_trusted_edge() {
    services=$(compose config --services) || return 0
    printf '%s\n' "$services" | grep -Eqx 'cloudflared|proxy|traefik' || return 0
    edge_net=$(edge_network_name)
    ranges=$(docker network inspect "$edge_net" \
        --format '{{range .IPAM.Config}}{{.Subnet}} {{end}}' 2>/dev/null) || return 0
    trusted=$(fvoci_setting FVOCI_TRUSTED_PROXIES)
    for range in $ranges; do
        if ! cidr_covered_by "$range" "$trusted"; then
            say "warning: the network edge ($edge_net) is $range, which FVOCI_TRUSTED_PROXIES lacks: set it to $range in the .env and docker compose up -d"
        fi
    done
}

# Which storage fvoci's files are in (local or s3), as compose gives it fvoci.
file_storage() {
    storage=$(fvoci_setting FVOCI_FILE_STORAGE) || return 1
    if [ "$storage" = s3 ]; then echo s3; else echo local; fi
}

# Runs SQL as PostgreSQL's superuser in the database fvoci and prints the rows, fields
# apart by '|'.
sql() {
    compose exec -T postgres psql --username=postgres --dbname=fvoci --no-psqlrc \
        --no-align --tuples-only --set ON_ERROR_STOP=1 --command "$1"
}

# The newest migration the database has had: "none" before the first, "unknown" when
# PostgreSQL does not answer.
schema_version() {
    sql "SELECT COALESCE((SELECT max(version) FROM _sqlx_migrations WHERE success)::text, 'none')" \
        2>/dev/null || echo "unknown (PostgreSQL did not answer)"
}

# Rows of the users, the blocks (cards, pages, boards), and the cards' activity, the
# reactions and the stars of a schema that has them: "users N, blocks M, card events
# E, reactions R, favorites F".
row_counts() {
    sql "SELECT string_agg(label || ' ' || (xpath('/row/c/text()', query_to_xml(
            format('SELECT count(*) AS c FROM public.%I', name), false, true, '')))[1]::text,
            ', ' ORDER BY n)
        FROM (VALUES (1, 'users', 'users'), (2, 'blocks', 'blocks'),
                     (3, 'card events', 'card_events'), (4, 'reactions', 'reactions'),
                     (5, 'favorites', 'favorites')) AS counted (n, label, name)
        WHERE to_regclass(format('public.%I', name)) IS NOT NULL" \
        2>/dev/null || echo "not counted"
}

# Fails unless "$1" is a file of rclone's config that only its owner may read, as
# offsite.sh needs it: it holds the keys of the stores.
check_offsite_config() {
    [ -f "$1" ] && [ -r "$1" ] ||
        fail "$1 cannot be read: the rclone config of offsite.sh (offsite.sh --config, backup.sh --offsite-config; offsite.conf.example beside the scripts says what it holds)"
    # -H: the file a link names, not the link. find would take a name beginning with -
    # or ! for a part of its expression.
    case $1 in
    /* | ./*) named=$1 ;;
    *) named=./$1 ;;
    esac
    open=$(find -H "$named" -maxdepth 0 -perm /077)
    [ -z "$open" ] || fail "$1 may be read by others than its owner, and it holds the stores' keys: chmod 600 it"
}

# Whether the rclone config "$1" names the remote "$2" (a line [name] of its own).
has_remote() {
    awk -v want="[$2]" '{ sub(/^[ \t]+/, ""); sub(/[ \t\r]+$/, "") } $0 == want { found = 1; exit } END { exit !found }' "$1"
}

# The type of the remote "$2" in the rclone config "$1" (the value of its line
# `type = ...`), or nothing.
remote_type() {
    awk -v want="[$2]" '
        { sub(/^[ \t]+/, ""); sub(/[ \t\r]+$/, "") }
        /^\[/ { inside = ($0 == want); next }
        inside && /^type[ \t]*=/ { sub(/^type[ \t]*=[ \t]*/, ""); print; exit }' "$1"
}

# Sends "$2 $3" (a method and a path) inside fvoci's container, to its admin socket when
# "$1" is admin and to its HTTP port (under FVOCI_BASE_PATH) when it is http, with an
# optional timeout in seconds "$4" (default 600). Prints the status code on a line, then
# the body. fvoci's image has no curl; perl is in every Debian.
fvoci_request() {
    # shellcheck disable=SC2016 # perl's variables, not the shell's.
    compose exec -T fvoci perl -MIO::Socket::UNIX -MIO::Socket::INET -e '
        my ($to, $method, $path, $timeout) = @ARGV;
        $timeout = 600 unless defined($timeout) && $timeout =~ /\A[0-9]+\z/ && $timeout > 0;
        # A comparison of many files takes long; a server that hangs does not hold this.
        $SIG{ALRM} = sub { die "fvoci did not answer ($to $path) within $timeout s\n" };
        alarm $timeout;
        my $socket = $to eq "admin"
            ? IO::Socket::UNIX->new(Peer => $ENV{FVOCI_ADMIN_SOCKET_PATH} || "/var/tmp/fvoci_local.socket")
            : IO::Socket::INET->new(PeerAddr => "127.0.0.1", PeerPort => $ENV{FVOCI_PORT} || 8000, Timeout => 10);
        $socket or die "cannot reach fvoci ($to): $!\n";
        $path = ($ENV{FVOCI_BASE_PATH} || "") . $path if $to eq "http";
        print $socket "$method $path HTTP/1.0\r\nHost: localhost\r\nContent-Length: 0\r\n\r\n";
        local $/;
        my ($head, $body) = split /\r\n\r\n/, <$socket> // "", 2;
        my ($status) = ($head // "") =~ m{^HTTP/\S+ (\d{3})};
        print $status // "000", "\n", $body // "";
    ' "$@"
}

# The value of a number member "$1" in the JSON "$2" (the first of that name).
json_number() { printf '%s' "$2" | sed -n "s/.*\"$1\":\([0-9][0-9]*\).*/\1/p" | head -n 1; }

# The first line of "$1".
first_line() { printf '%s\n' "$1" | head -n 1; }
