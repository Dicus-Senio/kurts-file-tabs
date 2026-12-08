//! Files dragged onto a box from the desktop or File Explorer (Windows drag and drop).
//!
//! - Left-drag: move (as before). Hold Ctrl to copy instead, as in File Explorer.
//! - Right-drag: on release a small menu asks Move here / Copy here / Cancel.
//!
//! The tab under the pointer lights up; dropping there puts the files in that tab,
//! anywhere else in the box puts them in the active tab.

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use windows::Win32::Foundation::POINTL;
use windows::Win32::System::Com::{DVASPECT_CONTENT, FORMATETC, IDataObject, TYMED_HGLOBAL};
use windows::Win32::System::Ole::{
    CF_HDROP, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_MOVE, DROPEFFECT_NONE, IDropTarget, IDropTarget_Impl,
    RegisterDragDrop, ReleaseStgMedium, RevokeDragDrop,
};
use windows::Win32::System::SystemServices::{MK_CONTROL, MK_RBUTTON, MODIFIERKEYS_FLAGS};
use windows::core::{Ref, implement};

use crate::prelude::*;

#[implement(IDropTarget)]
struct BoxDropTarget {
    /// The box's window handle as a number (COM objects must be Send + Sync; HWND isn't).
    hwnd: isize,
    /// The data holds files (CF_HDROP); anything else is refused.
    files: AtomicBool,
    /// Started with the right button: ask Move / Copy on release.
    right: AtomicBool,
}

/// Lets the box take files dragged onto it. False if Windows refused (the caller then
/// falls back to the older WM_DROPFILES way, which can only move).
pub fn register(hwnd: HWND) -> bool {
    let target: IDropTarget = BoxDropTarget { hwnd: hwnd.0 as isize, files: AtomicBool::new(false), right: AtomicBool::new(false) }.into();
    let r = unsafe { RegisterDragDrop(hwnd, &target) };
    if let Err(e) = &r {
        log(&format!("drag and drop: register failed ({e}); using the move-only fallback"));
    }
    r.is_ok()
}

pub fn revoke(hwnd: HWND) {
    unsafe {
        let _ = RevokeDragDrop(hwnd);
    }
}

fn hdrop_format() -> FORMATETC {
    FORMATETC { cfFormat: CF_HDROP.0, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 }
}

/// The file paths in a drag (empty if it isn't files).
fn paths_of(data: &IDataObject) -> Vec<PathBuf> {
    let mut out = Vec::new();
    unsafe {
        let Ok(mut med) = data.GetData(&hdrop_format()) else { return out };
        let hdrop = HDROP(med.u.hGlobal.0);
        let n = DragQueryFileW(hdrop, 0xFFFF_FFFF, None);
        for i in 0..n {
            let len = DragQueryFileW(hdrop, i, None) as usize;
            let mut buf = vec![0u16; len + 1];
            DragQueryFileW(hdrop, i, Some(&mut buf));
            out.push(PathBuf::from(String::from_utf16_lossy(&buf[..len])));
        }
        ReleaseStgMedium(&mut med);
    }
    out
}

fn client_point(hwnd: HWND, pt: &POINTL) -> POINT {
    let mut p = POINT { x: pt.x, y: pt.y };
    unsafe {
        let _ = ScreenToClient(hwnd, &mut p);
    }
    p
}

impl BoxDropTarget {
    fn hwnd(&self) -> HWND {
        HWND(self.hwnd as *mut _)
    }

    /// What a drop here would do, within what the source allows.
    fn effect(&self, keys: MODIFIERKEYS_FLAGS, allowed: DROPEFFECT) -> DROPEFFECT {
        // Not files, or the box's folder is missing (a drop must never re-create it).
        if !self.files.load(Relaxed) || with_app(self.hwnd(), |a| a.missing).unwrap_or(true) {
            return DROPEFFECT_NONE;
        }
        let want = if !self.right.load(Relaxed) && keys.0 & MK_CONTROL.0 != 0 { DROPEFFECT_COPY } else { DROPEFFECT_MOVE };
        if allowed.0 & want.0 != 0 {
            want
        } else if allowed.0 & DROPEFFECT_COPY.0 != 0 {
            DROPEFFECT_COPY
        } else {
            DROPEFFECT_NONE
        }
    }

    /// Light up the tab under the pointer (None clears it).
    fn mark(&self, tab: Option<usize>) {
        let changed = with_app(self.hwnd(), |a| std::mem::replace(&mut a.drop_over, tab) != tab).unwrap_or(false);
        if changed {
            repaint(self.hwnd());
        }
    }

