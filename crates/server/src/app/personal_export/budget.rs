//! What the member's own archive may hold: past it, the run is given up, and the
//! reader is told to ask for the archive's parts, or that the part they asked for is
//! too large alone.

use crate::error::{AppError, ErrorKind, Reason};

/// What the entries of the member's own archive may hold together, as written to them
/// before compression: past it, the run is given up with 503
/// (`personal_export_too_large`), the whole archive to be asked for in parts, and a
/// part to be told it is too large alone. It bounds the file the server keeps of it
/// while it is written and sent.
pub(super) const ARCHIVE_BYTES: u64 = 4 * 1024 * 1024 * 1024;

/// The error of a whole archive whose entries would hold more than `bytes`.
pub(super) fn too_large(bytes: u64) -> AppError {
    AppError::new(
        ErrorKind::ServiceUnavailable,
        format_args!(
            "the archive would hold more than {}, more than one download may send; ask for \
         its parts one workspace at a time",
            size(bytes)
        ),
    )
    .with_reason(Reason::PersonalExportTooLarge)
}

/// The error of the part of one workspace whose entries alone would hold more than
/// `bytes`.
pub(super) fn part_too_large(bytes: u64) -> AppError {
    AppError::new(
        ErrorKind::ServiceUnavailable,
        format_args!(
            "this workspace's part alone would hold more than {}, more than one download may \
         send",
            size(bytes)
        ),
    )
    .with_reason(Reason::PersonalExportTooLarge)
}

/// `bytes` as a reader reads a size: in GiB, MiB or KiB where it is a whole number of
/// them, and in bytes otherwise.
fn size(bytes: u64) -> String {
    const KIB: u64 = 1024;
    for (unit, name) in [(KIB * KIB * KIB, "GiB"), (KIB * KIB, "MiB"), (KIB, "KiB")] {
        if bytes >= unit && bytes.is_multiple_of(unit) {
            return format!("{} {name}", bytes / unit);
        }
    }
    format!("{bytes} bytes")
}

#[cfg(test)]
mod tests {
    use super::size;

    #[test]
    fn a_size_is_told_in_the_largest_whole_unit() {
        assert_eq!(size(4 * 1024 * 1024 * 1024), "4 GiB");
        assert_eq!(size(3 * 1024 * 1024), "3 MiB");
        assert_eq!(size(2048), "2 KiB");
        assert_eq!(size(1500), "1500 bytes");
    }
}
