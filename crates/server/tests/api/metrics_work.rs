//! The metrics of the work the server does beside its requests: the collab workers,
//! outgoing mail, the recurring jobs and the search of bodies. Every label takes values
//! fixed in the server's code, and none is what a user wrote or searched for.

use std::time::Duration;

use fvoci_model::{ContainerVisibility, SearchHit};
use fvoci_server::app::tend_notifications;
use fvoci_server::collab::worker::WorkerCommand;
use fvoci_server::config::search::SearchSettings;
use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::boards::new_board;
use crate::collab::{editing, joined};
use crate::common::{Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer};
use crate::content_search::{new_card, search, unlimited};
use crate::fake_smtp::FakeSmtp;
use crate::metrics::{sample, scrape, scrape_until};
use crate::notifications::{board_with_owner, card_with, comment_on, give, mentioning};
use fvoci_store::testing::time_sql;

const JOBS: [&str; 9] = [
    "purge_trash",
    "clean_up_uploads",
    "clean_up_sessions",
    "restock_templates",
    "tell_people",
    "post_webhooks",
    "ingest_papers",
    "index_search",
    "embed_text",
];

const MAIL_KINDS: [&str; 8] = [
    "password_reset",
    "email_verification",
    "email_change",
    "email_changed",
    "email_reverted",
    "invitation",
    "due_reminder",
    "privacy_notice",
];

const MAIL_OUTCOMES: [&str; 5] = ["sent", "refused", "suppressed", "given_up", "withdrawn"];

/// The job ran once, and did all its work.
fn assert_one_done_run(body: &str, name_of_job: &str) {
    assert_eq!(
        job(body, "fvoci_job_runs_total", name_of_job),
        Some(1.0),
        "{name_of_job}: {body}"
    );
    assert_eq!(
        job(body, "fvoci_job_failures_total", name_of_job),
        Some(0.0),
        "{name_of_job}: {body}"
    );
    let last = job(body, "fvoci_job_last_run_timestamp_seconds", name_of_job).unwrap_or_default();
    assert!(last > 1.7e9, "{name_of_job} ran just now: {body}");
    assert_eq!(
        job(
            body,
            "fvoci_job_last_success_timestamp_seconds",
            name_of_job
        ),
        Some(last),
        "{name_of_job} did all its work: {body}"
    );
}

fn paragraphs(texts: &[&str]) -> Value {
    let content: Vec<Value> = texts
        .iter()
        .map(|text| json!({"type": "paragraph", "content": [{"type": "text", "text": text}]}))
        .collect();
    json!({"type": "doc", "content": content})
}

fn job(body: &str, name: &str, job: &str) -> Option<f64> {
    sample(body, name, &[("job", job)])
}

/// Whether the text has the line that says the type of the metric `name`, and the one
/// that says what it is: none is written for a family that has no series.
fn is_described(body: &str, name: &str, kind: &str) -> bool {
    body.lines()
        .any(|line| line.starts_with(&format!("# HELP {name} ")))
        && body
            .lines()
            .any(|line| line == format!("# TYPE {name} {kind}"))
}

/// Every outcome of every kind of mail is counted at zero, and the outbox is empty.
fn assert_the_mail_at_zero(body: &str) {
    for kind in MAIL_KINDS {
        for outcome in MAIL_OUTCOMES {
            assert_eq!(
                sample(
                    body,
                    "fvoci_mail_outcomes_total",
                    &[("kind", kind), ("outcome", outcome)]
                ),
                Some(0.0),
                "{kind} {outcome}"
            );
        }
    }
    for lane in ["recovery", "invitation", "notice"] {
        for gauge in [
            "fvoci_mail_outbox_waiting",
            "fvoci_mail_outbox_oldest_due_seconds",
        ] {
            assert_eq!(
                sample(body, gauge, &[("lane", lane)]),
                Some(0.0),
                "{gauge} {lane}"
            );
        }
    }
}

