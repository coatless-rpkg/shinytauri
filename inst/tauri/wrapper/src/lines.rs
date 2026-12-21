//! Lines of a child's output: the splitter that every reader of a
//! child's pipe feeds, and the helpers that pick an error's last lines.
//!
//! A line ends at `\n`, `\r\n` or a lone `\r`, as upstream's `LINE_END`
//! (`a947dca:inst/electron/backends/utils.js:445`), so a progress meter that
//! redraws its line gives a line for each redraw. A line longer than
//! [`OUTPUT_LINE_BYTES`] comes out in pieces, so a child that prints an
//! endless line never grows a reader's memory without bound.

use std::mem;

/// How many of a tool's last output lines are kept.
pub const OUTPUT_LINES: usize = 15;

/// The longest a kept output line can be, in bytes, and the longest
/// piece of a line that [`LineSplitter`] gives.
pub const OUTPUT_LINE_BYTES: usize = 4096;

/// How many of the last lines of an error's output the error screen shows,
/// through [`screen_message`] and in a container's end reports, as
/// upstream's `SCREEN_LINES`
/// (`a947dca:inst/electron/backends/container.js:24`).
pub const SCREEN_LINES: usize = 15;

/// A line of a child's output without its end, or a piece of a longer one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Piece {
    pub bytes: Vec<u8>,
    /// Whether this piece is the last of its line.
    pub ended: bool,
}

impl Piece {
    /// The bytes as text, with each sequence that is not UTF-8 replaced by
    /// U+FFFD.
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.bytes).into_owned()
    }
}

/// Splits the bytes one pipe gives, read by read, into lines and pieces of
/// lines.
///
/// A `\r` ends its line at once, so nothing waits for more output, and a
/// `\n` right after it, in the same read or the next, completes that end. A
/// line whose end has been seen comes out in pieces of at most
/// [`OUTPUT_LINE_BYTES`], the last with `ended`; text whose end has not been
/// seen is cut only while more than [`OUTPUT_LINE_BYTES`] of it are pending,
/// as upstream cuts `pending` only while it is longer than `LINE_CHARS`
/// (`a947dca:inst/electron/backends/container.js:891-894`). So the piece
/// that holds a line's last bytes always ends it, and a line of exactly
/// [`OUTPUT_LINE_BYTES`] is one piece.
#[derive(Debug, Default)]
pub struct LineSplitter {
    /// The start of a line whose end has not been seen, at most
    /// [`OUTPUT_LINE_BYTES`] long.
    pending: Vec<u8>,
    /// Whether the last byte pushed was a `\r`, whose line has gone out.
    after_cr: bool,
}

impl LineSplitter {
    /// A splitter that has seen nothing.
    pub fn new() -> LineSplitter {
        LineSplitter::default()
    }

    /// Takes the next bytes of the pipe and gives the lines and pieces they
    /// complete, in order.
    pub fn push(&mut self, bytes: &[u8]) -> Vec<Piece> {
        let mut pieces = Vec::new();
        let mut rest = bytes;
        if self.after_cr && !rest.is_empty() {
            self.after_cr = false;
            rest = rest.strip_prefix(b"\n").unwrap_or(rest);
        }
        while let Some(at) = rest.iter().position(|&byte| byte == b'\n' || byte == b'\r') {
            self.add(&rest[..at], &mut pieces);
            pieces.push(Piece {
                bytes: mem::take(&mut self.pending),
                ended: true,
            });
            let end = &rest[at..];
            let crlf = end.starts_with(b"\r\n");
            self.after_cr = end == b"\r";
            rest = &end[if crlf { 2 } else { 1 }..];
        }
        self.add(rest, &mut pieces);
        pieces
    }

    /// The text of a line whose end has not been seen: what [`finish`]
    /// would give now, decoded as [`Piece::text`] does.
    ///
    /// [`finish`]: LineSplitter::finish
    pub fn pending_text(&self) -> String {
        String::from_utf8_lossy(&self.pending).into_owned()
    }

    /// At the pipe's end: the text of a line whose end was never seen, as
    /// its last piece, or `None` when there is none.
    pub fn finish(&mut self) -> Option<Piece> {
        self.after_cr = false;
        if self.pending.is_empty() {
            return None;
        }
        Some(Piece {
            bytes: mem::take(&mut self.pending),
            ended: true,
        })
    }

    /// Adds `bytes`, which hold no line end, to the pending line, and gives
    /// a piece each time more than [`OUTPUT_LINE_BYTES`] are pending.
    fn add(&mut self, mut bytes: &[u8], pieces: &mut Vec<Piece>) {
        while self.pending.len() + bytes.len() > OUTPUT_LINE_BYTES {
            // Fill the pending line to the limit; at least one byte is left.
            let fill = OUTPUT_LINE_BYTES - self.pending.len();
            self.pending.extend_from_slice(&bytes[..fill]);
            bytes = &bytes[fill..];
            let carried = self.pending.split_off(piece_end(&self.pending));
            pieces.push(Piece {
                bytes: mem::replace(&mut self.pending, carried),
                ended: false,
            });
        }
        self.pending.extend_from_slice(bytes);
    }
}

/// Where a piece cut from `line`, which holds [`OUTPUT_LINE_BYTES`] bytes
/// and goes on, ends, for any bytes, UTF-8 or not: before a lead byte
/// (0xC2 to 0xF4) among the last 3 whose character would run past the
/// limit, when only continuation bytes (0x80 to 0xBF) follow it; otherwise
/// at the limit. So a piece holds at least 4093 bytes.
fn piece_end(line: &[u8]) -> usize {
    let limit = OUTPUT_LINE_BYTES;
    for start in (limit - 3..limit).rev() {
        let width = match line[start] {
            0x80..=0xBF => continue,
            0xC2..=0xDF => 2,
            0xE0..=0xEF => 3,
            0xF0..=0xF4 => 4,
            _ => return limit,
        };
        return if start + width > limit { start } else { limit };
    }
    limit
}

/// The last `n` lines of `text` that are not blank, joined by `\n`, as
/// upstream's `lastLines` (`a947dca:inst/electron/backends/utils.js:445-455`):
/// lines end at `\r\n`, `\r` or `\n`.
pub fn last_lines(text: &str, n: usize) -> String {
    // A split at `\r` and `\n` alone gives the lines of a split at `\r\n`
    // too, with an empty line between them, and empty lines are dropped.
    let lines: Vec<&str> = text
        .split(['\r', '\n'])
        .filter(|line| !line.trim().is_empty())
        .collect();
    lines[lines.len().saturating_sub(n)..].join("\n")
}

/// The error screen's message for `text`, an error whose first line says
/// in plain words what went wrong: that line, then `\n\n` and the last 15
/// lines of the rest that are not blank, or the first line alone when the
/// rest has none, as upstream's `screenMessage`
/// (`a947dca:inst/electron/backends/container.js:108-112`).
pub fn screen_message(text: &str) -> String {
    let (first, rest) = text.split_once(['\r', '\n']).unwrap_or((text, ""));
    let tail = last_lines(rest, SCREEN_LINES);
    if tail.is_empty() {
        first.to_owned()
    } else {
        format!("{first}\n\n{tail}")
    }
}

#[cfg(test)]
#[path = "unit_tests/lines.rs"]
mod tests;
