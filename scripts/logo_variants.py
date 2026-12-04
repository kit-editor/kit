"""Generate centred-K logo variants for Kit into assets/concepts/."""
import math, os, sys

OUT = sys.argv[1]
TAN = math.tan(math.radians(10))

# K geometry (unskewed), rows of (x, width); stem always at x=292,w=110.
ARM_X = [714, 642, 569, 496, 424, 496, 569, 642, 714]
COLORS = ["#7F52FF", "#8F4BF6", "#A040EE", "#B435E6", "#C711E1", "#D42AB4", "#E04286", "#EC6458", "#F8862E"]
Y0, ROW, H = 176, 53, 42

def k_rects(colors, stem_colors=None, arm_w=160):
    out = []
    for i, ax in enumerate(ARM_X):
        y = Y0 + i * ROW
        sc = (stem_colors or colors)[i]
        out.append(f'<rect x="292" y="{y}" width="110" height="{H}" rx="21" fill="{sc}"/>')
        out.append(f'<rect x="{ax}" y="{y}" width="{arm_w}" height="{H}" rx="21" fill="{colors[i]}"/>')
    return "\n".join(out)

# Skewed bbox of the K around pivot (512,410): x' = x + TAN*(410 - y)
def k_bbox():
    xs = []
    for i, ax in enumerate(ARM_X):
        for y in (Y0 + i * ROW, Y0 + i * ROW + H):
            s = TAN * (410 - y)
            xs += [292 + s, ax + 160 + s]
    return min(xs), max(xs), Y0, Y0 + 8 * ROW + H

def k_group(cx, cy, scale, colors, stem_colors=None, glow=0.6):
    x0, x1, y0, y1 = k_bbox()
    kcx, kcy = (x0 + x1) / 2, (y0 + y1) / 2
    rects = k_rects(colors, stem_colors)
    return f'''<g transform="translate({cx} {cy}) scale({scale}) translate({-kcx} {-kcy})">
  <g transform="translate(512 410) skewX(-10) translate(-512 -410)">
    <g filter="url(#kglow)" opacity="{glow}">{rects}</g>
    {rects}
  </g>
</g>'''

DEFS = '''<defs>
  <linearGradient id="bg" x1="0" y1="0" x2="0" y2="1">
    <stop offset="0" stop-color="#07051A"/><stop offset="0.62" stop-color="#1B0B3D"/><stop offset="1" stop-color="#3A0F4F"/>
  </linearGradient>
  <radialGradient id="vignette" cx="0.5" cy="0.45" r="0.7">
    <stop offset="0" stop-color="#2A0F55" stop-opacity="0.55"/><stop offset="1" stop-color="#07051A" stop-opacity="0"/>
  </radialGradient>
  <linearGradient id="sun" x1="0" y1="0" x2="0" y2="1">
    <stop offset="0" stop-color="#F8862E"/><stop offset="0.55" stop-color="#E04286"/><stop offset="1" stop-color="#C711E1"/>
  </linearGradient>
  <linearGradient id="beam" x1="0" y1="0" x2="1" y2="0">
    <stop offset="0" stop-color="#FF2A1A" stop-opacity="0"/><stop offset="0.5" stop-color="#FF3A1A"/><stop offset="1" stop-color="#FF2A1A" stop-opacity="0"/>
  </linearGradient>
  <clipPath id="tile"><rect width="1024" height="1024" rx="228"/></clipPath>
  <clipPath id="sunclip"><circle cx="512" cy="470" r="300"/></clipPath>
  <filter id="kglow" x="-30%" y="-30%" width="160%" height="160%"><feGaussianBlur stdDeviation="16"/></filter>
  <filter id="glow" x="-50%" y="-200%" width="200%" height="500%"><feGaussianBlur stdDeviation="14"/></filter>
  <filter id="bigglow" x="-50%" y="-300%" width="200%" height="700%"><feGaussianBlur stdDeviation="26"/></filter>
</defs>'''