#[tokio::test]
async fn every_metric_of_the_work_beside_the_requests_is_described_and_at_zero_from_the_start() {
    let th = Setup::native().metrics_at("127.0.0.1:0").start().await;
    let body = scrape(&th).await;
    for (name, kind) in [
        ("fvoci_collab_worker_starts_total", "counter"),
        ("fvoci_collab_worker_exits_total", "counter"),
        ("fvoci_mail_outcomes_total", "counter"),
        ("fvoci_mail_outbox_waiting", "gauge"),
        ("fvoci_mail_outbox_oldest_due_seconds", "gauge"),
        ("fvoci_search_empty_results_total", "counter"),
        ("fvoci_search_request_duration_seconds", "histogram"),
        ("fvoci_search_vectors_total", "counter"),
        ("fvoci_job_runs_total", "counter"),
        ("fvoci_job_failures_total", "counter"),
        ("fvoci_job_last_run_timestamp_seconds", "gauge"),
        ("fvoci_job_last_success_timestamp_seconds", "gauge"),
    ] {
        assert!(is_described(&body, name, kind), "{name} {kind}: {body}");
    }
    for outcome in ["ok", "failed"] {
        assert_eq!(
            sample(
                &body,
                "fvoci_collab_worker_starts_total",
                &[("outcome", outcome)]
            ),
            Some(0.0),
            "{outcome}"
        );
    }
    for reason in ["died", "timed_out", "stopped"] {
        assert_eq!(
            sample(
                &body,
                "fvoci_collab_worker_exits_total",
                &[("reason", reason)]
            ),
            Some(0.0),
            "{reason}"
        );
    }
    assert_the_mail_at_zero(&body);
    assert_eq!(
        sample(&body, "fvoci_search_empty_results_total", &[]),
        Some(0.0)
    );
    for outcome in ["answered", "unavailable"] {
        assert_eq!(
            sample(
                &body,
                "fvoci_search_request_duration_seconds_count",
                &[("outcome", outcome)]
            ),
            Some(0.0),
            "{outcome}"
        );
    }
    // A search that was refused for the user's rate did no work to measure.
    assert_eq!(
        sample(
            &body,
            "fvoci_search_request_duration_seconds_count",
            &[("outcome", "limited")]
        ),
        None
    );
    // One series of each metric of a job for each of the jobs, and no other.
    for name in [
        "fvoci_job_runs_total",
        "fvoci_job_failures_total",
        "fvoci_job_last_run_timestamp_seconds",
        "fvoci_job_last_success_timestamp_seconds",
    ] {
        for name_of_job in JOBS {
            assert!(
                job(&body, name, name_of_job).is_some(),
                "{name} of {name_of_job}: {body}"
            );
        }
        let series = body
            .lines()
            .filter(|line| line.starts_with(&format!("{name}{{")))
            .count();
        assert_eq!(series, JOBS.len(), "{name}: {body}");
    }
    th.teardown().await;
}

