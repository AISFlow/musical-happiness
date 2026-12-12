//! Planted secrets fail the guard; placeholders, documentation addresses and the clean
//! workspace pass.
//!
//! Every planted value is made while the test runs, from a generator and from parts, so
//! that no file of the repository holds one the guard refuses.

use std::path::Path;
use std::time::Instant;

use super::*;
use crate::guard::assert_places;

mod repo;

/// A secret-looking value of `chars` letters and digits, the same for the same `seed`.
fn synthetic(chars: usize, seed: u64) -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz23456789";
    let mut state = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
    (0..chars)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            let length = u64::try_from(ALPHABET.len()).expect("a short alphabet");
            let index = usize::try_from(state % length).expect("below the length");
            char::from(ALPHABET[index])
        })
        .collect()
}

/// `chars` lowercase hex digits, the same for the same `seed`.
fn synthetic_hex(chars: usize, seed: u64) -> String {
    synthetic(chars, seed)
        .bytes()
        .map(|byte| char::from(b"0123456789abcdef"[usize::from(byte % 16)]))
        .collect()
}

fn scan(file: &str, text: &str) -> Vec<String> {
    let mut found = Vec::new();
    scan_text(file, text, &mut found);
    found.iter().map(ToString::to_string).collect()
}

fn joined(parts: &[&str]) -> String {
    parts.concat()
}

#[test]
fn object_storage_keys_are_refused_in_the_aws_and_r2_forms() {
    let aws_id = joined(&["AK", "IA", &synthetic(16, 1).to_ascii_uppercase()]);
    let account = synthetic_hex(32, 2);
    let text = [
        format!("key = \"{aws_id}\""),
        format!(
            "{}={}",
            joined(&["AWS_SECRET", "_ACCESS_KEY"]),
            synthetic(40, 3)
        ),
        format!(
            "{}={}",
            joined(&["R2_ACCESS", "_KEY_ID"]),
            synthetic_hex(32, 4)
        ),
        format!(
            "\"{}\": \"{}\"",
            joined(&["ses_secret", "_access_key"]),
            synthetic(40, 5)
        ),
        format!(
            "{}={}",
            joined(&["FVOCI_MAP_TILES_S3", "_SECRET_ACCESS_KEY"]),
            synthetic_hex(64, 6)
        ),
        format!(
            "endpoint = \"https://{account}{}/bucket\"",
            joined(&[".r2", ".cloudflarestorage.com"])
        ),
    ]
    .join("\n");
    assert_places(
        &scan("deploy/storage.toml", &text),
        &[
            ("deploy/storage.toml:1", rules::AWS_KEY_ID),
            ("deploy/storage.toml:2", "AWS_SECRET_ACCESS_KEY"),
            ("deploy/storage.toml:3", "R2_ACCESS_KEY_ID"),
            ("deploy/storage.toml:4", "ses_secret_access_key"),
            (
                "deploy/storage.toml:5",
                "FVOCI_MAP_TILES_S3_SECRET_ACCESS_KEY",
            ),
            ("deploy/storage.toml:6", network::R2_ENDPOINT),
        ],
    );
}

#[test]
fn private_keys_and_oci_fingerprints_are_refused_but_placeholders_pass() {
    let begin = joined(&["-----BEGIN ", "RSA PRIVATE", " KEY-----"]);
    let pkcs8 = joined(&["-----BEGIN ", "PRIVATE", " KEY-----"]);
    let body = format!("MII{}", synthetic(61, 7));
    let fingerprint = synthetic_hex(32, 8)
        .as_bytes()
        .chunks(2)
        .map(|pair| String::from_utf8_lossy(pair).into_owned())
        .collect::<Vec<_>>()
        .join(":");
    let text = format!(
        "{begin}\n{body}\nkey = \"{pkcs8}\\n{body}\\n\"\noci_fingerprint = \"{fingerprint}\"\n"
    );
    assert_places(
        &scan("deploy/oci.toml", &text),
        &[
            ("deploy/oci.toml:1", rules::PRIVATE_KEY),
            ("deploy/oci.toml:3", rules::PRIVATE_KEY),
            ("deploy/oci.toml:4", rules::OCI_FINGERPRINT),
        ],
    );
    let placeholders = format!("# \"{pkcs8}\\nMIIE...\\n\"\n{begin}\nMIIC\n");
    assert_eq!(
        scan("docker/.env.example", &placeholders),
        Vec::<String>::new()
    );
}

