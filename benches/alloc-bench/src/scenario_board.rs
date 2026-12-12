//! Scenario 1: High-concurrency JSON parse and serialize of a 2,000-card board snapshot.

use std::hint::black_box;
use std::sync::{Arc, Barrier};
use std::time::Instant;

use anyhow::{Context as _, Result};
use fvoci_model::{
    Block, BlockType, BoardSnapshot, Card, Container, ContainerMember, ContainerPermissions,
    ContainerRole, ContainerVisibility, JsonMap, User, new_id,
};
use serde::Serialize;
use serde_json::json;

/// Number of cards in the synthetic board snapshot.
const CARD_COUNT: usize = 2_000;
/// Warmup iterations per worker before timing.
const WARMUP_ITERS: usize = 3;

/// Summary metrics for Scenario 1.
#[derive(Debug, Serialize)]
pub struct BoardJsonResult {
    pub workers: usize,
    pub total_ops: usize,
    pub json_bytes: usize,
    pub wall_ms: f64,
    pub throughput_ops_s: f64,
    pub p50_us: u64,
    pub p99_us: u64,
    pub p999_us: u64,
    pub vm_hwm_kib: u64,
}

/// Runs Scenario 1 across `workers` threads, each performing `iters_per_worker`
/// full parse + serialize round-trips of a 2,000-card [`BoardSnapshot`].
pub fn run(workers: usize, iters_per_worker: usize) -> Result<BoardJsonResult> {
    let snapshot = build_board_snapshot();
    let payload =
        Arc::new(serde_json::to_vec(&snapshot).context("serializing initial 2,000-card snapshot")?);
    drop(snapshot);

    let json_bytes = payload.len();
    // The workers and this thread: the clock starts once every worker has warmed up.
    let start_barrier = Arc::new(Barrier::new(workers + 1));
    let mut handles = Vec::with_capacity(workers);

    for _ in 0..workers {
        let data = Arc::clone(&payload);
        let barrier = Arc::clone(&start_barrier);
        handles.push(std::thread::spawn(move || -> Result<Vec<u64>> {
            let warmed = (0..WARMUP_ITERS).try_for_each(|_| -> Result<()> {
                let snap: BoardSnapshot = serde_json::from_slice(&data)?;
                let out = serde_json::to_vec(&snap)?;
                black_box(out.len());
                Ok(())
            });
            // Reached even when warming up failed, so that the others are released.
            barrier.wait();
            warmed?;
            let mut latencies = Vec::with_capacity(iters_per_worker);
            for _ in 0..iters_per_worker {
                let t0 = Instant::now();
                let snap: BoardSnapshot = serde_json::from_slice(&data)?;
                let out = serde_json::to_vec(&snap)?;
                black_box(out.len());
                // A latency past u64 microseconds is held at the most there is.
                let us = u64::try_from(t0.elapsed().as_micros()).unwrap_or(u64::MAX);
                latencies.push(us);
            }
            Ok(latencies)
        }));
    }

    start_barrier.wait();
    let wall_start = Instant::now();
    let mut per_worker = Vec::with_capacity(workers);
    for handle in handles {
        per_worker.push(
            handle
                .join()
                .map_err(|_| anyhow::anyhow!("board_json worker thread panicked"))??,
        );
    }
    let wall_ms = wall_start.elapsed().as_secs_f64() * 1_000.0;
    let mut all_latencies: Vec<u64> = per_worker.into_iter().flatten().collect();
    all_latencies.sort_unstable();

    let total_ops = all_latencies.len();
    let throughput_ops_s = total_ops as f64 / (wall_ms / 1_000.0);
    let mem = crate::proc_mem::read_mem()?;

    Ok(BoardJsonResult {
        workers,
        total_ops,
        json_bytes,
        wall_ms,
        throughput_ops_s,
        p50_us: percentile(&all_latencies, 0.50),
        p99_us: percentile(&all_latencies, 0.99),
        p999_us: percentile(&all_latencies, 0.999),
        vm_hwm_kib: mem.vm_hwm_kib,
    })
}

fn percentile(sorted: &[u64], q: f64) -> u64 {
    if sorted.is_empty() {
        return 0;
    }
    let idx = ((sorted.len() - 1) as f64 * q).round() as usize;
    sorted[idx.min(sorted.len() - 1)]
}

