"""Finds scanned text in an EPUB or PDF and works out where to put the highlight.

A pen scan has misread letters, lost spaces and broken line-end hyphens. So
the book and the scan are both reduced to a stream of bare letters and digits,
the scan is lined up with that stream by edit distance, and the result is
mapped back to exact places in the book.
"""

from __future__ import annotations

import bisect
import html.entities
import io
import json
import math
import posixpath
import re
import threading
import unicodedata
import urllib.parse
import zipfile
from collections import Counter
from dataclasses import dataclass, field

import tree

GOOD = 0.84         # at or above: placed without asking
POSSIBLE = 0.66     # at or above: shown for a yes or no
MIN_LETTERS = 8
CHUNK_WORDS = 8

# Letters the pen's text recognition mixes up count as the same.
_ALIKE = str.maketrans({"1": "l", "i": "l", "0": "o", "5": "s"})
_folded: dict[str, str] = {}


def fold(ch: str) -> str:
    """The bare letters a character stands for: '' for spaces and punctuation."""
    out = _folded.get(ch)
    if out is None:
        out = "".join(c for c in unicodedata.normalize("NFKD", ch) if c.isalnum())
        out = out.lower().translate(_ALIKE)
        _folded[ch] = out
    return out


def fold_text(text: str) -> str:
    return "".join(map(fold, text))


def utf16(text: str) -> int:
    """Length as JavaScript counts it."""
    return len(text) + sum(1 for c in text if ord(c) > 0xFFFF)


@dataclass
class Section:
    """A chapter file of an EPUB, or a page of a PDF."""
    raw: str
    breaks: set[int] = field(default_factory=set)      # a new paragraph starts at these
    hidden: list[tuple[int, int]] = field(default_factory=list)
    title: str = ""
    size: int = 1
    data: object = None


@dataclass
class Span:
    section: int
    start: int          # in the section's raw text
    end: int
    score: float = 1.0


