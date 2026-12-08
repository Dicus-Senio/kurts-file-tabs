//! Drawing the box: Direct2D + DirectWrite into a DirectComposition surface, so the
//! background can be see-through while text and icons stay solid.
//!
//! Why DirectComposition: the box is a window with no redirection surface
//! (WS_EX_NOREDIRECTIONBITMAP, owned by the desktop window, see boxes.rs), so the wallpaper
//! and icons show through wherever we draw see-through. A Direct2D picture handed over with
//! UpdateLayeredWindow shows NOTHING on the desktop's windows; a DirectComposition visual
//! shows and overlaps cleanly.
//!
//! One software (WARP) Direct3D device -> Direct2D device -> DirectComposition device for the
//! whole app, one composition target + surface per box.
//! If the device is lost, everything is rebuilt and the box repaints.
//!
//! font() below is GDI: the "type a name" box uses it.

use std::collections::HashMap;

use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct2D::Common::{D2D_RECT_F, D2D1_COLOR_F};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_LAYER_OPTIONS1_NONE, D2D1_LAYER_PARAMETERS1, ID2D1Geometry,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_ALIASED, D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_INTERPOLATION_MODE_LINEAR,
    D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_ROUNDED_RECT, D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE, D2D1CreateFactory, ID2D1Bitmap,
    ID2D1Device, ID2D1DeviceContext, ID2D1Factory1, ID2D1SolidColorBrush,
};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_WARP;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_CREATE_DEVICE_PREVENT_INTERNAL_THREADING_OPTIMIZATIONS,
    D3D11_CREATE_DEVICE_SINGLETHREADED, D3D11_SDK_VERSION, D3D11CreateDevice, ID3D11Device,
};
use windows::Win32::Graphics::DirectComposition::{
    DCompositionCreateDevice2, IDCompositionDesktopDevice, IDCompositionSurface, IDCompositionTarget, IDCompositionVisual2,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_NORMAL,
    DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_LINE_SPACING_METHOD_UNIFORM, DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_PARAGRAPH_ALIGNMENT_NEAR, DWRITE_TEXT_ALIGNMENT, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING,
    DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_TEXT_METRICS, DWRITE_TRIMMING, DWRITE_TRIMMING_GRANULARITY_CHARACTER,
    DWRITE_WORD_WRAPPING, DWRITE_WORD_WRAPPING_EMERGENCY_BREAK, DWRITE_WORD_WRAPPING_NO_WRAP, DWriteCreateFactory,
    IDWriteFactory, IDWriteTextFormat,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICImagingFactory, WICBitmapDitherTypeNone,
    WICBitmapPaletteTypeMedianCut,
};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::core::Interface;

use crate::prelude::*;

// House colours (0xRRGGBB).
pub const BG: u32 = 0x0a0e27;
pub const BAR: u32 = 0x131938;
pub const TAB_ACTIVE: u32 = 0x1c2454;
pub const HOVER: u32 = 0x161d45;
pub const SELECTED: u32 = 0x24306e;
pub const TEXT: u32 = 0xe8ecff;
pub const DIM: u32 = 0x9aa4d0;
pub const GREEN: u32 = 0x3ddc84;
pub const EDGE_LINE: u32 = 0x2a3466;

/// Rounded corners.
const RADIUS: i32 = 8;

/// The Transparency choices in the menu, stored as background OPACITY in percent (100 = solid).
/// The menu shows transparency = 100 - opacity: None, 20%, 40%, 60%, 80% (+ Custom..., 0-90%).
pub const SEE_THROUGH_LEVELS: [u8; 5] = [100, 80, 60, 40, 20];

// ---------------------------------------------------------------------------
// GDI font (only for the "type a name" box now)
// ---------------------------------------------------------------------------

pub fn font(dpi: i32, px: i32, weight: i32) -> HFONT {
    let face = wide("Segoe UI");
    unsafe {
        CreateFontW(
            -sc(px, dpi),
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY,
            0,
            PCWSTR(face.as_ptr()),
        )
    }
}

// ---------------------------------------------------------------------------
// Graphics objects
// ---------------------------------------------------------------------------

struct Device {
    dcomp: IDCompositionDesktopDevice,
    _d2d: ID2D1Device,
}

