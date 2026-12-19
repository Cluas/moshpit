//! Non-destructive transition preview projection for keyboard moves and
//! orientation switches.
//!
//! Instead of resizing the live `wezterm_term::Terminal` before remote TUI
//! output catches up (or freezing a CPU-rendered screenshot over the screen),
//! [`project_frame`] projects the authoritative viewport and nearby scrollback
//! into a target grid size (`dst_cols × dst_rows`) in memory so Metal renders
//! the transition immediately without touching the emulator buffer.

use crate::{CursorView, DrawCell, Frame, FrameRow, ImageRun, cell_flags};

/// Projects an authoritative full [`Frame`] (plus any scrollback rows above
/// its viewport) into `(dst_cols, dst_rows)` without mutating the terminal.
pub(crate) fn project_frame(
    mut base: Frame,
    history_above: Vec<FrameRow>,
    pre_shrink_top: &[FrameRow],
    dst_cols: u16,
    dst_rows: u16,
    alt_screen: bool,
    blank: DrawCell,
) -> Frame {
    let dst_c = dst_cols.max(1) as usize;
    let dst_r = dst_rows.max(1) as usize;
    let src_c = base.cols.max(1) as usize;
    let src_r = base.rows.max(1) as usize;

    let src_view: Vec<FrameRow> = base.changed.into_iter().take(src_r).collect();

    let blank = clean_blank(blank, base.background);
    let default_bg = blank.bg;
    let cursor_row_in_view = base.cursor.visible.then_some(base.cursor.row as usize);

    let (projected_rows, mapped_cursor) = if alt_screen {
        project_alt_screen(&src_view, dst_c, dst_r, base.cursor, default_bg, blank)
    } else if dst_c == src_c {
        project_same_width(
            &src_view,
            &history_above,
            pre_shrink_top,
            dst_c,
            dst_r,
            base.cursor,
            cursor_row_in_view,
            default_bg,
            blank,
        )
    } else {
        project_reflowed(
            &src_view,
            &history_above,
            dst_c,
            dst_r,
            base.cursor,
            cursor_row_in_view,
            default_bg,
            blank,
        )
    };

    let mut out_rows = Vec::with_capacity(dst_r);
    for (i, mut row) in projected_rows.into_iter().take(dst_r).enumerate() {
        row.row = i as u16;
        out_rows.push(row);
    }
    while out_rows.len() < dst_r {
        out_rows.push(empty_row(out_rows.len() as u16, dst_c, blank));
    }

    base.cols = dst_cols.max(1);
    base.rows = dst_rows.max(1);
    base.full = true;
    base.shift = 0;
    base.changed = out_rows;
    base.cursor = mapped_cursor;
    base
}

fn clean_blank(mut blank: DrawCell, background: u32) -> DrawCell {
    blank.ch = ' ' as u32;
    blank.extra_at = 0;
    blank.extra = 0;
    blank.flags = 0;
    blank.bg = background;
    blank.link = 0;
    blank
}

fn empty_row(row: u16, cols: usize, blank: DrawCell) -> FrameRow {
    FrameRow {
        row,
        wrapped: false,
        cells: vec![blank; cols],
        extra: Vec::new(),
        images: Vec::new(),
    }
}

/// True when `row` carries no text, attributes, links, custom background, or images.
fn is_row_blank(row: &FrameRow, default_bg: u32) -> bool {
    if !row.images.is_empty() {
        return false;
    }
    const VISIBLE_FLAGS: u16 = cell_flags::WIDE
        | cell_flags::SPACER
        | cell_flags::UNDERLINE
        | cell_flags::DOUBLE_UNDERLINE
        | cell_flags::UNDERCURL
        | cell_flags::DOTTED_UNDERLINE
        | cell_flags::DASHED_UNDERLINE
        | cell_flags::STRIKEOUT
        | cell_flags::SELECTED
        | cell_flags::MATCH
        | cell_flags::LINK;
    row.cells.iter().all(|c| {
        (c.ch == ' ' as u32 || c.ch == 0)
            && c.extra == 0
            && (c.flags & VISIBLE_FLAGS) == 0
            && c.bg == default_bg
    })
}

/// True when `row` is a full/mostly-full horizontal rule (`────`, `━━━━`, `════`, `----`).
fn is_horizontal_rule(row: &FrameRow, default_bg: u32) -> Option<DrawCell> {
    if row.wrapped || !row.images.is_empty() || row.cells.is_empty() {
        return None;
    }
    let mut template: Option<DrawCell> = None;
    let mut rule_cells = 0usize;
    let mut trailing_blank = false;
    for &cell in &row.cells {
        let is_space =
            (cell.ch == ' ' as u32 || cell.ch == 0) && cell.extra == 0 && cell.bg == default_bg;
        if is_space {
            trailing_blank = true;
            continue;
        }
        if trailing_blank
            || cell.extra > 0
            || (cell.flags & (cell_flags::WIDE | cell_flags::SPACER)) != 0
        {
            return None;
        }
        let c = char::from_u32(cell.ch)?;
        if !matches!(c, '─' | '━' | '═' | '-' | '╌' | '╍' | '┄' | '┅') {
            return None;
        }
        if let Some(first) = template {
            if first.ch != cell.ch {
                return None;
            }
        } else {
            template = Some(cell);
        }
        rule_cells += 1;
    }
    let first = template?;
    // Require the divider to occupy a meaningful span so short inline dashes aren't stretched.
    let threshold = (row.cells.len() / 2).max(4);
    (rule_cells >= threshold).then_some(first)
}

