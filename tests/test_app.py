"""Tests what the computer and the phone share. Run with: python -m unittest discover tests

Set ADH_ROOT to test an installed app with its own Python.
"""

import json
import os
import shutil
import sys
import tempfile
import threading
import unittest
import urllib.error
import urllib.request
from pathlib import Path

ROOT = Path(os.environ.get("ADH_ROOT") or Path(__file__).resolve().parent.parent)
DATA = Path(__file__).resolve().parent / "data"
sys.path[:0] = [str(ROOT / "core"), str(ROOT / "desktop")]

import app
import matcher
import reader
import recogniser
import services

reader.use(recogniser.Recogniser(ROOT / "model" / "recognise.onnx"))
PASSAGE = "twice she had peeped into the book her sister was reading, but it had no pictures or conversations in it, “and"


class Link:
    def __init__(self, pen):
        self.pen = pen

    def start(self):
        self.pen.tell("connected")

    def stop(self):
        pass


class Device(app.Device):
    def __init__(self, kind):
        self.kind, self.folder, self.secrets = kind, Path(tempfile.mkdtemp()), {}

    def link(self, pen):
        return Link(pen)

    def secret(self, name):
        return self.secrets.get(name)

    def keep(self, name, value):
        self.secrets[name] = value


class Running:
    def __init__(self, kind="computer"):
        self.device = Device(kind)
        self.server, self.app, self.key = app.make_server(self.device, 0)
        self.address = f"http://127.0.0.1:{self.server.server_address[1]}"
        threading.Thread(target=self.server.serve_forever, daemon=True).start()

    def fetch(self, path, body=None, headers=None):
        direct = urllib.request.build_opener(urllib.request.ProxyHandler({}))
        try:
            with direct.open(urllib.request.Request(self.address + path, body, headers or {}), timeout=30) as r:
                return r.status, r.read()
        except urllib.error.HTTPError as e:
            return e.code, e.read()

    def ask(self, action, body=None):
        data = body if isinstance(body, bytes) else json.dumps(body or {}).encode()
        status, answer = self.fetch("/api/" + action, data, {"X-Token": self.key})
        answer = json.loads(answer)
        if status != 200:
            raise AssertionError(f"{action}: {status} {answer}")
        return answer

    def close(self):
        self.server.shutdown()
        self.server.server_close()
        shutil.rmtree(self.device.folder)


class Reading(unittest.TestCase):
    def test_both_hands(self):
        for hand in ("left", "right"):
            for how in (hand, "auto"):
                text, _ = reader.words((DATA / f"{hand}1.scan").read_bytes(), how)
                self.assertEqual(matcher.fold_text(text), matcher.fold_text("twice she had peeped into the book"))

    def test_broken_scan(self):
        whole = (DATA / "left1.scan").read_bytes()
        for data in (whole[:60], b"\xff\xff\xff\x04\x00" + b"\x07" * 900, whole[:4]):
            with self.assertRaises(reader.Unreadable):
                reader.words(data, "left")


class Books(unittest.TestCase):
    def find(self, name, scan=PASSAGE):
        book = matcher.open_book((DATA / name).read_bytes())
        return book, matcher.match_scans(book, scan)

    def test_epub_place(self):
        book, (hit,) = self.find("alice.epub", PASSAGE.replace("peeped", "peepcd").replace("sister", "si ster"))
        self.assertEqual((hit["status"], hit["places"][0]["quote"]), ("found", PASSAGE))
        self.assertEqual(hit["lines"], [0])
        cfi = json.loads(book.zotero(book.locate(PASSAGE))["annotationPosition"])["value"]
        start = book.sections[0].raw.index("twice")
        self.assertEqual(cfi, f"epubcfi(/6/2!/4/2,/1:{start},/1:{start + len(PASSAGE)})")

    def test_pdf_place(self):
        book, (hit,) = self.find("alice.pdf")
        self.assertEqual(hit["status"], "found")
        place = json.loads(book.zotero(book.locate(PASSAGE))["annotationPosition"])
        self.assertEqual(place["pageIndex"], 0)
        self.assertIn(len(place["rects"]), (2, 3))
        for left, bottom, right, top in place["rects"]:
            self.assertTrue(40 <= left < right <= 381 and 400 < bottom < top < 565, place)

    def test_which_lines(self):
        """The page removes a highlight by its lines, so each has to say which it came from."""
        first, second = PASSAGE.split(" but ")
        _, hits = self.find("alice.epub", f"\n{first}\nbut {second}\n\npurple bananas sing at midnight in the harbour")
        self.assertEqual([(h["status"], h["lines"]) for h in hits], [("found", [1, 2]), ("missing", [4])])

    def test_not_in_book(self):
        self.assertEqual(self.find("alice.epub", "purple bananas sing at midnight in the harbour")[1][0]["status"], "missing")


