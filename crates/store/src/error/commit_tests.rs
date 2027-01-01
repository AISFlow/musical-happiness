//! How the answer of a failed `COMMIT` is read: rolled back, or not known.

use std::borrow::Cow;
use std::error::Error as StdError;

use sqlx::error::{DatabaseError, ErrorKind};

use super::StoreError;

/// An error response with the SQLSTATE `code`.
#[derive(Debug)]
struct Answer(&'static str);

impl std::fmt::Display for Answer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "an error response {}", self.0)
    }
}

impl StdError for Answer {}

impl DatabaseError for Answer {
    fn message(&self) -> &str {
        self.0
    }

    fn code(&self) -> Option<Cow<'_, str>> {
        Some(Cow::Borrowed(self.0))
    }

    fn as_error(&self) -> &(dyn StdError + Send + Sync + 'static) {
        self
    }

    fn as_error_mut(&mut self) -> &mut (dyn StdError + Send + Sync + 'static) {
        self
    }

    fn into_error(self: Box<Self>) -> Box<dyn StdError + Send + Sync + 'static> {
        self
    }

    fn kind(&self) -> ErrorKind {
        ErrorKind::Other
    }
}

fn of_commit(code: &'static str) -> StoreError {
    StoreError::from_commit(sqlx::Error::Database(Box::new(Answer(code))))
}

#[test]
fn a_commit_answered_with_an_error_of_its_own_rolled_back_and_one_that_does_not_say_is_unknown() {
    for rolled_back in ["40001", "23505", "40P01", "57014"] {
        assert!(
            !of_commit(rolled_back).is_commit_outcome_unknown(),
            "{rolled_back}"
        );
    }
    for unknown in ["08007", "08006", "08003", "40003"] {
        assert!(of_commit(unknown).is_commit_outcome_unknown(), "{unknown}");
    }
    let lost = StoreError::from_commit(sqlx::Error::Io(std::io::ErrorKind::BrokenPipe.into()));
    assert!(lost.is_commit_outcome_unknown());
}