/// Crops or pads a single row to `dst_cols` without splitting wide CJK cells.
fn crop_or_pad_row(
    src: &FrameRow,
    dst_cols: usize,
    default_bg: u32,
    blank: DrawCell,
    cursor_col: Option<usize>,
) -> (FrameRow, Option<usize>) {
    if dst_cols == src.cells.len() {
        let mut out = src.clone();
        out.wrapped = false;
        return (out, cursor_col.map(|c| c.min(dst_cols.saturating_sub(1))));
    }
    if let Some(rule_cell) = is_horizontal_rule(src, default_bg) {
        let mut cells = vec![rule_cell; dst_cols];
        for c in &mut cells {
            c.extra = 0;
            c.extra_at = 0;
        }
        return (
            FrameRow {
                row: src.row,
                wrapped: false,
                cells,
                extra: Vec::new(),
                images: Vec::new(),
            },
            cursor_col.map(|c| c.min(dst_cols.saturating_sub(1))),
        );
    }

    let mut cells = Vec::with_capacity(dst_cols);
    let take = src.cells.len().min(dst_cols);
    cells.extend_from_slice(&src.cells[..take]);
    if take == dst_cols
        && dst_cols < src.cells.len()
        && let Some(last) = cells.last_mut()
        && (last.flags & cell_flags::WIDE) != 0
    {
        // Don't leave the first half of a wide cell without its spacer at the right edge.
        let mut pad = blank;
        pad.bg = last.bg;
        *last = pad;
    }
    while cells.len() < dst_cols {
        cells.push(blank);
    }

    let images: Vec<ImageRun> = src
        .images
        .iter()
        .filter_map(|run| {
            let start = run.col as usize;
            if start >= dst_cols || run.cols == 0 {
                return None;
            }
            let end = (start + run.cols as usize).min(dst_cols);
            let kept = end - start;
            let mut clipped = *run;
            if kept < run.cols as usize {
                let frac = kept as f32 / run.cols as f32;
                clipped.right = run.left + (run.right - run.left) * frac;
                clipped.cols = kept as u16;
            }
            Some(clipped)
        })
        .collect();

    let mapped_col = cursor_col.map(|c| {
        let clamped = c.min(dst_cols.saturating_sub(1));
        if (cells[clamped].flags & cell_flags::SPACER) != 0 && clamped > 0 {
            clamped - 1
        } else {
            clamped
        }
    });

    (
        FrameRow {
            row: src.row,
            wrapped: false,
            cells,
            extra: src.extra.clone(),
            images,
        },
        mapped_col,
    )
}

/// Detects a top section + blank spacer gap (>= 2 blank rows) + bottom sticky footer
/// (e.g. Claude Code / Codex chat + input box + permissions status bar).
#[derive(Debug, Clone, Copy)]
struct SplitLayout {
    top_end: usize,
    footer_start: usize,
    footer_end: usize,
}

fn detect_split(
    rows: &[FrameRow],
    cursor_row: Option<usize>,
    dst_rows: usize,
    default_bg: u32,
) -> Option<SplitLayout> {
    if rows.is_empty() {
        return None;
    }
    let last_non_blank = (0..rows.len())
        .rev()
        .find(|&r| !is_row_blank(&rows[r], default_bg))?;
    let footer_end = match cursor_row {
        Some(cr) if cr < rows.len() => last_non_blank.max(cr),
        _ => last_non_blank,
    };

    // Require the footer to sit near the bottom of the current screen or under a clear gap.
    let mut blank_run = 0usize;
    let mut r = footer_end;
    let max_footer = dst_rows.clamp(3, 12);
    loop {
        if !is_row_blank(&rows[r], default_bg) {
            blank_run = 0;
        } else {
            blank_run += 1;
            if blank_run >= 2 {
                let footer_start = (r + blank_run).min(footer_end);
                let footer_len = footer_end - footer_start + 1;
                if footer_len <= max_footer
                    && let Some(top_end) =
                        (0..r).rev().find(|&k| !is_row_blank(&rows[k], default_bg))
                {
                    return Some(SplitLayout {
                        top_end,
                        footer_start,
                        footer_end,
                    });
                }
                return None;
            }
        }
        if r == 0 {
            break;
        }
        r -= 1;
    }
    None
}

