//! The tool's own menu, Start with Windows, message boxes and the "type a name" box.

use crate::prelude::*;

pub const RUN_KEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
pub const RUN_NAME: PCWSTR = w!("KurtsFileTabs");

// Tool menu ids.
pub const ID_OPEN_FOLDER: usize = 1;
pub const ID_ADD: usize = 2;
pub const ID_RENAME: usize = 3;
pub const ID_REMOVE: usize = 4;
pub const ID_STARTUP: usize = 5;
pub const ID_EXIT: usize = 6;
pub const ID_ROLL: usize = 7;
pub const ID_VIEW_ICONS: usize = 8;
pub const ID_VIEW_DETAILS: usize = 9;
/// Background see-through levels: ID_SEE_THROUGH + index into SEE_THROUGH_LEVELS.
pub const ID_SEE_THROUGH: usize = 20;
/// Transparency -> Custom... (type any 0-90%).
pub const ID_SEE_CUSTOM: usize = 30;
// More than one box.
pub const ID_NEW_BOX: usize = 10;
pub const ID_REMOVE_BOX: usize = 11;
pub const ID_CHANGE_FOLDER: usize = 12;
pub const ID_MOVE_NEW: usize = 39;
/// Move the tab to another box: ID_MOVE_TO + that box's place in the other-boxes list.
pub const ID_MOVE_TO: usize = 40;

/// How a box is named in menus: its tabs ("Sales, Budget, Tools").
fn box_label(tabs: &[String]) -> String {
    let mut s = tabs.join(", ");
    if s.chars().count() > 48 {
        s = s.chars().take(46).collect::<String>() + "...";
    }
    format!("The box with {s}")
}

pub fn message(text: &str, flags: MESSAGEBOX_STYLE) -> MESSAGEBOX_RESULT {
    let t = wide(text);
    unsafe { MessageBoxW(None, PCWSTR(t.as_ptr()), w!("Kurts File Tabs"), flags | MB_TOPMOST | MB_SETFOREGROUND) }
}

// ---------------------------------------------------------------------------
// The tool's own menu (right-click a tab, the tab bar, or empty space in the box)
// ---------------------------------------------------------------------------

