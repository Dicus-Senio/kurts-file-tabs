//! The box's window procedure (mouse, keyboard, drops, timers).

use crate::prelude::*;

pub const TIMER_HOUSEKEEPING: usize = 1;
pub const TIMER_REFRESH: usize = 2;
pub const WM_APP_CHANGED: u32 = WM_APP + 1;
/// A box has no tab folders left (deleted or renamed in Explorer): remove it.
pub const WM_APP_REMOVE_BOX: u32 = WM_APP + 2;

// ---------------------------------------------------------------------------
// Files dropped onto the box: move them into the tab under the drop point (or the
// active tab). Files already in that tab are left alone.
// ---------------------------------------------------------------------------

pub fn on_drop(hwnd: HWND, hdrop: HDROP) {
    if with_app(hwnd, |a| a.missing).unwrap_or(true) {
        unsafe { DragFinish(hdrop) };
        return; // never re-create a missing folder by dropping into it
    }
    let mut paths = Vec::new();
    let mut pt = POINT::default();
    unsafe {
        let n = DragQueryFileW(hdrop, 0xFFFF_FFFF, None);
        for i in 0..n {
            let len = DragQueryFileW(hdrop, i, None) as usize;
            let mut buf = vec![0u16; len + 1];
            DragQueryFileW(hdrop, i, Some(&mut buf));
            paths.push(PathBuf::from(String::from_utf16_lossy(&buf[..len])));
        }
        let _ = DragQueryPoint(hdrop, &mut pt);
        DragFinish(hdrop);
    }
    let target = tab_at(hwnd, pt.x, pt.y).or_else(|| with_app(hwnd, |a| a.active)).unwrap_or(0);
    let Some(dest) = with_app(hwnd, |a| a.tab_dir(target)) else { return };
    let paths: Vec<PathBuf> = paths
        .into_iter()
        .filter(|p| p.parent().map(|d| !d.as_os_str().eq_ignore_ascii_case(dest.as_os_str())).unwrap_or(true))
        .filter(|p| !dest.starts_with(p)) // never move a folder into itself
        .collect();
    if paths.is_empty() {
        return;
    }
    log(&format!("drop: {} item(s) -> tab {}", paths.len(), dest.display()));
    files::move_files(hwnd, &paths, &dest);
    with_app(hwnd, |a| {
        a.switch_to(target);
        a.reload();
    });
    repaint(hwnd);
}

// ---------------------------------------------------------------------------
// Window procedure
// ---------------------------------------------------------------------------

/// The box window procedure: handles the message, then writes settings.ini if anything
/// changed (one write with every box in it, once nothing is borrowed).
pub unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // The box you click comes to the top, above other windows too, like any window you click;
    // clicking another window puts the boxes back down just above the desktop (see raise()).
    if matches!(msg, WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_NCLBUTTONDOWN | WM_NCRBUTTONDOWN) {
        raise(hwnd);
    }
    let r = unsafe { handle(hwnd, msg, wp, lp) };
    save_all();
    r
}

