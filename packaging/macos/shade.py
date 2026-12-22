import sys

data = open(sys.argv[1], "rb").read()
offset = int.from_bytes(data[10:14], "little")
width = int.from_bytes(data[18:22], "little", signed=True)
height = abs(int.from_bytes(data[22:26], "little", signed=True))
step = int.from_bytes(data[28:30], "little") // 8
row = (width * step + 3) // 4 * 4
pixels = [
    data[offset + y * row + x * step : offset + y * row + x * step + 3]
    for y in range(height)
    for x in range(width)
]
print(sum(sum(p) for p in pixels) // (3 * len(pixels)))
