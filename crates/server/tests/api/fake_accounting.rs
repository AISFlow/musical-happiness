//! A stand-in for the operator's accounting data service on a loopback port. It speaks
//! the service's wire contract, version 1 (the keys, the error shape and the headers of
//! `app::accounting_data::bridge`), with synthetic documents, and records every request
//! (method, path, headers, body) so tests can see what the server sends it. Nothing here
//! is real data: every name, class and value is made up for the tests.
#![expect(dead_code, reason = "each test uses a subset of controls")]

use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::State as Shared;
use axum::http::{HeaderMap, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use fvoci_server::config::accounting_data::AccountingDataSettings;
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

/// The synthetic bearer token the server is configured with: 32 characters or more, as
/// the service asks.
pub(crate) const BRIDGE_TOKEN: &str = "synthetic-accounting-bridge-token-0001";

/// The synthetic SHA-256 of a specification the fake service reports.
pub(crate) const SPEC_SHA256: &str =
    "0f1e2d3c4b5a69788796a5b4c3d2e1f00f1e2d3c4b5a69788796a5b4c3d2e1f0";

/// The synthetic release the fake service serves.
pub(crate) const RELEASE_ID: &str = "rel-synthetic-1";

/// The curated view whose data is of a licensed class: refused unless `allowLicensed`.
pub(crate) const LICENSED_VIEW: &str = "licensed_view";

/// The synthetic CSV of a small export, with the byte-order mark the service writes.
pub(crate) const SMALL_CSV: &str = "\u{feff}entity,period,v_alpha\nE-001,2021,10\nE-002,2021,20\n";

/// What the fake service answers an export with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ExportBody {
    /// A few synthetic CSV rows, with their length.
    Small,
    /// This many bytes, with the length declared.
    Declared(usize),
    /// This many bytes, streamed without a declared length.
    Streamed(usize),
    /// The service's own refusal of an extraction over its bound (413).
    Refused,
}

/// What the fake service serves of its current release.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Release {
    /// One built.
    Built,
    /// None built: a 404 `no_release`.
    NoneBuilt,
    /// A release built, but no route of it: a 404 `not_found`, as of a service deployed
    /// wrong.
    NoRoute,
}

/// Exports held before their bodies: each one taken adds a permit to `entered` and
/// waits for one of `release`.
pub(crate) struct ExportHold {
    entered: tokio::sync::Semaphore,
    release: tokio::sync::Semaphore,
}

impl ExportHold {
    /// Waits until `count` exports are held.
    pub(crate) async fn entered(&self, count: u32) {
        self.entered
            .acquire_many(count)
            .await
            .expect("the hold stays open")
            .forget();
    }

    /// Lets `count` held exports go on.
    pub(crate) fn release(&self, count: usize) {
        self.release.add_permits(count);
    }
}

/// One request the fake service took.
#[derive(Debug, Clone)]
pub(crate) struct Recorded {
    pub(crate) method: String,
    pub(crate) path: String,
    pub(crate) headers: Vec<(String, String)>,
    pub(crate) body: Value,
}

struct State {
    recorded: Mutex<Vec<Recorded>>,
    failure: Mutex<Option<(u16, &'static str)>>,
    export: Mutex<ExportBody>,
    released: Mutex<Release>,
    export_gate: Mutex<Option<(Arc<tokio::sync::Notify>, Arc<tokio::sync::Notify>)>>,
    export_hold: Mutex<Option<Arc<ExportHold>>>,
}

/// The fake accounting data service.
pub(crate) struct FakeAccounting {
    pub(crate) url: String,
    state: Arc<State>,
    serving: JoinHandle<()>,
}

impl FakeAccounting {
    pub(crate) async fn start() -> Self {
        let listener = TcpListener::bind(("127.0.0.1", 0))
            .await
            .expect("bind the fake accounting service");
        let addr = listener.local_addr().expect("its address");
        let state = Arc::new(State {
            recorded: Mutex::new(Vec::new()),
            failure: Mutex::new(None),
            export: Mutex::new(ExportBody::Small),
            released: Mutex::new(Release::Built),
            export_gate: Mutex::new(None),
            export_hold: Mutex::new(None),
        });
        let router = Router::new()
            .fallback(handle)
            .with_state(Arc::clone(&state));
        let serving = tokio::spawn(async move {
            axum::serve(listener, router)
                .await
                .expect("the fake accounting service serves");
        });
        Self {
            url: format!("http://{addr}"),
            state,
            serving,
        }
    }

