//! The bytes of a request and of its answer: a tag, then the members in their order.

use super::{Answer, Limits, Malformed, Refusal, Refused, Request, Response, Share, Source};

impl Request {
    /// The bytes of the request.
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Writer::default();
        match self {
            Self::Configure(limits) => {
                out.tag(1);
                for number in [
                    limits.update_bytes,
                    limits.state_bytes,
                    limits.body_bytes,
                    limits.documents,
                    limits.held_bytes,
                ] {
                    out.number(number);
                }
            }
            Self::Open { doc, source, share } => {
                out.tag(2).number(*doc);
                match source {
                    Source::State(state) => out.tag(0).bytes(state),
                    Source::Body(body) => out.tag(1).optional(body.as_deref()),
                };
                out.tag(match share {
                    Share::Kept => 0,
                    Share::Aside => 1,
                });
            }
            Self::Take { doc, update } => {
                out.tag(3).number(*doc).bytes(update);
            }
            Self::Retake { doc, update } => {
                out.tag(10).number(*doc).bytes(update);
            }
            Self::Append { doc, nodes } => {
                out.tag(12).number(*doc).bytes(nodes);
            }
            Self::StateVector(doc) => {
                out.tag(4).number(*doc);
            }
            Self::Diff { doc, state_vector } => {
                out.tag(5).number(*doc).bytes(state_vector);
            }
            Self::State(doc) => {
                out.tag(6).number(*doc);
            }
            Self::Body(doc) => {
                out.tag(7).number(*doc);
            }
            Self::Close(doc) => {
                out.tag(8).number(*doc);
            }
            #[cfg(feature = "test-util")]
            Self::FailNextSettle(doc) => {
                out.tag(11).number(*doc);
            }
        }
        out.0
    }

    /// Reads a request.
    ///
    /// # Errors
    ///
    /// Returns [`Malformed`] for bytes that are no request.
    pub fn decode(bytes: &[u8]) -> Result<Self, Malformed> {
        let mut input = Reader::new(bytes, "request");
        let request = match input.tag()? {
            1 => Self::Configure(Limits {
                update_bytes: input.number()?,
                state_bytes: input.number()?,
                body_bytes: input.number()?,
                documents: input.number()?,
                held_bytes: input.number()?,
            }),
            2 => {
                let doc = input.number()?;
                let source = match input.tag()? {
                    0 => Source::State(input.bytes()?),
                    1 => Source::Body(input.optional()?),
                    _ => return Err(input.malformed()),
                };
                let share = match input.tag()? {
                    0 => Share::Kept,
                    1 => Share::Aside,
                    _ => return Err(input.malformed()),
                };
                Self::Open { doc, source, share }
            }
            3 => Self::Take {
                doc: input.number()?,
                update: input.bytes()?,
            },
            10 => Self::Retake {
                doc: input.number()?,
                update: input.bytes()?,
            },
            12 => Self::Append {
                doc: input.number()?,
                nodes: input.bytes()?,
            },
            4 => Self::StateVector(input.number()?),
            5 => Self::Diff {
                doc: input.number()?,
                state_vector: input.bytes()?,
            },
            6 => Self::State(input.number()?),
            7 => Self::Body(input.number()?),
            8 => Self::Close(input.number()?),
            #[cfg(feature = "test-util")]
            11 => Self::FailNextSettle(input.number()?),
            _ => return Err(input.malformed()),
        };
        input.end()?;
        Ok(request)
    }
}

/// The tag of a refusal, after which come its reason and message.
const REFUSED: u8 = 0x7f;

impl Refusal {
    /// Every refusal, for the tests of its byte.
    #[cfg(test)]
    pub(super) const ALL: [Self; 13] = [
        Self::UpdateTooLarge,
        Self::Unreadable,
        Self::MissingChanges,
        Self::Unappliable,
        Self::DocumentTooLarge,
        Self::NoBody,
        Self::BodyTooLarge,
        Self::TooManyDocuments,
        Self::UnknownDocument,
        Self::OutOfOrder,
        Self::TooManySteps,
        Self::TableTooLarge,
        Self::Closed,
    ];

