//! More than one box. Each box shows some of the tab folders; the folders themselves
//! never move. A tab moves between boxes from its right-click menu ("Move to"). A new folder
//! made in Explorer shows up in the first box. Boxes overlap like windows: the one you click
//! comes to the front (still just above the desktop icons, under every other window).

use crate::prelude::*;

pub const BOX_CLASS: PCWSTR = w!("KurtsFileTabsBox");

/// Set while the boxes are being put back after Explorer restarted, so closing the old
/// windows doesn't end the app.
pub static REOPENING: AtomicBool = AtomicBool::new(false);

impl App {
    /// A box's state before its window exists.
    pub fn new(settings: Settings, root: PathBuf) -> App {
        App {
            hwnd: HWND::default(),
            settings,
            root,
            tabs: Vec::new(),
            active: 0,
            items: Vec::new(),
            selected: Vec::new(),
            hover: None,
            scroll: 0,
            tab_rects: Vec::new(),
            plus_rect: RECT::default(),
            host: HWND::default(),
            defview: HWND::default(),
            tab_drag: None,
            tab_scroll: 0,
            tabs_right: 0,
            reveal_active: true,
            item_drag: None,
            col_drag: None,
            removing: false,
        }
    }
}

/// The window for one box, at its saved spot: (box, desktop window, desktop icon view).
/// None if the desktop isn't there (Explorer not running). Doesn't touch APPS.
pub fn create_box_window(s: &Settings) -> Option<(HWND, HWND, HWND)> {
    let (host, defview) = find_desktop()?;
    unsafe {
        // Where the user left it (screen pixels). If that spot is no longer on any screen
        // (a monitor was unplugged), fall back to the first-run spot.
        let mut r = RECT { left: s.x, top: s.y, right: s.x + s.w, bottom: s.y + s.h };
        if MonitorFromRect(&r, MONITOR_DEFAULTTONULL).is_invalid() {
            let (x, y, w, h) = FIRST_RECT;
            r = RECT { left: x, top: y, right: x + w, bottom: y + h };
            log("saved spot is off-screen; using the first-run spot");
        }
        let pt = [POINT { x: r.left, y: r.top }];
        if s.rolled {
            r.bottom = r.top + sc(BAR_H, 96) + 1; // corrected for DPI right after creation
        }
        let inst = GetModuleHandleW(None).ok()?;
        let hwnd = CreateWindowExW(
            // A top-level window OWNED by the desktop window (Progman), kept just above it, drawn through
            // DirectComposition with no redirection surface. That is what lets the wallpaper,
            // icons and other boxes show through, and clicks still land on the box.
            // Show desktop (Win+D) hides the boxes like any other window.
            WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_ACCEPTFILES,
            BOX_CLASS,
            w!("Kurts File Tabs"),
            WS_POPUP | WS_VISIBLE,
            pt[0].x,
            pt[0].y,
            r.right - r.left,
            r.bottom - r.top,
            Some(host),
            None,
            Some(inst.into()),
            None,
        )
        .map_err(|e| log(&format!("CreateWindowExW failed: {e}")))
        .ok()?;
        crate::paint::attach(hwnd);
        if s.rolled {
            let _ = SetWindowPos(hwnd, None, 0, 0, r.right - r.left, rolled_height(hwnd), SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
        }
        // Just above the desktop, under every normal window (restack() keeps it there).
        let _ = SetWindowPos(hwnd, Some(HWND_BOTTOM), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        DragAcceptFiles(hwnd, true);
        SetTimer(Some(hwnd), TIMER_HOUSEKEEPING, 2000, None);
        let mut got = RECT::default();
        let _ = GetWindowRect(hwnd, &mut got);
        log(&format!("box on the desktop at {},{} size {}x{}", got.left, got.top, got.right - got.left, got.bottom - got.top));
        Some((hwnd, host, defview))
    }
}

/// Puts every box on the desktop (at start, and after Explorer restarts). False if the
/// desktop isn't there yet.
pub fn open_all_boxes() -> bool {
    let all: Vec<Settings> = APPS.with(|v| v.borrow().iter().map(|a| a.settings.clone()).collect());
    CLAIMS.with(|c| c.borrow_mut().clear());
    let mut made = Vec::new();
    for (i, s) in all.iter().enumerate() {
        let Some((hwnd, host, defview)) = create_box_window(s) else {
            for h in made {
                unsafe {
                    let _ = DestroyWindow(h);
                }
            }
            return false;
        };
        APPS.with(|v| {
            if let Some(a) = v.borrow_mut().get_mut(i) {
                a.hwnd = hwnd;
                a.host = host;
                a.defview = defview;
            }
        });
        // Every box claims its saved tabs before any box looks for unclaimed ones.
        set_claims(hwnd, &s.order);
        made.push(hwnd);
    }
    MAIN_HWND.store(made.first().map(|h| h.0 as isize).unwrap_or(0), SeqCst);
    refresh_all();
    log(&format!("{} box(es) on the desktop", made.len()));
    true
}

/// Re-read every box's tabs and files and repaint them (folders changed, a tab moved).
pub fn refresh_all() {
    for h in box_windows() {
        with_app(h, |a| a.reload());
        repaint(h);
    }
    if let Some(&h) = box_windows().first() {
        with_app(h, |a| a.settings.save());
    }
}

/// A new box showing `tab` (an existing folder), placed a little down-right of `from`.
pub fn add_box(from: HWND, tab: &str) -> Option<HWND> {
    let dpi = dpi_of(from);
    let mut s = with_app(from, |a| {
        let off = sc(40, dpi);
        let mut s = Settings::new_box(a.settings.x + off, a.settings.y + off, a.settings.w, a.settings.h);
        s.see_through = a.settings.see_through;
        s
    })?;
    s.order = vec![tab.to_string()];
    s.active = tab.to_string();
    let root = with_app(from, |a| a.root.clone())?;
    let (hwnd, host, defview) = create_box_window(&s)?;
    let mut app = App::new(s, root);
    app.hwnd = hwnd;
    app.host = host;
    app.defview = defview;
    set_claims(hwnd, &[tab.to_string()]);
    APPS.with(|v| v.borrow_mut().push(app));
    with_app(hwnd, |a| {
        a.reload();
        a.settings.save();
    });
    repaint(hwnd);
    log(&format!("new box for tab {tab}"));
    Some(hwnd)
}

/// Takes tab `name`'s remembered view and icon order out of a box's settings.
fn take_tab_settings(s: &mut Settings, name: &str) -> (Vec<(String, TabView)>, Vec<(String, Vec<String>)>) {
    let views = s.views.iter().filter(|(t, _)| t.eq_ignore_ascii_case(name)).cloned().collect();
    let orders = s.icon_orders.iter().filter(|(t, _)| t.eq_ignore_ascii_case(name)).cloned().collect();
    s.views.retain(|(t, _)| !t.eq_ignore_ascii_case(name));
    s.icon_orders.retain(|(t, _)| !t.eq_ignore_ascii_case(name));
    s.order.retain(|o| !o.eq_ignore_ascii_case(name));
    (views, orders)
}

/// Right-click a tab -> Move to -> another box (Some) or a new box (None). The folder stays
/// where it is; only which box shows it changes. Moving a box's last tab into another box
/// closes the emptied box.
pub fn move_tab(from: HWND, tab: usize, to: Option<HWND>) {
    let Some((name, count)) = with_app(from, |a| (a.tabs.get(tab).cloned(), a.tabs.len())) else { return };
    let Some(name) = name else { return };
    if to.is_none() && count <= 1 {
        message("This is the only tab in this box, so it's already in a box of its own.", MB_OK | MB_ICONINFORMATION);
        return;
    }
    let dest = match to {
        Some(h) => h,
        None => {
            // The new box claims the tab first, then this box lets it go.
            let Some(h) = add_box(from, &name) else {
                message("Couldn't make a new box.", MB_OK | MB_ICONWARNING);
                return;
            };
            h
        }
    };
    let Some((views, orders)) = with_app(from, |a| take_tab_settings(&mut a.settings, &name)) else { return };
    with_app(dest, |a| {
        if !a.settings.order.iter().any(|o| o.eq_ignore_ascii_case(&name)) {
            a.settings.order.push(name.clone());
        }
        a.settings.views.extend(views);
        a.settings.icon_orders.extend(orders);
        a.reload();
        if let Some(i) = a.tabs.iter().position(|t| t.eq_ignore_ascii_case(&name)) {
            a.switch_to(i);
        }
        a.settings.save();
    });
    log(&format!("tab {name} moved to another box"));
    if count <= 1 {
        remove_box(from, false);
    } else {
        with_app(from, |a| {
            a.reload();
            a.settings.save();
        });
        repaint(from);
    }
    bring_to_front(dest);
    repaint(dest);
}

/// Right-click -> New box: asks for a tab name, makes its folder and a box showing it.
pub fn new_box_with_tab(from: HWND) {
    let Some(name) = ask_text(from, "New box", "Name for the new box's first tab:", "") else { return };
    let name = match valid_tab_name(&name) {
        Ok(n) => n,
        Err(e) => {
            message(e, MB_OK | MB_ICONWARNING);
            return;
        }
    };
    let Some(dir) = with_app(from, |a| a.root.join(&name)) else { return };
    if dir.exists() {
        message(&format!("There's already a tab called \"{name}\"."), MB_OK | MB_ICONWARNING);
        return;
    }
    if let Err(e) = std::fs::create_dir(&dir) {
        message(&format!("Couldn't make the folder for that tab:\n{e}"), MB_OK | MB_ICONWARNING);
        return;
    }
    log(&format!("added tab {name}"));
    if add_box(from, &name).is_none() {
        message("Couldn't make a new box; the tab is in the first box instead.", MB_OK | MB_ICONWARNING);
        refresh_all();
    }
}

/// Removes box `hwnd` (never the last one). Its tabs and files stay; they show in the first
/// remaining box. `ask` = ask the user to confirm first.
pub fn remove_box(hwnd: HWND, ask: bool) {
    let others: Vec<HWND> = box_windows().into_iter().filter(|h| *h != hwnd).collect();
    let Some(&heir) = others.first() else {
        if ask {
            message("This is the only box.", MB_OK | MB_ICONINFORMATION);
        }
        return;
    };
    let Some(tabs) = with_app(hwnd, |a| a.tabs.clone()) else { return };
    if ask {
        let q = format!(
            "Remove this box?\n\nIts tabs ({}) move to the first box. No files or folders are touched.",
            tabs.join(", ")
        );
        if message(&q, MB_YESNO | MB_ICONQUESTION) != IDYES {
            return;
        }
    }
    // Hand the tabs (with their views and icon orders) to the first remaining box.
    let Some(moved) = with_app(hwnd, |a| {
        a.removing = true;
        tabs.iter().map(|t| (t.clone(), take_tab_settings(&mut a.settings, t))).collect::<Vec<_>>()
    }) else {
        return;
    };
    with_app(heir, |a| {
        for (t, (views, orders)) in moved {
            if !a.settings.order.iter().any(|o| o.eq_ignore_ascii_case(&t)) {
                a.settings.order.push(t);
            }
            a.settings.views.extend(views);
            a.settings.icon_orders.extend(orders);
        }
    });
    unsafe {
        let _ = DestroyWindow(hwnd);
    }
    APPS.with(|v| v.borrow_mut().retain(|a| a.hwnd != hwnd));
    log(&format!("removed a box (tabs {} moved)", tabs.join(", ")));
    refresh_all();
}

/// Bring a box in front of the other boxes (still under every normal window).
pub fn bring_to_front(hwnd: HWND) {
    restack(Some(hwnd));
}

/// The live box windows, or none if the box list is in use right now (restack is called
/// after menus and dialogs, possibly while a box's state is borrowed; then it just waits
/// for the housekeeping timer instead of tripping over the borrow).
fn box_windows_now() -> Vec<HWND> {
    APPS.with(|v| {
        v.try_borrow()
            .map(|apps| apps.iter().map(|a| a.hwnd).filter(|h| unsafe { !h.is_invalid() && IsWindow(Some(*h)).as_bool() }).collect())
            .unwrap_or_default()
    })
}

/// The box windows from top to bottom.
fn boxes_in_z_order() -> Vec<HWND> {
    let mine = box_windows_now();
    let mut out = Vec::new();
    unsafe {
        let mut h = GetTopWindow(None).unwrap_or_default();
        while !h.is_invalid() {
            if mine.contains(&h) {
                out.push(h);
            }
            h = GetWindow(h, GW_HWNDNEXT).unwrap_or_default();
        }
    }
    for h in mine {
        if !out.contains(&h) {
            out.push(h);
        }
    }
    out
}

/// Puts every box just above the desktop, under all normal windows, keeping their order
/// (with `front`, if given, in front of the other boxes). Each box in turn goes to the
/// bottom, top one first, so they end up in the same order. As the desktop's own windows
/// they can't go below it.
pub fn restack(front: Option<HWND>) {
    let mut order = boxes_in_z_order();
    if let Some(f) = front {
        if let Some(i) = order.iter().position(|h| *h == f) {
            let h = order.remove(i);
            order.insert(0, h);
        }
    }
    for h in order {
        unsafe {
            let _ = SetWindowPos(h, Some(HWND_BOTTOM), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        }
    }
}

/// True if the boxes are where they belong: from the top box down to the desktop there is
/// nothing but boxes (and hidden windows). A menu or dialog can lift a box above other
/// windows; the housekeeping timer puts it back.
pub fn boxes_settled() -> bool {
    let mine = box_windows_now();
    let order = boxes_in_z_order();
    let Some(&top) = order.first() else { return true };
    unsafe {
        let desktop = FindWindowW(w!("Progman"), PCWSTR::null()).unwrap_or_default();
        let mut h = top;
        while !h.is_invalid() && h != desktop {
            if !mine.contains(&h) && IsWindowVisible(h).as_bool() {
                return false;
            }
            h = GetWindow(h, GW_HWNDNEXT).unwrap_or_default();
        }
        h == desktop
    }
}