def grid(horizon=760, opacity=1.0):
    hs = [horizon, horizon + 40, horizon + 96, horizon + 174]
    lines = "".join(f'<line x1="0" y1="{y}" x2="1024" y2="{y}" opacity="{o}"/>' for y, o in zip(hs, (0.55, 0.45, 0.38, 0.3)))
    rays = "".join(f'<line x1="512" y1="{horizon}" x2="{x}" y2="1024"/>' for x in (512, 300, 724, 60, 964, -220, 1244))
    return f'<g stroke="#C711E1" stroke-width="3" fill="none" opacity="{opacity}">{lines}<g opacity="0.35">{rays}</g></g>'

def scanner(cx, y, width, seg_h=28, n=11, hot=5, bright=1.0):
    """KITT bar: dark housing with segments fading from a hot centre."""
    seg_w = (width - 52 - (n - 1) * 8) / n
    reds = ["#3A0A0A", "#4F0C0C", "#7A120E", "#B3180F", "#F02A14", "#FF6A3D"]
    x0 = cx - width / 2
    segs = []
    for i in range(n):
        d = abs(i - hot)
        c = reds[max(0, 5 - d)]
        segs.append(f'<rect x="{x0 + 26 + i * (seg_w + 8):.1f}" y="{y - seg_h / 2}" width="{seg_w:.1f}" height="{seg_h}" rx="8" fill="{c}"/>')
    hx = x0 + 26 + (hot - 1) * (seg_w + 8)
    return f'''<rect x="{x0}" y="{y - seg_h / 2 - 14}" width="{width}" height="{seg_h + 28}" rx="{(seg_h + 28) / 2}" fill="#0B0614" stroke="#2A1640" stroke-width="4"/>
<g filter="url(#glow)" opacity="{0.9 * bright}"><rect x="{hx:.1f}" y="{y - seg_h / 2 + 2}" width="{3 * seg_w + 16:.1f}" height="{seg_h - 4}" rx="10" fill="#FF2A1A"/></g>
{''.join(segs)}'''

def beam(y, h=18):
    """Free-floating scanner beam across the whole tile (no housing)."""
    return f'''<g filter="url(#bigglow)" opacity="0.95"><rect x="120" y="{y - h}" width="784" height="{2 * h}" rx="{h}" fill="url(#beam)"/></g>
<rect x="160" y="{y - h / 2}" width="704" height="{h}" rx="{h / 2}" fill="url(#beam)"/>
<rect x="452" y="{y - h / 2 + 3}" width="120" height="{h - 6}" rx="{(h - 6) / 2}" fill="#FFD2B0"/>'''

def svg(body, title):
    return f'''<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1024 1024" width="1024" height="1024">
<title>{title}</title>
{DEFS}
<g clip-path="url(#tile)">
<rect width="1024" height="1024" fill="url(#bg)"/>
{body}
</g>
</svg>
'''

variants = {}

# 1. Centred K, grid, no scanner.
variants["c1-centraal"] = svg(grid() + k_group(512, 440, 1.02, COLORS), "Kit — centraal")

# 2. Centred K, scanner bar straight through the middle of the K (behind it).
variants["c2-scanner-midden"] = svg(
    grid() + scanner(512, 452, 880, seg_h=34, bright=1.2) + k_group(512, 452, 1.0, COLORS),
    "Kit — scanner door het midden")

# 3. Centred K, free beam across the middle (in front, like KITT's light sweeping over the letter).
variants["c3-lichtbundel"] = svg(
    grid() + k_group(512, 440, 1.02, COLORS, glow=0.5) + beam(440),
    "Kit — lichtbundel")

# 4. The scanner lives inside the K: the middle rows burn red, fading back to purple/orange.
hot = ["#7F52FF", "#9A45F0", "#C0309A", "#F02A14", "#FF6A3D", "#F02A14", "#C0309A", "#E86A50", "#F8862E"]
variants["c4-scanner-in-k"] = svg(
    grid() + f'<g filter="url(#bigglow)" opacity="0.7"><rect x="200" y="420" width="624" height="60" rx="30" fill="#FF2A1A"/></g>'
    + k_group(512, 450, 1.02, hot, glow=0.7),
    "Kit — scanner in de K")

