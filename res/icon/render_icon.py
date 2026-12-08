r"""Kurts File Tabs: draws the app icon (three design variants, A, B and C; the app uses B).

Re-runnable:  python render_icon.py   (Pillow + numpy, nothing else)

Every variant is drawn as vector shapes AT EACH TARGET SIZE (16 ... 256 px), never by
shrinking the big picture, with edges snapped to whole pixels at the small sizes so they stay
crisp. Colours are the app's own (paint.rs).

Writes, next to this script:
  kurtsfiletabs_A.ico, kurtsfiletabs_B.ico, kurtsfiletabs_C.ico   (8 images each)
  concepts.png   preview sheet
and into _work\ : per-size PNGs plus 1x and 8x check sheets.

The chosen variant is then copied to kurtsfiletabs.ico, which build.rs links into the exe.

Coordinates are in a 16-unit design grid ((0,0) top-left, y down), scaled to each size.
"""
import math
import struct
import io
from pathlib import Path

import numpy as np
from PIL import Image, ImageDraw, ImageFilter, ImageFont

HERE = Path(__file__).resolve().parent
WORK = HERE / "_work"
SIZES = [16, 20, 24, 32, 40, 48, 64, 256]

# ---------------------------------------------------------------- palette ---
# The app's colours (paint.rs): box background, tab bar, active tab, text, green, edge.
NAVY = "#0a0e27"
BAR = "#131938"
TAB = "#1c2454"
TAB_DIM = "#161d45"
EDGE = "#2a3466"
TEXT = "#e8ecff"
FILE = "#d8ddf5"      # the near-white of the grab-area dots
GREEN = "#3ddc84"
BACK = "#232c5e"      # a box behind another one (concept B)


def rgb(h):
    h = h.lstrip("#")
    return np.array([int(h[i:i + 2], 16) / 255 for i in (0, 2, 4)], np.float32)


# ---------------------------------------------------------- geometry ---------
def pol(cx, cy, r, ang):
    a = math.radians(ang)
    return (cx + r * math.cos(a), cy + r * math.sin(a))


def arc_pts(cx, cy, r, a0, a1):
    n = max(6, int(abs(a1 - a0)) + 1)          # one point per degree
    return [pol(cx, cy, r, a0 + (a1 - a0) * i / (n - 1)) for i in range(n)]


class Canvas:
    """Premultiplied RGBA buffer at `ss` x the target size."""

    def __init__(self, n):
        self.n = n
        self.ss = 16 if n <= 32 else (8 if n <= 64 else 4)
        self.W = n * self.ss
        self.rgb = np.zeros((self.W, self.W, 3), np.float32)
        self.a = np.zeros((self.W, self.W), np.float32)

    def mask(self):
        return Mask(self)

    def paint(self, m, color, alpha=1.0):
        a = (m.arr() * alpha).astype(np.float32)
        col = rgb(color)
        a3 = a[..., None]
        self.rgb = col * a3 + self.rgb * (1 - a3)
        self.a = a + self.a * (1 - a)

    def result(self):
        n, s = self.n, self.ss
        c = self.rgb.reshape(n, s, n, s, 3).mean(axis=(1, 3))
        a = self.a.reshape(n, s, n, s).mean(axis=(1, 3))
        safe = np.where(a > 1e-6, a, 1)[..., None]
        c = np.where(a[..., None] > 1e-6, c / safe, 0)
        out = np.dstack([np.clip(c, 0, 1), np.clip(a, 0, 1)[..., None]])
        return Image.fromarray((out * 255 + 0.5).astype(np.uint8), "RGBA")


