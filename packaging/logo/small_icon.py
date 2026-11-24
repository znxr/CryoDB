import sys

from PIL import Image, ImageFilter

from small_master import DATABASE, SHEETS, crop, downscale


def simplified(size, strength=1.0):
    sheets = Image.open(SHEETS).convert("RGBA")
    width = int(round(1024 / size * strength)) | 1
    if width >= 3:
        rgb = sheets.convert("RGB").filter(ImageFilter.MaxFilter(width)).filter(ImageFilter.MinFilter(width))
        smooth = Image.merge("RGBA", (*rgb.split(), sheets.getchannel("A")))
    else:
        smooth = sheets
    out = Image.open(DATABASE).convert("RGBA")
    out.alpha_composite(smooth)
    return crop(out)


def render(size, strength=1.0):
    big = simplified(size, strength).resize((size * 32, size * 32), Image.LANCZOS)
    return downscale(big, size, sharpen=0.3)


if __name__ == "__main__":
    out = sys.argv[1]
    strength = float(sys.argv[2]) if len(sys.argv) > 2 else 1.0
    for size in map(int, sys.argv[3:] or ["16", "22", "24", "32"]):
        render(size, strength).save(out.replace(".png", f"-{size}.png"))
