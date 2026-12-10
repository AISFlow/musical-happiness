//! The text of what a page or a feed sent: its bytes in the encoding it names, as a
//! browser finds it. A byte order mark first, then the `charset` of `Content-Type`, then
//! what the first kilobytes say (`<meta charset>`, `<meta http-equiv>`, the XML
//! declaration's `encoding`), and UTF-8 if nothing does. A label of UTF-16 found in the
//! bytes is read as UTF-8, as the browsers read it: bytes that could say so in ASCII are
//! not UTF-16. Bytes that are not of the encoding become U+FFFD.

use encoding_rs::{Encoding, UTF_8};

/// How many bytes are looked through for a label.
const PRESCAN: usize = 2048;

/// The text of `body`, sent with `content_type`.
pub(in crate::app) fn decode(body: &[u8], content_type: &str) -> String {
    let encoding = Encoding::for_bom(body)
        .map(|(encoding, _)| encoding)
        .or_else(|| {
            label_in_type(content_type).and_then(|label| Encoding::for_label(label.as_bytes()))
        })
        .or_else(|| {
            label_in_bytes(&body[..body.len().min(PRESCAN)])
                .and_then(|label| Encoding::for_label(label.as_bytes()))
                .map(Encoding::output_encoding)
                .map(|encoding| if is_utf16(encoding) { UTF_8 } else { encoding })
        })
        .unwrap_or(UTF_8);
    let (text, _, _) = encoding.decode(body);
    text.into_owned()
}

fn is_utf16(encoding: &'static Encoding) -> bool {
    encoding == encoding_rs::UTF_16LE || encoding == encoding_rs::UTF_16BE
}

/// The `charset` parameter of a `Content-Type`.
fn label_in_type(content_type: &str) -> Option<String> {
    content_type.split(';').skip(1).find_map(|parameter| {
        let (name, value) = parameter.split_once('=')?;
        name.trim()
            .eq_ignore_ascii_case("charset")
            .then(|| value.trim().trim_matches(['"', '\'']).to_owned())
            .filter(|label| !label.is_empty())
    })
}

/// The label the first bytes of a document give: an XML declaration's `encoding=` first
/// when the document starts with `<?xml`, otherwise the earliest `charset=` or `encoding=`.
fn label_in_bytes(head: &[u8]) -> Option<String> {
    let head: Vec<u8> = head.iter().map(u8::to_ascii_lowercase).collect();
    let trimmed = trim_ascii_start(&head);
    if trimmed.starts_with(b"<?xml")
        && let Some(end) = trimmed.windows(2).position(|window| window == b"?>")
        && let Some((_, label)) = find_label(&trimmed[..end], b"encoding=")
    {
        return Some(label);
    }
    [b"charset=".as_slice(), b"encoding=".as_slice()]
        .into_iter()
        .filter_map(|key| find_label(&head, key))
        .min_by_key(|(pos, _)| *pos)
        .map(|(_, label)| label)
}

fn trim_ascii_start(bytes: &[u8]) -> &[u8] {
    let start = bytes
        .iter()
        .position(|byte| !byte.is_ascii_whitespace())
        .unwrap_or(bytes.len());
    &bytes[start..]
}

fn find_label(haystack: &[u8], key: &[u8]) -> Option<(usize, String)> {
    let mut offset = 0;
    while let Some(rel) = haystack[offset..]
        .windows(key.len())
        .position(|window| window == key)
    {
        let at = offset + rel;
        let rest = &haystack[at + key.len()..];
        let rest = rest
            .strip_prefix(b"\"")
            .or_else(|| rest.strip_prefix(b"'"))
            .unwrap_or(rest);
        let label: String = rest
            .iter()
            .take_while(|byte| {
                byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b':' | b'.')
            })
            .map(|&byte| char::from(byte))
            .collect();
        if !label.is_empty() {
            return Some((at, label));
        }
        offset = at + key.len();
    }
    None
}

#[cfg(test)]
mod tests {
    use super::decode;

    #[test]
    fn the_encoding_is_found_where_a_browser_finds_it() {
        let (euc_kr, _, _) = encoding_rs::EUC_KR.encode("한글 기사");
        assert_eq!(
            decode(&euc_kr, "text/html; charset=EUC-KR"),
            "한글 기사",
            "by the header"
        );
        let mut page = b"<html><head><meta charset=\"euc-kr\"></head><body>".to_vec();
        page.extend_from_slice(&euc_kr);
        assert!(
            decode(&page, "text/html").ends_with("한글 기사"),
            "by the meta"
        );
        let mut feed = b"<?xml version='1.0' encoding='EUC-KR'?><rss>".to_vec();
        feed.extend_from_slice(&euc_kr);
        assert!(
            decode(&feed, "application/xml").ends_with("한글 기사"),
            "by the declaration"
        );
        let mut xml_with_later_charset =
            b"<?xml version=\"1.0\" encoding=\"EUC-KR\"?><rss><item><link>https://x.example/?charset=utf-8</link><title>"
                .to_vec();
        xml_with_later_charset.extend_from_slice(&euc_kr);
        xml_with_later_charset.extend_from_slice(b"</title></item></rss>");
        assert!(
            decode(&xml_with_later_charset, "application/xml").contains("한글 기사"),
            "XML declaration encoding takes priority over a later charset= in the body"
        );
        let mut marked = vec![0xEF, 0xBB, 0xBF];
        marked.extend_from_slice("한글".as_bytes());
        assert_eq!(
            decode(&marked, "text/html; charset=EUC-KR"),
            "한글",
            "the mark first"
        );
        assert_eq!(decode("ok".as_bytes(), ""), "ok", "UTF-8 by default");
        let said = b"<meta charset=utf-16><p>plain";
        assert!(
            decode(said, "").ends_with("plain"),
            "UTF-16 said in ASCII is UTF-8"
        );
        assert_eq!(
            decode(&[0xFF, b'a'], "text/plain; charset=utf-8"),
            "\u{FFFD}a"
        );
    }
}