/// One box's composition target, visual and surface.
struct Slot {
    hwnd: HWND,
    _target: IDCompositionTarget,
    visual: IDCompositionVisual2,
    surface: Option<(IDCompositionSurface, i32, i32)>,
}

struct Gfx {
    d2d: ID2D1Factory1,
    dw: IDWriteFactory,
    wic: IWICImagingFactory,
    dev: Option<Device>,
    slots: Vec<Slot>,
    /// Icon pictures by (system image list index, small). Belong to the device.
    icons: HashMap<(i32, bool), ID2D1Bitmap>,
}

thread_local! {
    static GFX: RefCell<Option<Gfx>> = const { RefCell::new(None) };
}

fn make_device(d2d: &ID2D1Factory1) -> windows::core::Result<Device> {
    unsafe {
        let mut d3d: Option<ID3D11Device> = None;
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_WARP,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT
                | D3D11_CREATE_DEVICE_SINGLETHREADED
                | D3D11_CREATE_DEVICE_PREVENT_INTERNAL_THREADING_OPTIMIZATIONS,
            None,
            D3D11_SDK_VERSION,
            Some(&mut d3d),
            None,
            None,
        )?;
        let d3d = d3d.ok_or_else(|| windows::core::Error::from(windows::Win32::Foundation::E_FAIL))?;
        let dxgi: IDXGIDevice = d3d.cast()?;
        let d2d_dev = d2d.CreateDevice(&dxgi)?;
        let dcomp: IDCompositionDesktopDevice = DCompositionCreateDevice2(&d2d_dev)?;
        Ok(Device { dcomp, _d2d: d2d_dev })
    }
}

fn make_slot(dev: &Device, hwnd: HWND) -> windows::core::Result<Slot> {
    unsafe {
        let target = dev.dcomp.CreateTargetForHwnd(hwnd, true)?;
        let visual = dev.dcomp.CreateVisual()?;
        target.SetRoot(&visual)?;
        Ok(Slot { hwnd, _target: target, visual, surface: None })
    }
}

/// Once, at start-up (after COM is initialised).
pub fn init_graphics() -> bool {
    let made = (|| -> windows::core::Result<Gfx> {
        unsafe {
            let d2d: ID2D1Factory1 = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let dw: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
            let dev = make_device(&d2d)?;
            Ok(Gfx { d2d, dw, wic, dev: Some(dev), slots: Vec::new(), icons: HashMap::new() })
        }
    })();
    match made {
        Ok(g) => {
            GFX.with(|s| *s.borrow_mut() = Some(g));
            true
        }
        Err(e) => {
            log(&format!("couldn't start the graphics: {e}"));
            false
        }
    }
}

/// A new box window: give it a composition target.
pub fn attach(hwnd: HWND) {
    GFX.with(|s| {
        let mut s = s.borrow_mut();
        let Some(g) = s.as_mut() else { return };
        g.slots.retain(|sl| sl.hwnd != hwnd);
        let Some(dev) = g.dev.as_ref() else { return };
        match make_slot(dev, hwnd) {
            Ok(sl) => g.slots.push(sl),
            Err(e) => log(&format!("couldn't attach the drawing surface: {e}")),
        }
    });
}

/// A box window is going away.
pub fn detach(hwnd: HWND) {
    GFX.with(|s| {
        if let Some(g) = s.borrow_mut().as_mut() {
            g.slots.retain(|sl| sl.hwnd != hwnd);
            if let Some(dev) = g.dev.as_ref() {
                unsafe {
                    let _ = dev.dcomp.Commit();
                }
            }
        }
    });
}

/// After a failed draw: throw away the device and everything made from it, build it again.
fn rebuild() {
    GFX.with(|s| {
        let mut s = s.borrow_mut();
        let Some(g) = s.as_mut() else { return };
        let hwnds: Vec<HWND> = g.slots.iter().map(|sl| sl.hwnd).collect();
        g.slots.clear();
        g.icons.clear();
        g.dev = None;
        match make_device(&g.d2d) {
            Ok(dev) => {
                for h in hwnds {
                    match make_slot(&dev, h) {
                        Ok(sl) => g.slots.push(sl),
                        Err(e) => log(&format!("rebuild: couldn't attach a surface: {e}")),
                    }
                }
                g.dev = Some(dev);
                log("graphics rebuilt");
            }
            Err(e) => log(&format!("rebuild: couldn't make the graphics device: {e}")),
        }
    });
}

