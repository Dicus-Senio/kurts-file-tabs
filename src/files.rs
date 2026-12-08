//! Everything that touches disk and the Windows shell: where the tab folders live, the
//! settings file, listing files, moving files, icons, the normal Windows file menu, and
//! dragging files out.
//!
//! Where files live: BESIDE the Desktop folder, in a folder named after the tool, one
//! subfolder per tab:
//!     <Desktop's parent>\Kurts File Tabs\<tab name>\
//! It sits on the same drive as the Desktop (and in the same synced folder, if OneDrive
//! syncs the Desktop), so moving files in and out is an instant rename.
//! (Not inside the Desktop folder: even marked hidden, it would show as a faded folder on
//! the desktop whenever "Show hidden items" is on, and Windows has no per-folder setting for
//! that. Older builds did keep it there; root_dir() moves such a folder here once.)

use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};

use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_HIDDEN, FILE_FLAGS_AND_ATTRIBUTES, GetFileAttributesW, INVALID_FILE_ATTRIBUTES, SetFileAttributesW,
};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Ole::DROPEFFECT_MOVE;
use windows::Win32::UI::Controls::IImageList;
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::{
    CMINVOKECOMMANDINFO, FOLDERID_Desktop, IContextMenu, IContextMenu2, IContextMenu3, ILCreateFromPathW,
    ILFindLastID, ILFree, IShellFolder, KNOWN_FOLDER_FLAG, SHBindToParent, SHCreateDataObject, SHDoDragDrop,
    SHFILEINFOW, SHFILEOPSTRUCTW, SHFileOperationW, SHGFI_SYSICONINDEX, SHGFI_TYPENAME, SHGetFileInfoW, SHGetImageList,
    SHGetKnownFolderPath, ShellExecuteW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreatePopupMenu, DestroyIcon, DestroyMenu, HICON, SW_SHOWNORMAL, SetForegroundWindow, TPM_RETURNCMD,
    TPM_RIGHTBUTTON, TrackPopupMenu,
};
use windows::core::{Interface, PCSTR, PCWSTR, w};

use crate::log;

pub const APP_FOLDER: &str = "Kurts File Tabs";
pub const FIRST_TAB: &str = "Files";

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn wide_path(p: &Path) -> Vec<u16> {
    p.as_os_str().encode_wide().chain(std::iter::once(0)).collect()
}

// ---------------------------------------------------------------------------
// Folders
// ---------------------------------------------------------------------------

/// The real Desktop folder (which may be redirected, e.g. into OneDrive).
pub fn desktop_dir() -> PathBuf {
    unsafe {
        if let Ok(p) = SHGetKnownFolderPath(&FOLDERID_Desktop, KNOWN_FOLDER_FLAG(0), None) {
            let s = p.to_string().unwrap_or_default();
            CoTaskMemFree(Some(p.0 as _));
            if !s.is_empty() {
                return PathBuf::from(s);
            }
        }
    }
    PathBuf::from(std::env::var("USERPROFILE").unwrap_or_default()).join("Desktop")
}

