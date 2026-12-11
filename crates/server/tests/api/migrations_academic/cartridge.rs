//! A Common Cartridge through the hub: a course with its chapters, units, quiz and files,
//! private to the importer; a manifest with a document type, and an archive that climbs
//! out of itself, refused with nothing stored.

use serde_json::json;

use super::{commit, count_rows, inspect, upload, zip_of};
use crate::common::{Setup, TEST_WS};

const MANIFEST: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<manifest identifier="m" xmlns="http://www.imsglobal.org/xsd/imsccv1p1/imscp_v1p1" xmlns:lomimscc="http://ltsc.ieee.org/xsd/imsccv1p1/LOM/manifest">
  <metadata><lomimscc:lom><lomimscc:general><lomimscc:title><lomimscc:string>데이터베이스 개론</lomimscc:string></lomimscc:title></lomimscc:general></lomimscc:lom></metadata>
  <organizations><organization identifier="o"><item identifier="root">
    <item identifier="m1"><title>1주차</title>
      <item identifier="i1" identifierref="r1"><title>강의 노트</title></item>
      <item identifier="i2" identifierref="r2"><title>퀴즈 1</title></item>
    </item>
  </item></organization></organizations>
  <resources>
    <resource identifier="r1" type="webcontent" href="wiki_content/notes.html"><file href="wiki_content/notes.html"/><dependency identifierref="r3"/></resource>
    <resource identifier="r2" type="imsqti_xmlv1p2/imscc_xmlv1p1/assessment"><file href="r2/assessment_qti.xml"/></resource>
    <resource identifier="r3" type="webcontent" href="web_resources/er.png"><file href="web_resources/er.png"/></resource>
  </resources>
</manifest>"#;

const NOTES: &str = r#"<html><body><h2>관계 모델</h2><p>A relation is a set of tuples.<script>steal()</script></p><p><img src="$IMS-CC-FILEBASE$/er.png" alt="ER"></p></body></html>"#;

const QUIZ: &str = r#"<questestinterop><assessment ident="a" title="퀴즈 1"><section ident="s"><item ident="q1"><presentation><material><mattext texttype="text/plain">2NF?</mattext></material><response_lid ident="r"><render_choice><response_label ident="c1"><material><mattext>yes</mattext></material></response_label><response_label ident="c2"><material><mattext>no</mattext></material></response_label></render_choice></response_lid></presentation><resprocessing><respcondition><conditionvar><varequal respident="r">c1</varequal></conditionvar><setvar action="Set">100</setvar></respcondition></resprocessing></item></section></assessment></questestinterop>"#;

pub(crate) fn sample_imscc() -> Vec<u8> {
    zip_of(&[
        ("imsmanifest.xml", MANIFEST.as_bytes()),
        ("wiki_content/notes.html", NOTES.as_bytes()),
        ("web_resources/er.png", b"\x89PNG\r\n\x1a\nfake"),
        ("r2/assessment_qti.xml", QUIZ.as_bytes()),
        ("course_settings/canvas_export.txt", b"canvas"),
    ])
}

#[tokio::test]
async fn a_cartridge_becomes_a_private_course_of_chapters_units_quiz_and_files() {
    let ts = Setup::native().start().await.init_basic().await;
    let upload_id = upload(&ts.client, "db101.imscc", &sample_imscc()).await;
    let inspected = inspect(&ts.client, &upload_id).await.value();
    assert_eq!(inspected["sourceProduct"], "Canvas LMS (Common Cartridge)");
    assert_eq!(inspected["targetModules"], json!(["course"]));
    assert_eq!(inspected["estimatedItems"], 2);
    assert_eq!(inspected["attachmentCount"], 1);

    let committed = commit(&ts.client, &json!({ "uploadId": upload_id }))
        .await
        .value();
    let imported = &committed["summary"]["imported"];
    assert_eq!(
        (&imported["courses"], &imported["units"], &imported["files"]),
        (&json!(1), &json!(2), &json!(1)),
        "{committed}"
    );
    let course = &committed["createdContainers"][0];
    assert_eq!(course["kind"], "course");
    assert_eq!(course["title"], "데이터베이스 개론");
    let id = course["id"].as_str().expect("a course id");
    assert_eq!(
        course["path"],
        format!("/w/{}/courses/{id}", crate::common::TEST_WORKSPACE_ID)
    );
    let outline = ts
        .client
        .get(&format!("{TEST_WS}/courses/{id}/units"))
        .await
        .value();
    let text = outline.to_string();
    assert!(
        text.contains("1주차") && text.contains("강의 노트") && text.contains("퀴즈 1"),
        "{text}"
    );

    // Another member of the workspace does not reach the importer's private course.
    let peer = ts.add_user("peer").await;
    peer.get(&format!("{TEST_WS}/courses/{id}/units"))
        .await
        .check_not_found();
    ts.teardown().await;
}

#[tokio::test]
async fn a_manifest_with_a_document_type_or_an_entry_out_of_the_archive_is_refused() {
    let ts = Setup::native().start().await.init_basic().await;
    let containers = count_rows(&ts, "containers").await;
    let xxe = MANIFEST.replace(
        "<manifest identifier",
        "<!DOCTYPE manifest [<!ENTITY e SYSTEM \"file:///etc/passwd\">]><manifest identifier",
    );
    let evil = zip_of(&[
        ("imsmanifest.xml", xxe.as_bytes()),
        ("wiki_content/notes.html", NOTES.as_bytes()),
    ]);
    let upload_id = upload(&ts.client, "evil.imscc", &evil).await;
    let refused = inspect(&ts.client, &upload_id).await;
    refused.check_bad_request();
    assert!(
        refused.error_message().contains("document type"),
        "{}",
        refused.error_message()
    );
    commit(&ts.client, &json!({ "uploadId": upload_id }))
        .await
        .check_bad_request();

    let climbing = zip_of(&[
        ("imsmanifest.xml", MANIFEST.as_bytes()),
        ("../../etc/notes.html", NOTES.as_bytes()),
    ]);
    let upload_id = upload(&ts.client, "climb.imscc", &climbing).await;
    inspect(&ts.client, &upload_id).await.check_bad_request();
    assert_eq!(
        count_rows(&ts, "containers").await,
        containers,
        "nothing is stored"
    );
    ts.teardown().await;
}
