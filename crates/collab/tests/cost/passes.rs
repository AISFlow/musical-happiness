//! The passes of an ordinary in-place take, one at a time: how long each takes and who
//! pays for it, the worker that holds the document or the one that sent the update.

use std::hint::black_box;
use std::time::{Duration, Instant};

use fvoci_collab::testing::{
    CacheProbe, CacheValidation, changes_of, charged, to_body, with_update,
};
use fvoci_collab::{BodyDoc, PLACING_STEPS, READING_STEPS, from_body, from_state, state_of};
use fvoci_model::Body;
use yrs::Doc;

use super::LIMITS;
use super::support::shapes::{RUNS, Runs, mega, nodes_of, typed};
use super::support::{body_of, shapes};

/// The shapes whose passes are measured: of the most nodes in paragraphs, in depth, in
/// marks and in one text, and of the most bytes.
const PASSED: [&str; 5] = ["flat", "deep", "marks", "marked line", "text"];

/// Who pays for a pass of [`take_by_passes`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Paid {
    /// [`take_update`], within the time a worker has for its answer.
    InTheTake,
    /// The worker, after the take or later.
    ByTheWorker,
    /// No pass of its own: a sum, a whole, or what is told of a pass.
    Told,
}

impl Paid {
    fn by(self) -> &'static str {
        match self {
            Self::InTheTake => "take",
            Self::ByTheWorker => "worker",
            Self::Told => "",
        }
    }
}

