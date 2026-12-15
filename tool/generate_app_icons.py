#!/usr/bin/env python3
"""Renders every SeasonCat app, launcher, notification and tray icon.

Sources (see .agents/commands.md, "App and tray icons"):

* the cat: the `#cat` path in assets_source/images/icon/glyph.svg, traced
  once from assets_source/images/icon/app_source.png. Its bounding box is
  centred on (120, 120) of a 240 unit square and is 232 units wide.
* the plate: PLATE_BASE and PLATE_BLOBS below, the pink, cyan, violet and blue
  glow of the artwork fitted as five radial gradients over a near-white base,
  in plate units where the plate's square runs from -1 to 1 on both axes.

Needs Python 3 with Pillow, cairosvg, fontTools and brotli:

    pip install pillow cairosvg fonttools brotli
    python3 tool/generate_app_icons.py
"""

from __future__ import annotations

import io
import json
import re
import struct
import tempfile
from pathlib import Path

import cairosvg
from PIL import Image, ImageDraw, ImageFilter, ImageFont

ROOT = Path(__file__).resolve().parent.parent
SRC = ROOT / 'assets_source/images/icon'
RES = ROOT / 'android/app/src/main/res'
SERVICE_RES = ROOT / 'android/service/src/main/res'
MAC_ICON = ROOT / 'macos/Runner/AppIcon.icon'

PLATE_BASE = '#FFFDFC'
# (x, y, radius, color, alpha at the centre, alpha half way out); alpha falls
# to 0 at the radius.
PLATE_BLOBS = [
    (-0.9930, -0.3908, 1.9733, '#FCB7F9', 0.8373, 0.6684),
    (0.7268, -0.6959, 1.1767, '#00B0FC', 0.4204, 0.2963),
    (-0.4499, 1.1955, 1.5659, '#3A00F7', 0.4902, 0.1610),
    (0.9923, 1.5661, 1.5747, '#0D7AF7', 0.5562, 0.3616),
    (0.0606, 0.1336, 1.2032, '#FAFCFD', 0.8820, 0.7469),
]
# The plate's colour at its centre, for the splash screen.
PLATE_MIDDLE = '#F5F3FC'
# The plate's corner radius as a share of half its side.
PLATE_CORNER = 0.47
CAT_COLOR = '#100F14'
# The cat's width as a share of the plate's side, as in the artwork.
CAT_SHARE = 895 / 1076

# Tray and notification colours, each a horizontal gradient across the cat.
GLYPH_COLORS = {
    # running: the plate's pink, violet and blue, deepened to read on any bar
    'glyph': ['#EE6AD6', '#A277F2', '#47A6F5'],
    'status_1': ['#666C7E', '#7C8090', '#9D9FAE'],  # stopped
    'status_2': ['#EE6AD6', '#A277F2', '#47A6F5'],  # running
    'status_3': ['#D24A4C', '#EC6236', '#FA953F'],  # TUN
}

# Tray glyphs draw at 16 to 72 px: their lines are thickened by this many
# glyph units so they stay at least 1.5 px wide at 18 px.
GLYPH_BOLD = 6

# Android adaptive icons: 108 dp layers whose middle 72 dp show, a 66 dp safe
# circle. The plate's square is the visible 72 dp.
ADAPTIVE_DP = 108.0
VISIBLE_DP = 72.0
PHONE_CAT_DP = VISIBLE_DP * CAT_SHARE
TV_CAT_DP = 64.0
ART_PX = 720
ART_CAT_SHARE = 0.96

DENSITIES = {'mdpi': 1.0, 'hdpi': 1.5, 'xhdpi': 2.0, 'xxhdpi': 3.0, 'xxxhdpi': 4.0}
ICO_SIZES = [16, 20, 24, 32, 40, 48, 64, 96, 128, 256]
TRAY_ICO_SIZES = [16, 20, 24, 32, 40, 48, 64]
TRAY_BASE = 18
TRAY_SCALES = [1, 2, 3, 4]
# Desktop icons: the plate's share of the canvas.
DESKTOP_PLATE = 0.92


def cat_path() -> str:
    svg = (SRC / 'glyph.svg').read_text()
    return re.search(r'<path id="cat"[^>]*\sd="([^"]+)"', svg).group(1)


CAT = cat_path()


def fmt(v: float, digits: int = 4) -> str:
    s = f'{v:.{digits}f}'.rstrip('0').rstrip('.')
    return '0' if s in ('-0', '') else s


# --- SVG building -----------------------------------------------------------


