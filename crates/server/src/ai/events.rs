//! The stream of the Anthropic Messages API, read: its bytes split into server-sent
//! events as they come, and each event made what the assistant needs of it. Nothing of
//! an event is kept but its text and the counts; an error is kept by its type alone.

use serde_json::Value;

use super::sse::{FrameSplitter, Malformed, error_kind};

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
    /// The model declined, and another answers in the same call: the model that answers
    /// from here on.
    Fallback {
        /// The model that took over, as the API names it.
        model: Option<String>,
    },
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

/// Splits the bytes of an Anthropic stream into its events.
#[derive(Debug, Default)]
pub(crate) struct Splitter {
    frames: FrameSplitter,
}

impl Splitter {
    /// Takes the next bytes of the stream, and gives the events they complete.
    ///
    /// # Errors
    ///
    /// Returns [`Malformed`] if an event is longer than `MOST_PENDING`, is not UTF-8,
    /// or carries data that is not JSON.
    pub(crate) fn push(&mut self, chunk: &[u8]) -> Result<Vec<StreamEvent>, Malformed> {
        let payloads = self.frames.push(chunk)?;
        let mut events = Vec::with_capacity(payloads.len());
        for data in payloads {
            let value: Value = serde_json::from_str(&data).map_err(|_| Malformed)?;
            if let Some(event) = read(&value) {
                events.push(event);
            }
        }
        Ok(events)
    }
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
        "content_block_start" if text_at("/content_block/type") == Some("fallback") => {
            Some(StreamEvent::Fallback {
                model: text_at("/content_block/to/model").map(str::to_owned),
            })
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

#[cfg(test)]
mod tests {
    use super::super::sse::MOST_PENDING;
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
    fn a_lone_cr_ends_a_line_and_a_cr_lf_split_across_chunks_ends_one() {
        let mut splitter = Splitter::default();
        assert_eq!(
            splitter.push(b"event: ping\rdata: {\"type\":\"ping\"}\r\r"),
            Ok(vec![StreamEvent::Ping])
        );
        let mut splitter = Splitter::default();
        assert_eq!(splitter.push(b"event: ping\r"), Ok(Vec::new()));
        assert!(
            splitter.frames.after_cr(),
            "an immediately following LF is skipped"
        );
        assert_eq!(
            splitter.frames.pending(),
            b"event: ping\n",
            "the CR ends the line at once"
        );
        assert_eq!(splitter.push(b"\n"), Ok(Vec::new()));
        assert_eq!(
            splitter.frames.pending(),
            b"event: ping\n",
            "one line ending, not two"
        );
        assert_eq!(
            splitter.push(b"data: {\"type\":\"ping\"}\r\n\r\n"),
            Ok(vec![StreamEvent::Ping])
        );
    }

    #[test]
    fn a_cr_only_stream_ends_at_message_stop_without_trailing_bytes() {
        let cr_stream = STREAM.replace("\r\n", "\r").replace('\n', "\r");
        assert!(
            cr_stream.ends_with("data: {\"type\":\"message_stop\"}\r\r"),
            "{cr_stream:?}"
        );
        let mut splitter = Splitter::default();
        assert_eq!(splitter.push(cr_stream.as_bytes()), Ok(expected()));
        assert_eq!(splitter.frames.pending(), b"", "no trailing bytes left");

        let mut splitter = Splitter::default();
        let mut events = Vec::new();
        for byte in cr_stream.as_bytes() {
            events.extend(splitter.push(std::slice::from_ref(byte)).expect("events"));
        }
        assert_eq!(events, expected());
        assert_eq!(events.last(), Some(&StreamEvent::Stopped));

        let mut splitter = Splitter::default();
        assert_eq!(splitter.push(b"event: message_stop\r"), Ok(Vec::new()));
        assert_eq!(
            splitter.push(b"\ndata: {\"type\":\"message_stop\"}\r"),
            Ok(Vec::new())
        );
        assert_eq!(splitter.push(b"\n\r"), Ok(vec![StreamEvent::Stopped]));
        assert_eq!(splitter.push(b"\n"), Ok(Vec::new()));
        assert_eq!(
            splitter.frames.pending(),
            b"",
            "split CR LF leaves nothing buffered"
        );
    }

    #[test]
    fn a_frame_is_held_to_the_limit_whole_or_still_coming() {
        let mut frame = vec![b'x'; MOST_PENDING + 1];
        frame.extend_from_slice(b"\n\n");
        let mut splitter = Splitter::default();
        assert_eq!(splitter.push(&frame), Err(Malformed));
        let frame = b"data: {\"type\":\"ping\"}\n\n";
        let count = MOST_PENDING / frame.len() + 2;
        let mut splitter = Splitter::default();
        let chunk = frame.repeat(count);
        assert!(chunk.len() > MOST_PENDING, "the chunk passes the limit");
        assert_eq!(splitter.push(&chunk), Ok(vec![StreamEvent::Ping; count]));
    }

    #[test]
    fn a_block_that_falls_back_names_the_model_that_answers_from_there() {
        let mut splitter = Splitter::default();
        let fallback = b"event: content_block_start\n\
            data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":\
            {\"type\":\"fallback\",\"from\":{\"model\":\"claude-opus-5-5\"},\
            \"to\":{\"model\":\"claude-fable-5-1\"}}}\n\n";
        assert_eq!(
            splitter.push(fallback),
            Ok(vec![StreamEvent::Fallback {
                model: Some("claude-fable-5-1".to_owned()),
            }])
        );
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