// ---------------------------------------------------------------------------
// Painting
// ---------------------------------------------------------------------------

/// WM_PAINT: draw the whole box into its surface.
pub fn paint(hwnd: HWND) {
    static FAILS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    unsafe {
        let mut ps = PAINTSTRUCT::default();
        BeginPaint(hwnd, &mut ps);
        let _ = EndPaint(hwnd, &ps);
    }
    let result = GFX.with(|s| match s.borrow_mut().as_mut() {
        Some(g) => render(g, hwnd),
        None => Ok(()),
    });
    match result {
        Ok(()) => FAILS.store(0, SeqCst),
        Err(e) => {
            let n = FAILS.fetch_add(1, SeqCst) + 1;
            log(&format!("drawing failed ({n}): {e}"));
            if n <= 3 {
                rebuild();
                repaint(hwnd);
            }
        }
    }
}

fn render(g: &mut Gfx, hwnd: HWND) -> windows::core::Result<()> {
    let mut rc = RECT::default();
    unsafe {
        let _ = GetClientRect(hwnd, &mut rc);
    }
    let (w, h) = (rc.right, rc.bottom);
    if w <= 0 || h <= 0 {
        return Ok(());
    }
    let Some(dev) = g.dev.as_ref() else { return Ok(()) };
    if !g.slots.iter().any(|sl| sl.hwnd == hwnd) {
        g.slots.push(make_slot(dev, hwnd)?);
    }
    let slot = g.slots.iter_mut().find(|sl| sl.hwnd == hwnd).expect("slot just made");
    // A surface the size of the box (a new one after a resize).
    if !slot.surface.as_ref().is_some_and(|(_, sw, sh)| *sw == w && *sh == h) {
        unsafe {
            let surf = dev.dcomp.CreateSurface(w as u32, h as u32, DXGI_FORMAT_B8G8R8A8_UNORM, windows::Win32::Graphics::Dxgi::Common::DXGI_ALPHA_MODE_PREMULTIPLIED)?;
            slot.visual.SetContent(&surf)?;
            slot.surface = Some((surf, w, h));
        }
    }
    let surf = slot.surface.as_ref().map(|(s, _, _)| s.clone()).expect("surface just made");
    let dcomp = dev.dcomp.clone();
    unsafe {
        let mut off = POINT::default();
        let dc: ID2D1DeviceContext = surf.BeginDraw(None, &mut off)?;
        dc.SetDpi(96.0, 96.0);
        dc.SetTransform(&windows_numerics::Matrix3x2::translation(off.x as f32, off.y as f32));
        let drawn = draw(g, &dc, hwnd, &rc);
        dc.SetTransform(&windows_numerics::Matrix3x2::identity());
        let ended = surf.EndDraw();
        drawn?;
        ended?;
        dcomp.Commit()?;
    }
    Ok(())
}

// --- small drawing helpers ---

fn col(c: u32, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: ((c >> 16) & 0xff) as f32 / 255.0,
        g: ((c >> 8) & 0xff) as f32 / 255.0,
        b: (c & 0xff) as f32 / 255.0,
        a,
    }
}

fn rf(r: &RECT) -> D2D_RECT_F {
    D2D_RECT_F { left: r.left as f32, top: r.top as f32, right: r.right as f32, bottom: r.bottom as f32 }
}

struct Pen<'a> {
    dc: &'a ID2D1DeviceContext,
    brush: ID2D1SolidColorBrush,
}

