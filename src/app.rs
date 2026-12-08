//! The app state (one UI thread, one App per box) and the active tab's files.

use crate::prelude::*;

// ---------------------------------------------------------------------------
// App state (one UI thread; never hold the borrow across a menu, dialog, file operation or
// drag, because those run their own message loops and re-enter wndproc)
// ---------------------------------------------------------------------------

pub struct App {
    /// This box's window.
    pub hwnd: HWND,
    pub settings: Settings,
    pub root: PathBuf,
    pub tabs: Vec<String>,
    pub active: usize,
    pub items: Vec<Item>,
    pub selected: Vec<bool>,
    pub hover: Option<usize>,
    pub scroll: i32,
    pub tab_rects: Vec<RECT>,
    pub plus_rect: RECT,
    pub host: HWND,
    pub defview: HWND,
    /// Dragging a tab to reorder it: where the press started, and
    /// whether it has moved far enough to count as a drag.
    pub tab_drag: Option<(i32, bool)>,
    /// Tab bar slid left by this many pixels (mouse wheel over the bar).
    pub tab_scroll: i32,
    /// Right edge of the tab area (the grab area is to its right).
    pub tabs_right: i32,
    /// Slide the tab bar so the active tab shows whole at the next paint.
    pub reveal_active: bool,
    /// Dragging files inside the box: reorder in icon view, or onto another tab.
    pub item_drag: Option<ItemDrag>,
    /// Dragging a column edge in details view: (column 0-3, press x, widths at the press).
    pub col_drag: Option<(usize, i32, [i32; 4])>,
    /// Being removed (Remove this box / its last tab moved away): closing it doesn't end the app.
    pub removing: bool,
}

#[derive(Clone, Copy)]
pub struct ItemDrag {
    /// The item pressed, and where (client pixels).
    pub item: usize,
    pub start: POINT,
    /// Moved far enough to be a drag (else it was a click).
    pub moving: bool,
    /// Icon view: drop would put the files before this index (0..=len).
    pub insert_at: Option<usize>,
    /// Over another tab's name: drop moves the files into that tab.
    pub over_tab: Option<usize>,
    /// Ctrl was held at the press (Ctrl+click toggles; no "select just this" on release).
    pub ctrl: bool,
}

/// While dragging files inside the box: where would a drop land? Over another tab's name =
/// move into that tab. In icon view's file area = put them before this index. Pure (no
/// with_app) so it can run inside one.
pub fn drag_target(a: &App, client: &RECT, dpi: i32, x: i32, y: i32) -> (Option<usize>, Option<usize>) {
    if y < sc(BAR_H, dpi) {
        if x >= 0 && x < a.tabs_right {
            if let Some(t) = a.tab_rects.iter().position(|r| in_rect(r, x, y)) {
                if t != a.active {
                    return (Some(t), None);
                }
            }
        }
        return (None, None);
    }
    let n = a.items.len();
    if a.view().details || n == 0 {
        return (None, None);
    }
    let last = item_rect(client, dpi, a.scroll, n - 1, false);
    if y >= last.bottom {
        return (None, Some(n));
    }
    // The nearest cell; left half = before it, right half = after it.
    let (i, r) = (0..n)
        .map(|i| (i, item_rect(client, dpi, a.scroll, i, false)))
        .min_by_key(|(_, r)| {
            let dx = (r.left + r.right) / 2 - x;
            let dy = (r.top + r.bottom) / 2 - y;
            dx * dx + dy * dy
        })
        .unwrap();
    (None, Some(if x > (r.left + r.right) / 2 { i + 1 } else { i }))
}

thread_local! {
    /// One App per box, in the order they're saved.
    pub static APPS: RefCell<Vec<App>> = const { RefCell::new(Vec::new()) };
    /// Which box shows which tabs, kept apart from APPS so one box can see the others'
    /// tabs while its own App is borrowed. Same order as APPS; the first box also shows any
    /// tab folder no box has claimed yet (a folder made in Explorer, a removed box's tabs).
    pub static CLAIMS: RefCell<Vec<(HWND, Vec<String>)>> = const { RefCell::new(Vec::new()) };
}

/// Runs f on the App of the box `hwnd` (None if there's no such box).
pub fn with_app<R>(hwnd: HWND, f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APPS.with(|v| v.borrow_mut().iter_mut().find(|a| a.hwnd == hwnd).map(f))
}

/// Every box's window, in order.
pub fn box_windows() -> Vec<HWND> {
    APPS.with(|v| v.borrow().iter().map(|a| a.hwnd).filter(|h| !h.is_invalid()).collect())
}

