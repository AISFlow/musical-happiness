//! What confines a reader's child on this host, for the server to say when it starts.
//! A child finds out, not the server: a reader's parent starts one that takes every step
//! a reading takes and reports what held ([`Confinement::report`]), and reads the report
//! back ([`Confinement::of_report`]).

/// What confines the children on this host, as one of them reported it.
///
/// On Linux every child holds itself to its filter of system calls, or it does not read
/// at all; Landlock is a second wall behind the filter, from the ABI the kernel has, and
/// none where it has not; and the child's score for the out-of-memory killer is raised
/// to the most ([`crate::OOM_SCORE_ADJ`]), or it does not read. Off Linux only the
/// limits of its resources hold a child.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Confinement {
    filtered: bool,
    landlock_abi: Option<u8>,
    oom_score_adj: Option<i32>,
}

/// What the child reports when it holds itself to its filter, before the ABI.
const FILTERED: &str = "filtered; landlock ";
/// What comes between the ABI and the score of the out-of-memory killer.
const OOM_SCORE: &str = "; oom ";
/// What it reports off Linux.
const UNFILTERED: &str = "limits alone";
/// What it reports for no ABI of Landlock's, or no score.
const NONE: &str = "none";

impl Confinement {
    /// What holds a child that took its steps ([`crate::Steps::shut`]): on Linux its
    /// filter, the ABI of Landlock's that holds, if any, and the score it set.
    pub(crate) fn held(landlock_abi: Option<u8>, oom_score_adj: Option<i32>) -> Self {
        let linux = cfg!(target_os = "linux");
        Self {
            filtered: linux,
            landlock_abi: landlock_abi.filter(|_| linux),
            oom_score_adj: oom_score_adj.filter(|_| linux),
        }
    }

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

    /// The score the children add to theirs for the out-of-memory killer, as one read it
    /// back: [`crate::OOM_SCORE_ADJ`] on Linux, none elsewhere.
    #[must_use]
    pub fn oom_score_adj(&self) -> Option<i32> {
        self.oom_score_adj
    }

    /// What a child that took its steps says of them: on Linux, the ABI of Landlock's
    /// that held, if any, and its score.
    #[must_use]
    pub fn report(&self) -> String {
        if !self.filtered {
            return UNFILTERED.to_owned();
        }
        let abi = self
            .landlock_abi
            .map_or_else(|| NONE.to_owned(), |abi| abi.to_string());
        let score = self
            .oom_score_adj
            .map_or_else(|| NONE.to_owned(), |score| score.to_string());
        format!("{FILTERED}{abi}{OOM_SCORE}{score}")
    }

    /// What a child's `report` says, if it is one.
    #[must_use]
    pub fn of_report(report: &str) -> Option<Self> {
        if report == UNFILTERED {
            return Some(Self {
                filtered: false,
                landlock_abi: None,
                oom_score_adj: None,
            });
        }
        let (abi, score) = report.strip_prefix(FILTERED)?.split_once(OOM_SCORE)?;
        let landlock_abi = match abi {
            NONE => None,
            abi => Some(abi.parse().ok()?),
        };
        let oom_score_adj = match score {
            NONE => None,
            score => Some(score.parse().ok()?),
        };
        Some(Self {
            filtered: true,
            landlock_abi,
            oom_score_adj,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_report_reads_back_as_it_was_written() {
        let linux = cfg!(target_os = "linux");
        for abi in [None, Some(1), Some(7), Some(11)] {
            for score in [None, Some(crate::OOM_SCORE_ADJ), Some(-17)] {
                let report = Confinement::held(abi, score).report();
                let read = Confinement::of_report(&report).expect("a report");
                assert_eq!(read.landlock_abi(), abi.filter(|_| linux));
                assert_eq!(read.oom_score_adj(), score.filter(|_| linux));
                assert_eq!(read.filtered(), linux);
            }
        }
        for garbled in [
            "",
            "filtered; landlock ",
            "filtered; landlock 3",
            "filtered; landlock x; oom 1000",
            "filtered; landlock 3; oom high",
            "page 1",
        ] {
            assert_eq!(Confinement::of_report(garbled), None, "{garbled:?}");
        }
    }
}