pub fn tool_menu(hwnd: HWND, tab: usize, pt: POINT) {
    let Some((name, dir, root)) = with_app(hwnd, |a| (a.tabs[tab].clone(), a.tab_dir(tab), a.root.clone())) else { return };
    let startup = startup_is_this_exe();
    let rolled = with_app(hwnd, |a| a.settings.rolled).unwrap_or(false);
    let details = with_app(hwnd, |a| a.settings.view_of(&name).details).unwrap_or(false);
    let see_through = with_app(hwnd, |a| a.settings.see_through).unwrap_or(100);
    // The other boxes, and which tabs they show.
    let others: Vec<(HWND, Vec<String>)> = CLAIMS.with(|c| c.borrow().iter().filter(|(h, _, _)| *h != hwnd).map(|(h, _, t)| (*h, t.clone())).collect());
    unsafe {
        let Ok(m) = CreatePopupMenu() else { return };
        let title = wide(&format!("Kurts File Tabs {VERSION}"));
        let _ = AppendMenuW(m, MF_STRING | MF_GRAYED, 0, PCWSTR(title.as_ptr()));
        // Where this box keeps its tabs (shown only; "Change this box's folder..." changes it).
        let folder = wide(&format!("Folder: {}", root.display()));
        let _ = AppendMenuW(m, MF_STRING | MF_GRAYED, 0, PCWSTR(folder.as_ptr()));
        let _ = AppendMenuW(m, MF_SEPARATOR, 0, None);
        let open = wide(&format!("Open the \"{name}\" folder"));
        let _ = AppendMenuW(m, MF_STRING, ID_OPEN_FOLDER, PCWSTR(open.as_ptr()));
        let _ = AppendMenuW(m, MF_SEPARATOR, 0, None);
        // Per tab, like Explorer per folder (Details view has sortable columns).
        let _ = AppendMenuW(m, MF_STRING | if details { MF_UNCHECKED } else { MF_CHECKED }, ID_VIEW_ICONS, w!("View as icons"));
        let _ = AppendMenuW(m, MF_STRING | if details { MF_CHECKED } else { MF_UNCHECKED }, ID_VIEW_DETAILS, w!("View as details"));
        // How see-through the background is: plain percentages, or any value (Custom...).
        // The numbers are transparency (0 = solid); stored as opacity.
        if let Ok(sub) = CreatePopupMenu() {
            for (i, lvl) in SEE_THROUGH_LEVELS.iter().enumerate() {
                let label = wide(&if *lvl >= 100 { "None (solid)".to_string() } else { format!("{}%", 100 - *lvl as u32) });
                let tick = if *lvl == see_through { MF_CHECKED } else { MF_UNCHECKED };
                let _ = AppendMenuW(sub, MF_STRING | tick, ID_SEE_THROUGH + i, PCWSTR(label.as_ptr()));
            }
            let custom = !SEE_THROUGH_LEVELS.contains(&see_through);
            let _ = AppendMenuW(sub, MF_SEPARATOR, 0, None);
            let label = wide(&if custom { format!("Custom ({}%)...", 100 - see_through as u32) } else { "Custom...".to_string() });
            let _ = AppendMenuW(sub, MF_STRING | if custom { MF_CHECKED } else { MF_UNCHECKED }, ID_SEE_CUSTOM, PCWSTR(label.as_ptr()));
            let _ = AppendMenuW(m, MF_POPUP, sub.0 as usize, w!("Transparency"));
        }
        let _ = AppendMenuW(m, MF_SEPARATOR, 0, None);
        let _ = AppendMenuW(m, MF_STRING, ID_ADD, w!("Add a tab..."));
        let ren = wide(&format!("Rename \"{name}\"..."));
        let _ = AppendMenuW(m, MF_STRING, ID_RENAME, PCWSTR(ren.as_ptr()));
        let rem = wide(&format!("Remove \"{name}\"..."));
        let _ = AppendMenuW(m, MF_STRING, ID_REMOVE, PCWSTR(rem.as_ptr()));
        // Move this tab to another box or a new one. The folder moves only if the other box keeps its tabs in a different folder (it asks first).
        if let Ok(sub) = CreatePopupMenu() {
            for (i, (_, tabs)) in others.iter().enumerate() {
                let label = wide(&box_label(tabs));
                let _ = AppendMenuW(sub, MF_STRING, ID_MOVE_TO + i, PCWSTR(label.as_ptr()));
            }
            if !others.is_empty() {
                let _ = AppendMenuW(sub, MF_SEPARATOR, 0, None);
            }
            let _ = AppendMenuW(sub, MF_STRING, ID_MOVE_NEW, w!("A new box"));
            let mv = wide(&format!("Move \"{name}\" to"));
            let _ = AppendMenuW(m, MF_POPUP, sub.0 as usize, PCWSTR(mv.as_ptr()));
        }
        let _ = AppendMenuW(m, MF_SEPARATOR, 0, None);
        let _ = AppendMenuW(m, MF_STRING, ID_NEW_BOX, w!("New box..."));
        let _ = AppendMenuW(m, MF_STRING, ID_CHANGE_FOLDER, w!("Change this box's folder..."));
        if !others.is_empty() {
            let _ = AppendMenuW(m, MF_STRING, ID_REMOVE_BOX, w!("Remove this box..."));
        }
        let _ = AppendMenuW(m, MF_SEPARATOR, 0, None);
        // Same as double-clicking the empty tab bar, for when the right end of the bar is
        // hard to reach. Ticked while rolled up; click again to open.
        let _ = AppendMenuW(m, MF_STRING | if rolled { MF_CHECKED } else { MF_UNCHECKED }, ID_ROLL, w!("Roll up"));
        let _ = AppendMenuW(m, MF_STRING | if startup { MF_CHECKED } else { MF_UNCHECKED }, ID_STARTUP, w!("Start with Windows"));
        let _ = AppendMenuW(m, MF_STRING, ID_EXIT, w!("Close Kurts File Tabs"));
        let _ = SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON, pt.x, pt.y, Some(0), hwnd, None);
        restack(None); // the menu lifted the box above other windows
        let _ = DestroyMenu(m);
        match cmd.0 as usize {
            ID_OPEN_FOLDER => files::open(&dir),
            ID_ADD => add_tab(hwnd),
            ID_RENAME => rename_tab(hwnd, tab),
            ID_REMOVE => remove_tab(hwnd, tab),
            ID_STARTUP => set_startup(!startup),
            ID_ROLL => toggle_roll(hwnd),
            ID_VIEW_ICONS => set_details(hwnd, tab, false),
            ID_VIEW_DETAILS => set_details(hwnd, tab, true),
            c if (ID_SEE_THROUGH..ID_SEE_THROUGH + SEE_THROUGH_LEVELS.len()).contains(&c) => {
                set_see_through(hwnd, SEE_THROUGH_LEVELS[c - ID_SEE_THROUGH])
            }
            ID_SEE_CUSTOM => ask_transparency(hwnd),
            ID_NEW_BOX => new_box_with_tab(hwnd),
            ID_REMOVE_BOX => remove_box(hwnd, true),
            ID_CHANGE_FOLDER => change_folder(hwnd),
            ID_MOVE_NEW => move_tab(hwnd, tab, None),
            c if c >= ID_MOVE_TO && c < ID_MOVE_TO + others.len() => move_tab(hwnd, tab, Some(others[c - ID_MOVE_TO].0)),
            ID_EXIT => {
                QUITTING.store(true, SeqCst);
                let _ = DestroyWindow(hwnd);
            }
            _ => {}
        }
    }
}

