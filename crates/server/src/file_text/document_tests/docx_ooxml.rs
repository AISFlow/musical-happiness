//! DOCX style inheritance, XML strictness, OOXML namespaces, and `mc:AlternateContent` tests.

use crate::file_text::fixtures::build_docx;
use crate::file_text::{DocBlock, ExtractDocumentError, extract_document};

#[test]
fn docx_preserves_explicit_body_text_outline_handles_style_cycles_and_xml_strictness() {
    let styles = r#"<?xml version="1.0" encoding="UTF-8"?>
<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:style w:type="paragraph" w:styleId="Heading1">
    <w:name w:val="heading 1"/>
    <w:pPr><w:outlineLvl w:val="9"/></w:pPr>
  </w:style>
  <w:style w:type="paragraph" w:styleId="SubBody">
    <w:basedOn w:val="Heading1"/>
  </w:style>
  <w:style w:type="paragraph" w:styleId="CycleA">
    <w:basedOn w:val="CycleB"/>
  </w:style>
  <w:style w:type="paragraph" w:styleId="CycleB">
    <w:basedOn w:val="CycleA"/>
  </w:style>
</w:styles>"#;
    let doc = r#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body>
    <w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Explicit body text</w:t></w:r></w:p>
    <w:p><w:pPr><w:pStyle w:val="SubBody"/></w:pPr><w:r><w:t>Inherited body text</w:t></w:r></w:p>
    <w:p><w:pPr><w:pStyle w:val="CycleA"/></w:pPr><w:r><w:t>Cycle terminates</w:t></w:r></w:p>
  </w:body>
</w:document>"#;
    let extracted = extract_document(&build_docx(doc, &[("word/styles.xml", styles)]))
        .expect("explicit body-text outline and cyclic basedOn extract cleanly");
    assert_eq!(
        extracted.blocks,
        vec![
            DocBlock::Paragraph("Explicit body text".to_owned()),
            DocBlock::Paragraph("Inherited body text".to_owned()),
            DocBlock::Paragraph("Cycle terminates".to_owned()),
        ]
    );

    // Exceeding MAX_XML_DEPTH (256) is refused as Corrupt.
    let deep = format!(
        r#"<?xml version="1.0"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>{}x{}</w:body></w:document>"#,
        "<w:r>".repeat(260),
        "</w:r>".repeat(260)
    );
    assert_eq!(
        extract_document(&build_docx(&deep, &[])),
        Err(ExtractDocumentError::Corrupt)
    );

    // Trailing non-whitespace bytes or a second root element after root close are refused.
    let trailing = r#"<?xml version="1.0"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>ok</w:t></w:r></w:p></w:body></w:document>junk"#;
    assert_eq!(
        extract_document(&build_docx(trailing, &[])),
        Err(ExtractDocumentError::Corrupt)
    );
    let two_roots = r#"<?xml version="1.0"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body/></w:document><extra/>"#;
    assert_eq!(
        extract_document(&build_docx(two_roots, &[])),
        Err(ExtractDocumentError::Corrupt)
    );
}

#[test]
fn docx_selects_single_supported_branch_in_mc_alternate_content() {
    let doc = r#"<?xml version="1.0" encoding="UTF-8"?>
<w:document
  xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"
  xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"
  xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"
  xmlns:v="urn:schemas-microsoft-com:vml"
  xmlns:ext="http://example.com/unsupported-ooxml-ext">
  <w:body>
    <w:p>
      <w:r>
        <mc:AlternateContent>
          <mc:Choice Requires="wps">
            <wps:txbx><w:txbxContent><w:p><w:r><w:t>텍스트 상자 본문</w:t></w:r></w:p></w:txbxContent></wps:txbx>
          </mc:Choice>
          <mc:Fallback>
            <v:textbox><w:txbxContent><w:p><w:r><w:t>폴백 상자 중복</w:t></w:r></w:p></w:txbxContent></v:textbox>
          </mc:Fallback>
        </mc:AlternateContent>
      </w:r>
    </w:p>
    <w:p>
      <w:r>
        <mc:AlternateContent>
          <mc:Choice Requires="ext">
            <w:p><w:r><w:t>지원되지 않는 분기</w:t></w:r></w:p>
          </mc:Choice>
          <mc:Fallback>
            <mc:AlternateContent>
              <mc:Choice Requires="wps">
                <w:p><w:r><w:t>중첩 선택 분기</w:t></w:r></w:p>
              </mc:Choice>
              <mc:Fallback>
                <w:p><w:r><w:t>중첩 폴백 중복</w:t></w:r></w:p>
              </mc:Fallback>
            </mc:AlternateContent>
          </mc:Fallback>
        </mc:AlternateContent>
      </w:r>
    </w:p>
  </w:body>
</w:document>"#;
    let extracted =
        extract_document(&build_docx(doc, &[])).expect("mc:AlternateContent extracts cleanly");
    assert_eq!(
        extracted.blocks,
        vec![
            DocBlock::Paragraph("텍스트 상자 본문".to_owned()),
            DocBlock::Paragraph("중첩 선택 분기".to_owned()),
        ],
        "mc:AlternateContent must extract exactly one supported branch per frame"
    );
}

