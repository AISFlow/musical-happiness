//! `EXPLAIN (ANALYZE, BUFFERS)` audit for PostgreSQL 17–19 hot-path queries running the
//! **exact production SQL builders** under `SET LOCAL plan_cache_mode = force_generic_plan`
//! (`PREPARE` + `EXPLAIN (ANALYZE, BUFFERS) EXECUTE`) with real `org_wall` RLS (`fvoci`
//! non-superuser role) on populated, analyzed tables.

use std::num::NonZeroU32;

use fvoci_model::{NotificationFilter, OrgRole, WorkspaceRole, new_id};
use fvoci_store::{Making, NotificationReader, Paging};
use sqlx::Connection as _;
use sqlx::postgres::PgConnection;

use crate::common::{self, TestStore};

struct SeededHotpaths {
    test: TestStore,
    user_id: String,
    trip_ids: Vec<String>,
}

async fn seed_hotpaths() -> SeededHotpaths {
    let test = common::setup().await;
    let user_id = common::user(&test, "hotpath_u1").await;
    let other_user = common::user(&test, "hotpath_u2").await;
    let other_ws = common::workspace(&test).await;
    let (other_org, other_org_ws) = common::organization(&test, "Other Org").await;
    for uid in [&user_id, &other_user] {
        test.add_workspace_member(&other_ws, uid, WorkspaceRole::Member)
            .await
            .expect("other ws member");
    }
    let other_store = test.store.for_org(&other_org).expect("other org");
    other_store
        .add_organization_member(&user_id, OrgRole::Member)
        .await
        .expect("other org member");
    other_store
        .add_workspace_member(&other_org_ws, &user_id, WorkspaceRole::Member)
        .await
        .expect("other org ws member");

    let admin = test.administrator_database_connection();
    seed_containers_and_blocks(
        &admin,
        &test.org_id,
        &test.workspace_id,
        &other_ws,
        &user_id,
        &other_user,
    )
    .await;
    seed_courses_reviews_meetings(
        &admin,
        &test.org_id,
        &test.workspace_id,
        &user_id,
        &other_user,
    )
    .await;
    seed_goals_and_notifications(
        &admin,
        &test.org_id,
        &other_org,
        &test.workspace_id,
        &other_ws,
        &user_id,
        &other_user,
    )
    .await;

    let mut conn = PgConnection::connect(&admin).await.expect("admin connect");
    let trip_ids: Vec<(String,)> = sqlx::query_as(
        "SELECT id::text FROM containers WHERE org_id = $1::uuid AND workspace_id = $2::uuid \
         AND kind = 'trip' ORDER BY id LIMIT 5",
    )
    .bind(&test.org_id)
    .bind(&test.workspace_id)
    .fetch_all(&mut conn)
    .await
    .expect("trip ids");
    sqlx::raw_sql("ANALYZE")
        .execute(&mut conn)
        .await
        .expect("analyze");
    conn.close().await.expect("close admin");

    SeededHotpaths {
        test,
        user_id,
        trip_ids: trip_ids.into_iter().map(|(id,)| id).collect(),
    }
}

