//! Server-sent events framing shared by the Anthropic and OpenAI-compatible wire
//! clients: normalizes CR, LF, and CRLF line endings across chunk boundaries, splits on
//! blank lines, bounds each frame to [`MOST_PENDING`] bytes, and extracts `data:` fields.

/// The most bytes of one event held while it is incomplete: an event of the stream is
/// a few hundred bytes.
pub(crate) const MOST_PENDING: usize = 1024 * 1024;

/// The longest name of an error's type that is kept: provider error types are a few words.
pub(crate) const MOST_ERROR_KIND: usize = 64;

/// The stream's bytes were not valid SSE frames: too long, not UTF-8, or malformed data.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the stream of the provider is malformed")]
pub(crate) struct Malformed;

/// Splits the bytes of an SSE stream into `data:` payloads. A chunk may end inside a
/// frame, a CRLF pair, or a multi-byte UTF-8 character: what is not a whole frame yet is
/// held for the next chunk.
#[derive(Debug, Default)]
pub(crate) struct FrameSplitter {
    pending: Vec<u8>,
    /// Number of bytes already scanned for `\n\n` in `pending`, so each chunk only
    /// overlaps by one boundary byte (linear time across fragmented chunks).
    scanned: usize,
    /// The byte before was a CR, already pushed as an LF: one immediately following LF
    /// is the second half of a CR LF and is skipped.
    after_cr: bool,
}

impl FrameSplitter {
    /// Feeds `chunk` and returns the `data:` payload of each completed frame (frames
    /// without `data:` lines, such as comments, are skipped).
    ///
    /// # Errors
    ///
    /// Returns [`Malformed`] if a frame exceeds [`MOST_PENDING`] bytes or is not UTF-8.
    pub(crate) fn push(&mut self, chunk: &[u8]) -> Result<Vec<String>, Malformed> {
        for &byte in chunk {
            if std::mem::take(&mut self.after_cr) && byte == b'\n' {
                continue;
            }
            if byte == b'\r' {
                self.after_cr = true;
                self.pending.push(b'\n');
            } else {
                self.pending.push(byte);
            }
        }
        let mut payloads = Vec::new();
        let (consumed, next_scan, parsed) =
            extract_frames(&self.pending, self.scanned, &mut payloads);
        if consumed > 0 {
            self.pending.drain(..consumed);
        }
        self.scanned = next_scan.saturating_sub(consumed);
        parsed?;
        // A single trailing `\n` in an incomplete buffer may be the first byte of the
        // frame-terminating `\n\n` delimiter split across chunks; bound the frame body.
        let content_len = self
            .pending
            .len()
            .saturating_sub(usize::from(self.pending.ends_with(b"\n")));
        if content_len > MOST_PENDING {
            return Err(Malformed);
        }
        Ok(payloads)
    }

    #[cfg(test)]
    pub(crate) fn pending(&self) -> &[u8] {
        &self.pending
    }

    #[cfg(test)]
    pub(crate) fn after_cr(&self) -> bool {
        self.after_cr
    }
}

/// Parses every complete frame in `pending` starting the delimiter search from
/// `start_scan` (overlapping by one byte so split `\n\n` delimiters are found in O(N)).
fn extract_frames(
    pending: &[u8],
    start_scan: usize,
    payloads: &mut Vec<String>,
) -> (usize, usize, Result<(), Malformed>) {
    let mut consumed = 0;
    let mut scan = start_scan.saturating_sub(1).min(pending.len());
    while let Some(rel) = pending[scan..].windows(2).position(|pair| pair == b"\n\n") {
        let end = (scan + rel) - consumed;
        if end > MOST_PENDING {
            return (consumed, scan + rel, Err(Malformed));
        }
        let frame = &pending[consumed..consumed + end];
        consumed += end + 2;
        scan = consumed;
        let Ok(text) = std::str::from_utf8(frame) else {
            return (consumed, scan, Err(Malformed));
        };
        if let Some(data) = data_of(text) {
            payloads.push(data);
        }
    }
    (consumed, pending.len(), Ok(()))
}