fn row_normalized_text(row: &FrameRow) -> String {
    let mut s = String::new();
    for cell in &row.cells {
        if (cell.flags & cell_flags::SPACER) != 0 {
            continue;
        }
        if let Some(ch) = char::from_u32(cell.ch) {
            s.push(ch);
        }
    }
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn history_duplicates_screen(
    src: &[FrameRow],
    history_above: &[FrameRow],
    default_bg: u32,
) -> bool {
    let visible_lines: Vec<String> = src
        .iter()
        .filter(|row| {
            !is_row_blank(row, default_bg) && is_horizontal_rule(row, default_bg).is_none()
        })
        .map(row_normalized_text)
        .filter(|text| text.chars().count() >= 8)
        .collect();
    let Some(last_line) = visible_lines.last() else {
        return false;
    };
    let mut candidates: Vec<&String> = visible_lines.iter().rev().take(3).collect();
    if visible_lines.len() > 3 {
        let mid_end = visible_lines.len() - 3;
        for line in visible_lines[..mid_end].iter().take(2) {
            candidates.push(line);
        }
    }
    let history_lines: Vec<String> = history_above
        .iter()
        .filter(|row| {
            !is_row_blank(row, default_bg) && is_horizontal_rule(row, default_bg).is_none()
        })
        .map(row_normalized_text)
        .filter(|text| text.chars().count() >= 8)
        .collect();
    if history_lines.iter().any(|h| h == last_line) {
        return true;
    }
    let matches = candidates
        .iter()
        .filter(|c| history_lines.iter().any(|h| h == **c))
        .count();
    matches >= 2
}

fn detect_rule_split(
    rows: &[FrameRow],
    cursor_row: Option<usize>,
    dst_rows: usize,
    default_bg: u32,
) -> Option<SplitLayout> {
    let last_non_blank = (0..rows.len())
        .rev()
        .find(|&r| !is_row_blank(&rows[r], default_bg))?;
    let footer_end = match cursor_row {
        Some(cr) if cr < rows.len() => last_non_blank.max(cr),
        _ => last_non_blank,
    };
    let max_footer = dst_rows.clamp(3, 12);
    let min_start = (footer_end + 1).saturating_sub(max_footer).max(1);
    let footer_start =
        (min_start..footer_end).find(|&r| is_horizontal_rule(&rows[r], default_bg).is_some())?;
    let top_end = (0..footer_start)
        .rev()
        .find(|&k| !is_row_blank(&rows[k], default_bg))?;
    Some(SplitLayout {
        top_end,
        footer_start,
        footer_end,
    })
}

fn map_cursor(
    mut cursor: CursorView,
    col: usize,
    row: Option<usize>,
    dst_rows: usize,
) -> CursorView {
    match row {
        Some(r) if r < dst_rows => {
            cursor.row = r as u16;
            cursor.col = col as u16;
        }
        _ => {
            cursor.visible = false;
        }
    }
    cursor
}

#[allow(clippy::too_many_arguments)]
fn push_cropped_range(
    out: &mut Vec<FrameRow>,
    src: &[FrameRow],
    range: std::ops::Range<usize>,
    dst_cols: usize,
    cursor_row: Option<usize>,
    cursor_col: usize,
    mapped_row: &mut Option<usize>,
    mapped_col: &mut usize,
    default_bg: u32,
    blank: DrawCell,
) {
    let start = range.start;
    for (offset, src_row) in src[range].iter().enumerate() {
        let r = start + offset;
        let cur = (cursor_row == Some(r)).then_some(cursor_col);
        let (row, col) = crop_or_pad_row(src_row, dst_cols, default_bg, blank, cur);
        if let Some(c) = col {
            *mapped_row = Some(out.len());
            *mapped_col = c;
        }
        out.push(row);
    }
}

fn project_alt_screen(
    src: &[FrameRow],
    dst_cols: usize,
    dst_rows: usize,
    cursor: CursorView,
    default_bg: u32,
    blank: DrawCell,
) -> (Vec<FrameRow>, CursorView) {
    let cursor_row = cursor.visible.then_some(cursor.row as usize);
    let cursor_col = cursor.col as usize;
    let src_len = src.len();
    if src_len == 0 {
        return (Vec::new(), map_cursor(cursor, 0, None, dst_rows));
    }

    if let Some(split) = detect_split(src, cursor_row, dst_rows, default_bg) {
        return assemble_split(
            src, split, dst_cols, dst_rows, cursor, cursor_row, default_bg, blank,
        );
    }

    let mut out = Vec::with_capacity(dst_rows);
    let mut mapped_row = None;
    let mut mapped_col = cursor_col.min(dst_cols.saturating_sub(1));

    // Without a blank gap, keep bottom status line (if any) + top/cursor window.
    let has_bottom_bar = src_len > dst_rows && !is_row_blank(&src[src_len - 1], default_bg);
    if has_bottom_bar && dst_rows >= 2 {
        let top_budget = dst_rows - 1;
        let start = cursor_row
            .filter(|&cr| cr < src_len - 1)
            .map(|cr| (cr + 1).saturating_sub(top_budget))
            .unwrap_or(0);
        let end = (start + top_budget).min(src_len - 1);
        push_cropped_range(
            &mut out,
            src,
            start..end,
            dst_cols,
            cursor_row,
            cursor_col,
            &mut mapped_row,
            &mut mapped_col,
            default_bg,
            blank,
        );
        while out.len() < top_budget {
            out.push(empty_row(out.len() as u16, dst_cols, blank));
        }
        push_cropped_range(
            &mut out,
            src,
            (src_len - 1)..src_len,
            dst_cols,
            cursor_row,
            cursor_col,
            &mut mapped_row,
            &mut mapped_col,
            default_bg,
            blank,
        );
    } else {
        let start = cursor_row
            .map(|cr| (cr + 1).saturating_sub(dst_rows))
            .unwrap_or(0)
            .min(src_len.saturating_sub(dst_rows));
        let end = (start + dst_rows).min(src_len);
        push_cropped_range(
            &mut out,
            src,
            start..end,
            dst_cols,
            cursor_row,
            cursor_col,
            &mut mapped_row,
            &mut mapped_col,
            default_bg,
            blank,
        );
    }

    (out, map_cursor(cursor, mapped_col, mapped_row, dst_rows))
}

#[allow(clippy::too_many_arguments)]
fn project_same_width(
    src: &[FrameRow],
    history_above: &[FrameRow],
    pre_shrink_top: &[FrameRow],
    dst_cols: usize,
    dst_rows: usize,
    cursor: CursorView,
    cursor_row: Option<usize>,
    default_bg: u32,
    blank: DrawCell,
) -> (Vec<FrameRow>, CursorView) {
    let cursor_col = (cursor.col as usize).min(dst_cols.saturating_sub(1));
    let src_len = src.len();
    let last_non_blank = (0..src_len)
        .rev()
        .find(|&r| !is_row_blank(&src[r], default_bg));
    let bottom_content = match (last_non_blank, cursor_row) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (a, b) => a.or(b),
    };

    // Shrinking: check for sticky footer split first; otherwise anchor bottom if overflow.
    if dst_rows <= src_len {
        if let Some(split) = detect_split(src, cursor_row, dst_rows, default_bg) {
            return assemble_split(
                src, split, dst_cols, dst_rows, cursor, cursor_row, default_bg, blank,
            );
        }
        let anchor_end = bottom_content.map_or(0, |b| b + 1);
        if anchor_end <= dst_rows {
            let out = src[..dst_rows.min(src_len)].to_vec();
            let mapped = cursor_row.filter(|&r| r < dst_rows);
            return (out, map_cursor(cursor, cursor_col, mapped, dst_rows));
        }
        let start = anchor_end - dst_rows;
        let out = src[start..anchor_end].to_vec();
        let mapped = cursor_row
            .and_then(|r| r.checked_sub(start))
            .filter(|&r| r < dst_rows);
        return (out, map_cursor(cursor, cursor_col, mapped, dst_rows));
    }

    // Growing vertically:
    let duplicated_history =
        !history_above.is_empty() && history_duplicates_screen(src, history_above, default_bg);
    let effective_history: &[FrameRow] = if !history_above.is_empty() && !duplicated_history {
        history_above
    } else if !pre_shrink_top.is_empty()
        && !history_duplicates_screen(src, pre_shrink_top, default_bg)
    {
        pre_shrink_top
    } else {
        &[]
    };

    if !effective_history.is_empty()
        && bottom_content.is_some_and(|b| b + 1 >= src_len.saturating_sub(1))
    {
        let extra = dst_rows - src_len;
        let pull = extra.min(effective_history.len());
        let mut out = Vec::with_capacity(dst_rows);
        let h_start = effective_history.len() - pull;
        for row in &effective_history[h_start..] {
            out.push(crop_or_pad_row(row, dst_cols, default_bg, blank, None).0);
        }
        let shift_down = out.len();
        out.extend_from_slice(src);
        let mapped = cursor_row.map(|r| r + shift_down);
        return (out, map_cursor(cursor, cursor_col, mapped, dst_rows));
    }

    // 1. If split (top conversation + blank gap + sticky footer), keep top at top & footer at bottom.
    if let Some(split) = detect_split(src, cursor_row, dst_rows, default_bg) {
        return assemble_split(
            src, split, dst_cols, dst_rows, cursor, cursor_row, default_bg, blank,
        );
    }

    if duplicated_history
        && let Some(split) = detect_rule_split(src, cursor_row, dst_rows, default_bg)
    {
        return assemble_split(
            src, split, dst_cols, dst_rows, cursor, cursor_row, default_bg, blank,
        );
    }

    let mut out = Vec::with_capacity(dst_rows);
    out.extend_from_slice(src);
    (out, map_cursor(cursor, cursor_col, cursor_row, dst_rows))
}