unsafe fn handle(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        // The shell file menu's submenus (Open with, Send to) need these.
        if matches!(msg, WM_INITMENUPOPUP | WM_DRAWITEM | WM_MEASUREITEM | WM_MENUCHAR) {
            if let Some(r) = files::forward_menu_msg(msg, wp, lp) {
                return LRESULT(r);
            }
        }
        match msg {
            WM_NCHITTEST => {
                let mut pt = POINT { x: lo(lp), y: hi(lp) };
                let _ = ScreenToClient(hwnd, &mut pt);
                let mut rc = RECT::default();
                let _ = GetClientRect(hwnd, &mut rc);
                let dpi = dpi_of(hwnd);
                let g = sc(GRIP, dpi);
                let rolled = with_app(hwnd, |a| a.settings.rolled).unwrap_or(false);
                // Rolled up: only the width can change.
                let (l, r) = (pt.x < g, pt.x >= rc.right - g);
                // A box snapped under another keeps its top edge where the stack puts it.
                let snapped = crate::stack::is_snapped(hwnd);
                let (t, b) = if rolled { (false, false) } else { (pt.y < g && !snapped, pt.y >= rc.bottom - g) };
                let code = match (l, r, t, b) {
                    (true, _, true, _) => HTTOPLEFT,
                    (_, true, true, _) => HTTOPRIGHT,
                    (true, _, _, true) => HTBOTTOMLEFT,
                    (_, true, _, true) => HTBOTTOMRIGHT,
                    (true, _, _, _) => HTLEFT,
                    (_, true, _, _) => HTRIGHT,
                    (_, _, true, _) => HTTOP,
                    (_, _, _, true) => HTBOTTOM,
                    _ if pt.y < sc(BAR_H, dpi) => {
                        let on_tab = tab_at(hwnd, pt.x, pt.y).is_some() || on_plus(hwnd, pt.x, pt.y);
                        if on_tab { HTCLIENT } else { HTCAPTION } // empty bar / grab area = drag to move
                    }
                    _ => HTCLIENT,
                };
                LRESULT(code as isize)
            }
            // Double-click the empty tab bar = roll up / open (instead of the default, which
            // would maximise this child window over the whole desktop).
            WM_NCLBUTTONDBLCLK => {
                if wp.0 == HTCAPTION as usize {
                    toggle_roll(hwnd);
                }
                LRESULT(0)
            }
            WM_SYSCOMMAND => {
                let c = wp.0 & 0xFFF0;
                if c == SC_MAXIMIZE as usize || c == SC_MINIMIZE as usize || c == SC_CLOSE as usize {
                    return LRESULT(0);
                }
                DefWindowProcW(hwnd, msg, wp, lp)
            }
            WM_GETMINMAXINFO => {
                let mmi = &mut *(lp.0 as *mut MINMAXINFO);
                let dpi = dpi_of(hwnd);
                let rolled = with_app(hwnd, |a| a.settings.rolled).unwrap_or(false);
                let min_h = if rolled { rolled_height(hwnd) } else { sc(MIN_H, dpi) };
                mmi.ptMinTrackSize = POINT { x: sc(MIN_W, dpi), y: min_h };
                LRESULT(0)
            }
            // Magnet stacking (stack.rs): the boxes under a dragged box come along, a stack
            // keeps one width, and a dropped box snaps under the box it lands on.
            WM_MOVING => {
                crate::stack::on_moving(hwnd, &*(lp.0 as *const RECT));
                LRESULT(1)
            }
            WM_SIZING => {
                crate::stack::on_sizing(hwnd, &*(lp.0 as *const RECT));
                LRESULT(1)
            }
            WM_EXITSIZEMOVE => {
                save_position(hwnd);
                crate::stack::on_done(hwnd);
                LRESULT(0)
            }
            WM_SIZE => {
                repaint(hwnd);
                LRESULT(0)
            }
            WM_ERASEBKGND => LRESULT(1),
            WM_PAINT => {
                paint(hwnd);
                LRESULT(0)
            }
            WM_LBUTTONDOWN => {
                let (x, y) = (lo(lp), hi(lp));
                if let Some(t) = tab_at(hwnd, x, y) {
                    with_app(hwnd, |a| {
                        a.switch_to(t);
                        a.tab_drag = Some((x, false));
                    });
                    let _ = SetCapture(hwnd);
                    repaint(hwnd);
                    return LRESULT(0);
                }
                if on_plus(hwnd, x, y) {
                    add_tab(hwnd);
                    return LRESULT(0);
                }
                // Column divider in details view: drag to resize (like Explorer).
                if let Some((c, w)) = col_edge_at(hwnd, x, y) {
                    with_app(hwnd, |a| a.col_drag = Some((c, x, w)));
                    let _ = SetCapture(hwnd);
                    return LRESULT(0);
                }
                if let Some(k) = header_at(hwnd, x, y) {
                    sort_by(hwnd, k);
                    return LRESULT(0);
                }
                let ctrl = GetKeyState(VK_CONTROL.0 as i32) < 0;
                match item_at(hwnd, x, y) {
                    Some(i) => {
                        // Select now; what the press becomes (click, reorder, move to another
                        // tab, drag out of the box) is decided as the mouse moves.
                        with_app(hwnd, |a| {
                            if ctrl {
                                a.selected[i] = !a.selected[i];
                            } else if !a.selected[i] {
                                a.selected.iter_mut().for_each(|s| *s = false);
                                a.selected[i] = true;
                            }
                            a.item_drag = Some(ItemDrag {
                                item: i,
                                start: POINT { x, y },
                                moving: false,
                                insert_at: None,
                                over_tab: None,
                                ctrl,
                            });
                        });
                        let _ = SetCapture(hwnd);
                        repaint(hwnd);
                    }
                    None => {
                        with_app(hwnd, |a| a.selected.iter_mut().for_each(|s| *s = false));
                        repaint(hwnd);
                    }
                }
                LRESULT(0)
            }
            WM_LBUTTONDBLCLK => {
                // Double-click a tab = rename it: the name box opens with the
                // current name filled in and selected; Enter or OK accepts.
                if let Some(t) = tab_at(hwnd, lo(lp), hi(lp)) {
                    with_app(hwnd, |a| a.tab_drag = None);
                    let _ = ReleaseCapture();
                    rename_tab(hwnd, t);
                    return LRESULT(0);
                }
                if let Some(i) = item_at(hwnd, lo(lp), hi(lp)) {
                    if let Some(p) = with_app(hwnd, |a| a.items[i].path.clone()) {
                        files::open(&p);
                    }
                }
                LRESULT(0)
            }
            WM_RBUTTONUP => {
                let (x, y) = (lo(lp), hi(lp));
                let mut spt = POINT { x, y };
                let _ = windows::Win32::Graphics::Gdi::ClientToScreen(hwnd, &mut spt);
                if let Some(t) = tab_at(hwnd, x, y) {
                    tool_menu(hwnd, t, spt);
                } else if let Some(i) = item_at(hwnd, x, y) {
                    let paths = with_app(hwnd, |a| {
                        if !a.selected[i] {
                            a.selected.iter_mut().for_each(|s| *s = false);
                            a.selected[i] = true;
                        }
                        a.selected_paths()
                    })
                    .unwrap_or_default();
                    repaint(hwnd);
                    if files::shell_menu(hwnd, &paths, spt) {
                        if let Some(p) = paths.first() {
                            if let Some(new) = files::rename_file(hwnd, p) {
                                renamed_file(hwnd, p, &new);
                            }
                        }
                    }
                } else {
                    let t = with_app(hwnd, |a| a.active).unwrap_or(0);
                    tool_menu(hwnd, t, spt);
                }
                LRESULT(0)
            }
            WM_NCRBUTTONUP => {
                let t = with_app(hwnd, |a| a.active).unwrap_or(0);
                tool_menu(hwnd, t, POINT { x: lo(lp), y: hi(lp) });
                LRESULT(0)
            }
            WM_CONTEXTMENU => LRESULT(0),
            WM_LBUTTONUP => {
                if let Some(d) = with_app(hwnd, |a| a.item_drag.take()).flatten() {
                    let _ = ReleaseCapture();
                    if !d.moving {
                        // A plain click on one of several selected: select just it.
                        if !d.ctrl {
                            with_app(hwnd, |a| {
                                if d.item < a.selected.len() {
                                    a.selected.iter_mut().for_each(|s| *s = false);
                                    a.selected[d.item] = true;
                                }
                            });
                        }
                    } else if let Some(t) = d.over_tab {
                        // Dropped on another tab's name: move the files into that tab.
                        if let Some((paths, dest, name)) = with_app(hwnd, |a| (a.selected_paths(), a.tab_dir(t), a.tabs[t].clone())) {
                            if files::move_files(hwnd, &paths, &dest) {
                                log(&format!("moved {} item(s) to tab {name}", paths.len()));
                            }
                            with_app(hwnd, |a| a.reload());
                        }
                    } else if let Some(idx) = d.insert_at {
                        reorder_icons(hwnd, idx);
                    }
                    repaint(hwnd);
                    return LRESULT(0);
                }
                if with_app(hwnd, |a| a.col_drag.take()).flatten().is_some() {
                    let _ = ReleaseCapture();
                    with_app(hwnd, |a| {
                        a.settings.save();
                        if let Some(c) = a.settings.col_widths {
                            log(&format!("column widths {},{},{},{}", c[0], c[1], c[2], c[3]));
                        }
                    });
                    return LRESULT(0);
                }
                if let Some(moved) = with_app(hwnd, |a| a.tab_drag.take().map(|(_, m)| m)).flatten() {
                    let _ = ReleaseCapture();
                    if moved {
                        with_app(hwnd, |a| {
                            a.settings.order = a.tabs.clone();
                            a.settings.save();
                            log(&format!("tabs reordered: {}", a.tabs.join(" | ")));
                        });
                    }
                }
                LRESULT(0)
            }
            WM_CAPTURECHANGED => {
                let dropped = with_app(hwnd, |a| {
                    if a.tab_drag.take().map(|(_, m)| m).unwrap_or(false) {
                        a.settings.order = a.tabs.clone();
                        a.settings.save();
                    }
                    if a.col_drag.take().is_some() {
                        a.settings.save();
                    }
                    a.item_drag.take().is_some_and(|d| d.moving)
                })
                .unwrap_or(false);
                if dropped {
                    repaint(hwnd); // clear the drop marker
                }
                LRESULT(0)
            }
            WM_SETCURSOR if (lp.0 & 0xFFFF) as u32 == HTCLIENT as u32 => {
                // Over a column divider (or dragging one): the left-right resize cursor.
                let mut pt = POINT::default();
                let _ = GetCursorPos(&mut pt);
                let _ = ScreenToClient(hwnd, &mut pt);
                let sizing = with_app(hwnd, |a| a.col_drag.is_some()).unwrap_or(false) || col_edge_at(hwnd, pt.x, pt.y).is_some();
                if sizing {
                    SetCursor(LoadCursorW(None, IDC_SIZEWE).ok());
                    return LRESULT(1);
                }
                DefWindowProcW(hwnd, msg, wp, lp)
            }
            WM_MOUSEMOVE if with_app(hwnd, |a| a.col_drag.is_some()).unwrap_or(false) => {
                let x = lo(lp);
                let dpi = dpi_of(hwnd);
                with_app(hwnd, |a| {
                    if let Some((c, start, w)) = a.col_drag {
                        let mut nw = w;
                        nw[c] = (w[c] + (x - start) * 96 / dpi).max(30);
                        a.settings.col_widths = Some(nw);
                    }
                });
                repaint(hwnd);
                LRESULT(0)
            }
            WM_MOUSEMOVE if with_app(hwnd, |a| a.item_drag.is_some()).unwrap_or(false) => {
                let (x, y) = (lo(lp), hi(lp));
                let dpi = dpi_of(hwnd);
                let mut client = RECT::default();
                let _ = GetClientRect(hwnd, &mut client);
                let (cx, cy) = (GetSystemMetrics(SM_CXDRAG), GetSystemMetrics(SM_CYDRAG));
                // 0 = nothing yet, 1 = repaint, 2 = left the box: hand over to Windows drag.
                let act = with_app(hwnd, |a| {
                    let Some(mut d) = a.item_drag else { return 0 };
                    if !d.moving {
                        if (x - d.start.x).abs() < cx && (y - d.start.y).abs() < cy {
                            return 0;
                        }
                        if !a.selected.get(d.item).copied().unwrap_or(false) {
                            return 0; // Ctrl+click just unselected it: nothing to drag
                        }
                        d.moving = true;
                    }
                    if !in_rect(&client, x, y) {
                        a.item_drag = None;
                        return 2;
                    }
                    (d.over_tab, d.insert_at) = drag_target(a, &client, dpi, x, y);
                    a.item_drag = Some(d);
                    1
                })
                .unwrap_or(0);
                if act == 2 {
                    let _ = ReleaseCapture();
                    repaint(hwnd);
                    let _ = windows::Win32::Graphics::Gdi::UpdateWindow(hwnd);
                    if let Some((dir, paths)) = with_app(hwnd, |a| (a.tab_dir(a.active), a.selected_paths())) {
                        files::drag_out(hwnd, &dir, &paths);
                    }
                } else if act == 1 {
                    repaint(hwnd);
                }
                LRESULT(0)
            }
            WM_MOUSEMOVE if with_app(hwnd, |a| a.tab_drag.is_some()).unwrap_or(false) => {
                // Dragging a tab: once it has moved a few pixels, swap it with a neighbour
                // when the pointer passes that neighbour's middle (no flip-flopping between
                // tabs of different widths).
                let x = lo(lp);
                let slop = sc(4, dpi_of(hwnd));
                let changed = with_app(hwnd, |a| {
                    let Some((start, moved)) = a.tab_drag else { return false };
                    if !moved && (x - start).abs() < slop {
                        return false;
                    }
                    a.tab_drag = Some((start, true));
                    let mid = |r: &RECT| (r.left + r.right) / 2;
                    let i = a.active;
                    let j = if i > 0 && a.tab_rects.get(i - 1).is_some_and(|r| x < mid(r)) {
                        i - 1
                    } else if a.tab_rects.get(i + 1).is_some_and(|r| x > mid(r)) {
                        i + 1
                    } else {
                        return false;
                    };
                    a.tabs.swap(i, j);
                    a.active = j;
                    true
                })
                .unwrap_or(false);
                if changed {
                    repaint(hwnd);
                }
                LRESULT(0)
            }
            WM_MOUSEMOVE => {
                let h = item_at(hwnd, lo(lp), hi(lp));
                let changed = with_app(hwnd, |a| std::mem::replace(&mut a.hover, h) != h).unwrap_or(false);
                if changed {
                    let mut tme = TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    let _ = TrackMouseEvent(&mut tme);
                    repaint(hwnd);
                }
                LRESULT(0)
            }
            WM_MOUSELEAVE => {
                if with_app(hwnd, |a| a.hover.take().is_some()).unwrap_or(false) {
                    repaint(hwnd);
                }
                LRESULT(0)
            }
            WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
                let delta = ((wp.0 >> 16) & 0xFFFF) as i16 as i32;
                let dpi = dpi_of(hwnd);
                let mut pt = POINT { x: lo(lp), y: hi(lp) }; // screen coordinates
                let _ = ScreenToClient(hwnd, &mut pt);
                if msg == WM_MOUSEHWHEEL || pt.y < sc(BAR_H, dpi) {
                    // Over the tab bar (or a sideways tilt): slide the tabs. Wheel down/tilt
                    // right = towards the later tabs.
                    let step = if msg == WM_MOUSEHWHEEL { delta } else { -delta };
                    with_app(hwnd, |a| a.tab_scroll += step * sc(60, dpi) / 120);
                } else {
                    with_app(hwnd, |a| a.scroll -= delta * sc(CELL_H, dpi) / 120);
                }
                repaint(hwnd);
                LRESULT(0)
            }
            WM_DROPFILES => {
                on_drop(hwnd, HDROP(wp.0 as _));
                LRESULT(0)
            }
            WM_APP_CHANGED => {
                // Something changed in the tab folders: refresh every box shortly (changes come
                // in bursts).
                SetTimer(Some(hwnd), TIMER_REFRESH, 300, None);
                LRESULT(0)
            }
            WM_TIMER => {
                if wp.0 == TIMER_REFRESH {
                    let _ = KillTimer(Some(hwnd), TIMER_REFRESH);
                    refresh_all();
                } else if wp.0 == TIMER_HOUSEKEEPING {
                    // Boxes are windows owned by the desktop; keep them just above it, under every normal window (a menu or dialog can lift one).
                    // Checked by one box for all.
                    if hwnd.0 as isize == MAIN_HWND.load(SeqCst) && !boxes_settled() {
                        restack(None);
                    }
                    if hwnd.0 as isize == MAIN_HWND.load(SeqCst) && folders_changed() {
                        refresh_all();
                    }
                }
                LRESULT(0)
            }
            WM_APP_REMOVE_BOX => {
                remove_box(hwnd, false);
                LRESULT(0)
            }
            // WM_CLOSE to any box closes the whole app (a script's polite close, the same as
            // right-click -> Close Kurts File Tabs).
            WM_CLOSE => {
                QUITTING.store(true, SeqCst);
                let _ = DestroyWindow(hwnd);
                LRESULT(0)
            }
            WM_DESTROY => {
                let _ = KillTimer(Some(hwnd), TIMER_HOUSEKEEPING);
                crate::droptarget::revoke(hwnd);
                crate::paint::detach(hwnd);
                drop_claims(hwnd);
                // The folder watcher posts to one box: hand that job to another live box.
                let others: Vec<HWND> = box_windows().into_iter().filter(|h| *h != hwnd && IsWindow(Some(*h)).as_bool()).collect();
                if MAIN_HWND.load(SeqCst) == hwnd.0 as isize {
                    MAIN_HWND.store(others.first().map(|h| h.0 as isize).unwrap_or(0), SeqCst);
                }
                let removing = with_app(hwnd, |a| a.removing).unwrap_or(false);
                if QUITTING.load(SeqCst) {
                    log("closed from the menu");
                    PostQuitMessage(0);
                } else if !removing && !REOPENING.load(SeqCst) && others.is_empty() {
                    // Every box gone without being asked: the desktop went away (Explorer
                    // restarting). main() waits for it and puts the boxes back.
                    log("boxes destroyed (Explorer restarting?)");
                    PostQuitMessage(0);
                }
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}
