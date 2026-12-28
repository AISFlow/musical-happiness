use super::*;
use crate::test::Suite;
use crate::test::units::{self, Services};

fn part(text: &str) -> Part {
    text.parse().expect("valid part")
}

/// A unit of PostgreSQL's as the workspace gives it, not split.
fn whole(name: &str, targets: &[&str]) -> Unit {
    Unit {
        name: name.to_owned(),
        targets: targets.iter().map(|&target| target.to_owned()).collect(),
        flags: Vec::new(),
        filter: Vec::new(),
        slice: None,
        expected_tests: None,
        services: Services::Postgres,
    }
}

/// Walks an integration test directory (`tests/api/main.rs` + submodules) with `syn`
/// and collects every `#[test]` / `#[tokio::test]` path (`module::name`).
fn collect_suite_tests(entry: &Path) -> Vec<String> {
    let mut out = Vec::new();
    collect_module_tests(entry, "", &mut out);
    out.sort();
    out.dedup();
    out
}

fn collect_module_tests(file: &Path, prefix: &str, out: &mut Vec<String>) {
    let source = std::fs::read_to_string(file)
        .unwrap_or_else(|error| panic!("reading {}: {error}", file.display()));
    let parsed = syn::parse_file(&source)
        .unwrap_or_else(|error| panic!("parsing {}: {error}", file.display()));
    let parent = file.parent().expect("test file has a parent directory");
    let stem = file.file_stem().and_then(|s| s.to_str()).unwrap_or("");
    let search_dir = if matches!(stem, "main" | "mod" | "") {
        parent.to_path_buf()
    } else {
        parent.join(stem)
    };
    for item in parsed.items {
        match item {
            syn::Item::Fn(function) if is_test_fn(&function.attrs) => {
                let name = function.sig.ident.to_string();
                let full = if prefix.is_empty() {
                    name
                } else {
                    format!("{prefix}::{name}")
                };
                out.push(full);
            }
            syn::Item::Mod(module) => {
                let mod_name = module.ident.to_string();
                let child_prefix = if prefix.is_empty() {
                    mod_name.clone()
                } else {
                    format!("{prefix}::{mod_name}")
                };
                if let Some((_, items)) = module.content {
                    collect_inline_items(&items, &child_prefix, out);
                } else {
                    let direct = search_dir.join(format!("{mod_name}.rs"));
                    let nested = search_dir.join(&mod_name).join("mod.rs");
                    let target = if direct.is_file() { direct } else { nested };
                    if target.is_file() {
                        collect_module_tests(&target, &child_prefix, out);
                    }
                }
            }
            _ => {}
        }
    }
}

fn collect_inline_items(items: &[syn::Item], prefix: &str, out: &mut Vec<String>) {
    for item in items {
        match item {
            syn::Item::Fn(function) if is_test_fn(&function.attrs) => {
                out.push(format!("{prefix}::{}", function.sig.ident));
            }
            syn::Item::Mod(module) => {
                let next = format!("{prefix}::{}", module.ident);
                if let Some((_, nested)) = &module.content {
                    collect_inline_items(nested, &next, out);
                }
            }
            _ => {}
        }
    }
}

fn is_test_fn(attrs: &[syn::Attribute]) -> bool {
    attrs.iter().any(|attr| {
        attr.path()
            .segments
            .last()
            .is_some_and(|segment| segment.ident == "test")
    })
}