#[allow(clippy::too_many_arguments)]
fn assemble_split(
    src: &[FrameRow],
    split: SplitLayout,
    dst_cols: usize,
    dst_rows: usize,
    cursor: CursorView,
    cursor_row: Option<usize>,
    default_bg: u32,
    blank: DrawCell,
) -> (Vec<FrameRow>, CursorView) {
    let cursor_col = cursor.col as usize;
    let footer_len = split.footer_end - split.footer_start + 1;
    let top_budget = dst_rows.saturating_sub(footer_len);
    let top_available = split.top_end + 1;
    let top_start = top_available.saturating_sub(top_budget);

    let mut out = Vec::with_capacity(dst_rows);
    let mut mapped_row = None;
    let mut mapped_col = cursor_col.min(dst_cols.saturating_sub(1));
    push_cropped_range(
        &mut out,
        src,
        top_start..top_available,
        dst_cols,
        cursor_row,
        cursor_col,
        &mut mapped_row,
        &mut mapped_col,
        default_bg,
        blank,
    );
    while out.len() < top_budget {
        out.push(empty_row(out.len() as u16, dst_cols, blank));
    }
    push_cropped_range(
        &mut out,
        src,
        split.footer_start..(split.footer_end + 1),
        dst_cols,
        cursor_row,
        cursor_col,
        &mut mapped_row,
        &mut mapped_col,
        default_bg,
        blank,
    );
    (out, map_cursor(cursor, mapped_col, mapped_row, dst_rows))
}