async fn seed_containers_and_blocks(
    admin_url: &str,
    org_id: &str,
    ws_id: &str,
    other_ws: &str,
    user_id: &str,
    other_user: &str,
) {
    let sql = format!(
        "INSERT INTO containers (id, workspace_id, created_by, modified_by, visibility, \
         minimum_role, title, description, icon, show_description, is_template, is_builtin, \
         template_version, properties, card_properties, created_at, updated_at, org_id, kind) \
         SELECT gen_random_uuid(), \
           CASE WHEN g % 3 = 0 THEN '{other_ws}'::uuid ELSE '{ws_id}'::uuid END, \
           '{user_id}'::uuid, '{user_id}'::uuid, \
           CASE WHEN g % 2 = 0 THEN 'open' ELSE 'private' END, \
           'editor', 'Container ' || g, '', '', false, (g % 25 = 0), false, 0, \
           '{{}}'::jsonb, '[]'::jsonb, now() - (g || ' minutes')::interval, now(), \
           '{org_id}'::uuid, \
           CASE WHEN g % 10 = 0 THEN 'trip' WHEN g % 5 = 0 THEN 'course' ELSE 'board' END \
         FROM generate_series(1, 300) AS g; \
         INSERT INTO container_members (container_id, user_id, org_id, role) \
         SELECT id, '{user_id}'::uuid, org_id, 'editor' FROM containers \
         WHERE org_id = '{org_id}'::uuid AND is_template = false ON CONFLICT DO NOTHING; \
         WITH boards AS ( \
           SELECT id, row_number() OVER (ORDER BY id) AS rn FROM containers \
           WHERE org_id = '{org_id}'::uuid AND workspace_id = '{ws_id}'::uuid \
             AND kind = 'board' AND is_template = false LIMIT 20 \
         ) \
         INSERT INTO blocks (id, container_id, created_by, modified_by, type, title, fields, \
           created_at, updated_at, org_id, due_date, is_done) \
         SELECT gen_random_uuid(), b.id, '{user_id}'::uuid, '{user_id}'::uuid, 'card', \
           'Card ' || g, '{{}}'::jsonb, now() - (g || ' seconds')::interval, now(), \
           '{org_id}'::uuid, \
           CASE WHEN g <= 20 THEN '2026-12-15' WHEN g <= 2000 THEN '2026-12-10' ELSE '2027-06-01' END, \
           (g > 20 AND g <= 4000) \
         FROM generate_series(1, 6000) AS g \
         JOIN boards b ON b.rn = ((g - 1) % 20) + 1; \
         INSERT INTO card_assignees (org_id, container_id, card_id, user_id) \
         SELECT org_id, container_id, id, \
           CASE WHEN (due_date = '2026-12-15' AND NOT is_done \
                      AND row_number() OVER (PARTITION BY (due_date = '2026-12-15' AND NOT is_done) ORDER BY id) <= 10) \
                  OR (NOT (due_date = '2026-12-15' AND NOT is_done) \
                      AND row_number() OVER (PARTITION BY (due_date = '2026-12-15' AND NOT is_done) ORDER BY id) <= 1490) \
                THEN '{user_id}'::uuid \
                ELSE '{other_user}'::uuid END \
         FROM blocks WHERE org_id = '{org_id}'::uuid AND type = 'card'; \
         INSERT INTO blocks (id, container_id, parent_id, created_by, modified_by, type, title, \
           fields, created_at, updated_at, org_id) \
         SELECT gen_random_uuid(), c.id, NULL, '{user_id}'::uuid, '{user_id}'::uuid, 'page', \
           'Trip Note ' || g, jsonb_build_object('tripSectionKind', 'day', 'dayDate', '2026-12-16'), \
           now(), now(), '{org_id}'::uuid \
         FROM containers c CROSS JOIN generate_series(1, 30) AS g \
         WHERE c.org_id = '{org_id}'::uuid AND c.kind = 'trip';"
    );
    common::execute_raw(admin_url, &sql).await;
}

