//! Names every module shares: the Windows API items main.rs used to import, plus every
//! module's items (this keeps one shared namespace across the modules).

pub use std::cell::RefCell;
pub use std::path::{Path, PathBuf};
pub use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering::SeqCst};

pub use crate::files::{Item, wide, wide_path};
pub use windows::Win32::Foundation::{
    ERROR_ALREADY_EXISTS, GetLastError, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
};
pub use windows::Win32::Graphics::Gdi::{
    BeginPaint, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, COLOR_BTNFACE, CreateFontW, DEFAULT_CHARSET, DeleteObject, EndPaint,
    FW_NORMAL, GetSysColorBrush, HFONT, InvalidateRect, MONITOR_DEFAULTTONULL, MonitorFromRect,
    OUT_DEFAULT_PRECIS, PAINTSTRUCT, ScreenToClient, SelectObject,
};
pub use windows::Win32::Storage::FileSystem::{
    FILE_NOTIFY_CHANGE_DIR_NAME, FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE,
    FindFirstChangeNotificationW, FindNextChangeNotification,
};
pub use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
pub use windows::Win32::System::Ole::OleInitialize;
pub use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW,
};
pub use windows::Win32::System::Threading::{CreateMutexW, INFINITE, WaitForSingleObject};
pub use windows::Win32::UI::Controls::{EM_LIMITTEXT, EM_SETSEL, WM_MOUSELEAVE};
pub use windows::Win32::UI::HiDpi::GetDpiForWindow;
pub use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, SetFocus, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VK_CONTROL,
};
pub use windows::Win32::UI::Shell::{DragAcceptFiles, DragFinish, DragQueryFileW, DragQueryPoint, HDROP};
pub use windows::Win32::UI::WindowsAndMessaging::*;
pub use windows::core::{BOOL, PCWSTR, s, w};

pub use crate::app::*;
pub use crate::boxes::*;
pub use crate::desktop::*;
pub use crate::layout::*;
pub use crate::menu::*;
pub use crate::paint::*;
pub use crate::settings::*;
pub use crate::tabs::*;
pub use crate::window::*;
pub(crate) use crate::files;
pub use crate::{MAIN_HWND, QUITTING, VERSION};
