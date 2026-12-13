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
mod tests {
    use super::*;

    /// Each piece as its text and whether it ends its line.
    fn texts(pieces: &[Piece]) -> Vec<(String, bool)> {
        pieces
            .iter()
            .map(|piece| (piece.text(), piece.ended))
            .collect()
    }

    /// `(text, ended)` pairs with owned texts, to compare with [`texts`].
    fn pairs(list: &[(&str, bool)]) -> Vec<(String, bool)> {
        list.iter()
            .map(|&(text, ended)| (text.to_owned(), ended))
            .collect()
    }

    fn piece(bytes: &[u8], ended: bool) -> Piece {
        Piece {
            bytes: bytes.to_vec(),
            ended,
        }
    }

    #[test]
    fn a_lone_cr_ends_a_line_at_once() {
        let mut splitter = LineSplitter::new();
        assert_eq!(texts(&splitter.push(b"50%\r")), pairs(&[("50%", true)]));
        assert_eq!(texts(&splitter.push(b"\n")), pairs(&[]));
        assert_eq!(
            texts(&splitter.push(b"60%\r100%\n")),
            pairs(&[("60%", true), ("100%", true)])
        );
        assert_eq!(splitter.finish(), None);
    }

    #[test]
    fn a_crlf_split_across_reads_is_one_end() {
        let mut splitter = LineSplitter::new();
        assert_eq!(texts(&splitter.push(b"abc\r")), pairs(&[("abc", true)]));
        assert_eq!(texts(&splitter.push(b"\ndef\n")), pairs(&[("def", true)]));
        assert_eq!(splitter.finish(), None);
    }

    #[test]
    fn a_long_line_comes_in_pieces_cut_at_a_character() {
        let a = b"a".repeat(4095);
        let expected = [piece(&a, false), piece("éb".as_bytes(), true)];

        let mut splitter = LineSplitter::new();
        let line = [a.as_slice(), "é".as_bytes(), b"b\n"].concat();
        assert_eq!(splitter.push(&line), expected);

        // The same bytes in three reads.
        let mut splitter = LineSplitter::new();
        let mut pieces = splitter.push(&a);
        pieces.extend(splitter.push("é".as_bytes()));
        pieces.extend(splitter.push(b"b\n"));
        assert_eq!(pieces, expected);
    }

    #[test]
    fn pieces_of_any_bytes_join_back() {
        let emoji = [b"a".repeat(4094).as_slice(), "😀".as_bytes(), b"z"].concat();
        for input in [vec![0x80; 5000], vec![0xFF; 5000], emoji.clone()] {
            for read in [input.len(), 1000] {
                let mut splitter = LineSplitter::new();
                let mut pieces: Vec<Piece> = input
                    .chunks(read)
                    .flat_map(|bytes| splitter.push(bytes))
                    .collect();
                pieces.extend(splitter.finish());
                let sizes: Vec<usize> = pieces.iter().map(|piece| piece.bytes.len()).collect();
                assert!(
                    sizes.iter().all(|size| (1..=4096).contains(size)),
                    "sizes {sizes:?}"
                );
                let joined: Vec<u8> = pieces.iter().flat_map(|p| p.bytes.clone()).collect();
                assert_eq!(joined, input, "reads of {read} bytes");
                let ends: Vec<bool> = pieces.iter().map(|piece| piece.ended).collect();
                let (last, rest) = ends.split_last().expect("at least one piece");
                assert!(*last && rest.iter().all(|ended| !ended), "ends {ends:?}");
                if input == emoji {
                    // The 4-byte character starts at byte 4094, so the
                    // first piece ends before it.
                    assert_eq!(sizes[0], 4094, "reads of {read} bytes");
                }
            }
        }
    }

    #[test]
    fn a_line_that_never_ends_comes_out_at_the_end() {
        let mut splitter = LineSplitter::new();
        assert_eq!(texts(&splitter.push(b"no end")), pairs(&[]));
        assert_eq!(splitter.pending_text(), "no end");
        assert_eq!(splitter.finish(), Some(piece(b"no end", true)));
        assert_eq!(splitter.pending_text(), "");
        assert_eq!(splitter.finish(), None);
    }

    #[test]
    fn a_line_of_exactly_4096_bytes_is_one_piece() {
        let full = b"a".repeat(4096);

        let mut splitter = LineSplitter::new();
        assert_eq!(texts(&splitter.push(&full)), pairs(&[]));
        assert_eq!(splitter.push(b"\n"), [piece(&full, true)]);

        let mut splitter = LineSplitter::new();
        assert_eq!(texts(&splitter.push(&full)), pairs(&[]));
        assert_eq!(splitter.finish(), Some(piece(&full, true)));

        let mut splitter = LineSplitter::new();
        let two = [b"a".repeat(8192).as_slice(), b"\n"].concat();
        assert_eq!(
            splitter.push(&two),
            [piece(&full, false), piece(&full, true)]
        );
    }

    #[test]
    fn last_lines_split_at_every_end() {
        assert_eq!(last_lines("a\r\nb\rc\n\n  \nd", 2), "c\nd");
        let text: String = (1..=40).map(|n| format!("line {n}\n")).collect();
        let last: Vec<String> = (26..=40).map(|n| format!("line {n}")).collect();
        assert_eq!(last_lines(&text, 15), last.join("\n"));
    }

    #[test]
    fn the_screen_message() {
        assert_eq!(screen_message("First\nx\n\ny"), "First\n\nx\ny");
        assert_eq!(screen_message("Only"), "Only");
        assert_eq!(screen_message("First\n\n \n"), "First");

        let lines: Vec<String> = (1..=40).map(|n| format!("line {n}")).collect();
        let text = format!("First\n{}\n", lines.join("\n"));
        let expected = format!("First\n\n{}", lines[25..].join("\n"));
        assert_eq!(screen_message(&text), expected);

        let progress = "The container image could not be built.\rDownloading 10%\r\
                        Downloading 55%\rDownloading 100%\r\nInstalled\n";
        assert_eq!(
            screen_message(progress),
            "The container image could not be built.\n\nDownloading 10%\nDownloading 55%\n\
             Downloading 100%\nInstalled"
        );
    }
}
