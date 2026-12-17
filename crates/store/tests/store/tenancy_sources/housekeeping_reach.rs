//! The files of the server that take the housekeeping's reach, held to how many times
//! each does: read as `super` reads the sources.

use std::path::Path;

use super::{file_takes, rust_sources};

/// The files of the server that take the housekeeping's reach (`App::housekeeping`),
/// which is the system's, behind a name `the_systems_reach_is_asked_for_in_few_places`
/// does not look for: the jobs the server runs by itself (the start in `lib.rs` and the
/// schedule in `housekeeping.rs`, the housekeeping, the index job of the search, the list of whom to tell
/// and the notifications read long ago, the meetings that come up, the reminders of due
/// dates and the automations they fire, the cards of recurring templates, the yearly
/// privacy notice as it is swept and as the drain writes it, the removal of the
/// organizations whose 30 days ran out, the reading of the papers' files, and the office
/// files a plan kept out queued again once the server runs with no plans, the
/// waitlist's addresses kept past their time),
/// the erasing of an account, which is of several organizations, and the operator's
/// command on the administration socket. Nothing that answers the request of a session or a token is
/// among them: a handler that took it would read every organization for whoever asked.
///
/// Each file is held to the number of times it takes the reach today. Three of them
/// (`app/account_erasure.rs`, `app/course_events.rs`, `app/notifications.rs`) hold
/// what answers a session beside their jobs, and one more taking in any of them would
/// be as a handler's: it fails here, to be counted in by whoever read it.
#[test]
fn the_housekeepings_reach_is_taken_in_few_places() {
    const TAKEN: [(&str, usize); 18] = [
        ("api/admin.rs", 1),
        ("app/account_erasure.rs", 2),
        ("app/board_templates_sweep.rs", 1),
        ("app/course_events.rs", 1),
        ("app/due_automations.rs", 1),
        ("app/due_reminders.rs", 1),
        ("app/housekeeping.rs", 3),
        ("app/notifications.rs", 2),
        ("app/org_deletion.rs", 1),
        ("app/paper_ingest.rs", 1),
        ("app/paper_ingest/office.rs", 1),
        ("app/paper_ingest/upkeep.rs", 1),
        ("app/privacy_notice.rs", 2),
        ("app/webhook_drain.rs", 1),
        ("housekeeping.rs", 6),
        ("lib.rs", 2),
        ("search/embed/job.rs", 1),
        ("search/index.rs", 1),
    ];
    let server = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("the crates directory")
        .join("server/src");
    let mut files = Vec::new();
    rust_sources(&server, &mut files);
    assert!(files.len() > 50, "the sources are found: {}", files.len());
    let mut taking = Vec::new();
    for file in files {
        let text = std::fs::read_to_string(&file).expect("a source file");
        let times = file_takes(&text);
        if times > 0 {
            let name = file
                .strip_prefix(&server)
                .expect("under the server's sources")
                .to_string_lossy()
                .replace('\\', "/");
            taking.push((name, times));
        }
    }
    taking.sort();
    let taken = TAKEN.map(|(file, times)| (file.to_owned(), times));
    assert_eq!(
        taking, taken,
        "the files that take the housekeeping's reach, and how many times each does"
    );
}
