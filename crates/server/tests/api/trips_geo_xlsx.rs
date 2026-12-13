//! Integration tests for `ContainerKind::Trip` geo proxy, BYOK encryption,
//! `OrgKind::Personal` privacy boundary, `Diary` isolation and hourly rate limits.

use fvoci_model::{
    AuditAction, AuditRecord, Container, GeoKeySource, OrgGeoSettingsView, OrgKind,
    TripComputeRouteResponse, TripLocationSource, TripParsedLocation, TripPlacesSearchResponse,
    TripRouteSource, UserWorkspace,
};
use fvoci_server::config::Configuration;
use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::common::{Client, ROOT_WS, Setup};
use crate::fake_geo::{FakeGeo, OPERATOR_GEO_KEY};
use crate::oidc::{org_of, secret_key};

const ORG_BYOK_KEY: &str = "AIzaSyOrgByokSecretKey9876543210";

fn with_secret_key(config: &mut Configuration) {
    config.secret_key = Some(secret_key());
}

async fn create_trip(client: &Client, ws: &str, title: &str) -> Container {
    client
        .post(
            &format!("{ws}/trips"),
            &json!({ "visibility": "private", "title": title }),
        )
        .await
        .created_json()
}

async fn personal_ws_path(client: &Client) -> String {
    let list: Vec<UserWorkspace> = client.get("/users/me/workspaces").await.ok_json();
    let own = list
        .into_iter()
        .find(|w| w.kind == OrgKind::Personal)
        .expect("personal workspace");
    format!("/w/{}", own.id)
}