class Book:
    kind = ""

    def __init__(self, sections: list[Section]):
        self.sections = sections
        letters: list[str] = []
        where: list[int] = []
        self.first: list[int] = []        # each section's first position in the stream
        self.raw_first: list[int] = []
        total = 0
        for s in sections:
            self.first.append(len(letters))
            self.raw_first.append(total)
            hidden = iter(sorted(s.hidden))
            skip = next(hidden, None)
            for i, ch in enumerate(s.raw):
                while skip and i >= skip[1]:
                    skip = next(hidden, None)
                if skip and i >= skip[0]:
                    continue
                for f in fold(ch):
                    letters.append(f)
                    where.append(total + i)
            total += len(s.raw)
        self.letters = "".join(letters)
        self.where = where
        self.searched: dict[str, list] = {}      # the same lines are looked for again as more arrive

    # ---- places ----

    def section_of(self, pos: int) -> int:
        return bisect.bisect_right(self.first, pos) - 1

    def span(self, start: int, end: int, score: float) -> Span:
        """A stretch of the stream as a place in the book, on whole words."""
        a, b = self.section_of(start), self.section_of(end - 1)
        if a != b:      # runs over a chapter or page end: keep the longer part
            cut = max(range(a, b + 1), key=lambda s: min(end, self._last(s)) - max(start, self.first[s]))
            start, end = max(start, self.first[cut]), min(end, self._last(cut))
            a = cut
        raw, base = self.sections[a].raw, self.raw_first[a]
        lo, hi = self.where[start] - base, self.where[end - 1] - base + 1
        while lo > 0 and raw[lo - 1].isalnum() and lo not in self.sections[a].breaks:
            lo -= 1
        while hi < len(raw) and raw[hi].isalnum() and hi not in self.sections[a].breaks:
            hi += 1
        while hi < len(raw) and raw[hi] in ".,;:!?…”’\"')]»" and hi not in self.sections[a].breaks:
            hi += 1
        while lo > 0 and raw[lo - 1] in "“‘\"([«" and lo not in self.sections[a].breaks:
            lo -= 1
        return Span(a, lo, hi, round(score, 3))

    def _last(self, section: int) -> int:
        return self.first[section + 1] if section + 1 < len(self.first) else len(self.letters)

    def fraction(self, span: Span) -> float:
        whole = self.raw_first[-1] + len(self.sections[-1].raw)
        return (self.raw_first[span.section] + span.start) / max(whole, 1)

    def quote(self, span: Span) -> str:
        """The book's own words for a place."""
        s = self.sections[span.section]
        out = []
        for i in range(span.start, span.end):
            if i in s.breaks and i > span.start:
                out.append("\n")
            if not any(a <= i < b for a, b in s.hidden):
                out.append(s.raw[i])
        text = "".join(out).replace("\u00ad", "")
        if self.kind == "pdf":
            text = re.sub(r"(?<=\w)-\r?\n(?=[a-z])", "", text)
        return re.sub(r"\s+", " ", text).strip()

    def around(self, span: Span, size: int = 70) -> tuple[str, str]:
        raw = self.sections[span.section].raw
        tidy = lambda t: re.sub(r"\s+", " ", t)
        return tidy(raw[max(0, span.start - size):span.start]), tidy(raw[span.end:span.end + size])

    def label(self, span: Span) -> str:
        return self.sections[span.section].title or f"Section {span.section + 1}"

    # ---- finding ----

    def _seeds(self, q: str, k: int) -> list[int]:
        """Likely starts, by how many short runs of letters line up."""
        votes: Counter[int] = Counter()
        step = max(1, (len(q) - k) // 120)
        for i in range(0, len(q) - k + 1, step):
            gram, hits, at = q[i:i + k], [], self.letters.find(q[i:i + k])
            while at >= 0 and len(hits) < 150:
                hits.append(at)
                at = self.letters.find(gram, at + 1)
            for h in hits:
                votes[(h - i) >> 4] += 1
        scored = {b: votes[b] + votes[b + 1] for b in list(votes)}
        return [b << 4 for b, _ in sorted(scored.items(), key=lambda x: -x[1])[:12]]

    def candidates(self, text: str) -> list[tuple[float, int, int]]:
        """Best places for a scan as (score, start, end), best first."""
        q = fold_text(text)
        if q not in self.searched:
            if len(self.searched) > 2000:
                self.searched.clear()
            self.searched[q] = self._search(q)
        return list(self.searched[q])

    def _search(self, q: str) -> list[tuple[float, int, int]]:
        if len(q) < 4:
            return []
        found: list[tuple[float, int, int]] = []
        slack = 24 + len(q) // 8
        for k in (7, 5, 4):
            if len(q) < k:
                continue
            for at in self._seeds(q, k):
                lo = max(0, at - slack)
                hi = min(len(self.letters), at + 32 + len(q) + slack)
                dist, a, b = align(q, self.letters[lo:hi])
                if b > a:
                    found.append((1 - dist / len(q), lo + a, lo + b))
            if found and max(found)[0] >= GOOD:
                break
        found.sort(key=lambda c: -c[0])
        best: list[tuple[float, int, int]] = []
        for c in found:
            if all(c[1] >= o[2] or c[2] <= o[1] for o in best):
                best.append(c)
        return best

    def locate(self, quote: str, near: float | None = None) -> Span | None:
        """The place of a clean quote, from another copy of the same book."""
        q = fold_text(quote)
        if not q:
            return None
        hits, at = [], self.letters.find(q)
        while at >= 0 and len(hits) < 500:
            hits.append((1.0, at, at + len(q)))
            at = self.letters.find(q, at + 1)
        if not hits:
            hits = [c for c in self.candidates(quote) if c[0] >= GOOD]
            if hits:
                hits = [c for c in hits if c[0] >= hits[0][0] - 0.04]
        spans = [self.span(a, b, s) for s, a, b in hits]
        if not spans:
            return None
        if near is None:
            return spans[0]
        return min(spans, key=lambda s: abs(self.fraction(s) - near))


def align(q: str, text: str) -> tuple[int, int, int]:
    """Fewest edits that turn q into some stretch of text: (edits, start, end)."""
    n = len(text)
    prev, prev_from = [0] * (n + 1), list(range(n + 1))
    for i, qc in enumerate(q, 1):
        cur, cur_from = [i], [0]
        left, left_from = i, 0
        for j in range(1, n + 1):
            d = prev[j - 1] + (qc != text[j - 1])
            f = prev_from[j - 1]
            up = prev[j] + 1
            if up < d or (up == d and prev_from[j] > f):
                d, f = up, prev_from[j]
            if left + 1 < d:
                d, f = left + 1, left_from
            cur.append(d)
            cur_from.append(f)
            left, left_from = d, f
        prev, prev_from = cur, cur_from
    end = min(range(n + 1), key=prev.__getitem__)
    return prev[end], prev_from[end], end


# ---- scans to highlights ----

@dataclass
class Piece:
    text: str
    group: int                               # scans between two blank lines
    options: list[tuple[float, int, int]]
    pick: int = 0
    unsure: bool = False
    lines: set[int] = field(default_factory=set)     # which lines of the text it came from

    @property
    def score(self) -> float:
        return self.options[self.pick][0] if self.options else 0.0

    @property
    def start(self) -> int:
        return self.options[self.pick][1]

    @property
    def end(self) -> int:
        return self.options[self.pick][2]


def match_scans(book: Book, text: str) -> list[dict]:
    """Every scan in the text, joined where the pen went line by line."""
    pieces: list[Piece] = []
    group = 0
    for number, line in enumerate(text.replace("\r", "").split("\n")):
        if not line.strip():
            group += 1
            continue
        words = line.split()
        # The pen can run separate passages together on one line, so a long
        # line is placed a few words at a time and joined again below.
        if len(words) > CHUNK_WORDS * 2:
            parts = [words[i:i + CHUNK_WORDS] for i in range(0, len(words), CHUNK_WORDS)]
            if len(parts[-1]) < 4:
                parts[-2:] = [parts[-2] + parts[-1]]
        else:
            parts = [words]
        for part in parts:
            chunk = " ".join(part)
            options = [c for c in book.candidates(chunk) if c[0] >= POSSIBLE]
            if options:
                options = [c for c in options if c[0] >= options[0][0] - 0.06][:20]
            pieces.append(Piece(chunk, group, options, lines={number}))
        pieces[-1].text += "\n"

    settle_repeats(book, pieces)
    return join(book, pieces)


def settle_repeats(book: Book, pieces: list[Piece]) -> None:
    """Where a scan fits several places, take the one beside its neighbours."""
    sure = lambda p: p.score >= GOOD and len(p.options) == 1
    for i, p in enumerate(pieces):
        if len(p.options) < 2:
            p.unsure = len(fold_text(p.text)) < MIN_LETTERS
            continue
        near = [pieces[j] for j in (i - 1, i + 1) if 0 <= j < len(pieces) and sure(pieces[j])]
        gaps = sorted((min((abs(o[1] - n.start) for n in near), default=10 ** 9), k)
                      for k, o in enumerate(p.options))
        if gaps[0][0] < 1500 and gaps[1][0] > 2 * gaps[0][0] + 200:
            p.options = [p.options[gaps[0][1]]]
        else:
            p.unsure = True


def join(book: Book, pieces: list[Piece]) -> list[dict]:
    out: list[dict] = []
    current: dict | None = None
    lost: list[Piece] = []      # not placed, since the last placed one

    def finish():
        nonlocal current
        if current:
            out.append(current)
        current = None

    def give_up():
        nonlocal lost
        for p in lost:
            if out and out[-1].get("missing") and out[-1]["last"] is p.group:
                out[-1]["scan"] += " " + p.text
                out[-1]["lines"] |= p.lines
            else:
                out.append({"missing": True, "scan": p.text, "last": p.group, "lines": set(p.lines)})
        lost = []

    for p in pieces:
        if not p.options:
            if current and current["group"] != p.group:
                finish()
            lost.append(p)
            continue
        if current and not p.unsure and not current["unsure"] and p.group == current["group"]:
            gap = p.start - current["end"]
            missed = sum(len(fold_text(l.text)) for l in lost)
            room = 12 + int(missed * 1.6)
            same = book.section_of(p.start) == book.section_of(current["start"])
            if same and -(p.end - p.start) <= gap <= room and gap >= missed * 0.4 - 12:
                current["scan"] += "".join(" " + l.text for l in lost) + " " + p.text
                current["lines"] |= p.lines.union(*(l.lines for l in lost))
                current["end"] = max(current["end"], p.end)
                current["start"] = min(current["start"], p.start)
                lost = []
                continue
            if lost and len(lost) == 1:
                spread(book, current, lost, p)
        finish()
        give_up()
        current = {"group": p.group, "scan": p.text, "start": p.start, "end": p.end,
                   "unsure": p.unsure, "options": p.options, "lines": set(p.lines)}
    finish()
    give_up()
    return [describe(book, part) for r in out for part in split(book, r)]


def split(book: Book, r: dict) -> list[dict]:
    """A passage that runs on to the next page or chapter becomes one highlight on each."""
    if r.get("missing") or r["unsure"]:
        return [r]
    a, b = book.section_of(r["start"]), book.section_of(r["end"] - 1)
    ends = [r["start"], *(book.first[s] for s in range(a + 1, b + 1)), r["end"]]
    parts = [(x, y) for x, y in zip(ends, ends[1:]) if y - x >= 4]
    if len(parts) < 2:
        return [r]
    score = max(o[0] for o in r["options"])
    return [{**r, "start": x, "end": y, "given": score} for x, y in parts]


def spread(book: Book, before: dict, lost: list[Piece], after: Piece) -> None:
    """A chunk that straddles two passages: give each its share of the words."""
    words = lost[0].text.split()
    best = None
    for cut in range(len(words) + 1):
        left, right = fold_text(" ".join(words[:cut])), fold_text(" ".join(words[cut:]))
        cost, grow, back = 0, 0, 0
        if left:
            text = book.letters[before["end"]:before["end"] + len(left) + 6]
            cost, grow = prefix(left, text)
        if right:
            text = book.letters[max(0, after.start - len(right) - 6):after.start][::-1]
            c, back = prefix(right[::-1], text)
            cost += c
        if best is None or cost < best[0]:
            best = (cost, cut, grow, back)
    cost, cut, grow, back = best
    if cost > 0.34 * len(fold_text(lost[0].text)):
        return
    before["end"] += grow
    before["scan"] += " " + " ".join(words[:cut])
    if cut:
        before["lines"] |= lost[0].lines
    if cut < len(words):
        after.lines |= lost[0].lines
    score, start, end = after.options[after.pick]
    after.options[after.pick] = (score, start - back, end)
    after.text = " ".join(words[cut:] + [after.text])
    lost.clear()


def prefix(q: str, text: str) -> tuple[int, int]:
    """Edits to turn q into the beginning of text, and how much of it."""
    prev = list(range(len(text) + 1))
    for i, qc in enumerate(q, 1):
        cur = [i]
        for j, tc in enumerate(text, 1):
            cur.append(min(prev[j - 1] + (qc != tc), prev[j] + 1, cur[-1] + 1))
        prev = cur
    end = min(range(len(prev)), key=prev.__getitem__)
    return prev[end], end


def describe(book: Book, r: dict) -> dict:
    scan, lines = re.sub(r"\s+", " ", r["scan"]).strip(), sorted(r["lines"])
    if r.get("missing"):
        return {"status": "missing", "scan": scan, "lines": lines, "places": []}
    q = fold_text(scan)
    if r["unsure"]:
        spans = [book.span(a, b, s) for s, a, b in r["options"]]
    else:
        if "given" in r:
            score = r["given"]
        elif len(q) < 900:
            score = 1 - align(q, book.letters[max(0, r["start"] - 12):r["end"] + 12])[0] / len(q)
        else:
            score = max(o[0] for o in r["options"])
        spans = [book.span(r["start"], r["end"], score)]
    status = "review" if r["unsure"] or spans[0].score < GOOD else "found"
    places = []
    for s in spans:
        before, after = book.around(s)
        places.append({"section": s.section, "start": s.start, "end": s.end, "score": s.score,
                       "quote": book.quote(s), "before": before, "after": after, "label": book.label(s)})
    return {"status": status, "scan": scan, "lines": lines, "places": places}


# ---- EPUB ----

_XML_ENTITIES = {"amp", "lt", "gt", "quot", "apos"}
_BLOCKS = {"p", "div", "li", "ul", "ol", "h1", "h2", "h3", "h4", "h5", "h6", "blockquote", "br", "tr", "td", "th",
           "table", "section", "article", "aside", "header", "footer", "figure", "figcaption", "pre", "dt", "dd",
           "dl", "hr", "body", "nav", "main"}


def _plain_entities(data: bytes) -> bytes:
    """&nbsp; and the like, which are not XML, as numbers."""
    def number(m):
        name = m.group(1).decode()
        chars = None if name in _XML_ENTITIES else html.entities.html5.get(name + ";")
        return "".join(f"&#{ord(c)};" for c in chars).encode() if chars else m.group(0)
    return re.sub(rb"&([A-Za-z][A-Za-z0-9]{1,30});", number, data)


@dataclass
class TextNode:
    at: int                 # raw offset
    text: str
    path: tuple[int, ...]   # CFI steps from the root element, the text step last


def _read_section(root) -> tuple[Section, list[TextNode], int]:
    """The body's text, with each text node's CFI path."""
    nodes: list[TextNode] = []
    raw: list[str] = []
    section = Section("")
    size = 0
    before_body = 0

    def add(text, path):
        nonlocal size
        if text:
            nodes.append(TextNode(size, text, path))
            raw.append(text)
            size += len(text)

    def walk(el, path, hidden):
        name = tree.name(el)
        block = name in _BLOCKS
        if block:
            section.breaks.add(size)
        begun = size
        text_step, element_step = 0, 0
        if el.text:
            add(el.text, path + (1,))
            text_step = 1
        for child in el:
            if isinstance(child.tag, str):
                element_step += 1
                walk(child, path + (2 * element_step,), hidden or tree.name(child) in ("script", "style"))
            if child.tail:
                add(child.tail, path + (2 * text_step + 1,))
                text_step += 1
        if name in ("script", "style") and size > begun:
            section.hidden.append((begun, size))
        if block:
            section.breaks.add(size)

    step = 0
    for child in root:
        if not isinstance(child.tag, str):
            continue
        step += 1
        if tree.name(child) == "body":
            walk(child, (2 * step,), False)
            break
        before_body += sum(utf16(t) for e in child.iter() if tree.name(e) not in ("title", "style")
                           for t in [e.text or ""]) if tree.name(child) == "head" else 0
    section.raw = "".join(raw)
    return section, nodes, before_body


class EpubBook(Book):
    kind = "epub"

    def __init__(self, data: bytes):
        self.title, self.author = "", ""
        with zipfile.ZipFile(io.BytesIO(data)) as z:
            names = set(z.namelist())
            if "META-INF/encryption.xml" in names:
                locks = z.read("META-INF/encryption.xml")
                locked = re.findall(rb"CipherReference[^>]+URI=[\"']([^\"']+)", locks)
                if any(re.search(rb"\.x?html?$", u, re.I) for u in locked):
                    raise ValueError("This EPUB is copy-protected (DRM), so its text can't be read.")
            container = tree.parse_xml(z.read("META-INF/container.xml"))
            opf_path = container.find(".//{*}rootfile").get("full-path")
            opf = tree.parse_xml(_plain_entities(z.read(opf_path)))
            folder = posixpath.dirname(opf_path)
            full = lambda href, base=folder: posixpath.normpath(
                posixpath.join(base, urllib.parse.unquote(href.split("#")[0])))
            for name in ("title", "creator"):
                el = opf.find(f".//{{http://purl.org/dc/elements/1.1/}}{name}")
                text = "".join(el.itertext()).strip() if el is not None else ""
                setattr(self, "title" if name == "title" else "author", text)
            items = {i.get("id"): i for i in opf.iterfind(".//{*}manifest/{*}item")}
            spine = opf.find(".//{*}spine")
            # Zotero numbers chapters by the spine's place in the package file.
            package_step = 2 * ([c for c in opf if isinstance(c.tag, str)].index(spine) + 1)
            titles = self._toc(z, items, spine, full, names)
            sections, self.nodes, self.lead, self.base = [], [], [], []
            title = ""
            for n, ref in enumerate(spine.iterfind("{*}itemref")):
                item = items.get(ref.get("idref"))
                path = full(item.get("href")) if item is not None and item.get("href") else ""
                section, nodes, lead = Section(""), [], 0
                if path in names:
                    body = z.read(path)
                    try:
                        section, nodes, lead = _read_section(tree.parse_xml(_plain_entities(body)))
                    except (ValueError, TypeError, LookupError):
                        pass
                    section.size = len(body)
                title = titles.get(path, title)
                section.title = title
                sections.append(section)
                self.nodes.append(nodes)
                self.lead.append(lead)
                self.base.append(f"/{package_step}/{2 * (n + 1)}")
        super().__init__(sections)
        if len(self.letters) < 200:
            raise ValueError("This EPUB has no readable text. It may be copy-protected or made of page images.")

    @staticmethod
    def _toc(z, items, spine, full, names) -> dict[str, str]:
        out: dict[str, str] = {}
        nav = next((i for i in items.values() if "nav" in (i.get("properties") or "").split()), None)
        ncx = items.get(spine.get("toc")) if nav is None else None
        item = nav if nav is not None else ncx
        if item is None or full(item.get("href")) not in names:
            return out
        path = full(item.get("href"))
        root = tree.parse_xml(_plain_entities(z.read(path)))
        if nav is not None:
            pairs = [(a.get("href"), "".join(a.itertext())) for a in root.iterfind(".//{*}nav//{*}a")]
        else:
            pairs = [(p.find("{*}content").get("src"), "".join(p.find("{*}navLabel").itertext()))
                     for p in root.iterfind(".//{*}navPoint")
                     if p.find("{*}content") is not None and p.find("{*}navLabel") is not None]
        for href, text in pairs:
            if href:
                out.setdefault(full(href, posixpath.dirname(path)), re.sub(r"\s+", " ", text).strip())
        return out

    def _point(self, section: int, raw: int, end: bool) -> tuple[TextNode, int]:
        nodes = self.nodes[section]
        i = bisect.bisect_right([n.at for n in nodes], raw - end) - 1
        return nodes[i], raw - nodes[i].at

    def cfi(self, span: Span) -> str:
        (a, i), (b, j) = self._point(span.section, span.start, False), self._point(span.section, span.end, True)
        shared = 0
        while shared < min(len(a.path), len(b.path)) - 1 and a.path[shared] == b.path[shared]:
            shared += 1
        steps = lambda p: "".join(f"/{s}" for s in p)
        return (f"epubcfi({self.base[span.section]}!{steps(a.path[:shared])},"
                f"{steps(a.path[shared:])}:{utf16(a.text[:i])},{steps(b.path[shared:])}:{utf16(b.text[:j])})")

    def zotero(self, span: Span) -> dict:
        offset = self.lead[span.section] + utf16(self.sections[span.section].raw[:span.start])
        return {
            "annotationPageLabel": "",
            "annotationSortIndex": f"{span.section:05d}|{offset:08d}",
            "annotationPosition": json.dumps({
                "type": "FragmentSelector",
                "conformsTo": "http://www.idpf.org/epub/linking/cfi/epub-cfi.html",
                "value": self.cfi(span)}, separators=(",", ":")),
        }

    def bookfusion(self, span: Span) -> dict:
        s = self.sections[span.section]
        sizes = [x.size for x in self.sections]
        done = sum(sizes[:span.section]) + s.size * span.start / max(len(s.raw), 1)
        out = {
            "chapter_index": span.section,
            "position_percentage": round(100 * done / sum(sizes), 4),
            "start_offset": utf16(s.raw[:span.start]),
            "end_offset": utf16(s.raw[:span.end]),
        }
        if s.title:
            out |= {"chapter_title": s.title, "chapter_path": [s.title]}
        return out


# ---- PDF ----

_pdfium = threading.RLock()        # PDFium does one thing at a time


class PdfBook(Book):
    kind = "pdf"

    def __init__(self, data: bytes):
        import pypdfium2 as pdfium
        import pypdfium2.raw as raw
        with _pdfium:
            try:
                self.doc = doc = pdfium.PdfDocument(data)
            except pdfium.PdfiumError as e:
                if raw.FPDF_GetLastError() == raw.FPDF_ERR_PASSWORD or "password" in str(e).lower():
                    raise ValueError("This PDF needs a password, so its text can't be read.") from e
                raise ValueError("This file isn't a readable PDF.") from e
            meta = doc.get_metadata_dict()
            self.title, self.author = meta.get("Title", ""), meta.get("Author", "")
            sections = []
            for n in range(len(doc)):
                page = doc[n]
                text = page.get_textpage()
                count = text.count_chars()
                # One letter for each of PDFium's, so that a place in the text is also a letter on the page.
                letters = "".join(chr(raw.FPDFText_GetUnicode(text, i)) for i in range(count))
                letters = letters.translate({0: " ", 2: "-", 0xFFFE: "-", 0xFFFF: " "})
                label = doc.get_page_label(n) or str(n + 1)
                sections.append(Section(letters, title=f"Page {label}", data=label))
                text.close()
                page.close()
        super().__init__(sections)
        if len(self.letters) < 200:
            raise ValueError("This PDF is only page images. Run text recognition (OCR) on it first.")

    def zotero(self, span: Span) -> dict:
        """The highlight's boxes, one for each line, in the PDF's own measure from the bottom left."""
        import pypdfium2.raw as raw
        section = self.sections[span.section]
        lines: list[list[float]] = []
        with _pdfium:
            page = self.doc[span.section]
            text = page.get_textpage()
            top_edge = page.get_mediabox()[3]
            for i in range(span.start, span.end):
                if section.raw[i].isspace():
                    continue
                box = text.get_charbox(i, loose=True)
                if box[2] <= box[0] or box[3] <= box[1]:
                    continue
                # Along the line and across it: a sideways page has lines that run up or down.
                angle = raw.FPDFText_GetCharAngle(text, i)
                along = 1 if abs(math.sin(angle)) > 0.7 else 0
                across = 1 - along
                last = lines[-1] if lines else None
                thick = box[across + 2] - box[across]
                if last and min(box[across + 2], last[across + 2]) - max(box[across], last[across]) \
                        > 0.5 * min(thick, last[across + 2] - last[across]) \
                        and (along or math.cos(angle) < 0 or box[0] >= last[2] - thick):
                    last[:] = [*map(min, last[:2], box[:2]), *map(max, last[2:], box[2:])]
                else:
                    lines.append(list(box))
            text.close()
            page.close()
        if not lines:
            raise ValueError("That passage has no place on the page.")
        rects = [[round(v, 3) for v in r] for r in lines]
        top = max(0, math.floor(top_edge - max(r[3] for r in lines)))
        return {
            "annotationPageLabel": section.data,
            "annotationSortIndex": f"{span.section:05d}|{span.start:06d}|{top:05d}",
            "annotationPosition": json.dumps({"pageIndex": span.section, "rects": rects}, separators=(",", ":")),
        }


class HtmlBook(Book):
    """The text of a Readwise Reader document."""
    kind = "html"

    def __init__(self, source: str):
        root = tree.parse_html(source or "<p></p>")
        section, _, _ = _read_section(root)
        super().__init__([section])


def open_book(data: bytes) -> Book:
    if data[:5] == b"%PDF-" or b"%PDF-" in data[:1024]:
        return PdfBook(data)
    if data[:2] == b"PK":
        try:
            return EpubBook(data)
        except (KeyError, AttributeError, zipfile.BadZipFile) as e:
            raise ValueError("This file isn't a readable EPUB.") from e
    raise ValueError("This isn't an EPUB or PDF file.")
