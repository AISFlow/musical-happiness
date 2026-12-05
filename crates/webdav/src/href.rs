//! `<D:href>` values: absolute paths, percent-encoded per RFC 3986.

use std::fmt;

use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};

/// What is percent-encoded in a segment: everything but RFC 3986's unreserved
/// characters, so `/`, `%`, `?`, `#`, `;` and every byte of a non-ASCII character are.
const SEGMENT: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

/// The path of a resource as WebDAV writes it in `<D:href>` (RFC 4918 §8.3): absolute,
/// each segment percent-encoded, and a collection's ending in `/`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Href(String);

/// A segment that is no name: it would read back as another path.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum HrefError {
    /// An empty segment, or `.` or `..`, which RFC 3986 §5.2.4 removes.
    #[error("a path segment is empty or a dot segment")]
    DotOrEmptySegment,
    /// A resource with no segment: the root is a collection.
    #[error("a resource that is not a collection has no name")]
    UnnamedResource,
}

impl Href {
    /// The href of the collection whose path is `segments`, from the root; `/` for none.
    ///
    /// # Errors
    ///
    /// [`HrefError::DotOrEmptySegment`] for a segment that is empty, `.` or `..`.
    pub fn collection<S: AsRef<str>>(
        segments: impl IntoIterator<Item = S>,
    ) -> Result<Href, HrefError> {
        let mut path = Href::encode(segments)?;
        path.push('/');
        Ok(Href(path))
    }

    /// The href of the resource whose path is `segments`, from the root.
    ///
    /// # Errors
    ///
    /// [`HrefError::DotOrEmptySegment`] as for [`collection`](Self::collection), and
    /// [`HrefError::UnnamedResource`] for no segment at all.
    pub fn resource<S: AsRef<str>>(
        segments: impl IntoIterator<Item = S>,
    ) -> Result<Href, HrefError> {
        let path = Href::encode(segments)?;
        if path.is_empty() {
            return Err(HrefError::UnnamedResource);
        }
        Ok(Href(path))
    }

    /// `/` and each segment, encoded. The segments are names the server has made
    /// clean already (NFC among the rest); this only writes them.
    fn encode<S: AsRef<str>>(segments: impl IntoIterator<Item = S>) -> Result<String, HrefError> {
        let mut path = String::new();
        for segment in segments {
            let segment = segment.as_ref();
            if matches!(segment, "" | "." | "..") {
                return Err(HrefError::DotOrEmptySegment);
            }
            path.push('/');
            path.extend(utf8_percent_encode(segment, SEGMENT));
        }
        Ok(path)
    }

    /// The path as written.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for Href {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use percent_encoding::percent_decode_str;

    use super::*;

    #[test]
    fn segments_are_encoded_outside_the_unreserved_characters() {
        let href = Href::resource(["dav", "한글 보고서 2026.pdf"]).expect("names");
        assert_eq!(
            href.as_str(),
            "/dav/%ED%95%9C%EA%B8%80%20%EB%B3%B4%EA%B3%A0%EC%84%9C%202026.pdf"
        );
        let href = Href::collection(["a%b", "c/d", "e?f#g", "x;y=z&w", "A-Z_a.z~"]).expect("names");
        assert_eq!(
            href.as_str(),
            "/a%25b/c%2Fd/e%3Ff%23g/x%3By%3Dz%26w/A-Z_a.z~/"
        );
    }

    #[test]
    fn each_segment_decodes_back_to_its_name() {
        let names = ["a b", "50% off", "ü", "😀.txt", "..x", "<&>\"'"];
        let href = Href::resource(names).expect("names");
        let decoded: Vec<String> = href
            .as_str()
            .split('/')
            .skip(1)
            .map(|segment| {
                percent_decode_str(segment)
                    .decode_utf8()
                    .expect("UTF-8")
                    .into_owned()
            })
            .collect();
        assert_eq!(decoded, names);
    }

    #[test]
    fn the_root_is_a_collection_and_dot_segments_are_no_names() {
        assert_eq!(
            Href::collection::<&str>([]).expect("the root").as_str(),
            "/"
        );
        assert_eq!(Href::resource::<&str>([]), Err(HrefError::UnnamedResource));
        for segment in ["", ".", ".."] {
            assert_eq!(
                Href::collection(["a", segment]),
                Err(HrefError::DotOrEmptySegment),
                "{segment:?}"
            );
        }
    }
}
