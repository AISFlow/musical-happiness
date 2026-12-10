//! What confines a reader's child on this host, for the server to say when it starts.
//! A child finds out, not the server: a reader's parent starts one that takes every step
//! a reading takes and reports what held ([`Confinement::report`]), and reads the report
//! back ([`Confinement::of_report`]).

/// What confines the children on this host, as one of them reported it.
///
/// On Linux every child holds itself to its filter of system calls, or it does not read
/// at all; Landlock is a second wall behind the filter, from the ABI the kernel has.
/// Off Linux only the limits of its resources hold a child.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Confinement {
    filtered: bool,
    landlock_abi: Option<u8>,
}

/// What the child reports when it holds itself to its filter, before the ABI.
const FILTERED: &str = "filtered; landlock ";
/// What it reports off Linux.
const UNFILTERED: &str = "limits alone";
/// The ABI it reports when the kernel has no Landlock.
const NO_LANDLOCK: &str = "none";

impl Confinement {
    /// Whether the children hold themselves to their filter of system calls, which
    /// lets through only what reading needs: on Linux, always (a child that cannot load
    /// it does not read, and the report is an error).
    #[must_use]
    pub fn filtered(&self) -> bool {
        self.filtered
    }

    /// The ABI of Landlock's that holds the children as well, if the kernel has it.
    #[must_use]
    pub fn landlock_abi(&self) -> Option<u8> {
        self.landlock_abi
    }

    /// What a child that took its steps says of them: on Linux, the ABI of Landlock's
    /// that held, if any.
    #[must_use]
    pub fn report(landlock_abi: Option<u8>) -> String {
        if cfg!(target_os = "linux") {
            landlock_abi.map_or_else(
                || format!("{FILTERED}{NO_LANDLOCK}"),
                |abi| format!("{FILTERED}{abi}"),
            )
        } else {
            UNFILTERED.to_owned()
        }
    }

    /// What a child's `report` says, if it is one.
    #[must_use]
    pub fn of_report(report: &str) -> Option<Self> {
        if report == UNFILTERED {
            return Some(Self {
                filtered: false,
                landlock_abi: None,
            });
        }
        let landlock_abi = match report.strip_prefix(FILTERED)? {
            NO_LANDLOCK => None,
            abi => Some(abi.parse().ok()?),
        };
        Some(Self {
            filtered: true,
            landlock_abi,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_report_reads_back_as_it_was_written() {
        for abi in [None, Some(1), Some(7), Some(11)] {
            let report = Confinement::report(abi);
            let read = Confinement::of_report(&report).expect("a report");
            assert_eq!(
                read.landlock_abi(),
                abi.filter(|_| cfg!(target_os = "linux"))
            );
            assert_eq!(read.filtered(), cfg!(target_os = "linux"));
        }
        for garbled in ["", "filtered; landlock ", "filtered; landlock x", "page 1"] {
            assert_eq!(Confinement::of_report(garbled), None, "{garbled:?}");
        }
    }
}