def plate_layers(cx: float, cy: float, half: float, area: tuple, uid: str) -> tuple:
    """Gradient defs and rects drawing the plate centred at (cx, cy)."""
    x, y, w, h = area
    defs, rects = [], [f'<rect x="{x}" y="{y}" width="{w}" height="{h}" fill="{PLATE_BASE}"/>']
    for i, (bx, by, r, color, a0, a1) in enumerate(PLATE_BLOBS):
        gid = f'{uid}b{i}'
        defs.append(
            f'<radialGradient id="{gid}" gradientUnits="userSpaceOnUse" '
            f'cx="{fmt(cx + bx * half)}" cy="{fmt(cy + by * half)}" r="{fmt(r * half)}">'
            f'<stop offset="0" stop-color="{color}" stop-opacity="{fmt(a0)}"/>'
            f'<stop offset="0.5" stop-color="{color}" stop-opacity="{fmt(a1)}"/>'
            f'<stop offset="1" stop-color="{color}" stop-opacity="0"/>'
            '</radialGradient>'
        )
        rects.append(f'<rect x="{x}" y="{y}" width="{w}" height="{h}" fill="url(#{gid})"/>')
    return ''.join(defs), ''.join(rects)


def cat_use(cx: float, cy: float, width: float, fill: str = CAT_COLOR, bold: float = 0) -> str:
    """The cat `width` wide centred on (cx, cy); `bold` thickens its lines by
    that many glyph units, for sizes where they would fall under 1.5 px."""
    k = width / 232
    stroke = (f' stroke="{fill}" stroke-width="{fmt(bold)}" stroke-linejoin="round"'
              if bold else '')
    return (
        f'<path transform="translate({fmt(cx - 120 * k)} {fmt(cy - 120 * k)}) scale({fmt(k, 6)})" '
        f'fill="{fill}"{stroke} d="{CAT}"/>'
    )


def bold_for(cat_px: float) -> float:
    """Extra line width, in glyph units, keeping the cat's lines readable:
    its own lines are 15.5 units, under 1.5 px once the cat is under 22 px."""
    line_px = 15.5 * cat_px / 232
    return 0 if line_px >= 1.5 else min(8.0, (1.5 - line_px) * 232 / cat_px)


def svg_doc(w: float, h: float, body: str, defs: str = '') -> str:
    return (
        f'<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" '
        f'viewBox="0 0 {w} {h}"><defs>{defs}</defs>{body}</svg>'
    )


def render(svg: str, w: int, h: int | None = None) -> Image.Image:
    png = cairosvg.svg2png(bytestring=svg.encode(), output_width=w, output_height=h or w)
    return Image.open(io.BytesIO(png)).convert('RGBA')


def icon_svg(size: float, plate: float, shape: str, cat: bool = True,
             plate_on: bool = True, cat_share: float = CAT_SHARE) -> str:
    """A square canvas with the plate of side `plate` in its middle.

    shape: 'rounded' clips to the plate's rounded square, 'circle' to the
    plate's inscribed circle, 'bleed' paints the plate's colours edge to edge.
    """
    c = size / 2
    half = plate / 2
    clip = ''
    if shape == 'rounded':
        r = PLATE_CORNER * half
        clip = (f'<clipPath id="clip"><rect x="{fmt(c - half)}" y="{fmt(c - half)}" '
                f'width="{fmt(plate)}" height="{fmt(plate)}" rx="{fmt(r)}"/></clipPath>')
    elif shape == 'circle':
        clip = f'<clipPath id="clip"><circle cx="{fmt(c)}" cy="{fmt(c)}" r="{fmt(half)}"/></clipPath>'
    defs, rects = plate_layers(c, c, half, (0, 0, size, size), 'p')
    body = ''
    if plate_on:
        body += f'<g clip-path="url(#clip)">{rects}</g>' if clip else rects
    if cat:
        body += cat_use(c, c, plate * cat_share, bold=bold_for(plate * cat_share))
    return svg_doc(size, size, body, defs + clip)


def shadowed(img: Image.Image, dy: float, blur: float, opacity: float) -> Image.Image:
    alpha = img.getchannel('A')
    shadow = Image.new('RGBA', img.size, (0, 0, 0, 0))
    mask = alpha.point(lambda a: int(a * opacity))
    shadow.putalpha(mask)
    shadow = shadow.filter(ImageFilter.GaussianBlur(blur))
    out = Image.new('RGBA', img.size, (0, 0, 0, 0))
    out.alpha_composite(shadow, (0, round(dy)))
    out.alpha_composite(img)
    return out


# --- writers ----------------------------------------------------------------