# 5. Centred K, scanner below but centred, larger and brighter, sitting on the horizon.
variants["c5-scanner-horizon"] = svg(
    grid(horizon=800) + k_group(512, 400, 0.9, COLORS) + scanner(512, 735, 640, seg_h=34, bright=1.3),
    "Kit — scanner op de horizon")

# 6. Synthwave sun behind a centred K, grid, no scanner.
sun_stripes = "".join(f'<rect x="200" y="{y}" width="624" height="{h}" fill="#1B0B3D"/>' for y, h in ((560, 10), (600, 16), (640, 22), (682, 30)))
variants["c6-zon"] = svg(
    f'<g clip-path="url(#sunclip)" opacity="0.9"><rect x="200" y="170" width="624" height="600" fill="url(#sun)"/>{sun_stripes}</g>'
    + grid(horizon=770) + k_group(512, 450, 0.98, ["#FFFFFF"] * 9, glow=0.35),
    "Kit — zon")

# 7. Minimal: centred K on a soft vignette, nothing else.
variants["c7-minimaal"] = svg('<rect width="1024" height="1024" fill="url(#vignette)"/>' + k_group(512, 512, 1.12, COLORS), "Kit — minimaal")

os.makedirs(OUT, exist_ok=True)
for name, s in variants.items():
    open(os.path.join(OUT, f"kit-{name}.svg"), "w").write(s)
print("\n".join(variants))

# 8. Centred K; the horizon line itself is the scanner (red glow in the middle).
horizon_scan = '''<g filter="url(#bigglow)" opacity="0.9"><rect x="250" y="744" width="524" height="32" rx="16" fill="url(#beam)"/></g>
<rect x="140" y="756" width="744" height="8" rx="4" fill="url(#beam)"/>
<rect x="452" y="755" width="120" height="10" rx="5" fill="#FFD2B0"/>'''
open(os.path.join(OUT, "kit-c8-horizon-scanner.svg"), "w").write(
    svg(grid() + k_group(512, 440, 1.02, COLORS) + horizon_scan, "Kit — horizon als scanner"))
print("c8-horizon-scanner")

# Round 3: bigger, truly centred K that overlaps the grid (c3 / c8 refinements).
def horizon_scan(y):
    return f'''<g filter="url(#bigglow)" opacity="0.9"><rect x="250" y="{y - 16}" width="524" height="32" rx="16" fill="url(#beam)"/></g>
<rect x="140" y="{y - 4}" width="744" height="8" rx="4" fill="url(#beam)"/>
<rect x="452" y="{y - 5}" width="120" height="10" rx="5" fill="#FFD2B0"/>'''

for tag, scale in (("groot", 1.2), ("xl", 1.32)):
    variants3 = {
        f"c3-{tag}": svg(grid(horizon=700) + k_group(512, 512, scale, COLORS, glow=0.5) + beam(512), f"Kit — lichtbundel {tag}"),
        f"c8-{tag}": svg(grid(horizon=700) + horizon_scan(700) + k_group(512, 512, scale, COLORS), f"Kit — horizon-scanner {tag}"),
    }
    for name, s in variants3.items():
        open(os.path.join(OUT, f"kit-{name}.svg"), "w").write(s)
        print(name)

# Round 3b: keep the horizon scanner visible with a big K.
for tag, scale in (("groot", 1.2), ("xl", 1.32)):
    extra = {
        # Scanner drawn over the K's lower rows.
        f"c8-{tag}-voor": svg(grid(horizon=700) + k_group(512, 512, scale, COLORS) + horizon_scan(700), f"Kit — horizon-scanner voor de K {tag}"),
        # Horizon just below the K; the K's base still overlaps the top of the grid.
        f"c8-{tag}-onder": svg(grid(horizon=790 if tag == "groot" else 815) + horizon_scan(790 if tag == "groot" else 815)
                               + k_group(512, 490, scale, COLORS), f"Kit — horizon-scanner onder de K {tag}"),
    }
    for name, s in extra.items():
        open(os.path.join(OUT, f"kit-{name}.svg"), "w").write(s)
        print(name)
