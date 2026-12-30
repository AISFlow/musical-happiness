use std::collections::BTreeSet;

use super::{
    MIN_PUBLIC_FUNCTIONS, PublicFunction, SEARCH_HELPERS, SERVER_ROLE, check_public_functions,
};

/// The migrations a restored database was made from: one file.
const MIGRATIONS: &str = "crates/store/schema/postgres";
const BASELINE: &str = "0001_baseline.sql";

/// How far below what the baseline makes the floor may lie: a few functions may
/// leave the baseline without a change here, and no more.
const SLACK: usize = 4;

/// The functions the baseline makes, by name, and those of them it has run as
/// their owner. A second migration could make or drop a function, so there is none.
fn functions_of_the_baseline() -> (Vec<String>, BTreeSet<String>) {
    let directory = crate::workspace_root().join(MIGRATIONS);
    let files: Vec<String> = std::fs::read_dir(&directory)
        .expect("the migrations are listed")
        .map(|entry| entry.expect("a migration is listed").file_name())
        .map(|name| name.to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        files,
        [BASELINE],
        "the functions of public are counted in {BASELINE} alone: count what a \
         migration after it makes and drops as well"
    );
    let text = std::fs::read_to_string(directory.join(BASELINE)).expect("the baseline is read");
    let (mut made, mut definers) = (Vec::<String>::new(), BTreeSet::new());
    for line in text.lines() {
        let named = line
            .strip_prefix("CREATE FUNCTION ")
            .or_else(|| line.strip_prefix("CREATE OR REPLACE FUNCTION "));
        if let Some((name, _)) = named.and_then(|rest| rest.split_once('(')) {
            made.push(name.to_owned());
        } else if line.trim() == "SECURITY DEFINER" {
            definers.insert(made.last().expect("a function is being made").clone());
        }
    }
    (made, definers)
}

/// What the catalog lists of a restore that kept everything: `plain` functions of
/// triggers and every search helper.
fn listing(plain: usize) -> Vec<String> {
    let triggers = (0..plain).map(|at| format!("trigger_{at}_is_kept|t|f|"));
    let helpers = SEARCH_HELPERS.map(|helper| format!("{helper}|t|t|{SERVER_ROLE}"));
    triggers.chain(helpers).collect()
}

/// The functions that the lines `listed` are, as the catalog would list them.
fn functions(listed: &[String]) -> Vec<PublicFunction> {
    (listed.iter())
        .map(|line| line.parse().expect("a line of the listing"))
        .collect()
}

/// What refuses a restore that lists `restored` where `before` was listed before the
/// backup.
#[track_caller]
fn refusal(before: &[String], restored: &[String]) -> String {
    check_public_functions(&functions(before), &functions(restored))
        .expect_err("the restore is refused")
        .to_string()
}

#[test]
fn the_floor_of_public_functions_stays_close_below_the_baseline() {
    let (made, _) = functions_of_the_baseline();
    let made = made.len();
    assert!(
        (MIN_PUBLIC_FUNCTIONS..=MIN_PUBLIC_FUNCTIONS + SLACK).contains(&made),
        "the baseline makes {made} functions and a restore is asked for \
         {MIN_PUBLIC_FUNCTIONS}: a floor above them fails every restore, and one far \
         below them lets a restore that dropped functions pass"
    );
}

#[test]
fn the_search_helpers_are_the_functions_the_baseline_runs_as_their_owner() {
    let (_, definers) = functions_of_the_baseline();
    let helpers: BTreeSet<String> = SEARCH_HELPERS.map(str::to_owned).into();
    assert_eq!(
        helpers, definers,
        "a restore holds every other function of public to run as its caller"
    );
}

#[test]
fn a_restore_that_kept_its_functions_passes() {
    let (made, _) = functions_of_the_baseline();
    let kept = functions(&listing(made.len() - SEARCH_HELPERS.len()));
    check_public_functions(&kept, &kept).expect("what the baseline makes");
}

