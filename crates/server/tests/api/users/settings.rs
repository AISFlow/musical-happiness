//! The state a client keeps with an account, and what the settings refuse: the state is
//! read and patched by its owner, bounded, and apart from the settings; what is no setting
//! or no value of one is refused.

use reqwest::{Method, StatusCode};
use serde_json::{Value, json};

use super::{CLIENT_STATE, SETTINGS, check_refused_at};
use crate::common::{Client, Setup};

/// The state a client keeps with the account is read and patched through the session:
/// the answer to both is an object, the value of every entry by its name. No path names
/// the user whose state it is.
#[tokio::test]
async fn client_state_is_read_and_patched_by_its_owner() {
    let th = Setup::native().start().await.init_basic().await;
    let user1 = th.client.me().await.id;
    let user2 = th.client2.me().await.id;
    let state_of = async |client: &Client| client.get(CLIENT_STATE).await.value();
    assert_eq!(state_of(&th.client).await, json!({}), "a new user has none");

    let first = json!({"theme": "dark", "welcomePageViewed": "1"});
    let patch = json!({"updatedFields": first});
    let after = th.client.patch(CLIENT_STATE, &patch).await;
    after.check_ok();
    assert_eq!(after.value(), first, "the answer is all of the state");
    assert_eq!(state_of(&th.client).await, first, "as stored");
    let patch = json!({"deletedFields": ["theme"]});
    let after = th.client.patch(CLIENT_STATE, &patch).await.value();
    assert_eq!(after, json!({"welcomePageViewed": "1"}), "one is left");

    // Each user has their own, and nobody reads it without a session.
    assert_eq!(state_of(&th.client2).await, json!({}), "of another user");
    let nobody = th.anonymous();
    nobody.get(CLIENT_STATE).await.check_unauthorized();
    let response = nobody.patch(CLIENT_STATE, &patch).await;
    response.check_unauthorized();
    // The state is patched: the other methods are not allowed on its path.
    let response = th.client.put(CLIENT_STATE, &patch).await;
    response.check_error(StatusCode::METHOD_NOT_ALLOWED, "method not allowed");

    // The paths that name a user are no routes: not for the user's own identifier, not
    // for another user's, not for the identifier of nobody.
    let patch = json!({"updatedFields": {"theme": "light"}});
    let (not_found, no_route) = (StatusCode::NOT_FOUND, "route not found");
    for user in [user1.as_str(), user2.as_str(), "nobody"] {
        for last in ["config", "client-state"] {
            let route = format!("/users/{user}/{last}");
            let response = th.client.put(&route, &patch).await;
            response.check_error(not_found, no_route);
            let response = th.client.patch(&route, &patch).await;
            response.check_error(not_found, no_route);
        }
    }
    let response = th.client.get("/users/me/config").await;
    response.check_error(not_found, no_route);
    for client in [&th.client, &th.client2] {
        let theme = state_of(client).await.get("theme").cloned();
        assert_eq!(theme, None, "none of these stored anything");
    }
    th.teardown().await;
}

