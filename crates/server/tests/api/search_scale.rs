//! The search at the scale of a large organization: 3,000 members, 50,000 cards on 50
//! boards, 200,000 comments, 2,000 wiki pages, 5,000 files the cards show, and 10,000
//! papers of 20 pages each in the workspace's drive, seeded past the store, then searched
//! through the API, cards and papers in one list (Korean, a Korean word of many cards,
//! English, a part of a word, a file's name with a typo, marks alone), fifty times each:
//! the p50 and the p95, the helpers' `EXPLAIN (ANALYZE, BUFFERS)` as the server's role
//! runs them, and which indexes they read. Printed, for the report of the change; run by
//! hand:
//! `cargo xtask test --unit api -- --ignored search_scale --nocapture`.

use std::time::{Duration, Instant};

use fvoci_model::ContainerVisibility;
use fvoci_server::config::search::SearchSettings;

use crate::common::{Setup, TEST_WORKSPACE_ID, TEST_WS};
use crate::content_search::search_with;
use crate::search_pages::new_wiki;

/// The bodies the seeded cards are written from, one after another.
const BODIES: [&str; 12] = [
    "결제 후 7일이 지나면 환불규정을 따라 처리합니다",
    "주간 회의에서 배포 일정을 정리했습니다",
    "보고서를 작성했습니다 다음 회의 전까지 검토 바랍니다",
    "협력사와 계약을 맺었다 회의록은 첨부를 보세요",
    "서울특별시 강남구 사무실 이전 계획 회의",
    "데이터베이스 마이그레이션 계획과 회의 메모",
    "the deployment checklist is reviewed before every release",
    "quarterly revenue summary for the board meeting",
    "onboarding guide for new members of the support team",
    "incident postmortem with timeline and action items",
    "고객 문의 응대 지침과 자주 묻는 질문",
    "신규 기능 기획서 초안과 일정",
];

/// What is asked, and how it is known in the report.
const ASKED: [(&str, &str); 7] = [
    ("Korean", "환불 규정"),
    ("Korean, none", "존재하지 않는 말"),
    ("Korean, many", "회의"),
    ("English", "deployment checklist"),
    ("substring", "ployme"),
    ("file name typo", "quartely"),
    // No lexeme and no trigram: answered at once, the index read for nothing.
    ("marks alone", "..."),
];

/// The lexemes of `text` in SQL: `setweight(to_tsvector('simple', …), 'w')`.
fn vector(text: &str, weight: char) -> String {
    let analysis = fvoci_analyzer::analyze(text);
    format!(
        "setweight(to_tsvector('simple', '{} {}'), '{weight}')",
        analysis.best.as_str().replace('\'', "''"),
        analysis.added.as_str().replace('\'', "''")
    )
}

/// The seeded bodies as SQL rows `(n, body, vector)`.
fn bodies() -> String {
    BODIES
        .iter()
        .enumerate()
        .map(|(n, body)| {
            format!(
                "({n}, '{}', {})",
                body.replace('\'', "''"),
                vector(body, 'B')
            )
        })
        .collect::<Vec<_>>()
        .join(", ")
}

