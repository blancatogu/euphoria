"""Generate euphoria's brand assets (run: python scripts/make_icon.py).

Bold monogram: a heavy lowercase "e" on a glowing violet-to-pink squircle.
Writes assets/icon.png (1024), assets/icon.ico (16-256) and
assets/logo-square.png + assets/discord-logo.png (1024 full-bleed squares).
"""
import os
from PIL import Image, ImageDraw, ImageFilter, ImageFont, ImageChops

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
OUT = os.path.join(ROOT, "assets")
FONTS = os.path.join(os.environ.get("WINDIR", r"C:\Windows"), "Fonts")
S = 1024

TOP_LEFT = (0x6A, 0x4B, 0xFF)    # electric violet
BOTTOM_RIGHT = (0xFF, 0x4F, 0xB8)  # hot pink
GLOW = (0xFF, 0xB8, 0xF0)


def gradient(size, a, b):
    """Diagonal gradient from top-left colour a to bottom-right colour b."""
    small = Image.new("RGB", (256, 256))
    px = small.load()
    for y in range(256):
        for x in range(256):
            t = (x + y) / 510
            px[x, y] = tuple(round(a[i] + (b[i] - a[i]) * t) for i in range(3))
    return small.resize((size, size), Image.BICUBIC)


def squircle_mask(size, inset, radius):
    m = Image.new("L", (size * 4, size * 4), 0)
    ImageDraw.Draw(m).rounded_rectangle([inset * 4, inset * 4, (size - inset) * 4, (size - inset) * 4], radius * 4, fill=255)
    return m.resize((size, size), Image.LANCZOS)


def font(size):
    for name in ("seguibl.ttf", "segoeuib.ttf", "arialbd.ttf"):
        p = os.path.join(FONTS, name)
        if os.path.exists(p):
            return ImageFont.truetype(p, size)
    return ImageFont.load_default()


def monogram(size=S, inset=None, square=False):
    """square=True fills the whole canvas edge to edge (no rounded corners)."""
    inset = round(size * 0.06) if inset is None else inset
    radius = round(size * 0.235)
    base = gradient(size, TOP_LEFT, BOTTOM_RIGHT).convert("RGBA")

    # Soft light bloom in the upper-left and a darker lower edge for depth.
    bloom = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    d = ImageDraw.Draw(bloom)
    d.ellipse([-size * 0.25, -size * 0.35, size * 0.75, size * 0.55], fill=GLOW + (90,))
    bloom = bloom.filter(ImageFilter.GaussianBlur(size * 0.12))
    base = Image.alpha_composite(base, bloom)
    shade = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    ImageDraw.Draw(shade).ellipse([size * 0.2, size * 0.7, size * 1.3, size * 1.5], fill=(40, 0, 60, 70))
    base = Image.alpha_composite(base, shade.filter(ImageFilter.GaussianBlur(size * 0.1)))

    # The "e": heavy weight, optically centred, with a soft drop shadow.
    f = font(round(size * 0.80))
    letter = Image.new("L", (size, size), 0)
    ld = ImageDraw.Draw(letter)
    l, t, r, b = ld.textbbox((0, 0), "e", font=f)
    x = (size - (r - l)) / 2 - l
    y = (size - (b - t)) / 2 - t - size * 0.01
    ld.text((x, y), "e", font=f, fill=255)
    shadow = letter.filter(ImageFilter.GaussianBlur(size * 0.025))
    shadow = ImageChops.offset(shadow, 0, round(size * 0.02))
    base.paste((50, 10, 80, 255), (0, 0), shadow.point(lambda v: v * 0.45))
    base.paste((255, 255, 255, 255), (0, 0), letter)

    # Thin inner highlight along the rim (rounded icon only).
    rim = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    if not square:
        ImageDraw.Draw(rim).rounded_rectangle([inset + 2, inset + 2, size - inset - 3, size - inset - 3], radius, outline=(255, 255, 255, 60), width=max(1, size // 160))
    base = Image.alpha_composite(base, rim)

    if square:
        return base
    out = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    out.paste(base, (0, 0), squircle_mask(size, inset, radius))
    return out


def main():
    os.makedirs(OUT, exist_ok=True)
    icon = monogram()
    icon.save(os.path.join(OUT, "icon.png"))
    # Tiny sizes get their own render (less inset) so they stay crisp.
    sizes = [16, 24, 32, 48, 64, 128, 256]
    frames = [monogram(s, inset=max(0, round(s * 0.03))) if s <= 48 else icon.resize((s, s), Image.LANCZOS) for s in sizes]
    frames[-1].save(os.path.join(OUT, "icon.ico"), sizes=[(s, s) for s in sizes], append_images=frames[:-1])
    # Full-bleed square (no rounded corners) for avatars, banners and Discord art.
    square = monogram(S, inset=0, square=True).convert("RGB")
    square.save(os.path.join(OUT, "logo-square.png"))
    square.save(os.path.join(OUT, "discord-logo.png"))
    print("wrote", ", ".join(sorted(os.listdir(OUT))))


if __name__ == "__main__":
    main()
