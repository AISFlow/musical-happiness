use super::*;
use crate::test::harness::Report;

/// How the command of a unit exited.
#[derive(Clone, Copy)]
enum Exit {
    Success,
    Failure,
}

fn result(database: &'static str, unit: &str, exit: Exit, report: Report) -> UnitResult {
    UnitResult {
        database,
        unit: unit.to_owned(),
        scope: Scope::Whole,
        expected_tests: None,
        run: UnitRun {
            succeeded: matches!(exit, Exit::Success),
            interrupted: false,
            // As cargo counts them: the binaries that failed, one at least.
            failed_targets: match exit {
                Exit::Success => None,
                Exit::Failure => Some(report.failed_binaries.max(1)),
            },
            report,
            elapsed: Duration::from_millis(83_400),
        },
    }
}

/// A report of one binary that ran to its end.
fn finished(passed: &[&str], failed: &[&str]) -> Report {
    let count = |names: &[&str]| u64::try_from(names.len()).expect("a few names");
    Report {
        started: 1,
        finished: 1,
        passed: count(passed),
        failed: count(failed),
        failed_binaries: u64::from(!failed.is_empty()),
        failed_tests: failed.iter().map(|&name| name.to_owned()).collect(),
        passed_tests: passed.iter().map(|&name| name.to_owned()).collect(),
        ..Report::default()
    }
}

fn test_name(database: &str, unit: &str, test: Option<&str>) -> TestName {
    TestName {
        database: database.to_owned(),
        unit: unit.to_owned(),
        test: test.map(str::to_owned),
    }
}

#[test]
fn one_command_per_suite_runs_every_named_failure_again() {
    let results = [
        result(
            "postgres",
            "rooms",
            Exit::Failure,
            finished(&[], &["rooms::a", "rooms::b"]),
        ),
        result(
            "postgres",
            "web",
            Exit::Failure,
            finished(&["web::c"], &["web::d"]),
        ),
        result("postgres", "api", Exit::Success, finished(&["api::e"], &[])),
        result(
            "s3",
            "doc",
            Exit::Failure,
            finished(&[], &["src/lib.rs - f (line 3)"]),
        ),
    ];
    assert_eq!(
        reruns(&results),
        [
            "cargo xtask test --unit rooms --unit web -- --exact \
             rooms::a rooms::b web::d",
            "cargo xtask test --s3 --unit doc",
        ],
        "a unit that passed is left out; documentation tests run again whole"
    );
    let text = lines(&results, &[], 0);
    assert!(
        text.contains("the documentation tests run again whole"),
        "{text}"
    );
}

#[test]
fn a_name_with_spaces_is_one_word_of_the_command() {
    let results = [result(
        "s3",
        "regression",
        Exit::Failure,
        finished(&[], &["case it's a"]),
    )];
    assert_eq!(
        reruns(&results),
        [r"cargo xtask test --s3 --unit regression -- --exact 'case it'\''s a'"]
    );
}

#[test]
fn a_unit_whose_failures_are_not_all_named_runs_again_whole() {
    let crashed = result("s3", "api", Exit::Failure, Report::default());
    let short = result(
        "s3",
        "web",
        Exit::Failure,
        Report {
            failed: 2,
            ..finished(&[], &["web::a"])
        },
    );
    let died = result(
        "s3",
        "libs",
        Exit::Failure,
        Report {
            started: 2,
            ..finished(&[], &["libs::a"])
        },
    );
    // Every test passed and the command failed: a binary died after its result.
    let after = result("s3", "card", Exit::Failure, finished(&["card::a"], &[]));
    let named = result("s3", "store", Exit::Failure, finished(&[], &["store::x"]));
    let results = [crashed, short, died, after, named];
    assert_eq!(
        reruns(&results),
        [
            "cargo xtask test --s3 --unit store -- --exact store::x",
            "cargo xtask test --s3 --unit api --unit web --unit libs --unit card",
        ]
    );
    let text = lines(&results, &[], 0);
    assert_eq!(text.matches("it runs again whole").count(), 4, "{text}");
    let unnamed: Vec<String> = results
        .iter()
        .map(UnitResult::time)
        .filter(|time| !time.every_failure_named)
        .map(|time| time.unit)
        .collect();
    assert_eq!(
        unnamed,
        ["api", "web", "libs", "card"],
        "recorded whole too"
    );
}

#[test]
fn a_unit_fails_on_a_named_failure_a_binary_that_never_reported_or_a_rerun_of_nothing() {
    assert!(result("s3", "x", Exit::Success, finished(&[], &["x::a"])).failed());
    let silent = Report {
        started: 1,
        ..Report::default()
    };
    assert!(
        result("s3", "x", Exit::Success, silent).failed(),
        "a test ended the process before its binary reported"
    );
    assert!(!result("s3", "x", Exit::Success, finished(&["x::a"], &[])).failed());
}