// ---------------------------------------------------------------------------
// Start with Windows (per-user Run entry pointing at this exe)
// ---------------------------------------------------------------------------

pub fn startup_is_this_exe() -> bool {
    let mut buf = [0u16; 1024];
    let mut size = (buf.len() * 2) as u32;
    let r = unsafe {
        RegGetValueW(HKEY_CURRENT_USER, RUN_KEY, RUN_NAME, RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr() as *mut _), Some(&mut size))
    };
    if r.0 != 0 {
        return false;
    }
    let n = (size as usize / 2).min(buf.len());
    let cmd = String::from_utf16_lossy(&buf[..n]).trim_end_matches('\0').to_string();
    let exe = std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default();
    !exe.is_empty() && cmd.trim().trim_matches('"').eq_ignore_ascii_case(&exe)
}

pub fn set_startup(on: bool) {
    unsafe {
        if on {
            let exe = std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default();
            let v = wide(&format!("\"{exe}\""));
            let r = RegSetKeyValueW(HKEY_CURRENT_USER, RUN_KEY, RUN_NAME, REG_SZ.0, Some(v.as_ptr() as *const _), (v.len() * 2) as u32);
            log(&format!("start with Windows on: {}", r.0));
        } else {
            let r = RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN_KEY, RUN_NAME);
            log(&format!("start with Windows off: {}", r.0));
        }
    }
}

// ---------------------------------------------------------------------------
// Small "type a name" box
// ---------------------------------------------------------------------------

pub const ID_EDIT: i32 = 100;
// Must be IDOK (1) / IDCANCEL (2): IsDialogMessage turns Enter into IDOK and Esc into
// IDCANCEL (with any other ids, Enter does nothing).
pub const ID_OK: i32 = 1;
pub const ID_CANCEL: i32 = 2;

thread_local! {
    pub static ASK_RESULT: RefCell<Option<String>> = const { RefCell::new(None) };
}

pub fn ask_text(owner: HWND, title: &str, prompt: &str, current: &str) -> Option<String> {
    ask_text_sel(owner, title, prompt, current, -1)
}