#[test]
fn bearer_tokens_the_embedding_key_and_the_servers_tokens_are_refused() {
    let text = [
        format!("Authorization: Bearer {}", synthetic(43, 9)),
        format!(
            "{}={}",
            joined(&["FVOCI_EMBED", "_API_KEY"]),
            synthetic_hex(64, 10)
        ),
        format!(
            "{}={}",
            joined(&["EMBED", "_API_KEY"]),
            synthetic_hex(64, 11)
        ),
        format!(
            "let t = \"{}{}\";",
            joined(&["fvoci", "_pat_"]),
            synthetic(43, 12)
        ),
        format!(
            "let t = \"{}{}\";",
            joined(&["fvoci", "_dav_"]),
            synthetic(43, 13)
        ),
        format!("secret: {}{}", joined(&["wh", "sec_"]), synthetic(32, 14)),
        format!("maps = \"{}{}\"", joined(&["AI", "za"]), synthetic(35, 18)),
    ]
    .join("\n");
    assert_places(
        &scan("deploy/lane.env.sh", &text),
        &[
            ("deploy/lane.env.sh:1", rules::BEARER),
            ("deploy/lane.env.sh:2", "FVOCI_EMBED_API_KEY"),
            ("deploy/lane.env.sh:3", "EMBED_API_KEY"),
            ("deploy/lane.env.sh:4", "fvoci_pat_"),
            ("deploy/lane.env.sh:5", "fvoci_dav_"),
            ("deploy/lane.env.sh:6", rules::WEBHOOK_SECRET),
            ("deploy/lane.env.sh:7", "Google API key"),
        ],
    );
    let references = "Authorization: Bearer ${EMBED_API_KEY}\n\
                      EMBED_API_KEY=\n\
                      api_token: token.to_owned(),\n\
                      let api_key = config.embed_api_key.trim();\n";
    assert_eq!(scan("deploy/lane.sh", references), Vec::<String>::new());
}

/// The names in the `SECRET_KEYS` lists of the server's configuration, read from its
/// sources.
fn configured_secret_names(root: &Path) -> Vec<String> {
    let directory = root.join("crates/server/src/config");
    let mut names = Vec::new();
    for entry in std::fs::read_dir(&directory).expect("the configuration's directory") {
        let path = entry.expect("an entry of the directory").path();
        if path.extension().is_none_or(|extension| extension != "rs") {
            continue;
        }
        let source = std::fs::read_to_string(&path).expect("a configuration source");
        for line in source
            .lines()
            .filter(|line| line.contains("SECRET_KEYS: [&str;"))
        {
            let list = line.split_once("= [").map_or("", |(_, list)| list);
            names.extend(list.split('"').skip(1).step_by(2).map(str::to_owned));
        }
    }
    names
}

#[test]
fn every_secret_the_server_is_configured_with_is_refused_by_its_name() {
    let mut names = configured_secret_names(&crate::workspace_root());
    assert!(
        names.iter().any(|name| name == "cloudflare_api_token"),
        "the lists of the configuration are read: cloudflare_api_token is among them"
    );
    // Read apart from the lists: the sealing key, the metrics token and the SMTP
    // password; the guard knows each as a configured name.
    names.extend(["secret_key", "metrics_token", "smtp_password"].map(str::to_owned));
    let mut known: Vec<String> = named::CONFIGURED.map(str::to_owned).to_vec();
    names.sort();
    known.sort();
    assert_eq!(
        names, known,
        "named::CONFIGURED is the configuration's list"
    );
    for (seed, name) in (80..).zip(&names) {
        let short = format!("{}%9{}", synthetic(5, seed), synthetic(4, seed + 100));
        let env = format!("{}{}", "FVOCI_", name.to_ascii_uppercase());
        for line in [
            format!("\"{name}\": \"{short}\","),
            format!("{name} = \"{short}\""),
            format!("{env}={short}"),
        ] {
            assert_places(
                &scan("deploy/fvoci.json", &line),
                &[("deploy/fvoci.json:1", "secret set by name")],
            );
        }
    }
    // And the file storage's S3 secret (`file_storage_s3.secret`), by its last name.
    names.push("secret".to_owned());
    for (seed, name) in (20..).zip(&names) {
        let value = synthetic(40, seed);
        let env = format!("{}{}", "FVOCI_", name.to_ascii_uppercase());
        for line in [
            format!("\"{name}\": \"{value}\","),
            format!("{name} = \"{value}\""),
            format!("{env}={value}"),
        ] {
            assert_places(
                &scan("deploy/fvoci.json", &line),
                &[("deploy/fvoci.json:1", "secret set by name")],
            );
        }
    }
}