#[tokio::test]
#[ignore = "seeds a large organization and prints latencies and plans; run by hand"]
async fn search_scale_latencies_and_plans() {
    let th = Setup::native()
        .search(SearchSettings {
            search_requests_per_second: 0,
            ..SearchSettings::default()
        })
        .start()
        .await
        .init_basic()
        .await;
    let started = Instant::now();
    let (org, boards) = seed(&th).await;
    println!("seeded in {:?}", started.elapsed());
    let system = th.app.store().system();
    let counters = async || {
        system
            .texts_unchecked(
                "SELECT indexrelname || '=' || idx_scan FROM pg_stat_user_indexes \
                 WHERE relname IN ('search_blocks', 'files', 'library_pages') ORDER BY 1",
            )
            .await
            .expect("index counters")
    };
    let seq = async || {
        system
            .texts_unchecked(
                "SELECT relname || ' seq_scan=' || seq_scan FROM pg_stat_user_tables \
                 WHERE relname IN ('search_blocks', 'files', 'library_pages') ORDER BY 1",
            )
            .await
            .expect("table counters")
    };
    println!("before: {:?} {:?}", counters().await, seq().await);
    for (what, asked) in ASKED {
        let mut times = Vec::new();
        let mut found = (0, 0);
        for _ in 0..50 {
            let at = Instant::now();
            let answer = search_with(&th.client, TEST_WS, &[("q", asked), ("limit", "20")]).await;
            times.push(at.elapsed());
            answer.check_ok();
            let hits = answer.value().as_array().cloned().unwrap_or_default();
            let papers = hits.iter().filter(|hit| hit["kind"] == "paper").count();
            found = (hits.len(), papers);
        }
        times.sort();
        let p = |q: usize| times[(times.len() * q / 100).min(times.len() - 1)];
        println!(
            "{what} {asked:?}: {} hits ({} papers), p50 {:?}, p95 {:?}",
            found.0,
            found.1,
            p(50),
            p(95)
        );
        assert!(p(95) < Duration::from_secs(3), "{what}: {:?}", p(95));
    }
    println!("after: {:?} {:?}", counters().await, seq().await);
    explain(&th, &org, &boards).await;
    th.teardown().await;
}

