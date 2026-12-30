"""Draws the short motion graphic used on the website and for testing.

    uv run --with pillow scripts/demo-video.py OUT.mp4

Its events match the times in crates/foleybench/src/demo.rs.
"""
import math, subprocess, sys
from multiprocessing import Pool
from pathlib import Path
from PIL import Image, ImageDraw, ImageFont

W, H, FPS, SECS, K = 1280, 720, 30, 14.4, 2
ROOT = Path(__file__).resolve().parent.parent
BOLD = str(ROOT / "assets/fonts/Inter-SemiBold.ttf")
INK, AMBER, ROSE, SKY, SAND = (24, 20, 18), (246, 169, 59), (240, 138, 93), (127, 209, 216), (236, 230, 222)


def ease(x):
    x = min(1, max(0, x))
    return 1 - (1 - x) ** 3


def spring(x):
    """Shoots past its goal and settles."""
    return 0 if x <= 0 else 1 - math.exp(-6 * x) * math.cos(9 * x)


def mix(a, b, t):
    return tuple(round(p + (q - p) * min(1, max(0, t))) for p, q in zip(a, b))


class Page:
    def __init__(self, color):
        self.img = Image.new("RGB", (W * K, H * K), color)
        self.d = ImageDraw.Draw(self.img)

    def bar(self, x, y, w, h, c):
        if w > 0.5 and h > 0.5:
            self.d.rounded_rectangle([(x - w / 2) * K, (y - h / 2) * K, (x + w / 2) * K, (y + h / 2) * K], min(w, h) / 2 * K, fill=c)

    def dot(self, x, y, r, c):
        if r > 0.3:
            self.d.ellipse([(x - r) * K, (y - r) * K, (x + r) * K, (y + r) * K], fill=c)

    def ring(self, x, y, r, w, c):
        if r > 1 and w > 0.4:
            self.d.ellipse([(x - r) * K, (y - r) * K, (x + r) * K, (y + r) * K], outline=c, width=max(1, round(w * K)))

    def text(self, x, y, s, size, c):
        if size > 2:
            self.d.text((x * K, y * K), s, font=ImageFont.truetype(BOLD, round(size * K)), fill=c, anchor="mm")

    def line(self, pts, w, c):
        self.d.line([(x * K, y * K) for x, y in pts], fill=c, width=round(w * K), joint="curve")


BARS = [(-3, 32, SKY), (-2, 68, SKY), (-1, 112, SKY), (0, 190, AMBER), (1, 156, ROSE), (2, 92, ROSE), (3, 52, ROSE)]


def logo(p, x, y, size, tall=1.0):
    for i, h, c in BARS:
        p.bar(x + i * 22 * size, y, 14 * size, h * size * tall, c)


def shake(t, at, amount):
    d = t - at
    return (0, 0) if d < 0 or d > 0.5 else (math.sin(d * 90) * amount * math.exp(-d * 9), math.cos(d * 73) * amount * math.exp(-d * 9))