#[test]
fn a_unit_that_was_asked_to_stop_is_interrupted_and_runs_again_whole() {
    let mut stopped = result("s3", "x", Exit::Failure, finished(&["x::a"], &["x::b"]));
    stopped.run.interrupted = true;
    assert_eq!(stopped.time().verdict, Verdict::Interrupted);
    let text = lines(std::slice::from_ref(&stopped), &[], 0);
    assert!(text.contains("STOP  s3        x"), "{text}");
    assert!(
        text.contains("(stopped before its end: it runs again whole)"),
        "{text}"
    );
    assert_eq!(
        reruns(&[stopped]),
        ["cargo xtask test --s3 --unit x"],
        "the binaries after the one it stopped in did not start"
    );
}

#[test]
fn a_binary_cargo_counts_as_failed_beside_one_that_named_its_failure_is_unnamed() {
    // Binary A named `x::b`; binary B said `test result: ok` and then died.
    let mut died = result(
        "s3",
        "x",
        Exit::Failure,
        Report {
            started: 2,
            finished: 2,
            ..finished(&["x::a"], &["x::b"])
        },
    );
    died.run.failed_targets = Some(2);
    assert!(!died.time().every_failure_named);
    assert_eq!(
        reruns(std::slice::from_ref(&died)),
        ["cargo xtask test --s3 --unit x"]
    );
    died.run.failed_targets = Some(1);
    assert!(
        died.time().every_failure_named,
        "cargo counts the one that named it"
    );
    died.run.failed_targets = None;
    assert!(
        !died.time().every_failure_named,
        "a failed command whose count was not read: cargo killed, or its words changed"
    );
}

#[test]
fn the_summary_lists_units_slowest_first_then_failures_then_flaky_tests() {
    let mut fast = result("s3", "libs", Exit::Success, finished(&[], &[]));
    fast.run.elapsed = Duration::from_secs(2);
    let slow = result("s3", "api", Exit::Failure, finished(&[], &["api::x"]));
    let flaky = [
        (test_name("s3", "web", Some("web::y")), 1000),
        (test_name("s3", "doc", None), 1535),
    ];
    let text = lines(&[fast, slow], &flaky, 1600);
    let api = text.find("FAIL  s3        api").expect(&text);
    let libs = text.find("PASS  s3        libs").expect(&text);
    assert!(api < libs, "slowest first: {text}");
    assert!(text.contains("  1m23.4s  FAIL"), "{text}");
    assert!(
        text.contains("\n  cargo xtask test --s3 --unit api -- --exact api::x\n"),
        "{text}"
    );
    assert!(
        text.contains("  s3 web: web::y  (failed 10m00.0s ago)"),
        "{text}"
    );
    assert!(
        text.contains("  s3 doc: (the whole unit)  (failed 1m05.0s ago)"),
        "{text}"
    );
}

#[test]
fn a_test_that_passes_now_and_failed_before_is_flaky() {
    let results = [result(
        "postgres",
        "api",
        Exit::Success,
        finished(&["api::x", "api::y"], &[]),
    )];
    let earlier = BTreeMap::from([
        (test_name("postgres", "api", Some("api::y")), 7),
        (test_name("s3", "api", Some("api::x")), 8),
    ]);
    let flaky = flaky(&results, &earlier);
    assert_eq!(
        flaky,
        [(test_name("postgres", "api", Some("api::y")), 7)],
        "another database's failure is another test"
    );
}

#[test]
fn a_pass_beside_a_binary_that_died_is_not_flaky() {
    let died = result(
        "s3",
        "libs",
        Exit::Failure,
        Report {
            started: 2,
            ..finished(&["tests::a"], &[])
        },
    );
    let earlier = BTreeMap::from([(test_name("s3", "libs", Some("tests::a")), 3)]);
    assert_eq!(
        flaky(&[died], &earlier),
        [],
        "the binary that died may have had it too"
    );
}

#[test]
fn a_name_that_passed_in_one_binary_and_failed_in_another_is_not_flaky() {
    let both = result(
        "s3",
        "libs",
        Exit::Failure,
        Report {
            started: 2,
            finished: 2,
            ..finished(&["tests::a"], &["tests::a"])
        },
    );
    let earlier = BTreeMap::from([(test_name("s3", "libs", Some("tests::a")), 3)]);
    assert_eq!(flaky(&[both], &earlier), []);
}

