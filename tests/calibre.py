"""Tests calibre with the app: books from its library, and highlights at the right place in them.

    python tests/calibre.py PROGRAM

PROGRAM is the app, without its window. Needs calibre. Uses a library and settings of its own.
"""

import json
import os
import shutil
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request
import zipfile
from pathlib import Path

DATA = Path(__file__).resolve().parent / "data"
FILLER = "<p>" + "Some more words that make this a book with enough text to be read by the app. " * 5 + "</p>"
# Each passage tries something in how calibre counts places. The viewer's own code finds these places again.
PAGE = f"""<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Two</title></head>
<body id="b">{FILLER}
<p id="one">The first <i>slanted</i> words and <b id="bold">heavy ones</b> after them, one two three.</p>
<p><i>Starting</i> with an element, four five six.</p>
<p><!-- a note --><b>Behind</b> a comment, <!-- another --> seven eight nine.</p>
<div><div id="same"/><div id="same">Astral 😀 letters, ten eleven twelve.</div></div>
<p><a name="link">Named</a> link and cafe\u0301 with a loose accent, thirteen fourteen.</p>
<p>Said twice over here.</p><p>Said twice over here.</p>
</body></html>"""
EXPECTED = {
    "heavy ones after them": ("/2/4[b]/4[one]/4[bold]/1:0", "/2/4[b]/4[one]/1:33"),
    "slanted words": ("/2/4[b]/4[one]/2/1:0", "/2/4[b]/4[one]/1:16"),
    "with an element, four": ("/2/4[b]/6/2:1", "/2/4[b]/6/2:22"),
    "comment, seven eight nine.": ("/2/4[b]/8/2:3", "/2/4[b]/8/2:30"),
    "letters, ten eleven": ("/2/4[b]/10/4/1:10", "/2/4[b]/10/4/1:29"),
    "Named link and café with a loose": ("/2/4[b]/12/2[link]/1:0", "/2/4[b]/12/2[link]:28"),
}

program = Path(sys.argv[1]).resolve()
home = Path(tempfile.mkdtemp(prefix="adh-calibre-"))
library = home / "My library é"
env = dict(os.environ, ADH_FOLDER=str(home / "app"), CALIBRE_CONFIG_DIRECTORY=str(home / "settings"))
if os.name == "nt":
    env["PATH"] += os.pathsep + str(Path(os.environ["ProgramFiles"]) / "Calibre2")


def calibre(name, *args):
    found = shutil.which(name, path=env["PATH"])
    assert found, f"{name} isn't here"
    return subprocess.run([found, *map(str, args)], env=env, check=True, capture_output=True, encoding="utf-8", errors="replace").stdout


def inside(code):
    """Runs something in calibre, which leaves its answer in a file."""
    out = home / "out.json"
    (home / "code.py").write_text(f"import json, sys\n{code}\njson.dump(answer, open(sys.argv[1], 'w'))", "utf-8")
    calibre("calibre-debug", "-e", home / "code.py", "--", out)
    return json.loads(out.read_text())


def make_book():
    book = home / "tricky.epub"
    spine = '<itemref idref="extra" linear="no"/><itemref idref="a"/><itemref idref="two"/>'
    with zipfile.ZipFile(book, "w", zipfile.ZIP_DEFLATED) as z:
        z.writestr("mimetype", "application/epub+zip", zipfile.ZIP_STORED)
        z.writestr("META-INF/container.xml", '<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">'
                   '<rootfiles><rootfile full-path="OEBPS/book.opf" media-type="application/oebps-package+xml"/></rootfiles></container>')
        z.writestr("OEBPS/book.opf", '<package xmlns="http://www.idpf.org/2007/opf" version="2.0"><metadata xmlns:dc="http://purl.org'
                   '/dc/elements/1.1/"><dc:title>Tricky</dc:title><dc:creator>Somebody Else</dc:creator></metadata><manifest>'
                   + "".join(f'<item id="{n}" href="{n}%20page.xhtml" media-type="application/xhtml+xml"/>' for n in ("a", "two", "extra"))
                   + f"</manifest><spine>{spine}</spine></package>")
        plain = PAGE[:PAGE.index("<p id")] + PAGE[PAGE.index("</body"):]
        for name, page in ("a", plain), ("extra", plain), ("two", PAGE):
            z.writestr(f"OEBPS/{name} page.xhtml", page)
    return book


