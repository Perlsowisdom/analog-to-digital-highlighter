"""Makes the small book and the pen scans the tests use. The text is from Alice's Adventures in Wonderland,
which is in the public domain. Needs Pillow, numpy, PyMuPDF and pbmtojbg (jbigkit)."""

import io
import subprocess
import zipfile
from pathlib import Path

import numpy as np
import pymupdf
from PIL import Image, ImageDraw, ImageFont

TO = Path(__file__).resolve().parent / "data"
TEXT = [
    "Alice was beginning to get very tired of sitting by her sister on the bank, and of having nothing to do: once or "
    "twice she had peeped into the book her sister was reading, but it had no pictures or conversations in it, “and "
    "what is the use of a book,” thought Alice “without pictures or conversations?”",
    "So she was considering in her own mind (as well as she could, for the hot day made her feel very sleepy and "
    "stupid), whether the pleasure of making a daisy-chain would be worth the trouble of getting up and picking the "
    "daisies, when suddenly a White Rabbit with pink eyes ran close by her.",
    "There was nothing so very remarkable in that; nor did Alice think it so very much out of the way to hear the "
    "Rabbit say to itself, “Oh dear! Oh dear! I shall be late!”",
]
LINES = ["twice she had peeped into the book", "her sister was reading, but it had no", "pictures or conversations in it, “and"]


def epub():
    page = "".join(f"<p>{t}</p>" for t in TEXT)
    with zipfile.ZipFile(TO / "alice.epub", "w", zipfile.ZIP_DEFLATED) as z:
        z.writestr("mimetype", "application/epub+zip", zipfile.ZIP_STORED)
        z.writestr("META-INF/container.xml", '<container xmlns="urn:oasis:names:tc:opendocument:xmlns:container">'
                   '<rootfiles><rootfile full-path="book.opf"/></rootfiles></container>')
        z.writestr("book.opf", '<package xmlns="http://www.idpf.org/2007/opf"><metadata xmlns:dc="http://purl.org/dc/'
                   'elements/1.1/"><dc:title>Alice</dc:title><dc:creator>Lewis Carroll</dc:creator></metadata>'
                   '<manifest><item id="a" href="a.xhtml"/></manifest><spine><itemref idref="a"/></spine></package>')
        z.writestr("a.xhtml", f'<html xmlns="http://www.w3.org/1999/xhtml"><head><title>I</title></head><body>{page}</body></html>')


def pdf():
    doc = pymupdf.open()
    doc.new_page(width=420, height=600).insert_htmlbox((40, 40, 380, 560), "".join(f"<p>{t}</p>" for t in TEXT))
    doc.save(TO / "alice.pdf")


def scan(line: str, above: str, below: str, hand: str) -> bytes:
    font = ImageFont.truetype("/usr/share/fonts/truetype/dejavu/DejaVuSerif.ttf", 50)
    width = int(max(font.getlength(t) for t in (line, above, below))) + 80
    page = Image.new("L", (width, 260), 255)
    for y, text in ((36, above), (98, line), (160, below)):
        ImageDraw.Draw(page).text((40, y), text, font=font, fill=0)
    seen = (np.array(page)[65:193] < 128).astype(np.uint8)          # 128 dots high
    rows = np.rot90(seen, 1) if hand == "left" else seen.T          # a row for each moment
    bits = io.BytesIO()
    Image.fromarray(((1 - rows) * 255).astype(np.uint8)).convert("1").save(bits, "PPM")
    packed = subprocess.run(["pbmtojbg", "-q", "-p", "8", "-s", "35", "-m", "127"], input=bits.getvalue(),
                            capture_output=True, check=True).stdout
    return b"\xff\xff\xff\x04\x00\x05\x06\x01\x03" + packed + b"\xff\xff\xff\x04\x07"


TO.mkdir(exist_ok=True)
epub()
pdf()
around = ["", *LINES, ""]
for n, text in enumerate(LINES, 1):
    for hand in ("left", "right"):
        (TO / f"{hand}{n}.scan").write_bytes(scan(text, around[n - 1], around[n + 1], hand))