#[test]
fn docx_extracts_custom_and_strict_ooxml_wordprocessingml_namespaces() {
    let styles = r#"<?xml version="1.0" encoding="UTF-8"?>
<word:styles xmlns:word="http://purl.oclc.org/ooxml/wordprocessingml/main">
  <word:style word:type="paragraph" word:styleId="CustomH1">
    <word:name word:val="Custom Heading"/>
    <word:pPr><word:outlineLvl word:val="0"/></word:pPr>
  </word:style>
</word:styles>"#;

    let doc = r#"<?xml version="1.0" encoding="UTF-8"?>
<word:document xmlns:word="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <word:body>
    <word:p>
      <word:pPr><word:pStyle word:val="CustomH1"/></word:pPr>
      <t>접두사 없는 요소 무시</t>
      <word:r><word:t>커스텀 접두사 제목</word:t></word:r>
    </word:p>
    <ns0:p xmlns:ns0="http://purl.oclc.org/ooxml/wordprocessingml/main">
      <ns0:r><ns0:t>Strict OOXML 문단</ns0:t></ns0:r>
      <other:scope xmlns:word="http://example.com/non-wordml" xmlns:other="http://example.com/other">
        <word:t>비-WordML 스코프 텍스트 무시</word:t>
      </other:scope>
      <word:r><word:tab/><word:t>복원된 스코프</word:t></word:r>
    </ns0:p>
    <p xmlns="http://purl.oclc.org/ooxml/wordprocessingml/main">
      <foreign xmlns=""><t>기본 해제 무시</t></foreign>
      <r><t>기본 네임스페이스 문단</t></r>
    </p>
  </word:body>
</word:document>"#;

    let bytes = build_docx(doc, &[("word/styles.xml", styles)]);
    let extracted =
        extract_document(&bytes).expect("custom and strict OOXML prefixes extract cleanly");
    assert_eq!(
        extracted.blocks,
        vec![
            DocBlock::Heading {
                level: 1,
                text: "커스텀 접두사 제목".to_owned(),
            },
            DocBlock::Paragraph("Strict OOXML 문단 복원된 스코프".to_owned()),
            DocBlock::Paragraph("기본 네임스페이스 문단".to_owned()),
        ],
        "scoped XML namespace bindings must resolve custom, strict OOXML, and default prefixes"
    );
}

#[test]
fn docx_handles_truncated_requires_body_alternate_content_and_style_mc() {
    let styles = r#"<?xml version="1.0" encoding="UTF-8"?>
<w:styles
  xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"
  xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"
  xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"
  xmlns:ext="http://example.com/unsupported">
  <w:style w:type="paragraph" w:styleId="McHeading">
    <mc:AlternateContent>
      <mc:Choice Requires="wps">
        <w:pPr><w:outlineLvl w:val="1"/></w:pPr>
      </mc:Choice>
      <mc:Fallback>
        <w:pPr><w:outlineLvl w:val="9"/></w:pPr>
      </mc:Fallback>
    </mc:AlternateContent>
    <mc:AlternateContent>
      <mc:Choice Requires="ext">
        <w:pPr><w:outlineLvl w:val="9"/></w:pPr>
      </mc:Choice>
    </mc:AlternateContent>
  </w:style>
</w:styles>"#;

    let long_requires = format!("{} ext", "wps ".repeat(300));
    let doc = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<w:document
  xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"
  xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"
  xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"
  xmlns:ext="http://example.com/unsupported">
  <mc:AlternateContent>
    <mc:Choice Requires="wps">
      <w:body>
        <w:p>
          <w:pPr><w:pStyle w:val="McHeading"/></w:pPr>
          <w:r><w:t>본문 래핑 제목</w:t></w:r>
        </w:p>
        <w:p>
          <mc:AlternateContent>
            <mc:Choice Requires="{long_requires}">
              <w:r><w:t>잘린 Requires 오선택</w:t></w:r>
            </mc:Choice>
            <mc:Fallback>
              <w:r><w:t>잘린 Requires 폴백</w:t></w:r>
            </mc:Fallback>
          </mc:AlternateContent>
        </w:p>
      </w:body>
    </mc:Choice>
    <mc:Fallback>
      <w:body><w:p><w:r><w:t>폴백 본문 무시</w:t></w:r></w:p></w:body>
    </mc:Fallback>
  </mc:AlternateContent>
</w:document>"#
    );

    let extracted = extract_document(&build_docx(&doc, &[("word/styles.xml", styles)]))
        .expect("body/style AlternateContent and truncated Requires extract cleanly");
    assert_eq!(
        extracted.blocks,
        vec![
            DocBlock::Heading {
                level: 2,
                text: "본문 래핑 제목".to_owned(),
            },
            DocBlock::Paragraph("잘린 Requires 폴백".to_owned()),
        ],
        "body/style mc:AlternateContent and truncated Requires must select exact supported branches"
    );
}
