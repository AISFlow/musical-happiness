//! The stream of the Anthropic Messages API, read: its bytes split into server-sent
//! events as they come, and each event made what the assistant needs of it. Nothing of
//! an event is kept but its text and the counts; an error is kept by its type alone.

use serde_json::Value;

/// The most bytes of one event held while it is incomplete: an event of the stream is
/// a few hundred bytes.
const MOST_PENDING: usize = 1024 * 1024;

/// The longest name of an error's type that is kept: Anthropic's are a few words.
const MOST_ERROR_KIND: usize = 64;

/// An event of the stream, as the assistant reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum StreamEvent {
    /// The message began: the model that answers it, and the tokens of what was sent.
    Started {
        /// The model as the API names it.
        model: Option<String>,
        /// The tokens of the input.
        input_tokens: Option<u64>,
    },
    /// Text of the answer, following what came before.
    Text(String),
    /// The API is still there: it sends one every few seconds while nothing else comes.
    Ping,
    /// The answer ended, or will: why, and its tokens so far.
    Delta {
        /// `end_turn`, `max_tokens`, `refusal`, …
        stop_reason: Option<String>,
        /// The tokens of the answer.
        output_tokens: Option<u64>,
    },
    /// The message is over.
    Stopped,
    /// The API failed while it streamed: the type of its error alone.
    Failed(String),
}

/// The stream's bytes were not events: too long, not text, or not JSON.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the stream of the provider is malformed")]
pub(crate) struct Malformed;

/// Splits the bytes of a stream into its events. A chunk may end inside an event, or
/// inside a character: what is not a whole event yet is held for the next one.
#[derive(Debug, Default)]
pub(crate) struct Splitter {
    pending: Vec<u8>,
}

impl Splitter {
    /// Takes the next bytes of the stream, and gives the events they complete.
    ///
    /// # Errors
    ///
    /// Returns [`Malformed`] if an event is longer than [`MOST_PENDING`], is not UTF-8,
    /// or carries data that is not JSON.
    pub(crate) fn push(&mut self, chunk: &[u8]) -> Result<Vec<StreamEvent>, Malformed> {
        // A line may end in CR LF; the CR is dropped so that one LF ends a line.
        self.pending
            .extend(chunk.iter().copied().filter(|byte| *byte != b'\r'));
        let mut events = Vec::new();
        while let Some(end) = self.pending.windows(2).position(|pair| pair == b"\n\n") {
            let block: Vec<u8> = self.pending.drain(..end + 2).collect();
            let text = std::str::from_utf8(&block[..end]).map_err(|_| Malformed)?;
            if let Some(event) = event_of(text)? {
                events.push(event);
            }
        }
        if self.pending.len() > MOST_PENDING {
            return Err(Malformed);
        }
        Ok(events)
    }
}

/// The event of one block of `field: value` lines; `None` for one the assistant does
/// not need (the start and end of a content block, thinking, a comment).
fn event_of(block: &str) -> Result<Option<StreamEvent>, Malformed> {
    let mut data = String::new();
    for line in block.lines() {
        if let Some(value) = line.strip_prefix("data:") {
            if !data.is_empty() {
                data.push('\n');
            }
            data.push_str(value.strip_prefix(' ').unwrap_or(value));
        }
    }
    if data.is_empty() {
        return Ok(None);
    }
    let value: Value = serde_json::from_str(&data).map_err(|_| Malformed)?;
    Ok(read(&value))
}

