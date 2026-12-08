//! Sizes and hit-testing: where tabs, icons, rows and columns are.

use crate::prelude::*;

// Layout, in 96-dpi pixels (scaled with s()).
pub const BAR_H: i32 = 30;
pub const PAD: i32 = 8;
pub const CELL_W: i32 = 88;
pub const CELL_H: i32 = 86;
pub const ICON: i32 = 48;
// Details view.
pub const HEADER_H: i32 = 24;
pub const ROW_H: i32 = 24;
pub const SMALL_ICON: i32 = 16;
pub const NAME_MIN_W: i32 = 140;
pub const GRIP: i32 = 6;
pub const TAB_PAD: i32 = 12;
/// Grab area at the right end of the tab bar (move / double-click to roll up). Wide
/// enough to grab easily.
pub const GRAB_W: i32 = 36;
/// Grab-area dots: near-white, so they're easy to see on the navy.
pub const GRIP_DOTS: u32 = 0xd8ddf5;
pub const MIN_W: i32 = 220;
pub const MIN_H: i32 = 140;

// Where the box starts the very first time (screen pixels: x, y, width, height).
pub const FIRST_RECT: (i32, i32, i32, i32) = (120, 120, 420, 300);
// ---------------------------------------------------------------------------
// Small helpers
// ---------------------------------------------------------------------------

pub fn dpi_of(hwnd: HWND) -> i32 {
    unsafe { GetDpiForWindow(hwnd).max(96) as i32 }
}

pub fn sc(v: i32, dpi: i32) -> i32 {
    (v * dpi + 48) / 96
}

pub fn lo(l: LPARAM) -> i32 {
    (l.0 & 0xFFFF) as i16 as i32
}

pub fn hi(l: LPARAM) -> i32 {
    ((l.0 >> 16) & 0xFFFF) as i16 as i32
}

pub fn in_rect(r: &RECT, x: i32, y: i32) -> bool {
    x >= r.left && x < r.right && y >= r.top && y < r.bottom
}
/// Top of the scrolling file area: below the tab bar, and below the column headers in
/// details view (the headers stay put while rows scroll).
pub fn content_top(dpi: i32, details: bool) -> i32 {
    sc(BAR_H, dpi) + if details { sc(HEADER_H, dpi) } else { 0 }
}

/// Where item i is drawn: a grid cell in icon view, a full-width row in details view.
pub fn item_rect(client: &RECT, dpi: i32, scroll: i32, i: usize, details: bool) -> RECT {
    if details {
        let h = sc(ROW_H, dpi);
        let y = content_top(dpi, true) + sc(2, dpi) + i as i32 * h - scroll;
        return RECT { left: 1, top: y, right: client.right - 1, bottom: y + h };
    }
    let cw = sc(CELL_W, dpi);
    let ch = sc(CELL_H, dpi);
    let cols = ((client.right - 2 * sc(PAD, dpi)) / cw).max(1) as usize;
    let x = sc(PAD, dpi) + (i % cols) as i32 * cw;
    // + 5 px gap so the icons don't crowd the tabs.
    let y = sc(BAR_H, dpi) + sc(PAD + 5, dpi) + (i / cols) as i32 * ch - scroll;
    RECT { left: x, top: y, right: x + cw, bottom: y + ch }
}