async fn seed_courses_reviews_meetings(
    admin_url: &str,
    org_id: &str,
    ws_id: &str,
    user_id: &str,
    other_user: &str,
) {
    let sql = format!(
        "WITH courses AS ( \
           SELECT id, row_number() OVER (ORDER BY id) AS rn FROM containers \
           WHERE org_id = '{org_id}'::uuid AND workspace_id = '{ws_id}'::uuid \
             AND kind = 'course' AND is_template = false LIMIT 10 \
         ) \
         INSERT INTO blocks (id, container_id, created_by, modified_by, type, title, fields, \
           created_at, updated_at, org_id) \
         SELECT gen_random_uuid(), c.id, '{user_id}'::uuid, '{user_id}'::uuid, 'unit', \
           'Unit ' || g, '{{}}'::jsonb, now(), now(), '{org_id}'::uuid \
         FROM generate_series(1, 200) AS g \
         JOIN courses c ON c.rn = ((g - 1) % 10) + 1; \
         WITH units AS ( \
           SELECT id, container_id, row_number() OVER (ORDER BY id) AS rn FROM blocks \
           WHERE org_id = '{org_id}'::uuid AND type = 'unit' \
         ) \
         INSERT INTO unit_reviews (id, org_id, unit_id, container_id, user_id, scheduled_date, \
           completed_at, interval_days, created_at, updated_at) \
         SELECT gen_random_uuid(), '{org_id}'::uuid, u.id, u.container_id, \
           CASE WHEN g <= 6000 THEN '{user_id}'::uuid ELSE '{other_user}'::uuid END, \
           CASE WHEN g <= 20 THEN '2026-12-16' ELSE '2026-06-01' END, \
           CASE WHEN g <= 20 THEN NULL ELSE now() - '1 day'::interval END, \
           7, now() - (g || ' seconds')::interval, now() \
         FROM generate_series(1, 8000) AS g \
         JOIN units u ON u.rn = ((g - 1) % 200) + 1; \
         WITH courses AS ( \
           SELECT id, row_number() OVER (ORDER BY id) AS rn FROM containers \
           WHERE org_id = '{org_id}'::uuid AND workspace_id = '{ws_id}'::uuid \
             AND kind = 'course' AND is_template = false LIMIT 10 \
         ) \
         INSERT INTO course_meetings (id, org_id, container_id, title, starts_at, location, \
           notified_at, created_at, updated_at) \
         SELECT gen_random_uuid(), '{org_id}'::uuid, c.id, 'Meeting ' || g, \
           CASE WHEN g <= 10 THEN timestamptz '2026-12-16 12:00:00+00' + (g || ' minutes')::interval \
                ELSE timestamptz '2025-01-01 00:00:00+00' + (g || ' minutes')::interval END, \
           'Room 1', \
           CASE WHEN g % 2 = 0 THEN now() ELSE NULL END, \
           now(), now() \
         FROM generate_series(1, 4000) AS g \
         JOIN courses c ON c.rn = ((g - 1) % 10) + 1;"
    );
    common::execute_raw(admin_url, &sql).await;
}

async fn seed_goals_and_notifications(
    admin_url: &str,
    org_id: &str,
    other_org: &str,
    ws_id: &str,
    other_ws: &str,
    user_id: &str,
    other_user: &str,
) {
    let dummy_block = new_id();
    let dummy_container = new_id();
    let sql = format!(
        "INSERT INTO goals (id, org_id, workspace_id, owner_user_id, created_by, title, status, \
           archived_at, created_at, updated_at) \
         SELECT gen_random_uuid(), '{org_id}'::uuid, \
           CASE WHEN g % 3 = 0 THEN '{other_ws}'::uuid ELSE '{ws_id}'::uuid END, \
           CASE WHEN g <= 1000 THEN '{user_id}'::uuid ELSE '{other_user}'::uuid END, \
           '{user_id}'::uuid, 'Goal ' || g, \
           CASE WHEN g <= 20 THEN 'on_track' WHEN g <= 500 THEN 'achieved' ELSE 'dropped' END, \
           CASE WHEN g > 20 AND g <= 800 THEN now() ELSE NULL END, \
           now(), now() \
         FROM generate_series(1, 2000) AS g; \
         INSERT INTO goal_checkins (id, org_id, workspace_id, goal_id, author_id, status, \
           progress_percent, created_at) \
         SELECT gen_random_uuid(), g.org_id, g.workspace_id, g.id, '{user_id}'::uuid, \
           'on_track', 50, now() - (n || ' days')::interval \
         FROM goals g CROSS JOIN generate_series(1, 3) AS n \
         WHERE g.org_id = '{org_id}'::uuid LIMIT 4000; \
         INSERT INTO notifications (id, org_id, recipient_id, kind, source_id, block_id, \
           container_id, created_at, updated_at, read_at, archived_at) \
         SELECT gen_random_uuid(), \
           CASE WHEN g % 4 = 0 THEN '{other_org}'::uuid ELSE '{org_id}'::uuid END, \
           CASE WHEN g <= 5000 THEN '{user_id}'::uuid ELSE '{other_user}'::uuid END, \
           'mention', '{dummy_block}'::uuid, '{dummy_block}'::uuid, '{dummy_container}'::uuid, \
           now() - (g || ' seconds')::interval, now() - (g || ' seconds')::interval, \
           CASE WHEN g <= 10 THEN NULL ELSE now() - '1 hour'::interval END, \
           CASE WHEN g <= 30 THEN NULL ELSE now() - '1 hour'::interval END \
         FROM generate_series(1, 8000) AS g;"
    );
    common::execute_raw(admin_url, &sql).await;
}

