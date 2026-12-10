//! The memory the children of the server's readers, of PDFs and of Anki decks, may take
//! together: each child reserves its address space from it before it is started
//! (`fvoci_confine::MemoryBudget`), so that their limits, summed, fit what the server's
//! container leaves them.

use std::num::NonZeroU64;

use anyhow::bail;
use fvoci_anki_collection::MemoryBudget;
use serde::Deserialize;

/// The default of `reader_memory_headroom_bytes`: what the server keeps for itself of
/// its memory, 512 MiB.
pub(crate) const DEFAULT_READER_MEMORY_HEADROOM_BYTES: u64 = 512 * 1024 * 1024;

/// The keys `reader_memory_*`, flattened into [`super::Configuration`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[cfg_attr(test, derive(serde::Serialize))]
#[serde(default)]
pub struct ReaderMemorySettings {
    /// The server's memory, in bytes, where its cgroup (v2) sets none, or where this is
    /// less; 0 for none, and then the host's. The children take this less the headroom.
    pub reader_memory_bytes: u64,
    /// What of the server's memory its own work keeps, in bytes: the children take the
    /// rest.
    pub reader_memory_headroom_bytes: u64,
}

impl Default for ReaderMemorySettings {
    fn default() -> Self {
        Self {
            reader_memory_bytes: 0,
            reader_memory_headroom_bytes: DEFAULT_READER_MEMORY_HEADROOM_BYTES,
        }
    }
}

impl ReaderMemorySettings {
    /// Refuses a memory the headroom takes whole: no child would ever start.
    pub(super) fn check(self) -> anyhow::Result<()> {
        if self.reader_memory_bytes != 0
            && self.reader_memory_bytes <= self.reader_memory_headroom_bytes
        {
            bail!(
                "reader_memory_bytes must be more than reader_memory_headroom_bytes ({}), \
                 not {}: no reader's child would start",
                self.reader_memory_headroom_bytes,
                self.reader_memory_bytes
            );
        }
        Ok(())
    }

    /// The budget of the children on this host: the memory of the server's cgroup, or
    /// the configured memory if it is less or no cgroup sets one, else the host's, less
    /// the headroom.
    #[must_use]
    pub fn budget(self) -> MemoryBudget {
        MemoryBudget::of_this_host(
            NonZeroU64::new(self.reader_memory_bytes),
            self.reader_memory_headroom_bytes,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::super::Configuration;
    use super::*;

    #[test]
    fn the_readers_memory_is_the_hosts_less_512_mib_unless_set() {
        let no_env = |_: &str| None;
        let defaults = Configuration::parse("{}", no_env).expect("defaults");
        assert_eq!(defaults.readers, ReaderMemorySettings::default());
        assert_eq!(defaults.readers.reader_memory_headroom_bytes, 512 << 20);
        defaults.check().expect("the defaults are valid");

        let file = r#"{"reader_memory_bytes": 4294967296}"#;
        let env = |name: &str| {
            (name == "FVOCI_READER_MEMORY_HEADROOM_BYTES").then(|| "1073741824".to_owned())
        };
        let set = Configuration::parse(file, env).expect("set");
        assert_eq!(
            set.readers,
            ReaderMemorySettings {
                reader_memory_bytes: 4 << 30,
                reader_memory_headroom_bytes: 1 << 30,
            }
        );
        assert_eq!(
            set.unread_keys(),
            Vec::<String>::new(),
            "both keys are read"
        );
        // Where no cgroup sets less, the children take 3 GiB of the 4.
        let budget = set.readers.budget();
        assert!(
            budget.bytes().is_some_and(|bytes| bytes <= 3 << 30),
            "{budget:?}"
        );

        let error = Configuration::parse(
            r#"{"reader_memory_bytes": 536870912, "reader_memory_headroom_bytes": 536870912}"#,
            no_env,
        )
        .expect("parsed")
        .check()
        .expect_err("the headroom takes it all")
        .to_string();
        assert!(error.contains("reader_memory_bytes"), "{error}");
    }
}