def write(path: Path, data: bytes | str) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    if isinstance(data, str):
        path.write_text(data)
    else:
        path.write_bytes(data)
    print(f'Generated {path.relative_to(ROOT)}')


def png_bytes(img: Image.Image, opaque: bool = False) -> bytes:
    buf = io.BytesIO()
    (img.convert('RGB') if opaque else img).save(buf, 'PNG', optimize=True)
    return buf.getvalue()


def webp_bytes(img: Image.Image, opaque: bool = False) -> bytes:
    buf = io.BytesIO()
    (img.convert('RGB') if opaque else img).save(buf, 'WEBP', lossless=True, quality=100, method=6)
    return buf.getvalue()


def ico_bytes(images: list) -> bytes:
    images = sorted(images, key=lambda im: im.width)
    pngs = [png_bytes(im) for im in images]
    out = struct.pack('<HHH', 0, 1, len(images))
    offset = 6 + 16 * len(images)
    for im, png in zip(images, pngs):
        d = 0 if im.width == 256 else im.width
        out += struct.pack('<BBBBHHII', d, d, 0, 0, 1, 32, len(png), offset)
        offset += len(png)
    return out + b''.join(pngs)


def desktop_icon(size: int) -> Image.Image:
    plate = size * (DESKTOP_PLATE if size >= 32 else 1.0)
    return render(icon_svg(size, plate, 'rounded'), size)


def vector_plate() -> str:
    """ic_launcher_plate: the plate's colours over the whole 108 dp layer."""
    half = VISIBLE_DP / ADAPTIVE_DP * 120
    paths = [
        '    <path android:pathData="M0,0h240v240h-240z"\n'
        f'        android:fillColor="#FF{PLATE_BASE[1:].upper()}" />\n'
    ]
    for bx, by, r, color, a0, a1 in PLATE_BLOBS:
        argb = lambda a: f'#{round(a * 255):02X}{color[1:].upper()}'  # noqa: E731
        paths.append(
            '    <path android:pathData="M0,0h240v240h-240z">\n'
            '        <aapt:attr name="android:fillColor">\n'
            '            <gradient\n'
            '                android:type="radial"\n'
            f'                android:centerX="{fmt(120 + bx * half, 2)}"\n'
            f'                android:centerY="{fmt(120 + by * half, 2)}"\n'
            f'                android:gradientRadius="{fmt(r * half, 2)}">\n'
            f'                <item android:offset="0" android:color="{argb(a0)}" />\n'
            f'                <item android:offset="0.5" android:color="{argb(a1)}" />\n'
            f'                <item android:offset="1" android:color="{argb(0)}" />\n'
            '            </gradient>\n'
            '        </aapt:attr>\n'
            '    </path>\n'
        )
    return (
        '<vector xmlns:android="http://schemas.android.com/apk/res/android"\n'
        '    xmlns:aapt="http://schemas.android.com/aapt"\n'
        '    android:width="108dp"\n'
        '    android:height="108dp"\n'
        '    android:viewportWidth="240"\n'
        '    android:viewportHeight="240">\n'
        f'{"".join(paths)}'
        '</vector>\n'
    )


def vector_cat(width_units: float, fill: str, *, size: str = '108dp',
               gradient: list | None = None, tools_ignore: bool = False) -> str:
    """The cat as a vector drawable on a 240 unit viewport, `width_units` wide."""
    k = width_units / 232
    t = 120 - 120 * k
    head = ['<vector xmlns:android="http://schemas.android.com/apk/res/android"']
    if gradient:
        head.append('    xmlns:aapt="http://schemas.android.com/aapt"')
    if tools_ignore:
        head.append('    xmlns:tools="http://schemas.android.com/tools"')
    head += [
        f'    android:width="{size}"',
        f'    android:height="{size}"',
        '    android:viewportWidth="240"',
        '    android:viewportHeight="240"',
    ]
    if tools_ignore:
        head.append('    tools:ignore="VectorRaster"')
    head[-1] += '>'
    if gradient:
        n = len(gradient) - 1
        items = ''.join(
            f'                    <item android:offset="{fmt(i / n)}" android:color="#FF{c[1:].upper()}" />\n'
            for i, c in enumerate(gradient)
        )
        paint = (
            '>\n'
            '            <aapt:attr name="android:fillColor">\n'
            '                <gradient\n'
            '                    android:type="linear"\n'
            '                    android:startX="4"\n'
            '                    android:startY="120"\n'
            '                    android:endX="236"\n'
            '                    android:endY="120">\n'
            f'{items}'
            '                </gradient>\n'
            '            </aapt:attr>\n'
            '        </path>\n'
        )
    else:
        paint = f'\n            android:fillColor="{fill}" />\n'
    return (
        '\n'.join(head) + '\n'
        '    <group\n'
        f'        android:scaleX="{fmt(k, 5)}"\n'
        f'        android:scaleY="{fmt(k, 5)}"\n'
        f'        android:translateX="{fmt(t, 3)}"\n'
        f'        android:translateY="{fmt(t, 3)}">\n'
        f'        <path android:pathData="{CAT}"{paint}'
        '    </group>\n'
        '</vector>\n'
    )