/// <Desktop's parent>\Kurts File Tabs (beside the Desktop, never on it), created if needed.
/// Moves a folder left by older builds (<Desktop>\Kurts File Tabs) here the first time.
pub fn root_dir() -> PathBuf {
    let desktop = desktop_dir();
    let base = desktop.parent().map(Path::to_path_buf).unwrap_or_else(|| desktop.clone());
    let root = base.join(APP_FOLDER);
    let old = desktop.join(APP_FOLDER);
    if old.exists() && !root.exists() {
        // Same drive: a rename, so every file moves at once, intact.
        match std::fs::rename(&old, &root) {
            Ok(()) => log(&format!("moved the tool folder from {} to {}", old.display(), root.display())),
            Err(e) => log(&format!("couldn't move {} to {}: {e} (using the old place)", old.display(), root.display())),
        }
        if !root.exists() {
            return old; // keep working from the old place rather than lose sight of files
        }
    } else if old.exists() {
        log(&format!("both {} and {} exist; using the new one, old left alone", old.display(), root.display()));
    }
    if !root.exists() {
        match std::fs::create_dir_all(&root) {
            Ok(()) => log(&format!("created {}", root.display())),
            Err(e) => log(&format!("couldn't create {}: {e}", root.display())),
        }
    }
    // Not on the desktop, so it needn't be hidden (and the user should see it in Explorer).
    unsafe {
        let wp = wide_path(&root);
        let a = GetFileAttributesW(PCWSTR(wp.as_ptr()));
        if a != INVALID_FILE_ATTRIBUTES && a & FILE_ATTRIBUTE_HIDDEN.0 != 0 {
            let _ = SetFileAttributesW(PCWSTR(wp.as_ptr()), FILE_FLAGS_AND_ATTRIBUTES(a & !FILE_ATTRIBUTE_HIDDEN.0));
            log("un-hid the tool folder");
        }
    }
    root
}

fn hidden_or_system(m: &std::fs::Metadata) -> bool {
    m.file_attributes() & (0x2 | 0x4) != 0
}

/// Tab names = the subfolders of the root, in the saved order, then any new ones A-Z.
/// Makes the first tab if there are none.
pub fn list_tabs(root: &Path, order: &[String]) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(root)
        .map(|rd| {
            rd.flatten()
                .filter(|e| e.metadata().map(|m| m.is_dir() && !hidden_or_system(&m)).unwrap_or(false))
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    if names.is_empty() {
        let _ = std::fs::create_dir_all(root.join(FIRST_TAB));
        names.push(FIRST_TAB.to_string());
    }
    names.sort_by_key(|n| {
        let pos = order.iter().position(|o| o.eq_ignore_ascii_case(n)).unwrap_or(usize::MAX);
        (pos, n.to_lowercase())
    });
    names
}

pub struct Item {
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
    /// 48 px icon for icon view, 16 px for details view.
    pub icon: HICON,
    pub small_icon: HICON,
    /// The icon's index in the system image list: the key for the drawing code's icon
    /// cache, the same for every file that shows the same icon. -1 = none.
    pub icon_index: i32,
    /// Details view columns: Name, Type, Date modified, Size.
    pub type_name: String,
    /// Last write time as a FILETIME (100 ns since 1601, UTC).
    pub modified: u64,
    pub size: u64,
}

impl Drop for Item {
    fn drop(&mut self) {
        unsafe {
            if !self.icon.is_invalid() {
                let _ = DestroyIcon(self.icon);
            }
            if !self.small_icon.is_invalid() {
                let _ = DestroyIcon(self.small_icon);
            }
        }
    }
}

/// How a tab's files are ordered. Folders always come first, like Explorer.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SortKey {
    Name,
    Type,
    Date,
    Size,
}

impl SortKey {
    pub fn as_str(self) -> &'static str {
        match self {
            SortKey::Name => "name",
            SortKey::Type => "type",
            SortKey::Date => "date",
            SortKey::Size => "size",
        }
    }
    pub fn parse(s: &str) -> SortKey {
        match s {
            "type" => SortKey::Type,
            "date" => SortKey::Date,
            "size" => SortKey::Size,
            _ => SortKey::Name,
        }
    }
}

pub fn sort_items(items: &mut [Item], key: SortKey, ascending: bool) {
    items.sort_by(|a, b| {
        let folders_first = b.is_dir.cmp(&a.is_dir);
        let by_name = || a.name.to_lowercase().cmp(&b.name.to_lowercase());
        let main = match key {
            SortKey::Name => by_name(),
            SortKey::Type => a.type_name.to_lowercase().cmp(&b.type_name.to_lowercase()).then_with(by_name),
            SortKey::Date => a.modified.cmp(&b.modified).then_with(by_name),
            SortKey::Size => a.size.cmp(&b.size).then_with(by_name),
        };
        folders_first.then(if ascending { main } else { main.reverse() })
    });
}

