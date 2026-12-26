//! The ACME settings of Traefik's configs and of the CDN runbook, read as Traefik v3.8 reads
//! them: its flags stop at the first argument that is none, and it folds the letter case of
//! a flag's whole name, though not of the resolver a router asks for.

use regex::Regex;

use super::{read_repo_file, require_u32, yaml_list, yaml_scalar, yaml_section};

/// The ACME resolver of every config, as the entry points and the routers spell it.
const RESOLVER: &str = "letsencrypt";

const RUNBOOK: &str = "docs/fvoci-cdn.md";

/// Every ACME `keyType` that `content` sets outside its comments, in YAML or in a flag,
/// whichever resolver's and in any letter case.
fn key_types(content: &str) -> Vec<String> {
    let comment = Regex::new(r"(^|\s)#.*").expect("a pattern");
    let setting = Regex::new(r#"(?i)\bkeytype["']?\s*[:=]\s*["']?(\w+)"#).expect("a pattern");
    content
        .lines()
        .flat_map(|line| {
            let said = comment.replace(line, "");
            let types = setting.captures_iter(&said);
            types.map(|found| found[1].to_owned()).collect::<Vec<_>>()
        })
        .collect()
}

/// Asserts that `content` of `relative` gives no resolver EC256.
fn assert_never_ec256(relative: &str, content: &str) {
    let types = key_types(content);
    assert!(
        !types.iter().any(|name| name.eq_ignore_ascii_case("EC256")),
        "{relative}: never EC256: {types:?}"
    );
}

/// The arguments of `command` that Traefik reads as flags: those before the first that is
/// none, a lone `--` or `-` among them.
fn flags_read(command: &[String]) -> &[String] {
    let end = command
        .iter()
        .position(|argument| matches!(argument.as_str(), "--" | "-") || !argument.starts_with('-'));
    &command[..end.unwrap_or(command.len())]
}

/// Every value `flags` give `name`, in any letter case, the resolver's name with it: the
/// last one counts, whatever its case. A flag without `=` gives an empty value.
fn flag_values<'a>(flags: &'a [String], name: &str) -> Vec<&'a str> {
    flags
        .iter()
        .map(|flag| flag.split_once('=').unwrap_or((flag, "")))
        .filter(|(flag, _)| flag.trim_start_matches('-').eq_ignore_ascii_case(name))
        .map(|(_, value)| value)
        .collect()
}

/// The first of `flags` that names [`RESOLVER`] in another letter case. One is enough for
/// Traefik to name the whole resolver so, and no router finds it then.
fn misspelled_resolver(flags: &[String]) -> Option<&str> {
    flags.iter().map(String::as_str).find(|flag| {
        let mut names = flag.trim_start_matches('-').split(['.', '=']);
        names
            .next()
            .is_some_and(|name| name.eq_ignore_ascii_case("certificatesresolvers"))
            && names
                .next()
                .is_some_and(|name| name != RESOLVER && name.eq_ignore_ascii_case(RESOLVER))
    })
}

/// The `services.proxy.command` of the compose file or override `content` of `relative`.
fn proxy_command(relative: &str, content: &str) -> Vec<String> {
    let lines: Vec<&str> = content.lines().collect();
    let command = yaml_section(&lines, &["services", "proxy", "command"])
        .unwrap_or_else(|| panic!("{relative}: missing `services.proxy.command`"));
    yaml_list(command)
}

/// Asserts that a compose file's `services.proxy.command` pins ACME EC384, `tlsserver`, and
/// 45d (`1080`h), each with one flag that Traefik reads: another one of the name could
/// undo it.
fn assert_compose_acme_ec384_45d(relative: &str) {
    let content = read_repo_file(relative);
    assert_never_ec256(relative, &content);
    let command = proxy_command(relative, &content);
    let flags = flags_read(&command);
    assert_eq!(
        flags, command,
        "{relative}: Traefik reads no flag after an argument that is none; write `--name=value`"
    );
    assert_eq!(misspelled_resolver(flags), None, "{relative}: {RESOLVER}");
    for (name, value) in [
        ("entrypoints.websecure.http.tls.certresolver", RESOLVER),
        ("certificatesresolvers.letsencrypt.acme.keytype", "EC384"),
        (
            "certificatesresolvers.letsencrypt.acme.profile",
            "tlsserver",
        ),
        (
            "certificatesresolvers.letsencrypt.acme.certificatesduration",
            "1080",
        ),
    ] {
        assert_eq!(
            flag_values(flags, name),
            [value],
            "{relative}: services.proxy.command must set `{name}` once, to {value}"
        );
    }
}