/// Joins all `data:` lines of one SSE block; `None` if the block has no `data:` line.
fn data_of(block: &str) -> Option<String> {
    let mut data = String::new();
    let mut has_data = false;
    for line in block.lines() {
        if let Some(value) = line.strip_prefix("data:") {
            if has_data {
                data.push('\n');
            }
            has_data = true;
            data.push_str(value.strip_prefix(' ').unwrap_or(value));
        }
    }
    if !has_data || data.is_empty() {
        return None;
    }
    Some(data)
}

/// Sanitizes an error type/code reported by a provider so only a short identifier is
/// logged, never free-form provider text.
pub(crate) fn error_kind(kind: Option<&str>) -> String {
    kind.filter(|kind| {
        !kind.is_empty()
            && kind.len() <= MOST_ERROR_KIND
            && kind
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
    })
    .unwrap_or("unknown")
    .to_owned()
}

#[cfg(test)]
mod tests {
    use super::{FrameSplitter, MOST_ERROR_KIND, MOST_PENDING, Malformed, error_kind};

    /// A provider's error kind is logged when it is a short identifier of at most 64
    /// bytes; a longer one is logged as `unknown`, never cut to a prefix.
    #[test]
    fn an_error_kind_past_the_most_logged_is_unknown() {
        let most = "k".repeat(MOST_ERROR_KIND);
        assert_eq!(error_kind(Some(&most)), most);
        assert_eq!(error_kind(Some(&format!("{most}k"))), "unknown");
    }

    #[test]
    fn max_size_frame_matches_when_delimiter_is_joined_or_split_for_lf_and_crlf() {
        let prefix = b"data: ";
        let payload_len = MOST_PENDING - prefix.len();
        let expected = "a".repeat(payload_len);
        let mut frame = Vec::with_capacity(MOST_PENDING);
        frame.extend_from_slice(prefix);
        frame.extend(std::iter::repeat_n(b'a', payload_len));

        // 1. Joined LF delimiter.
        let mut joined_lf = FrameSplitter::default();
        let mut bytes = frame.clone();
        bytes.extend_from_slice(b"\n\n");
        assert_eq!(joined_lf.push(&bytes), Ok(vec![expected.clone()]));

        // 2. Split LF delimiter (first LF arrives with the max-size frame).
        let mut split_lf = FrameSplitter::default();
        let mut part1 = frame.clone();
        part1.push(b'\n');
        assert_eq!(split_lf.push(&part1), Ok(Vec::new()));
        assert_eq!(split_lf.push(b"\n"), Ok(vec![expected.clone()]));

        // 3. Joined CRLF delimiter.
        let mut joined_crlf = FrameSplitter::default();
        let mut crlf = frame.clone();
        crlf.extend_from_slice(b"\r\n\r\n");
        assert_eq!(joined_crlf.push(&crlf), Ok(vec![expected.clone()]));

        // 4. Split CRLF delimiter across chunk boundaries.
        let mut split_crlf = FrameSplitter::default();
        let mut crlf_part1 = frame.clone();
        crlf_part1.push(b'\r');
        assert_eq!(split_crlf.push(&crlf_part1), Ok(Vec::new()));
        assert_eq!(split_crlf.push(b"\n\r"), Ok(vec![expected]));
        assert_eq!(split_crlf.push(b"\n"), Ok(Vec::new()));

        // 5. Frame body strictly over MOST_PENDING is still refused.
        let mut over = FrameSplitter::default();
        let mut too_big = frame;
        too_big.push(b'b');
        assert_eq!(over.push(&too_big), Err(Malformed));
    }

    #[test]
    fn frames_fed_a_byte_at_a_time_match_frames_fed_whole() {
        let stream: &[u8] = b": comment\n\ndata: one\n\ndata: two\r\ndata: lines\r\n\r\n\
                              event: x\rdata: three\r\r\n\ndata: four\n\n";
        let whole = FrameSplitter::default().push(stream).expect("whole");
        assert_eq!(whole, ["one", "two\nlines", "three", "four"]);
        let mut splitter = FrameSplitter::default();
        let mut bytewise = Vec::new();
        for byte in stream {
            bytewise.extend(splitter.push(std::slice::from_ref(byte)).expect("byte"));
        }
        assert_eq!(bytewise, whole);
        assert!(splitter.pending().is_empty(), "{:?}", splitter.pending());
    }
}