impl Pen<'_> {
    fn fill(&self, r: &RECT, c: u32, a: f32) {
        unsafe {
            self.brush.SetColor(&col(c, a));
            self.dc.FillRectangle(&rf(r), &self.brush);
        }
    }

    /// A frame of thickness th inside r.
    fn outline(&self, r: &RECT, c: u32, th: i32) {
        self.fill(&RECT { left: r.left, top: r.top, right: r.right, bottom: r.top + th }, c, 1.0);
        self.fill(&RECT { left: r.left, top: r.bottom - th, right: r.right, bottom: r.bottom }, c, 1.0);
        self.fill(&RECT { left: r.left, top: r.top, right: r.left + th, bottom: r.bottom }, c, 1.0);
        self.fill(&RECT { left: r.right - th, top: r.top, right: r.right, bottom: r.bottom }, c, 1.0);
    }

    fn text(&self, s: &str, fmt: &IDWriteTextFormat, r: &RECT, c: u32) {
        if s.is_empty() || r.right <= r.left || r.bottom <= r.top {
            return;
        }
        let w: Vec<u16> = s.encode_utf16().collect();
        unsafe {
            self.brush.SetColor(&col(c, 1.0));
            self.dc.DrawText(&w, fmt, &rf(r), &self.brush, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
        }
    }

    fn clip(&self, r: &RECT) {
        unsafe { self.dc.PushAxisAlignedClip(&rf(r), D2D1_ANTIALIAS_MODE_ALIASED) }
    }

    fn unclip(&self) {
        unsafe { self.dc.PopAxisAlignedClip() }
    }
}

fn text_format(
    dw: &IDWriteFactory,
    px: f32,
    bold: bool,
    align: DWRITE_TEXT_ALIGNMENT,
    para: DWRITE_PARAGRAPH_ALIGNMENT,
    wrap: DWRITE_WORD_WRAPPING,
) -> windows::core::Result<IDWriteTextFormat> {
    unsafe {
        let f = dw.CreateTextFormat(
            w!("Segoe UI"),
            None,
            if bold { DWRITE_FONT_WEIGHT_SEMI_BOLD } else { DWRITE_FONT_WEIGHT_NORMAL },
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            px,
            w!("en-us"),
        )?;
        f.SetTextAlignment(align)?;
        f.SetParagraphAlignment(para)?;
        f.SetWordWrapping(wrap)?;
        // "..." where text doesn't fit (like GDI's DT_END_ELLIPSIS).
        let sign = dw.CreateEllipsisTrimmingSign(&f)?;
        f.SetTrimming(&DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 }, &sign)?;
        Ok(f)
    }
}

fn text_width(dw: &IDWriteFactory, fmt: &IDWriteTextFormat, s: &str) -> i32 {
    let w: Vec<u16> = s.encode_utf16().collect();
    unsafe {
        let Ok(layout) = dw.CreateTextLayout(&w, fmt, 10000.0, 1000.0) else { return 0 };
        let mut m = DWRITE_TEXT_METRICS::default();
        if layout.GetMetrics(&mut m).is_err() {
            return 0;
        }
        m.widthIncludingTrailingWhitespace.ceil() as i32
    }
}

/// A file's icon as a Direct2D picture, cached by its system image list index.
fn icon_bitmap(g: &mut Gfx, dc: &ID2D1DeviceContext, icon: HICON, index: i32, small: bool) -> Option<ID2D1Bitmap> {
    if index >= 0 {
        if let Some(b) = g.icons.get(&(index, small)) {
            return Some(b.clone());
        }
    }
    if icon.is_invalid() {
        return None;
    }
    unsafe {
        let wb = g.wic.CreateBitmapFromHICON(icon).ok()?;
        let conv = g.wic.CreateFormatConverter().ok()?;
        conv.Initialize(&wb, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeMedianCut).ok()?;
        let bm: ID2D1Bitmap = dc.CreateBitmapFromWicBitmap(&conv, None).ok()?.cast().ok()?;
        if index >= 0 {
            if g.icons.len() > 500 {
                g.icons.clear();
            }
            g.icons.insert((index, small), bm.clone());
        }
        Some(bm)
    }
}

fn draw_icon(g: &mut Gfx, dc: &ID2D1DeviceContext, icon: HICON, index: i32, small: bool, x: i32, y: i32, size: i32) {
    if let Some(bm) = icon_bitmap(g, dc, icon, index, small) {
        let r = RECT { left: x, top: y, right: x + size, bottom: y + size };
        unsafe {
            dc.DrawBitmap(&bm, Some(&rf(&r)), 1.0, D2D1_INTERPOLATION_MODE_LINEAR, None, None);
        }
    }
}

