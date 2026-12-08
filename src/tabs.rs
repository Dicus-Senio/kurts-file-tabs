//! Tabs: add, rename, remove, view, sort, icon order (each tab is a folder).

use crate::prelude::*;

/// Click a column header: sort by it; click the same one again to reverse. Date and Size
/// start newest / largest first, Name and Type start A-Z (like Explorer).
pub fn sort_by(hwnd: HWND, key: files::SortKey) {
    with_app(hwnd, |a| {
        let tab = a.tabs[a.active].clone();
        let mut v = a.settings.view_of(&tab);
        if v.key == key {
            v.ascending = !v.ascending;
        } else {
            v.key = key;
            v.ascending = matches!(key, files::SortKey::Name | files::SortKey::Type);
        }
        a.settings.set_view(&tab, v);
        a.settings.save();
        a.reload();
        log(&format!("tab {tab}: sort {}", v.to_ini()));
    });
    repaint(hwnd);
}

/// Icon view: put the selected files before index idx (0..=len) and save that order for
/// the tab (drag icons to set your own order, kept per tab).
pub fn reorder_icons(hwnd: HWND, idx: usize) {
    with_app(hwnd, |a| {
        let n = a.items.len().min(a.selected.len());
        let idx = idx.min(n);
        let before = a.selected[..idx].iter().filter(|s| **s).count();
        let mut moving = Vec::new();
        let mut rest = Vec::new();
        for i in 0..n {
            let name = a.items[i].name.clone();
            if a.selected[i] { moving.push(name) } else { rest.push(name) }
        }
        if moving.is_empty() {
            return;
        }
        let at = (idx - before).min(rest.len());
        rest.splice(at..at, moving);
        let tab = a.tabs[a.active].clone();
        log(&format!("tab {tab}: icon order {}", rest.join(" | ")));
        a.settings.set_icon_order(&tab, rest);
        a.settings.save();
        a.reload();
    });
}

/// A file in this box was renamed: keep its place in the tab's own icon order, keep it
/// selected, and show the new name straight away.
pub fn renamed_file(hwnd: HWND, old_path: &std::path::Path, new_name: &str) {
    let old_name = old_path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let tab = old_path.parent().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    with_app(hwnd, |a| {
        if let Some(order) = a.settings.icon_order_of(&tab).cloned() {
            let order = order.into_iter().map(|n| if n == old_name { new_name.to_string() } else { n }).collect();
            a.settings.set_icon_order(&tab, order);
            a.settings.save();
        }
        a.reload();
        for (i, item) in a.items.iter().enumerate() {
            if let Some(s) = a.selected.get_mut(i) {
                *s = item.name == new_name;
            }
        }
    });
    repaint(hwnd);
}

/// The box's background: 100 = solid, less = see-through.
pub fn set_see_through(hwnd: HWND, level: u8) {
    with_app(hwnd, |a| {
        a.settings.see_through = level;
        a.settings.save();
    });
    log(&format!("transparency {}% (opacity {level}%)", 100 - level as u32));
    repaint(hwnd);
}

/// Transparency -> Custom...: type any transparency from 0 (solid) to 90% (capped so the
/// box never disappears completely).
pub fn ask_transparency(hwnd: HWND) {
    let Some(opacity) = with_app(hwnd, |a| a.settings.see_through) else { return };
    let current = (100 - opacity as u32).to_string();
    let Some(text) = ask_text(hwnd, "Transparency", "Transparency in percent (0 = solid, up to 90):", &current) else { return };
    let digits = text.trim().trim_end_matches('%').trim();
    match digits.parse::<u32>() {
        Ok(t) if t <= 90 => set_see_through(hwnd, (100 - t) as u8),
        _ => {
            message("Please type a number from 0 to 90.", MB_OK | MB_ICONWARNING);
        }
    }
}

/// Switch a tab between icons and details.
pub fn set_details(hwnd: HWND, tab: usize, details: bool) {
    with_app(hwnd, |a| {
        let Some(name) = a.tabs.get(tab).cloned() else { return };
        let mut v = a.settings.view_of(&name);
        v.details = details;
        a.settings.set_view(&name, v);
        a.settings.save();
        a.scroll = 0;
        a.reload();
        log(&format!("tab {name}: view {}", v.to_ini()));
    });
    repaint(hwnd);
}

// ---------------------------------------------------------------------------
// Tabs: add, rename, remove (each tab is a folder, so these are folder operations)
// ---------------------------------------------------------------------------

pub fn valid_tab_name(name: &str) -> Result<String, &'static str> {
    let n = name.trim().trim_end_matches('.').to_string();
    if n.is_empty() {
        return Err("A tab needs a name.");
    }
    if n.chars().any(|c| "\\/:*?\"<>|".contains(c) || (c as u32) < 32) {
        return Err("Tab names can't contain  \\ / : * ? \" < > |");
    }
    Ok(n)
}