/// The files in one tab, in the given order. Hidden/system files (desktop.ini) skipped.
pub fn list_items(dir: &Path, key: SortKey, ascending: bool) -> Vec<Item> {
    let mut v: Vec<Item> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .filter_map(|e| {
                    let m = e.metadata().ok()?;
                    if hidden_or_system(&m) {
                        return None;
                    }
                    let path = e.path();
                    let (icon, small_icon, type_name, icon_index) = shell_info(&path);
                    Some(Item {
                        name: e.file_name().to_string_lossy().into_owned(),
                        is_dir: m.is_dir(),
                        icon,
                        small_icon,
                        icon_index,
                        type_name,
                        modified: m.last_write_time(),
                        size: if m.is_dir() { 0 } else { m.file_size() },
                        path,
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    sort_items(&mut v, key, ascending);
    v
}

/// The file's shell icons (48 px like the desktop's "Medium icons", and 16 px) and its type
/// name as Explorer shows it ("Microsoft Excel Worksheet", "File folder").
fn shell_info(path: &Path) -> (HICON, HICON, String, i32) {
    thread_local! {
        static BIG: Option<IImageList> = unsafe { SHGetImageList::<IImageList>(2 /* SHIL_EXTRALARGE */).ok() };
        static SMALL: Option<IImageList> = unsafe { SHGetImageList::<IImageList>(1 /* SHIL_SMALL */).ok() };
    }
    unsafe {
        let wp = wide_path(path);
        let mut info = SHFILEINFOW::default();
        let r = SHGetFileInfoW(
            PCWSTR(wp.as_ptr()),
            FILE_FLAGS_AND_ATTRIBUTES(0),
            Some(&mut info),
            size_of::<SHFILEINFOW>() as u32,
            SHGFI_SYSICONINDEX | SHGFI_TYPENAME,
        );
        if r == 0 {
            return (HICON::default(), HICON::default(), String::new(), -1);
        }
        let n = info.szTypeName.iter().position(|&c| c == 0).unwrap_or(info.szTypeName.len());
        let type_name = String::from_utf16_lossy(&info.szTypeName[..n]);
        let get = |l: &Option<IImageList>| l.as_ref().and_then(|l| l.GetIcon(info.iIcon, 1 /* ILD_TRANSPARENT */).ok()).unwrap_or_default();
        (BIG.with(get), SMALL.with(get), type_name, info.iIcon)
    }
}

/// "11/29/2026 8:50 PM" in local time, like Explorer's Date modified.
pub fn format_date(ft: u64) -> String {
    use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
    use windows::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};
    if ft == 0 {
        return String::new();
    }
    let f = FILETIME { dwLowDateTime: ft as u32, dwHighDateTime: (ft >> 32) as u32 };
    let mut utc = SYSTEMTIME::default();
    let mut local = SYSTEMTIME::default();
    unsafe {
        if FileTimeToSystemTime(&f, &mut utc).is_err() || SystemTimeToTzSpecificLocalTime(None, &utc, &mut local).is_err() {
            return String::new();
        }
    }
    let (h12, ampm) = match local.wHour {
        0 => (12, "AM"),
        1..=11 => (local.wHour, "AM"),
        12 => (12, "PM"),
        h => (h - 12, "PM"),
    };
    format!("{}/{}/{} {}:{:02} {}", local.wMonth, local.wDay, local.wYear, h12, local.wMinute, ampm)
}

/// "1 KB", "1,234 KB" like Explorer (rounded up to whole KB). Folders: blank.
pub fn format_size(item: &Item) -> String {
    if item.is_dir {
        return String::new();
    }
    let kb = item.size.div_ceil(1024);
    let digits = kb.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    format!("{out} KB")
}

// ---------------------------------------------------------------------------
// Moving files (shell file operation: progress, "replace?" prompts, Undo all work)
// ---------------------------------------------------------------------------

/// Moves `files` into `dest`. Returns false if nothing was moved or the user cancelled.
pub fn move_files(owner: HWND, files: &[PathBuf], dest: &Path) -> bool {
    if files.is_empty() {
        return false;
    }
    let mut from: Vec<u16> = Vec::new();
    for f in files {
        from.extend(f.as_os_str().encode_wide());
        from.push(0);
    }
    from.push(0); // double-NUL ends the list
    let mut to: Vec<u16> = dest.as_os_str().encode_wide().collect();
    to.push(0);
    to.push(0);
    let mut op = SHFILEOPSTRUCTW {
        hwnd: owner,
        wFunc: 1, // FO_MOVE
        pFrom: PCWSTR(from.as_ptr()),
        pTo: PCWSTR(to.as_ptr()),
        fFlags: 0x0040 | 0x0200, // FOF_ALLOWUNDO | FOF_NOCONFIRMMKDIR
        ..Default::default()
    };
    let r = unsafe { SHFileOperationW(&mut op) };
    log(&format!("move {} item(s) to {}: result {r}, aborted {}", files.len(), dest.display(), op.fAnyOperationsAborted.as_bool()));
    r == 0 && !op.fAnyOperationsAborted.as_bool()
}

/// Sends `path` to the Recycle Bin (no extra prompt: the caller has already asked). Used for
/// a removed tab's EMPTIED folder. Not a plain remove_dir: OneDrive marks its folders
/// read-only, and remove_dir then fails with "Access is denied". The shell copes.
pub fn recycle(owner: HWND, path: &Path) -> bool {
    let mut from: Vec<u16> = path.as_os_str().encode_wide().collect();
    from.push(0);
    from.push(0);
    let mut op = SHFILEOPSTRUCTW {
        hwnd: owner,
        wFunc: 3, // FO_DELETE
        pFrom: PCWSTR(from.as_ptr()),
        fFlags: 0x0040 | 0x0010 | 0x0004, // FOF_ALLOWUNDO (Recycle Bin) | FOF_NOCONFIRMATION | FOF_SILENT
        ..Default::default()
    };
    let r = unsafe { SHFileOperationW(&mut op) };
    let gone = !path.exists();
    log(&format!("recycle {}: result {r}, gone {gone}", path.display()));
    gone
}

/// What a tab really holds, leaving out hidden/system files such as desktop.ini (those
/// stay with the folder and go to the Recycle Bin with it).
pub fn visible_entries(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .filter(|e| e.metadata().map(|m| !hidden_or_system(&m)).unwrap_or(true))
                .map(|e| e.path())
                .collect()
        })
        .unwrap_or_default()
}

/// Double-click: open the file (or the folder, in Explorer).
pub fn open(path: &Path) {
    let wp = wide_path(path);
    unsafe {
        ShellExecuteW(None, w!("open"), PCWSTR(wp.as_ptr()), None, None, SW_SHOWNORMAL);
    }
}

// ---------------------------------------------------------------------------
// The normal Windows file menu (Open with, Send to, Delete, Properties...)
// ---------------------------------------------------------------------------

thread_local! {
    /// While the shell menu is open, its owner-drawn and lazily filled submenus (Open with,
    /// Send to) need our window's menu messages forwarded to it.
    pub static ACTIVE_MENU: std::cell::RefCell<Option<IContextMenu>> = const { std::cell::RefCell::new(None) };
}

/// Forward a menu message to the open shell menu. Returns Some(result) if it was handled.
pub fn forward_menu_msg(msg: u32, wp: windows::Win32::Foundation::WPARAM, lp: windows::Win32::Foundation::LPARAM) -> Option<isize> {
    ACTIVE_MENU.with(|m| {
        let m = m.borrow();
        let cm = m.as_ref()?;
        unsafe {
            if let Ok(cm3) = cm.cast::<IContextMenu3>() {
                let mut res = windows::Win32::Foundation::LRESULT(0);
                if cm3.HandleMenuMsg2(msg, wp, lp, Some(&mut res)).is_ok() {
                    return Some(res.0);
                }
            } else if let Ok(cm2) = cm.cast::<IContextMenu2>() {
                if cm2.HandleMenuMsg(msg, wp, lp).is_ok() {
                    return Some(0);
                }
            }
        }
        None
    })
}

/// Full PIDLs for files that all sit in one folder; freed by the caller with free_pidls.
fn pidls_for(paths: &[PathBuf]) -> Vec<*mut ITEMIDLIST> {
    paths
        .iter()
        .map(|p| {
            let wp = wide_path(p);
            unsafe { ILCreateFromPathW(PCWSTR(wp.as_ptr())) }
        })
        .filter(|p| !p.is_null())
        .collect()
}

fn free_pidls(v: Vec<*mut ITEMIDLIST>) {
    for p in v {
        unsafe { ILFree(Some(p)) };
    }
}

/// Shows the shell's own right-click menu for `paths` (all in the same folder) at `pt`.
pub fn shell_menu(hwnd: HWND, paths: &[PathBuf], pt: POINT) {
    let full = pidls_for(paths);
    if full.is_empty() {
        return;
    }
    unsafe {
        let run = || -> windows::core::Result<()> {
            let parent: IShellFolder = SHBindToParent(full[0], None)?;
            let children: Vec<*const ITEMIDLIST> = full.iter().map(|p| ILFindLastID(*p) as *const ITEMIDLIST).collect();
            let cm: IContextMenu = parent.GetUIObjectOf(hwnd, &children, None)?;
            let menu = CreatePopupMenu()?;
            cm.QueryContextMenu(menu, 0, 1, 0x7FFF, 0 /* CMF_NORMAL */).ok()?;
            ACTIVE_MENU.with(|m| *m.borrow_mut() = Some(cm.clone()));
            let _ = SetForegroundWindow(hwnd);
            let cmd = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, pt.x, pt.y, Some(0), hwnd, None);
            ACTIVE_MENU.with(|m| *m.borrow_mut() = None);
            crate::boxes::restack(None); // the menu lifted the box above other windows
            let _ = DestroyMenu(menu);
            if cmd.0 > 0 {
                let info = CMINVOKECOMMANDINFO {
                    cbSize: size_of::<CMINVOKECOMMANDINFO>() as u32,
                    hwnd,
                    lpVerb: PCSTR((cmd.0 - 1) as usize as *const u8),
                    nShow: SW_SHOWNORMAL.0,
                    ..Default::default()
                };
                cm.InvokeCommand(&info)?;
            }
            Ok(())
        };
        if let Err(e) = run() {
            log(&format!("shell menu failed: {e}"));
        }
    }
    free_pidls(full);
}

