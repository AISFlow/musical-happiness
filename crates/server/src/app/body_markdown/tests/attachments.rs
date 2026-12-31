//! Parity and round-trip tests for `CommonMark` attachment links (`attachments/`).

use serde_json::json;

use super::super::attachments::{
    ContainerAttachments, ContainerTargets, format_attachment_target, format_relative_link,
};
use super::super::markdown_body;
use super::{check_round_trip_with, doc, file_record};
use crate::app::import::markdown::{AssetResolver, ResolvedTarget};

#[test]
fn from_records_matches_web_disambiguation_and_skips_empty_or_duplicate_ids() {
    let records = [
        file_record("", "ignored.png"),
        file_record("s1", "photo.jpg"),
        file_record("s1", "photo.jpg"),
        file_record("s2", "photo (2).jpg"),
        file_record("s3", "Photo.jpg"),
        file_record("s4", "100% done.pdf"),
        file_record("s5", "100% done.pdf"),
        file_record("s6", "100_ done.pdf"),
        file_record("s7", ".gitignore"),
        file_record("s8", ".gitignore"),
        file_record("s9", ""),
    ];
    let attachments = ContainerAttachments::from_records(&records);
    assert_eq!(
        attachments.len(),
        9,
        "empty and duplicate stored_names skipped"
    );
    assert_eq!(attachments.display_name("s1"), Some("photo.jpg"));
    assert_eq!(attachments.display_name("s2"), Some("photo (2).jpg"));
    assert_eq!(attachments.display_name("s3"), Some("Photo (3).jpg"));
    assert_eq!(attachments.display_name("s4"), Some("100% done.pdf"));
    assert_eq!(attachments.display_name("s5"), Some("100% done (2).pdf"));
    assert_eq!(attachments.display_name("s6"), Some("100_ done.pdf"));
    assert_eq!(attachments.display_name("s7"), Some(".gitignore"));
    assert_eq!(attachments.display_name("s8"), Some(".gitignore (2)"));
    assert_eq!(attachments.display_name("s9"), Some("s9"));
    assert_eq!(attachments.original_name("s9"), None);
}

#[test]
fn format_attachment_target_and_relative_link_escape_delimiters_and_entities() {
    for (input, expected) in [
        ("photo.jpg", "attachments/photo.jpg"),
        ("R&amp;D.pdf", "attachments/R%26amp;D.pdf"),
        ("100% done.pdf", "<attachments/100% done.pdf>"),
        ("100%%20done.pdf", "attachments/100%%2520done.pdf"),
        ("a%20b.png", "attachments/a%2520b.png"),
        ("a\\b.png", "attachments/a%5Cb.png"),
        (" lead.png", "<attachments/%20lead.png>"),
        ("trail.png ", "<attachments/trail.png%20>"),
        ("  both  .pdf  ", "<attachments/%20%20both  .pdf%20%20>"),
        ("   ", "<attachments/%20%20%20>"),
        ("a<b>c\r\nd.png", "<attachments/a%3Cb%3Ec%0D%0Ad.png>"),
        (".gitignore", "attachments/.gitignore"),
    ] {
        assert_eq!(format_attachment_target(input), expected, "{input:?}");
    }

    // Exported relative links also escape `%XX` prefixes and `&` entities.
    assert_eq!(format_relative_link("R&amp;D.md"), "R%26amp;D.md");
    assert_eq!(format_relative_link("a%20b.md"), "a%2520b.md");
    assert_eq!(format_relative_link("100% done.md"), "<100% done.md>");
    assert_eq!(format_relative_link("Q & A.md"), "<Q %26 A.md>");
}

