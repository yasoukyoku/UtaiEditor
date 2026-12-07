"""Read what the type checks need from a TrueType or OpenType font file, without third-party modules.

Tables read: head (units per em), hhea (ascent, descent, line gap) and hmtx (advance widths), cmap (formats 4 and
12), name (family, style, version, copyright, licence, licence address), OS/2 (weight class, cap height, x-height,
whether the typographic line metrics are to be used), post (fixed pitch) and the feature tags of GSUB. Outlines are not read. A font file is data: nothing in it is executed.

  python fontinfo.py <font file> [...]     print a summary of each file
"""
import hashlib
import struct
import sys

sys.stdout.reconfigure(encoding="utf-8", errors="replace")

NAME_IDS = {0: "copyright", 1: "family", 2: "style", 4: "full", 5: "version", 13: "licence", 14: "licenceUrl", 16: "typoFamily", 17: "typoStyle"}


class Font:
    def __init__(self, path):
        self.path = str(path)
        with open(path, "rb") as fh:
            self.data = fh.read()
        self.sha256 = hashlib.sha256(self.data).hexdigest()
        self.size = len(self.data)
        tag = self.data[:4]
        if tag not in (b"\x00\x01\x00\x00", b"OTTO", b"true"):
            raise ValueError("not a single TrueType or OpenType font: " + self.path)
        self.flavour = "OpenType (CFF)" if tag == b"OTTO" else "TrueType"
        count = struct.unpack(">H", self.data[4:6])[0]
        self.tables = {}
        for i in range(count):
            t, _, offset, length = struct.unpack(">4sIII", self.data[12 + 16 * i:28 + 16 * i])
            self.tables[t.decode("latin-1")] = (offset, length)
        self.units = struct.unpack(">H", self._table("head")[18:20])[0]
        self.names = self._names()
        self.cmap = self._cmap()
        self.advances = self._advances()
        os2 = self._table("OS/2")
        self.weight = struct.unpack(">H", os2[4:6])[0] if os2 else None
        version = struct.unpack(">H", os2[0:2])[0] if os2 else 0
        self.x_height, self.cap_height = (struct.unpack(">hh", os2[86:90]) if os2 and version >= 2 and len(os2) >= 90 else (None, None))
        hhea = self._table("hhea")
        self.ascent, self.descent, self.line_gap = struct.unpack(">hhh", hhea[4:10])
        if os2 and len(os2) >= 78 and struct.unpack(">H", os2[62:64])[0] & 0x80:
            # USE_TYPO_METRICS: a renderer takes the typographic ascender, descender and line gap of OS/2
            self.ascent, self.descent, self.line_gap = struct.unpack(">hhh", os2[68:74])
        post = self._table("post")
        self.fixed_pitch = bool(struct.unpack(">I", post[12:16])[0]) if post else False
        self.features = self._features()

    def _table(self, tag):
        if tag not in self.tables:
            return b""
        offset, length = self.tables[tag]
        return self.data[offset:offset + length]

    def _names(self):
        t = self._table("name")
        if not t:
            return {}
        _, count, strings = struct.unpack(">HHH", t[:6])
        out = {}
        for i in range(count):
            platform, encoding, language, name_id, length, offset = struct.unpack(">6H", t[6 + 12 * i:18 + 12 * i])
            if name_id not in NAME_IDS:
                continue
            raw = t[strings + offset:strings + offset + length]
            if platform == 3 or platform == 0:
                text = raw.decode("utf-16-be", errors="replace")
            elif platform == 1 and encoding == 0:
                text = raw.decode("mac-roman", errors="replace")
            else:
                continue
            key = NAME_IDS[name_id]
            # the Windows English name wins over the others
            if key not in out or (platform == 3 and language == 0x409):
                out[key] = text
        return out

    def _cmap(self):
        t = self._table("cmap")
        count = struct.unpack(">H", t[2:4])[0]
        best = None
        for i in range(count):
            platform, encoding, offset = struct.unpack(">HHI", t[4 + 8 * i:12 + 8 * i])
            fmt = struct.unpack(">H", t[offset:offset + 2])[0]
            rank = {(3, 10, 12): 4, (0, 4, 12): 4, (0, 6, 12): 4, (3, 1, 4): 3, (0, 3, 4): 3}.get((platform, encoding, fmt), 0)
            if fmt in (4, 12) and (best is None or rank > best[0]):
                best = (rank, fmt, offset)
        if best is None:
            raise ValueError("no cmap subtable of format 4 or 12: " + self.path)
        _, fmt, o = best
        out = {}
        if fmt == 12:
            groups = struct.unpack(">I", t[o + 12:o + 16])[0]
            for g in range(groups):
                start, end, glyph = struct.unpack(">III", t[o + 16 + 12 * g:o + 28 + 12 * g])
                for code in range(start, end + 1):
                    out[code] = glyph + code - start
            return out
        seg = struct.unpack(">H", t[o + 6:o + 8])[0] // 2
        ends = struct.unpack(">%dH" % seg, t[o + 14:o + 14 + 2 * seg])
        p = o + 16 + 2 * seg
        starts = struct.unpack(">%dH" % seg, t[p:p + 2 * seg])
        deltas = struct.unpack(">%dh" % seg, t[p + 2 * seg:p + 4 * seg])
        range_at = p + 4 * seg
        ranges = struct.unpack(">%dH" % seg, t[range_at:range_at + 2 * seg])
        for i in range(seg):
            for code in range(starts[i], ends[i] + 1):
                if code == 0xFFFF:
                    continue
                if ranges[i] == 0:
                    glyph = (code + deltas[i]) & 0xFFFF
                else:
                    at = range_at + 2 * i + ranges[i] + 2 * (code - starts[i])
                    glyph = struct.unpack(">H", t[at:at + 2])[0]
                    if glyph:
                        glyph = (glyph + deltas[i]) & 0xFFFF
                if glyph:
                    out[code] = glyph
        return out

    def _advances(self):
        hhea, hmtx = self._table("hhea"), self._table("hmtx")
        count = struct.unpack(">H", hhea[34:36])[0]
        return [struct.unpack(">H", hmtx[4 * i:4 * i + 2])[0] for i in range(count)]

    def _features(self):
        t = self._table("GSUB")
        if len(t) < 10:
            return []
        feature_list = struct.unpack(">H", t[6:8])[0]
        count = struct.unpack(">H", t[feature_list:feature_list + 2])[0]
        tags = set()
        for i in range(count):
            tags.add(t[feature_list + 2 + 6 * i:feature_list + 6 + 6 * i].decode("latin-1"))
        return sorted(tags)

    def has(self, char):
        return ord(char) in self.cmap

    def advance(self, char):
        """Advance width of a character in units of the em, or None when the font has no glyph for it."""
        glyph = self.cmap.get(ord(char))
        if glyph is None:
            return None
        return self.advances[min(glyph, len(self.advances) - 1)] / self.units

    def missing(self, text):
        return [c for c in dict.fromkeys(text) if not self.has(c)]

    def width(self, text, size):
        """Width of a text in px at a font size, from the advance widths alone (no kerning)."""
        return sum((self.advance(c) or 0) for c in text) * size