/// The whole box, laid out by layout.rs. The background, tab bar and highlight
/// fills are see-through at the box's level, text, icons, lines and markers stay solid.
fn draw(g: &mut Gfx, dc: &ID2D1DeviceContext, hwnd: HWND, rc: &RECT) -> windows::core::Result<()> {
    let dpi = dpi_of(hwnd);
    let px = sc(12, dpi) as f32;
    let (f_tab, f_center, f_label, f_row, f_row_right) = {
        let dw = &g.dw;
        (
            text_format(dw, px, true, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP)?,
            text_format(dw, px, false, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP)?,
            text_format(dw, px, false, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_PARAGRAPH_ALIGNMENT_NEAR, DWRITE_WORD_WRAPPING_EMERGENCY_BREAK)?,
            text_format(dw, px, false, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP)?,
            text_format(dw, px, false, DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP)?,
        )
    };
    // Icon labels: make two lines fit under the icon (DirectWrite's natural Segoe UI line is
    // ~16 px at 12 px, so two lines wouldn't fit the 30 px under the icon).
    unsafe {
        let line = sc(15, dpi) as f32;
        f_label.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, line, (line * 0.8).round())?;
    }
    let pen = Pen { dc, brush: unsafe { dc.CreateSolidColorBrush(&col(BG, 1.0), None)? } };
    unsafe {
        dc.Clear(Some(&col(0, 0.0)));
        dc.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE); // ClearType needs a solid background
    }

    with_app(hwnd, |a| {
        // See-through level: the background at `a_bg`, the tab bar a little more solid,
        // highlights (active tab, hover, selection) more solid still. At 100% all are solid
        // and the colours are exactly the house colours.
        let a_bg = a.settings.see_through as f32 / 100.0;
        let a_bar = (a_bg + 0.15).min(1.0);
        let a_hi = (a_bg + 0.3).min(1.0);
        let radius = sc(RADIUS, dpi) as f32;
        let bar = RECT { left: 0, top: 0, right: rc.right, bottom: sc(BAR_H, dpi) };
        let whole = D2D1_ROUNDED_RECT { rect: rf(rc), radiusX: radius, radiusY: radius };
        // Everything below is clipped to the rounded shape, so nothing drawn near an edge
        // (the first tab's highlight, a hovered row) squares off a corner.
        let rounded: Option<ID2D1Geometry> =
            unsafe { g.d2d.CreateRoundedRectangleGeometry(&whole).ok().and_then(|geo| geo.cast().ok()) };
        if let Some(geo) = &rounded {
            let mut lp = D2D1_LAYER_PARAMETERS1 {
                contentBounds: D2D_RECT_F { left: -1e6, top: -1e6, right: 1e6, bottom: 1e6 },
                geometricMask: std::mem::ManuallyDrop::new(Some(geo.clone())),
                maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                maskTransform: windows_numerics::Matrix3x2::identity(),
                opacity: 1.0,
                opacityBrush: std::mem::ManuallyDrop::new(None),
                layerOptions: D2D1_LAYER_OPTIONS1_NONE,
            };
            unsafe {
                dc.PushLayer(&lp, None);
                std::mem::ManuallyDrop::drop(&mut lp.geometricMask);
            }
        }
        unsafe {
            // Bar and body as two non-overlapping parts of one rounded shape (overlapping
            // see-through fills would add up).
            pen.clip(&bar);
            pen.brush.SetColor(&col(BAR, a_bar));
            dc.FillRoundedRectangle(&whole, &pen.brush);
            pen.unclip();
            pen.clip(&RECT { left: 0, top: bar.bottom, right: rc.right, bottom: rc.bottom });
            pen.brush.SetColor(&col(BG, a_bg));
            dc.FillRoundedRectangle(&whole, &pen.brush);
            pen.unclip();
        }

        // Tabs. They live in the bar minus a grab area on the right (always there, so the
        // box can be moved / rolled up however many tabs there are). Too many to fit:
        // the mouse wheel over the bar slides them (no scrollbar, to save room).
        let tabs_right = rc.right - sc(GRAB_W, dpi);
        a.tabs_right = tabs_right;
        // First tab starts clear of the rounded corner.
        let start = sc(PAD, dpi) / 2 + sc(RADIUS, dpi) / 2;
        let widths: Vec<i32> = a.tabs.iter().map(|n| text_width(&g.dw, &f_tab, n) + 2 * sc(TAB_PAD, dpi)).collect();
        let total = start + widths.iter().sum::<i32>() + sc(BAR_H, dpi); // + the "+" button
        let max_tab_scroll = (total - tabs_right).max(0);
        if std::mem::take(&mut a.reveal_active) {
            // Slide just enough to show the active tab whole.
            let left = start + widths[..a.active.min(widths.len())].iter().sum::<i32>();
            let right = left + widths.get(a.active).copied().unwrap_or(0);
            if left - a.tab_scroll < 0 {
                a.tab_scroll = left - start;
            } else if right - a.tab_scroll > tabs_right {
                a.tab_scroll = right - tabs_right;
            }
        }
        a.tab_scroll = a.tab_scroll.clamp(0, max_tab_scroll);

        pen.clip(&RECT { left: 0, top: 0, right: tabs_right, bottom: bar.bottom });
        let mut x = start - a.tab_scroll;
        a.tab_rects.clear();
        for (i, name) in a.tabs.iter().enumerate() {
            let w = widths[i];
            let r = RECT { left: x, top: 0, right: x + w, bottom: bar.bottom };
            if i == a.active {
                pen.fill(&r, TAB_ACTIVE, a_hi);
                pen.fill(&RECT { left: r.left, top: r.bottom - sc(2, dpi), right: r.right, bottom: r.bottom }, GREEN, 1.0);
            }
            if a.item_drag.is_some_and(|d| d.moving && d.over_tab == Some(i)) || a.drop_over == Some(i) {
                // Files dragged over this tab: drop = move them in.
                pen.fill(&r, HOVER, a_hi);
                pen.outline(&r, GREEN, sc(2, dpi));
            }
            pen.text(name, &f_tab, &r, if i == a.active { TEXT } else { DIM });
            a.tab_rects.push(r);
            x += w;
        }
        // "+" = add a tab
        let p = RECT { left: x, top: 0, right: x + sc(BAR_H, dpi), bottom: bar.bottom };
        pen.text("+", &f_tab, &p, DIM);
        a.plus_rect = p;
        pen.unclip();

        // Grab area: two columns of dots = "drag me".
        let dot = sc(2, dpi).max(2);
        let gx = tabs_right + (sc(GRAB_W, dpi) - 3 * dot) / 2;
        let gy = (bar.bottom - 5 * dot) / 2;
        for row in 0..3 {
            for c in 0..2 {
                let d = RECT { left: gx + c * 2 * dot, top: gy + row * 2 * dot, right: gx + c * 2 * dot + dot, bottom: gy + row * 2 * dot + dot };
                pen.fill(&d, GRIP_DOTS, 1.0);
            }
        }

        // Files
        let view = a.view();
        let details = view.details;
        let content_top = content_top(dpi, details);
        let max = max_scroll(rc, dpi, a.items.len(), details);
        a.scroll = a.scroll.clamp(0, max);
        if a.items.is_empty() {
            let hint = if a.missing {
                "This box's folder is missing (renamed, moved or deleted?).\nRight-click -> Change this box's folder..."
            } else {
                "Drag files here"
            };
            pen.text(hint, &f_center, &RECT { left: 0, top: content_top, right: rc.right, bottom: rc.bottom }, DIM);
        }
        pen.clip(&RECT { left: 1, top: bar.bottom, right: rc.right - 1, bottom: rc.bottom - 1 });
        if details {
            // Column headers (fixed; rows scroll under them). The sorted column is bright
            // with an arrow; click a header to sort, again to reverse.
            let cols = columns(rc, dpi, a.settings.col_widths);
            let line = RECT { left: sc(PAD, dpi), top: content_top - 1, right: rc.right - sc(PAD, dpi), bottom: content_top };
            pen.fill(&line, EDGE_LINE, 1.0);
            for (k, l, r) in &cols {
                let label = match k {
                    files::SortKey::Name => "Name",
                    files::SortKey::Type => "Type",
                    files::SortKey::Date => "Date modified",
                    files::SortKey::Size => "Size",
                };
                let sorted = *k == view.key;
                let text = if sorted {
                    format!("{label} {}", if view.ascending { "\u{2191}" } else { "\u{2193}" })
                } else {
                    label.to_string()
                };
                let t = RECT { left: l + sc(6, dpi), top: bar.bottom, right: r - sc(6, dpi), bottom: content_top };
                let fmt = if *k == files::SortKey::Size { &f_row_right } else { &f_row };
                pen.text(&text, fmt, &t, if sorted { TEXT } else { DIM });
            }
            for (i, item) in a.items.iter().enumerate() {
                let row = item_rect(rc, dpi, a.scroll, i, true);
                if row.top < content_top || row.top > rc.bottom {
                    continue;
                }
                let inner = RECT { left: row.left + sc(PAD, dpi) / 2, top: row.top + 1, right: row.right - sc(PAD, dpi) / 2, bottom: row.bottom - 1 };
                if a.selected.get(i).copied().unwrap_or(false) {
                    pen.fill(&inner, SELECTED, a_hi);
                } else if a.hover == Some(i) {
                    pen.fill(&inner, HOVER, a_hi);
                }
                for (k, l, r) in &cols {
                    let mut t = RECT { left: l + sc(6, dpi), top: row.top, right: r - sc(6, dpi), bottom: row.bottom };
                    match k {
                        files::SortKey::Name => {
                            let isz = sc(SMALL_ICON, dpi);
                            draw_icon(g, dc, item.small_icon, item.icon_index, true, t.left, row.top + (row.bottom - row.top - isz) / 2, isz);
                            t.left += isz + sc(6, dpi);
                            pen.text(&item.name, &f_row, &t, TEXT);
                        }
                        files::SortKey::Type => pen.text(&item.type_name, &f_row, &t, DIM),
                        files::SortKey::Date => pen.text(&files::format_date(item.modified), &f_row, &t, DIM),
                        files::SortKey::Size => pen.text(&files::format_size(item), &f_row_right, &t, DIM),
                    }
                }
            }
        } else {
            for (i, item) in a.items.iter().enumerate() {
                let c = item_rect(rc, dpi, a.scroll, i, false);
                // Skip cells scrolled up under the tab bar.
                if c.top < content_top || c.top > rc.bottom {
                    continue;
                }
                let inner = RECT { left: c.left + 2, top: c.top + 2, right: c.right - 2, bottom: c.bottom - 2 };
                if a.selected.get(i).copied().unwrap_or(false) {
                    pen.fill(&inner, SELECTED, a_hi);
                } else if a.hover == Some(i) {
                    pen.fill(&inner, HOVER, a_hi);
                }
                let isz = sc(ICON, dpi);
                draw_icon(g, dc, item.icon, item.icon_index, false, c.left + (c.right - c.left - isz) / 2, c.top + sc(4, dpi), isz);
                let t = RECT { left: c.left + sc(3, dpi), top: c.top + sc(6, dpi) + isz, right: c.right - sc(3, dpi), bottom: c.bottom - sc(2, dpi) };
                pen.text(&item.name, &f_label, &t, TEXT);
            }
            // Reordering: a green bar where the dragged icons will land.
            if let Some(idx) = a.item_drag.filter(|d| d.moving && d.over_tab.is_none()).and_then(|d| d.insert_at) {
                let n = a.items.len();
                if n > 0 {
                    let (c, x) = if idx < n {
                        let c = item_rect(rc, dpi, a.scroll, idx, false);
                        (c, c.left)
                    } else {
                        let c = item_rect(rc, dpi, a.scroll, n - 1, false);
                        (c, c.right)
                    };
                    let th = sc(3, dpi).max(3);
                    let mark = RECT { left: x - th / 2, top: c.top.max(content_top) + sc(4, dpi), right: x - th / 2 + th, bottom: c.bottom - sc(4, dpi) };
                    if mark.bottom > mark.top {
                        pen.fill(&mark, GREEN, 1.0);
                    }
                }
            }
        }
        pen.unclip();
        if rounded.is_some() {
            unsafe { dc.PopLayer() };
        }

        // Thin solid edge so the box reads as one object on any wallpaper.
        unsafe {
            let edge = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: 0.5, top: 0.5, right: rc.right as f32 - 0.5, bottom: rc.bottom as f32 - 0.5 },
                radiusX: radius,
                radiusY: radius,
            };
            pen.brush.SetColor(&col(EDGE_LINE, 1.0));
            dc.DrawRoundedRectangle(&edge, &pen.brush, 1.0, None);
        }
    });
    Ok(())
}
