use moshpit_term::{
    Options, Terminal, cell_flags,
    pane::{Callbacks, Pane},
};
use std::{
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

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

fn open_local_pane(cols: u16, rows: u16) -> (Pane, Arc<AtomicUsize>) {
    let wakes = Arc::new(AtomicUsize::new(0));
    let w = wakes.clone();
    let pane = Pane::local(
        Terminal::new(cols, rows, Options::default()),
        Callbacks {
            frame_ready: Box::new(move || {
                w.fetch_add(1, Ordering::SeqCst);
            }),
            mark: Box::new(|t, m| t.note_mark(m)),
        },
    )
    .expect("local pane opens");
    (pane, wakes)
}

#[test]
fn local_resize_from_preview_waits_for_repaint_before_publishing_and_times_out_cleanly() {
    let (pane, wakes) = open_local_pane(20, 6);
    // Initial split layout with bottom footer anchored at row 5.
    pane.push(b"Reply line 1\r\nReply line 2\x1b[5;1H> input\x1b[6;1Hbypass permissions");
    let deadline = Instant::now() + Duration::from_secs(5);
    while wakes.load(Ordering::SeqCst) == 0 {
        assert!(Instant::now() < deadline, "initial frame never published");
        std::thread::sleep(Duration::from_millis(2));
    }
    let _ = pane.frame();
    while pane.take_published().is_some() {}

    // Grow preview (simulating keyboard dismiss while server repaint is in flight).
    pane.set_preview_size(20, 10);
    let preview = pane.frame();
    while pane.take_published().is_some() {}
    assert_eq!((preview.cols, preview.rows), (20, 10));
    assert_eq!(row_str(&preview.changed[9]), "bypass permissions");

    // Standalone LOCAL_RESIZE to same (20, 10) must NOT immediately publish the
    // unrepainted 10-row frame where rows 6..9 are blank or jumped up.
    let wakes_before = wakes.load(Ordering::SeqCst);
    pane.resize(20, 10);
    std::thread::sleep(Duration::from_millis(30));
    assert_eq!(
        wakes.load(Ordering::SeqCst),
        wakes_before,
        "bare resize from matching preview must coalesce briefly for repaint bytes"
    );

    // Arrival of repaint bytes promptly publishes the single repainted authoritative frame.
    pane.push(b"\x1b[2J\x1b[1;1HReply line 1\x1b[9;1H> input\x1b[10;1Hsettled footer");
    let repaint_deadline = Instant::now() + Duration::from_secs(5);
    while wakes.load(Ordering::SeqCst) == wakes_before {
        assert!(
            Instant::now() < repaint_deadline,
            "repainted frame never published"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    let settled = pane.frame();
    while pane.take_published().is_some() {}
    assert_eq!((settled.cols, settled.rows), (20, 10));
    assert_eq!(row_str(&settled.changed[9]), "settled footer");

    // Fallback: if no remote repaint ever arrives (idle plain shell), the hold expires
    // cleanly so the authoritative frame still publishes.
    pane.set_preview_size(20, 12);
    let _ = pane.frame();
    while pane.take_published().is_some() {}
    let wakes_before_idle = wakes.load(Ordering::SeqCst);
    pane.resize(20, 12);
    let idle_deadline = Instant::now() + Duration::from_secs(2);
    while wakes.load(Ordering::SeqCst) == wakes_before_idle {
        assert!(
            Instant::now() < idle_deadline,
            "idle resize hold never timed out"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    let idle_settled = pane.frame();
    assert_eq!((idle_settled.cols, idle_settled.rows), (20, 12));
}

#[test]
fn all_blank_clear_frame_is_held_briefly_so_immediate_redraw_never_flashes_black() {
    let (pane, wakes) = open_local_pane(20, 6);
    pane.push(b"Reply line 1\r\nReply line 2");
    let deadline = Instant::now() + Duration::from_secs(5);
    while wakes.load(Ordering::SeqCst) == 0 {
        assert!(Instant::now() < deadline, "initial frame never published");
        std::thread::sleep(Duration::from_millis(2));
    }
    let _ = pane.frame();
    while pane.take_published().is_some() {}

    // Sudden clear screen mid-redraw must be held briefly so an immediate repaint skips black flash.
    let wakes_before_clear = wakes.load(Ordering::SeqCst);
    pane.push(b"\x1b[2J\x1b[H");
    std::thread::sleep(Duration::from_millis(35));
    assert_eq!(
        wakes.load(Ordering::SeqCst),
        wakes_before_clear,
        "all-blank clear frame must wait briefly before publishing"
    );

    // Repaint arrives before BLANK_HOLD expires -> publishes repainted screen directly.
    pane.push(b"repainted screen");
    let repaint_deadline = Instant::now() + Duration::from_secs(2);
    while wakes.load(Ordering::SeqCst) == wakes_before_clear {
        assert!(
            Instant::now() < repaint_deadline,
            "repainted frame never published"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    let repainted = pane.frame();
    while pane.take_published().is_some() {}
    assert_eq!(row_str(&repainted.changed[0]), "repainted screen");

    // Standalone clear with no follow-up output still publishes once BLANK_HOLD expires.
    let wakes_before_idle_clear = wakes.load(Ordering::SeqCst);
    pane.push(b"\x1b[2J\x1b[H");
    let clear_deadline = Instant::now() + Duration::from_secs(2);
    while wakes.load(Ordering::SeqCst) == wakes_before_idle_clear {
        assert!(
            Instant::now() < clear_deadline,
            "standalone clear frame never published after BLANK_HOLD"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    let cleared = pane.frame();
    assert_eq!(row_str(&cleared.changed[0]), "");
}

#[test]
fn pre_resize_output_in_same_pass_still_holds_preview_resize_until_repaint() {
    let (pane, wakes) = open_local_pane(20, 6);
    pane.push(b"Reply line 1\r\nReply line 2\x1b[5;1H> input\x1b[6;1Hbypass permissions");
    let deadline = Instant::now() + Duration::from_secs(5);
    while wakes.load(Ordering::SeqCst) == 0 {
        assert!(Instant::now() < deadline, "initial frame never published");
        std::thread::sleep(Duration::from_millis(2));
    }
    let _ = pane.frame();
    while pane.take_published().is_some() {}

    pane.set_preview_size(20, 10);
    let _ = pane.frame();
    while pane.take_published().is_some() {}

    // Live pre-resize output and LOCAL_RESIZE pushed back-to-back into the same
    // pane pass must still hold for incoming repaint bytes rather than letting
    // pre-resize bytes cancel RESIZE_HOLD.
    let wakes_before = wakes.load(Ordering::SeqCst);
    pane.push(b"live output before resize");
    pane.resize(20, 10);
    std::thread::sleep(Duration::from_millis(30));
    assert_eq!(
        wakes.load(Ordering::SeqCst),
        wakes_before,
        "pre-resize output in the same pass must not cancel RESIZE_HOLD"
    );

    pane.push(b"\x1b[2J\x1b[1;1HReply line 1\x1b[9;1H> input\x1b[10;1Hsettled footer");
    let repaint_deadline = Instant::now() + Duration::from_secs(5);
    while wakes.load(Ordering::SeqCst) == wakes_before {
        assert!(
            Instant::now() < repaint_deadline,
            "repainted frame never published"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    let settled = pane.frame();
    assert_eq!((settled.cols, settled.rows), (20, 10));
    assert_eq!(row_str(&settled.changed[9]), "settled footer");
}

#[test]
fn grow_preview_restores_pre_shrink_top_lines_when_scrollback_is_empty_or_duplicated() {
    let mut term = Terminal::new(24, 10, Options::default());
    let mut initial = Vec::new();
    for i in 1..=4 {
        initial.push(format!("older {i}"));
    }
    for i in 1..=5 {
        initial.push(format!("recent {i}"));
    }
    initial.push("esc to cancel   auto".to_owned());
    term.feed(initial.join("\r\n").as_bytes());
    let _ = term.frame();

    // Simulate keyboard up: resize from 10 to 6 rows (captures older 1..4 in pre_shrink_top),
    // then mosh full-screen redraws (`\x1b[2J`) push duplicated copies of the 6-row screen
    // into local scrollback so `history_above` contains `esc to cancel   auto`.
    term.resize(24, 6);
    let shrunk_screen = [
        "recent 1",
        "recent 2",
        "recent 3",
        "recent 4",
        "recent 5",
        "esc to cancel   auto",
    ]
    .join("\r\n");
    for _ in 0..2 {
        term.feed(b"\x1b[2J\x1b[H");
        term.feed(shrunk_screen.as_bytes());
    }
    let _ = term.frame();

    // Simulate keyboard dismiss: grow preview back from 6 to 10 rows.
    term.set_preview_size(24, 10);
    let preview = term.frame();
    let lines: Vec<String> = preview.changed.iter().map(row_str).collect();
    assert_eq!(
        lines,
        vec![
            "older 1",
            "older 2",
            "older 3",
            "older 4",
            "recent 1",
            "recent 2",
            "recent 3",
            "recent 4",
            "recent 5",
            "esc to cancel   auto",
        ],
        "grow preview should fill top from pre_shrink_top instead of leaving a middle black gap: {lines:?}"
    );
}

#[test]
fn sparse_single_row_clear_is_held_briefly_until_repaint_lands() {
    let (pane, wakes) = open_local_pane(24, 8);
    pane.push(
        b"line 1\r\nline 2\r\nline 3\r\nline 4\r\nline 5\r\nline 6\r\nline 7\r\n? for shortcuts",
    );
    let deadline = Instant::now() + Duration::from_secs(5);
    while wakes.load(Ordering::SeqCst) == 0 {
        assert!(Instant::now() < deadline, "initial frame never published");
        std::thread::sleep(Duration::from_millis(2));
    }
    let _ = pane.frame();
    while pane.take_published().is_some() {}

    // Clear screen leaving only 1 top row (`? for shortcuts`) and 7 black rows below.
    let wakes_before = wakes.load(Ordering::SeqCst);
    pane.push(b"\x1b[2J\x1b[H? for shortcuts");
    std::thread::sleep(Duration::from_millis(30));
    assert_eq!(
        wakes.load(Ordering::SeqCst),
        wakes_before,
        "collapsed 1-row clear frame must be held briefly rather than flashing mostly black immediately"
    );

    // Follow-up full repaint publishes right away once settled.
    pane.push(b"\x1b[2;1Hrepainted row 2\r\nrepainted row 3\r\nrepainted row 4");
    let repaint_deadline = Instant::now() + Duration::from_secs(5);
    while wakes.load(Ordering::SeqCst) == wakes_before {
        assert!(
            Instant::now() < repaint_deadline,
            "repainted frame never published"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    let repainted = pane.frame();
    while pane.take_published().is_some() {}
    assert_eq!(row_str(&repainted.changed[1]), "repainted row 2");

    // Standalone 1-row clear with no follow-up output still publishes once BLANK_HOLD expires.
    let wakes_before_idle = wakes.load(Ordering::SeqCst);
    pane.push(b"\x1b[2J\x1b[H? for shortcuts");
    let clear_deadline = Instant::now() + Duration::from_secs(2);
    while wakes.load(Ordering::SeqCst) == wakes_before_idle {
        assert!(
            Instant::now() < clear_deadline,
            "standalone 1-row clear never published after BLANK_HOLD"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    let cleared = pane.frame();
    assert_eq!(row_str(&cleared.changed[0]), "? for shortcuts");
    assert_eq!(row_str(&cleared.changed[1]), "");
}

#[test]
fn partial_bottom_redraw_on_full_screen_is_held_briefly_until_complete() {
    let (pane, wakes) = open_local_pane(24, 16);
    let full_lines: Vec<String> = (1..=16).map(|i| format!("full line {i}")).collect();
    pane.push(full_lines.join("\r\n").as_bytes());
    let deadline = Instant::now() + Duration::from_secs(5);
    while wakes.load(Ordering::SeqCst) == 0 {
        assert!(Instant::now() < deadline, "initial frame never published");
        std::thread::sleep(Duration::from_millis(2));
    }
    let _ = pane.frame();
    while pane.take_published().is_some() {}

    // Partial redraw clears and writes only top 5 rows (bottom 11 rows blank on a 16-row screen).
    let wakes_before = wakes.load(Ordering::SeqCst);
    let top_lines: Vec<String> = (1..=5).map(|i| format!("next top {i}")).collect();
    pane.push(format!("\x1b[H\x1b[J{}", top_lines.join("\r\n")).as_bytes());
    std::thread::sleep(Duration::from_millis(25));
    assert_eq!(
        wakes.load(Ordering::SeqCst),
        wakes_before,
        "partial top-only redraw on a full screen must be held briefly instead of flashing a blank lower half"
    );

    // Remaining bottom rows arrive right after and publish the complete screen at once.
    let rest_lines: Vec<String> = (6..=16).map(|i| format!("next bottom {i}")).collect();
    pane.push(format!("\r\n{}", rest_lines.join("\r\n")).as_bytes());
    let repaint_deadline = Instant::now() + Duration::from_secs(5);
    while wakes.load(Ordering::SeqCst) == wakes_before {
        assert!(
            Instant::now() < repaint_deadline,
            "completed full screen never published"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    let completed = pane.frame();
    while pane.take_published().is_some() {}
    assert_eq!(row_str(&completed.changed[15]), "next bottom 16");

    // If a program genuinely shortens output and stops sending, PARTIAL_REDRAW_HOLD still publishes.
    let wakes_before_short = wakes.load(Ordering::SeqCst);
    pane.push(format!("\x1b[H\x1b[J{}", top_lines.join("\r\n")).as_bytes());
    let hold_deadline = Instant::now() + Duration::from_secs(2);
    while wakes.load(Ordering::SeqCst) == wakes_before_short {
        assert!(
            Instant::now() < hold_deadline,
            "standalone shortened frame never published after PARTIAL_REDRAW_HOLD"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    let shortened = pane.frame();
    assert_eq!(row_str(&shortened.changed[4]), "next top 5");
    assert_eq!(row_str(&shortened.changed[15]), "");
}

#[test]
fn width_reflow_preview_skips_duplicated_mosh_history() {
    // Mosh landscape (120x22) -> portrait (69x50): repeated full-screen redraws in
    // scrollback must not produce duplicated replies or status bars when reflowing.
    let mut term = Terminal::new(120, 22, Options::default());
    let rule = "-".repeat(120);
    let status = format!("esc to cancel{}auto · Model", " ".repeat(90));
    let frame = [
        "line 1: unique conversation intro".to_owned(),
        "line 2: shared reply paragraph".to_owned(),
        "line 3: verification result OK".to_owned(),
        rule.clone(),
        "> input prompt".to_owned(),
        rule,
        status,
    ];
    for _ in 0..2 {
        term.feed(b"\x1b[2J\x1b[H");
        for (idx, row) in frame.iter().enumerate() {
            if idx > 0 {
                term.feed(b"\r\n");
            }
            term.feed(row.as_bytes());
        }
        // Push screen copy into scrollback via newlines before next full-screen redraw.
        for _ in 0..15 {
            term.feed(b"\r\n");
        }
        term.feed(b"\x1b[2J\x1b[H");
        for (idx, row) in frame.iter().enumerate() {
            if idx > 0 {
                term.feed(b"\r\n");
            }
            term.feed(row.as_bytes());
        }
    }
    let _ = term.frame();

    term.set_preview_size(69, 50);
    let preview = term.frame();
    let lines: Vec<String> = preview.changed.iter().map(row_str).collect();
    let joined = lines.join("\n");
    let status_hits = lines.iter().filter(|l| l.contains("esc to cancel")).count();
    let reply_hits = lines
        .iter()
        .filter(|l| l.contains("verification result OK"))
        .count();
    assert_eq!(
        status_hits, 1,
        "status bar must appear only once in reflow preview, got {status_hits}:\n{joined}"
    );
    assert_eq!(
        reply_hits, 1,
        "reply text must appear only once in reflow preview, got {reply_hits}:\n{joined}"
    );
    assert!(
        lines
            .iter()
            .rev()
            .take(2)
            .any(|l| l.contains("esc to cancel"))
            && lines.last().is_some_and(|l| l.contains("auto · Model")),
        "rule-split footer must anchor at bottom of portrait preview:\n{joined}"
    );
}

#[test]
fn two_row_collapsed_clear_is_held_briefly_until_repaint_lands() {
    let (pane, wakes) = open_local_pane(40, 22);
    let initial_lines: Vec<String> = (1..=12).map(|i| format!("initial line {i}")).collect();
    pane.push(initial_lines.join("\r\n").as_bytes());
    let deadline = Instant::now() + Duration::from_secs(5);
    while wakes.load(Ordering::SeqCst) == 0 {
        assert!(Instant::now() < deadline, "initial frame never published");
        std::thread::sleep(Duration::from_millis(2));
    }
    let _ = pane.frame();
    while pane.take_published().is_some() {}

    // Clear screen leaving 2 top rows (`auto · Model` + `? for shortcuts`) and 20 blank rows.
    let wakes_before = wakes.load(Ordering::SeqCst);
    pane.push(b"\x1b[2J\x1b[Hauto \xc2\xb7 Model\r\n? for shortcuts");
    std::thread::sleep(Duration::from_millis(30));
    assert_eq!(
        wakes.load(Ordering::SeqCst),
        wakes_before,
        "collapsed 2-row clear frame must be held briefly rather than flashing mostly black"
    );

    // Full replacement repaint publishes immediately.
    pane.push(b"\x1b[3;1Hlandscape row 3\r\nlandscape row 4\r\nlandscape row 5");
    let repaint_deadline = Instant::now() + Duration::from_secs(5);
    while wakes.load(Ordering::SeqCst) == wakes_before {
        assert!(
            Instant::now() < repaint_deadline,
            "repainted frame never published"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    let repainted = pane.frame();
    while pane.take_published().is_some() {}
    assert_eq!(row_str(&repainted.changed[2]), "landscape row 3");

    // Standalone 2-row clear with no follow-up output still publishes once BLANK_HOLD expires.
    let wakes_before_idle = wakes.load(Ordering::SeqCst);
    pane.push(b"\x1b[2J\x1b[Hauto \xc2\xb7 Model\r\n? for shortcuts");
    let clear_deadline = Instant::now() + Duration::from_secs(2);
    while wakes.load(Ordering::SeqCst) == wakes_before_idle {
        assert!(
            Instant::now() < clear_deadline,
            "standalone 2-row clear never published after BLANK_HOLD"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    let cleared = pane.frame();
    assert_eq!(row_str(&cleared.changed[0]), "auto · Model");
    assert_eq!(row_str(&cleared.changed[1]), "? for shortcuts");
    assert_eq!(row_str(&cleared.changed[2]), "");
}
