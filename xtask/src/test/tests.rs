use std::fmt::Write as _;

use super::*;

fn named(names: &[&str]) -> Vec<Unit> {
    let metadata = format!(
        r#"{{"packages": [{{"name": "p", "targets": [
            {{"name": "p", "kind": ["lib"], "test": true, "doctest": true}}{}]}}]}}"#,
        names.iter().fold(String::new(), |mut targets, name| {
            let _ = write!(
                targets,
                r#", {{"name": "{name}", "kind": ["test"], "test": true, "doctest": false}}"#
            );
            targets
        })
    );
    units::of_packages(&metadata, None, Services::Postgres).expect("units")
}

#[test]
fn a_whole_suite_builds_as_cargo_test_does_and_a_part_builds_its_targets() {
    let all = named(&["api", "web"]);
    assert_eq!(
        build_arguments(Suite::Postgres, &all, &all),
        Some(
            ["test", "--locked", "--no-run", "--workspace"]
                .map(str::to_owned)
                .to_vec()
        ),
        "everything, examples too"
    );
    let some: Vec<Unit> = all
        .iter()
        .filter(|unit| unit.name != "api")
        .cloned()
        .collect();
    assert_eq!(
        build_arguments(Suite::Postgres, &all, &some),
        Some(
            [
                "test",
                "--locked",
                "--no-run",
                "--workspace",
                "--lib",
                "--test",
                "web"
            ]
            .map(str::to_owned)
            .to_vec()
        ),
        "the targets of the part, with the suite's packages"
    );
    let doc: Vec<Unit> = all.into_iter().filter(Unit::is_doc).collect();
    assert_eq!(
        build_arguments(Suite::Postgres, &named(&["api"]), &doc),
        None,
        "documentation tests are built as they run"
    );
    let two_units = named(&["api"]);
    let halves = shards::expand_units(
        two_units
            .iter()
            .filter(|unit| unit.name == "api")
            .cloned()
            .collect(),
        "1/2".parse().expect("part"),
    );
    assert_eq!(
        build_arguments(Suite::Postgres, &two_units, &halves),
        Some(
            [
                "test",
                "--locked",
                "--no-run",
                "--workspace",
                "--test",
                "api",
            ]
            .map(str::to_owned)
            .to_vec()
        ),
        "two subunits of api build `--test api` once"
    );
}

#[test]
fn a_rerun_fails_when_it_chose_no_test_or_a_name_of_none() {
    use crate::test::harness::{Report, UnitRun};
    let words = |text: &str| -> Vec<String> { text.split(' ').map(str::to_owned).collect() };
    let ran = |unit: &str, seen: &[&str]| UnitResult {
        database: "postgres",
        unit: unit.to_owned(),
        scope: Scope::Chosen,
        expected_tests: None,
        run: UnitRun {
            succeeded: true,
            interrupted: false,
            failed_targets: None,
            report: Report {
                passed: u64::try_from(seen.len()).expect("a few"),
                seen_tests: seen.iter().map(|&name| name.to_owned()).collect(),
                ..Report::default()
            },
            elapsed: std::time::Duration::ZERO,
        },
    };
    let api = ran("api", &["api::a"]);
    let web = ran("web", &[]);
    let both = [&api, &web];
    let wrongly = |arguments: &str, results: &[&UnitResult]| {
        chose_wrongly(Suite::Postgres, &words(arguments), results)
    };
    assert_eq!(
        wrongly("--exact api::a", &both),
        None,
        "web ran none of it: no matter"
    );
    assert_eq!(wrongly("api", &both), None, "a filter that chose a test");
    assert!(
        wrongly("--exact api::a api::moved", &both)
            .is_some_and(|wrongly| wrongly.contains("named api::moved")),
        "one stale name of two"
    );
    assert!(
        wrongly("--exact api::moved --nocapture", &[&web])
            .is_some_and(|wrongly| wrongly.contains("chose no test of postgres")),
        "a rerun line with more after it that runs nothing"
    );
    assert_eq!(
        chose_wrongly(Suite::Postgres, &[], &[&web]),
        None,
        "a whole unit"
    );
    let mut died = ran("api", &[]);
    died.run.report.started = 1;
    assert_eq!(
        wrongly("--exact api::a", &[&died, &web]),
        None,
        "a binary that died before it named its tests says nothing of the names"
    );
}

#[test]
fn only_the_shape_of_a_rerun_line_gives_names_to_check() {
    let words = |text: &str| -> Vec<String> { text.split(' ').map(str::to_owned).collect() };
    assert_eq!(
        exact_names(&words("--exact api::a web::b")),
        Some(&words("api::a web::b")[..])
    );
    for other in [
        "api",
        "--exact",
        "--exact api::a --nocapture",
        "--skip x --exact a",
    ] {
        assert_eq!(exact_names(&words(other)), None, "{other}");
    }
}

#[test]
fn the_s3_units_are_the_three_tests_that_need_s3() {
    let units = Suite::S3.units("{}").expect("units");
    let names: Vec<&str> = units.iter().map(|unit| unit.name.as_str()).collect();
    assert_eq!(names, ["storage", "api", "organization_boundary_round2"]);
    assert!(
        units.iter().all(|unit| unit.flags == ["--ignored"]),
        "they are ignored unless asked for"
    );
    assert!(
        units
            .iter()
            .all(|unit| unit.services == Services::PostgresS3)
    );
}

#[test]
fn the_unit_tests_of_the_libraries_run_with_those_that_need_postgresql() {
    let metadata = r#"{"packages": [{"name": "p", "targets": [
        {"name": "p", "kind": ["lib"], "test": true, "doctest": true},
        {"name": "api", "kind": ["test"], "test": true, "doctest": false}]}]}"#;
    let units = Suite::Postgres.units(metadata).expect("units");
    let flags: Vec<(&str, &[String])> = units
        .iter()
        .map(|unit| (unit.name.as_str(), unit.flags.as_slice()))
        .collect();
    assert_eq!(
        flags,
        [
            ("libs", &["--include-ignored".to_owned()][..]),
            ("doc", &[][..]),
            ("api", &[][..]),
        ]
    );
}

#[test]
fn an_unpopulated_subunit_is_refused_before_running() {
    let mut halves = shards::expand_units(named(&["api"]), "1/2".parse().expect("part"));
    let api_half = halves
        .iter_mut()
        .find(|unit| unit.slice.is_some())
        .expect("api/1");
    assert!(
        ensure_subunit_filter(api_half).is_err(),
        "empty filter on a subunit fails fast"
    );
    api_half.filter = vec!["boards::".to_owned()];
    assert!(ensure_subunit_filter(api_half).is_ok());
}