def glyph_svg(name: str, colors: list, comment: str) -> str:
    n = len(colors) - 1
    stops = ''.join(
        f'\n      <stop offset="{fmt(i / n)}" stop-color="{c}"/>' for i, c in enumerate(colors)
    )
    return (
        '<?xml version="1.0" encoding="UTF-8"?>\n'
        f'<!-- {comment} -->\n'
        '<svg width="240" height="240" viewBox="0 0 240 240" xmlns="http://www.w3.org/2000/svg">\n'
        f'  <title>{name}</title>\n'
        '  <defs>\n'
        '    <linearGradient id="fill" x1="4" y1="120" x2="236" y2="120" gradientUnits="userSpaceOnUse">'
        f'{stops}\n'
        '    </linearGradient>\n'
        '  </defs>\n'
        f'  <path id="cat" fill="url(#fill)" stroke="url(#fill)" stroke-width="{fmt(GLYPH_BOLD)}" '
        f'stroke-linejoin="round" d="{CAT}"/>\n'
        '</svg>\n'
    )


def banner_font(size: int) -> ImageFont.FreeTypeFont:
    from fontTools.ttLib import TTFont
    from fontTools.varLib import instancer

    font = TTFont(ROOT / 'site/assets/fonts/instrument-sans.woff2')
    font = instancer.instantiateVariableFont(font, {'wght': 600})
    font.flavor = None
    tmp = tempfile.NamedTemporaryFile(suffix='.ttf', delete=False)
    font.save(tmp.name)
    return ImageFont.truetype(tmp.name, size)


# --- main -------------------------------------------------------------------


