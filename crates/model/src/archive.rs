//! The native `.fvoci` archive format used for import and export.

use std::fmt;

use serde::de::value::MapAccessDeserializer;
use serde::de::{Deserializer, MapAccess, Visitor};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Maximum number of archive entries accepted in one import bundle.
pub const ARCHIVE_MAX_ENTRIES: u64 = 10_000;

/// The content of `version.json`, the first entry of an archive: an object that names its
/// version. 0 is a version, so a file that names none must not read as one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct ArchiveHeader {
    /// The archive format version.
    pub version: i64,
    /// The export time in milliseconds since the Unix epoch, 0 if the file has none.
    pub date: i64,
}

impl<'de> Deserialize<'de> for ArchiveHeader {
    /// Reads an object alone. What serde derives reads a struct from an array too, by the
    /// places of its values: `[0]` would be version 0.
    fn deserialize<D: Deserializer<'de>>(reader: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Fields {
            version: i64,
            #[serde(default)]
            date: i64,
        }

        struct Object;

        impl<'de> Visitor<'de> for Object {
            type Value = Fields;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an object with the archive's version")
            }

            fn visit_map<A: MapAccess<'de>>(self, fields: A) -> Result<Fields, A::Error> {
                Fields::deserialize(MapAccessDeserializer::new(fields))
            }
        }

        let Fields { version, date } = reader.deserialize_map(Object)?;
        Ok(Self { version, date })
    }
}

/// The raw JSON entity payload carried by an [`ArchiveLine`], decoded according to `line_type`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ArchivePayload(pub Value);

/// One line of a container's `container.jsonl`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ArchiveLine {
    /// What `data` holds: `container`, `block`, `containerMember`, or `courseSchedule`.
    #[serde(rename = "type")]
    pub line_type: String,
    /// The entity itself, decoded according to `line_type`.
    pub data: ArchivePayload,
}

#[cfg(test)]
mod tests {
    use super::ArchiveHeader;

    fn read(text: &str) -> Result<ArchiveHeader, String> {
        serde_json::from_str(text).map_err(|error| error.to_string())
    }

    #[test]
    fn a_header_is_an_object_that_names_its_version() {
        let header = |version, date| Ok(ArchiveHeader { version, date });
        assert_eq!(read(r#"{"version":0}"#), header(0, 0));
        assert_eq!(read(r#"{"version":0,"date":5}"#), header(0, 5));
        assert_eq!(read(r#"{"date":5,"by":"x","version":3}"#), header(3, 5));
        let written = serde_json::to_string(&ArchiveHeader {
            version: 0,
            date: 5,
        });
        assert_eq!(read(&written.expect("a header is written")), header(0, 5));

        for (text, why) in [
            ("{}", "missing field `version`"),
            (r#"{"date":5}"#, "missing field `version`"),
            (r#"{"version":null}"#, "invalid type: null"),
            (r#"{"version":0,"version":0}"#, "duplicate field `version`"),
            ("[0]", "invalid type: sequence"),
            ("[0,5]", "invalid type: sequence"),
            ("0", "invalid type: integer"),
            ("null", "invalid type: null"),
        ] {
            let refused = read(text).expect_err(text);
            assert!(refused.contains(why), "{text}: {refused}");
        }
    }
}
