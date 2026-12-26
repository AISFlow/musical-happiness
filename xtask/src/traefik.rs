//! Static regression tests for Traefik v3 WebDAV `sanitizePath`, dot-segment guard, and ACME configs.

use std::fs;

use regex::Regex;

/// Leading ASCII space count of `line`.
fn indent_of(line: &str) -> usize {
    line.bytes().take_while(|&byte| byte == b' ').count()
}

/// Returns `true` for blank lines and YAML comment lines.
fn is_ignored_yaml_line(line: &str) -> bool {
    let trimmed = line.trim();
    trimmed.is_empty() || trimmed.starts_with('#')
}

/// Unquotes a single-line YAML scalar (single-quoted, double-quoted, or plain).
fn unquote_yaml_scalar(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed.strip_prefix('\'') {
        let mut out = String::new();
        let mut chars = rest.chars().peekable();
        while let Some(ch) = chars.next() {
            if ch == '\'' {
                if chars.peek() == Some(&'\'') {
                    chars.next();
                    out.push('\'');
                } else {
                    break;
                }
            } else {
                out.push(ch);
            }
        }
        return out;
    }
    if let Some(rest) = trimmed.strip_prefix('"') {
        let mut out = String::new();
        let mut chars = rest.chars();
        while let Some(ch) = chars.next() {
            if ch == '\\' {
                if let Some(escaped) = chars.next() {
                    out.push(escaped);
                }
            } else if ch == '"' {
                break;
            } else {
                out.push(ch);
            }
        }
        return out;
    }
    let without_comment = trimmed
        .find(" #")
        .or_else(|| trimmed.find("\t#"))
        .map_or(trimmed, |at| &trimmed[..at]);
    without_comment.trim().to_owned()
}