    /// The byte of the refusal in an answer.
    fn byte(self) -> u8 {
        match self {
            Self::UpdateTooLarge => 0,
            Self::Unreadable => 1,
            Self::MissingChanges => 2,
            Self::Unappliable => 3,
            Self::DocumentTooLarge => 4,
            Self::NoBody => 5,
            Self::BodyTooLarge => 6,
            Self::TooManyDocuments => 7,
            Self::UnknownDocument => 8,
            Self::OutOfOrder => 9,
            Self::TooManySteps => 10,
            Self::TableTooLarge => 11,
            Self::Closed => 12,
        }
    }

    /// The refusal of a byte in an answer.
    fn of_byte(byte: u8) -> Option<Self> {
        Some(match byte {
            0 => Self::UpdateTooLarge,
            1 => Self::Unreadable,
            2 => Self::MissingChanges,
            3 => Self::Unappliable,
            4 => Self::DocumentTooLarge,
            5 => Self::NoBody,
            6 => Self::BodyTooLarge,
            7 => Self::TooManyDocuments,
            8 => Self::UnknownDocument,
            9 => Self::OutOfOrder,
            10 => Self::TooManySteps,
            11 => Self::TableTooLarge,
            12 => Self::Closed,
            _ => return None,
        })
    }
}

/// The bytes of an answer.
#[must_use]
pub fn encode_response(response: &Response) -> Vec<u8> {
    let mut out = Writer::default();
    match response {
        Ok(Answer::Done) => {
            out.tag(1);
        }
        Ok(Answer::Opened {
            state,
            state_bytes,
            clients,
            changes,
            client_changes,
            steps_ahead,
        }) => {
            out.tag(2)
                .optional(state.as_deref())
                .number(*state_bytes)
                .number(*clients)
                .number(*changes)
                .number(*client_changes)
                .number(*steps_ahead);
        }
        Ok(Answer::Taken {
            repair,
            state_bytes,
            clients,
            changes,
            client_changes,
            steps_ahead,
            files,
            board_views,
            remake,
            fold,
        }) => {
            out.tag(3)
                .optional(repair.as_deref())
                .number(*state_bytes)
                .number(*clients)
                .number(*changes)
                .number(*client_changes)
                .number(*steps_ahead)
                .names(files)
                .number(*board_views)
                .tag(u8::from(*remake))
                .tag(u8::from(*fold));
        }
        Ok(Answer::Bytes(bytes)) => {
            out.tag(4).bytes(bytes);
        }
        Ok(Answer::Body(body)) => {
            out.tag(5).optional(body.as_deref());
        }
        Ok(Answer::Remake) => {
            out.tag(6);
        }
        Ok(Answer::Appended { update, taken }) => {
            out.tag(7)
                .bytes(update)
                .bytes(&encode_response(&Ok((**taken).clone())));
        }
        Err(refused) => {
            out.tag(REFUSED)
                .tag(refused.refusal.byte())
                .bytes(refused.message.as_bytes())
                .tag(u8::from(refused.rolled_back));
        }
    }
    out.0
}

/// Reads an answer.
///
/// # Errors
///
/// Returns [`Malformed`] for bytes that are no answer.
pub fn decode_response(bytes: &[u8]) -> Result<Response, Malformed> {
    let mut input = Reader::new(bytes, "answer");
    let response = match input.tag()? {
        1 => Ok(Answer::Done),
        2 => Ok(Answer::Opened {
            state: input.optional()?,
            state_bytes: input.number()?,
            clients: input.number()?,
            changes: input.number()?,
            client_changes: input.number()?,
            steps_ahead: input.number()?,
        }),
        3 => Ok(Answer::Taken {
            repair: input.optional()?,
            state_bytes: input.number()?,
            clients: input.number()?,
            changes: input.number()?,
            client_changes: input.number()?,
            steps_ahead: input.number()?,
            files: input.names()?,
            board_views: input.number()?,
            remake: input.flag()?,
            fold: input.flag()?,
        }),
        4 => Ok(Answer::Bytes(input.bytes()?)),
        5 => Ok(Answer::Body(input.optional()?)),
        6 => Ok(Answer::Remake),
        7 => {
            let update = input.bytes()?;
            match decode_response(&input.bytes()?)? {
                Ok(taken @ Answer::Taken { .. }) => Ok(Answer::Appended {
                    update,
                    taken: Box::new(taken),
                }),
                _ => return Err(input.malformed()),
            }
        }
        REFUSED => {
            let refusal = Refusal::of_byte(input.tag()?).ok_or_else(|| input.malformed())?;
            let message = String::from_utf8_lossy(&input.bytes()?).into_owned();
            let rolled_back = input.flag()?;
            Err(Refused {
                refusal,
                message,
                rolled_back,
            })
        }
        _ => return Err(input.malformed()),
    };
    input.end()?;
    Ok(response)
}