#[test]
fn full_markdown_round_trip_preserves_tricky_attachment_filenames() {
    let long_name = format!("{}.pdf", "a".repeat(95));
    let korean_nfd = "\u{110B}\u{1169}\u{1109}\u{1161}\u{110F}\u{1161} \u{110E}\u{1165}\u{11BA}\u{1102}\u{1161}\u{11AF}.png";
    let records = [
        file_record("f_amp.pdf", "R&amp;D.pdf"),
        file_record("f_pct1.pdf", "100% done.pdf"),
        file_record("f_pct2.pdf", "100% done.pdf"),
        file_record("f_under.pdf", "100_ done.pdf"),
        file_record("f_pct20.pdf", "100%%20done.pdf"),
        file_record("f_enc.png", "a%20b.png"),
        file_record("f_bslash.png", "a\\b.png"),
        file_record("f_dot1", ".gitignore"),
        file_record("f_dot2", ".gitignore"),
        file_record("f_lead.png", " lead.png"),
        file_record("f_trail.png", "trail.png "),
        file_record("f_both.pdf", "  both .pdf  "),
        file_record("f_kr.png", korean_nfd),
        file_record("f_long.pdf", &long_name),
        file_record("f_hash.pdf", "issue #42.pdf"),
        file_record("f_angles.png", "a<b>c.png"),
    ];
    let attachments = ContainerAttachments::from_records(&records);
    assert_eq!(
        attachments.display_name("f_long.pdf"),
        Some(long_name.as_str())
    );
    assert_eq!(
        attachments.display_name("f_hash.pdf"),
        Some("issue #42.pdf")
    );

    let body = doc(&json!([
        {"type": "file", "attrs": {"fileId": "f_amp.pdf"}},
        {"type": "file", "attrs": {"fileId": "f_pct1.pdf"}},
        {"type": "file", "attrs": {"fileId": "f_pct2.pdf"}},
        {"type": "file", "attrs": {"fileId": "f_under.pdf"}},
        {"type": "file", "attrs": {"fileId": "f_pct20.pdf"}},
        {"type": "image", "attrs": {"fileId": "f_enc.png", "alt": "encoded"}},
        {"type": "image", "attrs": {"fileId": "f_bslash.png", "alt": "backslash"}},
        {"type": "file", "attrs": {"fileId": "f_dot1"}},
        {"type": "file", "attrs": {"fileId": "f_dot2"}},
        {"type": "image", "attrs": {"fileId": "f_lead.png", "alt": "leading"}},
        {"type": "image", "attrs": {"fileId": "f_trail.png", "alt": "trailing"}},
        {"type": "file", "attrs": {"fileId": "f_both.pdf"}},
        {"type": "image", "attrs": {"fileId": "f_kr.png", "alt": "korean"}},
        {"type": "file", "attrs": {"fileId": "f_long.pdf"}},
        {"type": "file", "attrs": {"fileId": "f_hash.pdf"}},
        {"type": "image", "attrs": {"fileId": "f_angles.png", "alt": "angles"}},
    ]));

    let markdown = check_round_trip_with(&body, &attachments);
    for expected in [
        "(attachments/R%26amp;D.pdf)",
        "(<attachments/100% done.pdf>)",
        "(<attachments/100% done (2).pdf>)",
        "(<attachments/100_ done.pdf>)",
        "(attachments/100%%2520done.pdf)",
        "(attachments/a%2520b.png)",
        "(attachments/a%5Cb.png)",
        "(attachments/.gitignore)",
        "(<attachments/.gitignore (2)>)",
        "(<attachments/%20lead.png>)",
        "(<attachments/trail.png%20>)",
        "(<attachments/%20%20both .pdf%20%20>)",
    ] {
        assert!(markdown.contains(expected), "{expected} in {markdown}");
    }
    assert!(
        markdown.contains(&format!("(attachments/{long_name})")),
        "{markdown}"
    );
}

#[test]
fn nfd_korean_markdown_resolves_to_nfc_record() {
    let korean_nfd = "\u{110B}\u{1169}\u{1109}\u{1161}\u{110F}\u{1161} \u{110E}\u{1165}\u{11BA}\u{1102}\u{1161}\u{11AF}.png";
    let attachments = ContainerAttachments::from_records(&[file_record("f_kr.png", korean_nfd)]);
    let nfd_md = format!("![kr](<attachments/{korean_nfd}>)");
    let parsed = markdown_body(&attachments, &nfd_md, "markdown")
        .expect("NFD Markdown reads")
        .expect("non-empty");
    assert_eq!(
        parsed.document()["content"][0],
        json!({"type": "image", "attrs": {"fileId": "f_kr.png", "alt": "kr"}}),
        "{nfd_md}"
    );
}