/// Drag the selected files out of the box (to the desktop, Explorer...). ALWAYS a move,
/// never a copy, wherever it lands, so files are in exactly one place (dropping in moves too).
pub fn drag_out(hwnd: HWND, folder: &Path, paths: &[PathBuf]) {
    let full = pidls_for(paths);
    if full.is_empty() {
        return;
    }
    unsafe {
        let fw = wide_path(folder);
        let folder_pidl = ILCreateFromPathW(PCWSTR(fw.as_ptr()));
        let children: Vec<*const ITEMIDLIST> = full.iter().map(|p| ILFindLastID(*p) as *const ITEMIDLIST).collect();
        match SHCreateDataObject::<_, windows::Win32::System::Com::IDataObject>(
            Some(folder_pidl as *const ITEMIDLIST),
            Some(&children),
            None::<&windows::Win32::System::Com::IDataObject>,
        ) {
            Ok(data) => {
                let r = SHDoDragDrop(Some(hwnd), &data, None, DROPEFFECT_MOVE);
                log(&format!("drag out of {} item(s): {:?}", paths.len(), r.map(|e| e.0)));
            }
            Err(e) => log(&format!("drag out failed: {e}")),
        }
        if !folder_pidl.is_null() {
            ILFree(Some(folder_pidl));
        }
    }
    free_pidls(full);
}
