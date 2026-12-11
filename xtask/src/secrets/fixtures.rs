//! The values the repository holds on purpose, each let through in its own file under its
//! own rule alone: known by the SHA-256 of the value, so that the table holds none, and a
//! second value of the same rule in the same file is refused.

use std::fmt::Write as _;

use sha2::{Digest as _, Sha256};

/// A file, the rule (the start of what it says), and the value's SHA-256 in hexadecimal:
/// `printf %s '<the value>' | sha256sum`.
pub(super) type Fixture = (&'static str, &'static str, &'static str);

/// Keys made for the tests and published ones (AWS's, Oracle's, Amazon SNS's samples,
/// the Standard Webhooks vector), the addresses the egress and proxy rules are tried
/// with, stand-ins of tests that look generated, and two prefixes of the resolvers'
/// ranges a pushed version of the gitleaks configuration wrote. A new entry is a value's digest,
/// never the value; a changed value fails until its entry changes with it.
const FIXTURES: [Fixture; 51] = [
    // A commit's message is read as the file "": 295489aa1 of merge train 16 quotes the
    // stand-in of crates/ocr-lane/tests/http_defenses.rs below.
    (
        "",
        "bearer token",
        "70d6ff46342992befa7869b9888d7dd2293b25a5bf6e16236466811a8850a36d",
    ),
    (
        ".gitleaks.toml",
        "IPv6 address outside the private and documentation ranges",
        "525936603485e372cc1ee3b439475f53162b53252d1bdd958d149992cda293e0",
    ),
    (
        ".gitleaks.toml",
        "IPv6 address outside the private and documentation ranges",
        "66e5d3e6ee0d442467ef116e6a49b3b0ea6dbdb80c8abe5e8c486ddd98c5f0c4",
    ),
    (
        "apps/web/tests/ui/account/org-sso-domains.test.ts",
        "secret set by name (verificationToken)",
        "53e938fa42a020f4bfb391a7cdab26bfd9c6ee78d26fcf41aaf8702e6fd1dadb",
    ),
    (
        "apps/web/tools/fake-accounting.ts",
        "secret set by name",
        "e2a1d58bd289d8296c58432132fe61decc6086c779866527fae97ef6d3774826",
    ),
    (
        "crates/model/src/file_version.rs",
        "secret set by name (secret)",
        "102e0feb67efd555d19e4c0cd598fd6c1b4150f9bd309760ada199e44606add9",
    ),
    (
        "crates/ocr-lane/tests/http_defenses.rs",
        "bearer token",
        "70d6ff46342992befa7869b9888d7dd2293b25a5bf6e16236466811a8850a36d",
    ),
    (
        "crates/server/src/ai/anthropic/tests.rs",
        "secret set by name (anthropic_api_key)",
        "878d57ef7b79270e5e79385c9c20c9958ccc0e4cac0957f26bc048ef22ed60fb",
    ),
    (
        "crates/server/src/app/mail/provider/http_signature.rs",
        "private key",
        "8ebcddc9ac32af8439fb8752a1a45a2ee26f42b2bbe004325fa43c0f39125413",
    ),
    (
        "crates/server/src/app/mail/provider/testdata/oci-test-key-pkcs1.pem",
        "private key",
        "f7cc99ba5cd150fb80c6a1d3102e06df9ca3321821050f8860722ff6110e8a19",
    ),
    (
        "crates/server/src/app/mail/provider/testdata/oci-test-key-pkcs8.pem",
        "private key",
        "32e1b070512e4b21e9181f82c841af6ba618e7b49f469d56c4b4051c30154eee",
    ),
    (
        "crates/server/src/app/mail_events/testdata/aws/test-subscription-confirmation.json",
        "secret set by name (Token)",
        "665b5784eaaf4fd8369e612d4025be947c998a5606acbdd98fb9e7501a3ee4c0",
    ),
    (
        "crates/server/src/app/mail_events/testdata/sns-v1-subscription.json",
        "secret set by name (Token)",
        "9202999655cc617caefe7b98937750c5cebb8163125cb063e5a83cd4cc50959a",
    ),
    (
        "crates/server/src/auth/sigv4.rs",
        "secret set by name (secret_access_key)",
        "78314b11be2e581549ac1c4f616563fad3fdf0c3b71678f6e2299182080e0598",
    ),
    (
        "crates/server/src/auth/sigv4.rs",
        "secret set by name (secret_access_key)",
        "e8a0614b6747a06ff9a2728dd2250bf13068310cd2550ebc3cecd4d287a4e259",
    ),
    (
        "crates/server/src/config/accounting_data.rs",
        "secret set by name",
        "93ce30b69ebd019025e68a1fa0d72f6492a59ed9822ba35b8e605c5da4599741",
    ),
    (
        "crates/server/src/config/ai/tests.rs",
        "secret set by name (ai_api_key)",
        "3e537ffc5d102b56b43583cb3ea7d4072b63f39bcf9d06905c9610699002b335",
    ),
    (
        "crates/server/src/config/ai/tests.rs",
        "secret set by name (ai_api_key)",
        "577b85facd807e2fa237c35e1e56f8363cd70e9befb3450c2b07b809f32d49a6",
    ),
    (
        "crates/server/src/config/ai/tests.rs",
        "secret set by name (ai_api_key)",
        "e472a15acab06fb23f0d5da6340acc155627454f8f305bd88c2a3b1a9d740e1f",
    ),
    (
        "crates/server/src/config/geo.rs",
        "secret set by name (google_maps_api_key)",
        "f1dea1f725311307f9a45aa4776b2ea081fe63396435749d28aab08f66065201",
    ),
    (
        "crates/server/src/config/mail.rs",
        "OCI API key fingerprint",
        "4df41692305c8b706771137f11be732176fd860c50c367064ab5ed714ed6a293",
    ),
    (
        "crates/server/src/config/mail.rs",
        "OCI API key fingerprint",
        "b72dc97908210d5549a112ed40317c4d6f1c1dc486d32698086d3bb67354cd28",
    ),
    (
        "crates/server/src/config/mail.rs",
        "secret set by name (SES_SECRET)",
        "1c7a0c76833565796a97c4aefb7b386dd577ae373c60dde1a0b984a9c6a49200",
    ),
    (
        "crates/server/src/config/mail.rs",
        "secret set by name (TOKEN)",
        "81c8eef0bd8064e0dea7576d45444fb2e2c0a8c772616189e8a0d2552e65f347",
    ),
    (
        "crates/server/src/config/mail_events.rs",
        "secret set by name (mail_events_secret)",
        "47648da74790843c7d993e01faed5cc9ffcebdd01c4d6439e6459487345a2481",
    ),
    (
        "crates/server/src/config/map_tiles/tests.rs",
        "secret set by name (map_tiles_s3_secret_access_key)",
        "a66649f336b9b6122e326082ff2ff052728de3d00536e84e2203ec5a740b613f",
    ),
    (
        "crates/server/src/config/scrapes.rs",
        "secret set by name (TOKEN)",
        "f82d2b9afdb334970e8478c63d0ecb2167e837448ff692b5c68bd6d455d1937e",
    ),
    (
        "crates/server/src/config/scrapes.rs",
        "secret set by name (metrics_token)",
        "163d12d04c278d83f3858cb336bab98f6596d2475ea39e0f8785176ff372c1f3",
    ),
    (
        "crates/server/src/config/smtp.rs",
        "secret set by name (smtp_password)",
        "dca6861589d640c028853cee4c51e8c222c3a6b52ad396864e1cf0c742571f42",
    ),
    (
        "crates/server/src/config/trusted_proxies.rs",
        "IPv4 address outside the private and documentation ranges",
        "22338d7aa8c9c3d608530f6d48c399125be15ccaa1847610bff1288b0433457d",
    ),
    (
        "crates/server/src/egress.rs",
        "IPv6 address outside the private and documentation ranges",
        "594b7998c53c94a40179cb527538cbf803fc669efbe060fed31fefda157fbc01",
    ),
    (
        "crates/server/src/storage/s3/requests/tests.rs",
        "secret set by name (secret)",
        "92f197a03b4c5783ab81ad7f2150cc18d339988c01555a7ad650f84c55df6954",
    ),
    (
        "crates/server/src/webhook.rs",
        "webhook signing secret (whsec_)",
        "96ad2ccd81462a766178ae09a71df55f548a3f66da11606f9cdf40b391e22dd0",
    ),
    (
        "crates/server/tests/ai_secret_log.rs",
        "secret set by name (url_secret)",
        "cfb847cccba26038887a615d9ecf7d6961faa5f5e4b3edd50170bbf0b5586ffe",
    ),
    (
        "crates/server/tests/api/ai_providers.rs",
        "secret set by name (apiKey)",
        "01ce2783dd19c0a1dad3a32824899bf6ba4434478c94bca264f613c8935af487",
    ),
    (
        "crates/server/tests/api/email_revert.rs",
        "secret set by name (password)",
        "414aa87da5fa0a0dd843529eff14317a73bcacecabdb95409221ac4fa46f43ba",
    ),
    (
        "crates/server/tests/api/fake_accounting.rs",
        "secret set by name (BRIDGE_TOKEN)",
        "2fd18c90abd83488704fc8c53d968e20872c1325174ed17d8cb8ca21ce3f983b",
    ),
    (
        "crates/server/tests/api/fake_provider.rs",
        "OCI API key fingerprint",
        "4f8ed7c5e558335cd32264162d51fcff34106adbd5c381ca5b31ce2871c5f11b",
    ),
    (
        "crates/server/tests/api/mail_events.rs",
        "secret set by name (RELAY_SECRET)",
        "f42143bab2905d264fe2b3c69e056ad5aafd5aaaf36ac822093a882b96dad7fc",
    ),
    (
        "crates/server/tests/api/mail_events.rs",
        "secret set by name (token)",
        "adc16bd151b77dab1ffedc969680c02c6818b32b2e28cb896b88c16d98298198",
    ),
    (
        "crates/server/tests/api/metrics.rs",
        "secret set by name (TOKEN)",
        "e91917d5fcc450cb91009b152675c0598bb30f3525270fcb0adfd50bc17bdcd2",
    ),
    (
        "crates/server/tests/api/metrics_listener.rs",
        "secret set by name (TOKEN)",
        "2c16d67b8cbc3d2d44628c438f10c11ee6285481f909e57cc5e2d1cbabcd5a60",
    ),
    (
        "crates/server/tests/api/org_deletion.rs",
        "secret set by name (apiKey)",
        "70794f9148264317e95237adcd172407b9877d370a4d7848a9afb31f7c304bf6",
    ),
    (
        "crates/server/tests/api/org_embeddings.rs",
        "secret set by name (apiKey)",
        "271c61ea5ae55e7eb584f3d839c960ff1dad3ff5a444170a1d07982a1abc9981",
    ),
    (
        "crates/server/tests/api/org_leaving.rs",
        "secret set by name (password)",
        "27881d9984c3593fe39c516e7b957ac3b54954c1be6f00209b008db9655d123e",
    ),
    (
        "crates/server/tests/api/time_entries_isolation.rs",
        "secret set by name (secret_token)",
        "17b7e7951dd78118ed5e629b0b384a29ba0c90f5f74eda16d1fc0d8497c01018",
    ),
    (
        "crates/server/tests/regression/harness/tests.rs",
        "secret set by name (OTHER_SECRET)",
        "b79c7375d06d706337e1c5e1e1a1d94860f7523911720c3e8c25e8907ba6c7e9",
    ),
    (
        "crates/server/tests/regression/harness/tests.rs",
        "secret set by name (SECRET)",
        "98322dde9d764f5d784b6845ab36f432fb138547c7c308538622fd17461e01c8",
    ),
    (
        "crates/store/src/file_versions/tests.rs",
        "secret set by name (secret)",
        "5d2509bc434a9bb0a29e7777526ca13daf00c9674937a193dcf1ac3d8714d29f",
    ),
    (
        "xtask/src/docker.rs",
        "secret set by name (secret)",
        "9d620f4e7b2ab2844a1c767ab5e5c4663adc65739062012a3f54785304f41e21",
    ),
    (
        "xtask/src/docker/oidc.rs",
        "secret set by name (password)",
        "138674e738f2805a54fb175af551456e190e8539b56bc0a65972e9046ab64fb2",
    ),
];

/// Whether [`FIXTURES`] lets `value`, which a rule that says `what` matched, through in
/// `file`.
pub(super) fn lets_through(file: &str, what: &str, value: &str) -> bool {
    lets_through_in(&FIXTURES, file, what, value)
}

pub(super) fn lets_through_in(
    table: &[(&str, &str, &str)],
    file: &str,
    what: &str,
    value: &str,
) -> bool {
    let mut computed = None;
    table.iter().any(|&(path, rule, hexadecimal)| {
        path == file
            && what.starts_with(rule)
            && *computed.get_or_insert_with(|| digest(value)) == hexadecimal
    })
}

/// The SHA-256 of `value` in hexadecimal.
pub(super) fn digest(value: &str) -> String {
    Sha256::digest(value.as_bytes()).iter().fold(
        String::with_capacity(64),
        |mut hexadecimal, byte| {
            // Writing to a String cannot fail.
            let _ = write!(hexadecimal, "{byte:02x}");
            hexadecimal
        },
    )
}
