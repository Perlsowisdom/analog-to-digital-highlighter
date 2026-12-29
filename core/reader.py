"""Turns one pen scan into words, on this device."""

from __future__ import annotations

import math
import threading

import numpy as np

import jbig

GOOD_ENOUGH = 0.55
CLEAR = 1.90        # sure of the place in the open book too
HEIGHT = 48         # of the lines the recognition was taught with
_model = None
_usual: dict[str, int] = {}     # how the pen was last held, for each hand
_lock = threading.Lock()
_ready = threading.Event()


class Unreadable(Exception):
    pass


def use(model) -> None:
    """model: letters, its alphabet with an empty first entry, and run(picture), which gives the likeliest
    letter and how sure it is at each step along the line."""
    global _model
    _model = model
    _ready.set()


def picture(data: bytes) -> np.ndarray:
    """What the pen saw, as it sent it: a row for each moment, 128 dots wide. 1 is ink."""
    start = data.rfind(b"\xff\xff\xff\x04\x00")
    if start < 0:
        raise Unreadable("This pen is an older kind, whose pictures this can't read yet.")
    end = data.find(b"\xff\xff\xff\x04\x07", start)
    body = data[start + 9:end if end > 0 else len(data)]        # four more bytes come before the picture
    try:
        rows = jbig.unpack(body)
    except (ValueError, IndexError) as e:
        raise Unreadable("That scan didn't arrive whole. Scan it again.") from e
    if len(rows) < 100:
        raise Unreadable("That scan was too short. Scan it again.")
    return np.array(rows, np.uint8)


def turned(rows: np.ndarray, hand: str) -> list[np.ndarray]:
    """The picture the right way round. A left hand goes from the end of the line to its start, so
    time runs backwards. The pen can also be held either way up, which only the letters can tell."""
    left = [np.rot90(rows, -1), rows[::-1, ::-1].T]
    right = [rows.T, np.rot90(rows, 1)]
    return {"left": left, "right": right}.get(hand, left + right)


def level(image: np.ndarray) -> np.ndarray:
    """Takes out the drift of the hand up or down, by the slant that makes the lines of text sharpest."""
    height, width = image.shape
    along = np.arange(width)
    best, sharpest = image, -1.0
    for drift in range(-24, 25, 4):
        moved = image
        if drift:
            down = np.arange(height)[:, None] - np.rint(drift * (along / width - 0.5)).astype(int)[None, :]
            inside = (down >= 0) & (down < height)
            moved = np.where(inside, image[np.clip(down, 0, height - 1), along], 0).astype(np.uint8)
        sharp = float(np.square(np.diff(moved.sum(1).astype(np.float32))).sum())
        if sharp > sharpest * 1.02:
            best, sharpest = moved, sharp
    return best


def shapes(image: np.ndarray):
    """The separate patches of ink: a picture of their numbers from 1, and for each number
    its top row, height, area and middle row. Number 0 is the paper."""
    padded = np.zeros((image.shape[0], image.shape[1] + 2), np.int8)
    padded[:, 1:-1] = image
    edges = np.diff(padded, axis=1)
    rows, starts = np.nonzero(edges == 1)
    ends = np.nonzero(edges == -1)[1]
    parent = list(range(len(rows)))

    def root(i):
        while parent[i] != i:
            parent[i] = parent[parent[i]]
            i = parent[i]
        return i

    firsts = np.searchsorted(rows, np.arange(image.shape[0] + 1)).tolist()
    s, e = starts.tolist(), ends.tolist()
    for row in range(1, image.shape[0]):
        i, j = firsts[row - 1], firsts[row]
        i_end, j_end = j, firsts[row + 1]
        while i < i_end and j < j_end:
            if s[i] <= e[j] and s[j] <= e[i]:       # they touch, corners included
                parent[root(i)] = root(j)
            if e[i] < e[j]:
                i += 1
            else:
                j += 1
    numbers: dict[int, int] = {}
    parts = np.zeros(image.shape, np.int32)
    which = [numbers.setdefault(root(i), len(numbers) + 1) for i in range(len(rows))]
    top, bottom = [0] * (len(numbers) + 1), [0] * (len(numbers) + 1)
    area, weight = [0] * (len(numbers) + 1), [0] * (len(numbers) + 1)
    for row, a, b, k in zip(rows.tolist(), s, e, which):
        parts[row, a:b] = k
        if not area[k]:
            top[k] = row
        bottom[k] = row
        area[k] += b - a
        weight[k] += (b - a) * row
    return parts, [(top[k], bottom[k] - top[k] + 1, area[k], weight[k] / area[k] if area[k] else 0)
                   for k in range(len(top))]


def main_line(image: np.ndarray) -> np.ndarray:
    """Only the scanned line, without the parts of the lines above and below that the pen also sees."""
    height = image.shape[0]
    parts, found = shapes(image)
    big = np.array([area >= 12 for _, _, area, _ in found])
    image = np.where(big[parts], image, 0).astype(np.uint8)
    if not image.any():
        return image
    ink = np.convolve(image.sum(1), np.ones(3) / 3, "same")
    rows = np.flatnonzero(ink > 0.22 * ink.max())
    bands = [(r[0], r[-1]) for r in np.split(rows, np.flatnonzero(np.diff(rows) > 2) + 1)]

    def merit(band):
        top, bottom = band
        cut_off = top <= 2 or bottom >= height - 3
        away = abs((top + bottom) / 2 - height / 2) / height
        return ink[top:bottom + 1].sum() * (1 - away) ** 2 * (0.4 if cut_off and bottom - top < height * 0.5 else 1)

    top, bottom = max(bands, key=merit)
    reach = (bottom - top) * 0.45       # room for tall letters, tails, dots and quotation marks

    def belongs(first, tall, area, middle):
        return (area >= 12 and top - reach <= middle <= bottom + reach
                and first < bottom and first + tall > top - reach
                and (top - 2 <= middle <= bottom + 2 or tall < (bottom - top) * 0.6)
                and not ((first == 0 or first + tall == height) and tall < height * 0.45))

    keep = np.array([k > 0 and belongs(*shape) for k, shape in enumerate(found)])
    return np.where(keep[parts], image, 0).astype(np.uint8)