class Mask:
    """Binary coverage on the fine grid (anti-aliasing comes from the box-down)."""

    def __init__(self, cv):
        self.cv = cv
        self.im = Image.new("L", (cv.W, cv.W), 0)
        self.d = ImageDraw.Draw(self.im)

    def _t(self, pts):
        s = self.cv.ss
        return [(x * s - 0.5, y * s - 0.5) for x, y in pts]

    def poly(self, pts, fill=255):
        self.d.polygon(self._t(pts), fill=fill)
        return self

    def rect(self, x0, y0, x1, y1, fill=255):
        return self.poly([(x0, y0), (x1, y0), (x1, y1), (x0, y1)], fill)

    def rrect(self, x0, y0, x1, y1, r, fill=255, top_only=False):
        r = max(0.0, min(r, (x1 - x0) / 2, (y1 - y0) / 2))
        if r == 0:
            return self.rect(x0, y0, x1, y1, fill)
        pts = arc_pts(x1 - r, y0 + r, r, 270, 360)
        pts += [(x1, y1)] if top_only else arc_pts(x1 - r, y1 - r, r, 0, 90)
        pts += [(x0, y1)] if top_only else arc_pts(x0 + r, y1 - r, r, 90, 180)
        pts += arc_pts(x0 + r, y0 + r, r, 180, 270)
        return self.poly(pts, fill)

    def arr(self):
        return np.asarray(self.im, np.float32) / 255


# ------------------------------------------------------------- drawing -------
class G:
    """Design grid (16 units) -> target pixels. Below 48 px every edge lands on a whole pixel."""

    def __init__(self, cv):
        self.cv, self.n = cv, cv.n
        self.f = cv.n / 16

    def p(self, v):
        x = v * self.f
        return round(x) if self.n < 48 else x

    def r(self, v):                       # corner radius: scales, never below half a pixel
        return max(0.5, v * self.f)

    def rrect(self, color, x0, y0, x1, y1, rad, alpha=1.0, top_only=False):
        m = self.cv.mask().rrect(self.p(x0), self.p(y0), self.p(x1), self.p(y1), self.r(rad), top_only=top_only)
        self.cv.paint(m, color, alpha)

    def rect(self, color, x0, y0, x1, y1, min_h=0):
        y1p = max(self.p(y1), self.p(y0) + min_h)
        self.cv.paint(self.cv.mask().rect(self.p(x0), self.p(y0), self.p(x1), y1p), color)


def files(g, x0, y0, x1, y1, n):
    """n file icons (near-white squares) in a row between x0 and x1."""
    w = (x1 - x0) / n
    for i in range(n):
        a = x0 + i * w
        g.rrect(FILE, a + w * 0.18, y0, a + w * 0.82, y1, 0.5)


def box(g, x0, y0, x1, y1, tabs, body=NAVY, bar=BAR, rim=EDGE, rad=2.0, show_files=True):
    """One box like the app's: rim, tab bar with `tabs` tabs (first one active, green
    underline), and file icons in the body."""
    small = g.n <= 24
    g.rrect(rim, x0, y0, x1, y1, rad)
    inset = 1 / g.f if g.n < 48 else 0.6     # one pixel of rim at the small sizes
    g.rrect(body, x0 + inset, y0 + inset, x1 - inset, y1 - inset, max(0.3, rad - inset))
    bar_h = 4.0 if small else 3.6
    g.rrect(bar, x0 + inset, y0 + inset, x1 - inset, y0 + bar_h, max(0.3, rad - inset), top_only=True)
    # Tabs: the first one lit, the others dimmer; a green line under the lit one.
    tx, tw = x0 + inset + (0.4 if not small else 0), (x1 - x0 - 2 * inset - 0.8) / tabs
    for i in range(tabs):
        a = tx + i * tw
        color = TAB if i == 0 else TAB_DIM
        g.rrect(color, a + 0.2, y0 + inset + 0.6, a + tw - 0.2, y0 + bar_h, 0.6, top_only=True)
    g.rect(GREEN, tx + 0.2, y0 + bar_h - (1.0 if small else 0.7), tx + tw - 0.2, y0 + bar_h, min_h=1)
    if show_files:
        top = y0 + bar_h + (1.8 if small else 1.6)
        h = (y1 - inset - 1.6) - top
        cols = 2 if g.n <= 20 else 3
        files(g, x0 + inset + 0.6, top, x1 - inset - 0.6, top + min(h, (x1 - x0) / cols * 0.62), cols)


def concept_A(cv):
    """One box, as the app looks: tab bar with three tabs (first lit, green line), files below."""
    g = G(cv)
    m = 0 if cv.n <= 24 else (0.5 if cv.n <= 64 else 0.6)
    box(g, m, m + 1.5, 16 - m, 16 - m - 1.5, 3, rad=2.4)


