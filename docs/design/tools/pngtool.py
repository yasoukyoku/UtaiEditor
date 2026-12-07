"""Small PNG helper without third-party modules.

  python pngtool.py size <file.png> [...]            print pixel sizes
  python pngtool.py crop <in.png> <out.png> x y w h [scale]
                                                      cut a region, optional integer upscale
"""
import struct
import sys
import zlib

sys.stdout.reconfigure(encoding="utf-8", errors="replace")


def read_png(path):
    with open(path, "rb") as fh:
        data = fh.read()
    assert data[:8] == b"\x89PNG\r\n\x1a\n", "not a PNG"
    pos, chunks = 8, []
    while pos < len(data):
        length, kind = struct.unpack(">I4s", data[pos:pos + 8])
        chunks.append((kind, data[pos + 8:pos + 8 + length]))
        pos += 12 + length
    ihdr = next(c for k, c in chunks if k == b"IHDR")
    width, height, depth, ctype, _, _, interlace = struct.unpack(">IIBBBBB", ihdr)
    return width, height, depth, ctype, interlace, chunks


def decode(path):
    width, height, depth, ctype, interlace, chunks = read_png(path)
    assert depth == 8 and interlace == 0 and ctype in (2, 6), "unsupported PNG variant"
    bpp = 3 if ctype == 2 else 4
    raw = zlib.decompress(b"".join(c for k, c in chunks if k == b"IDAT"))
    stride = width * bpp
    rows, prev = [], bytearray(stride)
    pos = 0
    for _ in range(height):
        f = raw[pos]
        line = bytearray(raw[pos + 1:pos + 1 + stride])
        pos += 1 + stride
        if f == 1:
            for i in range(bpp, stride):
                line[i] = (line[i] + line[i - bpp]) & 255
        elif f == 2:
            for i in range(stride):
                line[i] = (line[i] + prev[i]) & 255
        elif f == 3:
            for i in range(stride):
                left = line[i - bpp] if i >= bpp else 0
                line[i] = (line[i] + ((left + prev[i]) >> 1)) & 255
        elif f == 4:
            for i in range(stride):
                a = line[i - bpp] if i >= bpp else 0
                b = prev[i]
                c = prev[i - bpp] if i >= bpp else 0
                p = a + b - c
                pa, pb, pc = abs(p - a), abs(p - b), abs(p - c)
                pred = a if (pa <= pb and pa <= pc) else (b if pb <= pc else c)
                line[i] = (line[i] + pred) & 255
        rows.append(line)
        prev = line
    return width, height, bpp, rows


def encode(path, width, height, bpp, rows):
    def chunk(kind, payload):
        return struct.pack(">I", len(payload)) + kind + payload + struct.pack(">I", zlib.crc32(kind + payload) & 0xFFFFFFFF)
    raw = b"".join(b"\x00" + bytes(r) for r in rows)
    ihdr = struct.pack(">IIBBBBB", width, height, 8, 2 if bpp == 3 else 6, 0, 0, 0)
    with open(path, "wb") as fh:
        fh.write(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", ihdr) + chunk(b"IDAT", zlib.compress(raw, 6)) + chunk(b"IEND", b""))


def crop(src, dst, x, y, w, h, scale=1):
    width, height, bpp, rows = decode(src)
    x, y = max(0, x), max(0, y)
    w, h = min(w, width - x), min(h, height - y)
    out = []
    for r in rows[y:y + h]:
        seg = r[x * bpp:(x + w) * bpp]
        if scale > 1:
            big = bytearray()
            for i in range(0, len(seg), bpp):
                big += seg[i:i + bpp] * scale
            seg = big
        for _ in range(scale):
            out.append(seg)
    encode(dst, w * scale, h * scale, bpp, out)
    print("wrote %s %dx%d" % (dst, w * scale, h * scale))


def main(argv):
    if argv and argv[0] == "size":
        for path in argv[1:]:
            w, h = read_png(path)[:2]
            print("%dx%d %s" % (w, h, path.replace("\\", "/").rsplit("/", 1)[-1]))
        return 0
    if argv and argv[0] == "crop":
        src, dst = argv[1], argv[2]
        x, y, w, h = (int(v) for v in argv[3:7])
        scale = int(argv[7]) if len(argv) > 7 else 1
        crop(src, dst, x, y, w, h, scale)
        return 0
    print(__doc__)
    return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