/// Record which tabs box `hwnd` shows (at the end of every reload).
pub fn set_claims(hwnd: HWND, tabs: &[String]) {
    CLAIMS.with(|c| {
        let mut c = c.borrow_mut();
        match c.iter_mut().find(|(h, _)| *h == hwnd) {
            Some((_, t)) => *t = tabs.to_vec(),
            None => c.push((hwnd, tabs.to_vec())),
        }
    });
}

pub fn drop_claims(hwnd: HWND) {
    CLAIMS.with(|c| c.borrow_mut().retain(|(h, _)| *h != hwnd));
}

/// (is box `hwnd` the first box, tab names the other boxes show).
fn claims_for(hwnd: HWND) -> (bool, Vec<String>) {
    CLAIMS.with(|c| {
        let c = c.borrow();
        let first = c.first().is_none_or(|(h, _)| *h == hwnd);
        let others = c.iter().filter(|(h, _)| *h != hwnd).flat_map(|(_, t)| t.iter().cloned()).collect();
        (first, others)
    })
}

impl App {
    pub fn tab_dir(&self, i: usize) -> PathBuf {
        self.root.join(&self.tabs[i.min(self.tabs.len().saturating_sub(1))])
    }

    /// Re-read the tab folders and the active tab's files (keeps the selection by name).
    /// A box shows the tab folders in its own list; the first box also shows folders no
    /// box has claimed. A box (other than the first) whose folders are all gone closes.
    pub fn reload(&mut self) {
        let active_name = self.tabs.get(self.active).cloned().unwrap_or_else(|| self.settings.active.clone());
        let (first, others) = claims_for(self.hwnd);
        let has = |list: &[String], t: &str| list.iter().any(|o| o.eq_ignore_ascii_case(t));
        let mine: Vec<String> = files::list_tabs(&self.root, &self.settings.order)
            .into_iter()
            .filter(|t| has(&self.settings.order, t) || (first && !has(&others, t)))
            .collect();
        if mine.is_empty() {
            // Nothing left to show (its folders were deleted or renamed in Explorer): this
            // box goes away; keep the old list until it does, so nothing indexes an empty one.
            log("a box has no tab folders left; closing it");
            unsafe {
                let _ = PostMessageW(Some(self.hwnd), WM_APP_REMOVE_BOX, WPARAM(0), LPARAM(0));
            }
            if self.tabs.is_empty() {
                self.tabs = self.settings.order.first().cloned().into_iter().collect();
            }
            if self.tabs.is_empty() {
                return;
            }
        } else {
            self.tabs = mine;
        }
        set_claims(self.hwnd, &self.tabs);
        self.active = self.tabs.iter().position(|t| t.eq_ignore_ascii_case(&active_name)).unwrap_or(0);
        let kept: Vec<String> =
            self.items.iter().zip(&self.selected).filter(|(_, s)| **s).map(|(i, _)| i.name.clone()).collect();
        self.items = self.load_items(self.active);
        self.selected = self.items.iter().map(|i| kept.contains(&i.name)).collect();
        self.hover = None;
        // Remember the order as it is now (so new folders keep their place next time).
        self.settings.order = self.tabs.clone();
        self.settings.active = self.tabs[self.active].clone();
    }

    pub fn switch_to(&mut self, i: usize) {
        self.reveal_active = true;
        if i < self.tabs.len() && i != self.active {
            self.active = i;
            self.items = self.load_items(i);
            self.selected = vec![false; self.items.len()];
            self.hover = None;
            self.scroll = 0;
            self.settings.active = self.tabs[i].clone();
            self.settings.save();
        }
    }

    /// Tab i's files in display order: Details view sorts by its column; icon view uses
    /// the user's own order if one has been dragged (new files at the end), else the same sort.
    pub fn load_items(&self, i: usize) -> Vec<Item> {
        let tab = &self.tabs[i];
        let v = self.settings.view_of(tab);
        let mut items = files::list_items(&self.tab_dir(i), v.key, v.ascending);
        if !v.details {
            if let Some(order) = self.settings.icon_order_of(tab) {
                items.sort_by_key(|it| order.iter().position(|n| n.eq_ignore_ascii_case(&it.name)).unwrap_or(usize::MAX));
            }
        }
        items
    }

    /// The active tab's view and sort.
    pub fn view(&self) -> TabView {
        self.tabs.get(self.active).map(|t| self.settings.view_of(t)).unwrap_or_default()
    }

    pub fn selected_paths(&self) -> Vec<PathBuf> {
        self.items.iter().zip(&self.selected).filter(|(_, s)| **s).map(|(i, _)| i.path.clone()).collect()
    }
}
