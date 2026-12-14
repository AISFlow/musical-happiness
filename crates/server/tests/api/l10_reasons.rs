//! API integration tests verifying actionable L10 `Problem.reason` codes and field/parameter
//! pointers across client refusals.

use fvoci_model::appearance::COVER_MAX_BYTES;
use fvoci_model::catalog::CATALOG_COVER_MAX_BYTES;
use fvoci_model::knowledge::CANVAS_IMPORT_MAX_BYTES;
use reqwest::header::CONTENT_TYPE;
use reqwest::{Method, StatusCode};
use serde_json::{Value, json};

use crate::common::{ApiResponse, Client, ROOT_WS, Setup};
use crate::own_space::own_workspace;

#[track_caller]
fn assert_reason(response: &ApiResponse, status: StatusCode, reason: &str) {
    response.check_status(status);
    let body = response.value();
    assert_eq!(body["reason"], json!(reason), "{body}");
    assert_eq!(
        body["type"],
        json!(format!("/problems/{}", reason.replace('_', "-"))),
        "{body}"
    );
}

#[tokio::test]
async fn appearance_cover_and_canvas_import_report_format_and_size_reasons() {
    let th = Setup::native().start().await.init_basic().await;
    let board: Value = th
        .client
        .post(
            &format!("{ROOT_WS}/boards"),
            &json!({"visibility": "private", "title": "Cover Board"}),
        )
        .await
        .created_json();
    let board_id = board["id"].as_str().expect("board id");

    // Appearance cover: non-raster SVG -> 400 unsupported_image_format.
    let svg_form = reqwest::multipart::Form::new().part(
        "file",
        reqwest::multipart::Part::bytes(b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>".to_vec())
            .file_name("cover.svg"),
    );
    let bad_cover = Client::send(
        th.client
            .request(
                Method::PUT,
                &format!("{ROOT_WS}/appearances/container/{board_id}/cover"),
            )
            .multipart(svg_form),
    )
    .await;
    assert_reason(
        &bad_cover,
        StatusCode::BAD_REQUEST,
        "unsupported_image_format",
    );

    // Appearance cover: oversized valid PNG header -> 413 file_too_large.
    let over_cover = usize::try_from(COVER_MAX_BYTES).expect("cover max fits usize") + 1;
    let mut big_png = vec![0_u8; over_cover];
    big_png[..16].copy_from_slice(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR");
    let huge_form = reqwest::multipart::Form::new().part(
        "file",
        reqwest::multipart::Part::bytes(big_png).file_name("big.png"),
    );
    let huge_cover = Client::send(
        th.client
            .request(
                Method::PUT,
                &format!("{ROOT_WS}/appearances/container/{board_id}/cover"),
            )
            .multipart(huge_form),
    )
    .await;
    assert_reason(&huge_cover, StatusCode::PAYLOAD_TOO_LARGE, "file_too_large");

    // Canvas import over limit -> 413 file_too_large.
    let huge_canvas = Client::send(
        th.client
            .request(
                Method::POST,
                &format!("{ROOT_WS}/boards/{board_id}/import-canvas"),
            )
            .header(CONTENT_TYPE, "application/json")
            .body(vec![b' '; CANVAS_IMPORT_MAX_BYTES + 1]),
    )
    .await;
    assert_reason(
        &huge_canvas,
        StatusCode::PAYLOAD_TOO_LARGE,
        "file_too_large",
    );

    th.teardown().await;
}

#[tokio::test]
async fn catalog_cover_reports_format_and_size_reasons() {
    let th = Setup::native().start().await.init_basic().await;
    let catalog: Value = th
        .client
        .post(
            &format!("{ROOT_WS}/catalogs"),
            &json!({"title": "Cafes", "category": "cafe_drink"}),
        )
        .await
        .created_json();
    let cat_id = catalog["id"].as_str().expect("catalog id");
    let entry: Value = th
        .client
        .post(
            &format!("{ROOT_WS}/catalogs/{cat_id}/entries"),
            &json!({"title": "Item"}),
        )
        .await
        .created_json();
    let entry_id = entry["id"].as_str().expect("entry id");
    let cover_url = format!("{ROOT_WS}/catalogs/{cat_id}/entries/{entry_id}/cover");

    let bad_cat_cover = Client::send(
        th.client
            .request(Method::PUT, &cover_url)
            .header(CONTENT_TYPE, "image/svg+xml")
            .body(b"<svg/>".to_vec()),
    )
    .await;
    assert_reason(
        &bad_cat_cover,
        StatusCode::UNPROCESSABLE_ENTITY,
        "unsupported_image_format",
    );

    let over_cat = usize::try_from(CATALOG_COVER_MAX_BYTES).expect("catalog max fits usize") + 1;
    let huge_cat_cover = Client::send(
        th.client
            .request(Method::PUT, &cover_url)
            .header(CONTENT_TYPE, "image/png")
            .header(reqwest::header::EXPECT, "100-continue")
            .body(vec![0_u8; over_cat]),
    )
    .await;
    assert_reason(
        &huge_cat_cover,
        StatusCode::PAYLOAD_TOO_LARGE,
        "file_too_large",
    );

    th.teardown().await;
}

#[tokio::test]
async fn unjoined_open_course_personal_writes_report_join_required() {
    let th = Setup::native().start().await.init_basic().await;
    let (owner, reader) = (&th.client, &th.client2);

    let course: Value = owner
        .post(
            &format!("{ROOT_WS}/courses"),
            &json!({"visibility": "open", "minimumRole": "viewer", "title": "Open Course"}),
        )
        .await
        .created_json();
    let course_id = course["id"].as_str().expect("course id");
    let unit: Value = owner
        .post(
            &format!("{ROOT_WS}/courses/{course_id}/units"),
            &json!({"title": "Unit 1"}),
        )
        .await
        .created_json();
    let unit_id = unit["id"].as_str().expect("unit id");
    let exam: Value = owner
        .post(
            &format!("{ROOT_WS}/courses/{course_id}/exams"),
            &json!({"title": "Midterm", "examDate": "2026-10-15", "maxScore": 100.0}),
        )
        .await
        .created_json();
    let exam_id = exam["id"].as_str().expect("exam id");

    let put_score = reader
        .put(
            &format!("{ROOT_WS}/courses/{course_id}/exams/{exam_id}/my-score"),
            &json!({"score": 90.0}),
        )
        .await;
    assert_reason(&put_score, StatusCode::FORBIDDEN, "join_required");

    let del_score = reader
        .delete(&format!(
            "{ROOT_WS}/courses/{course_id}/exams/{exam_id}/my-score"
        ))
        .await;
    assert_reason(&del_score, StatusCode::FORBIDDEN, "join_required");

    let sched = reader
        .put(
            &format!("{ROOT_WS}/courses/{course_id}/units/{unit_id}/schedule"),
            &json!({"plannedDate": "2026-10-20"}),
        )
        .await;
    assert_reason(&sched, StatusCode::FORBIDDEN, "join_required");

    let redist = reader
        .post(
            &format!("{ROOT_WS}/courses/{course_id}/my-schedule/redistribute"),
            &json!({"startDate": "2026-10-10", "endDate": "2026-11-10"}),
        )
        .await;
    assert_reason(&redist, StatusCode::FORBIDDEN, "join_required");

    let review = reader
        .post(
            &format!("{ROOT_WS}/courses/{course_id}/units/{unit_id}/reviews"),
            &json!({"dueDate": "2026-10-20"}),
        )
        .await;
    assert_reason(&review, StatusCode::FORBIDDEN, "join_required");

    let progress = reader
        .put(
            &format!("{ROOT_WS}/courses/{course_id}/units/{unit_id}/progress"),
            &json!({"completed": true}),
        )
        .await;
    assert_reason(&progress, StatusCode::FORBIDDEN, "join_required");

    th.teardown().await;
}

#[tokio::test]
async fn workspace_container_policy_refusals_report_actionable_reasons() {
    let th = Setup::local_mode().start().await.init_basic().await;
    let admin = &th.client;

    // 1. template_not_joinable on open template join.
    let template: Value = admin
        .post(
            &format!("{ROOT_WS}/boards"),
            &json!({"visibility": "open", "isTemplate": true, "title": "Open Template"}),
        )
        .await
        .created_json();
    let template_id = template["id"].as_str().expect("template id");
    let join_tpl = th
        .client2
        .post_empty(&format!("{ROOT_WS}/containers/{template_id}/join"))
        .await;
    assert_reason(&join_tpl, StatusCode::FORBIDDEN, "template_not_joinable");

    // 2. guest_invitations_disabled when workspace disables guest invitations.
    let board: Value = admin
        .post(
            &format!("{ROOT_WS}/boards"),
            &json!({"visibility": "private", "title": "Guest Board"}),
        )
        .await
        .created_json();
    let board_id = board["id"].as_str().expect("board id");
    admin
        .put(
            &format!("{ROOT_WS}/guest-invitations"),
            &json!({"enabled": false}),
        )
        .await
        .check_ok();
    let guest_inv = admin
        .post(
            &format!("{ROOT_WS}/invitations"),
            &json!({"role": "guest", "containerId": board_id}),
        )
        .await;
    assert_reason(
        &guest_inv,
        StatusCode::FORBIDDEN,
        "guest_invitations_disabled",
    );

    // 3. archive_unsupported_kind on trip archive and markdown export.
    let trip: Value = admin
        .post(
            &format!("{ROOT_WS}/trips"),
            &json!({"visibility": "private", "title": "Trip"}),
        )
        .await
        .created_json();
    let trip_id = trip["id"].as_str().expect("trip id");
    let trip_archive = admin
        .get(&format!("{ROOT_WS}/containers/{trip_id}/archive/export"))
        .await;
    assert_reason(
        &trip_archive,
        StatusCode::BAD_REQUEST,
        "archive_unsupported_kind",
    );
    let trip_markdown = admin
        .get(&format!("{ROOT_WS}/containers/{trip_id}/markdown/export"))
        .await;
    assert_reason(
        &trip_markdown,
        StatusCode::BAD_REQUEST,
        "archive_unsupported_kind",
    );

    th.teardown().await;
}

#[tokio::test]
async fn personal_space_and_account_refusals_report_actionable_reasons() {
    let th = Setup::local_mode().start().await.init_basic().await;
    let admin = &th.client;

    // 1. personal_space_only on Day One format posted to generic workspace archive import.
    let dayone = admin
        .post(
            &format!("{ROOT_WS}/archive/import"),
            &json!({"uploadId": "dummy", "format": "dayone"}),
        )
        .await;
    assert_reason(&dayone, StatusCode::FORBIDDEN, "personal_space_only");

    // 2. personal_space_not_publishable on publishing a personal-space board as a site.
    let own_ws = own_workspace(admin).await.id;
    let own_board: Value = admin
        .post(
            &format!("/w/{own_ws}/boards"),
            &json!({"visibility": "private", "title": "Own Board"}),
        )
        .await
        .created_json();
    let own_board_id = own_board["id"].as_str().expect("own board id");
    let publish_own = admin
        .put(
            &format!("/w/{own_ws}/containers/{own_board_id}/public-site"),
            &json!({"slug": "own-space-site", "enabled": true}),
        )
        .await;
    assert_reason(
        &publish_own,
        StatusCode::FORBIDDEN,
        "personal_space_not_publishable",
    );

    // 3. account_deletion_not_pending on cancelling deletion for an active account.
    let cancel_del = admin.delete("/users/me/deletion").await;
    assert_reason(
        &cancel_del,
        StatusCode::CONFLICT,
        "account_deletion_not_pending",
    );

    th.teardown().await;
}

#[tokio::test]
async fn oidc_query_and_workspace_users_batch_report_structured_places_and_limits() {
    let th = Setup::native().start().await.init_basic().await;
    let anon = th.anonymous();

    for path in ["/auth/oidc/start", "/auth/oidc/held/carry-over"] {
        let missing_org = anon.post(path, &json!({})).await;
        missing_org.check_bad_request();
        assert_eq!(
            missing_org.refused_places(),
            vec!["parameter org".to_owned()],
            "{path}: {}",
            missing_org.value()
        );
    }

    let empty_ids = th
        .client
        .post(&format!("{ROOT_WS}/users"), &json!([]))
        .await;
    empty_ids.check_bad_request();
    assert_eq!(
        empty_ids.value()["errors"],
        json!([{"pointer": "", "reason": "too_short"}]),
        "{}",
        empty_ids.value()
    );

    let too_many: Vec<String> = (0..201).map(|i| format!("u-{i}")).collect();
    let over_cap = th
        .client
        .post(&format!("{ROOT_WS}/users"), &json!(too_many))
        .await;
    over_cap.check_bad_request();
    assert_eq!(
        over_cap.value()["errors"],
        json!([{"pointer": "", "reason": "too_long"}]),
        "{}",
        over_cap.value()
    );
    assert_eq!(
        over_cap.value()["limit"],
        json!(200),
        "{}",
        over_cap.value()
    );

    th.teardown().await;
}