/// The settings are a closed set, and so are their values. What is no setting, and what
/// is no value of one, is refused with the member that is wrong, and changes nothing:
/// not even the valid members of the same request.
#[tokio::test]
async fn settings_refuse_what_is_no_setting_or_no_value_of_one() {
    let th = Setup::native().start().await.init_basic().await;
    let client = &th.client;
    let before = json!({"density": "comfortable"});
    let before = client.patch(SETTINGS, &before).await.value();
    for (body, field) in [
        (json!({"timeZone": "Mars/Olympus_Mons"}), "timeZone"),
        (json!({"timeZone": "asia/seoul"}), "timeZone"),
        (json!({"timeZone": ""}), "timeZone"),
        (json!({"weekStart": "tuesday"}), "weekStart"),
        (json!({"hourCycle": "h24"}), "hourCycle"),
        (json!({"theme": "sepia"}), "theme"),
        (json!({"theme": "Dark"}), "theme"),
        (json!({"cardOpen": "auto"}), "cardOpen"),
        (json!({"density": "cozy"}), "density"),
        (json!({"haptics": "true"}), "haptics"),
        (json!({"haptics": 1}), "haptics"),
        (json!({"notifyComments": "off"}), "notifyComments"),
        (json!({"notifyMentions": 0}), "notifyMentions"),
        (json!({"notifyAutomations": "off"}), "notifyAutomations"),
        (json!({"language": "Korean language"}), "language"),
        (json!({"language": ""}), "language"),
        (json!({"language": "ko_KR"}), "language"),
        (json!({"language": "Auto"}), "language"),
        (json!({"language": "en-US-US"}), "language"),
        (json!({"language": 82}), "language"),
        (json!({"theme": 3}), "theme"),
        (json!({"locale": "ko"}), "locale"),
        (json!({"timezone": "auto"}), "timezone"),
        (json!({"density": "compact", "theme": "sepia"}), "theme"),
    ] {
        let response = client.patch(SETTINGS, &body).await;
        check_refused_at(&response, &format!("/{field}"), &body.to_string());
    }
    let response = client.patch(SETTINGS, &json!({"cardOpen": "auto"})).await;
    let message = "cardOpen must be one of \"center\", \"side\", \"full\"";
    response.check_error(StatusCode::BAD_REQUEST, message);
    let response = client.patch(SETTINGS, &json!({"locale": "ko"})).await;
    let unknown = json!([{"pointer": "/locale", "reason": "unknown"}]);
    assert_eq!(response.value()["errors"], unknown);
    for body in ["[]", "null", "5", "{"] {
        let response = client.send_raw_body(Method::PATCH, SETTINGS, body).await;
        response.check_bad_request();
    }
    assert_eq!(client.get(SETTINGS).await.value(), before, "unchanged");
    // Names the time zone database keeps for compatibility are names, kept as given.
    let old_name = json!({"timeZone": "Asia/Calcutta"});
    let kept = client.patch(SETTINGS, &old_name).await.value();
    assert_eq!(kept["timeZone"], "Asia/Calcutta");
    th.teardown().await;
}

/// The bag of client state takes names and values the server does not know, within
/// bounds: the characters and length of a name, the size of a value, and how many
/// entries there are. A setting and an entry of the bag do not touch each other.
#[tokio::test]
async fn client_state_is_bounded_and_apart_from_the_settings() {
    let th = Setup::native().start().await.init_basic().await;
    let set = async |updated: Value| {
        let patch = json!({"updatedFields": updated});
        th.client.patch(CLIENT_STATE, &patch).await
    };
    let bag = json!({"theme": "of-the-client", "tour.step-1_x": "1"});
    set(bag.clone()).await.check_ok();
    let settings = th.client.get(SETTINGS).await.value();
    assert_eq!(
        settings["theme"], "auto",
        "an entry of the bag is no setting"
    );
    let dark = json!({"theme": "dark"});
    th.client.patch(SETTINGS, &dark).await.check_ok();
    let after = th.client.get(CLIENT_STATE).await.value();
    assert_eq!(after, bag, "the bag is untouched by the setting");

    for name in ["", "with space", "키", "a/b", &"n".repeat(65)] {
        let response = set(json!({name: "v"})).await;
        // The entry itself, its name written as a JSON Pointer writes it.
        let place = format!("/updatedFields/{}", name.replace('/', "~1"));
        check_refused_at(&response, &place, name);
    }
    let largest = json!({"n".repeat(64): "v".repeat(4096)});
    set(largest).await.check_ok();
    let response = set(json!({"big": "v".repeat(4097)})).await;
    let message = "the value of an entry is at most 4096 bytes";
    response.check_error(StatusCode::BAD_REQUEST, message);

    // The bag holds a hundred entries; three are there.
    let many: serde_json::Map<String, Value> = (0..97)
        .map(|index| (format!("entry-{index}"), json!("v")))
        .collect();
    set(many.into()).await.check_ok();
    let response = set(json!({"entry-97": "v"})).await;
    let message = "a user keeps at most 100 entries of client state";
    response.check_error(StatusCode::BAD_REQUEST, message);
    assert_eq!(response.value()["limit"], 100, "the limit is told");
    let kept = th.client.get(CLIENT_STATE).await.value();
    let kept = kept.as_object().map(serde_json::Map::len);
    assert_eq!(kept, Some(100), "the refused entry was not stored");
    th.teardown().await;
}
