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
            drop_over: None,
            missing: false,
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
        if !crate::droptarget::register(hwnd) {
            DragAcceptFiles(hwnd, true); // move-only fallback (WM_DROPFILES)
        }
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
    let all: Vec<(Settings, PathBuf)> = APPS.with(|v| v.borrow().iter().map(|a| (a.settings.clone(), a.root.clone())).collect());
    CLAIMS.with(|c| c.borrow_mut().clear());
    let mut made = Vec::new();
    for (i, (s, root)) in all.iter().enumerate() {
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
        set_claims(hwnd, root, &s.order);
        made.push(hwnd);
    }
    MAIN_HWND.store(made.first().map(|h| h.0 as isize).unwrap_or(0), SeqCst);
    refresh_all();
    crate::stack::tidy_all();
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

/// A new box showing `tab` (an existing folder in the same folder as box `from`), placed a
/// little down-right of `from`.
pub fn add_box(from: HWND, tab: &str) -> Option<HWND> {
    let root = with_app(from, |a| a.root.clone())?;
    add_box_in(from, &root, &[tab.to_string()])
}

/// A new box using folder `root` and showing `tabs` (existing subfolders of it), placed a
/// little down-right of `from`.
pub fn add_box_in(from: HWND, root: &Path, tabs: &[String]) -> Option<HWND> {
    let dpi = dpi_of(from);
    let mut s = with_app(from, |a| {
        let off = sc(40, dpi);
        let mut s = Settings::new_box(a.settings.x + off, a.settings.y + off, a.settings.w, a.settings.h);
        s.see_through = a.settings.see_through;
        s
    })?;
    s.order = tabs.to_vec();
    s.active = tabs.first().cloned().unwrap_or_default();
    s.folder = Some(root.to_path_buf());
    s.id = APPS.with(|v| v.borrow().iter().map(|a| a.settings.id).max().unwrap_or(0)) + 1;
    let (hwnd, host, defview) = create_box_window(&s)?;
    let mut app = App::new(s, root.to_path_buf());
    app.hwnd = hwnd;
    app.host = host;
    app.defview = defview;
    set_claims(hwnd, root, tabs);
    APPS.with(|v| v.borrow_mut().push(app));
    crate::watch_folder(root);
    with_app(hwnd, |a| {
        a.reload();
        a.settings.save();
    });
    repaint(hwnd);
    log(&format!("new box in {} for tabs {}", root.display(), tabs.join(", ")));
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

/// Right-click a tab -> Move to -> another box (Some) or a new box (None). If both boxes use
/// the same folder, the tab's folder stays where it is and only which box shows it changes.
/// If the other box uses a different folder, the tab's folder (with its files) moves there,
/// after asking. Moving a box's last tab into another box closes the emptied box.
pub fn move_tab(from: HWND, tab: usize, to: Option<HWND>) {
    if folder_missing(from) || to.is_some_and(folder_missing) {
        return;
    }
    let Some((name, count, root)) = with_app(from, |a| (a.tabs.get(tab).cloned(), a.tabs.len(), a.root.clone())) else { return };
    let Some(name) = name else { return };
    if to.is_none() && count <= 1 {
        message("This is the only tab in this box, so it's already in a box of its own.", MB_OK | MB_ICONINFORMATION);
        return;
    }
    if let Some(dest_root) = to.and_then(|h| with_app(h, |a| a.root.clone())) {
        if !files::same_dir(&root, &dest_root) {
            if dest_root.join(&name).exists() {
                message(
                    &format!("The other box's folder already has a tab called \"{name}\".\n\n{}", dest_root.display()),
                    MB_OK | MB_ICONWARNING,
                );
                return;
            }
            let q = format!(
                "The other box keeps its tabs in a different folder.\n\nMove the \"{name}\" folder and its files from\n{}\nto\n{}?",
                root.display(),
                dest_root.display()
            );
            if message(&q, MB_YESNO | MB_ICONQUESTION) != IDYES {
                return;
            }
            if !files::move_files(from, &[root.join(&name)], &dest_root) || !dest_root.join(&name).exists() {
                message("The folder couldn't be moved, so the tab stays where it is.", MB_OK | MB_ICONWARNING);
                refresh_all();
                return;
            }
        }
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

/// Right-click -> New box: asks which folder the new box keeps its tabs in (the Select
/// Folder window opens with this box's folder filled in, so Select Folder straight away
/// keeps them together). A folder no box uses yet shows its subfolders as tabs; otherwise
/// (or if it has none) it asks for the first tab's name and makes that folder.
pub fn new_box_with_tab(from: HWND) {
    let Some(root) = with_app(from, |a| a.root.clone()) else { return };
    let start = root.parent().map(Path::to_path_buf).unwrap_or_else(|| root.clone());
    let name = root.file_name().map(|n| n.to_string_lossy().into_owned());
    let Some(picked) = files::pick_folder(Some(from), "Choose the folder for the new box's tabs", &start, name.as_deref())
    else {
        return;
    };
    restack(None);
    let mut tabs = if folder_in_use(&picked) { Vec::new() } else { files::subfolders(&picked) };
    if tabs.is_empty() {
        let Some(name) = ask_first_tab(from, "New box", &picked) else { return };
        tabs = vec![name];
    }
    if add_box_in(from, &picked, &tabs).is_none() {
        message("Couldn't make a new box.", MB_OK | MB_ICONWARNING);
        refresh_all();
    }
}

/// Asks for a first tab's name and makes that folder in `folder`. None if cancelled or it
/// couldn't be made (the user has been told why).
fn ask_first_tab(owner: HWND, title: &str, folder: &Path) -> Option<String> {
    let name = ask_text(owner, title, "Name for the box's first tab:", "")?;
    let name = match valid_tab_name(&name) {
        Ok(n) => n,
        Err(e) => {
            message(e, MB_OK | MB_ICONWARNING);
            return None;
        }
    };
    let dir = folder.join(&name);
    if dir.exists() {
        message(&format!("There's already a tab called \"{name}\" in that folder."), MB_OK | MB_ICONWARNING);
        return None;
    }
    if let Err(e) = std::fs::create_dir(&dir) {
        message(&format!("Couldn't make the folder for that tab:\n{e}"), MB_OK | MB_ICONWARNING);
        return None;
    }
    log(&format!("added tab {name} in {}", folder.display()));
    Some(name)
}

/// Right-click -> Change this box's folder: points the box at another folder, either taking
/// its tab folders (and their files) along, or just showing what's in the new folder. The
/// box keeps its place, size and transparency (and, when the tabs move, their views).
/// Also how a box's folder gets "renamed": make the new folder, pick it, move the tabs.
pub fn change_folder(hwnd: HWND) {
    let Some((root, tabs)) = with_app(hwnd, |a| (a.root.clone(), a.tabs.clone())) else { return };
    let start = root.parent().map(Path::to_path_buf).unwrap_or_else(|| root.clone());
    let name = root.file_name().map(|n| n.to_string_lossy().into_owned());
    let Some(picked) = files::pick_folder(Some(hwnd), "Choose the new folder for this box's tabs", &start, name.as_deref())
    else {
        return;
    };
    restack(None);
    if files::same_dir(&picked, &root) {
        return; // nothing changes
    }
    // A folder inside one of this box's tabs (or the tab itself) can't hold those tabs.
    let inside_tab = tabs.iter().any(|t| {
        let tab = root.join(t).to_string_lossy().to_lowercase();
        let p = picked.to_string_lossy().to_lowercase();
        p == tab || p.starts_with(&(tab + "\\"))
    });
    if inside_tab {
        message("That folder is one of this box's tabs (or inside one), so it can't hold them.", MB_OK | MB_ICONWARNING);
        return;
    }
    let q = format!(
        "Point this box at\n{}\n\nYes = move this box's tabs ({}) and their files there.\nNo = leave them where they are and show the tabs in that folder instead.",
        picked.display(),
        tabs.join(", ")
    );
    // A missing folder has nothing to move: just point the box at the new one.
    let missing = with_app(hwnd, |a| a.missing).unwrap_or(false);
    let answer = if missing { IDNO } else { message(&q, MB_YESNOCANCEL | MB_ICONQUESTION) };
    let new_tabs = if answer == IDYES {
        let clash: Vec<&String> = tabs.iter().filter(|t| picked.join(t).exists()).collect();
        if !clash.is_empty() {
            let names: Vec<&str> = clash.iter().map(|s| s.as_str()).collect();
            message(
                &format!("That folder already has a folder called {}, so nothing was moved.", names.join(", ")),
                MB_OK | MB_ICONWARNING,
            );
            return;
        }
        let dirs: Vec<PathBuf> = tabs.iter().map(|t| root.join(t)).collect();
        let ok = files::move_files(hwnd, &dirs, &picked);
        if !ok || tabs.iter().any(|t| !picked.join(t).exists()) {
            message(
                "Not everything could be moved, so the box keeps its old folder.\n\nAnything that did move can be put back with Undo (Ctrl+Z) in Explorer.",
                MB_OK | MB_ICONWARNING,
            );
            refresh_all();
            return;
        }
        log(&format!("moved tabs {} from {} to {}", tabs.join(", "), root.display(), picked.display()));
        tabs.clone()
    } else if answer == IDNO {
        let mut t = if folder_in_use(&picked) { Vec::new() } else { files::subfolders(&picked) };
        if t.is_empty() {
            let Some(name) = ask_first_tab(hwnd, "Change this box's folder", &picked) else { return };
            t = vec![name];
        }
        t
    } else {
        return;
    };
    let moved = answer == IDYES;
    with_app(hwnd, |a| {
        a.root = picked.clone();
        a.settings.folder = Some(picked.clone());
        if missing {
            // Most likely the same folder, renamed or moved: keep the tab order and views
            // (tabs no longer there drop out at the reload; new ones are added).
        } else {
            if !moved {
                // The old tabs' views and icon orders don't belong to the new folder's tabs.
                a.settings.views.clear();
                a.settings.icon_orders.clear();
            }
            a.settings.order = new_tabs.clone();
        }
        a.settings.active = if moved || missing { a.settings.active.clone() } else { new_tabs[0].clone() };
        a.scroll = 0;
    });
    set_claims(hwnd, &picked, &new_tabs);
    crate::watch_folder(&picked);
    log(&format!("a box's tabs now live in {}", picked.display()));
    refresh_all();
    with_app(hwnd, |a| a.settings.save());
    repaint(hwnd);
    // The old folder, if the tabs moved out, nothing is left in it and no box uses it.
    if moved && !folder_in_use(&root) && files::visible_entries(&root).is_empty() {
        let q = format!("The old folder is empty now:\n{}\n\nSend it to the Recycle Bin?", root.display());
        if message(&q, MB_YESNO | MB_ICONQUESTION) == IDYES && !files::recycle(hwnd, &root) {
            message("Couldn't send the old folder to the Recycle Bin; it's still there.", MB_OK | MB_ICONWARNING);
        }
    }
}

/// Removes box `hwnd` (never the last one). Its tabs and files stay where they are; they
/// show in the first remaining box that uses the same folder, if there is one.
/// `ask` = ask the user to confirm first.
pub fn remove_box(hwnd: HWND, ask: bool) {
    let others: Vec<HWND> = box_windows().into_iter().filter(|h| *h != hwnd).collect();
    if others.is_empty() {
        if ask {
            message("This is the only box.", MB_OK | MB_ICONINFORMATION);
        }
        return;
    }
    let Some((tabs, root)) = with_app(hwnd, |a| (a.tabs.clone(), a.root.clone())) else { return };
    let heir = others.iter().copied().find(|h| with_app(*h, |a| files::same_dir(&a.root, &root)).unwrap_or(false));
    if ask {
        let q = if heir.is_some() {
            format!(
                "Remove this box?\n\nIts tabs ({}) move to another box using the same folder. No files or folders are touched.",
                tabs.join(", ")
            )
        } else {
            format!(
                "Remove this box?\n\nIts tabs ({}) and their files stay where they are, in\n{}\nbut no box will show them.",
                tabs.join(", "),
                root.display()
            )
        };
        if message(&q, MB_YESNO | MB_ICONQUESTION) != IDYES {
            return;
        }
    }
    // Hand the tabs (with their views and icon orders) to a remaining box using the same folder.
    let Some(moved) = with_app(hwnd, |a| {
        a.removing = true;
        tabs.iter().map(|t| (t.clone(), take_tab_settings(&mut a.settings, t))).collect::<Vec<_>>()
    }) else {
        return;
    };
    if let Some(heir) = heir {
        with_app(heir, |a| {
            for (t, (views, orders)) in moved {
                if !a.settings.order.iter().any(|o| o.eq_ignore_ascii_case(&t)) {
                    a.settings.order.push(t);
                }
                a.settings.views.extend(views);
                a.settings.icon_orders.extend(orders);
            }
        });
    }
    // A box under this one moves up to take its place in the stack.
    crate::stack::leave(hwnd);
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

/// The box the user clicked last, while it's the active window: it sits on top of the other
/// windows. 0 = none (every box sits just above the desktop).
static RAISED: AtomicIsize = AtomicIsize::new(0);

/// Clicking a box makes it the active window, on top of the others (Explorer included),
/// still see-through. When another window becomes active, `on_foreground` puts the boxes
/// back down just above the desktop.
pub fn raise(hwnd: HWND) {
    RAISED.store(hwnd.0 as isize, SeqCst);
    unsafe {
        let _ = SetForegroundWindow(hwnd);
        let _ = SetWindowPos(hwnd, Some(HWND_TOP), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
        crate::stack::bring_stack_forward(hwnd);
        if GetForegroundWindow() != hwnd {
            log("a clicked box didn't become the active window");
        }
    }
    start_foreground_watch();
}

/// Watches which window is active (once, from the first click on a box).
fn start_foreground_watch() {
    use windows::Win32::UI::Accessibility::SetWinEventHook;
    static STARTED: AtomicBool = AtomicBool::new(false);
    if STARTED.swap(true, SeqCst) {
        return;
    }
    unsafe {
        let hook = SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, None, Some(on_foreground), 0, 0, WINEVENT_OUTOFCONTEXT);
        if hook.is_invalid() {
            log("couldn't watch the active window; a clicked box stays on top until the next restack");
        }
    }
}

/// Another program's window became active: the clicked box goes back down with the others.
/// (Our own menus and dialogs don't count.)
unsafe extern "system" fn on_foreground(
    _hook: windows::Win32::UI::Accessibility::HWINEVENTHOOK,
    _event: u32,
    hwnd: HWND,
    _obj: i32,
    _child: i32,
    _thread: u32,
    _time: u32,
) {
    if RAISED.load(SeqCst) == 0 || hwnd.is_invalid() {
        return;
    }
    let mut pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
    }
    if pid == std::process::id() {
        return;
    }
    RAISED.store(0, SeqCst);
    restack(None);
}

/// Puts every box just above the desktop, under all normal windows, keeping their order
/// (with `front`, if given, in front of the other boxes). Each box in turn goes to the
/// bottom, top one first, so they end up in the same order. As the desktop's own windows
/// they can't go below it. While a clicked box is the active window, it stays on top instead.
pub fn restack(front: Option<HWND>) {
    let raised = RAISED.load(SeqCst);
    if raised != 0 {
        if box_windows_now().iter().any(|h| h.0 as isize == raised) {
            unsafe {
                let _ = SetWindowPos(HWND(raised as _), Some(HWND_TOP), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            }
            crate::stack::bring_stack_forward(HWND(raised as _));
            return;
        }
        RAISED.store(0, SeqCst); // that box is gone
    }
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
    if RAISED.load(SeqCst) != 0 {
        return true; // a clicked box is meant to be on top right now
    }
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
