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

/// Watches the tool folder (all tabs) and tells the box when anything changes.
fn start_watcher(root: PathBuf) {
    std::thread::spawn(move || unsafe {
        let wp = wide_path(&root);
        let Ok(h) = FindFirstChangeNotificationW(
            PCWSTR(wp.as_ptr()),
            true,
            FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_DIR_NAME | FILE_NOTIFY_CHANGE_LAST_WRITE,
        ) else {
            log("couldn't watch the tool folder; the box won't refresh by itself");
            return;
        };
        loop {
            WaitForSingleObject(h, INFINITE);
            let hw = MAIN_HWND.load(SeqCst);
            if hw != 0 {
                let _ = PostMessageW(Some(HWND(hw as _)), WM_APP_CHANGED, WPARAM(0), LPARAM(0));
            }
            if FindNextChangeNotification(h).is_err() {
                log("folder watch stopped");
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

        let boxes = Settings::load_all();
        let root = files::root_dir();
        log(&format!("tabs live in {}", root.display()));
        APPS.with(|v| *v.borrow_mut() = boxes.into_iter().map(|s| App::new(s, root.clone())).collect());
        start_watcher(root);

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
