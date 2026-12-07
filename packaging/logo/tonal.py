import numpy as np
from PIL import Image

from small_master import SHEETS

STOPS = (
    (170.0, (0x84, 0x7F, 0x9E)),
    (228.0, (0xBE, 0xBB, 0xCE)),
    (250.0, (0xE4, 0xE2, 0xEC)),
)

STRONG = (
    (170.0, (0x74, 0x6E, 0x90)),
    (228.0, (0xB0, 0xAC, 0xC3)),
    (250.0, (0xD6, 0xD3, 0xE2)),
)


def tonal_sheets(sheets=None, stops=STOPS):
    sheets = sheets if sheets is not None else Image.open(SHEETS).convert("RGBA")
    a = np.array(sheets).astype(float)
    lum = 0.2126 * a[..., 0] + 0.7152 * a[..., 1] + 0.0722 * a[..., 2]
    xs = [s[0] for s in stops]
    for channel in range(3):
        a[..., channel] = np.interp(lum, xs, [s[1][channel] for s in stops])
    return Image.fromarray(a.astype(np.uint8), "RGBA")