pub fn add_tab(hwnd: HWND) {
    if folder_missing(hwnd) {
        return;
    }
    let Some(name) = ask_text(hwnd, "Add a tab", "Name for the new tab:", "") else { return };
    let name = match valid_tab_name(&name) {
        Ok(n) => n,
        Err(e) => {
            message(e, MB_OK | MB_ICONWARNING);
            return;
        }
    };
    let Some(dir) = with_app(hwnd, |a| a.root.join(&name)) else { return };
    if dir.exists() {
        message(&format!("There's already a tab called \"{name}\"."), MB_OK | MB_ICONWARNING);
        return;
    }
    if let Err(e) = std::fs::create_dir(&dir) {
        message(&format!("Couldn't make the folder for that tab:\n{e}"), MB_OK | MB_ICONWARNING);
        return;
    }
    log(&format!("added tab {name}"));
    with_app(hwnd, |a| {
        a.settings.order.push(name.clone());
        a.reload();
        let i = a.tabs.iter().position(|t| *t == name).unwrap_or(0);
        a.active = usize::MAX;
        a.switch_to(i);
        a.settings.save();
    });
    repaint(hwnd);
}

pub fn rename_tab(hwnd: HWND, i: usize) {
    if folder_missing(hwnd) {
        return;
    }
    let Some(old) = with_app(hwnd, |a| a.tabs.get(i).cloned()).flatten() else { return };
    let Some(name) = ask_text(hwnd, "Rename tab", "New name for this tab:", &old) else { return };
    let name = match valid_tab_name(&name) {
        Ok(n) => n,
        Err(e) => {
            message(e, MB_OK | MB_ICONWARNING);
            return;
        }
    };
    if name == old {
        return;
    }
    let Some((from, to)) = with_app(hwnd, |a| (a.root.join(&old), a.root.join(&name))) else { return };
    if to.exists() && !name.eq_ignore_ascii_case(&old) {
        message(&format!("There's already a tab called \"{name}\"."), MB_OK | MB_ICONWARNING);
        return;
    }
    if let Err(e) = std::fs::rename(&from, &to) {
        message(
            &format!("Couldn't rename the tab's folder (is a file in it open?):\n{e}"),
            MB_OK | MB_ICONWARNING,
        );
        return;
    }
    log(&format!("renamed tab {old} -> {name}"));
    with_app(hwnd, |a| {
        for (t, _) in a.settings.views.iter_mut() {
            if t.eq_ignore_ascii_case(&old) {
                *t = name.clone();
            }
        }
        for (t, _) in a.settings.icon_orders.iter_mut() {
            if t.eq_ignore_ascii_case(&old) {
                *t = name.clone();
            }
        }
        for o in a.settings.order.iter_mut() {
            if o.eq_ignore_ascii_case(&old) {
                *o = name.clone();
            }
        }
        if a.settings.active.eq_ignore_ascii_case(&old) {
            a.settings.active = name.clone();
        }
        if let Some(t) = a.tabs.get_mut(i) {
            *t = name.clone();
        }
        a.reload();
        a.settings.save();
    });
    repaint(hwnd);
}

/// Removing a tab NEVER deletes files: they go back to the Desktop, then the empty folder
/// goes to the Recycle Bin.
pub fn remove_tab(hwnd: HWND, i: usize) {
    if folder_missing(hwnd) {
        return;
    }
    let Some((name, dir, count, ntabs)) = with_app(hwnd, |a| {
        let dir = a.tab_dir(i);
        let count = files::visible_entries(&dir).len();
        (a.tabs[i].clone(), dir, count, a.tabs.len())
    }) else {
        return;
    };
    if ntabs <= 1 {
        message(
            "This is the only tab in this box. Add another tab first, then remove this one (or, with more than one box, use \"Remove this box\").",
            MB_OK | MB_ICONINFORMATION,
        );
        return;
    }
    let q = if count == 0 {
        format!("Remove the tab \"{name}\"?")
    } else {
        format!("Remove the tab \"{name}\"?\n\nIts {count} item(s) will be moved back to your Desktop. Nothing is deleted.")
    };
    if message(&q, MB_YESNO | MB_ICONQUESTION) != IDYES {
        return;
    }
    // A tab's files move back to the Desktop first.
    if count > 0 {
        let paths = files::visible_entries(&dir);
        if !files::move_files(hwnd, &paths, &files::desktop_dir()) {
            message("Not everything could be moved to the Desktop, so the tab was kept.", MB_OK | MB_ICONWARNING);
            with_app(hwnd, |a| a.reload());
            repaint(hwnd);
            return;
        }
    }
    // Safety: only a folder with nothing visible left in it goes to the Recycle Bin.
    if !files::visible_entries(&dir).is_empty() {
        message("Something is still in this tab's folder, so the tab was kept.", MB_OK | MB_ICONWARNING);
        with_app(hwnd, |a| a.reload());
        repaint(hwnd);
        return;
    }
    if !files::recycle(hwnd, &dir) {
        message(
            &format!("Couldn't remove the folder for \"{name}\":\n{}\n\nThe tab was kept.", dir.display()),
            MB_OK | MB_ICONWARNING,
        );
        with_app(hwnd, |a| a.reload());
        repaint(hwnd);
        return;
    }
    log(&format!("removed tab {name}"));
    with_app(hwnd, |a| {
        a.settings.views.retain(|(t, _)| !t.eq_ignore_ascii_case(&name));
        a.settings.icon_orders.retain(|(t, _)| !t.eq_ignore_ascii_case(&name));
        a.settings.order.retain(|o| !o.eq_ignore_ascii_case(&name));
        a.active = 0;
        a.tabs.clear();
        a.reload();
        a.scroll = 0;
        a.settings.save();
    });
    repaint(hwnd);
}
