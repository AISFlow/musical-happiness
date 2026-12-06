//! The name a calendar feed is offered under: shown inline, under one name in both
//! parameters of its `Content-Disposition`, as every download is.

use fvoci_model::IssuedCalendarFeed;
use reqwest::StatusCode;
use serde_json::json;

use crate::common::Setup;

#[tokio::test]
async fn a_calendar_feed_is_shown_under_its_name() {
    let th = Setup::local_mode().start().await.init_basic().await;
    let issued: IssuedCalendarFeed = th
        .client
        .post("/users/me/calendar-feed", &json!({}))
        .await
        .created_json();
    let at = issued
        .https_url
        .find("/api/v1/calendar/")
        .expect("the feed's path");
    let response = reqwest::get(format!("{}{}", th.base_url, &issued.https_url[at..]))
        .await
        .expect("the feed");
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers()["content-disposition"],
        "inline; filename=\"fvoci.ics\"; filename*=UTF-8''fvoci.ics"
    );
}