def main() -> None:
    comment = ('SeasonCat cat glyph, traced from app_source.png: its box is centred on (120, 120) and 232 '
               'units wide. The Android drawables ic.xml, ic_service.xml and ic_launcher_monochrome.xml '
               'carry the same path.')
    for name, colors in GLYPH_COLORS.items():
        note = comment if name == 'glyph' else "glyph.svg's geometry; the state shows only in the colors."
        write(SRC / f'{name}.svg', glyph_svg(name, colors, note))

    # app.svg: the whole icon as one picture, 1024 square on the macOS grid.
    write(SRC / 'app.svg', icon_svg(1024, 824, 'rounded'))

    # Desktop: the rounded plate alone on a clear canvas.
    write(ROOT / 'assets/images/icon.png', png_bytes(desktop_icon(1024)))
    ico = ico_bytes([desktop_icon(s) for s in ICO_SIZES])
    for path in ('assets/images/icon.ico', 'windows/runner/resources/app_icon.ico'):
        write(ROOT / path, ico)

    # macOS Icon Composer layers: the plate's colours and the cat, both full
    # bleed on the 1024 canvas whose plate macOS draws 824 wide.
    write(MAC_ICON / 'Assets/plate.png',
          png_bytes(render(icon_svg(1024, 824, 'bleed', cat=False), 1024), opaque=True))
    write(MAC_ICON / 'Assets/art.png',
          png_bytes(render(icon_svg(1024, 824, 'bleed', plate_on=False), 1024)))
    write(MAC_ICON / 'icon.json', json.dumps({
        'groups': [
            {'layers': [{'glass': False, 'image-name': f'{n}.png', 'name': n}],
             'shadow': {'kind': 'none', 'opacity': 0}, 'specular': False,
             'translucency': {'enabled': False, 'value': 0.5}}
            for n in ('art', 'plate')
        ],
        'supported-platforms': {'squares': ['macOS']},
    }, indent=2) + '\n')

    # Site apple-touch icon: opaque and square; iOS rounds it.
    write(ROOT / 'site/icon.png',
          png_bytes(render(icon_svg(180, 180 * 824 / 1024, 'bleed'), 180), opaque=True))

    # Android adaptive layers.
    write(RES / 'drawable/ic_launcher_plate.xml', vector_plate())
    art = render(svg_doc(ART_PX, ART_PX, cat_use(ART_PX / 2, ART_PX / 2, ART_PX * ART_CAT_SHARE)), ART_PX)
    write(RES / 'drawable-xxxhdpi/ic_launcher_art.webp', webp_bytes(art))
    for name, cat_dp in (('ic_launcher_foreground', PHONE_CAT_DP), ('ic_launcher_foreground_tv', TV_CAT_DP)):
        art_dp = cat_dp / ART_CAT_SHARE
        inset = (ADAPTIVE_DP - art_dp) / 2 / ADAPTIVE_DP * 100
        write(RES / f'drawable/{name}.xml',
              '<inset xmlns:android="http://schemas.android.com/apk/res/android"\n'
              '    android:drawable="@drawable/ic_launcher_art"\n'
              f'    android:inset="{fmt(inset)}%" />\n')
    write(RES / 'drawable/ic_launcher_monochrome.xml',
          vector_cat(PHONE_CAT_DP / ADAPTIVE_DP * 240, '#FF000000'))
    write(RES / 'values/ic_launcher_background.xml',
          '<?xml version="1.0" encoding="utf-8"?>\n<resources>\n'
          f'    <color name="ic_launcher_background">{PLATE_MIDDLE}</color>\n</resources>\n')

    # Pre-O launcher icons: the full rounded plate in the 152 of 192 square
    # keyline, and the adaptive icon's circle at 176 of 192, each shadowed.
    for density, scale in DENSITIES.items():
        size = round(48 * scale)
        u = size / 192
        square = render(icon_svg(size, 152 * u, 'rounded'), size)
        write(RES / f'mipmap-{density}/ic_launcher.webp',
              webp_bytes(shadowed(square, 2 * u, 2 * u, .45)))
        circle_cat = PHONE_CAT_DP / VISIBLE_DP
        rnd = render(icon_svg(size, 176 * u, 'circle', cat_share=circle_cat), size)
        write(RES / f'mipmap-{density}/ic_launcher_round.webp',
              webp_bytes(shadowed(rnd, 2 * u, 2 * u, .38)))
        tv = round(80 * scale)
        tv_img = render(icon_svg(tv, tv * VISIBLE_DP / ADAPTIVE_DP, 'bleed',
                                 cat_share=TV_CAT_DP / VISIBLE_DP), tv)
        write(RES / f'mipmap-television-{density}/ic_launcher.webp', webp_bytes(tv_img, opaque=True))

    # Play Store: 512 square, the plate edge to edge; Play rounds the corners.
    write(ROOT / 'android/app/src/main/ic_launcher-playstore.png',
          png_bytes(render(icon_svg(512, 512, 'bleed'), 512), opaque=True))

    # TV banner: the icon left, the name right.
    banner = Image.new('RGBA', (320, 180), '#F5F5F5')
    banner.alpha_composite(render(icon_svg(104, 104, 'rounded'), 104), (18, 38))
    draw = ImageDraw.Draw(banner)
    font = banner_font(34)
    text = 'SeasonCat'
    l, t, r, b = draw.textbbox((0, 0), text, font=font)
    draw.text((136 + (172 - (r - l)) / 2 - l, 90 - (t + b) / 2), text, font=font, fill='#1C1B1F')
    write(RES / 'mipmap-xhdpi/ic_banner.png', png_bytes(banner, opaque=True))

    # Notification and quick settings tile drawables.
    write(SERVICE_RES / 'drawable/ic_service.xml',
          vector_cat(232, '', size='240dp', gradient=GLYPH_COLORS['glyph'], tools_ignore=True))
    write(SERVICE_RES / 'drawable/ic.xml',
          vector_cat(232, '#FFFFFFFF', size='240dp', tools_ignore=True))

    # Tray icons; status_4 (safe mode) keeps its own artwork.
    def glyph_img(name: str, size: int, black: bool = False) -> Image.Image:
        svg = (SRC / f'{name}.svg').read_text()
        if black:
            svg = svg.replace('url(#fill)', '#000000')
        return render(svg, size)

    for name in ('status_1', 'status_2', 'status_3'):
        for s in TRAY_SCALES:
            d = '' if s == 1 else f'{s}.0x/'
            write(ROOT / f'assets/images/tray/unix/{d}{name}.png', png_bytes(glyph_img(name, TRAY_BASE * s)))
        write(ROOT / f'assets/images/tray/windows/{name}.ico',
              ico_bytes([glyph_img(name, n) for n in TRAY_ICO_SIZES]))
    for s in TRAY_SCALES:
        d = '' if s == 1 else f'{s}.0x/'
        write(ROOT / f'assets/images/tray/macos/{d}status_1.png',
              png_bytes(glyph_img('glyph', TRAY_BASE * s, black=True)))


if __name__ == '__main__':
    main()