#[test]
fn a_unit_that_failed_unnamed_is_flaky_only_when_it_passes_whole() {
    let earlier = BTreeMap::from([(test_name("s3", "api", None), 5)]);
    let whole = result("s3", "api", Exit::Success, finished(&["api::x"], &[]));
    assert_eq!(
        flaky(std::slice::from_ref(&whole), &earlier),
        [(test_name("s3", "api", None), 5)]
    );
    let chosen = UnitResult {
        scope: Scope::Chosen,
        ..whole
    };
    assert_eq!(
        flaky(&[chosen], &earlier),
        [],
        "some of its tests passing says nothing of the whole"
    );
}

#[test]
fn failed_subunits_rerun_under_their_target_unit_name_once() {
    let results = [
        result(
            "postgres",
            "api/1",
            Exit::Failure,
            finished(&[], &["boards::a"]),
        ),
        result(
            "postgres",
            "api/2",
            Exit::Failure,
            finished(&[], &["users::b"]),
        ),
    ];
    assert_eq!(
        reruns(&results),
        ["cargo xtask test --unit api -- --exact boards::a users::b"]
    );
}

#[test]
fn subunit_named_and_whole_failures_are_flaky_when_rerun_under_base_unit() {
    use crate::times::{self, Record, Source, UnitTime};

    let source = Source {
        commit: "abc123".to_owned(),
        changes: String::new(),
    };
    let shard_records = [
        Record {
            task: "test".to_owned(),
            started_unix: 100,
            source: source.clone(),
            units: vec![UnitTime {
                database: "postgres".to_owned(),
                unit: "api/1".to_owned(),
                verdict: Verdict::Failed,
                failed_tests: vec!["boards::archive".to_owned()],
                every_failure_named: true,
                ..UnitTime::default()
            }],
            ..Record::default()
        },
        Record {
            task: "test".to_owned(),
            started_unix: 200,
            source: source.clone(),
            units: vec![UnitTime {
                database: "postgres".to_owned(),
                unit: "api/1".to_owned(),
                verdict: Verdict::Failed,
                every_failure_named: false,
                ..UnitTime::default()
            }],
            ..Record::default()
        },
    ];
    let earlier = times::failures_of(&shard_records, &source);

    // 1) Rerunning `--unit api -- --exact boards::archive` (`Scope::Chosen`) catches
    // the named failure from `api/1`, without clearing the unnamed whole `api/1` failure.
    let named_rerun = UnitResult {
        scope: Scope::Chosen,
        ..result(
            "postgres",
            "api",
            Exit::Success,
            finished(&["boards::archive"], &[]),
        )
    };
    assert_eq!(
        flaky(&[named_rerun], &earlier),
        [(test_name("postgres", "api", Some("boards::archive")), 100)],
        "named rerun on `--unit api` matches failure recorded in `api/1`"
    );

    // 2) `api/2` passing whole does NOT clear `api/1`'s unnamed whole failure.
    let other_shard = result(
        "postgres",
        "api/2",
        Exit::Success,
        finished(&["users::x"], &[]),
    );
    assert_eq!(
        flaky(&[other_shard], &earlier),
        [],
        "another shard passing whole says nothing of `api/1`"
    );

    // 3) `--unit api` passing whole catches `api/1`'s unnamed whole failure.
    let whole_api = result(
        "postgres",
        "api",
        Exit::Success,
        finished(&["boards::y"], &[]),
    );
    assert_eq!(
        flaky(&[whole_api], &earlier),
        [(test_name("postgres", "api/1", None), 200)],
        "whole `--unit api` pass catches unnamed `api/1` failure"
    );
}

#[test]
fn subunit_whose_counted_tests_disagree_with_expected_slice_fails() {
    let mut mismatch = result(
        "postgres",
        "api/1",
        Exit::Success,
        finished(&["boards::a", "boards::b"], &[]),
    );
    mismatch.expected_tests = Some(3);
    assert!(
        mismatch.failed(),
        "2 counted != 3 expected fails the subunit"
    );
    assert_eq!(mismatch.verdict(), Verdict::Failed);
    assert!(!mismatch.time().every_failure_named);
    assert_eq!(
        reruns(std::slice::from_ref(&mismatch)),
        ["cargo xtask test --unit api"],
        "mismatched subunit reruns whole under its base unit"
    );
    let summary = lines(std::slice::from_ref(&mismatch), &[], 0);
    assert!(
        summary.contains("expected 3 tests in this shard, harness counted 2"),
        "{summary}"
    );

    // Matching count passes; interrupted run stays Interrupted; Chosen rerun ignores slice count.
    let mut matching = mismatch.clone();
    matching.expected_tests = Some(2);
    assert!(!matching.failed(), "matching count passes");

    let mut stopped = mismatch.clone();
    stopped.run.interrupted = true;
    assert_eq!(stopped.verdict(), Verdict::Interrupted);

    let mut chosen = mismatch;
    chosen.scope = Scope::Chosen;
    assert!(
        !chosen.failed(),
        "Chosen rerun is not held to whole slice count"
    );
}
