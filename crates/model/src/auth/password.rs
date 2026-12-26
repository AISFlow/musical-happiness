//! The rules a password is held to as it is set.

use super::AuthParamError;
use crate::refusal::RefusalReason;

/// The minimum length of a password, in characters (Unicode scalar values).
pub const MINIMUM_PASSWORD_LENGTH: usize = 8;

/// The maximum length of a password, in bytes. Far more than anyone types; it keeps a
/// request from making the server hash megabytes.
pub const MAXIMUM_PASSWORD_BYTES: usize = 1024;

/// Minimum length of a password combining two character classes under the Korean PIPA
/// technical and managerial safeguards notice (Article 5).
pub const TWO_CLASS_MINIMUM_PASSWORD_LENGTH: usize = 10;

/// Minimum length of an email local-part before `@` checked against a new password.
pub const EMAIL_LOCAL_PART_MIN_CHARS: usize = 3;

/// Maximum allowed consecutive run of the same character (`eq_ignore_ascii_case`) before
/// a password is refused (`4` or more identical characters in a row are refused).
pub const MAX_CONSECUTIVE_IDENTICAL_CHARS: usize = 3;

/// Checks a password that is about to be set without account identity context.
///
/// # Errors
///
/// Returns an [`AuthParamError`] naming `password` if the password is empty, contains
/// control characters, is shorter than [`MINIMUM_PASSWORD_LENGTH`] characters or longer
/// than [`MAXIMUM_PASSWORD_BYTES`] UTF-8 bytes, lacks required character-class diversity,
/// or repeats the same character four or more times in a row.
pub fn check_new_password(password: &str) -> Result<(), AuthParamError> {
    check_new_password_for(password, None, None)
}

/// Checks a password that is about to be set for an account with optional `username` and
/// `email` identifiers under the Korean PIPA password rules.
///
/// # Errors
///
/// Returns an [`AuthParamError`] naming `password`:
/// - [`RefusalReason::Required`] if `password` is empty;
/// - [`RefusalReason::InvalidCharacters`] if any character satisfies `char::is_control`;
/// - [`RefusalReason::TooShort`] if `password` has fewer than [`MINIMUM_PASSWORD_LENGTH`]
///   Unicode scalar values;
/// - [`RefusalReason::TooLong`] if `password` exceeds [`MAXIMUM_PASSWORD_BYTES`] UTF-8 bytes;
/// - [`RefusalReason::InvalidFormat`] if `password` does not combine at least 3 character
///   classes with 8+ characters or at least 2 classes with 10+ characters, repeats any
///   character 4+ times consecutively (`eq_ignore_ascii_case`), or matches `username`,
///   `email`, or the `@` local-part (3+ characters) after trimming and lowercasing.
pub fn check_new_password_for(
    password: &str,
    username: Option<&str>,
    email: Option<&str>,
) -> Result<(), AuthParamError> {
    let refuse = |reason, msg: String| Err(AuthParamError::new("password", reason, msg));
    if password.is_empty() {
        return refuse(RefusalReason::Required, "password is required".to_owned());
    }
    if password.chars().any(char::is_control) {
        return refuse(
            RefusalReason::InvalidCharacters,
            "password must not contain control characters".to_owned(),
        );
    }
    let char_count = password.chars().count();
    if char_count < MINIMUM_PASSWORD_LENGTH {
        return refuse(
            RefusalReason::TooShort,
            format!("password must be at least {MINIMUM_PASSWORD_LENGTH} characters"),
        );
    }
    if password.len() > MAXIMUM_PASSWORD_BYTES {
        return refuse(
            RefusalReason::TooLong,
            format!("password must be at most {MAXIMUM_PASSWORD_BYTES} bytes"),
        );
    }
    let classes = password_character_classes(password);
    let has_length_and_classes = (classes >= 3 && char_count >= MINIMUM_PASSWORD_LENGTH)
        || (classes >= 2 && char_count >= TWO_CLASS_MINIMUM_PASSWORD_LENGTH);
    if !has_length_and_classes {
        return refuse(
            RefusalReason::InvalidFormat,
            "password must combine at least 3 character types with 8+ characters, or at least 2 \
             types with 10+ characters"
                .to_owned(),
        );
    }
    if has_four_consecutive_repeats(password) {
        return refuse(
            RefusalReason::InvalidFormat,
            "password must not contain 4 or more identical consecutive characters".to_owned(),
        );
    }
    if matches_account_identity(password, username, email) {
        return refuse(
            RefusalReason::InvalidFormat,
            "password must not match username or email".to_owned(),
        );
    }
    Ok(())
}

fn password_character_classes(password: &str) -> usize {
    let alpha = password.chars().any(|c| c.is_ascii_alphabetic());
    let digit = password.chars().any(|c| c.is_ascii_digit());
    let other = password
        .chars()
        .any(|c| !c.is_ascii_alphanumeric() && !c.is_control());
    usize::from(alpha) + usize::from(digit) + usize::from(other)
}

fn has_four_consecutive_repeats(password: &str) -> bool {
    let mut prev: Option<char> = None;
    let mut run = 0usize;
    for c in password.chars() {
        if prev.is_some_and(|p| p.eq_ignore_ascii_case(&c)) {
            run += 1;
            if run > MAX_CONSECUTIVE_IDENTICAL_CHARS {
                return true;
            }
        } else {
            prev = Some(c);
            run = 1;
        }
    }
    false
}

fn matches_account_identity(password: &str, username: Option<&str>, email: Option<&str>) -> bool {
    let normalized = password.trim().to_lowercase();
    if normalized.is_empty() {
        return false;
    }
    if let Some(name) = username.map(str::trim).filter(|name| !name.is_empty())
        && normalized == name.to_lowercase()
    {
        return true;
    }
    if let Some(addr) = email.map(str::trim).filter(|addr| !addr.is_empty()) {
        if normalized == addr.to_lowercase() {
            return true;
        }
        if let Some((local, _)) = addr.split_once('@')
            && local.chars().count() >= EMAIL_LOCAL_PART_MIN_CHARS
            && normalized == local.to_lowercase()
        {
            return true;
        }
    }
    false
}