/// Seeds the organization of `th` past the store, and answers its identifier and its
/// boards, as SQL.
async fn seed(th: &crate::common::TestServer) -> (String, String) {
    let system = th.app.store().system();
    let run = async |statement: String| {
        system
            .execute_unchecked(&statement)
            .await
            .unwrap_or_else(|error| panic!("{error}: {statement:.300}"))
    };
    let org = system
        .texts_unchecked(&format!(
            "SELECT org_id::text FROM workspaces WHERE id = '{TEST_WORKSPACE_ID}'"
        ))
        .await
        .expect("the organization")
        .remove(0);
    let me = th.client.me().await.id;
    let mut boards = Vec::new();
    for _ in 0..50 {
        let board = th
            .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Private)
            .await;
        boards.push(format!("'{}'", board.id));
    }
    let boards = boards.join(", ");
    let wiki = new_wiki(&th.client).await;
    run("INSERT INTO users (id, username, email, password_hash, created_at, updated_at) \
         SELECT gen_random_uuid(), 'member' || g, 'member' || g || '@example.test', 'x', now(), now() \
         FROM generate_series(1, 3000) AS g"
        .to_owned())
    .await;
    run(format!(
        "INSERT INTO organization_members (org_id, user_id, role, created_at) \
         SELECT '{org}', id, 'member', now() FROM users WHERE username LIKE 'member%'"
    ))
    .await;
    let bodies = bodies();
    run(format!(
        "WITH t (n, body, v) AS (VALUES {bodies}), \
         g AS (SELECT g, gen_random_uuid() AS id, (ARRAY[{boards}])[1 + g % 50]::uuid AS board \
               FROM generate_series(0, 49999) AS g), \
         made AS (INSERT INTO blocks (id, org_id, container_id, type, title, fields, body_text, \
                  created_by, modified_by, created_at, updated_at) \
                  SELECT g.id, '{org}', g.board, 'card', '카드 ' || g.g, '{{}}', t.body, \
                         '{me}', '{me}', now(), now() - g.g * interval '1 second' \
                  FROM g JOIN t ON t.n = g.g % {count} RETURNING id) \
         INSERT INTO search_blocks (org_id, block_id, title, body, search_vector, \
                                    analyzer_version, updated_at) \
         SELECT '{org}', g.id, '카드 ' || g.g, t.body, {title} || t.v, {version}, now() \
         FROM g JOIN t ON t.n = g.g % {count} JOIN made ON made.id = g.id",
        count = BODIES.len(),
        title = vector("카드", 'A'),
        version = fvoci_analyzer::ANALYZER_VERSION,
    ))
    .await;
    run(format!(
        "INSERT INTO blocks (id, org_id, container_id, parent_id, type, title, fields, body_text, \
                             created_by, modified_by, created_at, updated_at) \
         SELECT gen_random_uuid(), '{org}', c.container_id, c.id, 'comment', '', '{{}}', \
                '댓글 ' || g, '{me}', '{me}', now(), now() \
         FROM blocks AS c CROSS JOIN generate_series(1, 4) AS g \
         WHERE c.org_id = '{org}' AND c.type = 'card'"
    ))
    .await;
    run(format!(
        "WITH t (n, body, v) AS (VALUES {bodies}), \
         g AS (SELECT g, gen_random_uuid() AS id FROM generate_series(0, 1999) AS g), \
         made AS (INSERT INTO blocks (id, org_id, container_id, type, title, fields, body_text, \
                  created_by, modified_by, created_at, updated_at) \
                  SELECT g.id, '{org}', '{wiki}', 'page', '쪽 ' || g.g, '{{}}', t.body, \
                         '{me}', '{me}', now(), now() \
                  FROM g JOIN t ON t.n = g.g % {count} RETURNING id) \
         INSERT INTO search_blocks (org_id, block_id, title, body, search_vector, \
                                    analyzer_version, updated_at) \
         SELECT '{org}', g.id, '쪽 ' || g.g, t.body, t.v, {version}, now() \
         FROM g JOIN t ON t.n = g.g % {count} JOIN made ON made.id = g.id",
        count = BODIES.len(),
        version = fvoci_analyzer::ANALYZER_VERSION,
    ))
    .await;
    run(format!(
        "WITH c AS (SELECT id, container_id, row_number() OVER (ORDER BY id) AS g FROM blocks \
                    WHERE org_id = '{org}' AND type = 'card' LIMIT 5000), \
         f AS (INSERT INTO files (id, container_id, name, original_name, extension, size, path, \
                                  created_at, org_id, search_text, search_text_extracted, \
                                  search_vector, analyzer_version) \
               SELECT gen_random_uuid(), c.container_id, 'f' || c.g, \
                      CASE WHEN c.g % 50 = 0 THEN 'quarterly-report-' ELSE 'notes-' END \
                      || c.g || '.pdf', '.pdf', 1, '{org}/' || c.container_id || '/f' || c.g, \
                      now(), '{org}', '첨부 문서 본문', true, {file}, {version} \
               FROM c RETURNING container_id, name) \
         INSERT INTO file_refs (block_id, container_id, name, in_block, org_id) \
         SELECT c.id, c.container_id, 'f' || c.g, true, '{org}' FROM c",
        file = vector("첨부 문서 본문", 'B'),
        version = fvoci_analyzer::ANALYZER_VERSION,
    ))
    .await;
    seed_papers(th, &org, &me).await;
    // As the owner: the server's role owns no table, and its ANALYZE skips them all.
    th.execute_as_administrator("ANALYZE").await;
    (org, boards)
}

/// 10,000 papers of 20 pages each in the drive of the workspace, past the store, on one
/// blob they share: their pages written from the seeded bodies, analyzed as the ingest
/// analyzes them.
async fn seed_papers(th: &crate::common::TestServer, org: &str, me: &str) {
    let root = th
        .app
        .store()
        .for_org(org)
        .expect("the organization's scope")
        .ensure_workspace_root(TEST_WORKSPACE_ID, me)
        .await
        .expect("the drive of the workspace")
        .id;
    let blob = fvoci_model::new_id();
    let bodies = bodies();
    th.execute_as_administrator(&format!(
        "INSERT INTO blobs (org_id, blob_id, sha256, size, created_at) \
         VALUES ('{org}', '{blob}', sha256('fvoci-scale'::bytea), 1024, now())"
    ))
    .await;
    th.execute_as_administrator(&format!(
        "INSERT INTO dav_nodes (id, org_id, root_kind, owner_id, workspace_id, parent_id, name, \
                                kind, blob_id, size, etag, content_type, is_metadata_hidden, \
                                created_by, created_at, updated_at) \
         SELECT gen_random_uuid(), '{org}', 'workspace', NULL, '{TEST_WORKSPACE_ID}', '{root}', \
                'paper-' || g || '.pdf', 'resource', '{blob}', 1024, 'e-' || g, \
                'application/pdf', false, '{me}', now(), now() \
         FROM generate_series(1, 10000) AS g"
    ))
    .await;
    th.execute_as_administrator(&format!(
        "WITH t (n, body, v) AS (VALUES {bodies}) \
         INSERT INTO library_pages (org_id, dav_node_id, page_number, content_text, \
                                    search_vector, analyzer_version, source_etag, updated_at) \
         SELECT n.org_id, n.id, p, t.body || ' (' || n.name || ' p.' || p || ')', t.v, \
                {version}, n.etag, now() \
         FROM dav_nodes AS n CROSS JOIN generate_series(1, 20) AS p \
         JOIN t ON t.n = (abs(hashtext(n.name)::bigint) + p) % {count} \
         WHERE n.org_id = '{org}' AND n.parent_id = '{root}'",
        count = BODIES.len(),
        version = fvoci_analyzer::ANALYZER_VERSION,
    ))
    .await;
}

