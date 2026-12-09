//! The part of CBOR (RFC 8949) a WebAuthn ceremony is written in, read and nothing more:
//! the attestation object, a COSE key, and the authenticator's extensions.
//!
//! What comes in is the browser's and so anybody's, and it is read within bounds: lengths
//! are definite (an indefinite one is refused), nested no deeper than [`MAX_DEPTH`], no
//! array or map holds more than [`MAX_ITEMS`] entries, and no length is taken on trust
//! past the bytes there are. Tags and floating-point numbers, which no ceremony has, are
//! refused.

/// How deep arrays and maps nest at most.
const MAX_DEPTH: usize = 4;

/// How many entries an array or a map holds at most.
const MAX_ITEMS: u64 = 64;

/// A value read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Value {
    /// An integer, unsigned (major type 0) or negative (major type 1).
    Integer(i128),
    /// A byte string.
    Bytes(Vec<u8>),
    /// A text string.
    Text(String),
    /// An array.
    Array(Vec<Value>),
    /// A map, its entries in the order they came.
    Map(Vec<(Value, Value)>),
    /// `true` or `false`.
    Bool(bool),
    /// `null`.
    Null,
}

/// Bytes that are no CBOR the reader takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Malformed;

impl Value {
    /// The value of the map's entry under the integer `key`.
    pub(crate) fn int_entry(&self, key: i128) -> Option<&Self> {
        self.entry(|candidate| *candidate == Self::Integer(key))
    }

    /// The value of the map's entry under the text `key`.
    pub(crate) fn text_entry(&self, key: &str) -> Option<&Self> {
        self.entry(|candidate| matches!(candidate, Self::Text(text) if text == key))
    }

    fn entry(&self, is_key: impl Fn(&Self) -> bool) -> Option<&Self> {
        match self {
            Self::Map(entries) => entries
                .iter()
                .find(|(key, _)| is_key(key))
                .map(|(_, value)| value),
            _ => None,
        }
    }

    /// The integer, if it is one.
    pub(crate) fn as_integer(&self) -> Option<i128> {
        match self {
            Self::Integer(value) => Some(*value),
            _ => None,
        }
    }

    /// The byte string, if it is one.
    pub(crate) fn as_bytes(&self) -> Option<&[u8]> {
        match self {
            Self::Bytes(bytes) => Some(bytes),
            _ => None,
        }
    }

    /// The text string, if it is one.
    pub(crate) fn as_text(&self) -> Option<&str> {
        match self {
            Self::Text(text) => Some(text),
            _ => None,
        }
    }
}

/// Reads the one value `bytes` hold, with nothing after it.
pub(crate) fn decode(bytes: &[u8]) -> Result<Value, Malformed> {
    let (value, read) = decode_prefix(bytes)?;
    if read == bytes.len() {
        Ok(value)
    } else {
        Err(Malformed)
    }
}