def concept_B(cv):
    """Two boxes overlapping ('more than one box'): one behind, up and to the right."""
    g = G(cv)
    box(g, 4.5, 0.5, 15.5, 10.5, 2, body=BACK, bar=BACK, show_files=False, rad=2.0)
    box(g, 0.5, 5.0, 12.5, 15.5, 2, rad=2.0)


def concept_C(cv):
    """A folder whose tab is split into three tabs (first one green): 'tabs that are folders'."""
    g = G(cv)
    # The three folder tabs along the top.
    tabs = [(1.0, 5.6, GREEN), (5.9, 10.5, TAB), (10.8, 15.0, TAB)]
    for x0, x1, col in tabs:
        g.rrect(col if col != GREEN else GREEN, x0, 2.0, x1, 6.0, 1.0, top_only=True)
    # The folder body (rim + navy), with a green line along the top joining the lit tab.
    g.rrect(EDGE, 1.0, 4.6, 15.0, 14.5, 1.6)
    g.rrect(NAVY, 1.0 + 1 / g.f if g.n < 48 else 1.6, 5.6, 15.0 - (1 / g.f if g.n < 48 else 0.6),
            14.5 - (1 / g.f if g.n < 48 else 0.6), 1.2)
    g.rect(GREEN, 1.0, 4.6, 15.0, 5.6, min_h=1)
    files(g, 2.2, 7.6, 13.8, 11.6, 2 if g.n <= 20 else 3)


CONCEPTS = {
    "A": ("One box with tabs, like the app itself", concept_A),
    "B": ("Two boxes overlapping (more than one box)", concept_B),
    "C": ("A folder with three tabs", concept_C),
}