/// The passes of one take, in order, each with who pays for it and how long it took.
#[derive(Debug, Default)]
struct Passes(Vec<(&'static str, Paid, Duration)>);

impl Passes {
    /// Runs `run` as the pass `name`, and gives what it gave.
    fn time<T>(&mut self, name: &'static str, paid: Paid, run: impl FnOnce() -> T) -> T {
        let start = Instant::now();
        let value = black_box(run());
        self.0.push((name, paid, start.elapsed()));
        value
    }

    /// The time of the passes `take_update` pays for.
    fn in_the_take(&self) -> Duration {
        self.0
            .iter()
            .filter(|(_, paid, _)| *paid == Paid::InTheTake)
            .map(|(_, _, took)| *took)
            .sum()
    }
}

/// Takes `update` into `doc` in place as [`BodyDoc::take_in_place`] does an update that
/// needs no repair, one pass at a time, and the passes the worker makes after it
/// (`collab_worker/serve.rs`); with the state and the body of the document it leaves.
///
/// Passes 1–4 of the old copy-first take (`state_of`, `scan`, `decode`, `apply to copy`)
/// and Passes 7–10 of the per-update settle re-read (`drop`, `decode`, `apply`,
/// `state_of`, `same_state`) are gone: live updates charge against the cached prior
/// state, apply in place, encode once, and count steps/origins in place while settle
/// re-reads run only at open, fold, and close.
fn take_by_passes(
    doc: Doc,
    mut probe: CacheProbe,
    prior_state: &[u8],
    prior_changes: u64,
    update: &[u8],
) -> (Passes, Vec<u8>, Option<Body>, Vec<String>) {
    let mut passes = Passes::default();
    let take = Paid::InTheTake;
    passes.time(
        "4a. the update read and charged (update::read, placing::charge)",
        take,
        || charged(&doc, prior_state, prior_changes, update, PLACING_STEPS).expect("charged"),
    );
    // Past no limit the charge is its cheap count, which it gives where that is within
    // the limit, and reads the state's clocks, and maybe its lists, for otherwise.
    let cheap = charged(&doc, prior_state, prior_changes, update, u64::MAX).expect("charged")
        <= PLACING_STEPS;
    // Decoded already in the take, by `update::read`.
    let prepared = CacheProbe::prepare_update(&doc, update).expect("the update reads");
    let applied = passes.time("4b. the update applied in place (+ delta)", take, || {
        CacheProbe::apply_prepared(&doc, prepared).expect("the update applies")
    });
    let (state_bytes, read_steps) = passes.time("5–6. incremental reading cache", take, || {
        probe
            .count_reading(&applied, &LIMITS)
            .expect("incremental reading cache succeeds")
    });
    assert!(
        read_steps <= READING_STEPS,
        "read within its steps: {read_steps}"
    );
    passes.time("11–13. incremental block validate & size", take, || {
        let CacheValidation::Valid(bytes) = probe.validate(&doc, &applied) else {
            panic!("incremental block validation succeeds");
        };
        bytes
    });
    let files = passes.time("14. file_ids (cached)", Paid::ByTheWorker, || {
        probe.file_ids(&doc)
    });
    let state = state_of(&doc);
    assert_eq!(state_bytes, state.len(), "incremental state_bytes exact");
    let body = passes.time("Request::Body: to_body and JSON", Paid::ByTheWorker, || {
        let body = to_body(&doc).expect("a body");
        if let Some(body) = &body {
            black_box(serde_json::to_vec(body.document()).expect("JSON"));
        }
        body
    });
    passes.time("held document dropped", Paid::ByTheWorker, || {
        drop(probe);
        drop(doc);
    });
    passes.0.push((
        if cheap {
            "(the charge: the cheap count, the state's clocks and lists not read)"
        } else {
            "(the charge: past the cheap count, the state's clocks read and maybe its lists)"
        },
        Paid::Told,
        Duration::ZERO,
    ));
    (passes, state, body, files)
}

/// How long each pass of an ordinary in-place take takes, for the shapes of [`PASSED`]:
/// a paragraph typed at the end, taken pass by pass ([`take_by_passes`]), beside
/// [`BodyDoc::take_in_place`] and [`take_update`].
#[test]
#[ignore = "a measurement, run by name in a release build"]
fn passes() {
    println!("| shape | pass | paid by | ms |");
    println!("| --- | --- | --- | --- |");
    for (name, document) in shapes::measured(&PASSED) {
        let doc = from_body(&body_of(&document));
        let state = state_of(&doc);
        let changes = changes_of(&state);
        println!(
            "| {name} | the document: {} nodes, a state of {:.2} MB, {} changes of its writer | | |",
            nodes_of(&document),
            mega(state.len()),
            changes,
        );
        drop(document);
        let update = typed(&doc);
        let mut rounds = Vec::new();
        let mut wholes = Vec::new();
        for round in 0..RUNS {
            let whole = || {
                let held = BodyDoc::from_state(&state, &LIMITS).expect("opened").doc;
                let start = Instant::now();
                let taken = held
                    .take_in_place(None, changes, &update, &LIMITS)
                    .expect("taken");
                (start.elapsed(), taken)
            };
            let by_passes = || {
                let fresh = from_state(&state, &LIMITS).expect("opened").doc;
                let probe = CacheProbe::build(&fresh, &state).expect("cached");
                take_by_passes(fresh, probe, &state, changes, &update)
            };
            let ((took, taken), (passes, got_state, body, files)) = if round % 2 == 0 {
                let by_passes = by_passes();
                (whole(), by_passes)
            } else {
                let whole = whole();
                (whole, by_passes())
            };
            let start = Instant::now();
            let with = with_update(&doc, &update, &LIMITS).expect("taken");
            let with_update = start.elapsed();
            assert_eq!(taken.repair.deleted, 0, "{name}: nothing to repair");
            assert_eq!(got_state.len(), taken.state_bytes, "{name}: state_bytes");
            assert!(got_state == taken.doc.state(), "{name}: same state");
            assert_eq!(body, taken.doc.body().expect("a body"), "{name}: same body");
            assert_eq!(files, taken.doc.file_ids(), "{name}: same file_ids");
            drop((taken, with));
            wholes.push((took, with_update, passes.in_the_take()));
            rounds.push(passes);
        }
        let row = |pass: &str, paid: Paid, runs: Runs| {
            println!("| {name} | {pass} | {} | {runs} |", paid.by());
        };
        for (at, (pass, paid, _)) in rounds[0].0.iter().enumerate() {
            assert!(
                rounds.iter().all(|passes| passes.0[at].0 == *pass),
                "{name}: every round makes the same passes"
            );
            if *paid == Paid::Told {
                println!("| {name} | {pass} | | |");
                continue;
            }
            let times: Vec<Duration> = rounds.iter().map(|passes| passes.0[at].2).collect();
            row(pass, *paid, Runs::of(&times));
        }
        let of = |each: fn(&(Duration, Duration, Duration)) -> Duration| {
            Runs::of(&wholes.iter().map(each).collect::<Vec<_>>())
        };
        row(
            "the passes the take pays for",
            Paid::Told,
            of(|whole| whole.2),
        );
        row("take_in_place", Paid::InTheTake, of(|whole| whole.0));
        // Less than nothing where the passes, each timed alone, took longer.
        let mut rest: Vec<f64> = wholes
            .iter()
            .map(|whole| (whole.0.as_secs_f64() - whole.2.as_secs_f64()) * 1000.0)
            .collect();
        rest.sort_by(f64::total_cmp);
        println!(
            "| {name} | take_in_place less its passes | | {:.1} ({:.1}–{:.1}) |",
            rest[RUNS / 2],
            rest[0],
            rest[RUNS - 1]
        );
        row("with_update (copy+1–6)", Paid::Told, of(|whole| whole.1));
    }
}
