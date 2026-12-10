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
        let (consumed, parsed) = extract_frames(&self.pending, &mut payloads);
        if consumed > 0 {
            self.pending.drain(..consumed);
        }
        parsed?;
        if self.pending.len() > MOST_PENDING {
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

/// Parses every complete frame in `pending`, returning bytes consumed and any error.
fn extract_frames(pending: &[u8], payloads: &mut Vec<String>) -> (usize, Result<(), Malformed>) {
    let mut consumed = 0;
    while let Some(end) = pending[consumed..]
        .windows(2)
        .position(|pair| pair == b"\n\n")
    {
        if end > MOST_PENDING {
            return (consumed, Err(Malformed));
        }
        let frame = &pending[consumed..consumed + end];
        consumed += end + 2;
        let Ok(text) = std::str::from_utf8(frame) else {
            return (consumed, Err(Malformed));
        };
        if let Some(data) = data_of(text) {
            payloads.push(data);
        }
    }
    (consumed, Ok(()))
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
