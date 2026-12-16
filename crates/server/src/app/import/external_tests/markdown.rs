//! Unit tests for Markdown-to-body conversion, context guards, and degradation limits.

use fvoci_model::{BODY_MAX_NODES, Block, BlockType, new_id};

use super::super::markdown::{
    AssetResolver, BodyContext, ExternalOnlyResolver, ResolvedTarget, blocks_to_body,
    markdown_to_blocks,
};
use super::super::summary::ImportWarningCode;
use crate::error::ErrorKind;

struct MockResolver {
    ref_id: String,
}

impl AssetResolver for MockResolver {
    fn resolve_image(&mut self, dest: &str) -> ResolvedTarget {
        if dest == "local.png" {
            ResolvedTarget::LocalImage {
                file_id: "f0".to_owned(),
            }
        } else if dest.starts_with("http") {
            ResolvedTarget::ExternalUrl
        } else {
            ResolvedTarget::MissingLocal
        }
    }

    fn resolve_link(&mut self, dest: &str) -> ResolvedTarget {
        match dest {
            "other.md" => ResolvedTarget::InternalReference {
                block_id: self.ref_id.clone(),
            },
            "doc.pdf" => ResolvedTarget::LocalFile {
                file_id: "f1".to_owned(),
            },
            other if other.contains(':') => ResolvedTarget::ExternalUrl,
            _ => ResolvedTarget::MissingLocal,
        }
    }
}

#[test]
fn markdown_converter_produces_valid_b1_tables_tasks_marks_and_respects_context() {
    let ref_id = new_id();
    let mut resolver = MockResolver {
        ref_id: ref_id.clone(),
    };
    let md = "\
# Heading 1

#### Heading 4 clamped

**bold** _italic_ ~~strike~~ `code` [ok](https://example.com) [bad](javascript:alert(1)) [page](other.md)

- [x] Done
- [ ] Todo

| Name | Score |
| :--- | ---: |
| Alpha | 10 |
| Beta | 20 |

> | Nested | Table |
> | --- | --- |
> | A | B |

![Local](local.png)

![Remote](https://example.com/remote.png)

[Download](doc.pdf)
";
    let converted = markdown_to_blocks(md, BodyContext::Document, 50, &mut resolver)
        .expect("markdown converts");
    let body = blocks_to_body(converted.nodes)
        .expect("body validates against allowlist")
        .expect("non-empty body");
    let value = body.document();
    let content = value["content"].as_array().expect("doc content array");

    assert!(
        content.iter().any(|node| node["type"] == "table"),
        "top-level GFM table emitted as B1 table node"
    );
    assert!(
        content.iter().any(|node| node["type"] == "taskList"),
        "task list emitted as taskList"
    );
    assert!(
        content
            .iter()
            .any(|node| node["type"] == "image" && node["attrs"]["fileId"] == "f0"),
        "local image emitted as image block"
    );
    assert!(
        content
            .iter()
            .any(|node| node["type"] == "file" && node["attrs"]["fileId"] == "f1"),
        "local file emitted as file block in document context"
    );
    let serialized = serde_json::to_string(value).expect("serialize body");
    assert!(
        !serialized.contains("javascript:"),
        "disallowed javascript scheme dropped"
    );
    assert!(
        serialized.contains(&ref_id),
        "internal page link emitted as reference node"
    );
    assert!(
        converted
            .notices
            .iter()
            .any(|notice| notice.code == ImportWarningCode::ExternalImageLinked),
        "external image produced ExternalImageLinked notice"
    );

    // Comment context must not emit `file` blocks so Block::validate succeeds.
    let comment_md = "See [spec](doc.pdf) and ![remote](https://example.com/img.png)";
    let comment_blocks = markdown_to_blocks(comment_md, BodyContext::Comment, 50, &mut resolver)
        .expect("comment markdown converts");
    let comment_body = blocks_to_body(comment_blocks.nodes)
        .expect("comment body validates")
        .expect("non-empty comment body");
    let comment = Block {
        id: new_id(),
        container_id: new_id(),
        parent_id: new_id(),
        block_type: BlockType::Comment,
        body: Some(comment_body),
        ..Block::default()
    };
    comment
        .validate()
        .expect("comment block with local file link passes Block::validate");
}

#[test]
fn markdown_converter_enforces_depth_node_and_nul_limits() {
    let mut resolver = ExternalOnlyResolver;

    let nul = markdown_to_blocks("a\0b", BodyContext::Document, 50, &mut resolver)
        .expect_err("NUL rejected");
    assert_eq!(nul.kind(), ErrorKind::BadRequest, "NUL markdown is 400");

    let deep = format!("{}deep", "> ".repeat(55));
    let depth_err = markdown_to_blocks(&deep, BodyContext::Document, 50, &mut resolver)
        .expect_err("deep markdown rejected");
    assert_eq!(
        depth_err.kind(),
        ErrorKind::BadRequest,
        "deep markdown is 400"
    );

    let many_lines = "- item\n".repeat(BODY_MAX_NODES / 2 + 500);
    let nodes_err = markdown_to_blocks(&many_lines, BodyContext::Document, 50, &mut resolver)
        .expect_err("excessive node count rejected");
    assert_eq!(
        nodes_err.kind(),
        ErrorKind::BadRequest,
        "excessive node count is 400"
    );

    // Wide table (> 20 cols) gracefully degrades to paragraphs instead of failing allowlist.
    let wide_header = (0..22)
        .map(|i| format!("C{i}"))
        .collect::<Vec<_>>()
        .join(" | ");
    let wide_sep = (0..22).map(|_| "---").collect::<Vec<_>>().join(" | ");
    let wide_row = (0..22)
        .map(|i| format!("V{i}"))
        .collect::<Vec<_>>()
        .join(" | ");
    let wide_md = format!("| {wide_header} |\n| {wide_sep} |\n| {wide_row} |\n");
    let wide = markdown_to_blocks(&wide_md, BodyContext::Document, 50, &mut resolver)
        .expect("wide table degrades");
    let body = blocks_to_body(wide.nodes)
        .expect("degraded wide table validates")
        .expect("non-empty body");
    assert!(
        body.document()["content"]
            .as_array()
            .expect("content array")
            .iter()
            .all(|node| node["type"] != "table"),
        "table wider than 20 columns degrades to paragraphs"
    );
}