#[test]
fn piecewise_percent_decode_and_raw_nfc_fallback_resolve_literal_percent_names() {
    let records = [
        file_record("s_pct.pdf", "100% done.pdf"),
        file_record("s_lit.png", "a%20b.png"),
        file_record("s_lit_link.pdf", "a%20b.pdf"),
        file_record("s_trail.jpg", "photo.jpg "),
        file_record("s_bad_utf8.png", "%FF- ok.png"),
    ];
    let attachments = ContainerAttachments::from_records(&records);
    let mut targets = ContainerTargets::new(&attachments);

    // Piecewise decode: lone `%` before `%20` decodes `%20` to space.
    assert_eq!(
        targets.resolve_link("attachments/100%%20done.pdf"),
        ResolvedTarget::LocalFile {
            file_id: "s_pct.pdf".to_owned()
        },
        "piecewise decode resolves 100%%20done.pdf -> 100% done.pdf"
    );
    // When only literal `100%%20done.pdf` exists, raw-NFC fallback resolves it.
    let only_literal =
        ContainerAttachments::from_records(&[file_record("s_pct20.pdf", "100%%20done.pdf")]);
    let mut only_literal_targets = ContainerTargets::new(&only_literal);
    assert_eq!(
        only_literal_targets.resolve_link("attachments/100%%20done.pdf"),
        ResolvedTarget::LocalFile {
            file_id: "s_pct20.pdf".to_owned()
        },
        "raw-NFC fallback resolves literal 100%%20done.pdf"
    );
    // Invalid UTF-8 `%FF` run stays literal while later `%20` still decodes.
    assert_eq!(
        targets.resolve_image("attachments/%FF-%20ok.png"),
        ResolvedTarget::LocalImage {
            file_id: "s_bad_utf8.png".to_owned()
        },
        "piecewise decode keeps invalid UTF-8 run literal"
    );
    // Angle brackets do not trim inner edge spaces.
    assert_eq!(
        targets.resolve_image("<attachments/photo.jpg >"),
        ResolvedTarget::LocalImage {
            file_id: "s_trail.jpg".to_owned()
        },
        "trailing space inside angle brackets is preserved"
    );
    // Traversal-safe raw-NFC fallback resolves hand-written literal `%20` filenames.
    for target in ["attachments/a%20b.png", "a%20b.png"] {
        assert_eq!(
            targets.resolve_image(target),
            ResolvedTarget::LocalImage {
                file_id: "s_lit.png".to_owned()
            },
            "raw-NFC fallback matches literal %20 image: {target}"
        );
    }
    for target in ["attachments/a%20b.pdf", "a%20b.pdf"] {
        assert_eq!(
            targets.resolve_link(target),
            ResolvedTarget::LocalFile {
                file_id: "s_lit_link.pdf".to_owned()
            },
            "raw-NFC fallback matches literal %20 file link: {target}"
        );
    }
}

#[test]
fn non_attachment_images_and_encoded_traversal_paths_are_missing_local() {
    let attachments =
        ContainerAttachments::from_records(&[file_record("s_slash.png", "a%2Fb.png")]);
    let mut targets = ContainerTargets::new(&attachments);

    // Raw-NFC fallback MUST NOT fire when decoded path contains `/` traversal.
    for traversal in ["attachments/a%2Fb.png", "a%2Fb.png"] {
        assert_eq!(
            targets.resolve_image(traversal),
            ResolvedTarget::MissingLocal,
            "encoded slash must not trigger raw-NFC fallback: {traversal}"
        );
        assert_eq!(
            targets.resolve_link(traversal),
            ResolvedTarget::MissingLocal,
            "encoded slash must not trigger raw-NFC fallback on link: {traversal}"
        );
    }

    // Non-attachment image paths return MissingLocal, never LocalImage { file_id: "__missing__" }.
    for non_attachment in [
        "/images/logo.png",
        "//cdn.example.com/a.png",
        "docs/diagram.png",
        "../other/pic.png",
        "attachments/sub/foo.png",
        "%2Fimages/logo.png",
    ] {
        assert_eq!(
            targets.resolve_image(non_attachment),
            ResolvedTarget::MissingLocal,
            "non-attachment image path must be MissingLocal: {non_attachment}"
        );
    }
}