pub fn max_scroll(client: &RECT, dpi: i32, n: usize, details: bool) -> i32 {
    if n == 0 {
        return 0;
    }
    let last = item_rect(client, dpi, 0, n - 1, details);
    (last.bottom + sc(PAD, dpi) - client.bottom).max(0)
}
/// Details view columns: (column, left, right). Once the user has dragged a column edge, those
/// widths are used as they are, like Explorer (columns past the box's right edge are cut
/// off). Before that, automatic: Name fills the box; when narrow, Type goes first, then
/// Size, then Date.
pub fn columns(client: &RECT, dpi: i32, widths: Option<[i32; 4]>) -> Vec<(files::SortKey, i32, i32)> {
    use files::SortKey::*;
    let left = sc(PAD, dpi);
    let right = client.right - sc(PAD, dpi);
    if let Some(w) = widths {
        let mut out = Vec::new();
        let mut x = left;
        for (i, k) in [Name, Type, Date, Size].into_iter().enumerate() {
            if x >= right {
                break;
            }
            let cw = sc(w[i], dpi);
            out.push((k, x, x + cw));
            x += cw;
        }
        return out;
    }
    let want = |k: files::SortKey| match k {
        Type => sc(130, dpi),
        Date => sc(135, dpi),
        Size => sc(72, dpi),
        Name => 0,
    };
    let mut shown = Vec::new();
    let mut used = 0;
    for k in [Date, Size, Type] {
        if right - left - used - want(k) >= sc(NAME_MIN_W, dpi) {
            used += want(k);
            shown.push(k);
        }
    }
    let mut out = Vec::new();
    let mut x = left;
    let name_w = right - left - used;
    for k in [Name, Type, Date, Size] {
        if k == Name || shown.contains(&k) {
            let w = if k == Name { name_w } else { want(k) };
            out.push((k, x, x + w));
            x += w;
        }
    }
    out
}

pub fn item_at(hwnd: HWND, x: i32, y: i32) -> Option<usize> {
    let dpi = dpi_of(hwnd);
    let mut client = RECT::default();
    unsafe {
        let _ = GetClientRect(hwnd, &mut client);
    }
    with_app(hwnd, |a| {
        let details = a.view().details;
        if y < content_top(dpi, details) {
            return None;
        }
        (0..a.items.len()).find(|&i| in_rect(&item_rect(&client, dpi, a.scroll, i, details), x, y))
    })
    .flatten()
}

/// The column header under (x, y) in details view, if any.
pub fn header_at(hwnd: HWND, x: i32, y: i32) -> Option<files::SortKey> {
    let dpi = dpi_of(hwnd);
    if !with_app(hwnd, |a| a.view().details).unwrap_or(false) || y < sc(BAR_H, dpi) || y >= content_top(dpi, true) {
        return None;
    }
    let mut client = RECT::default();
    unsafe {
        let _ = GetClientRect(hwnd, &mut client);
    }
    let widths = with_app(hwnd, |a| a.settings.col_widths).flatten();
    columns(&client, dpi, widths).into_iter().find(|(_, l, r)| x >= *l && x < *r).map(|(k, _, _)| k)
}

/// Details view: the column whose right edge is under (x, y) in the header band (within a
/// few pixels, like Explorer's divider), plus all four widths at that moment in 96-dpi
/// pixels (columns not showing keep their saved or default width).
pub fn col_edge_at(hwnd: HWND, x: i32, y: i32) -> Option<(usize, [i32; 4])> {
    let dpi = dpi_of(hwnd);
    if !with_app(hwnd, |a| a.view().details).unwrap_or(false) || y < sc(BAR_H, dpi) || y >= content_top(dpi, true) {
        return None;
    }
    let mut client = RECT::default();
    unsafe {
        let _ = GetClientRect(hwnd, &mut client);
    }
    let saved = with_app(hwnd, |a| a.settings.col_widths).flatten();
    let cols = columns(&client, dpi, saved);
    let grab = sc(4, dpi);
    let idx = cols.iter().position(|(_, _, r)| (x - r).abs() <= grab)?;
    let mut w = saved.unwrap_or([200, 130, 135, 72]);
    if saved.is_none() {
        for (k, l, r) in &cols {
            w[*k as usize] = (r - l) * 96 / dpi;
        }
    }
    Some((cols[idx].0 as usize, w))
}

/// The tab under (x, y), counting only the part of the bar where tabs show.
pub fn tab_at(hwnd: HWND, x: i32, y: i32) -> Option<usize> {
    with_app(hwnd, |a| {
        if x < 0 || x >= a.tabs_right {
            return None;
        }
        a.tab_rects.iter().position(|r| in_rect(r, x, y))
    })
    .flatten()
}

pub fn on_plus(hwnd: HWND, x: i32, y: i32) -> bool {
    with_app(hwnd, |a| x < a.tabs_right && in_rect(&a.plus_rect, x, y)).unwrap_or(false)
}

pub fn repaint(hwnd: HWND) {
    unsafe {
        let _ = InvalidateRect(Some(hwnd), None, false);
    }
}