/// Writes the fields of a frame.
#[derive(Debug, Default)]
struct Writer(Vec<u8>);

impl Writer {
    fn tag(&mut self, tag: u8) -> &mut Self {
        self.0.push(tag);
        self
    }

    fn number(&mut self, number: u64) -> &mut Self {
        self.0.extend_from_slice(&number.to_le_bytes());
        self
    }

    fn bytes(&mut self, bytes: &[u8]) -> &mut Self {
        self.number(u64::try_from(bytes.len()).unwrap_or(u64::MAX));
        self.0.extend_from_slice(bytes);
        self
    }

    fn optional(&mut self, bytes: Option<&[u8]>) -> &mut Self {
        match bytes {
            None => self.tag(0),
            Some(bytes) => self.tag(1).bytes(bytes),
        }
    }

    fn names(&mut self, names: &[String]) -> &mut Self {
        self.number(u64::try_from(names.len()).unwrap_or(u64::MAX));
        for name in names {
            self.bytes(name.as_bytes());
        }
        self
    }
}

/// Reads the fields of a frame.
#[derive(Debug)]
struct Reader<'frame> {
    rest: &'frame [u8],
    what: &'static str,
}

impl<'frame> Reader<'frame> {
    fn new(bytes: &'frame [u8], what: &'static str) -> Self {
        Self { rest: bytes, what }
    }

    fn malformed(&self) -> Malformed {
        Malformed { what: self.what }
    }

    fn take(&mut self, count: usize) -> Result<&'frame [u8], Malformed> {
        if count > self.rest.len() {
            return Err(self.malformed());
        }
        let (taken, rest) = self.rest.split_at(count);
        self.rest = rest;
        Ok(taken)
    }

    fn tag(&mut self) -> Result<u8, Malformed> {
        Ok(self.take(1)?[0])
    }

    fn flag(&mut self) -> Result<bool, Malformed> {
        match self.tag()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(self.malformed()),
        }
    }

    fn number(&mut self) -> Result<u64, Malformed> {
        let bytes: [u8; 8] = self.take(8)?.try_into().map_err(|_| self.malformed())?;
        Ok(u64::from_le_bytes(bytes))
    }

    /// Bytes, their count held to what is left before anything is made for them.
    fn bytes(&mut self) -> Result<Vec<u8>, Malformed> {
        let count = usize::try_from(self.number()?).map_err(|_| self.malformed())?;
        Ok(self.take(count)?.to_vec())
    }

    fn optional(&mut self) -> Result<Option<Vec<u8>>, Malformed> {
        match self.tag()? {
            0 => Ok(None),
            1 => self.bytes().map(Some),
            _ => Err(self.malformed()),
        }
    }

    /// Names, as text; their count held to what is left (each takes eight bytes at
    /// least) before anything is made for them.
    fn names(&mut self) -> Result<Vec<String>, Malformed> {
        let count = usize::try_from(self.number()?).map_err(|_| self.malformed())?;
        if count > self.rest.len() / 8 {
            return Err(self.malformed());
        }
        let mut names = Vec::with_capacity(count);
        for _ in 0..count {
            let name = String::from_utf8(self.bytes()?).map_err(|_| self.malformed())?;
            names.push(name);
        }
        Ok(names)
    }

    fn end(&self) -> Result<(), Malformed> {
        if self.rest.is_empty() {
            Ok(())
        } else {
            Err(self.malformed())
        }
    }
}
