//! A workspace of five beside one of twenty-five thousand, the vectors of one
//! organization or its own workspace: the index's read ends short of it (it stops before
//! `hnsw.max_scan_tuples`), and the exact read of its own vectors gives it its full top-k
//! through its blocks' key, never by reading every vector of the organization.

use sqlx::Row as _;

use super::{five_cards, nearest};
use crate::common::{self, TestStore};
use crate::embeddings::{activate, model, rows, vector};

#[tokio::test]
async fn five_chunks_get_their_full_top_k_past_the_20000_scan_cap() {
    let test = common::setup().await;
    let active = model("BAAI/bge-m3");
    let (big_org, big_workspace) = common::organization(&test, "big25k").await;
    let big = test.for_org(&big_org).expect("id");
    activate(&test, &test.org_id, &active).await;
    activate(&big, &big_org, &active).await;

    // Seed 25,000 chunks (past hnsw.max_scan_tuples = 20,000!) in big_org,
    // using a 64-vector pool near the query so HNSW builds quickly and visits all 20,000
    // before any antipodal vector of the small workspace.
    let big_user = common::user(&big, "many25k").await;
    common::works_in(&big, &big_workspace, &big_user).await;
    let board = common::create_test_boards(&big, &big_workspace, &big_user, 1)
        .await
        .remove(0);
    let query_vec = vector(7);
    let q_text = query_vec.to_sql_text();
    common::execute_raw(
        &test.administrator_database_connection(),
        &format!(
            "WITH ids AS (SELECT gen_random_uuid() AS id FROM generate_series(1, 400)), \
             ins_b AS (INSERT INTO blocks (id, org_id, container_id, type, title, fields, created_at, updated_at) \
                       SELECT id, '{big_org}', '{}', 'card', '큰', '{{}}'::jsonb, now(), now() FROM ids RETURNING id), \
             ins_s AS (INSERT INTO search_blocks (org_id, block_id, title, body, search_vector, analyzer_version, updated_at) \
                       SELECT '{big_org}', id, '큰', '본문', ''::tsvector, 1, now() FROM ins_b RETURNING block_id), \
             pool AS (SELECT i, l2_normalize(ARRAY(SELECT random() - 0.5 FROM generate_series(1, 1024) WHERE i >= 0)::halfvec(1024)) AS v \
                      FROM generate_series(0, 63) AS i) \
             INSERT INTO block_vectors (org_id, block_id, chunk, provider, model, dimensions, embedding) \
             SELECT '{big_org}', s.block_id, g, 'hosted', 'BAAI/bge-m3', 1024, p.v \
             FROM ins_s AS s CROSS JOIN generate_series(0, 63) AS g \
             JOIN pool AS p ON p.i = g \
             LIMIT 25000; \
             DELETE FROM embedding_jobs WHERE org_id = '{big_org}'; \
             ANALYZE block_vectors; ANALYZE blocks; ANALYZE containers;",
            board.id
        ),
    )
    .await;
    assert_eq!(rows(&test, "block_vectors").await, 25_000);

    // Small org (5 chunks) with vectors pointing away from query so HNSW visits the 25k random ones first.
    let small_user = common::user(&test, "small25k").await;
    let small_cards = five_cards(&test, &test.org_id, &test.workspace_id, &small_user).await;
    // Flip small_cards vectors to be antipodal to query_vec so HNSW visits all 25,000 other tuples before them!
    let anti: Vec<f32> = query_vec.components().iter().map(|c| -c).collect();
    let anti_emb = fvoci_model::search::embedding::Embedding::parse(&anti).expect("anti");
    common::execute_raw(
        &test.administrator_database_connection(),
        &format!(
            "UPDATE block_vectors SET embedding = '{}'::halfvec(1024) WHERE org_id = '{}'; \
             ANALYZE block_vectors;",
            anti_emb.to_sql_text(),
            test.org_id
        ),
    )
    .await;

    // Small workspace inside big_org (5 chunks) also antipodal to query_vec.
    let beside = common::workspace(&big).await;
    let beside_user = common::user(&big, "beside25k").await;
    let beside_cards = five_cards(&big, &big_org, &beside, &beside_user).await;
    common::execute_raw(
        &test.administrator_database_connection(),
        &format!(
            "UPDATE block_vectors SET embedding = '{}'::halfvec(1024) \
             WHERE org_id = '{big_org}' AND block_id IN (SELECT id FROM blocks WHERE container_id IN (SELECT id FROM containers WHERE workspace_id = '{beside}')); \
             ANALYZE block_vectors;",
            anti_emb.to_sql_text()
        ),
    )
    .await;

    for k in [10, 50] {
        for (store, workspace_id, cards, label) in [
            (
                &test.store,
                &test.workspace_id,
                &small_cards,
                "small org of 5 beside 25,000",
            ),
            (
                &big,
                &beside,
                &beside_cards,
                "small workspace of 5 beside 25,000",
            ),
        ] {
            let (mut ids, took) = nearest(store, workspace_id, 7, k).await;
            ids.sort();
            assert_eq!(
                &ids,
                cards,
                "{label}: must get all 5 past the 20,000 HNSW scan cap at k={k} (got {} hits)",
                ids.len()
            );
            eprintln!("past-cap {label} k={k}: {} hits in {took:?}", ids.len());
        }
    }

    for shown in assert_the_reads(&test, &big_org, &big_workspace, &beside, &q_text).await {
        eprintln!("{shown}");
    }
    test.teardown().await;
}