    /// The server's settings that point at this service.
    pub(crate) fn settings(&self) -> AccountingDataSettings {
        AccountingDataSettings {
            accounting_data_url: self.url.clone(),
            accounting_data_token: BRIDGE_TOKEN.to_owned(),
        }
    }

    /// Every request taken so far.
    pub(crate) fn requests(&self) -> Vec<Recorded> {
        self.state.recorded.lock().expect("unpoisoned").clone()
    }

    /// Answers every request with `status` and the error `code`, whose detail names
    /// internals, from now on.
    pub(crate) fn fail_with(&self, status: u16, code: &'static str) {
        *self.state.failure.lock().expect("unpoisoned") = Some((status, code));
    }

    /// Answers exports with `body` from now on.
    pub(crate) fn export_with(&self, body: ExportBody) {
        *self.state.export.lock().expect("unpoisoned") = body;
    }

    /// Serves no release from now on: health says `no_release`, the current release is
    /// a 404 `no_release`.
    pub(crate) fn without_release(&self) {
        *self.state.released.lock().expect("unpoisoned") = Release::NoneBuilt;
    }

    /// Serves a release but no route of it from now on: health names the release, the
    /// current release is a 404 `not_found`.
    pub(crate) fn without_release_route(&self) {
        *self.state.released.lock().expect("unpoisoned") = Release::NoRoute;
    }

    /// Holds every export from now on before its body, until the hold lets it go.
    pub(crate) fn hold_exports(&self) -> Arc<ExportHold> {
        let hold = Arc::new(ExportHold {
            entered: tokio::sync::Semaphore::new(0),
            release: tokio::sync::Semaphore::new(0),
        });
        *self.state.export_hold.lock().expect("unpoisoned") = Some(Arc::clone(&hold));
        hold
    }