#[tokio::test]
async fn org_geo_settings_byok_sealing_and_proxy_flow() {
    let fake_geo = FakeGeo::start().await;
    let ts = Setup::local_mode()
        .geo(fake_geo.settings_without_operator_key())
        .configure(with_secret_key)
        .start()
        .await
        .init_basic()
        .await;
    let org_id = org_of(&ts).await;
    let trip = create_trip(&ts.client, ROOT_WS, "Geo Proxy Trip").await;
    let base = format!("{ROOT_WS}/trips/{}", trip.id);

    // Unconfigured: GET shows none, compute-route degrades to Haversine, places-search -> 503
    let initial: OrgGeoSettingsView = ts
        .client
        .get(&format!("/org/{org_id}/geo-settings"))
        .await
        .ok_json();
    assert_eq!(initial.effective_source, GeoKeySource::None, "no key yet");
    let haversine: TripComputeRouteResponse = ts
        .client
        .post(
            &format!("{base}/geo/compute-route"),
            &json!({
                "origin": { "lat": 36.1147, "lng": -115.1728 },
                "destination": { "lat": 36.0617, "lng": -112.1079 },
                "transitMode": "drive",
            }),
        )
        .await
        .ok_json();
    assert_eq!(
        haversine.source,
        TripRouteSource::HaversineEstimate,
        "fallback"
    );
    assert!(
        fake_geo.requests().is_empty(),
        "zero outbound calls without key"
    );
    let unconf = ts
        .client
        .post(
            &format!("{base}/geo/places-search"),
            &json!({ "query": "Mather" }),
        )
        .await;
    unconf.check_status(StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(unconf.error_reason(), "geo_not_configured", "reason");

    // Store BYOK key sealed with AES-256-GCM; plaintext key never returned or audited
    let put_resp = ts
        .client
        .put(
            &format!("/org/{org_id}/geo-settings"),
            &json!({ "enabled": true, "apiKey": ORG_BYOK_KEY }),
        )
        .await;
    assert!(!put_resp.text().contains(ORG_BYOK_KEY), "key never echoed");
    let saved: OrgGeoSettingsView = put_resp.ok_json();
    assert!(saved.has_org_api_key, "org key stored");
    assert_eq!(saved.key_hint, "…3210", "masked 4-char suffix");
    assert_eq!(saved.effective_source, GeoKeySource::Org, "org source");
    let audit: Vec<AuditRecord> = ts
        .client
        .get(&format!("/org/{org_id}/audit"))
        .await
        .ok_json();
    let geo_entry = audit
        .iter()
        .find(|a| a.action == AuditAction::OrgGeoUpdated)
        .expect("audit recorded");
    assert_eq!(
        geo_entry.changes,
        [
            fvoci_model::AuditSettingChange::Enabled,
            fvoci_model::AuditSettingChange::KeySet,
        ],
        "typed changes recorded without key"
    );
    let serialized = serde_json::to_string(geo_entry).expect("JSON");
    assert!(!serialized.contains(ORG_BYOK_KEY), "key never audited");

    verify_byok_proxy_calls(&ts.client, &base).await;
    assert!(
        fake_geo
            .requests()
            .iter()
            .all(|r| r.api_key.as_deref() == Some(ORG_BYOK_KEY)),
        "all 3 proxy calls used BYOK key"
    );

    // DELETE resets BYOK key cleanly
    let reset: OrgGeoSettingsView = ts
        .client
        .delete(&format!("/org/{org_id}/geo-settings"))
        .await
        .ok_json();
    assert!(!reset.has_org_api_key, "org key cleared");
    assert_eq!(
        reset.effective_source,
        GeoKeySource::None,
        "reverted to none"
    );

    ts.teardown().await;
}

async fn verify_byok_proxy_calls(client: &Client, base: &str) {
    let places: TripPlacesSearchResponse = client
        .post(
            &format!("{base}/geo/places-search"),
            &json!({ "query": "Mather Point" }),
        )
        .await
        .ok_json();
    assert_eq!(places.places.len(), 1, "mock place returned");
    assert_eq!(
        places.places[0].google_place_id, "ChIJ_synthetic_place_1",
        "place id"
    );

    let route: TripComputeRouteResponse = client
        .post(
            &format!("{base}/geo/compute-route"),
            &json!({
                "origin": { "lat": 36.1147, "lng": -115.1728 },
                "destination": { "lat": 36.0617, "lng": -112.1079 },
                "transitMode": "drive",
            }),
        )
        .await
        .ok_json();
    assert_eq!(
        route.source,
        TripRouteSource::GoogleRoutes,
        "Google Routes used"
    );
    assert_eq!(route.transit_minutes, 90, "5400s => 90m");

    let day: fvoci_model::TripNote = client
        .post(
            &format!("{base}/notes"),
            &json!({ "title": "Canyon", "dayDate": "2026-08-15" }),
        )
        .await
        .created_json();
    crate::trips::write_lines(client, base, &day, &["Mather Point 36.0617, -112.1079"]).await;
    let map = client
        .get(&format!(
            "{base}/geo/static-map?day=2026-08-15&width=500&height=320"
        ))
        .await;
    map.check_ok();
    assert_eq!(map.header("content-type"), "image/png", "PNG type");
    assert_eq!(
        map.header("cache-control"),
        "private, max-age=3600",
        "private 1h cache"
    );
    assert!(
        map.body.starts_with(b"\x89PNG\r\n\x1a\n"),
        "PNG magic bytes"
    );
}

#[tokio::test]
async fn personal_space_default_block_diary_isolation_and_operator_rate_limit() {
    let fake_geo = FakeGeo::start().await;
    let mut geo_settings = fake_geo.settings();
    geo_settings.geo_requests_per_user_hour = 2;
    let ts = Setup::local_mode()
        .geo(geo_settings)
        .start()
        .await
        .init_basic()
        .await;
    let own_ws = personal_ws_path(&ts.client).await;
    let trip = create_trip(&ts.client, &own_ws, "Personal Solo Trip").await;
    let base = format!("{own_ws}/trips/{}", trip.id);

    // Personal space defaults allow_external_geo = false
    let snap: Value = ts.client.get(&base).await.ok_json();
    assert_eq!(
        snap["settings"]["allowExternalGeo"], false,
        "personal opt-out default"
    );
    let blocked = ts
        .client
        .post(
            &format!("{base}/geo/places-search"),
            &json!({ "query": "Seoul" }),
        )
        .await;
    blocked.check_status(StatusCode::FORBIDDEN);
    assert_eq!(
        blocked.error_reason(),
        "external_geo_disabled",
        "blocked by default"
    );
    assert!(
        fake_geo.requests().is_empty(),
        "zero outbound calls while disabled"
    );

    // Offline parse-location works while external geo is disabled
    let parsed: TripParsedLocation = ts
        .client
        .post(
            &format!("{base}/geo/parse-location"),
            &json!({ "text": "36°06'24.8\"N 112°06'46.4\"W" }),
        )
        .await
        .ok_json();
    assert_eq!(
        parsed.source,
        TripLocationSource::DmsCoords,
        "DMS parsed offline"
    );
    assert!((parsed.lat - 36.1069).abs() < 1e-3, "DMS lat");

    // Diary container has 0% access to Trip / geo proxy routes
    let diary: Container = ts
        .client
        .post(
            &format!("{own_ws}/diaries"),
            &json!({ "title": "My Diary" }),
        )
        .await
        .created_json();
    ts.client
        .post(
            &format!("{own_ws}/trips/{}/geo/places-search", diary.id),
            &json!({ "query": "Private Entry" }),
        )
        .await
        .check_not_found();

    // Explicitly opt in on Personal Trip -> empty static-map returns 400 WITHOUT burning
    // operator hourly quota, then 2 places-search calls succeed and the 3rd hits 429.
    verify_operator_rate_limit(&ts.client, &base, &fake_geo).await;
    ts.teardown().await;
}

async fn verify_operator_rate_limit(client: &Client, base: &str, fake_geo: &FakeGeo) {
    client
        .put(
            &format!("{base}/settings"),
            &json!({ "allowExternalGeo": true }),
        )
        .await
        .check_ok();
    for _ in 0..3 {
        client
            .get(&format!("{base}/geo/static-map?day=2026-08-15"))
            .await
            .check_status(StatusCode::BAD_REQUEST);
    }
    for _ in 0..2 {
        client
            .post(
                &format!("{base}/geo/places-search"),
                &json!({ "query": "Mather" }),
            )
            .await
            .check_ok();
    }
    let limited = client
        .post(
            &format!("{base}/geo/places-search"),
            &json!({ "query": "Mather" }),
        )
        .await;
    limited.check_status(StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(
        limited.error_reason(),
        "geo_rate_limited",
        "operator rate limited"
    );
    assert_eq!(
        fake_geo.requests()[0].api_key.as_deref(),
        Some(OPERATOR_GEO_KEY),
        "operator key used"
    );
}
