//! Magnet stacking. Drag a box so its top comes close to another box's bottom and it snaps
//! underneath (a green line shows where while dragging): same left edge, same width. A stack
//! moves with its top box, keeps one width (resize any of them), and closes up when a box in
//! it rolls up: the boxes below slide up under it, and back down when it opens. Dragging a
//! lower box away takes it (and the boxes under it) out of the stack.
//!
//! Each box's settings say which box it sits under (`under` = that box's `id`; 0 = none).

use crate::prelude::*;

/// Gap between stacked boxes (96-dpi pixels).
const GAP: i32 = 4;
/// How close (96-dpi pixels) a dragged box's top must come to a box's bottom to snap.
const SNAP: i32 = 16;

/// (window, id, under) for every box, or None if the box list is in use right now.
fn links() -> Option<Vec<(HWND, u32, u32)>> {
    APPS.with(|v| {
        v.try_borrow()
            .ok()
            .map(|apps| apps.iter().filter(|a| !a.hwnd.is_invalid()).map(|a| (a.hwnd, a.settings.id, a.settings.under)).collect())
    })
}

fn rect_of(hwnd: HWND) -> RECT {
    let mut r = RECT::default();
    unsafe {
        let _ = GetWindowRect(hwnd, &mut r);
    }
    r
}

/// The box sitting right under `hwnd`, if any.
pub fn below(hwnd: HWND) -> Option<HWND> {
    let l = links()?;
    let id = l.iter().find(|(h, _, _)| *h == hwnd)?.1;
    l.iter().find(|(_, _, u)| *u == id && id != 0).map(|(h, _, _)| *h)
}

/// The box `hwnd` sits under, if any.
pub fn above(hwnd: HWND) -> Option<HWND> {
    let l = links()?;
    let under = l.iter().find(|(h, _, _)| *h == hwnd)?.2;
    l.iter().find(|(_, i, _)| *i == under && under != 0).map(|(h, _, _)| *h)
}

/// `hwnd` and every box under it, top to bottom.
pub fn chain_from(hwnd: HWND) -> Vec<HWND> {
    let mut out = vec![hwnd];
    let mut cur = hwnd;
    while let Some(b) = below(cur) {
        if out.contains(&b) {
            break; // never loop
        }
        out.push(b);
        cur = b;
    }
    out
}

/// The top box of `hwnd`'s stack (itself if it's on its own).
pub fn root_of(hwnd: HWND) -> HWND {
    let mut cur = hwnd;
    let mut seen = vec![hwnd];
    while let Some(a) = above(cur) {
        if seen.contains(&a) {
            break;
        }
        seen.push(a);
        cur = a;
    }
    cur
}

/// Every box in `hwnd`'s stack, top to bottom.
pub fn stack_of(hwnd: HWND) -> Vec<HWND> {
    chain_from(root_of(hwnd))
}

/// Is `hwnd` snapped under another box?
pub fn is_snapped(hwnd: HWND) -> bool {
    with_app(hwnd, |a| a.settings.under != 0).unwrap_or(false)
}