/// What an event's data says, by its `type`.
fn read(value: &Value) -> Option<StreamEvent> {
    let text_at = |pointer: &str| value.pointer(pointer).and_then(Value::as_str);
    let count_at = |pointer: &str| value.pointer(pointer).and_then(Value::as_u64);
    match text_at("/type")? {
        "message_start" => Some(StreamEvent::Started {
            model: text_at("/message/model").map(str::to_owned),
            input_tokens: count_at("/message/usage/input_tokens"),
        }),
        "content_block_delta" if text_at("/delta/type") == Some("text_delta") => {
            Some(StreamEvent::Text(text_at("/delta/text")?.to_owned()))
        }
        "message_delta" => Some(StreamEvent::Delta {
            stop_reason: text_at("/delta/stop_reason").map(str::to_owned),
            output_tokens: count_at("/usage/output_tokens"),
        }),
        "message_stop" => Some(StreamEvent::Stopped),
        "ping" => Some(StreamEvent::Ping),
        "error" => Some(StreamEvent::Failed(error_kind(text_at("/error/type")))),
        _ => None,
    }
}

/// The type of an error, if it is a name: never more of the provider's text.
pub(crate) fn error_kind(kind: Option<&str>) -> String {
    kind.filter(|kind| {
        !kind.is_empty()
            && kind.len() <= MOST_ERROR_KIND
            && kind.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    })
    .unwrap_or("unknown")
    .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    const STREAM: &str = concat!(
        "event: message_start\n",
        "data: {\"type\":\"message_start\",\"message\":{\"model\":\"claude-opus-5-5\",",
        "\"usage\":{\"input_tokens\":42}}}\n\n",
        "event: content_block_start\n",
        "data: {\"type\":\"content_block_start\",\"index\":0,",
        "\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\n",
        "event: ping\ndata: {\"type\":\"ping\"}\n\n",
        "event: content_block_delta\n",
        "data: {\"type\":\"content_block_delta\",\"index\":0,",
        "\"delta\":{\"type\":\"text_delta\",\"text\":\"요약: \"}}\n\n",
        "event: content_block_delta\r\n",
        "data: {\"type\":\"content_block_delta\",\"index\":0,",
        "\"delta\":{\"type\":\"text_delta\",\"text\":\"done\"}}\r\n\r\n",
        "event: message_delta\n",
        "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"},",
        "\"usage\":{\"output_tokens\":7}}\n\n",
        "event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n",
    );

    fn expected() -> Vec<StreamEvent> {
        vec![
            StreamEvent::Started {
                model: Some("claude-opus-5-5".to_owned()),
                input_tokens: Some(42),
            },
            StreamEvent::Ping,
            StreamEvent::Text("요약: ".to_owned()),
            StreamEvent::Text("done".to_owned()),
            StreamEvent::Delta {
                stop_reason: Some("end_turn".to_owned()),
                output_tokens: Some(7),
            },
            StreamEvent::Stopped,
        ]
    }

    #[test]
    fn a_stream_read_whole_gives_its_events() {
        let mut splitter = Splitter::default();
        assert_eq!(splitter.push(STREAM.as_bytes()), Ok(expected()));
    }

    #[test]
    fn a_stream_read_a_byte_at_a_time_gives_the_same_even_inside_a_character() {
        let mut splitter = Splitter::default();
        let mut events = Vec::new();
        for byte in STREAM.as_bytes() {
            events.extend(splitter.push(std::slice::from_ref(byte)).expect("events"));
        }
        assert_eq!(events, expected());
    }

    #[test]
    fn an_error_is_kept_by_its_type_and_what_is_no_event_is_refused() {
        let mut splitter = Splitter::default();
        let failed = splitter.push(
            b"event: error\ndata: {\"type\":\"error\",\"error\":{\"type\":\"overloaded_error\",\
              \"message\":\"secret words of the provider\"}}\n\n",
        );
        assert_eq!(
            failed,
            Ok(vec![StreamEvent::Failed("overloaded_error".to_owned())])
        );
        assert_eq!(error_kind(Some("a kind with spaces")), "unknown");
        assert_eq!(splitter.push(b"data: not json\n\n"), Err(Malformed));
        let mut splitter = Splitter::default();
        assert_eq!(splitter.push(b"data: \xff\xfe\n\n"), Err(Malformed));
        let mut splitter = Splitter::default();
        let endless = vec![b'x'; MOST_PENDING + 1];
        assert_eq!(splitter.push(&endless), Err(Malformed));
    }
}
