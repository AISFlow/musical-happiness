use super::*;

/// How long the tests wait for a command's standard error after its end.
const WAIT: Duration = Duration::from_secs(5);

fn read(text: &str) -> Report {
    let mut reading = Reading::default();
    text.lines().for_each(|line| reading.line(line));
    reading.finish()
}

/// The output of two binaries, one with failures, as libtest writes it: a failed
/// test's own output, which says `failures:` and names a test, comes first.
const TWO_BINARIES: &str = "
running 2 tests
test a::passes ... ok
test a::slow ... ignored, takes a minute

test result: ok. 1 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out; finished in 0.01s


running 4 tests
test b::fine ... ok
test b::broken ... FAILED
test b::fine_too ... ok
test b::also_broken ... FAILED

failures:

---- b::broken stdout ----
failures:
    b::not_a_failure

thread 'b::broken' panicked at src/lib.rs:3:5:
no

failures:
    b::also_broken
    b::broken

test result: FAILED. 2 passed; 2 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.02s
";

#[test]
fn counts_add_up_and_the_failures_are_named_once() {
    let report = read(TWO_BINARIES);
    assert_eq!((report.passed, report.failed, report.ignored), (3, 2, 1));
    assert_eq!((report.started, report.finished), (2, 2));
    assert_eq!(report.failed_binaries, 1);
    assert_eq!(
        report.failed_tests,
        ["b::broken", "b::also_broken"],
        "each once, and not the name in a test's own output"
    );
    assert_eq!(report.passed_tests, ["a::passes", "b::fine", "b::fine_too"]);
    assert!(report.names_every_failure());
}

#[test]
fn a_failure_is_named_by_the_list_when_its_line_was_cut() {
    let report = read(
        "running 1 test\ntest c::one ... some output of a child processFAILED\n\n\
         failures:\n\n---- c::one stdout ----\nx\n\nfailures:\n    c::one\n\n\
         test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; \
         finished in 0.00s\n",
    );
    assert_eq!(report.failed_tests, ["c::one"]);
}

#[test]
fn documentation_tests_are_named_with_their_spaces() {
    let report = read(
        "running 1 test\ntest crates/x/src/lib.rs - f (line 3) ... FAILED\n\n\
         test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; \
         finished in 0.00s\n",
    );
    assert_eq!(report.failed_tests, ["crates/x/src/lib.rs - f (line 3)"]);
}

#[test]
fn a_harness_that_ended_early_has_not_named_every_failure() {
    let report = read("running 3 tests\ntest d::a ... ok\n");
    assert_eq!(report.failed, 0, "no result line, no counts");
    assert!(!report.every_binary_finished(), "{report:?}");
    assert!(!report.names_every_failure(), "{report:?}");
    let counted = read("running 2 tests\ntest result: FAILED. 0 passed; 2 failed; 0 ignored;\n");
    assert!(
        !counted.names_every_failure(),
        "two failures counted, none named"
    );
}

#[test]
fn a_binary_that_died_is_seen_beside_one_that_named_its_failure() {
    let report = read(
        "running 1 test\ntest a ... FAILED\n\nfailures:\n    a\n\n\
         test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; \
         finished in 0.00s\n\nrunning 3 tests\ntest b::one ... ok\n",
    );
    assert_eq!(report.failed_tests, ["a"]);
    assert_eq!((report.started, report.finished), (2, 1));
    assert!(
        !report.names_every_failure(),
        "the second binary's failure has no name: the unit runs again whole"
    );
}

#[test]
fn the_mode_libtest_adds_to_a_name_is_left_out() {
    let report = read(
        "running 2 tests\ntest p::panics - should panic ... FAILED\n\
         test q::fine - should panic ... ok\n\nfailures:\n    p::panics\n\n\
         test result: FAILED. 1 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; \
         finished in 0.00s\n",
    );
    assert_eq!(
        report.failed_tests,
        ["p::panics"],
        "once, as a filter takes it"
    );
    assert_eq!(report.passed_tests, ["q::fine"]);
}

#[test]
fn only_a_binarys_own_first_line_counts_as_one_running() {
    for line in ["running 1 test", "running 12 tests", "running 0 tests"] {
        assert!(is_running(line), "{line}");
    }
    for line in [
        "running tests",
        "running 3 testsuites",
        "    running 3 tests",
        "running x tests",
    ] {
        assert!(!is_running(line), "{line}");
    }
}