def tidy(image: np.ndarray) -> list[np.ndarray]:
    """The line with ink as 0 and paper as 1: on its own, and as it was in case too much was taken away."""
    inked = np.flatnonzero(image.mean(0) > 0.01)
    if not len(inked):
        raise Unreadable("That scan was blank. Press the tip down while you move.")
    image = np.ascontiguousarray(image[:, inked[0]:inked[-1] + 1])
    if image.mean() > 0.5:                                      # light words on a dark ground
        image = 1 - image
    image = level(image)
    out = []
    for version in (main_line(image), image):
        rows = np.flatnonzero(version.any(1))
        if not len(rows):
            continue
        line = version[max(0, rows[0] - 6):rows[-1] + 7]
        out.append(1 - np.pad(line, ((6, 6), (20, 20))).astype(np.float32))
    return out


def shrink(image: np.ndarray, size: int) -> np.ndarray:
    """Resizes the rows to a number of rows, each new one the average of what it covers."""
    total = np.vstack([np.zeros((1, image.shape[1])), np.cumsum(image, axis=0, dtype=np.float64)])
    at = np.linspace(0, image.shape[0], size + 1)
    low = np.minimum(at.astype(int), image.shape[0] - 1)
    sums = total[low] + (at - low)[:, None] * (total[low + 1] - total[low])
    return np.diff(sums, axis=0) / (image.shape[0] / size)


def recognise(line: np.ndarray, width: float) -> tuple[str, float]:
    height, length = line.shape
    size = max(8, math.ceil(HEIGHT * length * width / height))
    small = shrink(shrink(line, HEIGHT).T, size).T * 2 - 1
    # Short lines are filled up with grey, which is what the recognition is used to.
    filled = np.zeros((HEIGHT, max(size, 320)), np.float32)
    filled[:, :size] = small
    with _lock:
        best, sure = _model.run(np.broadcast_to(filled, (1, 3, *filled.shape)).copy())
    take = np.ones(len(best), bool)
    take[1:] = best[1:] != best[:-1]        # a letter spread over several steps counts once
    take &= best != 0
    if not take.any():
        return "", 0.0
    return "".join(_model.letters[i] for i in best[take]).strip(), float(sure[take].mean())


class Lazy:
    """The tidied versions of a picture, made when they are needed."""
    def __init__(self, image: np.ndarray):
        self.image, self.made = image, None

    def __iter__(self):
        self.made = self.made or tidy(self.image)
        return iter(self.made)

    def __getitem__(self, n: int) -> np.ndarray:
        return list(self)[n]


def words(data: bytes, hand: str = "auto", fits=None) -> tuple[str, float]:
    """The text of a scan and how sure it is.

    hand: left, right or auto. fits: how well a text fits the open book, from 0 to 1; it settles
    which reading to take.
    """
    ways = [Lazy(image) for image in turned(picture(data), hand)]
    if not _ready.wait(60):
        raise Unreadable("The text recognition didn't start. Close the app and open it again.")
    readings: dict[str, float] = {}

    def read(line, width) -> float:
        """How good a reading is. Above CLEAR, no other can be better in a way that matters."""
        text, sure = recognise(line, width)
        if text:
            readings[text] = max(sure, readings.get(text, 0))
        fit = fits(text) if fits and len(text) >= 12 else 0
        return sure if not fit else 1 + fit

    # The way the pen was held last time comes first, and mostly settles it.
    first: dict[int, float] = {}
    for i in sorted(range(len(ways)), key=lambda i: i != _usual.get(hand)):
        first[i] = read(ways[i][0], 0.5)
        if first[i] > 1.6:
            for width in (0.75, 0.35):
                if first[i] <= CLEAR:
                    first[i] = max(first[i], read(ways[i][0], width))
        if first[i] > CLEAR:
            _usual[hand] = i
            return best(readings, fits)
    for i, lines in enumerate(ways):
        first[i] = max(first[i], read(lines[0], 0.3), read(lines[0], 0.75))
    way = max(first, key=first.__getitem__)
    lines = ways[way]
    if first[way] <= CLEAR:
        # A slow hand stretches the letters, so a few widths are tried.
        for line, widths in zip(lines, ((0.4, 0.25, 1.0), (0.35, 0.6))):
            if any(read(line, width) > CLEAR for width in widths):
                break
    if not readings or max(readings.values()) < GOOD_ENOUGH:
        raise Unreadable("Couldn't read that scan. Try again, a little slower and along the middle of the line.")
    return best(readings, fits)


def best(readings: dict[str, float], fits) -> tuple[str, float]:
    longest = max(map(len, readings))
    text = max(readings, key=lambda t: readings[t] + (2 * fits(t) * min(1, len(t) / (0.8 * longest)) if fits else 0))
    return text, readings[text]