/// Reads the value `bytes` begin with, and says how many bytes it took: the COSE key of
/// the authenticator data is followed by what else the data holds.
pub(crate) fn decode_prefix(bytes: &[u8]) -> Result<(Value, usize), Malformed> {
    let mut reader = Reader { bytes, at: 0 };
    let value = reader.value(0)?;
    Ok((value, reader.at))
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn take(&mut self, count: usize) -> Result<&[u8], Malformed> {
        let end = self.at.checked_add(count).ok_or(Malformed)?;
        let taken = self.bytes.get(self.at..end).ok_or(Malformed)?;
        self.at = end;
        Ok(taken)
    }

    /// The argument of an item whose additional information is `info`.
    fn argument(&mut self, info: u8) -> Result<u64, Malformed> {
        let width = match info {
            0..=23 => return Ok(u64::from(info)),
            24 => 1,
            25 => 2,
            26 => 4,
            27 => 8,
            // 28 to 30 are reserved, 31 is an indefinite length.
            _ => return Err(Malformed),
        };
        let taken = self.take(width)?;
        Ok(taken
            .iter()
            .fold(0_u64, |sum, byte| (sum << 8) | u64::from(*byte)))
    }

    fn length(&mut self, info: u8) -> Result<usize, Malformed> {
        usize::try_from(self.argument(info)?).map_err(|_| Malformed)
    }

    fn value(&mut self, depth: usize) -> Result<Value, Malformed> {
        let initial = *self.take(1)?.first().ok_or(Malformed)?;
        let (major, info) = (initial >> 5, initial & 0x1f);
        Ok(match major {
            0 => Value::Integer(i128::from(self.argument(info)?)),
            1 => Value::Integer(-1 - i128::from(self.argument(info)?)),
            2 => {
                let length = self.length(info)?;
                Value::Bytes(self.take(length)?.to_vec())
            }
            3 => {
                let length = self.length(info)?;
                let text = std::str::from_utf8(self.take(length)?).map_err(|_| Malformed)?;
                Value::Text(text.to_owned())
            }
            4 | 5 => self.collection(major, info, depth)?,
            7 => match info {
                20 => Value::Bool(false),
                21 => Value::Bool(true),
                22 => Value::Null,
                _ => return Err(Malformed),
            },
            // Tags (6).
            _ => return Err(Malformed),
        })
    }

    fn collection(&mut self, major: u8, info: u8, depth: usize) -> Result<Value, Malformed> {
        if depth >= MAX_DEPTH {
            return Err(Malformed);
        }
        let count = self.argument(info)?;
        if count > MAX_ITEMS {
            return Err(Malformed);
        }
        let mut items = Vec::new();
        let mut entries = Vec::new();
        for _ in 0..count {
            let first = self.value(depth + 1)?;
            if major == 4 {
                items.push(first);
            } else {
                entries.push((first, self.value(depth + 1)?));
            }
        }
        Ok(if major == 4 {
            Value::Array(items)
        } else {
            Value::Map(entries)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_values_of_a_ceremony_are_read() {
        // {"fmt": "none", "attStmt": {}, "authData": h'0102'}, and RFC 8949's -1 and 1000.
        let object = [
            0xa3, 0x63, b'f', b'm', b't', 0x64, b'n', b'o', b'n', b'e', 0x67, b'a', b't', b't',
            b'S', b't', b'm', b't', 0xa0, 0x68, b'a', b'u', b't', b'h', b'D', b'a', b't', b'a',
            0x42, 0x01, 0x02,
        ];
        let value = decode(&object).expect("read");
        assert_eq!(
            value.text_entry("fmt"),
            Some(&Value::Text("none".to_owned()))
        );
        assert_eq!(value.text_entry("attStmt"), Some(&Value::Map(Vec::new())));
        assert_eq!(
            value.text_entry("authData").and_then(Value::as_bytes),
            Some(&[1_u8, 2][..])
        );
        assert_eq!(decode(&[0x20]), Ok(Value::Integer(-1)));
        assert_eq!(decode(&[0x19, 0x03, 0xe8]), Ok(Value::Integer(1000)));
        assert_eq!(decode(&[0x38, 0x18]), Ok(Value::Integer(-25)));
        assert_eq!(decode(&[0xf5]), Ok(Value::Bool(true)));
        assert_eq!(decode_prefix(&[0x01, 0xff]), Ok((Value::Integer(1), 1)));
    }

    #[test]
    fn what_is_no_ceremony_is_refused() {
        for bytes in [
            // Nothing, a byte string longer than the bytes, a trailing byte.
            &[][..],
            &[0x45, 1, 2],
            &[0x01, 0x01],
            // An indefinite length, a reserved width, a tag, a float.
            &[0x5f, 0x41, 0x00, 0xff],
            &[0x1c],
            &[0xc0, 0x01],
            &[0xf9, 0x3c, 0x00],
            // Text that is no UTF-8.
            &[0x62, 0xc3, 0x28],
            // An array that says it holds more than any may.
            &[0x98, 0x41],
            // A length that wraps around the address space.
            &[0x5b, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff],
        ] {
            assert_eq!(decode(bytes), Err(Malformed), "{bytes:02x?}");
        }
        // Arrays nested deeper than any ceremony nests them.
        let deep = [0x81; MAX_DEPTH + 1]
            .into_iter()
            .chain([0x00])
            .collect::<Vec<u8>>();
        assert_eq!(decode(&deep), Err(Malformed));
        let shallow = [0x81; MAX_DEPTH]
            .into_iter()
            .chain([0x00])
            .collect::<Vec<u8>>();
        assert!(decode(&shallow).is_ok());
    }
}