#[cfg(unix)]
#[test]
fn a_command_is_run_and_read_and_its_status_kept() {
    // Its output goes to `echo`, not to this test's: the harness of a run of these
    // tests would read it as its own.
    let script = "echo 'test e::x ... FAILED'; \
                  echo 'test result: FAILED. 0 passed; 1 failed; 0 ignored'; exit 101";
    let mut command = Command::new("sh");
    command.args(["-c", script]);
    let mut echo = Vec::new();
    let ran = run_echoing(command, "sh", &mut echo, std::io::sink(), WAIT).expect("sh starts");
    assert!(!ran.succeeded, "the exit status is kept");
    assert!(!ran.interrupted);
    assert_eq!(ran.report.failed_tests, ["e::x"]);
    assert!(
        String::from_utf8_lossy(&echo).starts_with("test e::x ... FAILED\n"),
        "every line is passed on"
    );

    let mut command = Command::new("sh");
    command
        .args(["-c", "test \"$THE_VALUE\" = given"])
        .env("THE_VALUE", "given");
    let ran =
        run_echoing(command, "sh", &mut Vec::new(), std::io::sink(), WAIT).expect("sh starts");
    assert!(ran.succeeded, "a command that succeeds");
    assert_eq!(ran.failed_targets, None);
}

#[cfg(unix)]
#[test]
fn cargos_count_of_failed_binaries_is_read_from_its_standard_error() {
    // As cargo ends a run of which two binaries failed; the error stream goes to
    // the sink, not to this test's, which the task of a run of these tests reads.
    let script = "echo 'error: test failed, to rerun pass `--lib`' >&2; \
                  echo 'error: 2 targets failed:' >&2; echo '    `--lib`' >&2; exit 101";
    let mut command = Command::new("sh");
    command.args(["-c", script]);
    let ran =
        run_echoing(command, "sh", &mut Vec::new(), std::io::sink(), WAIT).expect("sh starts");
    assert_eq!(ran.failed_targets, Some(2));
    assert_eq!(failed_targets("error: 1 target failed:\n"), Some(1));
    assert_eq!(failed_targets("error: could not compile `x`"), None);
}

#[cfg(unix)]
#[test]
fn a_process_left_holding_the_standard_error_holds_the_task_no_longer_than_the_wait() {
    // It does not hold the standard output, which the task reads to its end.
    let script = "sleep 30 >/dev/null & echo 'error: 1 target failed:' >&2; exit 101";
    let mut command = Command::new("sh");
    command.args(["-c", script]);
    let started = Instant::now();
    let wait = Duration::from_secs(2);
    let ran =
        run_echoing(command, "sh", &mut Vec::new(), std::io::sink(), wait).expect("sh starts");
    // The process left behind holds the stream for 30 s; the wait is much shorter.
    assert!(
        started.elapsed() < Duration::from_secs(15),
        "{:?}",
        started.elapsed()
    );
    assert_eq!(
        ran.failed_targets,
        Some(1),
        "what cargo said before still counts"
    );
}

#[cfg(unix)]
#[test]
fn a_command_ended_by_a_stop_signal_was_asked_to_stop() {
    use std::os::unix::process::ExitStatusExt as _;
    // A wait status: the signal that ended the process, or its exit code times 256.
    for (status, asked) in [
        (1, true),
        (2, true),
        (15, true),
        (9, false),
        (101 << 8, false),
    ] {
        assert_eq!(
            asked_to_stop(ExitStatus::from_raw(status)),
            asked,
            "{status}"
        );
    }
}

#[test]
fn a_count_in_colour_is_read() {
    let line = "\u{1b}[1m\u{1b}[91merror\u{1b}[0m: 3 targets failed:\n";
    assert_eq!(failed_targets(line), Some(3));
    assert_eq!(without_colour("plain"), "plain");
}

#[test]
fn a_test_whose_output_follows_its_name_is_seen() {
    let report = read("running 1 test\ntest api::talks ... it says hello\nok\n");
    assert_eq!(report.seen_tests, ["api::talks"]);
    assert!(report.passed_tests.is_empty(), "{report:?}");
}