#[cfg(unix)]
#[tokio::test]
async fn the_starts_and_the_ends_of_collab_workers_are_counted_by_outcome_and_reason() {
    let th = Setup::native()
        .metrics_at("127.0.0.1:0")
        .configure(|config| config.collab.collab_worker_timeout_ms = 5000)
        .start()
        .await
        .init_basic()
        .await;
    let starts = |body: &str, outcome: &str| {
        sample(
            body,
            "fvoci_collab_worker_starts_total",
            &[("outcome", outcome)],
        )
    };
    let exits = |body: &str, reason: &str| {
        sample(
            body,
            "fvoci_collab_worker_exits_total",
            &[("reason", reason)],
        )
    };

    let e = editing(&th, &paragraphs(&["first"])).await;
    let collab = e.app.collab();
    joined(collab, &e.app, &e.card_id, 101).await;
    let body = scrape(&th).await;
    assert_eq!(
        starts(&body, "ok"),
        Some(1.0),
        "a worker was started: {body}"
    );
    assert_eq!(starts(&body, "failed"), Some(0.0));
    assert_eq!(exits(&body, "died"), Some(0.0));

    // Killed from outside: it died.
    let pid = collab.worker_pids().await[0].expect("a worker runs");
    crate::collab_deaths::kill(pid);
    while collab.worker_pids().await[0].is_some() {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let body = scrape_until(&th, |body| exits(body, "died") == Some(1.0)).await;
    assert_eq!(exits(&body, "died"), Some(1.0), "{body}");
    assert_eq!(exits(&body, "timed_out"), Some(0.0));
    assert_eq!(exits(&body, "stopped"), Some(0.0));

    // Started again for the next request, and then past the time limit.
    joined(collab, &e.app, &e.card_id, 102).await;
    collab
        .stall_document(&e.app, &e.card_id, 30_000)
        .await
        .expect_err("past the time limit");
    let body = scrape(&th).await;
    assert_eq!(exits(&body, "timed_out"), Some(1.0), "{body}");
    assert_eq!(
        exits(&body, "died"),
        Some(1.0),
        "the death before is not counted again"
    );
    assert_eq!(starts(&body, "ok"), Some(2.0));

    // Started once more, and ended by the server: no death.
    joined(collab, &e.app, &e.card_id, 103).await;
    collab.end(&e.app).await;
    let body = scrape(&th).await;
    assert_eq!(starts(&body, "ok"), Some(3.0), "{body}");
    assert_eq!(exits(&body, "stopped"), Some(1.0), "{body}");
    assert_eq!(exits(&body, "died"), Some(1.0), "{body}");
    assert_eq!(exits(&body, "timed_out"), Some(1.0), "{body}");
    assert_eq!(starts(&body, "failed"), Some(0.0));
    th.teardown().await;
}

#[tokio::test]
async fn a_worker_that_cannot_be_started_is_a_failed_start_and_no_exit() {
    let th = Setup::native()
        .metrics_at("127.0.0.1:0")
        .configure(|config| {
            config.collab.worker_command = Some(WorkerCommand::of_executable(
                "/nonexistent/fvoci-collab-worker".into(),
            ));
        })
        .start()
        .await
        .init_basic()
        .await;
    let e = editing(&th, &paragraphs(&["first"])).await;
    e.app
        .collab()
        .open(&e.app, &e.card_id)
        .await
        .expect_err("no worker can be started");
    let body = scrape(&th).await;
    let failed = sample(
        &body,
        "fvoci_collab_worker_starts_total",
        &[("outcome", "failed")],
    );
    assert!(failed >= Some(1.0), "{body}");
    assert_eq!(
        sample(
            &body,
            "fvoci_collab_worker_starts_total",
            &[("outcome", "ok")]
        ),
        Some(0.0)
    );
    for reason in ["died", "timed_out", "stopped"] {
        assert_eq!(
            sample(
                &body,
                "fvoci_collab_worker_exits_total",
                &[("reason", reason)]
            ),
            Some(0.0),
            "a worker that never ran did not end: {reason}"
        );
    }
    th.teardown().await;
}

#[tokio::test]
async fn mail_the_way_took_is_counted_and_the_outbox_is_measured() {
    let smtp = FakeSmtp::start_on(0).await;
    let th = Setup::native()
        .smtp(smtp.settings())
        .metrics_at("127.0.0.1:0")
        .start()
        .await
        .init_basic()
        .await;
    let ended = |body: &str, kind: &str, outcome: &str| {
        sample(
            body,
            "fvoci_mail_outcomes_total",
            &[("kind", kind), ("outcome", outcome)],
        )
    };
    let waiting =
        |body: &str, lane: &str| sample(body, "fvoci_mail_outbox_waiting", &[("lane", lane)]);

    // The message waits in the outbox from the moment it is queued until it has its
    // outcome.
    smtp.hold("sample.com");
    th.anonymous()
        .post(
            "/password-reset/request",
            &json!({"email": "user1@sample.com"}),
        )
        .await
        .check_no_content();
    let queued = scrape_until(&th, |body| waiting(body, "recovery") == Some(1.0)).await;
    assert_eq!(waiting(&queued, "invitation"), Some(0.0), "{queued}");
    for kind in MAIL_KINDS {
        assert_eq!(
            ended(&queued, kind, "sent"),
            Some(0.0),
            "not sent yet: {kind}"
        );
    }

    smtp.release();
    let taken = scrape_until(&th, |body| {
        ended(body, "password_reset", "sent") == Some(1.0) && waiting(body, "recovery") == Some(0.0)
    })
    .await;
    assert_eq!(ended(&taken, "invitation", "sent"), Some(0.0));
    assert_eq!(
        ended(&taken, "password_reset", "refused"),
        Some(0.0),
        "a message the way took is no failure"
    );
    assert!(
        !taken.contains("user1@sample.com") && !taken.contains("sample.com"),
        "no address is a label: {taken}"
    );
    assert_eq!(smtp.messages().await.len(), 1);
    assert!(th.app.finish_background(Duration::from_secs(10)).await);
    th.teardown().await;
    smtp.stop().await;
}

#[tokio::test]
async fn the_six_jobs_of_a_server_without_a_search_server_count_when_they_run_and_the_search_one_never_does()
 {
    let th = Setup::native()
        .metrics_at("127.0.0.1:0")
        .start()
        .await
        .init_basic()
        .await;
    // The sessions are cleaned up as the server starts; the trash after it.
    let body = scrape_until(&th, |body| {
        job(body, "fvoci_job_runs_total", "clean_up_sessions") == Some(1.0)
            && job(body, "fvoci_job_runs_total", "purge_trash") == Some(1.0)
    })
    .await;
    for name_of_job in ["clean_up_sessions", "purge_trash"] {
        assert_eq!(
            job(&body, "fvoci_job_runs_total", name_of_job),
            Some(1.0),
            "{name_of_job}: {body}"
        );
        assert_eq!(
            job(&body, "fvoci_job_failures_total", name_of_job),
            Some(0.0),
            "{name_of_job}: {body}"
        );
        let last =
            job(&body, "fvoci_job_last_run_timestamp_seconds", name_of_job).unwrap_or_default();
        assert!(last > 1.7e9, "{name_of_job} ran just now: {body}");
        assert_eq!(
            job(
                &body,
                "fvoci_job_last_success_timestamp_seconds",
                name_of_job
            ),
            Some(last),
            "{name_of_job} did all its work: {body}"
        );
    }
    // None of these has run: the templates are looked at every minute, and the tests
    // work off whom to tell by hand, so the task of it is not started.
    for name_of_job in ["restock_templates", "tell_people"] {
        for name in [
            "fvoci_job_runs_total",
            "fvoci_job_failures_total",
            "fvoci_job_last_run_timestamp_seconds",
            "fvoci_job_last_success_timestamp_seconds",
        ] {
            assert_eq!(
                job(&body, name, name_of_job),
                Some(0.0),
                "{name} of {name_of_job}: {body}"
            );
        }
    }
    // What the task of the templates does, once: nothing is owed, so it is all done.
    assert!(th.app.restock_templates().await);
    // And what the task of whom to tell does: nothing is due, so it is all done.
    tend_notifications(&th.app).await;
    let body = scrape(&th).await;
    assert_one_done_run(&body, "restock_templates");
    assert_one_done_run(&body, "tell_people");
    th.teardown().await;
}

async fn board_id(th: &TestServer) -> String {
    th.client
        .create_board(&new_board(
            TEST_WORKSPACE_ID,
            ContainerVisibility::Private,
            "Support",
        ))
        .await
        .created_json::<fvoci_model::Container>()
        .id
}

/// A server searched as `settings` say, which holds one card with "환불" in it.
async fn searching(settings: SearchSettings) -> TestServer {
    let th = Setup::native()
        .search(settings)
        .metrics_at("127.0.0.1:0")
        .start()
        .await
        .init_basic()
        .await;
    let board = board_id(&th).await;
    new_card(&th.client, &board, "카드", "환불").await;
    th
}

fn asked(body: &str, outcome: &str) -> Option<f64> {
    sample(body, "fvoci_search_requests_total", &[("outcome", outcome)])
}

fn timed(body: &str, outcome: &str) -> Option<f64> {
    sample(
        body,
        "fvoci_search_request_duration_seconds_count",
        &[("outcome", outcome)],
    )
}

fn empty(body: &str) -> Option<f64> {
    sample(body, "fvoci_search_empty_results_total", &[])
}

#[tokio::test]
async fn searches_are_timed_and_those_that_found_nothing_are_counted_apart() {
    let th = searching(unlimited()).await;

    let hits: Vec<SearchHit> = search(&th.client, TEST_WS, "환불").await.ok_json();
    assert_eq!(hits.len(), 1);
    let nothing: Vec<SearchHit> = search(&th.client, TEST_WS, "찾을 수 없는 말")
        .await
        .ok_json();
    assert_eq!(nothing.len(), 0);
    // No words: answered at once, asked of nobody, and counted nowhere.
    let no_words = search(&th.client, TEST_WS, "").await.status;

    let body = scrape(&th).await;
    assert_eq!(no_words, StatusCode::OK);
    assert_eq!(asked(&body, "answered"), Some(2.0), "{body}");
    assert_eq!(empty(&body), Some(1.0), "{body}");
    assert_eq!(
        timed(&body, "answered"),
        Some(2.0),
        "each answer is timed: {body}"
    );
    assert_eq!(timed(&body, "unavailable"), Some(0.0));
    let took = sample(
        &body,
        "fvoci_search_request_duration_seconds_sum",
        &[("outcome", "answered")],
    )
    .unwrap_or_default();
    assert!(took > 0.0, "two answers took {took} s: {body}");
    assert!(
        empty(&body) <= asked(&body, "answered"),
        "a search that found nothing is one that was answered"
    );
    assert!(
        !body.contains("환불") && !body.contains("찾을"),
        "what was searched for is in no metric: {body}"
    );

    th.teardown().await;
}

/// A search the database does not finish in its time is a 503, measured on its own and
/// counted as no empty answer.
#[tokio::test]
async fn a_search_the_database_does_not_finish_in_time_is_unavailable_and_measured() {
    let th = searching(SearchSettings {
        timeout: Duration::ZERO,
        ..unlimited()
    })
    .await;
    search(&th.client, TEST_WS, "환불")
        .await
        .check_status(StatusCode::SERVICE_UNAVAILABLE);
    let body = scrape(&th).await;
    th.teardown().await;

    assert_eq!(asked(&body, "unavailable"), Some(1.0), "{body}");
    assert_eq!(timed(&body, "unavailable"), Some(1.0), "{body}");
    assert_eq!(timed(&body, "answered"), Some(0.0), "{body}");
    assert_eq!(empty(&body), Some(0.0), "{body}");
}

#[tokio::test]
async fn a_row_of_whom_to_tell_that_cannot_be_settled_makes_every_run_a_failed_one() {
    let th = Setup::native()
        .metrics_at("127.0.0.1:0")
        .start()
        .await
        .init_basic()
        .await;
    // A person who reads a card is mentioned in a comment on it: a row of the list that
    // is due, and is to be told.
    let b = th.client2.me().await;
    let board = board_with_owner(&th, ContainerVisibility::Private).await;
    give(&th, &board.id, &b.id, "editor").await;
    let card = card_with(&th.client, &board.id, &Value::Null).await;
    comment_on(&th.client, &card, &mentioning(&[&b.id])).await;
    let queued = waiting(&th).await;
    assert!(queued > 0, "the mention is in the list");

    // Telling takes the store's table of what people were told, which is gone: the row
    // cannot be settled, and is noted for a later try, which the test brings forward so
    // that the next run meets it too. This is how a database that fails looks, with no
    // row the store would refuse.
    let store = th.app.store();
    th.execute_as_administrator("ALTER TABLE notifications RENAME TO notifications_gone")
        .await;
    tend_notifications(&th.app).await;
    let first = scrape(&th).await;
    let kept_first = waiting(&th).await;
    store
        .execute_unchecked(&format!(
            "UPDATE notification_outbox SET due_at = {}",
            time_sql(0)
        ))
        .await
        .expect("the row is due again");
    tend_notifications(&th.app).await;
    let second = scrape(&th).await;
    let kept_second = waiting(&th).await;
    th.execute_as_administrator("ALTER TABLE notifications_gone RENAME TO notifications")
        .await;
    th.teardown().await;

    let counted = |body: &str, name: &str| job(body, name, "tell_people");
    for (body, runs) in [(&first, 1.0), (&second, 2.0)] {
        assert_eq!(counted(body, "fvoci_job_runs_total"), Some(runs), "{body}");
        assert_eq!(
            counted(body, "fvoci_job_failures_total"),
            Some(runs),
            "every run met the row, and failed: {body}"
        );
        assert_eq!(
            counted(body, "fvoci_job_last_success_timestamp_seconds"),
            Some(0.0),
            "no run did all its work: {body}"
        );
    }
    assert_eq!(
        (kept_first, kept_second),
        (1, 1),
        "the row stays, to be tried again; the rows that tell nobody went"
    );
}

/// How many rows the list of whom to tell has.
async fn waiting(th: &TestServer) -> i64 {
    th.app
        .store()
        .waiting_notification_events()
        .await
        .expect("the list is counted")
}