calibre("calibredb", "add", make_book(), DATA / "alice.pdf", "--with-library", library)
inside(f"from calibre.utils.config import prefs\nprefs['library_path'] = {str(library)!r}\nanswer = 1")
app = subprocess.Popen([program, "--no-window"], env=env)
try:
    running = home / "app" / "running.json"
    end = time.time() + 60
    while not running.exists() and time.time() < end:
        time.sleep(0.2)
    time.sleep(0.2)
    url = json.loads(running.read_text())["url"]
    direct = urllib.request.build_opener(urllib.request.ProxyHandler({}))

    def ask(action, **body):
        to = urllib.request.Request(url.partition("?")[0] + "api/" + action, json.dumps(body).encode(), {"X-Token": url.partition("key=")[2]})
        try:
            with direct.open(to, timeout=200) as r:
                return json.loads(r.read())
        except urllib.error.HTTPError as e:
            return json.loads(e.read())

    assert ask("status")["calibre"] == {"ready": True}
    began = time.time()
    books = ask("books", **{"from": "calibre"})
    print(f"books in {time.time() - began:.1f} s:", books)
    assert [(b["title"], b["format"]) for b in books][-1] == ("Tricky", "EPUB") and len(books) == 2, books
    book, paper = books[1], books[0]
    assert book["author"] == "Somebody Else"
    ask("open_from", **{"from": "calibre", "id": book["id"]})
    quotes = [*EXPECTED, "Said twice over here."]
    hits = ask("match", **{"from": "calibre", "id": book["id"], "text": "\n\n".join(quotes)})
    items = [{"quote": h["places"][-1]["quote"], "near": h["places"][-1]["near"], "note": "a note é"} for h in hits]
    assert len(items) == len(quotes), hits
    items.append(dict(items[-1], near=1))               # the same words, further on

    def send(items, to=book):
        got = ask("send", to="calibre", id=to["id"], items=items)
        return [r["result"] for r in got] if isinstance(got, list) else got

    began = time.time()
    got = send(items + [{"quote": "Purple bananas sing at midnight", "near": 0}])
    assert got == ["sent"] * len(items) + ["lost"], got
    print(f"sent in {time.time() - began:.1f} s")
    assert send(items) == ["already"] * len(items)
    assert "PDF" in send([{"quote": "anything", "near": 0}], paper)["error"]

    kept = inside(f"from calibre.gui2.viewer.integration import *\nanswer = load_annotations_map_from_library(get_book_library_details({book['id']!r}))")["highlight"]
    assert len(kept) == len(items)
    for h in kept:
        assert (h["spine_name"], h["spine_index"], h["notes"]) == ("OEBPS/two page.xhtml", 1, "a note é"), h
        assert h["style"] == {"kind": "color", "type": "builtin", "which": "yellow"}
    places = {(h["start_cfi"], h["end_cfi"]) for h in kept}
    twice = [(f"/2/4[b]/{p}/1:0", f"/2/4[b]/{p}/1:21") for p in (14, 16)]
    assert places == {*EXPECTED.values(), *twice}, kept

    # A note written after the highlight was sent
    def first():
        return inside(f"from calibre.gui2.viewer.integration import *\nanswer = load_annotations_map_from_library(get_book_library_details({book['id']!r}))")["highlight"][0]

    again = next(i for i in items if i["quote"] == first()["highlighted_text"])
    late = lambda text, was: send([dict(again, note=text, was=was)])
    assert late("better", "a note é") == ["noted"] and first()["notes"] == "better"
    assert late("better", "a note é") == ["already"]
    assert late("mine", "what the app sent before") == ["noted"]
    assert first()["notes"] == "better\nmine", "a note from calibre is lost"
    assert late("", "better\nmine") == ["noted"] and "notes" not in first()
finally:
    app.terminate()
    app.wait()
    if "--keep" in sys.argv:
        print(home)
    else:
        shutil.rmtree(home, ignore_errors=True)
print("calibre works")
