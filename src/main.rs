// Kurts File Tabs.
//
// Boxes on the desktop with named tabs. Each tab is a real folder:
//     <Desktop's parent>\Kurts File Tabs\<tab name>\
// Drop files on a box (or on a tab) to move them in; drag them out to move them out.
// Double-click opens; right-click a file for the normal Windows file menu; right-click a
// tab or the box for the tool's own menu (add / rename / remove tab, boxes, transparency,
// Start with Windows, version).
//
// How it stays on the desktop: each box is a top-level window OWNED by the desktop window
// (Progman), kept just above the desktop and under every normal window, and drawn with
// Direct2D into a DirectComposition surface so it can be see-through (see boxes.rs and
// paint.rs).

#![windows_subsystem = "windows"]

mod app;
mod boxes;
mod desktop;
mod droptarget;
mod stack;
mod files;
mod layout;
mod menu;
mod paint;
mod prelude;
mod settings;
mod tabs;
mod window;

use prelude::*;
pub(crate) use settings::log;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

pub static QUITTING: AtomicBool = AtomicBool::new(false);
pub static MAIN_HWND: AtomicIsize = AtomicIsize::new(0);

// ---------------------------------------------------------------------------
// Start-up
// ---------------------------------------------------------------------------

fn dpi_aware() {
    unsafe {
        if let Ok(u) = GetModuleHandleW(w!("user32.dll")) {
            if let Some(f) = GetProcAddress(u, s!("SetProcessDpiAwarenessContext")) {
                let f: unsafe extern "system" fn(isize) -> i32 = std::mem::transmute(f);
                f(-4); // PER_MONITOR_AWARE_V2
            }
        }
    }
}

/// Folders already being watched (one watcher per box folder, however many boxes share it).
static WATCHED: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(Vec::new());

/// Watches a box's folder (all its tabs) and tells the boxes when anything changes. Does
/// nothing if that folder is already watched.
pub fn watch_folder(root: &std::path::Path) {
    {
        let Ok(mut w) = WATCHED.lock() else { return };
        if w.iter().any(|p| files::same_dir(p, root)) {
            return;
        }
        w.push(root.to_path_buf());
    }
    let root = root.to_path_buf();
    std::thread::spawn(move || unsafe {
        let wp = wide_path(&root);
        let Ok(h) = FindFirstChangeNotificationW(
            PCWSTR(wp.as_ptr()),
            true,
            FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_DIR_NAME | FILE_NOTIFY_CHANGE_LAST_WRITE,
        ) else {
            log(&format!("couldn't watch {}; its box won't refresh by itself", root.display()));
            // Forget it, so it's watched once it's there (a missing folder that comes back).
            if let Ok(mut w) = WATCHED.lock() {
                w.retain(|p| !files::same_dir(p, &root));
            }
            return;
        };
        loop {
            WaitForSingleObject(h, INFINITE);
            let hw = MAIN_HWND.load(SeqCst);
            if hw != 0 {
                let _ = PostMessageW(Some(HWND(hw as _)), WM_APP_CHANGED, WPARAM(0), LPARAM(0));
            }
            if FindNextChangeNotification(h).is_err() {
                log(&format!("stopped watching {}", root.display()));
                let _ = windows::Win32::Storage::FileSystem::FindCloseChangeNotification(h);
                // Forget it, so the folder can be watched again if a box uses it later.
                if let Ok(mut w) = WATCHED.lock() {
                    w.retain(|p| !files::same_dir(p, &root));
                }
                return;
            }
        }
    });
}

fn main() {
    dpi_aware();
    unsafe {
        let _single = CreateMutexW(None, true, w!("Local\\KurtsFileTabs.SingleInstance"));
        if GetLastError() == ERROR_ALREADY_EXISTS {
            return; // already running
        }
        let _ = OleInitialize(None);
        if !crate::paint::init_graphics() {
            message("Kurts File Tabs couldn't start its graphics (see kurtsfiletabs.log).", MB_OK | MB_ICONWARNING);
            return;
        }
        // "start v<version> pid <pid>" so a release script can find this start in the log.
        log(&format!("start v{VERSION} pid {} (Kurts File Tabs)", std::process::id()));

        // Each box's folder: as saved; a box saved before boxes had their own folder uses the
        // one they all shared; a fresh install asks.
        let fresh = !Settings::path().exists();
        let mut boxes = Settings::load_all();
        for s in boxes.iter_mut() {
            if s.folder.is_none() {
                s.folder = Some(if fresh { files::first_run_folder() } else { files::legacy_root_dir() });
                s.save();
            }
        }
        APPS.with(|v| {
            *v.borrow_mut() = boxes
                .into_iter()
                .map(|s| {
                    let root = s.folder.clone().unwrap_or_default();
                    // Not created if missing: the box says it's missing instead (see App::reload).
                    log(&format!("a box's tabs live in {}", root.display()));
                    watch_folder(&root);
                    App::new(s, root)
                })
                .collect()
        });

        let inst = GetModuleHandleW(None).unwrap_or_default();
        let class = BOX_CLASS;
        let wc = WNDCLASSW {
            style: CS_DBLCLKS,
            lpfnWndProc: Some(wndproc),
            hInstance: inst.into(),
            lpszClassName: class,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            ..Default::default()
        };
        RegisterClassW(&wc);

        // If Explorer restarts, the desktop window (and our boxes with it) is destroyed:
        // wait for the new desktop and put the boxes back.
        loop {
            if !open_all_boxes() {
                std::thread::sleep(std::time::Duration::from_secs(3));
                continue;
            }
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).into() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            save_all();
            if QUITTING.load(SeqCst) {
                break;
            }
            // Close any box window still standing, so all come back together.
            REOPENING.store(true, SeqCst);
            for h in box_windows() {
                if IsWindow(Some(h)).as_bool() {
                    let _ = DestroyWindow(h);
                }
            }
            REOPENING.store(false, SeqCst);
            std::thread::sleep(std::time::Duration::from_secs(3));
        }
        log("exit");
    }
}