#[allow(clippy::too_many_arguments)]
fn reflow_split(
    src: &[FrameRow],
    split: SplitLayout,
    dst_cols: usize,
    dst_rows: usize,
    cursor: CursorView,
    cursor_row: Option<usize>,
    default_bg: u32,
    blank: DrawCell,
) -> (Vec<FrameRow>, CursorView) {
    let top_slice = &src[..=split.top_end];
    let footer_slice = &src[split.footer_start..=split.footer_end];
    let top_cursor = cursor_row.filter(|&r| r <= split.top_end);
    let footer_cursor = cursor_row
        .filter(|&r| r >= split.footer_start && r <= split.footer_end)
        .map(|r| r - split.footer_start);

    let (mut reflowed_top, top_mapped) = reflow_slice(
        top_slice,
        dst_cols,
        default_bg,
        blank,
        top_cursor.map(|r| (r, cursor.col as usize)),
    );
    let (reflowed_footer, footer_mapped) = reflow_slice(
        footer_slice,
        dst_cols,
        default_bg,
        blank,
        footer_cursor.map(|r| (r, cursor.col as usize)),
    );

    let footer_len = reflowed_footer.len().min(dst_rows);
    let footer_take_start = reflowed_footer.len() - footer_len;
    let top_budget = dst_rows.saturating_sub(footer_len);
    let top_start = reflowed_top.len().saturating_sub(top_budget);

    let mut out = Vec::with_capacity(dst_rows);
    out.extend(reflowed_top.drain(top_start..));
    while out.len() < top_budget {
        out.push(empty_row(out.len() as u16, dst_cols, blank));
    }
    out.extend(reflowed_footer.into_iter().skip(footer_take_start));

    let mapped = match (top_mapped, footer_mapped) {
        (Some((r, c)), _) => r
            .checked_sub(top_start)
            .filter(|&nr| nr < top_budget)
            .map(|nr| (nr, c)),
        (_, Some((r, c))) => r
            .checked_sub(footer_take_start)
            .map(|nr| (top_budget + nr, c)),
        (None, None) => None,
    };
    let mapped_cursor = match mapped {
        Some((r, c)) => map_cursor(cursor, c, Some(r), dst_rows),
        None => map_cursor(cursor, 0, None, dst_rows),
    };
    (out, mapped_cursor)
}

#[allow(clippy::too_many_arguments)]
fn project_reflowed(
    src: &[FrameRow],
    history_above: &[FrameRow],
    dst_cols: usize,
    dst_rows: usize,
    cursor: CursorView,
    cursor_row: Option<usize>,
    default_bg: u32,
    blank: DrawCell,
) -> (Vec<FrameRow>, CursorView) {
    if let Some(split) = detect_split(src, cursor_row, dst_rows, default_bg) {
        return reflow_split(
            src, split, dst_cols, dst_rows, cursor, cursor_row, default_bg, blank,
        );
    }

    let duplicated_history =
        !history_above.is_empty() && history_duplicates_screen(src, history_above, default_bg);
    if duplicated_history
        && let Some(split) = detect_rule_split(src, cursor_row, dst_rows, default_bg)
    {
        return reflow_split(
            src, split, dst_cols, dst_rows, cursor, cursor_row, default_bg, blank,
        );
    }

    // Trim trailing blank lines at bottom of viewport so reflow doesn't push real text above.
    let last_non_blank = (0..src.len())
        .rev()
        .find(|&r| !is_row_blank(&src[r], default_bg));
    let view_end = match (last_non_blank, cursor_row) {
        (Some(a), Some(b)) => a.max(b) + 1,
        (Some(a), None) => a + 1,
        (None, Some(b)) => b + 1,
        (None, None) => 0,
    };

    let effective_history = if duplicated_history {
        &[]
    } else {
        history_above
    };
    let mut combined = Vec::with_capacity(effective_history.len() + view_end);
    combined.extend_from_slice(effective_history);
    combined.extend_from_slice(&src[..view_end.min(src.len())]);

    let anchor = cursor_row
        .filter(|&r| r < view_end)
        .map(|r| (effective_history.len() + r, cursor.col as usize));
    let (mut reflowed, mapped) = reflow_slice(&combined, dst_cols, default_bg, blank, anchor);

    let start = reflowed.len().saturating_sub(dst_rows);
    let out: Vec<FrameRow> = reflowed.drain(start..).collect();
    let mapped_cursor = match mapped {
        Some((r, c)) => map_cursor(
            cursor,
            c,
            r.checked_sub(start).filter(|&nr| nr < dst_rows),
            dst_rows,
        ),
        None => map_cursor(cursor, 0, None, dst_rows),
    };
    (out, mapped_cursor)
}

