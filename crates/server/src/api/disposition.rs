//! The `Content-Disposition` of a download (RFC 6266, with the `filename*` of RFC 8187):
//! the one place the header is written. `cargo xtask check` refuses its name anywhere
//! else in the server (the guard "content disposition"), so that every download, those
//! to come among them, names its file one way.

use axum::http::header::CONTENT_DISPOSITION;
use axum::http::{HeaderName, HeaderValue};
use fvoci_model::CleanFilename;

use crate::error::AppError;

/// What a browser is to do with what it is given.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Disposition {
    /// Save it as a file.
    Attachment,
    /// Show it, where it can: media, a calendar a client subscribes to.
    Inline,
}

impl Disposition {
    fn as_str(self) -> &'static str {
        match self {
            Self::Attachment => "attachment",
            Self::Inline => "inline",
        }
    }
}

/// The header that offers a download as `disposition`, named `name`:
/// `attachment; filename="<ASCII>"; filename*=UTF-8''<UTF-8>`.
///
/// Both carry the name as every system takes it ([`CleanFilename::windows_safe`]), which
/// has no control character, `"` or `\` in it: `filename*` its NFC UTF-8, percent-encoded
/// but for letters, digits and `-_.~`; `filename`, for a reader that knows no `filename*`,
/// the same name with each run of characters outside ASCII one `_`.
///
/// # Errors
///
/// Returns an internal error for a value that is no header value, which a clean name never
/// makes: the response is refused rather than sent without its name.
pub(crate) fn content_disposition(
    disposition: Disposition,
    name: &CleanFilename,
) -> Result<(HeaderName, HeaderValue), AppError> {
    let value = value_of(disposition, name);
    let header = HeaderValue::from_str(&value).map_err(|error| {
        AppError::internal(format_args!(
            "the Content-Disposition {value:?} is no header value: {error}"
        ))
    })?;
    Ok((CONTENT_DISPOSITION, header))
}

/// The value of the header, as [`content_disposition`] describes it.
fn value_of(disposition: Disposition, name: &CleanFilename) -> String {
    let saved = name.windows_safe();
    let encoded = percent_encoding::utf8_percent_encode(saved.as_str(), ATTR_CHAR);
    format!(
        "{}; filename=\"{}\"; filename*=UTF-8''{encoded}",
        disposition.as_str(),
        ascii_of(saved.as_str()),
    )
}

/// `name` with each run of characters outside ASCII one `_`.
fn ascii_of(name: &str) -> String {
    let mut ascii = String::with_capacity(name.len());
    let mut in_run = false;
    for character in name.chars() {
        if character.is_ascii() {
            ascii.push(character);
            in_run = false;
        } else if !in_run {
            ascii.push('_');
            in_run = true;
        }
    }
    ascii
}

/// What `filename*` carries as it is: letters, digits and `-`, `_`, `.`, `~`. RFC 8187's
/// `attr-char` takes a few more, which some readers take for the end of the value.
const ATTR_CHAR: &percent_encoding::AsciiSet = &percent_encoding::NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'~');

#[cfg(test)]
mod tests {
    use unicode_normalization::UnicodeNormalization as _;

    use super::*;

    fn attachment(sent: &str) -> String {
        let name = CleanFilename::parse(sent).expect("a name");
        let (header, value) =
            content_disposition(Disposition::Attachment, &name).expect("a header");
        assert_eq!(header, CONTENT_DISPOSITION);
        value.to_str().expect("ASCII").to_owned()
    }

    /// The names macOS sends decomposed (NFD), and a device's name, come out as one name
    /// Windows takes, in both parameters.
    #[test]
    fn a_download_is_offered_under_the_name_every_system_takes() {
        for (sent, expected) in [
            (
                "한글 보고서: 2026?.pdf",
                "attachment; filename=\"_ __ 2026_.pdf\"; \
                 filename*=UTF-8''%ED%95%9C%EA%B8%80%20%EB%B3%B4%EA%B3%A0%EC%84%9C_%202026_.pdf",
            ),
            (
                "이력서_최종(1).hwp",
                "attachment; filename=\"___(1).hwp\"; \
                 filename*=UTF-8''%EC%9D%B4%EB%A0%A5%EC%84%9C_%EC%B5%9C%EC%A2%85%281%29.hwp",
            ),
            (
                "NUL.pdf",
                "attachment; filename=\"_NUL.pdf\"; filename*=UTF-8''_NUL.pdf",
            ),
        ] {
            let decomposed: String = sent.nfd().collect();
            assert_eq!(attachment(&decomposed), expected, "{sent}");
            assert_eq!(attachment(sent), expected, "{sent}, composed");
        }
        let calendar = CleanFilename::parse("fvoci.ics").expect("a name");
        let (_, inline) = content_disposition(Disposition::Inline, &calendar).expect("a header");
        assert_eq!(
            inline,
            "inline; filename=\"fvoci.ics\"; filename*=UTF-8''fvoci.ics"
        );
    }

    /// Nothing of a name ends the header, a parameter of it or its quotes.
    #[test]
    fn a_name_cannot_write_another_parameter() {
        let hostile = attachment("a\"; filename*=UTF-8''evil.sh; x=\"y");
        assert!(
            hostile
                .bytes()
                .all(|byte| byte.is_ascii_graphic() || byte == b' '),
            "{hostile}"
        );
        assert_eq!(hostile.matches('"').count(), 2, "{hostile}");
        assert_eq!(hostile.matches("filename*=").count(), 1, "{hostile}");
        assert_eq!(
            hostile,
            "attachment; filename=\"a_; filename_=UTF-8''evil.sh; x=_y\"; \
             filename*=UTF-8''a_%3B%20filename_%3DUTF-8%27%27evil.sh%3B%20x%3D_y"
        );
        assert_eq!(
            attachment("a:b=c@d;e'f*g%h#~.png"),
            "attachment; filename=\"a_b=c@d;e'f_g%h#~.png\"; \
             filename*=UTF-8''a_b%3Dc%40d%3Be%27f_g%25h%23~.png",
        );
    }

    /// The longest name is a header a proxy passes on.
    #[test]
    fn the_longest_name_is_a_short_header() {
        let longest = format!("{}.pdf", "가".repeat(200));
        let value = attachment(&longest);
        assert!(value.len() < 1200, "{}", value.len());
    }
}
