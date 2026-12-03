"""Writes crates/app-gpui/src/canvas/draw/key_glyphs.rs: the outlines of
the letters printed on the keycaps, as flat polygons.

A keycap's label lies on the cap's top face, seen at an angle. Text that
the text system paints cannot be sheared like that, so the labels are
drawn as filled shapes instead. Their outlines come from JetBrains Mono
Bold. The curves are flattened into straight pieces here, once, so the
app only fills polygons.

How to run it (from the repository root):

    python3 -m venv /tmp/key-glyphs-venv
    /tmp/key-glyphs-venv/bin/pip install fonttools
    # JetBrainsMono-Bold.ttf comes from the official release zip:
    # https://github.com/JetBrains/JetBrainsMono/releases (fonts/ttf/)
    /tmp/key-glyphs-venv/bin/python crates/app-gpui/tools/key_glyphs.py \
        path/to/JetBrainsMono-Bold.ttf > crates/app-gpui/src/canvas/draw/key_glyphs.rs
    cargo fmt

The output is checked in, so the font is not needed to build the app.
"""

import math
import sys

from fontTools.pens.basePen import BasePen
from fontTools.ttLib import TTFont

# Every character a key label may use: the letters and digits, the
# lowercase letters of Enter, Esc, Tab and Space and of the words on the
# action slabs (how it works, follow, move, put back), and the two arrows.
CHARS = (
    "ABCDEFGHIJKLMNOPQRSTUVWXYZ"
    "0123456789"
    "abcefhiklmnoprstuvw"
    "←→"
)

# How far a flattened curve may stray from the real one, in font units
# (1000 to the em). At the largest label size, 22 px, that is 0.09 px.
TOLERANCE = 4.0


class FlatPen(BasePen):
    """Collects each contour as a list of points, curves cut into lines."""

    def __init__(self, glyph_set):
        super().__init__(glyph_set)
        self.contours = []
        self.current = None

    def _moveTo(self, pt):
        self.current = [pt]

    def _lineTo(self, pt):
        self.current.append(pt)

    def _qCurveToOne(self, pt1, pt2):
        p0 = self.current[-1]
        # The distance from the control point to the chord bounds the error.
        mid = ((p0[0] + pt2[0]) / 2, (p0[1] + pt2[1]) / 2)
        bulge = math.hypot(pt1[0] - mid[0], pt1[1] - mid[1]) / 2
        steps = max(1, math.ceil(math.sqrt(bulge / TOLERANCE)))
        for i in range(1, steps + 1):
            t = i / steps
            u = 1 - t
            self.current.append(
                (
                    u * u * p0[0] + 2 * u * t * pt1[0] + t * t * pt2[0],
                    u * u * p0[1] + 2 * u * t * pt1[1] + t * t * pt2[1],
                )
            )

    def _curveToOne(self, pt1, pt2, pt3):
        p0 = self.current[-1]
        size = max(
            math.hypot(pt1[0] - p0[0], pt1[1] - p0[1]),
            math.hypot(pt2[0] - pt3[0], pt2[1] - pt3[1]),
        )
        steps = max(1, math.ceil(math.sqrt(size / TOLERANCE)))
        for i in range(1, steps + 1):
            t = i / steps
            u = 1 - t
            self.current.append(
                tuple(
                    u**3 * p0[k] + 3 * u * u * t * pt1[k] + 3 * u * t * t * pt2[k] + t**3 * pt3[k]
                    for k in range(2)
                )
            )

    def _closePath(self):
        self.contours.append(clean(self.current))
        self.current = None

    _endPath = _closePath


def clean(points):
    """Rounds to whole units and drops repeated and straight-through points."""
    pts = []
    for x, y in points:
        p = (round(x), round(y))
        if not pts or pts[-1] != p:
            pts.append(p)
    while len(pts) > 1 and pts[0] == pts[-1]:
        pts.pop()
    changed = True
    while changed and len(pts) > 3:
        changed = False
        for i in range(len(pts)):
            a, b, c = pts[i - 1], pts[i], pts[(i + 1) % len(pts)]
            cross = (b[0] - a[0]) * (c[1] - b[1]) - (b[1] - a[1]) * (c[0] - b[0])
            if cross == 0:
                del pts[i]
                changed = True
                break
    return pts


def area(points):
    return sum(
        points[i - 1][0] * p[1] - p[0] * points[i - 1][1] for i, p in enumerate(points)
    ) / 2


def inside(pt, points):
    x, y = pt
    hit = False
    for i, (bx, by) in enumerate(points):
        ax, ay = points[i - 1]
        if (ay > y) != (by > y) and x < ax + (y - ay) * (bx - ax) / (by - ay):
            hit = not hit
    return hit


def shapes(contours):
    """Groups contours into filled shapes, each an outer ring and its holes.

    A contour inside an even number of others is an outer ring; one inside
    an odd number is a hole of the smallest ring around it. Outer rings are
    turned counterclockwise and holes clockwise (y up), as the app expects.
    """
    contours = [c for c in contours if len(c) >= 3 and abs(area(c)) > 0.5]
    parents = []
    for i, c in enumerate(contours):
        around = [
            j for j, d in enumerate(contours) if j != i and abs(area(d)) > abs(area(c)) and inside(c[0], d)
        ]
        parents.append(around)
    out = {}
    for i, c in enumerate(contours):
        if len(parents[i]) % 2 == 0:
            out[i] = [c if area(c) > 0 else c[::-1], []]
    for i, c in enumerate(contours):
        if len(parents[i]) % 2 == 1:
            owner = min(parents[i], key=lambda j: abs(area(contours[j])))
            out[owner][1].append(c if area(c) < 0 else c[::-1])
    return list(out.values())


def ring(points):
    return "&[" + ", ".join(f"[{x}, {y}]" for x, y in points) + "]"


def main():
    font = TTFont(sys.argv[1])
    cmap = font.getBestCmap()
    glyph_set = font.getGlyphSet()
    upm = font["head"].unitsPerEm
    cap = font["OS/2"].sCapHeight

    print("// Generated by crates/app-gpui/tools/key_glyphs.py from JetBrains Mono Bold")
    print("// (SIL Open Font License 1.1). Do not edit by hand; run the script again.")
    print()
    print("use super::{Glyph, GlyphShape};")
    print()
    print(f"/// Font units in one em.\npub const UNITS_PER_EM: f32 = {upm}.0;")
    print(f"/// The height of a capital letter, in font units.\npub const CAP_HEIGHT: f32 = {cap}.0;")
    print()
    print("/// Every character a key label may use, sorted by character.")
    print("pub const GLYPHS: &[Glyph] = &[")
    for ch in sorted(CHARS):
        name = cmap[ord(ch)]
        pen = FlatPen(glyph_set)
        glyph_set[name].draw(pen)
        advance = font["hmtx"][name][0]
        print(f"    Glyph {{ ch: {ch!r}, advance: {advance}.0, shapes: &[")
        for outer, holes in shapes(pen.contours):
            hole_list = ", ".join(ring(h) for h in holes)
            print(f"        GlyphShape {{ outer: {ring(outer)}, holes: &[{hole_list}] }},")
        print("    ] },")
    print("];")


if __name__ == "__main__":
    main()