/// Proves that across `1..=count`, every test in `tests` is matched in `libtest` by
/// at least one shard (union == `tests`) and at most one shard (intersections == ∅).
fn assert_exact_partition(tests: &[String], count: usize) {
    let expected: BTreeSet<&str> = tests.iter().map(String::as_str).collect();
    let mut union: BTreeSet<&str> = BTreeSet::new();
    let mut digest: Option<String> = None;
    for index in 1..=count {
        let prepared = prepare_part(tests, Part::new(index, count).expect("valid part"));
        if count > 1 && !expected.is_empty() {
            assert!(
                !prepared.filter.is_empty(),
                "multi-part filter is always populated ({index}/{count})"
            );
        }
        assert_eq!(prepared.total_tests, expected.len(), "total_tests matches");
        assert_eq!(prepared.list_sha256.len(), 64, "sha256 is 64 hex chars");
        if let Some(prev) = &digest {
            assert_eq!(prev, &prepared.list_sha256, "identical digest across parts");
        } else {
            digest = Some(prepared.list_sha256.clone());
        }
        let matched: Vec<&str> = tests
            .iter()
            .map(String::as_str)
            .filter(|&name| libtest_matches(&prepared.filter, name))
            .collect();
        assert_eq!(
            matched.len(),
            prepared.expected_tests,
            "expected_tests equals matched count in {index}/{count}"
        );
        for name in matched {
            assert!(
                union.insert(name),
                "duplicate test `{name}` in part {index}/{count} (filter: {:?})",
                prepared.filter
            );
        }
    }
    assert_eq!(
        union,
        expected,
        "union across 1..={count} must equal all {} tests",
        expected.len()
    );
}

#[test]
fn real_workspace_api_and_store_suites_partition_with_zero_loss_and_zero_overlap() {
    let root = crate::workspace_root();
    let api_tests = collect_suite_tests(&root.join("crates/server/tests/api/main.rs"));
    let store_tests = collect_suite_tests(&root.join("crates/store/tests/store/main.rs"));
    assert!(!api_tests.is_empty(), "api suite has tests");
    assert!(!store_tests.is_empty(), "store suite has tests");

    for count in 1..=5 {
        assert_exact_partition(&api_tests, count);
        assert_exact_partition(&store_tests, count);
    }

    let first = prepare_part(&api_tests, part("1/2"));
    let second = prepare_part(&api_tests, part("2/2"));
    assert_eq!(
        first.expected_tests + second.expected_tests,
        api_tests.len(),
        "halves sum to all api tests"
    );
    let first_pct = first.expected_tests * 100 / api_tests.len();
    assert!(
        (40..=60).contains(&first_pct),
        "api halves stay within 40%..=60%: {} vs {}",
        first.expected_tests,
        second.expected_tests
    );
    for (label, prepared) in [("api/1", &first), ("api/2", &second)] {
        let bytes: usize = prepared.filter.iter().map(|word| word.len() + 1).sum();
        assert!(
            bytes < 4096,
            "{label} filter stays compact ({bytes} bytes < 4 KiB)"
        );
        assert!(
            !prepared.filter.iter().any(|word| word == "--exact"),
            "{label} uses compact module prefixes rather than --exact"
        );
    }
}

