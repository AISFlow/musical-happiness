//! The input of an `.enex` as its reader takes it: counted as it is taken, and bounded
//! for the event being read, which the reader holds whole until it ends.

use std::io::{self, BufRead, Read};

/// The most bytes of markup or text held at once: a tag, or a run of text between tags.
pub(super) const MOST_HELD_BYTES: usize = 32 * 1024 * 1024;
/// The bytes read from the file at a time.
pub(super) const READ_BUFFER_BYTES: usize = 64 * 1024;

/// The input, giving no more than the event being read may still hold: `held` counts
/// what was taken since it was last set to 0, and [`BufRead::fill_buf`] shows at most
/// what takes it one byte past [`MOST_HELD_BYTES`]. That byte lets the reader see where
/// an event of the most bytes ends; one that takes it is refused as it ends, and nothing
/// past it is read. `taken` counts every byte taken from the file, a byte order mark
/// too, which the reader's own position leaves out: where an attachment's base64 is in
/// the file is told by it.
pub(super) struct Metered<R> {
    pub(super) inner: R,
    pub(super) held: usize,
    pub(super) taken: u64,
}

impl<R> Metered<R> {
    fn take(&mut self, amount: usize) {
        self.held = self.held.saturating_add(amount);
        self.taken = self
            .taken
            .saturating_add(u64::try_from(amount).unwrap_or(u64::MAX));
    }
}

impl<R: Read> Read for Metered<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let read = self.inner.read(buf)?;
        self.take(read);
        Ok(read)
    }
}

impl<R: BufRead> BufRead for Metered<R> {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        let room = (MOST_HELD_BYTES + 1).saturating_sub(self.held);
        if room == 0 {
            return Err(io::Error::new(io::ErrorKind::FileTooLarge, "held too much"));
        }
        let available = self.inner.fill_buf()?;
        Ok(&available[..available.len().min(room)])
    }

    fn consume(&mut self, amount: usize) {
        self.take(amount);
        self.inner.consume(amount);
    }
}
