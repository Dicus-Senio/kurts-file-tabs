//! Log file and settings.ini (both in %LOCALAPPDATA%\KurtsFileTabs).

use crate::prelude::*;

// ---------------------------------------------------------------------------
// Log + settings (both in %LOCALAPPDATA%\KurtsFileTabs; if this exe is started from inside
// an MSIX-packaged app, Windows may redirect that to the package's private copy)
// ---------------------------------------------------------------------------

pub fn data_dir() -> PathBuf {
    let d = PathBuf::from(std::env::var("LOCALAPPDATA").unwrap_or_default()).join("KurtsFileTabs");
    let _ = std::fs::create_dir_all(&d);
    d
}

pub fn log(line: &str) {
    use std::io::Write;
    let path = data_dir().join("kurtsfiletabs.log");
    // Keep it small: start over past 512 KB.
    if std::fs::metadata(&path).map(|m| m.len() > 512 * 1024).unwrap_or(false) {
        let _ = std::fs::remove_file(&path);
    }
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "{t} {line}");
    }
}

#[derive(Clone)]
pub struct Settings {
    /// Box position and size in SCREEN pixels: exactly where the user left it.
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub active: String,
    pub order: Vec<String>,
    /// Rolled up to just the tab bar (double-click the empty part of the bar).
    /// `h` stays the open height.
    pub rolled: bool,
    /// Per-tab view and sort (icons, or a Details view sortable by Name, Type,
    /// Date modified, Size). Keyed by tab name; tabs not listed use TabView::default().
    pub views: Vec<(String, TabView)>,
    /// The user's own icon order per tab (dragged by hand). File names in order; files
    /// not listed (new ones) go at the end. Details view ignores it (sorted by column).
    pub icon_orders: Vec<(String, Vec<String>)>,
    /// Details column widths Name, Type, Date, Size in 96-dpi pixels, once the user drags
    /// one. None = automatic (Name fills the box). One set for all tabs.
    pub col_widths: Option<[i32; 4]>,
    /// How solid the background is, in percent: 100 = solid, 80 / 60 / 40 = see-through
    /// (any 10-100 via Custom...). Text and icons always stay solid.
    pub see_through: u8,
    /// The folder this box keeps its tabs in (each tab is a subfolder). None only before
    /// it's known: a settings file from before boxes had their own folder, or a fresh install.
    pub folder: Option<PathBuf>,
    /// This box's number, so another box can say it sits under it (unique, from 1).
    pub id: u32,
    /// Snapped under the box with this id (a stack, top to bottom); 0 = on its own.
    pub under: u32,
}

/// How one tab shows its files. Remembered per tab, like Explorer per folder.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct TabView {
    pub details: bool,
    pub key: files::SortKey,
    pub ascending: bool,
}

impl Default for TabView {
    fn default() -> Self {
        TabView { details: false, key: files::SortKey::Name, ascending: true }
    }
}

impl TabView {
    pub fn to_ini(self) -> String {
        format!(
            "{},{},{}",
            if self.details { "details" } else { "icons" },
            self.key.as_str(),
            if self.ascending { "asc" } else { "desc" }
        )
    }
    pub fn from_ini(s: &str) -> TabView {
        let p: Vec<&str> = s.split(',').map(str::trim).collect();
        TabView {
            details: p.first() == Some(&"details"),
            key: files::SortKey::parse(p.get(1).copied().unwrap_or("name")),
            ascending: p.get(2) != Some(&"desc"),
        }
    }
}

impl Settings {
    pub fn view_of(&self, tab: &str) -> TabView {
        self.views.iter().find(|(t, _)| t.eq_ignore_ascii_case(tab)).map(|(_, v)| *v).unwrap_or_default()
    }

    pub fn icon_order_of(&self, tab: &str) -> Option<&Vec<String>> {
        self.icon_orders.iter().find(|(t, _)| t.eq_ignore_ascii_case(tab)).map(|(_, o)| o)
    }