    /// Pauses the next `/v1/extract/export` request before returning its body: notifies
    /// `entered`, then waits for `release`.
    pub(crate) fn pause_next_export(&self) -> (Arc<tokio::sync::Notify>, Arc<tokio::sync::Notify>) {
        let entered = Arc::new(tokio::sync::Notify::new());
        let release = Arc::new(tokio::sync::Notify::new());
        *self.state.export_gate.lock().expect("unpoisoned") =
            Some((Arc::clone(&entered), Arc::clone(&release)));
        (entered, release)
    }
}

impl Drop for FakeAccounting {
    fn drop(&mut self) {
        self.serving.abort();
    }
}

/// The service's error shape: `{"error": "<code>", "detail": "<text>"}`.
fn error(status: StatusCode, code: &str, detail: &str) -> Response {
    let body = json!({ "error": code, "detail": detail });
    (status, json_answer(&body)).into_response()
}

async fn handle(
    Shared(state): Shared<Arc<State>>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let recorded_headers = headers
        .iter()
        .map(|(name, value)| {
            (
                name.as_str().to_owned(),
                value.to_str().unwrap_or("<binary>").to_owned(),
            )
        })
        .collect();
    let asked: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    state.recorded.lock().expect("unpoisoned").push(Recorded {
        method: method.to_string(),
        path: uri.path().to_owned(),
        headers: recorded_headers,
        body: asked.clone(),
    });
    if method != Method::GET && method != Method::POST {
        return error(
            StatusCode::METHOD_NOT_ALLOWED,
            "method_not_allowed",
            "read-only",
        );
    }
    let authorized = headers
        .get("authorization")
        .and_then(|value| value.to_str().ok())
        == Some(&format!("Bearer {BRIDGE_TOKEN}"));
    if !authorized {
        return error(
            StatusCode::UNAUTHORIZED,
            "unauthorized",
            "a bearer token is required",
        );
    }
    if let Some((status, code)) = *state.failure.lock().expect("unpoisoned") {
        let status = StatusCode::from_u16(status).expect("a status");
        let leak = "stack trace at /srv/bridge/secret.py:12 token=leaked";
        return error(status, code, leak);
    }
    let released = *state.released.lock().expect("unpoisoned");
    let export = *state.export.lock().expect("unpoisoned");
    match (method.as_str(), uri.path()) {
        ("GET", "/v1/health") => json_answer(&health(
            (released != Release::NoneBuilt).then_some(RELEASE_ID),
        )),
        ("GET", "/v1/releases/current") => match released {
            Release::Built => json_answer(&release()),
            Release::NoneBuilt => error(StatusCode::NOT_FOUND, "no_release", "no release is built"),
            Release::NoRoute => error(StatusCode::NOT_FOUND, "not_found", "no such path"),
        },
        ("GET", "/v1/dictionary") => json_answer(&dictionary()),
        ("POST", "/v1/extract/preview") => preview(&asked),
        ("POST", "/v1/lineage/resolve") => lineage(&asked),
        ("POST", "/v1/extract/export") => {
            let gate = state.export_gate.lock().expect("unpoisoned").take();
            if let Some((entered, release)) = gate {
                entered.notify_one();
                release.notified().await;
            }
            let hold = state.export_hold.lock().expect("unpoisoned").clone();
            if let Some(hold) = hold {
                hold.entered.add_permits(1);
                hold.release
                    .acquire()
                    .await
                    .expect("the hold stays open")
                    .forget();
            }
            match refusal(&asked) {
                Some(refused) => refused,
                None => export_answer(export, asked["format"].as_str()),
            }
        }
        _ => error(StatusCode::NOT_FOUND, "not_found", "no such path"),
    }
}

/// The service's health: with `release`, the one it serves; without, none built yet.
fn health(release: Option<&str>) -> Value {
    if let Some(release) = release {
        json!({
            "status": "ok",
            "latestReleaseId": release,
            "snapshotCount": 2,
            "tableCount": 1,
            "licenseClasses": ["public_demo"],
            "dictionaryVersion": "dict-synthetic-1",
        })
    } else {
        json!({
            "status": "no_release",
            "latestReleaseId": null,
            "snapshotCount": 0,
            "tableCount": 0,
            "licenseClasses": [],
        })
    }
}

fn release() -> Value {
    json!({
        "releaseId": RELEASE_ID,
        "parent": null,
        "createdAt": "2026-01-01T00:00:00Z",
        "note": "synthetic release",
        "licenseClass": "public_demo",
        "tables": [{
            "table": "synthetic_table",
            "buildId": "build-synthetic-1",
            "rows": 2,
            "licenseClass": "public_demo",
            "contentHash": "hash-synthetic-1",
        }],
        "curatedViews": [{ "name": "panel_a", "labelKo": "합성 패널 A" }],
        "dictionaryVersion": "dict-synthetic-1",
    })
}

fn dictionary() -> Value {
    json!({
        "dictionaryVersion": "dict-synthetic-1",
        "dictionarySha256": SPEC_SHA256,
        "variables": [{
            "name": "v_alpha",
            "labelKo": "합성 변수 A",
            "category": "synthetic",
            "sourceTable": "synthetic_table",
            "column": "alpha",
            "filter": {},
            "unit": "unit_a",
            "licenseClass": "public_demo",
            "definitionKo": "시험용으로 지어낸 값",
            "provenanceColumns": ["obs_id"],
        }],
        "curatedViews": [{
            "name": "panel_a",
            "labelKo": "합성 패널 A",
            "descriptionKo": "시험용 패널",
            "grain": ["entity", "period"],
            "columns": ["entity", "period", "v_alpha"],
            "corpColumn": "entity",
            "periodColumn": "period",
            "basisColumn": null,
            "sources": ["synthetic_table"],
            "defaultVariables": ["v_alpha"],
            "variables": ["v_alpha"],
        }],
        "sources": {
            "synthetic_table": {
                "alias": "st",
                "labelKo": "합성 표",
                "grain": ["entity", "period"],
                "licenseClass": "public_demo",
            },
        },
    })
}

/// The service's refusals of an extraction: not exactly one of `spec` and `specToml`
/// (422 `invalid_spec`), and a licensed view without `allowLicensed` (403
/// `licensed_data`).
fn refusal(asked: &Value) -> Option<Response> {
    let spec = asked.get("spec").is_some();
    let text = asked.get("specToml").is_some();
    if spec == text {
        let detail = "give exactly one of spec and specToml";
        return Some(error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_spec",
            detail,
        ));
    }
    let licensed = asked["spec"]["curatedView"] == LICENSED_VIEW;
    if licensed && asked["allowLicensed"] != true {
        let detail = "licensed data needs allowLicensed";
        return Some(error(StatusCode::FORBIDDEN, "licensed_data", detail));
    }
    None
}

