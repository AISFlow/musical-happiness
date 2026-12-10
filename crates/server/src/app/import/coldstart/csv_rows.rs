//! The rows of a CSV file, read a field at a time by csv-core, as the csv crate reads
//! them (a byte order mark dropped, empty lines passed over, a quote never closed running
//! to the end of the file) but without ever building a row whole. The first
//! [`MOST_COLUMNS`] columns are read and the rest passed over; each column read is held
//! to the bytes its reader keeps ([`Rows::keep`]), and the bytes past them are passed
//! over as they come. What a row holds is so bounded however many fields or bytes it has.

use csv_core::{ReadFieldResult, Reader};

/// The most columns of a file that are read: an export has a dozen.
pub(super) const MOST_COLUMNS: usize = 64;
/// The most bytes of a column's name that are read: no name an export gives is as long.
const NAME_BYTES: usize = 64;
/// How many bytes of a field are taken from the parser at a time.
const PIECE_BYTES: usize = 4096;

/// A field of a row, held to the bytes its column keeps.
#[derive(Debug, Default)]
pub(super) struct Field {
    bytes: Vec<u8>,
    /// Whether it had more bytes than are held.
    cut: bool,
}

/// The field of a column a row does not have, or that is passed over.
static EMPTY: Field = Field {
    bytes: Vec::new(),
    cut: false,
};

impl Field {
    /// Its text, `None` if it is not UTF-8. A field cut inside a character ends before
    /// it.
    pub(super) fn text(&self) -> Option<&str> {
        match std::str::from_utf8(&self.bytes) {
            Ok(text) => Some(text),
            Err(error) if self.cut && error.error_len().is_none() => {
                std::str::from_utf8(&self.bytes[..error.valid_up_to()]).ok()
            }
            Err(_) => None,
        }
    }

    /// The bytes held of it.
    pub(super) fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// Whether it had more bytes than its column keeps.
    pub(super) fn is_cut(&self) -> bool {
        self.cut
    }

    /// Adds `bytes` to it, up to `most` in all.
    fn push(&mut self, bytes: &[u8], most: usize) {
        let room = most.saturating_sub(self.bytes.len());
        self.cut |= bytes.len() > room;
        self.bytes
            .extend_from_slice(&bytes[..bytes.len().min(room)]);
    }

    fn clear(&mut self) {
        self.bytes.clear();
        self.cut = false;
    }
}

/// The rows of a CSV file after its first, which names its columns.
#[derive(Debug)]
pub(super) struct Rows<'file> {
    reader: Reader,
    rest: &'file [u8],
    /// The most bytes held of each column, by its index: none of one passed over.
    keeps: Vec<usize>,
    /// The fields of the row read last, one for each column of `keeps`.
    fields: Vec<Field>,
    /// How many fields the row read last has.
    width: usize,
    /// Whether every byte of the row read last is white space.
    blank: bool,
}

impl<'file> Rows<'file> {
    /// The rows of `bytes`, and the names of its columns: the fields of its first row,
    /// trimmed and in lower case, at most [`MOST_COLUMNS`] of them. A name longer than
    /// any an export gives is empty.
    pub(super) fn new(bytes: &'file [u8]) -> (Self, Vec<String>) {
        let mut rows = Self {
            reader: Reader::new(),
            rest: bytes,
            keeps: vec![NAME_BYTES; MOST_COLUMNS],
            fields: Vec::new(),
            width: 0,
            blank: true,
        };
        let mut names = Vec::new();
        if rows.advance() {
            let header = &rows.fields[..rows.width.min(MOST_COLUMNS)];
            names = header
                .iter()
                .map(|field| {
                    if field.cut {
                        String::new()
                    } else {
                        String::from_utf8_lossy(&field.bytes).trim().to_lowercase()
                    }
                })
                .collect();
        }
        rows.keeps.clear();
        rows.fields.clear();
        (rows, names)
    }

    /// Holds the column `column`, if there is one, to its first `most` bytes in each row:
    /// a column never asked for is passed over.
    pub(super) fn keep(&mut self, column: Option<usize>, most: usize) {
        let Some(column) = column.filter(|column| *column < MOST_COLUMNS) else {
            return;
        };
        if self.keeps.len() <= column {
            self.keeps.resize(column + 1, 0);
        }
        self.keeps[column] = most;
    }

    /// Reads the next row: false past the last.
    pub(super) fn advance(&mut self) -> bool {
        self.fields.iter_mut().for_each(Field::clear);
        self.fields.resize_with(self.keeps.len(), Field::default);
        self.width = 0;
        self.blank = true;
        let mut piece = [0_u8; PIECE_BYTES];
        loop {
            // An empty `rest` tells the parser the file has ended.
            let (result, read, written) = self.reader.read_field(self.rest, &mut piece);
            self.rest = &self.rest[read..];
            let bytes = &piece[..written];
            self.blank &= bytes.iter().all(u8::is_ascii_whitespace);
            if let (Some(field), Some(most)) =
                (self.fields.get_mut(self.width), self.keeps.get(self.width))
            {
                field.push(bytes, *most);
            }
            match result {
                ReadFieldResult::InputEmpty | ReadFieldResult::OutputFull => {}
                ReadFieldResult::Field { record_end } => {
                    self.width = self.width.saturating_add(1);
                    if record_end {
                        return true;
                    }
                }
                ReadFieldResult::End => return false,
            }
        }
    }

    /// The field of `column` in the row read last: empty for a column passed over, or
    /// one the row does not have.
    pub(super) fn field(&self, column: usize) -> &Field {
        self.fields.get(column).unwrap_or(&EMPTY)
    }

    /// Whether every field of the row read last is empty or white space.
    pub(super) fn is_blank(&self) -> bool {
        self.blank
    }
}
