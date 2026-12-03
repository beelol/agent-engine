//! One line of the stream, read with a bound.

use std::io::{self, BufRead, Read};

/// One line read by [`read_frame`].
#[derive(Debug, PartialEq, Eq)]
pub enum Frame {
    /// A line, with its line end when it had one.
    Line(Vec<u8>),
    /// A line longer than the bound; reading stops at the bound.
    TooLong,
    /// The stream ended.
    End,
}

/// Reads one line of at most `max` bytes.
pub fn read_frame<R: BufRead>(reader: &mut R, max: u64) -> io::Result<Frame> {
    let mut line = Vec::new();
    let n = reader.by_ref().take(max + 1).read_until(b'\n', &mut line)?;
    if n == 0 {
        return Ok(Frame::End);
    }

    if line.len() as u64 > max {
        return Ok(Frame::TooLong);
    }

    Ok(Frame::Line(line))
}
