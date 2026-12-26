"""Say whether an X screen dump (xwd -root) shows something drawn, not an empty screen.
usage: check-window.py DUMP.xwd   exit 0 if drawn, 1 if not, 2 if it cannot be read.
Standard library only. Drawn: many distinct colours and no one colour over 90% of the pixels."""
import struct, sys
from collections import Counter

def main(path):
    d = open(path, "rb").read()
    if len(d) < 100:
        return 2
    h = struct.unpack(">25I", d[:100])
    size, width, height, order, bpp, bpl, ncolors = h[0], h[4], h[5], h[7], h[11], h[12], h[19]
    masks = h[14:17]
    if bpp != 32 or not all(masks):
        print("unsupported dump: %d bpp" % bpp); return 2
    start = size + ncolors * 12
    end = "<" if order == 0 else ">"
    count = Counter()
    for y in range(0, height, 2):  # every other row is plenty
        row = d[start + y * bpl : start + y * bpl + width * 4]
        count.update(struct.unpack(end + "%dI" % (len(row) // 4), row))
    total = sum(count.values())
    top = count.most_common(1)[0][1] / total if total else 1.0
    print("%dx%d: %d colours, the most common holds %.0f%%" % (width, height, len(count), top * 100))
    return 0 if len(count) >= 64 and top < 0.9 else 1

sys.exit(main(sys.argv[1]))