/// The plans of `workspace_search_nearest`'s reads, made as its owner (it is SECURITY
/// DEFINER, and the tests' databases are the superuser's) under its own settings, after
/// holding each small tenant's exact read, as the function makes it, to its blocks' key.
async fn assert_the_reads(
    test: &TestStore,
    big_org: &str,
    big_workspace: &str,
    beside: &str,
    q_text: &str,
) -> Vec<String> {
    let by_index = plan(test, &index_read(big_org, big_workspace, q_text)).await;
    assert!(
        by_index.contains("block_vectors_embedding_idx"),
        "the big workspace is read by the index:\n{by_index}"
    );
    let first_read = plan(test, &index_read(big_org, beside, q_text)).await;
    let mut shown = vec![
        format!("past-cap plan of the big workspace, by the index:\n{by_index}"),
        format!("past-cap plan of the small workspace's first read, by the index:\n{first_read}"),
    ];
    for (label, org, workspace) in [
        (
            "small org",
            test.org_id.as_str(),
            test.workspace_id.as_str(),
        ),
        ("small workspace", big_org, beside),
    ] {
        let exactly = plan(test, &exact_read(org, workspace, q_text)).await;
        shown.push(format!(
            "past-cap plan of the {label}, read exactly:\n{exactly}"
        ));
        let (whole, by_key) = scans_of_a_search(test, org, workspace, q_text).await;
        assert!(
            whole == 0 && by_key > 0,
            "the {label}'s exact read goes through its blocks' key, never all of block_vectors \
             ({whole} whole reads, {by_key} through the key)"
        );
    }
    shown
}

/// How often `workspace_search_nearest`, asked as its owner for `workspace`, read all of
/// `block_vectors` and its key `block_vectors_pkey`, as the transaction's statistics count.
async fn scans_of_a_search(test: &TestStore, org: &str, workspace: &str, q: &str) -> (i64, i64) {
    let mut conn = common::connect_past_the_store(&test.administrator_database_connection()).await;
    let answered = sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
        "BEGIN; SET LOCAL fvoci.org = '{org}'; \
         SELECT count(*) FROM workspace_search_nearest('{workspace}', NULL, ARRAY['card'], \
             true, 'hosted', 'BAAI/bge-m3', '{q}'::halfvec(1024), 10); \
         SELECT seq_scan, pg_stat_get_xact_numscans('block_vectors_pkey'::regclass) \
         FROM pg_stat_xact_user_tables WHERE relname = 'block_vectors'; COMMIT;"
    )))
    .fetch_all(&mut conn)
    .await
    .expect("the scans");
    let counts = answered.last().expect("the counts");
    (
        counts.try_get(0).expect("whole"),
        counts.try_get(1).expect("by key"),
    )
}

/// `workspace_search_nearest`'s first read of a workspace, by the index of every
/// organization.
fn index_read(org: &str, workspace: &str, q_text: &str) -> String {
    format!(
        "SELECT v.block_id, (v.embedding <=> '{q_text}'::halfvec(1024))::double precision \
         FROM block_vectors AS v \
         JOIN blocks AS b ON b.org_id = v.org_id AND b.id = v.block_id \
         JOIN containers AS c ON c.org_id = b.org_id AND c.id = b.container_id \
         WHERE v.org_id = '{org}' AND c.workspace_id = '{workspace}' \
           AND v.provider = 'hosted' AND v.model = 'BAAI/bge-m3' AND v.dimensions = 1024 \
         ORDER BY v.embedding <=> '{q_text}'::halfvec(1024) LIMIT 40"
    )
}

/// Its exact read of the workspace's own vectors, when the first ends short.
fn exact_read(org: &str, workspace: &str, q_text: &str) -> String {
    format!(
        "SELECT b.id, (v.embedding <=> '{q_text}'::halfvec(1024))::double precision \
         FROM containers AS c \
         JOIN blocks AS b ON b.org_id = c.org_id AND b.container_id = c.id \
         CROSS JOIN LATERAL (SELECT bv.embedding FROM block_vectors AS bv \
             WHERE bv.org_id = b.org_id AND bv.block_id = b.id AND bv.provider = 'hosted' \
               AND bv.model = 'BAAI/bge-m3' AND bv.dimensions = 1024 OFFSET 0) AS v \
         WHERE c.org_id = '{org}' AND c.workspace_id = '{workspace}' \
         LIMIT 20000"
    )
}

/// The plan of `select` as the function's owner makes it, under the function's settings.
async fn plan(test: &TestStore, select: &str) -> String {
    let mut conn = common::connect_past_the_store(&test.administrator_database_connection()).await;
    let rows = sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
        "BEGIN; SET LOCAL hnsw.iterative_scan = 'relaxed_order'; \
         SET LOCAL hnsw.ef_search = 100; SET LOCAL hnsw.max_scan_tuples = 20000; \
         EXPLAIN (ANALYZE, BUFFERS) {select}; COMMIT;"
    )))
    .fetch_all(&mut conn)
    .await
    .expect("the plan");
    rows.iter()
        .map(|row| row.try_get::<String, _>(0).expect("a line of the plan"))
        .collect::<Vec<_>>()
        .join("\n")
}