fn preview(asked: &Value) -> Response {
    if let Some(refused) = refusal(asked) {
        return refused;
    }
    let limit = asked["limit"].as_u64().unwrap_or(50);
    if !(1..=500).contains(&limit) {
        return error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_spec",
            "limit is 1-500",
        );
    }
    let rows = [
        json!({ "entity": "E-001", "period": "2021", "v_alpha": 10, "obs_id": "o-1" }),
        json!({ "entity": "E-002", "period": "2021", "v_alpha": "9007199254740993", "obs_id": "o-2" }),
    ];
    let shown = usize::try_from(limit).expect("at most 500").min(rows.len());
    json_answer(&json!({
        "releaseId": RELEASE_ID,
        "licenseClass": "public_demo",
        "licenseClasses": { "synthetic_table": "public_demo" },
        "specSha256": SPEC_SHA256,
        "canonicalSpecToml": "[spec]\nvariables = [\"v_alpha\"]\n",
        "curatedView": "panel_a",
        "grain": ["entity", "period"],
        "pointInTime": false,
        "selectionPolicy": "policy_a",
        "missingPolicy": "keep_with_status",
        "dictionaryVersion": "dict-synthetic-1",
        "tables": { "synthetic_table": "build-synthetic-1" },
        "columns": ["entity", "period", "v_alpha", "obs_id"],
        "columnInfo": [
            { "name": "entity", "role": "spine" },
            { "name": "period", "role": "spine" },
            { "name": "v_alpha", "role": "variable", "variable": "v_alpha",
              "labelKo": "합성 변수 A", "unit": "unit_a" },
            { "name": "obs_id", "role": "provenance" },
        ],
        "provenanceColumns": ["obs_id"],
        "totalMatchedRows": rows.len(),
        "rows": rows[..shown],
    }))
}

fn lineage(asked: &Value) -> Response {
    let observation = asked.get("table").is_some() && asked.get("obsId").is_some();
    let raw = asked.get("rawId").is_some() && asked.get("resolver").is_some();
    if observation == raw {
        let detail = "give table and obsId, or rawId, locator and resolver";
        return error(StatusCode::UNPROCESSABLE_ENTITY, "invalid_raw_id", detail);
    }
    json_answer(&json!({
        "table": asked.get("table"),
        "obsId": asked.get("obsId"),
        "rawId": "raw:synthetic/r-1",
        "locator": "/doc/part[2]@12..40",
        "resolver": "xml_path",
        "licenseClass": "public_demo",
        "snippet": "<synthetic>10</synthetic>",
        "snippetBytes": 25,
        "truncated": false,
        "maxSnippetBytes": 8192,
    }))
}

fn json_answer(value: &Value) -> Response {
    (
        [("content-type", "application/json")],
        serde_json::to_vec(value).expect("JSON"),
    )
        .into_response()
}

fn export_answer(export: ExportBody, format: Option<&str>) -> Response {
    let (content_type, extension) = match format {
        Some("parquet") => ("application/vnd.apache.parquet", "parquet"),
        _ => ("text/csv; charset=utf-8", "csv"),
    };
    let disposition = format!(
        "attachment; filename=\"extract-{}.{extension}\"",
        &SPEC_SHA256[..12]
    );
    let headers = [
        ("content-type", content_type.to_owned()),
        ("content-disposition", disposition),
        ("x-accounting-release-id", RELEASE_ID.to_owned()),
        ("x-accounting-license-class", "public_demo".to_owned()),
        ("x-accounting-spec-sha256", SPEC_SHA256.to_owned()),
        ("x-accounting-rows", "2".to_owned()),
    ];
    match export {
        ExportBody::Small => (headers, SMALL_CSV).into_response(),
        ExportBody::Declared(len) => (headers, vec![b'x'; len]).into_response(),
        ExportBody::Streamed(len) => {
            const PIECE: usize = 1024 * 1024;
            let pieces = (0..len.div_ceil(PIECE)).map(move |at| {
                let size = PIECE.min(len - at * PIECE);
                Ok::<_, std::io::Error>(Bytes::from(vec![b'y'; size]))
            });
            let body = Body::from_stream(futures_util::stream::iter(pieces));
            (headers, body).into_response()
        }
        ExportBody::Refused => error(
            StatusCode::PAYLOAD_TOO_LARGE,
            "export_too_large",
            "over 50 MiB",
        ),
    }
}