/// Asserts that the Traefik static config `content` of `relative` pins ACME EC384,
/// `tlsserver`, and 45d (`1080`h).
fn assert_traefik_static_acme_ec384_45d(relative: &str, content: &str) {
    assert_never_ec256(relative, content);
    let lines: Vec<&str> = content.lines().collect();
    let acme = yaml_section(&lines, &["certificatesResolvers", RESOLVER, "acme"])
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

/// The one YAML block of the runbook that begins with `first`.
fn runbook_block(first: &str) -> String {
    let content = read_repo_file(RUNBOOK);
    let blocks: Vec<&str> = content
        .split("```yaml\n")
        .skip(1)
        .filter_map(|rest| rest.split("```").next())
        .filter(|block| block.trim_start().starts_with(first))
        .collect();
    assert_eq!(blocks.len(), 1, "{RUNBOOK}: its one block of `{first}`");
    blocks[0].to_owned()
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

/// The runbook's DNS-01 block for a static file is copied whole over the resolver of a
/// config, so what it left out would fall back to Traefik's defaults.
#[test]
fn the_runbooks_acme_block_pins_what_the_configs_do() {
    let block = runbook_block("certificatesResolvers:");
    assert_traefik_static_acme_ec384_45d(RUNBOOK, &block);
}

/// The runbook's DNS-01 override for the profile `proxy` replaces compose's `command`
/// whole, so it is that command, flag for flag, with the other challenge.
#[test]
fn the_runbooks_proxy_command_is_composes_with_the_dns_challenge() {
    let compose = "docker/compose.yaml";
    let mut expected = proxy_command(compose, &read_repo_file(compose));
    let tls = expected
        .iter()
        .position(|flag| flag == "--certificatesresolvers.letsencrypt.acme.tlschallenge=true")
        .expect("compose answers TLS-ALPN-01");
    let dns = [
        "--certificatesresolvers.letsencrypt.acme.dnschallenge.provider=cloudflare",
        "--certificatesresolvers.letsencrypt.acme.dnschallenge.resolvers=1.1.1.1:53,8.8.8.8:53",
    ];
    expected.splice(tls..=tls, dns.map(str::to_owned));
    let block = runbook_block("services:");
    assert_eq!(proxy_command(RUNBOOK, &block), expected, "{RUNBOOK}");
}

fn command_of(arguments: &[&str]) -> Vec<String> {
    arguments
        .iter()
        .map(|&argument| argument.to_owned())
        .collect()
}

#[test]
fn a_repeated_flag_is_seen_in_any_letter_case_and_none_that_traefik_does_not_read() {
    let name = "certificatesresolvers.letsencrypt.acme.keytype";
    let first = "--certificatesresolvers.letsencrypt.acme.keytype=EC384";
    let twice = command_of(&[
        first,
        "--certificatesResolvers.LetsEncrypt.acme.keyType=RSA4096",
        "--certificatesresolvers.other.acme.keytype=EC256",
        "--certificatesresolvers.letsencrypt.acme.keytype",
    ]);
    assert_eq!(flag_values(&twice, name), ["EC384", "RSA4096", ""]);
    for end in ["--", "-", "word", ""] {
        let ended = command_of(&["--log.level=ERROR", end, first]);
        assert_eq!(flags_read(&ended), ["--log.level=ERROR"], "{end:?}");
        assert!(flag_values(flags_read(&ended), name).is_empty(), "{end:?}");
    }
}

#[test]
fn a_resolver_spelled_otherwise_than_the_routers_do_is_seen() {
    let spelled = command_of(&[
        "--certificatesResolvers.letsencrypt.acme.keyType=EC384",
        "--certificatesresolvers.other.acme.email=a@example.com",
        "--entrypoints.LetsEncrypt.address=:443",
    ]);
    assert_eq!(misspelled_resolver(&spelled), None);
    let email = "--certificatesresolvers.LetsEncrypt.acme.email=a@example.com";
    let command = command_of(&[spelled[0].as_str(), email]);
    assert_eq!(misspelled_resolver(&command), Some(email));
}

#[test]
fn a_key_type_is_read_from_its_setting_and_not_from_a_comment_or_another_value() {
    for none in [
        "# keyType: EC256",
        "\t# keyType: EC256",
        "email: ec256@example.com",
        "storage: /acme/EC256.json",
    ] {
        assert!(key_types(none).is_empty(), "{none:?}");
    }
    for (line, name) in [
        ("keyType: EC384 # not keyType: EC256", "EC384"),
        ("keyType: EC384\t# not keyType: EC256", "EC384"),
        ("keytype: \"ec256\"", "ec256"),
        ("other: { acme: { keyType: 'EC256' } }", "EC256"),
        (
            "- --certificatesresolvers.other.acme.keytype=EC256",
            "EC256",
        ),
    ] {
        assert_eq!(key_types(line), [name], "{line:?}");
    }
}