#[test]
fn format_relative_link_and_container_attachments_follow_commonmark() {
    for (path, link) in [
        ("attachments/photo.jpg", "attachments/photo.jpg"),
        ("../attachments/회의록.pdf", "../attachments/회의록.pdf"),
        (
            "attachments/오사카 첫날.jpg",
            "<attachments/오사카 첫날.jpg>",
        ),
        ("attachments/photo (2).jpg", "<attachments/photo (2).jpg>"),
    ] {
        assert_eq!(format_relative_link(path), link, "{path}");
    }

    let records = [
        file_record("s1.jpg", "photo.jpg"),
        file_record("s2.jpg", "photo.jpg"),
        file_record("s3.png", "오사카 첫날.png"),
        file_record("s4.pdf", "report.pdf"),
    ];
    let attachments = ContainerAttachments::from_records(&records);
    assert_eq!(attachments.len(), 4);
    assert!(!attachments.is_empty());
    assert_eq!(attachments.relative_link("s1.jpg"), "attachments/photo.jpg");
    assert_eq!(
        attachments.relative_link("s2.jpg"),
        "<attachments/photo (2).jpg>"
    );
    assert_eq!(
        attachments.relative_link("s3.png"),
        "<attachments/오사카 첫날.png>"
    );

    let mut targets = ContainerTargets::new(&attachments);
    // NFD Korean percent-encoded and plain paths resolve to NFC keys.
    let nfd = "\u{110B}\u{1169}\u{1109}\u{1161}\u{110F}\u{1161} \u{110E}\u{1165}\u{11BA}\u{1102}\u{1161}\u{11AF}.png";
    for (input, expected) in [
        ("attachments/photo.jpg", "s1.jpg"),
        ("./attachments/photo.jpg", "s1.jpg"),
        ("../attachments/photo.jpg", "s1.jpg"),
        ("../../attachments/photo.jpg", "s1.jpg"),
        ("photo.jpg", "s1.jpg"),
        ("./photo.jpg", "s1.jpg"),
        ("<attachments/photo (2).jpg>", "s2.jpg"),
        ("attachments/photo%20(2).jpg", "s2.jpg"),
        ("<attachments/오사카 첫날.png>", "s3.png"),
        (
            "attachments/%EC%98%A4%EC%82%AC%EC%B9%B4%20%EC%B2%AB%EB%82%A0.png",
            "s3.png",
        ),
        (&format!("attachments/{nfd}"), "s3.png"),
    ] {
        assert_eq!(
            targets.resolve_image(input),
            ResolvedTarget::LocalImage {
                file_id: expected.to_owned()
            },
            "{input}"
        );
    }
    let file = |id: &str| ResolvedTarget::LocalFile {
        file_id: id.to_owned(),
    };
    let image = |id: &str| ResolvedTarget::LocalImage {
        file_id: id.to_owned(),
    };
    for (is_image, input, expected) in [
        (false, "attachments/report.pdf", file("s4.pdf")),
        (false, "report.pdf", file("s4.pdf")),
        (false, "attachments/elsewhere.pdf", file("__missing__")),
        (true, "elsewhere.png", image("__missing__")),
        (false, "missing.md", ResolvedTarget::MissingLocal),
        (false, "#section", ResolvedTarget::MissingLocal),
        // Proprietary fvoci-file:// scheme is retired.
        (true, "fvoci-file://s1.jpg", ResolvedTarget::ExternalUrl),
        (false, "fvoci-file://s4.pdf", ResolvedTarget::ExternalUrl),
    ] {
        let resolved = if is_image {
            targets.resolve_image(input)
        } else {
            targets.resolve_link(input)
        };
        assert_eq!(resolved, expected, "{input}");
    }
}
