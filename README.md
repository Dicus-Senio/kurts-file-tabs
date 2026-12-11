# Kurts File Tabs

Boxes on your Windows desktop with named tabs, to keep files in groups. Each tab is a
real folder, so your files stay ordinary files: visible in File Explorer, backed up like
anything else, and still there if you close the app.

One small exe (about 500 KB), no installer, nothing to configure.

![Two boxes on the desktop, one with its right-click menu open](docs/screenshot.png)

> By Kurt Dicus. A personal tool, shared as is. MIT licence.

## What it does

- **Tabs.** Click a tab to switch. Right-click to add, rename or remove a tab;
  double-click a tab to rename it. Drag tabs to reorder them. When there are more tabs
  than fit, scroll the mouse wheel over the tab bar.
- **Files in, files out.** Drag files or folders from the desktop or File Explorer onto a
  box to move them into the current tab, or onto another tab's name to move them there.
  Drag them out of the box to move them out. Hold **Ctrl** while dropping to copy
  instead, or drag with the **right** mouse button to choose Move here or Copy here.
- **Normal file actions.** Double-click opens a file. Right-click a file for the usual
  Windows menu (Open with, Send to, Rename, Delete, Properties ...).
- **Two views per tab.** Icons (drag them into your own order) or Details (Name, Type,
  Date modified, Size; click a header to sort, drag a divider to resize).
- **See-through.** Right-click the box: Transparency, from solid to 90%. The wallpaper and
  desktop icons show through.
- **More than one box, each with its own folder.** Right-click: New box asks which folder
  the box keeps its tabs in (any folder, your Desktop included); Change this box's folder
  moves its tabs somewhere else or points it at another folder; Move a tab to another
  box; Remove this box (its files stay where they are). The top of the right-click menu
  shows the box's folder.
- **Magnet stacking.** Drag a box so its top comes close to another box's bottom: a green
  line shows where it will go, and on release it snaps underneath, same width. A stack
  moves with its top box and keeps one width. Roll up a box in a stack and the boxes under
  it slide up right beneath it, so a whole stack of boxes can fold down to a few thin tab
  bars. Drag a lower box away to take it out of the stack.
- **Roll up.** Double-click the empty end of the tab bar (or right-click: Roll up) to fold
  the box down to just its tabs. Double-click again to open it.

  ![A box rolled up to just its tab bar](docs/rolled-up.png)
- **Stays put.** Drag the dotted grab area to move a box, drag an edge to resize it. Boxes
  sit just above the desktop, under your other windows, and come back where you left
  them. Click a box to bring it on top of other windows; click another window and it
  goes back down.
- **Start with Windows** from the right-click menu.

## Where things live

| What | Where |
|---|---|
| Tab folders | Each box's own folder, chosen when the box is made: `<box folder>\<tab name>\`. The first start suggests `File Tabs` beside your Desktop folder (if the Desktop is in OneDrive, so is that). |
| Settings and log | `%LOCALAPPDATA%\KurtsFileTabs\` |

Tabs are just the subfolders: a folder you make there in File Explorer shows up as a tab.
Removing a tab moves its files to the Desktop and sends the empty folder to the Recycle
Bin. Removing a box never touches files. If a box's folder is renamed or moved in File
Explorer, the box says so (and makes nothing in its place); use Change this box's
folder to point it at the new place.

## Install

1. Download `kurtsfiletabs.exe` from [Releases](../../releases).
2. Put it somewhere permanent, for example `C:\Program Files\kurtsfiletabs\`.
3. Double-click it. The first time, it asks which folder the box keeps its tabs in
   (the suggested `File Tabs` folder is fine). Then a box appears on the desktop.
4. Right-click the box and tick **Start with Windows** if you want it at sign-in.

The exe isn't code-signed, so Windows SmartScreen may warn the first time. Choose
**More info**, then **Run anyway**. To uninstall, untick Start with Windows, close the
app from its menu and delete the exe; your files stay in their folders.

Needs Windows 10 or 11 (64-bit). Developed and tested on Windows 11. Show desktop
(Win+D) hides the boxes like any other window.

## Build from source

Rust with the GNU-style `x86_64-pc-windows-gnullvm` target and the
[llvm-mingw](https://github.com/mstorsjo/llvm-mingw) toolchain. No Visual Studio needed.

1. Install Rust from [rustup.rs](https://rustup.rs), then add the target:
   `rustup target add x86_64-pc-windows-gnullvm`
2. Download an llvm-mingw `ucrt-x86_64` release zip and unpack it anywhere.
3. Copy `.cargo\config.toml.example` to `.cargo\config.toml` and put your llvm-mingw
   folder in both paths.
4. `cargo build --release`

The exe is at `target\x86_64-pc-windows-gnullvm\release\kurtsfiletabs.exe`. It uses only
Windows' own DLLs, so it copies to another PC as one file.

The app icon is drawn by `res\icon\render_icon.py` (Python with Pillow).

## Code map

| File | What's in it |
|---|---|
| `src\main.rs` | Start-up, message loop, waiting out an Explorer restart |
| `src\app.rs` | Per-box state |
| `src\stack.rs` | Magnet stacking: snapping, one width per stack, sliding up and down |
| `src\boxes.rs` | Creating, stacking, adding and removing boxes; each box's folder; moving tabs between them |
| `src\window.rs` | The window procedure: mouse, keyboard, dragging inside the box |
| `src\droptarget.rs` | Files dropped on a box from outside (move, Ctrl = copy, right-drag = ask) |
| `src\paint.rs` | Drawing with Direct2D and DirectComposition |
| `src\layout.rs` | Sizes and hit tests |
| `src\tabs.rs` | Adding, renaming, removing tabs; transparency |
| `src\menu.rs` | The right-click menu, Start with Windows, the name box |
| `src\files.rs` | Folders, moves, icons, the Windows file menu, dragging out |
| `src\desktop.rs` | Finding the desktop, position, roll-up |
| `src\settings.rs` | `settings.ini` and the log |
| `build.rs` | Compiles `res\kurtsfiletabs.rc` (icon, manifest, version) with llvm-mingw's windres |