#[test]
fn a_function_that_lost_its_path_its_owner_or_its_callers_is_refused() {
    let kept = listing(MIN_PUBLIC_FUNCTIONS);
    for (line, why) in [
        ("trigger_0_is_kept|f|f|", "trigger_0_is_kept is not pinned"),
        (
            "paper_seed_pending|f|t|fvoci",
            "paper_seed_pending is not pinned",
        ),
        (
            "trigger_0_is_kept|t|f|PUBLIC",
            "trigger_0_is_kept may be executed by PUBLIC",
        ),
        (
            "paper_seed_pending|t|t|PUBLIC,fvoci",
            "paper_seed_pending may be executed by PUBLIC",
        ),
        (
            "trigger_0_is_kept|t|t|",
            "trigger_0_is_kept runs as its owner",
        ),
        (
            "trigger_0_is_kept|t|f|fvoci",
            "trigger_0_is_kept may be executed by [fvoci]",
        ),
        (
            "paper_seed_pending|t|f|fvoci",
            "paper_seed_pending is a search helper that no longer",
        ),
        (
            "paper_seed_pending|t|t|",
            "paper_seed_pending is a search helper for [], not for fvoci",
        ),
        (
            "paper_seed_pending|t|t|fvoci,reader",
            "search helper for [fvoci, reader], not for fvoci",
        ),
        (
            "paper_seed_pending|t|t|reader",
            "search helper for [reader], not for fvoci",
        ),
    ] {
        let (name, _) = line.split_once('|').expect("a line of the listing");
        let changed: Vec<String> = kept
            .iter()
            .map(|kept| match kept.split_once('|') {
                Some((kept_name, _)) if kept_name == name => line.to_owned(),
                _ => kept.clone(),
            })
            .collect();
        let refusal = refusal(&kept, &changed);
        assert!(refusal.contains(why), "{line}: {refusal}");
    }
}

#[test]
fn a_restore_that_lost_or_gained_a_function_is_refused() {
    let (made, _) = functions_of_the_baseline();
    let before = listing(made.len() - SEARCH_HELPERS.len());
    let without = |name: &str| -> Vec<String> {
        let gone = format!("{name}|");
        (before.iter())
            .filter(|line| !line.starts_with(&gone))
            .cloned()
            .collect()
    };
    let count = before.len();
    let one = |line: &str| vec![line.to_owned()];
    // One function fewer is still above the floor: the names are what refuses it.
    assert!(count > MIN_PUBLIC_FUNCTIONS, "{count}");
    let lost = refusal(&before, &without("trigger_0_is_kept"));
    let counted = format!("({count} before the backup, {} after)", count - 1);
    assert!(
        lost.contains(&format!(
            "{counted}: missing [trigger_0_is_kept], not there before []"
        )),
        "{lost}"
    );
    let lost = refusal(&before, &without("workspace_search_nearest"));
    assert!(
        lost.contains("missing [workspace_search_nearest]"),
        "{lost}"
    );

    let counted = format!("({count} before the backup, {} after)", count + 1);
    let gained = refusal(&before, &[before.clone(), one("an_intruder|t|f|")].concat());
    assert!(
        gained.contains(&format!(
            "{counted}: missing [], not there before [an_intruder]"
        )),
        "{gained}"
    );
    let renamed = [without("trigger_0_is_kept"), one("trigger_renamed|t|f|")].concat();
    let swapped = refusal(&before, &renamed);
    assert!(
        swapped.contains("missing [trigger_0_is_kept], not there before [trigger_renamed]"),
        "the count alone would not tell: {swapped}"
    );
    // A second function of a name that was there once.
    let twice = [before.clone(), one("trigger_0_is_kept|t|f|")].concat();
    let doubled = refusal(&before, &twice);
    assert!(
        doubled.contains(&format!("{counted}: missing [], not there before []")),
        "{doubled}"
    );
}

#[test]
fn a_listing_that_reads_too_little_is_refused_though_it_is_the_same_as_before() {
    let few = listing(MIN_PUBLIC_FUNCTIONS - SEARCH_HELPERS.len() - 1);
    let refused = refusal(&few, &few);
    assert!(
        refused.contains("found 49"),
        "the floor counts the functions listed: {refused}"
    );
    let refused = refusal(&[], &[]);
    assert!(refused.contains("found 0"), "{refused}");

    let without: Vec<String> = listing(MIN_PUBLIC_FUNCTIONS)
        .into_iter()
        .filter(|line| !line.starts_with("workspace_search_nearest|"))
        .collect();
    let refused = refusal(&without, &without);
    assert!(
        refused.ends_with("missing after restore: workspace_search_nearest"),
        "{refused}"
    );
}

#[test]
fn a_line_that_is_no_function_of_the_listing_is_refused() {
    for line in [
        "trigger_0_is_kept",
        "trigger_0_is_kept|t|f",
        "|t|f|",
        "name|true|f|",
        "name|t|0|",
    ] {
        assert!(
            line.parse::<PublicFunction>().is_err(),
            "{line:?} is read as a function"
        );
    }
}
