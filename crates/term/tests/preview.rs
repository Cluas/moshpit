use moshpit_term::{Options, Terminal, cell_flags};

fn row_str(row: &moshpit_term::FrameRow) -> String {
    let mut s = String::new();
    for c in &row.cells {
        if (c.flags & cell_flags::SPACER) != 0 {
            continue;
        }
        if let Some(ch) = char::from_u32(c.ch) {
            s.push(ch);
        }
    }
    s.trim_end().to_owned()
}

#[test]
fn preview_projects_live_bytes_and_clears_atomically_on_resize() {
    let mut term = Terminal::new(20, 10, Options::default());
    // Top reply, blank gap, bottom input + footer.
    term.feed(b"Reply line 1\r\nReply line 2");
    term.feed(b"\x1b[8;1H--------------------");
    term.feed(b"\x1b[9;1H> input");
    term.feed(b"\x1b[10;1Hbypass permissions");
    term.feed(b"\x1b[9;8H");
    let _ = term.frame();

    // Shrink preview to 20x6 without mutating the underlying 20x10 emulator grid.
    term.set_preview_size(20, 6);
    assert_eq!(term.size(), (20, 10));

    // Feeding new bytes while previewing updates the preview frame and keeps marks intact.
    term.feed(b"!");
    term.note_mark(moshpit_stream::Mark { code: 8, arg: 42 });
    let preview = term.frame();
    assert_eq!(term.size(), (20, 10));
    assert_eq!(preview.cols, 20);
    assert_eq!(preview.rows, 6);
    assert_eq!(row_str(&preview.changed[0]), "Reply line 1");
    assert_eq!(row_str(&preview.changed[3]), "--------------------");
    assert_eq!(row_str(&preview.changed[4]), "> input!");
    assert_eq!(row_str(&preview.changed[5]), "bypass permissions");
    assert_eq!((preview.cursor.col, preview.cursor.row), (8, 4));
    assert_eq!(preview.marks.len(), 1);
    assert_eq!(preview.marks[0].code, 8);

    // Committing real resize clears preview automatically and lands at authoritative size.
    term.resize(20, 6);
    let settled = term.frame();
    assert_eq!((settled.cols, settled.rows), (20, 6));
    assert!(settled.full);
}
