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
