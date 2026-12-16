//! Unit tests for Notion CSV inference, bundle bounds, native view keys, and ancestor limits.

use std::io::{Cursor, Write as _};

use fvoci_model::{Block, BlockType};
use serde_json::Value;
use zip::write::SimpleFileOptions;

use super::super::bundle::SafeBundle;
use super::super::notion_csv::{InferredKind, parse_notion_csv};
use super::super::summary::BundleLimits;
use super::{TestDir, write_zip_entries};
use crate::error::ErrorKind;

#[test]
fn notion_csv_infers_all_seven_property_types_and_enforces_limits() {
    let csv = "\u{FEFF}Name,Done,Estimate,Due,Website,Tags,Status,Notes\n\
Task A,Yes,\"$1,250\",2026-05-01 → 2026-05-10,https://example.com/a,\"Alpha, Beta\",In Progress,First detailed sentence.\n\
Task B,No,85%,\"May 14, 2026\",https://example.com/b,Beta,Done,Second detailed sentence.\n";
    let parsed = parse_notion_csv(csv, &BundleLimits::default()).expect("CSV parses");
    assert_eq!(parsed.card_properties.len(), 7, "7 non-title columns");
    let types: Vec<&str> = parsed
        .card_properties
        .iter()
        .map(|prop| prop.property_type.as_str())
        .collect();
    assert_eq!(
        types,
        vec![
            InferredKind::Checkbox.property_type().as_str(),
            InferredKind::Number.property_type().as_str(),
            InferredKind::Date.property_type().as_str(),
            InferredKind::Url.property_type().as_str(),
            InferredKind::MultiSelect.property_type().as_str(),
            InferredKind::Select.property_type().as_str(),
            InferredKind::Text.property_type().as_str(),
        ],
        "all 7 property types inferred in order"
    );
    assert_eq!(parsed.rows.len(), 2, "two rows parsed");
    let checkbox_id = parsed.card_properties[0].id.as_str();
    let number_id = parsed.card_properties[1].id.as_str();
    let date_id = parsed.card_properties[2].id.as_str();
    assert_eq!(
        parsed.rows[0].properties.get(checkbox_id),
        Some(&Value::String("true".to_owned())),
        "checked checkbox stored as string \"true\""
    );
    assert_eq!(
        parsed.rows[1].properties.get(checkbox_id),
        None,
        "unchecked checkbox omitted"
    );
    assert_eq!(
        parsed.rows[0].properties.get(number_id),
        Some(&Value::String("1250".to_owned())),
        "number stored as normalized string"
    );
    assert_eq!(
        parsed.rows[0].properties[date_id]["from"], "2026-05-01",
        "range start parsed"
    );
    assert_eq!(
        parsed.rows[0].properties[date_id]["to"], "2026-05-10",
        "range end parsed"
    );
    assert_eq!(
        parsed.rows[1].properties[date_id]["from"], "2026-05-14",
        "English month date parsed"
    );

    // Row and column limits.
    let tight_rows = BundleLimits {
        max_csv_rows: 1,
        ..BundleLimits::default()
    };
    let row_err = parse_notion_csv(csv, &tight_rows).expect_err("row limit enforced");
    assert_eq!(
        row_err.kind(),
        ErrorKind::PayloadTooLarge,
        "row limit is 413"
    );

    let tight_cols = BundleLimits {
        max_csv_columns: 3,
        ..BundleLimits::default()
    };
    let col_err = parse_notion_csv(csv, &tight_cols).expect_err("col limit enforced");
    assert_eq!(
        col_err.kind(),
        ErrorKind::PayloadTooLarge,
        "col limit is 413"
    );

    let nul_err = parse_notion_csv("Name,Val\nA,bad\0x\n", &BundleLimits::default())
        .expect_err("NUL CSV rejected");
    assert_eq!(nul_err.kind(), ErrorKind::BadRequest, "NUL CSV is 400");

    // Non-thousands comma values (`1,5`) must NOT be silently mangled into `15` as Number.
    let comma_csv = "Name,Ratio\nA,\"1,5\"\nB,\"2,5\"\n";
    let comma_parsed = parse_notion_csv(comma_csv, &BundleLimits::default()).expect("CSV parses");
    assert_ne!(
        comma_parsed.card_properties[0].property_type,
        fvoci_model::PropertyType::Number,
        "non-thousands comma values like 1,5 are not inferred as number"
    );
}

