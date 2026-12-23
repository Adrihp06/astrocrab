"""Draws the logo: the Crab Nebula as a pixel-art crab.

    uv run --with numpy --with pillow scripts/logo.py assets
"""
import sys
import numpy as np
from PIL import Image

W, H = 84, 76
CX, CY = 46, 42
# The Crab Nebula lies along this angle, from lower left to upper right.
TILT = np.radians(28)
hexa = lambda s: tuple(int(s[i : i + 2], 16) for i in (0, 2, 4))
SKY = [hexa(c) for c in ("0b0d21", "10122c", "171738")]
RIM = [hexa(c) for c in ("4a1238", "8c1c3f", "cf3a3a", "f26b3a", "ffa552", "ffd98a")]
GLOW = [hexa(c) for c in ("1c2f63", "23558f", "2f8fb8", "62c9d3", "b5f0e6", "ffffff")]
BAYER = np.array([[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]]) / 16 - 0.47


def noise(rng, cell):
    g = rng.random((H // cell + 3, W // cell + 3))
    y, x = np.mgrid[0:H, 0:W] / cell
    j, i = y.astype(int), x.astype(int)
    fy, fx = y - j, x - i
    fy, fx = fy * fy * (3 - 2 * fy), fx * fx * (3 - 2 * fx)
    top = g[j, i] * (1 - fx) + g[j, i + 1] * fx
    low = g[j + 1, i] * (1 - fx) + g[j + 1, i + 1] * fx
    return top * (1 - fy) + low * fy


def capsule(x, y, a, b, ra, rb):
    (ax, ay), (bx, by) = a, b
    t = np.clip(((x - ax) * (bx - ax) + (y - ay) * (by - ay)) / ((bx - ax) ** 2 + (by - ay) ** 2), 0, 1)
    return np.hypot(x - ax - t * (bx - ax), y - ay - t * (by - ay)) - (ra + t * (rb - ra))


def crab(x, y):
    """Signed distance to the outline, negative inside. Mirrored around the vertical axis."""
    x = np.abs(x)
    body = (np.hypot(x / 19.5, y / 12.5) - 1) * 12.5
    limbs = [capsule(x, y, (15, -5), (25, -9), 2.2, 2.0), capsule(x, y, (25, -9), (27, -14), 2.2, 2.6)]
    claw = np.hypot((x - 27) / 1.0, (y + 18) / 1.12) - 6.6
    # The open mouth of the claw, a wedge that points inwards and up.
    dx, dy = x - 26.5, y + 17
    angle = np.degrees(np.arctan2(-dy, -dx))
    mouth = np.where((np.abs(angle - 62) < 21) & (np.hypot(dx, dy) > 0.8), 5.0, -9.0)
    limbs.append(np.maximum(claw, mouth))
    for (a, k, b) in [((17, 2), (26, 1), (31, 7)), ((16, 6), (24, 7), (28, 14)), ((12, 9), (18, 13), (20, 19))]:
        limbs += [capsule(x, y, a, k, 1.7, 1.4), capsule(x, y, k, b, 1.4, 0.5)]
    limbs.append(capsule(x, y, (5.5, -10), (6.5, -16), 1.1, 1.1))
    return np.minimum(body, np.minimum.reduce(limbs)), body


def draw(seed):
    rng = np.random.default_rng(seed)
    y, x = np.mgrid[0:H, 0:W].astype(float)
    x, y = x - CX, y - CY
    x, y = x * np.cos(TILT) - y * np.sin(TILT), x * np.sin(TILT) + y * np.cos(TILT)
    wx, wy = (noise(rng, 5) - 0.5) * 2.4, (noise(rng, 5) - 0.5) * 2.4
    edge, _ = crab(x + wx * 0.55, y + wy * 0.55)
    _, body = crab(x + wx, y + wy)
    ridge = lambda c: 1 - np.abs(2 * noise(rng, c) - 1)
    threads = np.maximum(ridge(7), ridge(5) * 0.96)
    dither = np.tile(BAYER, (H // 4 + 1, W // 4 + 1))[:H, :W]
    img = np.zeros((H, W, 3), np.uint8)
    haze = np.clip(1.6 - np.maximum(edge, 0) / 5, 0, 2) + dither * 0.9
    img[:] = np.array(SKY)[np.clip(haze, 0, 2).round().astype(int)]
    for _ in range(64):
        sy, sx = rng.integers(2, H - 2), rng.integers(2, W - 2)
        if edge[sy, sx] > 2.5:
            img[sy, sx] = [hexa("8d93c9"), hexa("cfd6ff"), hexa("ffe9c2")][rng.integers(3)]
    inside = edge < 0
    depth = np.clip(-body / 12.5, 0, 1)
    # Filaments: a warm shell, and threads that cross the cold light of the middle.
    warm = np.where(body < -2.6, (threads - 0.875) * 5.2, 9)
    level = np.where(body < 0, 0.4 + threads * 4.1 - depth * 0.9, 2.0 + threads * 2.0 - edge * 0.25)
    level = np.where((edge > -1.05) & inside, np.minimum(level, 1.6), level)
    r = np.clip(level + dither * 0.9, 0, 5).round().astype(int)
    core = np.hypot(x * 0.72, y * 1.05 + x * 0.12)
    g = np.clip(4.3 - core / 2.9 + dither * 0.9 + (noise(rng, 4) - 0.5), 0, 4).round().astype(int)
    for mask, ramp, k in ((inside & (warm > 0), RIM, r), (inside & (warm <= 0), GLOW, g)):
        img[mask] = np.array(ramp)[k][mask]
    cx, cy = CX, CY
    for d, c in ((3, GLOW[3]), (2, GLOW[4]), (1, GLOW[5]), (0, GLOW[5])):
        for px, py in ((cx - d, cy), (cx + d, cy), (cx, cy - d), (cx, cy + d)):
            img[py, px] = c
    for side in (-6.5, 6.5):
        ex = round(CX + side * np.cos(TILT) - 18 * np.sin(TILT)) - 1
        ey = round(CY - side * np.sin(TILT) - 18 * np.cos(TILT)) - 3
        img[ey + 1 : ey + 5, ex : ex + 3] = hexa("fff6df")
        img[ey : ey + 6, ex + 1] = hexa("fff6df")
        img[ey + 2 : ey + 5, ex + 1] = hexa("0b0d21")
    return img


def tile(img):
    """Transparent corners, so that it sits well on light and dark pages."""
    a = np.full((H, W), 255, np.uint8)
    for i, n in enumerate((4, 2, 1, 1)):
        for r in (i, H - 1 - i):
            a[r, :n] = a[r, W - n :] = 0
    return np.dstack([img, a])


def svg(px):
    out = [f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {W} {H}" shape-rendering="crispEdges">']
    paths = {}
    for j in range(H):
        i = 0
        while i < W:
            n = i
            while n < W and (px[j, n] == px[j, i]).all():
                n += 1
            if px[j, i, 3]:
                paths.setdefault("%02x%02x%02x" % tuple(px[j, i, :3]), []).append(f"M{i} {j}h{n - i}v1H{i}z")
            i = n
    out += [f'<path fill="#{c}" d="{"".join(d)}"/>' for c, d in paths.items()]
    return "\n".join(out + ["</svg>\n"])


if __name__ == "__main__":
    out, seed = sys.argv[1], int(sys.argv[2]) if len(sys.argv) > 2 else 42
    px = tile(draw(seed))
    open(f"{out}/logo.svg", "w").write(svg(px))
    Image.fromarray(px).resize((W * 16, H * 16), Image.NEAREST).save(f"{out}/logo.png", optimize=True)