/// Like ask_text, but selects only the first `sel_end` characters (UTF-16 units) of the
/// current text; -1 selects all of it. Rename uses it to leave the extension unselected.
pub fn ask_text_sel(owner: HWND, title: &str, prompt: &str, current: &str, sel_end: isize) -> Option<String> {
    static CLASS_DONE: AtomicBool = AtomicBool::new(false);
    unsafe {
        let hinst = GetModuleHandleW(None).ok()?;
        let class = w!("KurtsFileTabsAsk");
        if !CLASS_DONE.swap(true, SeqCst) {
            let wc = WNDCLASSW {
                lpfnWndProc: Some(ask_proc),
                hInstance: hinst.into(),
                hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                hbrBackground: GetSysColorBrush(COLOR_BTNFACE),
                lpszClassName: class,
                ..Default::default()
            };
            RegisterClassW(&wc);
        }
        let dpi = dpi_of(owner);
        let s = |v: i32| sc(v, dpi);
        let (w, h) = (s(300), s(150));
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let title_w = wide(title);
        let prompt_w = wide(prompt);
        let dlg = CreateWindowExW(
            WS_EX_DLGMODALFRAME | WS_EX_TOPMOST,
            class,
            PCWSTR(title_w.as_ptr()),
            WS_POPUP | WS_CAPTION | WS_SYSMENU,
            pt.x - w / 2,
            pt.y - s(20),
            w,
            h,
            None,
            None,
            Some(hinst.into()),
            None,
        )
        .ok()?;
        let f = font(dpi, 12, FW_NORMAL.0 as i32);
        let cur = wide(current);
        let child = |cls: PCWSTR, text: PCWSTR, style: WINDOW_STYLE, x: i32, y: i32, cw: i32, ch: i32, id: i32| {
            let c = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                cls,
                text,
                WS_CHILD | WS_VISIBLE | style,
                s(x),
                s(y),
                s(cw),
                s(ch),
                Some(dlg),
                Some(HMENU(id as isize as *mut _)),
                Some(hinst.into()),
                None,
            )
            .unwrap_or_default();
            SendMessageW(c, WM_SETFONT, Some(WPARAM(f.0 as usize)), Some(LPARAM(1)));
            c
        };
        child(w!("STATIC"), PCWSTR(prompt_w.as_ptr()), WINDOW_STYLE(0), 14, 12, 270, 18, -1);
        // A one-line EDIT always draws its text at the top, so the caret touches the top
        // border. Instead: a white bordered frame (looks like a normal edit box) with a
        // borderless edit, exactly one text line tall, centred inside it.
        const SS_WHITERECT: u32 = 0x6;
        child(w!("STATIC"), w!(""), WS_BORDER | WS_CLIPSIBLINGS | WINDOW_STYLE(SS_WHITERECT), 14, 36, 262, 26, -1);
        let text_h = {
            use windows::Win32::Graphics::Gdi::{GetDC, GetTextMetricsW, ReleaseDC, TEXTMETRICW};
            let dc = GetDC(Some(dlg));
            let old = SelectObject(dc, f.into());
            let mut tm = TEXTMETRICW::default();
            let _ = GetTextMetricsW(dc, &mut tm);
            SelectObject(dc, old);
            ReleaseDC(Some(dlg), dc);
            tm.tmHeight.max(1)
        };
        let (fx, fy, fw, fh) = (s(14), s(36), s(262), s(26));
        let edit = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("EDIT"),
            PCWSTR(cur.as_ptr()),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | WS_CLIPSIBLINGS | WINDOW_STYLE(0x0080), // ES_AUTOHSCROLL
            fx + s(5),
            fy + (fh - text_h) / 2,
            fw - s(10),
            text_h,
            Some(dlg),
            Some(HMENU(ID_EDIT as isize as *mut _)),
            Some(hinst.into()),
            None,
        )
        .unwrap_or_default();
        SendMessageW(edit, WM_SETFONT, Some(WPARAM(f.0 as usize)), Some(LPARAM(1)));
        // Child windows stack in creation order with the FIRST on top, so the frame (made
        // first) would cover the edit. Lift the edit above it.
        let _ = SetWindowPos(edit, Some(HWND_TOP), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        child(w!("BUTTON"), w!("OK"), WS_TABSTOP | WINDOW_STYLE(BS_DEFPUSHBUTTON as u32), 106, 72, 80, 28, ID_OK);
        child(w!("BUTTON"), w!("Cancel"), WS_TABSTOP, 196, 72, 80, 28, ID_CANCEL);
        SendMessageW(edit, EM_LIMITTEXT, Some(WPARAM(250)), Some(LPARAM(0)));
        SendMessageW(edit, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(sel_end)));
        let _ = ShowWindow(dlg, SW_SHOWNORMAL);
        let _ = SetForegroundWindow(dlg);
        let _ = SetFocus(Some(edit));

        ASK_RESULT.with(|r| *r.borrow_mut() = None);
        let mut msg = MSG::default();
        while IsWindow(Some(dlg)).as_bool() {
            if GetMessageW(&mut msg, None, 0, 0).0 <= 0 {
                PostQuitMessage(0);
                break;
            }
            if !IsDialogMessageW(dlg, &msg).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        let _ = DeleteObject(f.into());
        restack(None); // the name box lifted its box above other windows
        ASK_RESULT.with(|r| r.borrow_mut().take())
    }
}

pub unsafe extern "system" fn ask_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_COMMAND => {
                let id = (wp.0 & 0xFFFF) as i32;
                if id == ID_OK {
                    if let Ok(edit) = GetDlgItem(Some(hwnd), ID_EDIT) {
                        let mut buf = [0u16; 256];
                        let n = GetWindowTextW(edit, &mut buf).max(0) as usize;
                        ASK_RESULT.with(|r| *r.borrow_mut() = Some(String::from_utf16_lossy(&buf[..n])));
                    }
                    let _ = DestroyWindow(hwnd);
                } else if id == ID_CANCEL {
                    let _ = DestroyWindow(hwnd);
                }
                LRESULT(0)
            }
            WM_CLOSE => {
                let _ = DestroyWindow(hwnd);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}
