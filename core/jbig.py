"""Unpacks the pen's pictures, which are JBIG (ITU-T T.82): one layer, one black and white plane."""

from __future__ import annotations

# T.82 table 24: for each state the size of the less likely symbol's share,
# the next state after a more likely and a less likely symbol. A negative one
# also swaps which symbol is the likely one.
_SHARE = [int(h, 16) for h in """
5a1d 2586 1114 080b 03d8 01da 00e5 006f 0036 001a 000d 0006 0003 0001 5a7f 3f25 2cf2 207c 17b9 1182 0cef 09a1 072f
055c 0406 0303 0240 01b1 0144 00f5 00b7 008a 0068 004e 003b 002c 5ae1 484c 3a0d 2ef1 261f 1f33 19a8 1518 1177 0e74
0bfb 09f8 0861 0706 05cd 04de 040f 0363 02d4 025c 01f8 01a4 0160 0125 00f6 00cb 00ab 008f 5b12 4d04 412c 37d8 2fe8
293c 2379 1edf 1aa9 174e 1424 119c 0f6b 0d51 0bb6 0a40 5832 4d1c 438e 3bdd 34ee 2eae 299a 2516 5570 4ca9 44d9 3e22
3824 32b4 2e17 56a8 4f46 47e5 41cf 3c3d 375e 5231 4c0f 4639 415e 5627 50e7 4b85 5597 504f 5a10 5522 59eb""".split()]
_LIKELY = [int(n) for n in """
1 2 3 4 5 6 7 8 9 10 11 12 13 13 15 16 17 18 19 20 21 22 23 24 25 26 27 28 29 30 31 32 33 34 35 9 37 38 39 40 41 42
43 44 45 46 47 48 49 50 51 52 53 54 55 56 57 58 59 60 61 62 63 32 65 66 67 68 69 70 71 72 73 74 75 76 77 78 79 48 81
82 83 84 85 86 87 71 89 90 91 92 93 94 86 96 97 98 99 100 93 102 103 104 99 106 107 103 109 107 111 109 111""".split()]
_UNLIKELY = [int(n) for n in """
-1 14 16 18 20 23 25 28 30 33 35 9 10 12 -15 36 38 39 40 42 43 45 46 48 49 51 52 54 56 57 59 60 62 63 32 33 -37 64 65
67 68 69 70 72 73 74 75 77 78 79 48 50 50 51 52 53 54 55 56 57 58 59 61 61 -65 80 81 82 83 84 86 87 87 72 72 74 74 75
77 77 -80 88 89 90 91 92 93 86 -88 95 96 97 99 99 93 -95 101 102 103 104 99 105 106 107 103 -105 108 109 110 111 -110
112 -112""".split()]

_SAME_AS_ABOVE = 0x0E5      # the context that says whether a row repeats the one above


class _Reader:
    """The arithmetic decoder for one stripe."""

    def __init__(self, data: bytes, state: list[int], likely: list[int]):
        self.data, self.state, self.likely = data, state, likely
        self.at = 3
        head = data[:3].ljust(3, b"\0")
        self.code = head[0] << 16 | head[1] << 8 | head[2]      # 16 bits in use, 8 waiting
        self.waiting = 8
        self.range = 0x10000

    def bit(self, context: int) -> int:
        s = self.state[context]
        share, likely = _SHARE[s], self.likely[context]
        self.range -= share
        top = self.code >> 8
        if top < self.range:
            if self.range >= 0x8000:
                return likely
            lucky = self.range >= share
        else:
            self.code -= self.range << 8
            lucky = self.range < share
            self.range = share
        if lucky:
            self.state[context] = _LIKELY[s]
            out = likely
        else:
            out = 1 - likely
            n = _UNLIKELY[s]
            if n < 0:
                self.likely[context] = out
            self.state[context] = abs(n)
        while self.range < 0x8000:
            self.range <<= 1
            self.code <<= 1
            self.waiting -= 1
            if not self.waiting:
                self.code |= self.data[self.at] if self.at < len(self.data) else 0
                self.at += 1
                self.waiting = 8
        return out


def unpack(data: bytes) -> list[bytearray]:
    """The picture's rows, a byte for each dot: 1 is black."""
    if len(data) < 20 or data[0] or data[1] or data[2] != 1:
        raise ValueError("not a picture this can read")
    width, height, stripe = (int.from_bytes(data[i:i + 4], "big") for i in (4, 8, 12))
    options = data[19]
    if not 0 < width <= 4096 or not stripe or options & 0x40:
        raise ValueError("not a picture this can read")
    repeats = options & 0x08
    state, likely = [0] * 1024, [0] * 1024
    blank = bytearray(width + 4)            # two dots of margin on both sides
    rows = [blank, blank]
    same, reach = 0, 0
    at, moves = 20, []
    while at < len(data) and len(rows) - 2 < height:
        # A stripe's data runs up to the next marker. FF 00 stands for a plain FF.
        end = at
        while True:
            end = data.find(b"\xff", end)
            if end < 0 or end + 1 >= len(data):
                end = len(data)
                break
            if data[end + 1]:
                break
            end += 2
        kind = data[end + 1] if end + 1 < len(data) else 2
        if end == at and kind == 5:         # the real height, known only once the scan is over
            height = min(height, int.from_bytes(data[at + 2:at + 6], "big"))
            at += 6
            continue
        if end == at and kind == 6:         # the movable context dot moves
            moves.append((int.from_bytes(data[at + 2:at + 6], "big"), data[at + 6], data[at + 7]))
            at += 8
            continue
        if end == at and kind == 7:         # a comment
            at += 6 + int.from_bytes(data[at + 2:at + 6], "big")
            continue
        if kind not in (2, 3):
            break
        # The height can follow the last stripe.
        if data[end + 2:end + 4] == b"\xff\x05":
            height = min(height, int.from_bytes(data[end + 4:end + 8], "big"))
        reader = _Reader(data[at:end].replace(b"\xff\x00", b"\xff"), state, likely)
        for n in range(min(stripe, height - (len(rows) - 2))):
            for line, tx, ty in moves:
                if line == n:
                    if ty:
                        raise ValueError("not a picture this can read")
                    reach = tx
            if repeats:
                same ^= 1 - reader.bit(_SAME_AS_ABOVE)
                if same:
                    rows.append(rows[-1])
                    continue
            rows.append(_row(reader, width, rows[-1], rows[-2], reach))
        moves = []
        at = end + 2
        if kind == 3:                       # start afresh: pens don't
            raise ValueError("not a picture this can read")
    return [r[2:-2] for r in rows[2:]]


def _row(reader: _Reader, width: int, above: bytearray, second: bytearray, reach: int) -> bytearray:
    row = bytearray(width + 4)
    bit = reader.bit
    a = above[2] << 1 | above[3]            # the row above, up to one dot to the right
    b = second[2]                           # the one above that, up to this dot
    c = 0
    for x in range(2, width + 2):
        a = (a << 1 | above[x + 2]) & 31
        b = (b << 1 | second[x + 1]) & 7
        if reach:
            context = b << 7 | (a & 30) << 2 | (row[x - reach] if x - reach >= 2 else 0) << 2 | c
        else:
            context = b << 7 | a << 2 | c
        dot = bit(context)
        row[x] = dot
        c = (c << 1 | dot) & 3
    return row