#[test]
fn the_server_issues_its_tokens_with_the_prefixes_the_guard_knows() {
    let root = crate::workspace_root();
    for (file, constant) in [
        ("crates/model/src/api_token.rs", "API_TOKEN_PREFIX"),
        ("crates/model/src/dav.rs", "DAV_TOKEN_PREFIX"),
        ("crates/model/src/webhook.rs", "WEBHOOK_SECRET_PREFIX"),
    ] {
        let source = std::fs::read_to_string(root.join(file)).expect("the model's source");
        let declared = format!("pub const {constant}: &str = \"");
        let prefix = source
            .lines()
            .find_map(|line| line.strip_prefix(&declared))
            .and_then(|rest| rest.split('"').next())
            .unwrap_or_else(|| panic!("{file} declares {constant}"));
        assert!(
            rules::SERVER_TOKENS
                .iter()
                .any(|&(known, _, _)| known == prefix),
            "{constant} ({prefix}) is a prefix the guard refuses"
        );
    }
}

#[test]
fn committed_env_files_are_refused_but_the_templates_pass() {
    for refused in [
        ".env",
        "docker/.env",
        "deploy/oci-embed/.env.production",
        ".ENV.local",
    ] {
        assert!(is_env_file(refused), "{refused}");
    }
    for allowed in [
        "docker/.env.example",
        "deploy/.env.sample",
        ".env.template",
        "docs/env.md",
        "a/.envrc",
    ] {
        assert!(!is_env_file(allowed), "{allowed}");
    }
    let template = "EMBED_API_KEY=\n\
                    FVOCI_SECRET_KEY=<openssl rand -base64 32>\n\
                    FVOCI_MAIL_EVENTS_SECRET=your-secret-here-0000000000\n";
    assert_eq!(scan("deploy/.env.example", template), Vec::<String>::new());
    let filled = format!("EMBED_API_KEY={}\n", synthetic_hex(64, 15));
    assert_places(
        &scan("deploy/.env.example", &filled),
        &[("deploy/.env.example:1", "EMBED_API_KEY")],
    );
}

#[test]
fn private_host_names_and_addresses_are_refused_but_documentation_ones_pass() {
    let quad = |octets: [u8; 4]| octets.map(|octet| octet.to_string()).join(".");
    let text = [
        format!("https://node.synthetic-tailnet{}:8443", ".ts.net"),
        format!("db.subnet.vcn{}", ".oraclevcn.com"),
        format!("router{}", ".home.arpa"),
        format!("https://nas{}:9000", ".lan"),
        format!("url = \"http://{}:8080\"", quad([11, 22, 33, 44])),
        format!("host = \"{}\"", quad([100, 100, 100, 100])),
        format!("addr = \"[{}::42]:443\"", "2001:4860:1"),
        format!("mesh = \"[{}::53]\"", "fd7a:115c:a1e0"),
    ]
    .join("\n");
    assert_places(
        &scan("deploy/hosts.toml", &text),
        &[
            ("deploy/hosts.toml:1", network::PRIVATE_HOST),
            ("deploy/hosts.toml:2", network::PRIVATE_HOST),
            ("deploy/hosts.toml:3", network::PRIVATE_HOST),
            ("deploy/hosts.toml:4", network::PRIVATE_HOST),
            ("deploy/hosts.toml:5", network::IPV4),
            ("deploy/hosts.toml:6", network::IPV4),
            ("deploy/hosts.toml:7", network::IPV6),
            ("deploy/hosts.toml:8", network::IPV6),
        ],
    );
    let documentation = "\"192.0.2.10\", \"198.51.100.20\", \"203.0.113.30\", \"10.0.0.1\"\n\
                         \"172.16.0.5\", \"192.168.1.1\", \"127.0.0.1\", \"0.0.0.0:80\"\n\
                         \"[2001:db8::1]\", \"3fff::1\", \"::1\", \"fe80::1\", \"fd00::2\"\n\
                         Chrome/140.0.0.0 and section 3.1.1.1, the.lan field, a.corp.b\n\
                         use crate::files::git; std::net::Ipv4Addr; a::b::c\n";
    assert_eq!(scan("docs/network.md", documentation), Vec::<String>::new());
}

#[test]
fn a_fixture_passes_in_its_file_under_its_rule_and_by_its_value_alone() {
    let file = "crates/server/src/webhook.rs";
    let known = format!("{}{}", joined(&["wh", "sec_"]), synthetic(32, 16));
    let other = format!("{}{}", joined(&["wh", "sec_"]), synthetic(32, 17));
    let digest = fixtures::digest(&known);
    let table = [(file, rules::WEBHOOK_SECRET, digest.as_str())];
    let passes =
        |file: &str, what: &str, value: &str| fixtures::lets_through_in(&table, file, what, value);
    assert!(passes(file, rules::WEBHOOK_SECRET, &known));
    assert!(
        !passes(file, rules::WEBHOOK_SECRET, &other),
        "another value"
    );
    assert!(
        !passes("crates/server/src/other.rs", rules::WEBHOOK_SECRET, &known),
        "another file"
    );
    assert!(!passes(file, rules::NAMED_SECRET, &known), "another rule");
}