#[test]
fn three_way_parts_separate_api_halves_and_store_covering_every_test() {
    let root = crate::workspace_root();
    let metadata =
        units::workspace_metadata(&root, &crate::steps::cargo()).expect("workspace metadata");
    let api_tests = collect_suite_tests(&root.join("crates/server/tests/api/main.rs"));

    {
        let database = Suite::Postgres;
        let raw = database.units(&metadata).expect("database units");
        let expected_non_api: BTreeSet<String> = raw
            .iter()
            .filter(|unit| unit.name != API_UNIT)
            .map(|unit| unit.name.clone())
            .collect();

        let mut seen_non_api = BTreeSet::new();
        let mut seen_api_tests = BTreeSet::new();
        let mut shard_units: Vec<Vec<String>> = Vec::new();

        for index in 1..=3 {
            let current = Part::new(index, 3).expect("part");
            let expanded = expand_units(raw.clone(), current);
            let weights = weigh_units(&expanded, &HashMap::new());
            let chosen = units::partition(expanded, &weights, current);
            shard_units.push(chosen.iter().map(|unit| unit.name.clone()).collect());
            for unit in chosen {
                if let Some(slice) = unit.slice {
                    let prepared = prepare_part(&api_tests, slice);
                    for test in &api_tests {
                        if libtest_matches(&prepared.filter, test) {
                            assert!(
                                seen_api_tests.insert(test.as_str()),
                                "duplicate api test `{test}` in {} {current}",
                                database.name()
                            );
                        }
                    }
                } else {
                    assert!(
                        seen_non_api.insert(unit.name.clone()),
                        "duplicate unit `{}` in {} {current}",
                        unit.name,
                        database.name()
                    );
                }
            }
        }

        assert!(
            shard_units[0].iter().any(|name| name == "api/1")
                && !shard_units[0]
                    .iter()
                    .any(|name| name == "api/2" || name == "store"),
            "{} 1/3 holds api/1 separate from api/2 and store: {:?}",
            database.name(),
            shard_units[0]
        );
        assert!(
            shard_units[1].iter().any(|name| name == "api/2")
                && !shard_units[1]
                    .iter()
                    .any(|name| name == "api/1" || name == "store"),
            "{} 2/3 holds api/2 separate from api/1 and store: {:?}",
            database.name(),
            shard_units[1]
        );
        assert!(
            shard_units[2].iter().any(|name| name == "store")
                && shard_units[2].iter().any(|name| name == LIBS)
                && !shard_units[2].iter().any(|name| name.starts_with("api/")),
            "{} 3/3 holds store and libs (for cache save) without api/*: {:?}",
            database.name(),
            shard_units[2]
        );
        assert_eq!(
            seen_non_api,
            expected_non_api,
            "{} non-api units covered once",
            database.name()
        );
        assert_eq!(
            seen_api_tests.len(),
            api_tests.len(),
            "{} api tests covered once",
            database.name()
        );
    }

    // Single-part (`1/1`) and S3 (`--ignored` api subset) stay unsplit, and S3's
    // filtered `api` subset gets the small default weight rather than whole `api`'s.
    let s3 = Suite::S3.units("{}").expect("s3 units");
    assert_eq!(expand_units(s3.clone(), part("1/2")), s3, "s3 stays whole");
    let s3_weights = weigh_units(&s3, &HashMap::new());
    assert_eq!(
        s3_weights.get("api"),
        Some(&DEFAULT_OTHER_SECONDS),
        "S3's `--ignored with_s3` api subset weighs as a small unit, not whole api"
    );
    let single = vec![whole("api", &["--test", "api"])];
    assert_eq!(
        expand_units(single.clone(), part("1/1")),
        single,
        "1/1 does not split api"
    );
}

/// `libs` on PostgreSQL runs every test (`--include-ignored`) and weighs as `libs`,
/// so that how the names of the integration targets sort never moves it off the part
/// that saves the cache of the tests; only a subset of `--ignored` tests weighs as a
/// small unit.
#[test]
fn libs_with_its_ignored_tests_weighs_as_libs_and_an_ignored_subset_as_a_small_unit() {
    let libs = whole(units::LIBS, &["--lib", "--bins"]).with_database_unit_tests();
    assert_eq!(
        libs.flags,
        ["--include-ignored"],
        "libs on PostgreSQL runs all"
    );
    assert_eq!(
        default_unit_weight(&libs),
        DEFAULT_MEDIUM_SECONDS,
        "libs with its ignored tests weighs as libs"
    );
    let subset = Unit::of_ignored(
        "api",
        &["--test", "api"],
        &["with_s3"],
        Services::PostgresS3,
    );
    assert_eq!(
        default_unit_weight(&subset),
        DEFAULT_OTHER_SECONDS,
        "a subset of --ignored tests weighs as a small unit"
    );
}

#[test]
fn recorded_times_split_whole_api_and_fall_back_per_missing_unit() {
    let units_in = vec![
        whole("api", &["--test", "api"]),
        whole("store", &["--test", "store"]),
        whole("web", &["--test", "web"]),
    ];
    let expanded = expand_units(units_in, part("1/3"));
    let recorded = HashMap::from([("api".to_owned(), 1500.0)]);
    let weights = weigh_units(&expanded, &recorded);
    assert_eq!(weights.get("api/1"), Some(&750.0), "first half gets half");
    assert_eq!(weights.get("api/2"), Some(&750.0), "second half gets half");
    assert_eq!(
        weights.get("store"),
        Some(&DEFAULT_STORE_SECONDS),
        "unrecorded store falls back to its built-in hint, not api's median"
    );
    assert_eq!(
        weights.get("web"),
        Some(&DEFAULT_OTHER_SECONDS),
        "unrecorded small unit falls back to DEFAULT_OTHER_SECONDS"
    );
}