class WholePath(unittest.TestCase):
    def setUp(self):
        self.services = services.Services((DATA / "alice.epub").read_bytes(), str(DATA / "alice.epub"))
        for name in ("ZOTERO", "ZOTERO_ONLINE", "READWISE", "BOOKFUSION", "GITHUB"):
            setattr(app, name, self.services.address)
        self.addCleanup(self.services.close)

    def run_through(self, kind):
        app_ = Running(kind)
        self.addCleanup(app_.close)
        if kind == "phone":
            app_.ask("connect_zotero", {"token": services.KEY})
        app_.ask("connect_readwise", {"token": services.KEY})
        app_.ask("connect_bookfusion")
        self.assertFalse(app_.ask("poll_bookfusion")["waiting"])
        book = app_.ask("books", {"from": "zotero"})[0]
        self.assertEqual((book["title"], book["format"]), ("Alice", "EPUB"))
        app_.ask("open_from", {"from": "zotero", "id": book["id"]})
        app_.ask("pen_start")
        for n in (1, 2, 3):
            data = (DATA / f"left{n}.scan").read_bytes()
            for i in range(0, len(data), 20):
                app_.app.pen.take(bytearray(data[i:i + 20]))
        news = {"version": -1, "read": 0}
        while news["read"] < 3:
            news = app_.ask("pen_status", {"seen": news["version"], "wait": 20})
        text = "\n".join(line["text"] for line in news["lines"])
        (hit,) = app_.ask("match", {"from": "zotero", "id": book["id"], "text": text})
        place = hit["places"][0]
        self.assertEqual((hit["status"], place["quote"]), ("found", PASSAGE))
        items = [{"quote": place["quote"], "near": place["near"], "note": "a note"}]
        for to, where in (("zotero", book["id"]), ("readwise", ""), ("bookfusion", "77")):
            order = {"to": to, "id": where, "from": "zotero", "from_id": book["id"], "title": "Alice", "items": items}
            self.assertEqual([r["result"] for r in app_.ask("send", order)], ["sent"], to)
            self.assertEqual([r["result"] for r in app_.ask("send", order)], ["already"], to)
        (annotation,) = self.services.annotations
        self.assertEqual((annotation["annotationText"], annotation["annotationComment"]), (PASSAGE, "a note"))
        self.assertEqual(self.services.leaks, [])

    def test_computer(self):
        self.run_through("computer")

    def test_phone(self):
        self.run_through("phone")


    def test_new_version(self):
        at = f"https://github.com/{app.REPO}/releases/download/v99.0.0/"
        files = [{"name": n, "browser_download_url": at + n} for n in ("A-99.0.0-Setup.exe", "A-99.0.0.apk")]
        for kind, file in (("computer", files[0]), ("phone", files[1])):
            app_ = Running(kind)
            self.addCleanup(app_.close)
            self.services.release = {"tag_name": "v99.0.0", "assets": files}
            self.assertEqual(app_.ask("update"), {"version": "99.0.0", "link": file["browser_download_url"]})
            self.services.release = {"tag_name": "v" + app.VERSION, "assets": files}
            self.assertEqual(app_.ask("update"), {})
            elsewhere = [{**f, "browser_download_url": "https://elsewhere.example/" + f["name"]} for f in files]
            self.services.release = {"tag_name": "v99.0.0", "assets": elsewhere}
            self.assertEqual(app_.ask("update"), {})
            self.services.release = {}
            self.assertEqual(app_.ask("update"), {})
        self.assertTrue(app.newer("v1.10.0", "1.9.9"))


class Closed(unittest.TestCase):
    def test_only_its_own_page_gets_in(self):
        app_ = Running()
        self.addCleanup(app_.close)
        host = {"Host": "elsewhere.example"}
        self.assertEqual(app_.fetch("/")[0], 404)
        self.assertEqual(app_.fetch("/?key=wrong")[0], 404)
        self.assertEqual(app_.fetch("/?key=" + app_.key, headers=host)[0], 404)
        self.assertEqual(app_.fetch("/?key=" + app_.key)[0], 200)
        self.assertEqual(app_.fetch("/api/status", b"{}")[0], 403)
        self.assertEqual(app_.fetch("/api/status", b"{}", {"X-Token": app_.key, **host})[0], 403)


if __name__ == "__main__":
    unittest.main()
