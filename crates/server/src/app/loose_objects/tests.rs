use super::*;

#[test]
fn every_kind_of_error_is_one_the_metrics_name() {
    let errors = [
        StorageError::NotFound(String::new()),
        StorageError::InvalidPath(String::new()),
        StorageError::Config(String::new()),
        StorageError::Io(std::io::Error::other("io")),
        StorageError::ObjectStore(object_store::Error::NotImplemented {
            operation: String::new(),
            implementer: String::new(),
        }),
    ];
    for error in &errors {
        assert!(
            crate::metrics::REMOVAL_ERRORS.contains(&error_kind(error)),
            "{error}"
        );
    }
}

#[test]
fn a_removal_is_tried_again_later_each_time_up_to_a_day() {
    assert_eq!(retry_delay(1), RETRY_BASE_MILLIS, "after the first failure");
    assert_eq!(retry_delay(2), 2 * RETRY_BASE_MILLIS, "then twice as long");
    assert_eq!(retry_delay(3), 4 * RETRY_BASE_MILLIS, "and so on");
    assert_eq!(retry_delay(6), RETRY_CAP_MILLIS, "up to a day");
    assert_eq!(retry_delay(i64::MAX), RETRY_CAP_MILLIS, "however many");
    assert_eq!(retry_delay(0), RETRY_BASE_MILLIS, "never sooner");
}

#[test]
fn an_unknown_commit_outcome_leaves_a_written_place_unsettled() {
    let unknown = fvoci_store::StoreError::CommitOutcomeUnknown(sqlx::Error::Io(
        std::io::Error::new(std::io::ErrorKind::UnexpectedEof, "lost commit answer"),
    ));
    assert_eq!(Written::of_store_error(&unknown), Written::Unsettled);
    let app_unknown = AppError::from(unknown);
    assert_eq!(Written::of_app_error(&app_unknown), Written::Unsettled);

    let known = fvoci_store::StoreError::NotFound("board".to_owned());
    assert_eq!(Written::of_store_error(&known), Written::Settled);
    assert_eq!(
        Written::of_app_error(&AppError::from(known)),
        Written::Settled
    );
}