/// The plans of the helpers as the server's role runs them, for each query, in the
/// organization's scope (`fvoci.org`), as a search does.
#[expect(clippy::print_stdout, reason = "the measurement is for the report")]
async fn explain(th: &crate::common::TestServer, org: &str, boards: &str) {
    let scoped = th
        .app
        .store()
        .for_org(org)
        .expect("the organization's scope");
    let me = th.client.me().await.id;
    let role = scoped
        .texts_unchecked("SELECT current_user::text")
        .await
        .expect("the server's role")
        .remove(0);
    for (what, asked) in ASKED {
        let Some(query) = fvoci_analyzer::analyze_query(asked) else {
            continue;
        };
        let words = query.tsquery().replace('\'', "''");
        let rank = query.rank_tsquery().replace('\'', "''");
        let text = asked.replace('\'', "''");
        let types = "ARRAY['card', 'page', 'entry', 'unit']::text[]";
        let containers = format!("ARRAY[{boards}]::uuid[]");
        let ws = TEST_WORKSPACE_ID;
        // The pages of the papers as the search asks them: three times its limit of
        // 20 up to their own 50, twice that taken to rank.
        let helpers = [
            format!(
                "workspace_search_fts('{ws}', {containers}, {types}, true, '{words}'::tsquery, \
                 '{rank}'::tsquery, 40)"
            ),
            format!("workspace_search_trgm('{ws}', {containers}, {types}, true, '{text}', 40)"),
            format!(
                "paper_search_pages_fts('{me}', '{ws}', 'all', '{words}'::tsquery, \
                 '{rank}'::tsquery, '{text}', 100)"
            ),
            format!("paper_search_pages_trgm('{me}', '{ws}', 'all', '%{text}%', '{text}', 100)"),
        ];
        for helper in helpers {
            // The plan inside the helper, called by the server's role: to the log of
            // PostgreSQL (`auto_explain`, nested statements), read from there.
            th.execute_as_administrator(&format!(
                "DO $$ BEGIN EXECUTE 'LOAD ''auto_explain'''; \
                 PERFORM set_config('auto_explain.log_min_duration', '0', true); \
                 PERFORM set_config('auto_explain.log_nested_statements', 'on', true); \
                 PERFORM set_config('auto_explain.log_analyze', 'on', true); \
                 PERFORM set_config('auto_explain.log_buffers', 'on', true); \
                 PERFORM set_config('fvoci.org', '{org}', true); \
                 SET LOCAL ROLE {role}; PERFORM * FROM {helper}; END $$"
            ))
            .await;
            let plan = scoped
                .texts_unchecked(&format!(
                    "EXPLAIN (ANALYZE, BUFFERS) SELECT * FROM {helper}"
                ))
                .await
                .expect("the plan");
            println!("=== {what} {asked:?}: {helper:.40}\n{}", plan.join("\n"));
        }
    }
}
