use bytes::{Bytes, BytesMut};

use crate::{BUFFER, Error};

/// What came in and was not read yet.
#[derive(Default)]
pub(crate) struct Input {
    bytes: BytesMut,
    /// How far a search for the end of a line or a section has come, so that a
    /// peer that sends a byte at a time is not searched again from the start.
    searched: usize,
    line_start: usize,
}

impl Input {
    /// Takes what fits and says how much that was.
    pub(crate) fn receive(&mut self, bytes: &[u8]) -> usize {
        let count = bytes.len().min(BUFFER - self.bytes.len());
        self.bytes.extend_from_slice(&bytes[..count]);
        count
    }

    /// What is here.
    pub(crate) fn peek(&self) -> &[u8] {
        &self.bytes
    }

    /// Up to `count` bytes, of those that are here.
    pub(crate) fn take_up_to(&mut self, count: u64) -> Bytes {
        let count = count.min(self.bytes.len() as u64) as usize;
        self.bytes.split_to(count).freeze()
    }

    /// The bytes up to an empty line, and that line, once all are here.
    pub(crate) fn take_section(&mut self, what: &'static str) -> Result<Option<Bytes>, Error> {
        while let Some(line) = self.next_line() {
            if matches!(line, b"\n" | b"\r\n") {
                return Ok(Some(self.take_searched()));
            }
        }
        self.partial(what)
    }

    /// The bytes of one line, its end included, once all are here.
    pub(crate) fn take_line(&mut self, what: &'static str) -> Result<Option<Bytes>, Error> {
        match self.next_line() {
            Some(_) => Ok(Some(self.take_searched())),
            None => self.partial(what),
        }
    }

    /// The next line that is here whole.
    fn next_line(&mut self) -> Option<&[u8]> {
        let rest = &self.bytes[self.searched..];
        match rest.iter().position(|byte| *byte == b'\n') {
            None => {
                self.searched = self.bytes.len();
                None
            }
            Some(end) => {
                self.searched += end + 1;
                let line = &self.bytes[self.line_start..self.searched];
                self.line_start = self.searched;
                Some(line)
            }
        }
    }

    fn take_searched(&mut self) -> Bytes {
        let taken = self.bytes.split_to(self.searched).freeze();
        self.searched = 0;
        self.line_start = 0;
        taken
    }

    fn partial(&self, what: &'static str) -> Result<Option<Bytes>, Error> {
        if self.bytes.len() == BUFFER {
            return Err(Error::TooLarge(what));
        }
        Ok(None)
    }
}