#[test]
fn the_files_of_the_workspace_pass_in_milliseconds() {
    let root = crate::workspace_root();
    let files = names::tracked_files(&root).expect("git lists the files");
    let start = Instant::now();
    let found = scan_files(&root, &files).expect("the files are read");
    let took = start.elapsed();
    let shown: Vec<String> = found.iter().map(ToString::to_string).collect();
    assert!(
        shown.is_empty(),
        "{} files in {took:?}: {shown:#?}",
        files.len()
    );
}

#[test]
fn host_names_are_read_whole_and_in_any_case() {
    let tailnet = joined(&["NODE.Synthetic-Tailnet", ".TS", ".NET"]);
    let rooted = joined(&["node.synthetic-tailnet", ".ts", ".net", "."]);
    let inside = joined(&["api", ".cluster", ".local", ".example.com"]);
    let text = format!("a = \"{tailnet}\"\nb = \"{rooted}\"\nc = \"https://{inside}/\"\n");
    assert_places(
        &scan("deploy/hosts.toml", &text),
        &[
            ("deploy/hosts.toml:1", network::PRIVATE_HOST),
            ("deploy/hosts.toml:2", network::PRIVATE_HOST),
        ],
    );
}

#[test]
fn an_address_that_ends_in_two_colons_or_a_prefix_length_is_read() {
    let global = joined(&["2a00:", "1450:", "4001"]);
    let tailnet = joined(&["fd7a:", "115c:", "a1e0:", "7"]);
    let text = format!(
        "a = \"[{global}::]\"\nb = \"{global}::/48\"\nc = \"{tailnet}::\"\n\
         d = \"2000::/3\"\ne = \"fd7a:115c:a1e0::/48\"\n"
    );
    assert_places(
        &scan("deploy/net.toml", &text),
        &[
            ("deploy/net.toml:1", network::IPV6),
            ("deploy/net.toml:2", network::IPV6),
            ("deploy/net.toml:3", network::IPV6),
        ],
    );
}

#[test]
fn code_sets_a_secret_by_a_quoted_literal_alone() {
    let generated = synthetic(40, 75);
    let text = format!(
        "Config {{\n    embed_api_key: config.embed_api_key_v2,\n    \
         embed_api_key: \"{generated}\".to_owned(),\n}}\n"
    );
    assert_places(
        &scan("crates/server/src/config/x.rs", &text),
        &[("crates/server/src/config/x.rs:3", rules::NAMED_SECRET)],
    );
    let bare = format!("embed_api_key: {generated}\n");
    assert_places(
        &scan("deploy/values.yaml", &bare),
        &[("deploy/values.yaml:1", rules::NAMED_SECRET)],
    );
    assert_eq!(
        scan("crates/server/src/config/x.rs", &bare),
        Vec::<String>::new()
    );
}

#[test]
fn a_typed_binding_is_read_to_its_literal() {
    let generated = synthetic(40, 76);
    let text = format!(
        "const API_TOKEN: &str = \"{generated}\";\n\
         let token: &'static str = config.token();\n\
         if token: Option<&str> == \"{generated}\" {{}}\n"
    );
    assert_places(
        &scan("crates/server/src/x.rs", &text),
        &[("crates/server/src/x.rs:1", rules::NAMED_SECRET)],
    );
    let typescript = format!("const apiKey: string = '{generated}';\n");
    assert_places(
        &scan("apps/web/src/x.ts", &typescript),
        &[("apps/web/src/x.ts:1", rules::NAMED_SECRET)],
    );
}

#[test]
fn a_parenthesis_inside_a_quoted_value_is_no_call() {
    let value = format!("{}(9{}", synthetic(5, 77), synthetic(4, 78));
    let quoted = format!("smtp_password = \"{value}\"\nFVOCI_SMTP_PASSWORD='{value}'\n");
    assert_places(
        &scan("deploy/fvoci.toml", &quoted),
        &[
            ("deploy/fvoci.toml:1", rules::NAMED_SECRET),
            ("deploy/fvoci.toml:2", rules::NAMED_SECRET),
        ],
    );
    let calls = "smtp_password = env(SMTP_PASSWORD)\nsmtp_password: os.getenv(\"X\")\n";
    assert_eq!(scan("deploy/fvoci.yaml", calls), Vec::<String>::new());
}
