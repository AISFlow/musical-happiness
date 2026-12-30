use super::*;

fn unit(database: &str, name: &str, seconds: f64, failed_tests: &[&str]) -> UnitTime {
    UnitTime {
        database: database.to_owned(),
        unit: name.to_owned(),
        seconds,
        verdict: if failed_tests.is_empty() {
            Verdict::Passed
        } else {
            Verdict::Failed
        },
        failed_tests: failed_tests.iter().map(|&test| test.to_owned()).collect(),
        every_failure_named: true,
        ..UnitTime::default()
    }
}

fn run(started_unix: u64, commit: &str, units: Vec<UnitTime>) -> Record {
    Record {
        task: "test".to_owned(),
        started_unix,
        source: Source {
            commit: commit.to_owned(),
            changes: String::new(),
        },
        units,
        ..Record::default()
    }
}

#[test]
fn records_are_added_and_read_back_and_a_broken_line_is_passed_over() {
    let directory = crate::files::testing::scratch("times-append");
    let file = directory.join("times.jsonl");
    assert_eq!(read(&file).expect("no file"), [], "no file, no records");

    let first = run(1, "a", vec![unit("s3", "api", 3.5, &["api::x"])]);
    let second = run(2, "a", vec![]);
    let third = run(3, "a", vec![]);
    append_to(&file, &first).expect("written");
    append_to(&file, &second).expect("written");
    let text = std::fs::read_to_string(&file).expect("read as text");
    assert_eq!(text.lines().count(), 2, "a line each, none blank: {text:?}");
    // Cut short inside a character, as a run killed as it wrote would leave it.
    std::fs::OpenOptions::new()
        .append(true)
        .open(&file)
        .and_then(|mut opened| opened.write_all(b"{\"task\": \"\xea\xb0"))
        .expect("a line cut short");
    append_to(&file, &third).expect("written");
    assert_eq!(
        read(&file).expect("read"),
        [first, second, third],
        "every record, in order, without the broken line"
    );
    let _ = std::fs::remove_dir_all(&directory);
}

#[test]
fn a_unit_weighs_what_the_latest_run_of_its_database_took() {
    let records = [
        run(
            1,
            "a",
            vec![unit("s3", "api", 10.0, &[]), unit("s3", "web", 2.0, &[])],
        ),
        run(
            2,
            "b",
            vec![
                unit("s3", "api", 12.0, &[]),
                unit("postgres", "web", 9.0, &[]),
            ],
        ),
        Record {
            task: "check".to_owned(),
            units: vec![unit("s3", "web", 99.0, &[])],
            ..Record::default()
        },
        run(
            3,
            "b",
            vec![
                UnitTime {
                    scope: Scope::Chosen,
                    ..unit("s3", "api", 4.0, &[])
                },
                unit("s3", "web", 0.5, &["web::x"]),
            ],
        ),
        Record {
            verdict: Verdict::Interrupted,
            ..run(
                4,
                "b",
                vec![UnitTime {
                    verdict: Verdict::Interrupted,
                    ..unit("s3", "api", 1.0, &[])
                }],
            )
        },
    ];
    let seconds = unit_seconds(&records, "s3");
    assert_eq!(
        seconds.get("api"),
        Some(&12.0),
        "the latest run counts, not a rerun of some tests nor a run cut short"
    );
    assert_eq!(
        seconds.get("web"),
        Some(&2.0),
        "another database or task, or a run where it failed, does not"
    );
    assert_eq!(seconds.len(), 2, "{seconds:?}");
}

#[test]
fn failures_count_only_from_runs_of_the_same_source() {
    let crashed = UnitTime {
        verdict: Verdict::Failed,
        every_failure_named: false,
        ..unit("s3", "web", 1.0, &[])
    };
    let partly = UnitTime {
        every_failure_named: false,
        ..unit("s3", "libs", 1.0, &["libs::a"])
    };
    let records = [
        run(
            1,
            "a",
            vec![unit("s3", "api", 1.0, &["api::x"]), crashed, partly],
        ),
        run(2, "b", vec![unit("s3", "api", 1.0, &["api::y"])]),
        Record {
            verdict: Verdict::Interrupted,
            ..run(
                4,
                "a",
                vec![
                    unit("s3", "card", 1.0, &["card::q"]),
                    UnitTime {
                        verdict: Verdict::Interrupted,
                        ..unit("s3", "store", 1.0, &["store::z"])
                    },
                ],
            )
        },
        run(
            3,
            "a",
            vec![
                unit("postgres", "api/1", 1.0, &["api::x"]),
                unit("s3", "doc", 1.0, &[]),
            ],
        ),
    ];
    let source = Source {
        commit: "a".to_owned(),
        changes: String::new(),
    };
    let failures: Vec<(String, u64)> = failures_of(&records, &source)
        .into_iter()
        .map(|(name, started)| {
            (
                format!(
                    "{}/{}/{}",
                    name.database,
                    name.unit,
                    name.test.unwrap_or_default()
                ),
                started,
            )
        })
        .collect();
    assert_eq!(
        failures,
        [
            ("postgres/api/api::x".to_owned(), 3),
            ("s3/api/api::x".to_owned(), 1),
            ("s3/card/card::q".to_owned(), 4),
            ("s3/libs/".to_owned(), 1),
            ("s3/libs/libs::a".to_owned(), 1),
            ("s3/web/".to_owned(), 1)
        ],
        "commit b's failure is of other code; of the interrupted run, the unit before \
         the interrupt failed and the one it cut short did not; a unit that did not name \
         every failure is there whole too"
    );
}

#[test]
fn a_given_time_file_is_read_whole_or_refused() {
    let directory = crate::files::testing::scratch("times-given");
    let file = directory.join("times.jsonl");
    append_to(&file, &run(1, "a", vec![unit("s3", "api", 3.0, &[])])).expect("appends");
    let given = read_given(&file).expect("a file of records");
    assert_eq!(given.records.len(), 1);
    assert_eq!(given.sha256.len(), 64);

    std::fs::write(&file, "").expect("writes");
    assert!(read_given(&file).is_err(), "no record: cut short");
    for other in [
        "<html>not found</html>",
        r#"{"message":"Not Found"}"#,
        "{}",
        "[]",
    ] {
        std::fs::write(&file, format!("{other}\n")).expect("writes");
        let error = read_given(&file).expect_err(other);
        assert!(
            error.to_string().contains("times.jsonl:1"),
            "{other}: {error}"
        );
    }
    assert!(read_given(&directory.join("absent")).is_err());
}

#[test]
fn without_a_commit_no_run_is_of_the_same_source() {
    let records = [run(1, "", vec![unit("s3", "api", 1.0, &["api::x"])])];
    assert_eq!(failures_of(&records, &Source::default()).len(), 0);
}

#[test]
fn the_source_of_this_checkout_names_its_commit() {
    let source = source(&crate::workspace_root());
    assert_eq!(source.commit.len(), 40, "a full commit hash: {source:?}");
}
