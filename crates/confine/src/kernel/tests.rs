//! The places of the kernel's files: the `memory.max` read on the way to the root, and
//! the paths of a cgroup that are refused.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use super::*;

const MIB: u64 = 1024 * 1024;
const GIB: u64 = 1024 * MIB;
static NEXT_TREE_ID: AtomicU64 = AtomicU64::new(0);

/// A cgroup file system of the test's own, removed when dropped.
struct Tree(PathBuf);

impl Tree {
    fn new() -> Self {
        let pid = std::process::id();
        let base = std::env::temp_dir();
        loop {
            let counter = NEXT_TREE_ID.fetch_add(1, Ordering::Relaxed);
            let path = base.join(format!("fvoci-confine-cgroup-{pid}-{counter}"));
            match std::fs::create_dir(&path) {
                Ok(()) => return Self(path),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(error) => panic!("a directory: {error}"),
            }
        }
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
    let read = |membership: &str| least_memory_max(membership, &tree.0);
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
        read("0::/system.slice\n"),
        Some(768 * MIB),
        "the root's counts"
    );
}

#[test]
fn a_cgroup_path_that_is_not_absolute_or_holds_more_than_names_is_refused() {
    let tree = Tree::new();
    // Every file the refused paths could reach sets a limit, so that a refusal is
    // `None` and nothing read.
    tree.limit("", "805306368");
    tree.limit("system.slice", "536870912");
    let outside = tree
        .0
        .parent()
        .expect("the tree has a parent")
        .join("memory.max");
    assert!(!outside.exists(), "no limit is set above the tree");
    let read = |membership: &str| least_memory_max(membership, &tree.0);
    assert_eq!(
        read("0::/system.slice\n"),
        Some(512 * MIB),
        "a plain path is read"
    );
    for refused in [
        "0::/../../outside\n",
        "0::/system.slice/..\n",
        "0::/system.slice/../system.slice\n",
        "0::/./system.slice\n",
        "0::/system.slice/.\n",
        "0::system.slice\n",
        "0::\n",
        "0::/system.slice//fvoci.scope\n",
        "0::/system.slice/\n",
        "0::/system.slice\0/x\n",
    ] {
        assert_eq!(cgroup_names(refused), None, "{refused:?}");
        assert_eq!(read(refused), None, "{refused:?}");
    }
    assert_eq!(cgroup_names("0::/\n"), Some(Vec::new()), "the root itself");
    assert_eq!(
        cgroup_names("1:name=systemd:/x\n0::/a/b c\n"),
        Some(vec!["a", "b c"]),
        "the v2 line, among others"
    );
}
