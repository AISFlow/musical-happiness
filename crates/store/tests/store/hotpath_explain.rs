//! `EXPLAIN (ANALYZE, BUFFERS)` audit for PostgreSQL 18 hot-path queries under real
//! `org_wall` RLS (`fvoci` non-superuser role) on populated, analyzed tables.

use fvoci_model::{OrgRole, WorkspaceRole, new_id};
use sqlx::Connection as _;
use sqlx::postgres::PgConnection;

use crate::common::{self, TestStore};

struct SeededHotpaths {
    test: TestStore,
    user_id: String,
    trip_ids: Vec<String>,
}

async fn run_explain(conn: &mut PgConnection, setting_sql: &str, query: &str) -> Vec<String> {
    let mut tx = conn.begin().await.expect("begin explain tx");
    sqlx::raw_sql(sqlx::AssertSqlSafe(setting_sql.to_owned()))
        .execute(&mut *tx)
        .await
        .expect("set tenant guc");
    let explained = format!("EXPLAIN (ANALYZE, BUFFERS) {query}");
    let rows: Vec<(String,)> = sqlx::query_as(sqlx::AssertSqlSafe(explained))
        .fetch_all(&mut *tx)
        .await
        .expect("explain query");
    tx.rollback().await.expect("rollback explain tx");
    rows.into_iter().map(|(line,)| line).collect()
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
           CASE WHEN row_number() OVER (ORDER BY id) <= 1500 THEN '{user_id}'::uuid \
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

fn assert_uses_index(name: &str, lines: &[String], index: &str, no_seq_scan_table: &str) {
    let plan = lines.join("\n");
    assert!(
        plan.contains(index),
        "{name}: expected plan to use `{index}`, got:\n{plan}"
    );
    let seq = format!("Seq Scan on {no_seq_scan_table}");
    assert!(
        !plan.contains(&seq),
        "{name}: unexpected `{seq}` in plan:\n{plan}"
    );
}

async fn check_today_and_goal_plans(conn: &mut PgConnection, s: &SeededHotpaths, org_set: &str) {
    let reviews_sql = format!(
        "SELECT ur.id, ur.unit_id, ur.container_id, c.title, b.title, ur.scheduled_date \
         FROM unit_reviews AS ur \
         JOIN blocks AS b ON b.id = ur.unit_id \
         JOIN containers AS c ON c.id = b.container_id \
         JOIN workspaces AS w ON w.id = c.workspace_id \
         JOIN organizations AS o ON o.id = w.org_id \
         JOIN workspace_members AS wm ON wm.workspace_id = w.id AND wm.user_id = ur.user_id \
         WHERE ur.user_id = '{}'::uuid AND ur.org_id = '{}'::uuid \
           AND ur.completed_at IS NULL AND ur.scheduled_date <= '2026-12-16' \
           AND b.container_id = ur.container_id AND b.type = 'unit' \
           AND c.workspace_id = '{}'::uuid AND c.kind = 'course' AND c.is_template = false \
           AND w.org_id = '{}'::uuid AND w.deleted_at IS NULL AND o.deleted_at IS NULL \
           AND ur.org_id = b.org_id AND b.org_id = c.org_id AND c.org_id = w.org_id AND wm.org_id = w.org_id \
           AND EXISTS (SELECT 1 FROM container_members AS cm WHERE cm.container_id = c.id AND cm.user_id = ur.user_id AND cm.org_id = c.org_id) \
         ORDER BY ur.scheduled_date ASC, ur.created_at ASC, ur.id ASC",
        s.user_id, s.test.org_id, s.test.workspace_id, s.test.org_id
    );
    let p1 = run_explain(conn, org_set, &reviews_sql).await;
    assert_uses_index(
        "1_unit_reviews_today",
        &p1,
        "unit_reviews_user_pending_scheduled_idx",
        "unit_reviews",
    );
    assert_uses_index(
        "1_unit_reviews_today",
        &p1,
        "containers_workspace_kind_idx",
        "containers",
    );

    let meetings_sql = format!(
        "SELECT m.id, m.container_id, c.title, m.title, m.starts_at, m.location \
         FROM course_meetings AS m \
         JOIN containers AS c ON c.id = m.container_id \
         JOIN workspaces AS w ON w.id = c.workspace_id \
         JOIN organizations AS o ON o.id = w.org_id \
         JOIN workspace_members AS wm ON wm.workspace_id = w.id AND wm.user_id = '{}'::uuid \
         WHERE m.org_id = '{}'::uuid AND c.workspace_id = '{}'::uuid \
           AND c.kind = 'course' AND c.is_template = false \
           AND m.starts_at >= timestamptz '2026-12-16 00:00:00+00' \
           AND m.starts_at <= timestamptz '2026-12-18 00:00:00+00' \
           AND w.org_id = '{}'::uuid AND w.deleted_at IS NULL AND o.deleted_at IS NULL \
           AND m.org_id = c.org_id AND c.org_id = w.org_id AND wm.org_id = w.org_id \
           AND EXISTS (SELECT 1 FROM container_members AS cm WHERE cm.container_id = c.id AND cm.user_id = wm.user_id AND cm.org_id = c.org_id) \
         ORDER BY m.starts_at ASC, m.id ASC LIMIT 101",
        s.user_id, s.test.org_id, s.test.workspace_id, s.test.org_id
    );
    let p2 = run_explain(conn, org_set, &meetings_sql).await;
    assert_uses_index(
        "2_course_meetings_today",
        &p2,
        "course_meetings_org_starts_at_idx",
        "course_meetings",
    );

    let cards_sql = format!(
        "SELECT b.id, b.number, b.title, c.id, b.due_date \
         FROM card_assignees AS ca \
         JOIN blocks AS b ON b.id = ca.card_id AND b.container_id = ca.container_id \
         JOIN containers AS c ON c.id = ca.container_id \
         JOIN workspaces AS w ON w.id = c.workspace_id \
         JOIN organizations AS o ON o.id = w.org_id \
         JOIN workspace_members AS wm ON wm.workspace_id = w.id AND wm.user_id = ca.user_id \
         WHERE ca.org_id = '{}'::uuid AND ca.user_id = '{}'::uuid \
           AND c.workspace_id = '{}'::uuid AND c.kind = 'board' AND c.is_template = false \
           AND b.type = 'card' AND b.is_done = false AND b.due_date IS NOT NULL \
           AND b.due_date <= '2026-12-18' AND w.org_id = '{}'::uuid \
           AND w.deleted_at IS NULL AND o.deleted_at IS NULL \
           AND ca.org_id = b.org_id AND b.org_id = c.org_id AND c.org_id = w.org_id AND wm.org_id = w.org_id \
         ORDER BY b.due_date ASC, b.created_at ASC, b.id ASC LIMIT 132",
        s.test.org_id, s.user_id, s.test.workspace_id, s.test.org_id
    );
    let p3 = run_explain(conn, org_set, &cards_sql).await;
    assert_uses_index("3_cards_today", &p3, "blocks_due_date_idx", "blocks");

    let goals_sql = format!(
        "SELECT g.id, g.title, \
           (SELECT max(c.created_at) FROM goal_checkins AS c \
            WHERE c.org_id = g.org_id AND c.goal_id = g.id) AS last_checkin_at \
         FROM goals AS g \
         WHERE g.archived_at IS NULL \
           AND g.status IN ('on_track', 'at_risk', 'off_track') \
           AND g.org_id = '{}'::uuid AND g.workspace_id = '{}'::uuid \
           AND g.owner_user_id = '{}'::uuid \
         ORDER BY last_checkin_at ASC NULLS FIRST, g.id",
        s.test.org_id, s.test.workspace_id, s.user_id
    );
    let p4 = run_explain(conn, org_set, &goals_sql).await;
    assert_uses_index(
        "4_goals_due_checkins",
        &p4,
        "goals_owner_active_idx",
        "goals",
    );
}

#[tokio::test]
async fn audit_hotpath_explain_plans() {
    let s = seed_hotpaths().await;
    let mut conn = PgConnection::connect(&s.test.database_connection())
        .await
        .expect("connect as fvoci role");
    let org_set = format!("SELECT set_config('fvoci.org', '{}', true)", s.test.org_id);
    let sys_set = "SELECT set_config('fvoci.system', 'on', true)";

    check_today_and_goal_plans(&mut conn, &s, &org_set).await;

    let notif_unread_sql = format!(
        "SELECT COUNT(*) FROM notifications \
         WHERE read_at IS NULL AND recipient_id = '{}'::uuid \
           AND EXISTS (SELECT 1 FROM organizations AS live_org \
             WHERE live_org.id = notifications.org_id AND live_org.deleted_at IS NULL \
               AND (live_org.kind = 'personal' OR (live_org.kind = 'shared' \
                 AND NOT EXISTS (SELECT 1 FROM oidc_providers AS p \
                   WHERE p.org_id = live_org.id AND p.sso_required = true))))",
        s.user_id
    );
    let p5b = run_explain(&mut conn, sys_set, &notif_unread_sql).await;
    assert_uses_index(
        "5b_notifications_unread_count",
        &p5b,
        "Index Only Scan using notifications_unread_idx",
        "notifications",
    );

    let notif_inbox_sql = format!(
        "SELECT id, org_id, kind, updated_at FROM notifications \
         WHERE recipient_id = '{}'::uuid AND archived_at IS NULL \
           AND EXISTS (SELECT 1 FROM organizations AS live_org \
             WHERE live_org.id = notifications.org_id AND live_org.deleted_at IS NULL \
               AND (live_org.kind = 'personal' OR (live_org.kind = 'shared' \
                 AND NOT EXISTS (SELECT 1 FROM oidc_providers AS p \
                   WHERE p.org_id = live_org.id AND p.sso_required = true)))) \
         ORDER BY updated_at DESC, id DESC LIMIT 30",
        s.user_id
    );
    let p5c = run_explain(&mut conn, sys_set, &notif_inbox_sql).await;
    assert_uses_index(
        "5c_notifications_inbox",
        &p5c,
        "notifications_inbox_idx",
        "notifications",
    );

    let trips_sql = format!(
        "SELECT c.id, c.title, c.icon, s.start_date, s.end_date \
         FROM containers AS c \
         LEFT JOIN trip_settings AS s ON s.container_id = c.id AND s.org_id = c.org_id \
         LEFT JOIN container_members AS cm ON cm.container_id = c.id AND cm.user_id = '{}'::uuid AND cm.org_id = c.org_id \
         WHERE c.workspace_id = '{}'::uuid AND c.kind = 'trip' AND c.is_template = false \
         ORDER BY c.id ASC",
        s.user_id, s.test.workspace_id
    );
    let p6 = run_explain(&mut conn, &org_set, &trips_sql).await;
    assert_uses_index(
        "6_containers_readable_trips",
        &p6,
        "containers_workspace_kind_idx",
        "containers",
    );

    let trip_list = s
        .trip_ids
        .iter()
        .map(|id| format!("'{id}'::uuid"))
        .collect::<Vec<_>>()
        .join(", ");
    let trip_notes_sql = format!(
        "SELECT container_id, id, title, fields ->> 'tripSectionKind', fields ->> 'dayDate', \
           body_tasks_total, body_tasks_done \
         FROM blocks WHERE org_id = '{}'::uuid AND type = 'page' AND parent_id IS NULL \
           AND container_id IN ({trip_list}) ORDER BY container_id ASC, id ASC",
        s.test.org_id
    );
    let p7 = run_explain(&mut conn, &org_set, &trip_notes_sql).await;
    assert_uses_index(
        "7_blocks_trip_notes",
        &p7,
        "blocks_container_type_created_at_idx",
        "blocks",
    );

    conn.close().await.expect("close");
    s.test.teardown().await;
}
