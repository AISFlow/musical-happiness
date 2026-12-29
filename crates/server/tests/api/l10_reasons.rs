//! API integration tests verifying actionable L10 `Problem.reason` codes and field/parameter
//! pointers across client refusals.

use fvoci_model::appearance::COVER_MAX_BYTES;
use fvoci_model::catalog::CATALOG_COVER_MAX_BYTES;
use fvoci_model::knowledge::CANVAS_IMPORT_MAX_BYTES;
use reqwest::header::{CONTENT_TYPE, EXPECT};
use reqwest::multipart::{Form, Part};
use reqwest::{Method, StatusCode};
use serde_json::json;

use crate::common::{ApiResponse, Client, Setup};
use crate::own_space::own_workspace;
use crate::steps::Steps;

#[track_caller]
fn assert_reason(response: &ApiResponse, status: u16, reason: &str) {
    response.check_status(StatusCode::from_u16(status).expect("a status"));
    let body = response.value();
    assert_eq!(body["reason"], json!(reason), "{body}");
    let kind = format!("/problems/{}", reason.replace('_', "-"));
    assert_eq!(body["type"], json!(kind), "{body}");
}

/// What a step is told when it is refused with `status` for `reason`: the reason and the
/// type of the problem.
fn refused(status: u16, reason: &str) -> String {
    let kind = reason.replace('_', "-");
    format!(r#"{status} | because {reason} | /type is "/problems/{kind}""#)
}

#[tokio::test]
async fn appearance_cover_and_canvas_import_report_format_and_size_reasons() {
    let th = Setup::native().start().await.init_basic().await;
    let mut steps = Steps::of(&th);
    let board = r#"POST {root}/boards {"visibility": "private", "title": "Cover Board"}
    => 201 | board=/id"#;
    steps.run(board).await;
    let cover = steps.filled("{root}/appearances/container/{board}/cover");

    // Appearance cover: non-raster SVG -> 400 unsupported_image_format.
    let svg = Part::bytes(b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>".to_vec());
    let svg_form = Form::new().part("file", svg.file_name("cover.svg"));
    let bad_cover = th.client.request(Method::PUT, &cover).multipart(svg_form);
    let bad_cover = Client::send(bad_cover).await;
    assert_reason(&bad_cover, 400, "unsupported_image_format");

    // Appearance cover: oversized valid PNG header -> 413 file_too_large.
    let over_cover = usize::try_from(COVER_MAX_BYTES).expect("cover max fits usize") + 1;
    let mut big_png = vec![0_u8; over_cover];
    big_png[..16].copy_from_slice(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR");
    let huge_form = Form::new().part("file", Part::bytes(big_png).file_name("big.png"));
    let huge_cover = th.client.request(Method::PUT, &cover).multipart(huge_form);
    let huge_cover = Client::send(huge_cover).await;
    assert_reason(&huge_cover, 413, "file_too_large");

    // Canvas import over limit -> 413 file_too_large.
    let canvas = steps.filled("{root}/boards/{board}/import-canvas");
    let huge_canvas = th.client.request(Method::POST, &canvas);
    let huge_canvas = huge_canvas.header(CONTENT_TYPE, "application/json");
    let huge_canvas = huge_canvas.body(vec![b' '; CANVAS_IMPORT_MAX_BYTES + 1]);
    let huge_canvas = Client::send(huge_canvas).await;
    assert_reason(&huge_canvas, 413, "file_too_large");

    th.teardown().await;
}

#[tokio::test]
async fn catalog_cover_reports_format_and_size_reasons() {
    let th = Setup::native().start().await.init_basic().await;
    let mut steps = Steps::of(&th);
    let made = r#"
POST {root}/catalogs {"title": "Cafes", "category": "cafe_drink"} => 201 | catalog=/id
POST {root}/catalogs/{catalog}/entries {"title": "Item"} => 201 | entry=/id"#;
    steps.run(made).await;
    let cover_url = steps.filled("{root}/catalogs/{catalog}/entries/{entry}/cover");

    let bad_cat_cover = th.client.request(Method::PUT, &cover_url);
    let bad_cat_cover = bad_cat_cover.header(CONTENT_TYPE, "image/svg+xml");
    let bad_cat_cover = Client::send(bad_cat_cover.body(b"<svg/>".to_vec())).await;
    assert_reason(&bad_cat_cover, 422, "unsupported_image_format");

    let over_cat = usize::try_from(CATALOG_COVER_MAX_BYTES).expect("catalog max fits usize") + 1;
    let huge_cat_cover = th.client.request(Method::PUT, &cover_url);
    let huge_cat_cover = huge_cat_cover.header(CONTENT_TYPE, "image/png");
    let huge_cat_cover = huge_cat_cover.header(EXPECT, "100-continue");
    let huge_cat_cover = Client::send(huge_cat_cover.body(vec![0_u8; over_cat])).await;
    assert_reason(&huge_cat_cover, 413, "file_too_large");

    th.teardown().await;
}

#[tokio::test]
async fn unjoined_open_course_personal_writes_report_join_required() {
    let th = Setup::native().start().await.init_basic().await;
    let mut steps = Steps::of(&th);
    let made = r#"
POST {root}/courses {"visibility": "open", "minimumRole": "viewer", "title": "Open Course"}
    => 201 | course=/id
POST {root}/courses/{course}/units {"title": "Unit 1"} => 201 | unit=/id
POST {root}/courses/{course}/exams {"title": "Midterm", "examDate": "2026-10-15", "maxScore": 100.0}
    => 201 | exam=/id"#;
    steps.run(made).await;
    steps.name("at", steps.filled("{root}/courses/{course}"));

    let asked = r#"
member: PUT {at}/exams/{exam}/my-score {"score": 90.0} => JOIN
member: DELETE {at}/exams/{exam}/my-score => JOIN
member: PUT {at}/units/{unit}/schedule {"plannedDate": "2026-10-20"} => JOIN
member: POST {at}/my-schedule/redistribute {"startDate": "2026-10-10", "endDate": "2026-11-10"}
    => JOIN
member: POST {at}/units/{unit}/reviews {"dueDate": "2026-10-20"} => JOIN
member: PUT {at}/units/{unit}/progress {"completed": true} => JOIN"#;
    let join = refused(403, "join_required");
    steps.run(&asked.replace("JOIN", &join)).await;

    th.teardown().await;
}

#[tokio::test]
async fn workspace_container_policy_refusals_report_actionable_reasons() {
    let th = Setup::local_mode().start().await.init_basic().await;
    let mut steps = Steps::of(&th);
    let asked = r#"
# 1. template_not_joinable on open template join.
POST {root}/boards {"visibility": "open", "isTemplate": true, "title": "Open Template"}
    => 201 | template=/id
member: POST {root}/containers/{template}/join => TEMPLATE
# 2. guest_invitations_disabled when workspace disables guest invitations.
POST {root}/boards {"visibility": "private", "title": "Guest Board"} => 201 | board=/id
PUT {root}/guest-invitations {"enabled": false} => 200
POST {root}/invitations {"role": "guest", "containerId": "{board}"} => GUESTS
# 3. archive_unsupported_kind on trip archive and markdown export.
POST {root}/trips {"visibility": "private", "title": "Trip"} => 201 | trip=/id
GET {root}/containers/{trip}/archive/export => KIND
GET {root}/containers/{trip}/markdown/export => KIND"#;
    let asked = asked
        .replace("TEMPLATE", &refused(403, "template_not_joinable"))
        .replace("GUESTS", &refused(403, "guest_invitations_disabled"))
        .replace("KIND", &refused(400, "archive_unsupported_kind"));
    steps.run(&asked).await;

    th.teardown().await;
}

#[tokio::test]
async fn personal_space_and_account_refusals_report_actionable_reasons() {
    let th = Setup::local_mode().start().await.init_basic().await;
    let mut steps = Steps::of(&th);

    // 1. personal_space_only on Day One format posted to generic workspace archive import.
    let dayone = r#"POST {root}/archive/import {"uploadId": "dummy", "format": "dayone"} => "#;
    let dayone = format!("{dayone}{}", refused(403, "personal_space_only"));
    steps.run(&dayone).await;

    let own_ws = own_workspace(&th.client).await.id;
    steps.name("own", format!("/w/{own_ws}"));
    let asked = r#"
# 2. personal_space_not_publishable on publishing a personal-space board as a site.
POST {own}/boards {"visibility": "private", "title": "Own Board"} => 201 | own-board=/id
PUT {own}/containers/{own-board}/public-site {"slug": "own-space-site", "enabled": true}
    => SPACE
# 3. account_deletion_not_pending on cancelling deletion for an active account.
DELETE /users/me/deletion => PENDING"#;
    let asked = asked
        .replace("SPACE", &refused(403, "personal_space_not_publishable"))
        .replace("PENDING", &refused(409, "account_deletion_not_pending"));
    steps.run(&asked).await;

    th.teardown().await;
}

#[tokio::test]
async fn oidc_query_and_workspace_users_batch_report_structured_places_and_limits() {
    let th = Setup::native().start().await.init_basic().await;
    let anon = th.anonymous();

    for path in ["/auth/oidc/start", "/auth/oidc/held/carry-over"] {
        let missing_org = anon.post(path, &json!({})).await;
        missing_org.check_bad_request();
        let places = missing_org.refused_places();
        assert_eq!(places, ["parameter org"], "{path}: {}", missing_org.value());
    }

    let mut steps = Steps::of(&th);
    let too_many: Vec<String> = (0..201).map(|i| format!("u-{i}")).collect();
    steps.name("many", json!(too_many).to_string());
    let asked = r#"
POST {root}/users [] => 400 | /errors is [{"pointer": "", "reason": "too_short"}]
POST {root}/users {many} => 400 | /errors is [{"pointer": "", "reason": "too_long"}]
    | /limit is 200"#;
    steps.run(asked).await;

    th.teardown().await;
}
