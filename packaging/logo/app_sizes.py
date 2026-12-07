import os
import sys

from PIL import Image

from small_icon import original, simplified
from small_master import downscale

SIZES = (22, 36, 56, 60, 64, 72, 84)


def main(out_dir):
    for light, folder in ((False, out_dir), (True, os.path.join(out_dir, "light"))):
        os.makedirs(folder, exist_ok=True)
        full = original(light)
        for size in SIZES:
            pixels = size * 2
            art = simplified(size, light=light) if size <= 36 else full
            master = art.resize((pixels * 16, pixels * 16), Image.LANCZOS)
            downscale(master, pixels, sharpen=0.2).save(f"{folder}/{size}.png", optimize=True)


if __name__ == "__main__":
    main(sys.argv[1])
