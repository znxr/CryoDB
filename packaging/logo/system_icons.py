import io
import os
import struct
import sys

from PIL import Image

from small_master import crop, downscale

TILE = "packaging/macos/Cryo-legacy.png"
HICOLOR = (16, 24, 32, 48, 64, 128, 256, 512)
ICO = (16, 20, 24, 30, 32, 36, 40, 48, 60, 64, 72, 80, 96, 128, 256)
FAVICON = (16, 32, 48)


def tile(size, art):
    factor = max(2, min(16, 2048 // size))
    master = art.resize((size * factor, size * factor), Image.LANCZOS)
    return downscale(master, size, sharpen=0.25 if size <= 48 else 0.15)


def write_ico(path, images):
    entries = []
    for image in images:
        data = io.BytesIO()
        image.save(data, "PNG", optimize=True)
        entries.append((image.width, data.getvalue()))
    offset = 6 + 16 * len(entries)
    out = bytearray(struct.pack("<HHH", 0, 1, len(entries)))
    for size, data in entries:
        side = 0 if size >= 256 else size
        out += struct.pack("<BBBBHHII", side, side, 0, 0, 1, 32, len(data), offset)
        offset += len(data)
    for _, data in entries:
        out += data
    with open(path, "wb") as f:
        f.write(out)


def main(web_dir=None):
    art = crop(Image.open(TILE).convert("RGBA"))
    for size in HICOLOR:
        tile(size, art).save(f"assets/linux/hicolor/{size}x{size}/apps/dev.cryo.Cryo.png", optimize=True)
    tile(256, art).save("assets/linux/dev.cryo.Cryo.png", optimize=True)
    write_ico("assets/windows/cryo.ico", [tile(size, art) for size in ICO])
    if web_dir:
        write_ico(os.path.join(web_dir, "favicon.ico"), [tile(size, art) for size in FAVICON])
        tile(32, art).save(os.path.join(web_dir, "favicon-32.png"), optimize=True)


if __name__ == "__main__":
    main(sys.argv[1] if len(sys.argv) > 1 else None)
