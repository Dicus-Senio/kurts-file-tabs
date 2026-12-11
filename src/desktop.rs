//! Keeping the box on the desktop: finding it, creating the box, position, roll-up.

use crate::prelude::*;

// ---------------------------------------------------------------------------
// Keeping it on the desktop
// ---------------------------------------------------------------------------

/// The window holding the desktop icons (SHELLDLL_DefView): Progman on 24H2+, or a
/// top-level WorkerW on older layouts. Returns (host, defview).
pub fn find_desktop() -> Option<(HWND, HWND)> {
    unsafe {
        let progman = FindWindowW(w!("Progman"), PCWSTR::null()).ok()?;
        if let Ok(dv) = FindWindowExW(Some(progman), None, w!("SHELLDLL_DefView"), PCWSTR::null()) {
            return Some((progman, dv));
        }
        static FOUND: AtomicIsize = AtomicIsize::new(0);
        static FOUND_DV: AtomicIsize = AtomicIsize::new(0);
        FOUND.store(0, SeqCst);
        unsafe extern "system" fn each(h: HWND, _: LPARAM) -> BOOL {
            let mut buf = [0u16; 64];
            let n = unsafe { GetClassNameW(h, &mut buf) };
            if String::from_utf16_lossy(&buf[..n.max(0) as usize]) == "WorkerW" {
                if let Ok(dv) = unsafe { FindWindowExW(Some(h), None, w!("SHELLDLL_DefView"), PCWSTR::null()) } {
                    FOUND.store(h.0 as isize, SeqCst);
                    FOUND_DV.store(dv.0 as isize, SeqCst);
                    return BOOL(0);
                }
            }
            BOOL(1)
        }
        let _ = EnumWindows(Some(each), LPARAM(0));
        let f = FOUND.load(SeqCst);
        (f != 0).then(|| (HWND(f as _), HWND(FOUND_DV.load(SeqCst) as _)))
    }
}

pub fn save_position(hwnd: HWND) {
    let mut r = RECT::default();
    unsafe {
        let _ = GetWindowRect(hwnd, &mut r);
    }
    with_app(hwnd, |a| {
        a.settings.x = r.left;
        a.settings.y = r.top;
        a.settings.w = r.right - r.left;
        if !a.settings.rolled {
            a.settings.h = r.bottom - r.top; // rolled up: keep the open height
        }
        a.settings.save();
    });
    log(&format!("box at {},{} size {}x{}", r.left, r.top, r.right - r.left, r.bottom - r.top));
}

/// Height of the box when rolled up: just the tab bar.
pub fn rolled_height(hwnd: HWND) -> i32 {
    sc(BAR_H, dpi_of(hwnd)) + 1
}

/// Double-click the empty part of the tab bar: roll up to the bar / open again.
pub fn toggle_roll(hwnd: HWND) {
    let Some((rolled, open_h)) = with_app(hwnd, |a| {
        a.settings.rolled = !a.settings.rolled;
        (a.settings.rolled, a.settings.h)
    }) else {
        return;
    };
    let mut r = RECT::default();
    unsafe {
        let _ = GetWindowRect(hwnd, &mut r);
        let h = if rolled { rolled_height(hwnd) } else { open_h };
        let _ = SetWindowPos(hwnd, None, 0, 0, r.right - r.left, h, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
    }
    with_app(hwnd, |a| a.settings.save());
    // Boxes stacked under this one slide up under it (or back down to make room).
    crate::stack::tidy(hwnd);
    log(if rolled { "rolled up" } else { "opened" });
}
