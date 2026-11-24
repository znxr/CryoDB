import sys

import numpy as np
from PIL import Image, ImageFilter

SHEETS = "packaging/macos/Cryo.icon/Assets/sheets.png"
DATABASE = "packaging/macos/Cryo.icon/Assets/database.png"


def to_linear(c):
    c = c / 255.0
    return np.where(c <= 0.04045, c / 12.92, ((c + 0.055) / 1.055) ** 2.4)


def to_srgb(c):
    c = np.clip(c, 0, 1)
    return np.where(c <= 0.0031308, c * 12.92, 1.055 * c ** (1 / 2.4) - 0.055) * 255


def downscale(img, size, sharpen=0.0):
    a = np.array(img.convert("RGBA")).astype(float)
    alpha = a[..., 3:4] / 255.0
    premul = np.concatenate([to_linear(a[..., :3]) * alpha, alpha], axis=2)
    h = img.height
    step = h // size
    if step * size != h:
        raise ValueError("size must divide the master")
    small = premul.reshape(size, step, size, step, 4).mean(axis=(1, 3))
    out_alpha = small[..., 3:4]
    rgb = np.divide(small[..., :3], out_alpha, out=np.zeros_like(small[..., :3]), where=out_alpha > 0)
    out = np.concatenate([to_srgb(rgb), out_alpha * 255], axis=2).astype(np.uint8)
    result = Image.fromarray(out, "RGBA")
    if sharpen:
        result = result.filter(ImageFilter.UnsharpMask(radius=0.6, percent=int(sharpen * 100), threshold=0))
    return result


def tuned(crease=0.62, flatten=0.5):
    sheets = np.array(Image.open(SHEETS).convert("RGBA")).astype(float)
    lum = 0.299 * sheets[..., 0] + 0.587 * sheets[..., 1] + 0.114 * sheets[..., 2]
    dark = (lum < 175) & (sheets[..., 3] > 128)
    grow = np.array(Image.fromarray((dark * 255).astype(np.uint8)).filter(ImageFilter.MaxFilter(9))) > 0
    base = np.array([238, 236, 246], float)
    rgb = sheets[..., :3]
    rgb = rgb * (1 - flatten) + base * flatten
    shadow = np.array([112, 104, 140], float)
    rgb[grow & (sheets[..., 3] > 0)] = rgb[grow & (sheets[..., 3] > 0)] * (1 - crease) + shadow * crease
    sheets[..., :3] = rgb
    out = Image.open(DATABASE).convert("RGBA")
    out.alpha_composite(Image.fromarray(sheets.astype(np.uint8), "RGBA"))
    return out


def crop(img):
    x0, y0, x1, y1 = img.getbbox()
    side = max(x1 - x0, y1 - y0)
    pad = side // 40
    side += 2 * pad
    cx, cy = (x0 + x1) // 2, (y0 + y1) // 2
    return img.crop((cx - side // 2, cy - side // 2, cx - side // 2 + side, cy - side // 2 + side))


if __name__ == "__main__":
    which, size, out = sys.argv[1], int(sys.argv[2]), sys.argv[3]
    if which == "original":
        src = Image.open(DATABASE).convert("RGBA")
        src.alpha_composite(Image.open(SHEETS).convert("RGBA"))
    else:
        src = tuned()
    src = crop(src)
    master = src.resize((size * 32, size * 32), Image.LANCZOS)
    downscale(master, size, sharpen=0.35 if size <= 32 else 0.2).save(out)