/// The milliseconds since the epoch the synthetic board's times count from.
const BASE_TS: i64 = 1_770_000_000_000;

fn build_board_snapshot() -> BoardSnapshot {
    let board_id = new_id();
    let users = build_users();
    let members = users
        .iter()
        .enumerate()
        .map(|(i, user)| {
            let role = if i == 0 {
                ContainerRole::Admin
            } else {
                ContainerRole::Editor
            };
            ContainerMember::new(board_id.clone(), user.id.clone(), role)
        })
        .collect();
    let views = ["Kanban", "Table", "Calendar", "Timeline"]
        .iter()
        .zip(0_i64..)
        .map(|(name, i)| Block {
            id: new_id(),
            block_type: BlockType::View,
            title: (*name).to_owned(),
            created_at: BASE_TS + i * 1_000,
            updated_at: BASE_TS + 50_000,
            ..Block::default()
        })
        .collect();
    let cards = build_cards(&board_id, &users);
    let board = Container {
        id: board_id,
        workspace_id: new_id(),
        title: "Engineering Roadmap Q4".to_owned(),
        description: "2,000-card benchmark board for allocator evaluation.".to_owned(),
        visibility: ContainerVisibility::Open,
        card_id_prefix: Some("FV".to_owned()),
        created_at: BASE_TS,
        updated_at: BASE_TS + 1_000_000,
        ..Container::default()
    };
    BoardSnapshot {
        board,
        views,
        cards,
        members,
        permissions: ContainerPermissions::default(),
        users,
        users_complete: true,
    }
}

fn build_users() -> Vec<User> {
    (0..24)
        .map(|i| User {
            id: new_id(),
            username: format!("member_{i:02}"),
            email: format!("member{i:02}@example.invalid"),
            ..User::default()
        })
        .collect()
}

fn build_cards(board_id: &str, users: &[User]) -> Vec<Card> {
    let tags = ["backend", "frontend", "search", "perf", "webdav", "collab"];
    let mut cards: Vec<Card> = Vec::with_capacity(CARD_COUNT);
    for (i, minute) in (0..CARD_COUNT).zip(0_i64..) {
        let parent_id = if i > 0 && i % 7 == 0 {
            cards[i - 1].id.clone()
        } else {
            String::new()
        };
        let number = u32::try_from(i + 1).expect("2,000 cards fit in u32");
        cards.push(Card {
            id: new_id(),
            board_id: board_id.to_owned(),
            parent_id,
            number: Some(number),
            card_key: Some(format!("FV-{number}")),
            created_by: users[i % users.len()].id.clone(),
            modified_by: users[(i + 3) % users.len()].id.clone(),
            title: format!(
                "Task #{number}: 보드 성능 검증 및 직렬화 작업 ({})",
                tags[i % tags.len()]
            ),
            order: format!("a{i:05}"),
            properties: card_properties(i, users, &tags),
            has_body: i % 3 != 0,
            tasks_total: u32::try_from(i % 8).expect("below 8"),
            tasks_done: u32::try_from(i % 4).expect("below 4"),
            created_at: BASE_TS + minute * 60_000,
            updated_at: BASE_TS + minute * 60_000 + 15_000,
            ..Card::default()
        });
    }
    cards
}

fn card_properties(i: usize, users: &[User], tags: &[&str]) -> JsonMap {
    let statuses = ["backlog", "in_progress", "review", "done"];
    let priorities = ["p0", "p1", "p2", "p3"];
    let mut props = JsonMap::new();
    props.insert("status".to_owned(), json!(statuses[i % statuses.len()]));
    props.insert(
        "priority".to_owned(),
        json!(priorities[i % priorities.len()]),
    );
    props.insert(
        "assignee".to_owned(),
        json!([users[i % users.len()].id, users[(i + 3) % users.len()].id]),
    );
    props.insert(
        "tags".to_owned(),
        json!([tags[i % tags.len()], tags[(i + 2) % tags.len()]]),
    );
    props.insert(
        "dueDate".to_owned(),
        json!({"from": "2026-04-01", "to": "2026-04-15"}),
    );
    props.insert("estimate".to_owned(), json!((i % 13) + 1));
    props
}
