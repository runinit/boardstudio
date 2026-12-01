"""Deterministic geometry controls for the renderer clipper."""
import json
import math
from pathlib import Path
import sys


def points(coords):
    return [{"x": x, "y": y} for x, y in coords]


def polar(cx, cy, radius, n, lobe=0):
    return [
        (
            cx + radius * (1 + lobe * math.cos(7 * angle)) * math.cos(angle),
            cy + radius * (1 + lobe * math.cos(7 * angle)) * math.sin(angle),
        )
        for angle in (i * 2 * math.pi / n for i in range(n))
    ]


def subdivide(loop, n):
    return [
        (a[0] + (b[0] - a[0]) * i / n, a[1] + (b[1] - a[1]) * i / n)
        for a, b in zip(loop, loop[1:] + loop[:1])
        for i in range(n)
    ]


def fill(coords, layer="F.Cu"):
    return {"layer": layer, "points": points(coords), "filled": True}


def grid(cx, size, n):
    for i in range(n):
        x = cx + ((i % 31) / 30 - 0.5) * size
        y = ((i * 47 % 97) / 96 - 0.5) * size
        yield fill(polar(x, y, 0.85, 14), "F.Mask" if i % 2 == 0 else "B.Cu")


def board(outlines, surfaces, holes=(), contour_holes=(), degenerate=False):
    return {
        "thickness": 1.6,
        "contours": [
            {"points": points(loop), "hole": hole}
            for rings, hole in [(outlines, False), (contour_holes, True)]
            for loop in rings
        ],
        "holes": [points(loop) for loop in holes],
        "surfaces": surfaces,
        "degenerate": degenerate,
    }


def main(out):
    out.mkdir(parents=True, exist_ok=True)
    square = [(-4, -4), (4, -4), (4, 4), (-4, 4)]
    notch = [(0, 0), (4, 0), (4, 4), (3, 4), (3, 1), (1, 1), (1, 4), (0, 4)]
    notch_surfaces = [
        fill([(0.5, 3), (3.5, 3), (2, 0.5)]),
        fill([(0, 0), (4, 0), (0, 1)], "B.Cu"),
        fill([(-0.000008, 1), (0.5, 1), (0, 2)]),
        fill([(-0.000012, 1), (0.5, 1), (0, 2)]),
        fill([(4, 0), (4, 4), (3, 3)], "F.Mask"),
        {"layer": "B.SilkS", "points": points([(1.25, 2.5)]), "text": "U2", "textSize": 2, "rotation": 27},
        {"layer": "F.SilkS", "points": points([(-1, 2), (5, 2)]), "width": 0.2},
    ]
    ring = subdivide(notch, 13)
    ring[3:3] = [ring[3], ring[3]]
    ring.append(ring[0])
    hole = polar(0.5, 0.55, 0.23, 13)
    dense_drills = [polar(cx + x * 3, y * 3, 0.92, 12) for cx in [-22, 22]
                    for x in range(-3, 4) for y in range(-3, 4)]
    fixtures = {
        "sparse-square": board([square], [fill([(-1, -1), (1, -1), (1, 1)]),
                                          fill([(-5, 0), (-4, -1), (-3, 0)])]),
        "sparse-indexed": board([polar(0, 0, 30, 2048, 0.18)], [fill([(0, 0), (1, 0), (1, 1)])]),
        "outside-indexed": board([polar(0, 0, 30, 2048)], list(grid(150, 8, 90))),
        "medium-concave": board([polar(0, 0, 17, 96, 0.20)], list(grid(0, 31, 124)),
                               holes=[polar(2, 0, 1.2, 26), polar(-5, 4, 0.7, 16)]),
        "notch-boundary": board([ring], notch_surfaces, holes=[hole, polar(0.58, 0.58, 0.13, 9)],
                               contour_holes=[hole], degenerate=True),
        "dense-islands": board([polar(-22, 0, 19, 1024, 0.22), polar(22, 0, 18, 736, 0.18)],
                               list(grid(-22, 35, 512)) + list(grid(22, 35, 512)), holes=dense_drills,
                               contour_holes=[polar(-20, 1, 1.9, 30), polar(24, 1, 1.4, 28)]),
    }
    for name, data in fixtures.items():
        (out / f"{name}.json").write_text(json.dumps(data, separators=(",", ":")) + "\n")


if __name__ == "__main__":
    main(Path(sys.argv[1]))