def frame(n):
    t = n / FPS
    cx, cy = W / 2, H / 2
    if t < 7.0:
        p = Page(INK)
        # A streak passes from left to right.
        for i in range(14):
            x = (t - 0.95 - i * 0.012) / 0.75
            if 0 < x < 1:
                p.bar(-200 + ease(x) * 0 + x * (W + 400), cy + (i - 7) * 22, 260 * math.sin(x * math.pi), 8, mix(SKY, INK, i / 18))
        sx, sy = shake(t, 2.4, 16)
        # The bars fall together and hit at 2.4 s.
        if t > 1.62:
            for i, h, c in BARS:
                k = min(1, max(0, (t - 1.62 - abs(i) * 0.02) / 0.74)) ** 4 if t < 2.4 else 1
                fly = (1 - k) * (1 if i % 2 else -1)
                kick = 1 + 0.45 * math.exp(-(t - 2.4) * 7) * math.cos((t - 2.4) * 26) if t >= 2.4 else 1
                y = cy - 60 if t > 3.3 else cy
                y = cy - 60 * ease((t - 3.2) / 0.35)
                grow = 1 + 3.2 * ease((t - 4.7) / 2.3) ** 3 if t > 4.7 else 1
                p.bar(cx + i * 30 * grow + sx + fly * 240, y + fly * 620 + sy, 19 * grow, h * 1.35 * kick * grow, c)
        if t >= 2.4:
            d = t - 2.4
            p.ring(cx, cy, 90 + ease(d / 0.8) * 520, 14 * max(0, 1 - d / 0.8), mix(INK, AMBER, 1 - d / 0.8))
        # Five icons pop in, one every 0.3 s.
        for i in range(5):
            at = 3.6 + i * 0.3
            if t > at and t < 6.9:
                s = spring(t - at) * (1 - ease((t - 5.6) / 0.9))
                x, c = cx + (i - 2) * 130, [SKY, AMBER, ROSE, SAND, SKY][i]
                p.dot(x, cy + 170, 40 * s, c)
                if i % 2 == 0:
                    p.dot(x, cy + 170, 16 * s, INK)
                else:
                    p.bar(x, cy + 170, 36 * s, 9 * s, INK)
        return p.img.resize((W, H), Image.LANCZOS)
    if t < 9.75:
        # Hard cut on the boom.
        p = Page(AMBER)
        sx, sy = shake(t, 7.0, 22)
        d = t - 7.0
        p.ring(cx, cy, 60 + ease(d / 1.2) * 900, 40 * max(0, 1 - d / 1.2), mix(AMBER, (255, 226, 170), 1 - d / 1.2))
        out = ease((t - 9.35) / 0.4)
        p.text(cx + sx - out * 1500, cy + sy, "Foleybench", 150 * (1 + 0.25 * math.exp(-d * 5)) * min(1, d * 20 + 0.7), INK)
        for i in range(10):
            x = (t - 9.33 - i * 0.01) / 0.42
            if 0 < x < 1:
                p.bar(W + 300 - x * (W + 700), cy + (i - 5) * 46, 420 * math.sin(x * math.pi), 14, mix(INK, AMBER, i / 14))
        return p.img.resize((W, H), Image.LANCZOS)
    p = Page(SAND)
    d = t - 9.75
    sx, sy = shake(t, 9.75, 12)
    logo(p, cx + sx, cy - 70 + sy, 1.3 * spring(d * 1.4), 1 + 0.3 * math.exp(-d * 4) * math.cos(d * 20))
    if t > 10.2:
        p.text(cx, cy + 120, "sound for things that move", 44 * ease((t - 10.2) / 0.4), INK)
    if t > 11.0:
        s = spring((t - 11.0) * 1.3)
        p.dot(cx, cy + 215, 34 * s, (92, 150, 84))
        k = ease((t - 11.05) / 0.25)
        a, b, c = (cx - 15, cy + 215), (cx - 4, cy + 227), (cx + 17, cy + 203)
        if k > 0.02:
            m = (a[0] + (b[0] - a[0]) * min(1, k * 2), a[1] + (b[1] - a[1]) * min(1, k * 2))
            pts = [a, m] if k < 0.5 else [a, b, (b[0] + (c[0] - b[0]) * (k * 2 - 1), b[1] + (c[1] - b[1]) * (k * 2 - 1))]
            p.line(pts, 6, SAND)
    return p.img.resize((W, H), Image.LANCZOS)


def raw(n):
    return frame(n).tobytes()


if __name__ == "__main__":
    out = sys.argv[1]
    cmd = ["ffmpeg", "-v", "error", "-y", "-f", "rawvideo", "-pix_fmt", "rgb24", "-s", f"{W}x{H}", "-r", str(FPS), "-i", "-", "-c:v", "libx264", "-crf", "20", "-preset", "slow", "-pix_fmt", "yuv420p", "-movflags", "+faststart", out]
    ff = subprocess.Popen(cmd, stdin=subprocess.PIPE)
    with Pool() as pool:
        for data in pool.imap(raw, range(round(SECS * FPS)), 4):
            ff.stdin.write(data)
    ff.stdin.close()
    sys.exit(ff.wait())