# ------------------------------------------------------------- .ico I/O ------
def dib_entry(im):
    """32-bit BGRA DIB with a 1-bit AND mask (transparent where alpha == 0)."""
    w, h = im.size
    a = np.asarray(im.convert("RGBA"))
    xor = np.ascontiguousarray(a[::-1][..., [2, 1, 0, 3]]).tobytes()
    row = ((w + 31) // 32) * 4
    bits = np.packbits((a[::-1][..., 3] == 0).astype(np.uint8), axis=1)
    andm = np.zeros((h, row), np.uint8)
    andm[:, :bits.shape[1]] = bits
    andb = andm.tobytes()
    hdr = struct.pack("<IiiHHIIiiII", 40, w, h * 2, 1, 32, 0, len(xor) + len(andb), 0, 0, 0, 0)
    return hdr + xor + andb


def png_entry(im):
    b = io.BytesIO()
    im.save(b, "PNG", optimize=True)
    return b.getvalue()


def write_ico(path, images):
    sizes = sorted(images)
    blobs = [png_entry(images[s]) if s >= 256 else dib_entry(images[s]) for s in sizes]
    out = struct.pack("<HHH", 0, 1, len(sizes))
    off = 6 + 16 * len(sizes)
    for s, b in zip(sizes, blobs):
        d = 0 if s >= 256 else s
        out += struct.pack("<BBBBHHII", d, d, 0, 0, 1, 32, len(b), off)
        off += len(b)
    path.write_bytes(out + b"".join(blobs))


def verify_ico(path, images):
    """Parse the directory back by hand, then decode every entry with Pillow
    and compare it pixel-for-pixel with what was rendered."""
    data = path.read_bytes()
    res, typ, cnt = struct.unpack_from("<HHH", data, 0)
    assert (res, typ) == (0, 1), "not an icon file"
    found = []
    for i in range(cnt):
        w, h, cc, r0, planes, bpp, ln, off = struct.unpack_from("<BBBBHHII", data, 6 + 16 * i)
        w, h = w or 256, h or 256
        assert off + ln <= len(data) and bpp == 32 and planes == 1
        kind = "PNG" if data[off:off + 8] == b"\x89PNG\r\n\x1a\n" else "DIB"
        found.append((w, h, kind, ln))
    assert sorted(w for w, _, _, _ in found) == SIZES, found
    ico = Image.open(path)
    assert sorted(ico.ico.sizes()) == [(s, s) for s in SIZES]
    worst = 0
    for s in SIZES:
        got = np.asarray(ico.ico.getimage((s, s)).convert("RGBA"), np.int16)
        want = np.asarray(images[s], np.int16)
        worst = max(worst, int(np.abs(got - want).max()))
    return found, worst


# ---------------------------------------------------------- preview sheet ----
def font(sz, bold=False):
    f = "C:/Windows/Fonts/seguisb.ttf" if bold else "C:/Windows/Fonts/segoeui.ttf"
    try:
        return ImageFont.truetype(f, sz)
    except OSError:
        return ImageFont.load_default()


DARK, LIGHT = (32, 32, 32, 255), (243, 243, 243, 255)


def preview_sheet(all_imgs, path):
    show = [256, 64, 48, 32, 24, 16]
    gap, pad = 18, 18
    block_w = pad * 2 + sum(show) + gap * (len(show) - 1)
    zoom = [(16, DARK), (16, LIGHT), (24, DARK), (24, LIGHT)]
    zoom_w = sum(s * 8 + pad * 2 for s, _ in zoom) + gap * 3
    label_w = 230
    row_h = 256 + pad * 2 + 22
    head = 76
    W = label_w + block_w * 2 + gap * 2 + zoom_w + pad
    H = head + row_h * len(all_imgs) + gap * (len(all_imgs) - 1) + pad
    sheet = Image.new("RGBA", (W, H), (22, 24, 34, 255))
    d = ImageDraw.Draw(sheet)
    d.text((pad, 10), "Kurts File Tabs - icon concepts", font=font(24, True), fill=(238, 242, 250))
    d.text((label_w, 48), "actual size on dark (#202020)", font=font(15), fill=(170, 178, 200))
    d.text((label_w + block_w + gap, 48), "actual size on light (#f3f3f3)", font=font(15), fill=(170, 178, 200))
    d.text((label_w + block_w * 2 + gap * 2, 48), "16 px and 24 px at 8x (nearest neighbour)",
           font=font(15), fill=(170, 178, 200))
    y = head
    for key, imgs in all_imgs.items():
        d.text((pad, y + 10), key, font=font(44, True), fill=(238, 242, 250))
        words, line, lines = CONCEPTS[key][0].split(), "", []
        for w in words:
            if d.textlength(line + " " + w, font=font(15)) > label_w - pad * 2 and line:
                lines.append(line)
                line = w
            else:
                line = (line + " " + w).strip()
        lines.append(line)
        for i, l in enumerate(lines):
            d.text((pad, y + 70 + i * 20), l, font=font(15), fill=(190, 198, 220))
        x = label_w
        for bg in (DARK, LIGHT):
            d.rounded_rectangle([x, y, x + block_w - 1, y + row_h - 1], 10, fill=bg)
            xx = x + pad
            for s in show:
                yy = y + pad + (256 - s) // 2
                sheet.alpha_composite(imgs[s], (xx, yy))
                lab = str(s)
                tw = d.textlength(lab, font=font(12))
                d.text((xx + (s - tw) / 2, y + pad + 256 + 4), lab, font=font(12),
                       fill=(150, 150, 150) if bg == DARK else (110, 110, 110))
                xx += s + gap
            x += block_w + gap
        for s, bg in zoom:
            bw = s * 8 + pad * 2
            d.rounded_rectangle([x, y, x + bw - 1, y + row_h - 1], 10, fill=bg)
            big = imgs[s].resize((s * 8, s * 8), Image.NEAREST)
            sheet.alpha_composite(big, (x + pad, y + pad + (256 - s * 8) // 2))
            x += bw + gap
        y += row_h + gap
    sheet.save(path)


# ------------------------------------------------------------------ main -----
def main():
    WORK.mkdir(exist_ok=True)
    all_imgs = {}
    for key, (name, fn) in CONCEPTS.items():
        imgs = {}
        for s in SIZES:
            cv = Canvas(s)
            fn(cv)
            imgs[s] = cv.result()
            imgs[s].save(WORK / f"{key}_{s}.png")
        all_imgs[key] = imgs
        ico = HERE / f"kurtsfiletabs_{key}.ico"
        write_ico(ico, imgs)
        found, worst = verify_ico(ico, imgs)
        print(f"{ico.name}: {len(found)} images "
              + ", ".join(f"{w}({k})" for w, _, k, _ in found)
              + f"; {ico.stat().st_size:,} bytes; max pixel diff on read-back = {worst}")
    preview_sheet(all_imgs, HERE / "concepts.png")
    print("concepts.png written")


if __name__ == "__main__":
    main()
