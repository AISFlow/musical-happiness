//! The crate as the server uses it: its real child, collections made in the tests
//! (hostile ones among them), and children of a few lines of shell that break the
//! protocol on purpose.

mod admission;
mod hostile;
mod protocol;
mod reading;

use std::num::NonZeroUsize;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use fvoci_anki_collection::{ChildCommand, Collection, Limits, MemoryBudget, ReadError, Reader};

/// The child of this crate's tests.
fn child() -> ChildCommand {
    ChildCommand::of_executable(PathBuf::from(env!(
        "CARGO_BIN_EXE_fvoci-anki-collection-child"
    )))
}

/// A child that runs `script` with the shell, in place of the reader's.
fn shell(script: &str) -> ChildCommand {
    ChildCommand {
        program: PathBuf::from("/bin/sh"),
        args: vec!["-c".into(), script.into()],
    }
}

/// A file of the tests, removed when dropped.
struct Copy(PathBuf);

impl Copy {
    fn of(bytes: &[u8]) -> Self {
        let path = std::env::temp_dir().join(format!(
            "fvoci-anki-collection-{}.anki2",
            fvoci_model::new_id()
        ));
        std::fs::write(&path, bytes).expect("the copy");
        Self(path)
    }
}

impl Drop for Copy {
    fn drop(&mut self) {
        // A copy left behind is the temporary directory's to clear.
        drop(std::fs::remove_file(&self.0));
    }
}

/// The collection `bytes` read by a child `command` starts, within `limits` and `within`.
async fn read_by(
    command: ChildCommand,
    bytes: &[u8],
    limits: &Limits,
    within: Duration,
) -> Result<Collection, ReadError> {
    let copy = Copy::of(bytes);
    let reader =
        Reader::new(command, NonZeroUsize::MIN, MemoryBudget::unbounded()).expect("a reader");
    reader.read(&copy.0, limits, Instant::now() + within).await
}

/// The collection `bytes` read by the tests' child, within the default limits.
async fn read(bytes: &[u8]) -> Result<Collection, ReadError> {
    read_by(child(), bytes, &Limits::default(), Duration::from_secs(60)).await
}