    fn track(&self, keys: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) {
        let p = client_point(self.hwnd(), pt);
        let e = unsafe { self.effect(keys, *effect) };
        self.mark(if e == DROPEFFECT_NONE { None } else { tab_at(self.hwnd(), p.x, p.y) });
        unsafe { *effect = e };
    }
}

impl IDropTarget_Impl for BoxDropTarget_Impl {
    fn DragEnter(&self, data: Ref<IDataObject>, keys: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) -> windows::core::Result<()> {
        let files = data.as_ref().is_some_and(|d| unsafe { d.QueryGetData(&hdrop_format()) }.is_ok());
        self.files.store(files, Relaxed);
        self.right.store(keys.0 & MK_RBUTTON.0 != 0, Relaxed);
        self.track(keys, pt, effect);
        Ok(())
    }

    fn DragOver(&self, keys: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) -> windows::core::Result<()> {
        self.track(keys, pt, effect);
        Ok(())
    }

    fn DragLeave(&self) -> windows::core::Result<()> {
        self.mark(None);
        Ok(())
    }

    fn Drop(&self, data: Ref<IDataObject>, keys: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) -> windows::core::Result<()> {
        let hwnd = self.hwnd();
        let allowed = unsafe { *effect };
        let mut e = self.effect(keys, allowed);
        self.mark(None);
        unsafe { *effect = DROPEFFECT_NONE };
        let Some(data) = data.as_ref() else { return Ok(()) };
        if e == DROPEFFECT_NONE {
            return Ok(());
        }
        let p = client_point(hwnd, pt);
        let target = tab_at(hwnd, p.x, p.y).or_else(|| with_app(hwnd, |a| a.active)).unwrap_or(0);
        let Some(dest) = with_app(hwnd, |a| a.tab_dir(target)) else { return Ok(()) };
        let paths: Vec<PathBuf> = paths_of(data)
            .into_iter()
            .filter(|p| p.parent().map(|d| !d.as_os_str().eq_ignore_ascii_case(dest.as_os_str())).unwrap_or(true))
            .filter(|p| !dest.starts_with(p)) // never into itself
            .collect();
        if paths.is_empty() {
            return Ok(());
        }
        if self.right.load(Relaxed) {
            match ask_move_or_copy(hwnd, POINT { x: pt.x, y: pt.y }, allowed) {
                Some(choice) => e = choice,
                None => return Ok(()),
            }
        }
        let copy = e == DROPEFFECT_COPY;
        log(&format!("drop ({}): {} item(s) -> tab {}", if copy { "copy" } else { "move" }, paths.len(), dest.display()));
        let done = if copy { files::copy_files(hwnd, &paths, &dest) } else { files::move_files(hwnd, &paths, &dest) };
        // A move is done here, so the source must not delete anything: report "none" for it.
        unsafe { *effect = if done && copy { DROPEFFECT_COPY } else { DROPEFFECT_NONE } };
        with_app(hwnd, |a| {
            a.switch_to(target);
            a.reload();
        });
        repaint(hwnd);
        Ok(())
    }
}

/// The right-drag menu: Move here (default) / Copy here / Cancel. None = cancelled.
fn ask_move_or_copy(hwnd: HWND, at: POINT, allowed: DROPEFFECT) -> Option<DROPEFFECT> {
    const ID_MOVE: usize = 1;
    const ID_COPY: usize = 2;
    unsafe {
        let m = CreatePopupMenu().ok()?;
        let grey = |ok: bool| if ok { MF_STRING } else { MF_STRING | MF_GRAYED };
        let _ = AppendMenuW(m, grey(allowed.0 & DROPEFFECT_MOVE.0 != 0), ID_MOVE, w!("Move here"));
        let _ = AppendMenuW(m, grey(allowed.0 & DROPEFFECT_COPY.0 != 0), ID_COPY, w!("Copy here"));
        let _ = AppendMenuW(m, MF_SEPARATOR, 0, None);
        let _ = AppendMenuW(m, MF_STRING, 3, w!("Cancel"));
        let _ = SetMenuDefaultItem(m, ID_MOVE as u32, 0);
        let _ = SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON, at.x, at.y, Some(0), hwnd, None);
        let _ = DestroyMenu(m);
        restack(None); // the menu lifted the box above other windows
        match cmd.0 as usize {
            ID_MOVE => Some(DROPEFFECT_MOVE),
            ID_COPY => Some(DROPEFFECT_COPY),
            _ => None,
        }
    }
}