/// Extracts the child lines under a nested YAML mapping `path`.
fn yaml_section<'a>(lines: &'a [&'a str], path: &[&str]) -> Option<&'a [&'a str]> {
    let mut current = lines;
    for &key in path {
        let base_indent = current
            .iter()
            .copied()
            .find(|line| !is_ignored_yaml_line(line))
            .map(indent_of)?;
        let start = current.iter().position(|line| {
            !is_ignored_yaml_line(line)
                && indent_of(line) == base_indent
                && line.trim_start().strip_prefix(key).is_some_and(|rest| {
                    rest.strip_prefix(':').is_some_and(|tail| {
                        let tail = tail.trim();
                        tail.is_empty() || tail.starts_with('#')
                    })
                })
        })?;
        let rest = &current[start + 1..];
        let end = rest
            .iter()
            .position(|line| !is_ignored_yaml_line(line) && indent_of(line) <= base_indent)
            .unwrap_or(rest.len());
        current = &rest[..end];
    }
    Some(current)
}

/// Returns the unquoted scalar value of direct mapping `key` inside `block`.
fn yaml_scalar(block: &[&str], key: &str) -> Option<String> {
    let base_indent = block
        .iter()
        .copied()
        .find(|line| !is_ignored_yaml_line(line))
        .map(indent_of)?;
    for &line in block {
        if is_ignored_yaml_line(line) || indent_of(line) != base_indent {
            continue;
        }
        if let Some(raw) = line
            .trim_start()
            .strip_prefix(key)
            .and_then(|rest| rest.strip_prefix(':'))
            .filter(|rest| rest.is_empty() || rest.starts_with(char::is_whitespace))
        {
            return Some(unquote_yaml_scalar(raw));
        }
    }
    None
}

/// Returns the unquoted scalar items of a YAML sequence `block`.
fn yaml_list(block: &[&str]) -> Vec<String> {
    let Some(base_indent) = block
        .iter()
        .copied()
        .find(|line| !is_ignored_yaml_line(line))
        .map(indent_of)
    else {
        return Vec::new();
    };
    block
        .iter()
        .copied()
        .filter(|line| !is_ignored_yaml_line(line) && indent_of(line) == base_indent)
        .filter_map(|line| {
            line.trim_start()
                .strip_prefix("- ")
                .map(unquote_yaml_scalar)
        })
        .collect()
}

/// Extracts the regex pattern from a Traefik `PathRegexp(...)` matcher inside `rule`.
fn extract_path_regexp(rule: &str) -> Option<&str> {
    let (_, after) = rule.split_once("PathRegexp(")?;
    let after = after.trim_start();
    if let Some(rest) = after.strip_prefix('`') {
        let (pattern, tail) = rest.split_once('`')?;
        tail.trim_start().starts_with(')').then_some(pattern)
    } else if let Some(rest) = after.strip_prefix('"') {
        let (pattern, tail) = rest.split_once('"')?;
        tail.trim_start().starts_with(')').then_some(pattern)
    } else {
        None
    }
}

/// Reads a file relative to the workspace root.
fn read_repo_file(relative: &str) -> String {
    let path = crate::workspace_root().join(relative);
    fs::read_to_string(&path).unwrap_or_else(|err| panic!("reading {}: {err}", path.display()))
}

/// Parses a `u32` scalar from `block` under `key`.
fn require_u32(block: &[&str], key: &str, context: &str) -> u32 {
    let raw =
        yaml_scalar(block, key).unwrap_or_else(|| panic!("{context}: missing `{key}` scalar"));
    raw.parse::<u32>()
        .unwrap_or_else(|err| panic!("{context}: invalid `{key}` value {raw:?}: {err}"))
}

/// Compiles `fvoci-dot-segment-guard`'s `PathRegexp` and checks blocked vs allowed paths.
fn assert_guard_path_regexp(relative: &str, guard: &[&str]) {
    let rule = yaml_scalar(guard, "rule")
        .unwrap_or_else(|| panic!("{relative}: fvoci-dot-segment-guard missing `rule`"));
    let pattern = extract_path_regexp(&rule)
        .unwrap_or_else(|| panic!("{relative}: rule has no PathRegexp(...): {rule:?}"));
    let regex = Regex::new(pattern)
        .unwrap_or_else(|err| panic!("{relative}: invalid PathRegexp {pattern:?}: {err}"));

    for rejected in [
        "/dav/u/../secret",
        "/api/v1/./ping",
        "/..",
        "/.",
        "/dav/u/..",
        "/dav/u/.",
    ] {
        assert!(
            regex.is_match(rejected),
            "{relative}: PathRegexp `{pattern}` must reject {rejected:?}"
        );
    }
    for allowed in [
        "/dav/u/.;notes/fixture.txt",
        "/dav/u/..;notes/fixture.txt",
        "/dav/u/.hidden/file.txt",
        "/dav/u/.../file.txt",
        "/api/v1/health",
    ] {
        assert!(
            !regex.is_match(allowed),
            "{relative}: PathRegexp `{pattern}` must allow {allowed:?}"
        );
    }
}

/// Asserts that a Traefik dynamic config enforces the dot-segment guard and priorities.
fn assert_dynamic_config(relative: &str) {
    let content = read_repo_file(relative);
    let lines: Vec<&str> = content.lines().collect();

    let guard = yaml_section(&lines, &["http", "routers", "fvoci-dot-segment-guard"])
        .unwrap_or_else(|| panic!("{relative}: missing `http.routers.fvoci-dot-segment-guard`"));
    let passthrough = yaml_section(&lines, &["http", "routers", "fvoci-passthrough"])
        .unwrap_or_else(|| panic!("{relative}: missing `http.routers.fvoci-passthrough`"));

    let guard_entrypoints = yaml_section(guard, &["entryPoints"]).map(yaml_list);
    assert!(
        guard_entrypoints
            .as_ref()
            .is_some_and(|entries| entries.iter().any(|entry| entry == "websecure")),
        "{relative}: fvoci-dot-segment-guard must target websecure entrypoint"
    );

    let guard_priority = require_u32(guard, "priority", relative);
    let passthrough_priority = require_u32(passthrough, "priority", relative);
    assert!(
        guard_priority >= 2000,
        "{relative}: fvoci-dot-segment-guard priority must be >= 2000, got {guard_priority}"
    );
    assert!(
        passthrough_priority >= 1000,
        "{relative}: fvoci-passthrough priority must be >= 1000, got {passthrough_priority}"
    );
    assert!(
        guard_priority > passthrough_priority,
        "{relative}: guard priority ({guard_priority}) must exceed passthrough ({passthrough_priority})"
    );

    let service = yaml_scalar(guard, "service");
    assert_eq!(
        service.as_deref(),
        Some("noop@internal"),
        "{relative}: fvoci-dot-segment-guard must route to noop@internal"
    );

    let middlewares = yaml_section(guard, &["middlewares"]).map_or_else(Vec::new, yaml_list);
    assert!(
        !middlewares.is_empty(),
        "{relative}: fvoci-dot-segment-guard must attach a rejection middleware"
    );
    let reject_middleware = &middlewares[0];
    let allow_list = yaml_section(
        &lines,
        &["http", "middlewares", reject_middleware, "ipAllowList"],
    )
    .unwrap_or_else(|| {
        panic!("{relative}: missing `http.middlewares.{reject_middleware}.ipAllowList`")
    });
    assert_eq!(
        require_u32(allow_list, "rejectStatusCode", relative),
        400,
        "{relative}: {reject_middleware} must reject with HTTP 400"
    );
    let source_range = yaml_section(allow_list, &["sourceRange"]).map_or_else(Vec::new, yaml_list);
    assert_eq!(
        source_range,
        ["0.0.0.0/32"],
        "{relative}: {reject_middleware} sourceRange should reject all client IPs"
    );

    assert_guard_path_regexp(relative, guard);
}

/// Checks whether `docker/compose.yaml` disables `sanitizePath` on `services.proxy.command`.
fn compose_disables_websecure_sanitize_path(compose: &str) -> bool {
    let lines: Vec<&str> = compose.lines().collect();
    let Some(command) = yaml_section(&lines, &["services", "proxy", "command"]) else {
        return false;
    };
    yaml_list(command)
        .iter()
        .any(|flag| flag.eq_ignore_ascii_case("--entrypoints.websecure.http.sanitizepath=false"))
}

/// Checks whether `traefik.yaml` disables `sanitizePath` under `entryPoints.websecure.http`.
fn traefik_static_disables_websecure_sanitize_path(static_cfg: &str) -> bool {
    let lines: Vec<&str> = static_cfg.lines().collect();
    let Some(http) = yaml_section(&lines, &["entryPoints", "websecure", "http"]) else {
        return false;
    };
    yaml_scalar(http, "sanitizePath").is_some_and(|value| value.eq_ignore_ascii_case("false"))
}

#[test]
fn dedicated_traefik_static_configs_disable_websecure_sanitize_path() {
    let compose = read_repo_file("docker/compose.yaml");
    assert!(
        compose_disables_websecure_sanitize_path(&compose),
        "docker/compose.yaml services.proxy.command must set --entrypoints.websecure.http.sanitizepath=false"
    );

    let traefik_yaml = read_repo_file("docker/traefik/traefik.yaml");
    assert!(
        traefik_static_disables_websecure_sanitize_path(&traefik_yaml),
        "docker/traefik/traefik.yaml entryPoints.websecure.http must set sanitizePath: false"
    );
}

#[test]
fn dynamic_traefik_configs_enforce_dot_segment_guard_and_priorities() {
    assert_dynamic_config("docker/traefik/dynamic/fvoci.yaml");
    assert_dynamic_config("docker/traefik/host-dynamic/fvoci.yaml");
}

#[test]
fn yaml_helpers_ignore_comments_and_wrong_sections() {
    let commented_compose = "\
services:
  other:
    command:
      - --entrypoints.websecure.http.sanitizepath=false
  proxy:
    command:
      # - --entrypoints.websecure.http.sanitizepath=false
      - --entrypoints.websecure.address=:443
";
    assert!(
        !compose_disables_websecure_sanitize_path(commented_compose),
        "commented flag or flag on another service must not satisfy proxy sanitizePath check"
    );

    let commented_static = "\
entryPoints:
  web:
    http:
      sanitizePath: false
  websecure:
    http:
      # sanitizePath: false
      tls:
        certResolver: letsencrypt
";
    assert!(
        !traefik_static_disables_websecure_sanitize_path(commented_static),
        "commented setting or another entrypoint must not satisfy websecure sanitizePath check"
    );
}

#[test]
fn oci_embed_traefik_configs_disable_response_buffering() {
    for relative in [
        "deploy/oci-embed/traefik/dynamic/fvoci-embed.yaml",
        "deploy/oci-embed/traefik/host-dynamic/fvoci-embed.yaml",
    ] {
        let content = read_repo_file(relative);
        let lines: Vec<&str> = content.lines().collect();
        let buffering = yaml_section(
            &lines,
            &["http", "middlewares", "fvoci-embed-body", "buffering"],
        )
        .unwrap_or_else(|| {
            panic!("{relative}: missing `http.middlewares.fvoci-embed-body.buffering`")
        });
        assert_eq!(
            require_u32(buffering, "maxRequestBodyBytes", relative),
            262_144,
            "{relative}: maxRequestBodyBytes must stay 256 KiB"
        );
        assert_eq!(
            require_u32(buffering, "memRequestBodyBytes", relative),
            262_144,
            "{relative}: memRequestBodyBytes must match maxRequestBodyBytes"
        );
        assert_eq!(
            yaml_scalar(buffering, "disableResponseBuffer").as_deref(),
            Some("true"),
            "{relative}: disableResponseBuffer must be true to prevent response buffering"
        );
    }

    let host_comments: String =
        read_repo_file("deploy/oci-embed/traefik/host-dynamic/fvoci-embed.yaml")
            .lines()
            .filter(|line| line.trim_start().starts_with('#'))
            .collect::<Vec<_>>()
            .join("\n");
    for required in ["TMPDIR", "tmpfs", "swapoff -a", "--profile proxy"] {
        assert!(
            host_comments.contains(required),
            "deploy/oci-embed/traefik/host-dynamic/fvoci-embed.yaml must document `{required}` for RAM-backed temp storage"
        );
    }
}

/// The first line of `content` that sets EC256, outside a comment: no ACME config may.
fn ec256_setting(content: &str) -> Option<&str> {
    content
        .lines()
        .filter(|line| !is_ignored_yaml_line(line))
        .map(|line| line.split_once(" #").map_or(line, |(value, _)| value))
        .find(|line| line.to_ascii_uppercase().contains("EC256"))
}

/// Every value `flags` give the ACME `option` of `letsencrypt`. Traefik reads the names of
/// its flags in any letter case; a flag without `=` gives an empty value.
fn acme_flag_values<'a>(flags: &'a [String], option: &str) -> Vec<&'a str> {
    let name = format!("certificatesresolvers.letsencrypt.acme.{option}");
    flags
        .iter()
        .map(|flag| flag.split_once('=').unwrap_or((flag, "")))
        .filter(|(flag, _)| flag.trim_start_matches('-').eq_ignore_ascii_case(&name))
        .map(|(_, value)| value)
        .collect()
}

