//! The budget: what a reservation that would pass it does, and where its memory is read.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use super::*;

const GIB: u64 = 1024 * MIB;

#[tokio::test]
async fn a_child_that_would_pass_the_budget_waits_for_room_and_one_past_it_never_starts() {
    // Room for one child of 1 GiB, not two.
    let budget = MemoryBudget::of_bytes(GIB + GIB / 2, MemorySource::Configured);
    assert_eq!(budget.children_of(GIB), Some(1));
    let first = budget
        .reserve(GIB, Instant::now())
        .await
        .expect("room for the first, even at its deadline");
    let started = Instant::now();
    let second = budget
        .reserve(GIB, started + Duration::from_millis(200))
        .await;
    assert_eq!(second.err(), Some(Unreserved::Busy));
    assert!(started.elapsed() >= Duration::from_millis(200), "it waited");
    let waiting = budget.reserve(GIB, Instant::now() + Duration::from_secs(30));
    let (reserved, ()) = tokio::join!(waiting, async move { drop(first) });
    let third = reserved.expect("the first gave its room back");
    let larger = budget
        .reserve(2 * GIB, Instant::now() + Duration::from_secs(30))
        .await;
    assert_eq!(
        larger.err(),
        Some(Unreserved::NeverFits {
            wanted: 2 * GIB,
            budget: GIB + GIB / 2,
        }),
        "refused at once, not queued behind the third"
    );
    drop(third);
    let none = MemoryBudget::unbounded();
    assert_eq!(none.bytes(), None);
    let _any = none
        .reserve(u64::MAX, Instant::now())
        .await
        .expect("no budget admits every child");
}

/// A directory of the test's own, removed when dropped.
struct Tree(PathBuf);

impl Tree {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "fvoci-confine-cgroup-{}-{:?}",
            std::process::id(),
            Instant::now()
        ));
        std::fs::create_dir_all(&path).expect("a directory");
        Self(path)
    }

    fn limit(&self, cgroup: &str, value: &str) {
        let dir = self.0.join(cgroup);
        std::fs::create_dir_all(&dir).expect("a cgroup");
        std::fs::write(dir.join("memory.max"), format!("{value}\n")).expect("its memory.max");
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        // A directory left behind is the temporary directory's to clear.
        drop(std::fs::remove_dir_all(&self.0));
    }
}

#[test]
fn the_memory_of_a_cgroup_is_the_least_set_on_its_way_to_the_root() {
    let tree = Tree::new();
    tree.limit("system.slice", "max");
    tree.limit("system.slice/fvoci.scope", "2147483648");
    tree.limit("system.slice/fvoci.scope/server", "4294967296");
    let read = |membership: &str| cgroup_memory_max(membership, &tree.0);
    assert_eq!(
        read("0::/system.slice/fvoci.scope/server\n"),
        Some(2 * GIB),
        "the scope above the server's sets less"
    );
    assert_eq!(read("0::/system.slice\n"), None, "max is no limit");
    assert_eq!(read("0::/elsewhere\n"), None, "no file is no limit");
    assert_eq!(read("4:memory:/docker/x\n"), None, "cgroup v1 is not read");
    // A container with a namespace of its own sees its cgroup at the root.
    tree.limit("", "805306368");
    assert_eq!(read("0::/\n"), Some(768 * MIB));
    assert_eq!(
        read("0::/../../outside\n"),
        Some(768 * MIB),
        "a path above the namespace's root is read at the root"
    );
}
