//! What the icon of a card or of a page may be.

use unicode_segmentation::UnicodeSegmentation;

use super::CardError;

/// What an icon of more than one grapheme cluster is refused with.
pub(crate) const ICON_OF_SEVERAL: &str = "an icon is at most one grapheme";
/// What an icon of U+0000 is refused with: PostgreSQL's jsonb stores no U+0000.
const ICON_OF_NUL: &str = "an icon holds the character U+0000";

/// Whether the text may be an icon, of a card or of a page: at most one grapheme
/// cluster.
pub(crate) fn is_icon(icon: &str) -> bool {
    icon.graphemes(true).count() <= 1
}

/// Rejects an icon of more than one grapheme cluster, or of U+0000.
pub(super) fn check_icon(icon: &str) -> Result<(), CardError> {
    if !is_icon(icon) {
        return Err(CardError::Invalid(ICON_OF_SEVERAL));
    }
    if icon.contains('\0') {
        return Err(CardError::Invalid(ICON_OF_NUL));
    }
    Ok(())
}