/// Asserts that a compose file's `services.proxy.command` pins ACME EC384, `tlsserver`, and
/// 45d (`1080`h), each with one flag: another one of the name could undo it.
fn assert_compose_acme_ec384_45d(relative: &str) {
    let content = read_repo_file(relative);
    assert_eq!(ec256_setting(&content), None, "{relative}: never EC256");
    let lines: Vec<&str> = content.lines().collect();
    let command = yaml_section(&lines, &["services", "proxy", "command"])
        .unwrap_or_else(|| panic!("{relative}: missing `services.proxy.command`"));
    let flags = yaml_list(command);
    for (option, value) in [
        ("keytype", "EC384"),
        ("profile", "tlsserver"),
        ("certificatesduration", "1080"),
    ] {
        assert_eq!(
            acme_flag_values(&flags, option),
            [value],
            "{relative}: services.proxy.command must set the ACME `{option}` once, to {value}"
        );
    }
}

/// Asserts that the Traefik static config `content` of `relative` pins ACME EC384,
/// `tlsserver`, and 45d (`1080`h).
fn assert_traefik_static_acme_ec384_45d(relative: &str, content: &str) {
    assert_eq!(ec256_setting(content), None, "{relative}: never EC256");
    let lines: Vec<&str> = content.lines().collect();
    let acme = yaml_section(&lines, &["certificatesResolvers", "letsencrypt", "acme"])
        .unwrap_or_else(|| panic!("{relative}: missing `certificatesResolvers.letsencrypt.acme`"));
    assert_eq!(
        yaml_scalar(acme, "keyType").as_deref(),
        Some("EC384"),
        "{relative}: ACME keyType must be EC384"
    );
    assert_eq!(
        yaml_scalar(acme, "profile").as_deref(),
        Some("tlsserver"),
        "{relative}: ACME profile must be tlsserver"
    );
    assert_eq!(
        require_u32(acme, "certificatesDuration", relative),
        1080,
        "{relative}: ACME certificatesDuration must be 1080 hours (45 days)"
    );
}