/// Puts `chain` (top to bottom) in place: the first box at `first`, each next one just under
/// the one above it, same left edge and width, keeping its own height. `fixed` is the box
/// Windows is moving or sizing right now: it isn't moved here, and its rect is the one given.
fn place(chain: &[HWND], first: RECT, fixed: Option<(HWND, RECT)>) {
    let Some(&top) = chain.first() else { return };
    let gap = sc(GAP, dpi_of(top));
    let mut prev = first;
    for (i, &h) in chain.iter().enumerate() {
        let own = match fixed {
            Some((f, r)) if f == h => r,
            _ => rect_of(h),
        };
        let r = if i == 0 {
            first
        } else {
            let height = own.bottom - own.top;
            RECT { left: prev.left, top: prev.bottom + gap, right: prev.right, bottom: prev.bottom + gap + height }
        };
        if fixed.map(|(f, _)| f) != Some(h) && r != own {
            unsafe {
                let _ = SetWindowPos(h, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
            }
        }
        prev = r;
    }
}

/// Remembers where every box in `chain` is now.
fn remember(chain: &[HWND]) {
    for &h in chain {
        let r = rect_of(h);
        with_app(h, |a| {
            a.settings.x = r.left;
            a.settings.y = r.top;
            a.settings.w = r.right - r.left;
            if !a.settings.rolled {
                a.settings.h = r.bottom - r.top; // rolled up: keep the open height
            }
            a.settings.save();
        });
    }
}

/// Lines up `hwnd`'s whole stack under its top box (after a roll-up, a resize, a removal,
/// at start) and remembers where everything is.
pub fn tidy(hwnd: HWND) {
    let stack = stack_of(hwnd);
    if stack.len() > 1 {
        place(&stack, rect_of(stack[0]), None);
    }
    remember(&stack);
}

/// Lines up every stack (at start and after Explorer restarts).
pub fn tidy_all() {
    for h in box_windows() {
        if !is_snapped(h) && below(h).is_some() {
            tidy(h);
        }
    }
}

// ---------------------------------------------------------------------------
// While Windows moves or sizes a box (the user drags it)
// ---------------------------------------------------------------------------

/// The box being dragged now, and whether it's a move (true) or a resize (false).
static DRAGGING: AtomicIsize = AtomicIsize::new(0);
static MOVING: AtomicBool = AtomicBool::new(false);

/// WM_MOVING: the boxes under the dragged one come along, and a green line shows where it
/// would snap.
pub fn on_moving(hwnd: HWND, r: &RECT) {
    DRAGGING.store(hwnd.0 as isize, SeqCst);
    MOVING.store(true, SeqCst);
    let chain = chain_from(hwnd);
    if chain.len() > 1 {
        place(&chain, *r, Some((hwnd, *r)));
    }
    show_guide(snap_target(hwnd, r).map(|(_, line)| line));
}

/// WM_SIZING: the whole stack takes the new width (and left edge), and the boxes under the
/// one being sized move with its bottom edge.
pub fn on_sizing(hwnd: HWND, r: &RECT) {
    DRAGGING.store(hwnd.0 as isize, SeqCst);
    MOVING.store(false, SeqCst);
    let stack = stack_of(hwnd);
    if stack.len() < 2 {
        return;
    }
    let top = stack[0];
    let mut first = if top == hwnd { *r } else { rect_of(top) };
    first.left = r.left;
    first.right = r.right;
    place(&stack, first, Some((hwnd, *r)));
}

/// WM_EXITSIZEMOVE: a moved box snaps under the box it was dropped on (or leaves its stack);
/// a resized stack lines up again. Then every position is remembered.
pub fn on_done(hwnd: HWND) {
    let was = DRAGGING.swap(0, SeqCst) == hwnd.0 as isize;
    show_guide(None);
    if was && MOVING.load(SeqCst) {
        let r = rect_of(hwnd);
        let target = snap_target(hwnd, &r).map(|(t, _)| t);
        let target_id = target.and_then(|t| with_app(t, |a| a.settings.id)).unwrap_or(0);
        let before = with_app(hwnd, |a| std::mem::replace(&mut a.settings.under, target_id)).unwrap_or(0);
        if before != target_id {
            log(if target_id != 0 { "box snapped under another box" } else { "box taken out of its stack" });
        }
        with_app(hwnd, |a| a.settings.save());
        if target.is_some() {
            tidy(hwnd);
            bring_stack_forward(hwnd);
            return;
        }
        remember(&chain_from(hwnd));
        return;
    }
    tidy(hwnd);
}

/// The box `hwnd` (at rect `r`) would snap under: its bottom is within reach of `r`'s top
/// and they overlap side to side. Not one of the boxes under `hwnd` itself, and not a box
/// that already has another box under it. Also gives where the green line goes.
fn snap_target(hwnd: HWND, r: &RECT) -> Option<(HWND, RECT)> {
    let dpi = dpi_of(hwnd);
    let (gap, reach) = (sc(GAP, dpi), sc(SNAP, dpi));
    let mine = chain_from(hwnd);
    let mut best: Option<(i32, HWND, RECT)> = None;
    for t in box_windows() {
        if mine.contains(&t) || unsafe { !IsWindowVisible(t).as_bool() } {
            continue;
        }
        if below(t).is_some_and(|b| b != hwnd) {
            continue;
        }
        let tr = rect_of(t);
        let overlap = r.left < tr.right && r.right > tr.left;
        let d = (r.top - (tr.bottom + gap)).abs();
        if overlap && d <= reach && best.is_none_or(|(bd, _, _)| d < bd) {
            let th = sc(3, dpi).max(2);
            let line = RECT { left: tr.left, top: tr.bottom + gap / 2 - th / 2, right: tr.right, bottom: tr.bottom + gap / 2 - th / 2 + th };
            best = Some((d, t, line));
        }
    }
    best.map(|(_, t, line)| (t, line))
}

/// Keeps the rest of a clicked box's stack right behind it (so a stack comes forward together).
pub fn bring_stack_forward(hwnd: HWND) {
    let mut after = hwnd;
    for h in stack_of(hwnd) {
        if h == hwnd {
            continue;
        }
        unsafe {
            let _ = SetWindowPos(h, Some(after), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        }
        after = h;
    }
}

/// A box is going away: the box under it moves up to take its place in the stack.
pub fn leave(hwnd: HWND) {
    let up = above(hwnd);
    let down = below(hwnd);
    let Some(under) = with_app(hwnd, |a| std::mem::replace(&mut a.settings.under, 0)) else { return };
    let Some(b) = down else { return };
    // Unlinked first (above), so nothing points at the leaving box any more.
    with_app(b, |a| {
        a.settings.under = under;
        a.settings.save();
    });
    tidy(up.map(root_of).unwrap_or(b));
}

// ---------------------------------------------------------------------------
// The green line
// ---------------------------------------------------------------------------

static GUIDE: AtomicIsize = AtomicIsize::new(0);

unsafe extern "system" fn guide_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

fn show_guide(at: Option<RECT>) {
    unsafe {
        let mut g = HWND(GUIDE.load(SeqCst) as _);
        let Some(r) = at else {
            if !g.is_invalid() {
                let _ = ShowWindow(g, SW_HIDE);
            }
            return;
        };
        if g.is_invalid() {
            let Ok(inst) = GetModuleHandleW(None) else { return };
            let wc = WNDCLASSW {
                lpfnWndProc: Some(guide_proc),
                hInstance: inst.into(),
                lpszClassName: w!("KurtsFileTabsGuide"),
                hbrBackground: windows::Win32::Graphics::Gdi::CreateSolidBrush(windows::Win32::Foundation::COLORREF(((GREEN & 0xff) << 16) | (GREEN & 0xff00) | (GREEN >> 16))),
                ..Default::default()
            };
            RegisterClassW(&wc);
            let Ok(h) = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_TOPMOST,
                w!("KurtsFileTabsGuide"),
                w!(""),
                WS_POPUP,
                0,
                0,
                0,
                0,
                None,
                None,
                Some(inst.into()),
                None,
            ) else {
                return;
            };
            g = h;
            GUIDE.store(h.0 as isize, SeqCst);
        }
        let _ = SetWindowPos(
            g,
            Some(HWND_TOPMOST),
            r.left,
            r.top,
            r.right - r.left,
            r.bottom - r.top,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
    }
}