/// Extracts total shared buffers (`hit + read`) from the root node's `Buffers:` line.
fn root_shared_buffers(lines: &[String]) -> u64 {
    let Some(line) = lines
        .iter()
        .find(|line| line.trim_start().starts_with("Buffers: shared "))
    else {
        return 0;
    };
    let mut total = 0_u64;
    for token in line.split_whitespace() {
        for prefix in ["hit=", "read="] {
            if let Some(val) = token.strip_prefix(prefix)
                && let Ok(n) = val.parse::<u64>()
            {
                total = total.saturating_add(n);
            }
        }
    }
    total
}

/// Extracts actual rows from the root node line (handles both PG17 integer `rows=20` and
/// PG18+ fractional `rows=20.00`).
fn root_actual_rows(lines: &[String]) -> u64 {
    let Some(root) = lines.first() else {
        return 0;
    };
    let Some((_, after_actual)) = root.split_once("actual time=") else {
        return 0;
    };
    for token in after_actual.split_whitespace() {
        if let Some(val) = token.strip_prefix("rows=") {
            let trimmed = val.trim_end_matches(')');
            if let Some(whole) = trimmed.split('.').next()
                && let Ok(n) = whole.parse::<u64>()
            {
                return n;
            }
        }
    }
    0
}

fn assert_generic_plan(
    name: &str,
    lines: &[String],
    expected_index: &str,
    no_seq_scan_table: &str,
    max_buffers: u64,
    expected_rows: std::ops::RangeInclusive<u64>,
) {
    let plan = lines.join("\n");
    assert!(
        plan.contains(expected_index),
        "{name}: expected generic plan to use `{expected_index}`, got:\n{plan}"
    );
    let seq = format!("Seq Scan on {no_seq_scan_table}");
    assert!(
        !plan.contains(&seq),
        "{name}: unexpected `{seq}` in generic plan:\n{plan}"
    );
    let buffers = root_shared_buffers(lines);
    assert!(
        buffers > 0 && buffers <= max_buffers,
        "{name}: expected 1..={max_buffers} shared buffers, got {buffers}:\n{plan}"
    );
    let rows = root_actual_rows(lines);
    assert!(
        expected_rows.contains(&rows),
        "{name}: expected rows in {expected_rows:?}, got {rows}:\n{plan}"
    );
}