#[derive(Clone)]
struct Atom {
    cell: DrawCell,
    extra: Vec<u32>,
    spacer: Option<DrawCell>,
    width: usize,
    is_anchor: bool,
}

fn reflow_slice(
    rows: &[FrameRow],
    dst_cols: usize,
    default_bg: u32,
    blank: DrawCell,
    anchor: Option<(usize, usize)>,
) -> (Vec<FrameRow>, Option<(usize, usize)>) {
    if rows.is_empty() {
        return (Vec::new(), None);
    }

    let mut out: Vec<FrameRow> = Vec::new();
    let mut mapped: Option<(usize, usize)> = None;
    let mut i = 0;

    while i < rows.len() {
        let line_start = i;
        while i + 1 < rows.len() && rows[i].wrapped {
            i += 1;
        }
        let line_end = i;
        i += 1;

        // Single physical row that is a pure horizontal divider: stretch/crop cleanly in 1 row.
        if line_start == line_end && is_horizontal_rule(&rows[line_start], default_bg).is_some() {
            let cur = anchor.and_then(|(r, c)| (r == line_start).then_some(c));
            let (cropped, mapped_col) =
                crop_or_pad_row(&rows[line_start], dst_cols, default_bg, blank, cur);
            if let Some(c) = mapped_col {
                mapped = Some((out.len(), c));
            }
            out.push(cropped);
            continue;
        }

        // Assemble logical atoms across wrapped physical rows, keeping only up to last visible
        // cell or anchor position on the final row.
        let anchor_on_line = anchor.filter(|(r, _)| *r >= line_start && *r <= line_end);
        let mut atoms: Vec<Atom> = Vec::new();
        for (offset, row) in rows[line_start..=line_end].iter().enumerate() {
            let phys_idx = line_start + offset;
            let is_last = phys_idx == line_end;
            let anchor_col_here = anchor_on_line.and_then(|(r, c)| (r == phys_idx).then_some(c));

            let mut limit = row.cells.len();
            if is_last {
                let last_visible = row
                    .cells
                    .iter()
                    .rposition(|c| !is_cell_blank(c, default_bg))
                    .map_or(0, |k| k + 1);
                let anchor_need = anchor_col_here.map_or(0, |c| (c + 1).min(row.cells.len()));
                limit = last_visible.max(anchor_need);
            }

            let mut c = 0;
            while c < limit {
                let cell = row.cells[c];
                if (cell.flags & cell_flags::SPACER) != 0 {
                    c += 1;
                    continue;
                }
                let wide = (cell.flags & cell_flags::WIDE) != 0;
                let width = if wide && dst_cols >= 2 { 2 } else { 1 };
                let spacer = (wide && c + 1 < row.cells.len()).then(|| row.cells[c + 1]);
                let is_anchor = anchor_col_here.is_some_and(|ac| ac == c || (wide && ac == c + 1));
                let mut cell_extra = Vec::new();
                if cell.extra > 0 {
                    let s = cell.extra_at as usize;
                    let e = s + cell.extra as usize;
                    if e <= row.extra.len() {
                        cell_extra.extend_from_slice(&row.extra[s..e]);
                    }
                }
                let mut clean_cell = cell;
                if width == 1 && wide {
                    clean_cell.flags &= !cell_flags::WIDE;
                }
                atoms.push(Atom {
                    cell: clean_cell,
                    extra: cell_extra,
                    spacer,
                    width,
                    is_anchor,
                });
                c += if wide { 2 } else { 1 };
            }
        }

        if atoms.is_empty() {
            if anchor_on_line.is_some() {
                mapped = Some((out.len(), 0));
            }
            out.push(empty_row(out.len() as u16, dst_cols, blank));
            continue;
        }

        let mut cur_cells: Vec<DrawCell> = Vec::with_capacity(dst_cols);
        let mut cur_extra: Vec<u32> = Vec::new();

        for (idx, atom) in atoms.into_iter().enumerate() {
            if cur_cells.len() + atom.width > dst_cols && !cur_cells.is_empty() {
                while cur_cells.len() < dst_cols {
                    cur_cells.push(blank);
                }
                out.push(FrameRow {
                    row: out.len() as u16,
                    wrapped: true,
                    cells: std::mem::replace(&mut cur_cells, Vec::with_capacity(dst_cols)),
                    extra: std::mem::take(&mut cur_extra),
                    images: Vec::new(),
                });
            }
            if atom.is_anchor {
                mapped = Some((out.len(), cur_cells.len()));
            }
            let mut cell = atom.cell;
            if atom.extra.is_empty() {
                cell.extra_at = 0;
                cell.extra = 0;
            } else {
                cell.extra_at = cur_extra.len() as u32;
                cell.extra = atom.extra.len() as u16;
                cur_extra.extend_from_slice(&atom.extra);
            }
            cur_cells.push(cell);
            if atom.width == 2 {
                let mut sp = atom.spacer.unwrap_or(cell);
                sp.ch = ' ' as u32;
                sp.extra_at = 0;
                sp.extra = 0;
                sp.flags = (cell.flags & !cell_flags::WIDE) | cell_flags::SPACER;
                cur_cells.push(sp);
            }
            let _ = idx;
        }

        while cur_cells.len() < dst_cols {
            cur_cells.push(blank);
        }
        out.push(FrameRow {
            row: out.len() as u16,
            wrapped: false,
            cells: cur_cells,
            extra: cur_extra,
            images: Vec::new(),
        });
    }

    (out, mapped)
}

