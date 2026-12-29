use std::path::Path;
use std::process::Command;

use super::*;

#[test]
fn parse_audit_rows_reads_id_action_pairs() {
    let rows = parse_audit_rows("id-1|update_policies\nid-2|reconcile_files\n")
        .expect("valid id|action lines");
    assert_eq!(
        rows,
        vec![
            ("id-1".to_owned(), "update_policies".to_owned()),
            ("id-2".to_owned(), "reconcile_files".to_owned()),
        ]
    );
    assert_eq!(
        parse_audit_rows("").expect("empty"),
        Vec::<(String, String)>::new()
    );
    for bad in ["malformed-line", "|action", "id|", "|", "  |  "] {
        assert!(
            parse_audit_rows(bad).is_err(),
            "expected error for malformed row {bad:?}"
        );
    }
}

#[test]
fn restore_audit_delta_accepts_preserved_rows_plus_reconcile() {
    let before = vec![("id-1".to_owned(), "update_policies".to_owned())];
    let after = vec![
        ("id-1".to_owned(), "update_policies".to_owned()),
        ("id-3".to_owned(), "reconcile_files".to_owned()),
    ];
    verify_operator_audit_after_restore(&before, &after)
        .expect("pre-backup rows plus reconcile_files pass");
}

#[test]
fn restore_audit_delta_rejects_missing_modified_or_unexpected_rows() {
    let before = vec![("id-1".to_owned(), "update_policies".to_owned())];
    // Missing pre-backup row
    let missing = vec![
        ("id-2".to_owned(), "erase_user".to_owned()),
        ("id-3".to_owned(), "reconcile_files".to_owned()),
    ];
    assert!(verify_operator_audit_after_restore(&before, &missing).is_err());

    // Modified action on pre-backup row
    let altered = vec![
        ("id-1".to_owned(), "erase_user".to_owned()),
        ("id-3".to_owned(), "reconcile_files".to_owned()),
    ];
    assert!(verify_operator_audit_after_restore(&before, &altered).is_err());

    // Another action than the restore's
    let other = vec![
        ("id-1".to_owned(), "update_policies".to_owned()),
        ("id-2".to_owned(), "erase_user".to_owned()),
    ];
    assert!(verify_operator_audit_after_restore(&before, &other).is_err());

    // Duplicate pre-backup ID with extra rows violates exact post-restore count
    let duplicated = vec![
        ("id-1".to_owned(), "update_policies".to_owned()),
        ("id-1".to_owned(), "update_policies".to_owned()),
        ("id-3".to_owned(), "reconcile_files".to_owned()),
    ];
    assert!(verify_operator_audit_after_restore(&before, &duplicated).is_err());
}

#[test]
fn minimal_docx_is_a_valid_stored_zip_containing_document_xml() {
    let bytes = build_minimal_docx(ATTACHMENT_TEXT);
    assert_eq!(&bytes[..4], b"PK\x03\x04", "local file header magic");
    let name = b"word/document.xml";
    let name_len = usize::from(u16::from_le_bytes([bytes[26], bytes[27]]));
    let data_len = usize::try_from(u32::from_le_bytes([
        bytes[18], bytes[19], bytes[20], bytes[21],
    ]))
    .expect("u32 fits usize");
    assert_eq!(&bytes[30..30 + name_len], name);
    let payload = &bytes[30 + name_len..30 + name_len + data_len];
    let stored_crc = u32::from_le_bytes([bytes[14], bytes[15], bytes[16], bytes[17]]);
    assert_eq!(stored_crc, crc32_ieee(payload));
    let xml = std::str::from_utf8(payload).expect("valid UTF-8 XML");
    assert!(xml.contains(ATTACHMENT_KOREAN));
    assert!(xml.contains(ATTACHMENT_TOKEN));
    assert_eq!(&bytes[bytes.len() - 22..bytes.len() - 18], b"PK\x05\x06");
}

#[test]
fn docker_shell_scripts_parse_cleanly_under_posix_sh_and_have_no_unquoted_apostrophe_in_param() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let scripts = [
        "docker/backup.sh",
        "docker/ops.sh",
        "docker/restore.sh",
        "docker/update.sh",
        "docker/offsite.sh",
        "docker/postgres/fvoci-role.sh",
    ];
    for rel in scripts {
        let path = root.join(rel);
        let output = Command::new("sh")
            .arg("-n")
            .arg(&path)
            .output()
            .expect("running sh -n");
        assert!(
            output.status.success(),
            "{rel} failed sh -n: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let contents = std::fs::read_to_string(&path).expect("reading docker shell script");
        for (line_no, line) in contents.lines().enumerate() {
            let trimmed = line.trim_start();
            if trimmed.starts_with('#') {
                continue;
            }
            for rest in trimmed.split("${").skip(1) {
                if let Some((param, _)) = rest.split_once('}') {
                    assert!(
                        !has_unescaped_apostrophe(param),
                        "{rel}:{} has an unescaped apostrophe inside ${{{param}}} (breaks shellcheck SC1011)",
                        line_no + 1
                    );
                }
            }
        }
    }
    assert!(has_unescaped_apostrophe("VAR:?the user's password"));
    assert!(!has_unescaped_apostrophe(r#"name#[\"\']"#));
}