    pub fn set_icon_order(&mut self, tab: &str, order: Vec<String>) {
        self.icon_orders.retain(|(t, _)| !t.eq_ignore_ascii_case(tab));
        self.icon_orders.push((tab.to_string(), order));
    }

    pub fn set_view(&mut self, tab: &str, v: TabView) {
        self.views.retain(|(t, _)| !t.eq_ignore_ascii_case(tab));
        if v != TabView::default() {
            self.views.push((tab.to_string(), v));
        }
    }
    pub fn path() -> PathBuf {
        data_dir().join("settings.ini")
    }

    /// A box's settings before anything is known: the first-run spot, 80% background.
    pub fn new_box(x: i32, y: i32, w: i32, h: i32) -> Settings {
        Settings {
            x,
            y,
            w,
            h,
            active: String::new(),
            order: Vec::new(),
            rolled: false,
            views: Vec::new(),
            icon_orders: Vec::new(),
            col_widths: None,
            see_through: 80,
            folder: None,
            id: 0,
            under: 0,
        }
    }

    /// Every box's settings, in order. The file has one "[box]" section per box; an older
    /// single-box file (no sections) is one box. Always at least one.
    pub fn load_all() -> Vec<Settings> {
        let (x, y, w, h) = FIRST_RECT;
        let mut boxes: Vec<Settings> = Vec::new();
        if let Ok(text) = std::fs::read_to_string(Self::path()) {
            if !text.contains("[box]") {
                // An older single-box file: keep a copy before it's rewritten in the new format.
                let backup = data_dir().join("settings-0.1.ini");
                if !backup.exists() {
                    let _ = std::fs::write(&backup, &text);
                    log("kept the 0.1.x settings as settings-0.1.ini");
                }
            }
            for line in text.lines() {
                if line.trim() == "[box]" {
                    boxes.push(Settings::new_box(x, y, w, h));
                    continue;
                }
                if boxes.is_empty() {
                    if line.trim_start().starts_with(';') || line.trim().is_empty() {
                        continue;
                    }
                    boxes.push(Settings::new_box(x, y, w, h)); // older file: no sections
                }
                let s = boxes.last_mut().expect("one box at least");
                // iconorder:<tab name><TAB>file1|file2|...  (a TAB and | can't be in names)
                if let Some(rest) = line.strip_prefix("iconorder:") {
                    if let Some((tab, list)) = rest.split_once('\t') {
                        let names = list.split('|').filter(|n| !n.is_empty()).map(str::to_string).collect();
                        s.icon_orders.push((tab.to_string(), names));
                    }
                    continue;
                }
                if let Some(rest) = line.strip_prefix("columns=") {
                    let n: Vec<i32> = rest.split(',').filter_map(|v| v.trim().parse().ok()).collect();
                    if n.len() == 4 {
                        s.col_widths = Some([n[0], n[1], n[2], n[3]]);
                    }
                    continue;
                }
                // view:<tab name>=details,date,desc  (tab names may contain '=', the value can't)
                if let Some(rest) = line.strip_prefix("view:") {
                    if let Some((tab, v)) = rest.rsplit_once('=') {
                        s.views.push((tab.to_string(), TabView::from_ini(v)));
                    }
                    continue;
                }
                let Some((k, v)) = line.split_once('=') else { continue };
                let n = v.trim().parse::<i32>();
                match k.trim() {
                    "x" => s.x = n.unwrap_or(s.x),
                    "y" => s.y = n.unwrap_or(s.y),
                    "w" => s.w = n.unwrap_or(s.w),
                    "h" => s.h = n.unwrap_or(s.h),
                    "active" => s.active = v.trim().to_string(),
                    "folder" if !v.trim().is_empty() => s.folder = Some(PathBuf::from(v.trim())),
                    "order" => s.order = v.split('|').map(|t| t.trim().to_string()).filter(|t| !t.is_empty()).collect(),
                    "rolled" => s.rolled = v.trim() == "1",
                    "id" => s.id = v.trim().parse().unwrap_or(0),
                    "under" => s.under = v.trim().parse().unwrap_or(0),
                    "seethrough" => s.see_through = n.map(|p| p.clamp(10, 100) as u8).unwrap_or(s.see_through),
                    _ => {}
                }
            }
        }
        if boxes.is_empty() {
            boxes.push(Settings::new_box(x, y, w, h));
        }
        // Every box gets a unique id (older files have none); a link to a box that isn't
        // there (or to itself, or a loop) is dropped.
        let mut next = boxes.iter().map(|b| b.id).max().unwrap_or(0);
        let mut seen = Vec::new();
        for b in boxes.iter_mut() {
            if b.id == 0 || seen.contains(&b.id) {
                next += 1;
                b.id = next;
            }
            seen.push(b.id);
        }
        let ids: Vec<(u32, u32)> = boxes.iter().map(|b| (b.id, b.under)).collect();
        for b in boxes.iter_mut() {
            let mut cur = b.under;
            let mut steps = 0;
            while cur != 0 && cur != b.id && steps <= ids.len() {
                cur = ids.iter().find(|(i, _)| *i == cur).map(|(_, u)| *u).unwrap_or(u32::MAX);
                steps += 1;
            }
            if b.under != 0 && (cur == b.id || cur == u32::MAX || steps > ids.len()) {
                b.under = 0;
            }
        }
        // Two boxes under the same box: only the first keeps the link.
        let mut taken = Vec::new();
        for b in boxes.iter_mut() {
            if b.under != 0 {
                if taken.contains(&b.under) {
                    b.under = 0;
                } else {
                    taken.push(b.under);
                }
            }
        }
        boxes
    }