fn is_cell_blank(cell: &DrawCell, default_bg: u32) -> bool {
    const VISIBLE_FLAGS: u16 = cell_flags::WIDE
        | cell_flags::SPACER
        | cell_flags::UNDERLINE
        | cell_flags::DOUBLE_UNDERLINE
        | cell_flags::UNDERCURL
        | cell_flags::DOTTED_UNDERLINE
        | cell_flags::DASHED_UNDERLINE
        | cell_flags::STRIKEOUT
        | cell_flags::SELECTED
        | cell_flags::MATCH
        | cell_flags::LINK;
    (cell.ch == ' ' as u32 || cell.ch == 0)
        && cell.extra == 0
        && (cell.flags & VISIBLE_FLAGS) == 0
        && cell.bg == default_bg
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cell(ch: char) -> DrawCell {
        DrawCell {
            ch: ch as u32,
            fg: 0xEEEEEE,
            bg: 0x101010,
            underline: u32::MAX,
            ..DrawCell::default()
        }
    }

    fn blank() -> DrawCell {
        cell(' ')
    }

    fn make_row(row: u16, text: &str, cols: usize, wrapped: bool) -> FrameRow {
        let mut cells = vec![blank(); cols];
        let mut c = 0;
        for ch in text.chars() {
            let wide = !ch.is_ascii() && ch != '─';
            if wide {
                if c + 1 >= cols {
                    break;
                }
                let mut left = cell(ch);
                left.flags |= cell_flags::WIDE;
                let mut right = cell(' ');
                right.flags |= cell_flags::SPACER;
                cells[c] = left;
                cells[c + 1] = right;
                c += 2;
            } else {
                if c >= cols {
                    break;
                }
                cells[c] = cell(ch);
                c += 1;
            }
        }
        FrameRow {
            row,
            wrapped,
            cells,
            extra: Vec::new(),
            images: Vec::new(),
        }
    }

    fn row_text(row: &FrameRow) -> String {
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
    fn split_layout_keeps_top_and_sticky_footer_when_shrinking_and_growing() {
        let cols = 20;
        let rows = 10;
        let mut changed = Vec::new();
        changed.push(make_row(0, "Assistant reply", cols, false));
        changed.push(make_row(1, "Second line", cols, false));
        for r in 2..=6 {
            changed.push(make_row(r as u16, "", cols, false));
        }
        changed.push(make_row(7, &"-".repeat(cols), cols, false));
        changed.push(make_row(8, "> hello", cols, false));
        changed.push(make_row(9, "bypass perms", cols, false));

        let frame = Frame {
            cols: cols as u16,
            rows: rows as u16,
            full: true,
            changed,
            cursor: CursorView {
                col: 7,
                row: 8,
                visible: true,
                ..CursorView::default()
            },
            background: 0x101010,
            ..Frame::default()
        };

        // Keyboard up: shrink from 10 to 6 rows -> top stays, blank gap collapses, footer hugs bottom.
        let shrunk = project_frame(frame.clone(), Vec::new(), &[], 20, 6, false, blank());
        assert_eq!(shrunk.rows, 6);
        assert_eq!(row_text(&shrunk.changed[0]), "Assistant reply");
        assert_eq!(row_text(&shrunk.changed[1]), "Second line");
        assert_eq!(row_text(&shrunk.changed[2]), "");
        assert_eq!(row_text(&shrunk.changed[3]), "-".repeat(cols));
        assert_eq!(row_text(&shrunk.changed[4]), "> hello");
        assert_eq!(row_text(&shrunk.changed[5]), "bypass perms");
        assert!(shrunk.cursor.visible);
        assert_eq!((shrunk.cursor.col, shrunk.cursor.row), (7, 4));

        // Keyboard down: grow from 10 to 13 rows -> footer pins to row 10..=12, gap expands.
        let grown = project_frame(frame, Vec::new(), &[], 20, 13, false, blank());
        assert_eq!(grown.rows, 13);
        assert_eq!(row_text(&grown.changed[0]), "Assistant reply");
        assert_eq!(row_text(&grown.changed[10]), "-".repeat(cols));
        assert_eq!(row_text(&grown.changed[11]), "> hello");
        assert_eq!(row_text(&grown.changed[12]), "bypass perms");
        assert_eq!((grown.cursor.col, grown.cursor.row), (7, 11));
    }

    #[test]
    fn dense_main_screen_pulls_scrollback_on_grow_and_anchors_bottom_on_shrink() {
        let cols = 16;
        let history = vec![
            make_row(0, "hist-0", cols, false),
            make_row(1, "hist-1", cols, false),
        ];
        let changed = vec![
            make_row(0, "line-2", cols, false),
            make_row(1, "line-3", cols, false),
            make_row(2, "line-4", cols, false),
            make_row(3, "$ prompt", cols, false),
        ];
        let frame = Frame {
            cols: cols as u16,
            rows: 4,
            full: true,
            changed,
            cursor: CursorView {
                col: 8,
                row: 3,
                visible: true,
                ..CursorView::default()
            },
            background: 0x101010,
            ..Frame::default()
        };

        let grown = project_frame(frame.clone(), history, &[], 16, 6, false, blank());
        assert_eq!(
            grown.changed.iter().map(row_text).collect::<Vec<_>>(),
            vec!["hist-0", "hist-1", "line-2", "line-3", "line-4", "$ prompt"]
        );
        assert_eq!((grown.cursor.col, grown.cursor.row), (8, 5));

        let shrunk = project_frame(frame, Vec::new(), &[], 16, 2, false, blank());
        assert_eq!(
            shrunk.changed.iter().map(row_text).collect::<Vec<_>>(),
            vec!["line-4", "$ prompt"]
        );
        assert_eq!((shrunk.cursor.col, shrunk.cursor.row), (8, 1));
    }

    #[test]
    fn rotation_reflows_wrapped_cjk_without_splitting_wide_cells() {
        // Width 6 -> "你好world" wraps cleanly at col 4 (two CJK chars = 4 cells) or 6 ("你好wo", "rld").
        let r0 = make_row(0, "你好wo", 6, true);
        let r1 = make_row(1, "rld", 6, false);
        let frame = Frame {
            cols: 6,
            rows: 3,
            full: true,
            changed: vec![r0, r1, make_row(2, "", 6, false)],
            cursor: CursorView {
                col: 3,
                row: 1,
                visible: true,
                ..CursorView::default()
            },
            background: 0x101010,
            ..Frame::default()
        };

        // Landscape: width 12 -> merges back into a single row!
        let wide = project_frame(frame.clone(), Vec::new(), &[], 12, 3, false, blank());
        assert_eq!(row_text(&wide.changed[0]), "你好world");
        assert_eq!((wide.cursor.col, wide.cursor.row), (9, 0));

        // Narrower width 5 -> "你好w" (4+1=5), "orld" -> no CJK char split!
        let narrow = project_frame(frame, Vec::new(), &[], 5, 3, false, blank());
        assert_eq!(row_text(&narrow.changed[0]), "你好w");
        assert_eq!(row_text(&narrow.changed[1]), "orld");
        assert!((narrow.changed[0].cells[0].flags & cell_flags::WIDE) != 0);
        assert!((narrow.changed[0].cells[1].flags & cell_flags::SPACER) != 0);
    }

    #[test]
    fn grow_preview_skips_duplicated_mosh_scrollback_and_docks_rule_footer() {
        let cols = 24;
        let history = vec![
            make_row(0, "old top line", cols, false),
            make_row(1, "--------------------", cols, false),
            make_row(2, "> old input", cols, false),
            make_row(3, "esc to cancel   auto", cols, false),
        ];
        let changed = vec![
            make_row(0, "Reply line 1", cols, false),
            make_row(1, "Reply line 2", cols, false),
            make_row(2, "Reply line 3", cols, false),
            make_row(3, "Reply line 4", cols, false),
            make_row(4, "", cols, false),
            make_row(5, "--------------------", cols, false),
            make_row(6, "> input", cols, false),
            make_row(7, "esc to cancel   auto", cols, false),
        ];
        let frame = Frame {
            cols: cols as u16,
            rows: 8,
            full: true,
            changed,
            cursor: CursorView {
                col: 7,
                row: 6,
                visible: true,
                ..CursorView::default()
            },
            background: 0x101010,
            ..Frame::default()
        };

        let grown = project_frame(frame, history, &[], cols as u16, 14, false, blank());
        let rows: Vec<String> = grown.changed.iter().map(row_text).collect();
        let footer_count = rows
            .iter()
            .filter(|line| line.as_str() == "esc to cancel   auto")
            .count();
        assert_eq!(footer_count, 1, "must not duplicate footer: {rows:?}");
        assert_eq!(rows[0], "Reply line 1");
        assert_eq!(rows[11], "--------------------");
        assert_eq!(rows[12], "> input");
        assert_eq!(rows[13], "esc to cancel   auto");
        assert_eq!((grown.cursor.col, grown.cursor.row), (7, 12));
    }
}