#[test]
fn traefik_acme_configs_pin_ec384_tlsserver_and_45d_duration() {
    for compose in ["docker/compose.yaml", "deploy/oci-embed/compose.yaml"] {
        assert_compose_acme_ec384_45d(compose);
    }
    for static_cfg in [
        "docker/traefik/traefik.yaml",
        "deploy/oci-embed/traefik/traefik.yaml",
    ] {
        assert_traefik_static_acme_ec384_45d(static_cfg, &read_repo_file(static_cfg));
    }
}

/// The runbook's DNS-01 block is copied whole over the resolver of a config, so what it
/// left out would fall back to Traefik's defaults.
#[test]
fn the_runbooks_acme_block_pins_what_the_configs_do() {
    let runbook = "docs/fvoci-cdn.md";
    let content = read_repo_file(runbook);
    let blocks: Vec<&str> = content
        .split("```yaml\n")
        .skip(1)
        .filter_map(|rest| rest.split("```").next())
        .filter(|block| block.contains("certificatesResolvers:"))
        .collect();
    assert_eq!(blocks.len(), 1, "{runbook}: its one ACME block");
    assert_traefik_static_acme_ec384_45d(runbook, blocks[0]);
}

#[test]
fn a_repeated_acme_flag_is_seen_in_any_letter_case_and_a_comment_is_not_a_setting() {
    let flags = [
        "--certificatesresolvers.letsencrypt.acme.keytype=EC384",
        "--certificatesResolvers.letsencrypt.acme.keyType=RSA4096",
        "--certificatesresolvers.letsencrypt.acme.profile",
        "--certificatesresolvers.other.acme.keytype=EC256",
    ]
    .map(str::to_owned);
    assert_eq!(acme_flag_values(&flags, "keytype"), ["EC384", "RSA4096"]);
    assert_eq!(acme_flag_values(&flags, "profile"), [""]);
    let commented = "# not EC256\nkeyType: EC384 # nor EC256\n";
    assert_eq!(ec256_setting(commented), None);
    assert_eq!(ec256_setting("keyType: ec256\n"), Some("keyType: ec256"));
}