#[test]
fn adversarial_prefixes_nested_modules_and_short_lists_partition_cleanly() {
    let colliding: Vec<String> = [
        "admin::a",
        "admin::socket::b",
        "admins::c",
        "comments::d",
        "org_admin::e",
        "page_comments::f",
        "unit_comments::g",
        "workspace_admin::h",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();
    for count in 1..=5 {
        assert_exact_partition(&colliding, count);
    }

    // Cross-nested submodules and top-level substring collisions (`smoke` inside `smoke_fast`).
    let tricky: Vec<String> = [
        "alpha::beta::one",
        "beta::alpha::two",
        "smoke",
        "smoke_fast",
        "smoke_slow",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();
    for count in 1..=5 {
        assert_exact_partition(&tricky, count);
    }

    // Single module with 500 tests and a tiny 1-test binary split across 3 parts.
    let single_mod: Vec<String> = (0..500).map(|i| format!("only::case_{i:03}")).collect();
    for count in 1..=4 {
        assert_exact_partition(&single_mod, count);
    }
    let tiny = vec!["solo::only".to_owned()];
    assert_exact_partition(&tiny, 3);
}

#[cfg(unix)]
#[test]
fn real_libtest_binary_runs_each_listed_test_in_exactly_one_part() {
    use crate::test::harness::Reading;

    let scratch = crate::files::testing::scratch("shards-libtest");
    let _ = std::fs::remove_dir_all(&scratch);
    std::fs::create_dir_all(&scratch).expect("scratch dir");
    let source = scratch.join("sample.rs");
    let binary = scratch.join("sample-bin");
    std::fs::write(
        &source,
        r"
        #[test] fn root_case() {}
        mod admin {
            #[test] fn first() {}
            pub mod socket { #[test] fn nested() {} }
        }
        mod boards { #[test] #[ignore] fn slow() {} }
        mod org_admin { #[test] fn other_admin() {} }
        mod workspace_admin { #[test] fn third_admin() {} }
        ",
    )
    .expect("writes sample test source");

    let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let status = Command::new(rustc)
        .args(["--edition=2024", "--test"])
        .arg(&source)
        .arg("-o")
        .arg(&binary)
        .status()
        .expect("invokes rustc --test");
    assert!(status.success(), "rustc --test succeeded");

    let listed_out = Command::new(&binary)
        .args(["--list", "--format", "terse"])
        .output()
        .expect("runs --list");
    assert!(listed_out.status.success(), "--list succeeded");
    let listed = parse_listed_tests(&String::from_utf8(listed_out.stdout).expect("utf8"));
    assert_eq!(
        listed,
        [
            "admin::first",
            "admin::socket::nested",
            "boards::slow",
            "org_admin::other_admin",
            "root_case",
            "workspace_admin::third_admin",
        ]
    );

    for count in [2_usize, 3] {
        let mut seen = BTreeSet::new();
        for index in 1..=count {
            let prepared = prepare_part(&listed, Part::new(index, count).expect("part"));
            let run_out = Command::new(&binary)
                .args(&prepared.filter)
                .output()
                .expect("runs sample test binary");
            assert!(run_out.status.success(), "part {index}/{count} passed");
            let mut reading = Reading::default();
            for line in String::from_utf8(run_out.stdout).expect("utf8").lines() {
                reading.line(line);
            }
            let report = reading.finish();
            let counted = report.passed + report.failed + report.ignored;
            assert_eq!(
                usize::try_from(counted).expect("count fits"),
                prepared.expected_tests,
                "libtest count equals expected_tests in {index}/{count}"
            );
            for test in report.seen_tests {
                assert!(
                    seen.insert(test.clone()),
                    "libtest ran `{test}` twice across {count} parts"
                );
            }
        }
        let expected: BTreeSet<String> = listed.iter().cloned().collect();
        assert_eq!(
            seen, expected,
            "libtest covered every test across {count} parts"
        );
    }
    let _ = std::fs::remove_dir_all(&scratch);
}