async fn audit_org_today_plans(s: &SeededHotpaths) {
    let org_store = &s.test.store;
    let ws = &s.test.workspace_id;
    let uid = &s.user_id;

    // 1. Pending unit reviews due today (production SQL + inherited-membership joins)
    let p_reviews = org_store
        .explain_workspace_today_reviews_generic(ws, uid, "2026-12-16")
        .await
        .expect("explain reviews");
    assert_generic_plan(
        "1_unit_reviews_today",
        &p_reviews,
        "unit_reviews_user_pending_scheduled_idx",
        "unit_reviews",
        500,
        20..=20,
    );

    // 2. Upcoming course meetings (production SQL + inherited-membership joins)
    // 2026-12-16T00:00:00Z .. 2026-12-18T00:00:00Z
    let p_meetings = org_store
        .explain_workspace_today_meetings_generic(ws, uid, 1_797_379_200_000, 1_797_552_000_000)
        .await
        .expect("explain meetings");
    assert_generic_plan(
        "2_course_meetings_today",
        &p_meetings,
        "course_meetings_org_starts_at_idx",
        "course_meetings",
        300,
        10..=10,
    );

    // 3. Assigned due cards (production SQL + literal is_done=false & is_template=false)
    let p_cards = org_store
        .explain_workspace_today_cards_generic(ws, uid, "2026-12-18")
        .await
        .expect("explain cards");
    assert_generic_plan(
        "3_cards_today",
        &p_cards,
        "blocks_due_date_idx",
        "blocks",
        2500,
        10..=10,
    );

    // 4. Enrolled courses for workspace learning today (production SQL)
    let p_courses = org_store
        .explain_enrolled_courses_generic(ws, uid)
        .await
        .expect("explain enrolled courses");
    assert_generic_plan(
        "4_enrolled_courses_today",
        &p_courses,
        "containers_workspace_kind_idx",
        "containers",
        400,
        10..=30,
    );

    // 5. Due goal check-ins (production SQL + partial active-goal index)
    let p_goals = org_store
        .explain_due_goal_checkins_generic(ws, uid)
        .await
        .expect("explain goals");
    assert_generic_plan(
        "5_goals_due_checkins",
        &p_goals,
        "goals_owner_active_idx",
        "goals",
        150,
        10..=20,
    );
}

async fn audit_notification_and_trip_plans(s: &SeededHotpaths) {
    let org_store = &s.test.store;
    let sys_store = s.test.system();
    let ws = &s.test.workspace_id;
    let uid = &s.user_id;

    // 6. Unread notification count (production SQL + open-org wall EXISTS)
    let reader = NotificationReader {
        user_id: uid,
        making: Making::with_password(),
    };
    let p_unread = sys_store
        .explain_unread_notifications_generic(reader)
        .await
        .expect("explain unread notifications");
    assert_generic_plan(
        "6_notifications_unread_count",
        &p_unread,
        "notifications_unread_idx",
        "notifications",
        40,
        1..=1,
    );

    // 7. Notification inbox page (production SQL + open-org wall EXISTS)
    let p_inbox = sys_store
        .explain_notifications_found_generic(
            reader,
            NotificationFilter::INBOX,
            Paging {
                page: 0,
                per_page: NonZeroU32::new(30).expect("page size"),
            },
        )
        .await
        .expect("explain notifications inbox");
    assert_generic_plan(
        "7_notifications_inbox",
        &p_inbox,
        "notifications_inbox_idx",
        "notifications",
        60,
        1..=30,
    );

    // 8. Readable trips for today (production SQL + inherited-membership joins)
    let p_trips = org_store
        .explain_readable_trips_generic(ws, uid)
        .await
        .expect("explain readable trips");
    assert_generic_plan(
        "8_containers_readable_trips",
        &p_trips,
        "containers_workspace_kind_idx",
        "containers",
        250,
        10..=30,
    );

    // 9. Trip note checklist tasks (production SQL)
    let trip_refs: Vec<&str> = s.trip_ids.iter().map(String::as_str).collect();
    let p_trip_notes = org_store
        .explain_trip_note_tasks_generic(&trip_refs)
        .await
        .expect("explain trip notes");
    assert_generic_plan(
        "9_blocks_trip_notes",
        &p_trip_notes,
        "blocks_container_type_created_at_idx",
        "blocks",
        300,
        150..=150,
    );
}

#[tokio::test]
async fn audit_hotpath_generic_explain_plans() {
    let s = seed_hotpaths().await;
    audit_org_today_plans(&s).await;
    audit_notification_and_trip_plans(&s).await;
    s.test.teardown().await;
}
