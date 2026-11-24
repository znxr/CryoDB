import sys

from PIL import Image

from small_icon import simplified
from small_master import DATABASE, SHEETS, crop, downscale

SIZES = (22, 36, 56, 60, 64, 72, 84)


def main(out_dir):
    src = Image.open(DATABASE).convert("RGBA")
    src.alpha_composite(Image.open(SHEETS).convert("RGBA"))
    src = crop(src)
    for size in SIZES:
        pixels = size * 2
        art = simplified(size) if size <= 36 else src
        master = art.resize((pixels * 16, pixels * 16), Image.LANCZOS)
        downscale(master, pixels, sharpen=0.2).save(f"{out_dir}/{size}.png", optimize=True)


if __name__ == "__main__":
    main(sys.argv[1])