def summary(font):
    digits = [font.advance(c) for c in "0123456789"]
    lines = ["%s" % font.path.replace("\\", "/").rsplit("/", 1)[-1],
             "  %s, %d bytes, sha256 %s" % (font.flavour, font.size, font.sha256),
             "  family '%s', style '%s', weight class %s, %s" % (
                 font.names.get("typoFamily") or font.names.get("family"), font.names.get("typoStyle") or font.names.get("style"), font.weight, font.names.get("version")),
             "  units per em %d, cap height %s, x-height %s, ascent %s, descent %s, line gap %s, fixed pitch flag %s" % (
                 font.units, font.cap_height, font.x_height, font.ascent, font.descent, font.line_gap, font.fixed_pitch),
             "  digit advances (em): %s%s" % (" ".join("%.3f" % d if d is not None else "none" for d in digits),
                                             "  tabular by default" if None not in digits and len(set(digits)) == 1 else "  NOT equal by default"),
             "  GSUB features: %s" % (" ".join(font.features) or "none"),
             "  copyright: %s" % (font.names.get("copyright") or "").replace("\n", " ")[:200],
             "  licence: %s" % (font.names.get("licence") or "").replace("\n", " ")[:200],
             "  licence address: %s" % (font.names.get("licenceUrl") or "")]
    return "\n".join(lines)


def main(argv):
    if not argv:
        print(__doc__)
        return 2
    for path in argv:
        print(summary(Font(path)))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
