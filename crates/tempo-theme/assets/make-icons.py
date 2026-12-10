"""Draws the launcher's icon from the mark (tempo-logo.svg) on the launcher's body colour.

Writes tempo.ico (16 to 256 pixels, for the executable and its shortcuts) and tempo-256.png (the
window's icon) beside this script. The mark's lines are drawn thicker at the small sizes, where
the logo's own widths would be under a pixel. Run with Pillow: python make-icons.py
"""

from pathlib import Path

from PIL import Image, ImageDraw

HERE = Path(__file__).resolve().parent
BODY = (0x0D, 0x0D, 0x0C, 255)
IVORY = (0xF3, 0xE8, 0xD0, 255)
AMBER = (0xEF, 0xB5, 0x20, 255)
SUPER = 8


def icon(size: int) -> Image.Image:
    big = size * SUPER
    k = big / 200.0
    # The logo's widths are for 200 units; at 48 pixels and below they grow so a line stays visible.
    thick = max(1.0, 40.0 / size)
    img = Image.new("RGBA", (big, big), (0, 0, 0, 0))
    d = ImageDraw.Draw(img)
    d.rounded_rectangle((0, 0, big - 1, big - 1), radius=round(big * 0.18), fill=BODY)

    def p(x, y):
        return (x * k, y * k)

    d.polygon([p(46, 165), p(86, 35), p(114, 35), p(154, 165)], outline=IVORY, width=round(4 * k * thick))
    d.line([p(100, 46), p(100, 131)], fill=IVORY, width=round(1.5 * k * thick))
    d.line([p(100, 135), p(137, 39)], fill=AMBER, width=round(5 * k * thick))
    r = 7 * k * min(thick, 1.6)
    d.ellipse((100 * k - r, 135 * k - r, 100 * k + r, 135 * k + r), fill=AMBER)
    return img.resize((size, size), Image.LANCZOS)


def main():
    sizes = [16, 20, 24, 32, 40, 48, 64, 128, 256]
    images = [icon(s) for s in sizes]
    images[-1].save(HERE / "tempo-256.png")
    images[-1].save(HERE / "tempo.ico", sizes=[(s, s) for s in sizes], append_images=images[:-1])


if __name__ == "__main__":
    main()