#[tokio::test]
async fn security_review_nested_zip_fd_bomb_and_multi_csv_row_bomb() {
    let dir = TestDir::new();
    let stored = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);

    // 1. Nested ZIP FD exhaustion defense: > max_nested_zips rejected with 413.
    let empty_inner = {
        let mut cur = Cursor::new(Vec::new());
        let w = zip::ZipWriter::new(&mut cur);
        w.finish().expect("finish empty inner");
        cur.into_inner()
    };
    let fd_bomb_path = dir.path().join("fd-bomb.zip");
    {
        let mut w = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for i in 0..20 {
            w.start_file(format!("empty-{i}.zip"), stored)
                .expect("start nested");
            w.write_all(&empty_inner).expect("write nested");
        }
        std::fs::write(&fd_bomb_path, w.finish().expect("finish").into_inner())
            .expect("write fd bomb");
    }
    let err = SafeBundle::open(&fd_bomb_path, dir.path(), BundleLimits::default())
        .await
        .expect_err("too many nested ZIPs must be rejected");
    assert_eq!(
        err.kind(),
        ErrorKind::PayloadTooLarge,
        "nested ZIP count limit is 413"
    );

    // 2. Multi-CSV cumulative row bomb rejected early against max_entries.
    let multi_csv = dir.path().join("multi-csv.zip");
    let csv_body = b"Name,Val\nR1,1\nR2,2\nR3,3\nR4,4\n";
    write_zip_entries(
        &multi_csv,
        &[
            ("db1.csv", csv_body, stored),
            ("db2.csv", csv_body, stored),
            ("db3.csv", csv_body, stored),
        ],
    );
    let tight = BundleLimits {
        max_entries: 10,
        ..BundleLimits::default()
    };
    let bundle = SafeBundle::open(&multi_csv, dir.path(), tight)
        .await
        .expect("open multi-csv bundle");
    let multi_err = super::super::notion::convert_notion_bundle(
        &bundle,
        &tight,
        fvoci_model::PageLimits::default(),
    )
    .await
    .expect_err("multi-CSV cumulative rows past max_entries must fail");
    assert_eq!(
        multi_err.kind(),
        ErrorKind::PayloadTooLarge,
        "multi-CSV cumulative row overflow is 413"
    );
}

#[tokio::test]
async fn notion_importer_emits_native_view_field_keys() {
    let dir = TestDir::new();
    let stored = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    let notion_zip = dir.path().join("notion.zip");
    write_zip_entries(
        &notion_zip,
        &[
            (
                "Sprint.csv",
                b"Name,Status\nA,Todo\nB,Todo\nC,Done\n",
                stored,
            ),
            (
                "Notes.csv",
                b"Name,Summary\nR1,First long sentence.\nR2,Second long sentence.\n",
                stored,
            ),
        ],
    );
    let bundle = SafeBundle::open(&notion_zip, dir.path(), BundleLimits::default())
        .await
        .expect("open notion zip");
    let notion_staged = super::super::notion::convert_notion_bundle(
        &bundle,
        &BundleLimits::default(),
        fvoci_model::PageLimits::default(),
    )
    .await
    .expect("notion bundle converts");
    let notion_views: Vec<&Block> = notion_staged
        .containers
        .iter()
        .flat_map(|c| c.blocks.iter())
        .filter(|block| block.block_type == BlockType::View)
        .collect();
    assert_eq!(
        notion_views.len(),
        2,
        "board + table views emitted across Notion CSVs"
    );
    assert!(
        notion_views
            .iter()
            .any(|v| v.fields.contains_key("groupBy")),
        "select CSV emits board view with groupBy"
    );
    for view in notion_views {
        let expected_len = if view.title == "Board" { 12 } else { 11 };
        assert_eq!(
            view.fields.len(),
            expected_len,
            "exact native Notion {} view key set",
            view.title
        );
        for key in [
            "visibleGroups",
            "hiddenGroups",
            "collapsedGroups",
            "shownProperties",
            "sort",
            "groupCalculations",
        ] {
            assert!(
                view.fields.contains_key(key),
                "Notion view {} must contain native key {key}",
                view.title
            );
        }
    }
}

#[tokio::test]
async fn notion_synthetic_ancestors_and_page_limits() {
    let dir = TestDir::new();
    let stored = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    let deep_zip = dir.path().join("deep.zip");
    write_zip_entries(
        &deep_zip,
        &[(
            "a/b/c/Leaf 11111111111111111111111111111111.md",
            b"# Leaf\n\nhello",
            stored,
        )],
    );
    let tight = BundleLimits {
        max_entries: 3,
        ..BundleLimits::default()
    };
    let bundle = SafeBundle::open(&deep_zip, dir.path(), tight)
        .await
        .expect("open");
    let err = super::super::notion::convert_notion_bundle(
        &bundle,
        &tight,
        fvoci_model::PageLimits::default(),
    )
    .await
    .expect_err("ancestors past max_entries");
    assert_eq!(err.kind(), ErrorKind::PayloadTooLarge, "ancestors 413");

    let wide = SafeBundle::open(&deep_zip, dir.path(), BundleLimits::default())
        .await
        .expect("open");
    let lim = fvoci_model::PageLimits {
        pages: 2,
        depth: 10,
    };
    let page_err =
        super::super::notion::convert_notion_bundle(&wide, &BundleLimits::default(), lim)
            .await
            .expect_err("page count checked before markdown");
    assert_eq!(page_err.kind(), ErrorKind::BadRequest, "page limit 400");
}
