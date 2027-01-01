//! What an operation made: its identifier, kept for the next founder's sweep.

use std::panic::Location;

use serde_json::Value;

use super::super::{Case, Parameters};

impl Case {
    /// Runs an operation that makes something and remembers the `id` of its answer, as
    /// `run` and `remember` do one after the other.
    ///
    /// It is no `async fn`, which `#[track_caller]` does not reach: the line that asked
    /// is read before the future is made, and told when the answer has no JSON or no
    /// `id`. A refused operation fails in `send`, without it.
    ///
    /// # Panics
    ///
    /// Panics if the operation is refused, or answers no JSON or no `id`.
    #[track_caller]
    pub(in super::super) fn make(
        &mut self,
        operation: &'static str,
        parameters: Parameters<'_>,
        body: Value,
    ) -> impl Future<Output = String> {
        let asked_at = Location::caller();
        async move {
            let answer = self.run(operation, parameters, body).await;
            let made: Value = serde_json::from_slice(&answer.body).unwrap_or_else(|error| {
                panic!(
                    "{operation}, asked at {asked_at}, answers no JSON ({error}): {}",
                    answer.text()
                )
            });
            assert!(
                made["id"].is_string(),
                "{operation}, asked at {asked_at}, answers no id: {made}"
            );
            self.remember(&made, "id")
        }
    }
}