    /// One box's section of the file.
    fn to_ini(&self) -> String {
        let mut text = format!(
            "[box]\r\nid={}\r\nunder={}\r\nfolder={}\r\nx={}\r\ny={}\r\nw={}\r\nh={}\r\nrolled={}\r\nseethrough={}\r\nactive={}\r\norder={}\r\n",
            self.id,
            self.under,
            self.folder.as_ref().map(|p| p.display().to_string()).unwrap_or_default(),
            self.x,
            self.y,
            self.w,
            self.h,
            self.rolled as u8,
            self.see_through,
            self.active,
            self.order.join("|")
        );
        for (tab, v) in &self.views {
            text.push_str(&format!("view:{tab}={}\r\n", v.to_ini()));
        }
        if let Some(c) = self.col_widths {
            text.push_str(&format!("columns={},{},{},{}\r\n", c[0], c[1], c[2], c[3]));
        }
        for (tab, names) in &self.icon_orders {
            text.push_str(&format!("iconorder:{tab}\t{}\r\n", names.join("|")));
        }
        text
    }

    /// Something changed: the file is written once the current message is handled
    /// (save_all, called from the window procedure), with every box in it.
    pub fn save(&self) {
        SETTINGS_DIRTY.store(true, SeqCst);
    }
}

pub static SETTINGS_DIRTY: AtomicBool = AtomicBool::new(false);

/// Writes settings.ini with every box, if anything changed. Skipped (and tried again next
/// time) if a box's state is in use right now.
pub fn save_all() {
    if !SETTINGS_DIRTY.load(SeqCst) {
        return;
    }
    let Some(text) = APPS.with(|v| {
        v.try_borrow().ok().map(|apps| {
            let mut text = String::from(
                "; Kurts File Tabs settings: one [box] section per box (position in screen pixels).\r\n; Each box shows the subfolders of its folder= as tabs; this only remembers which box\r\n; shows them, their order and views.\r\n",
            );
            for a in apps.iter() {
                text.push_str(&a.settings.to_ini());
            }
            text
        })
    }) else {
        return;
    };
    SETTINGS_DIRTY.store(false, SeqCst);
    if let Err(e) = std::fs::write(Settings::path(), text) {
        log(&format!("couldn't save settings: {e}"));
    }
}
