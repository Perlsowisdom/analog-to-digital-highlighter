"""Analog to Digital Highlighter: turns what a Scanmarker pen scans into highlights in ebooks.

This is the part that a computer and a phone share. It serves the app's page to the device
itself, and does what the page asks for. What differs between devices comes in through Device.
"""

from __future__ import annotations

import hashlib
import io
import json
import os
import re
import secrets
import sys
import threading
import time
import urllib.error
import urllib.parse
import urllib.request
import zipfile
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

import matcher
import pen

NAME = "Analog to Digital Highlighter"
VERSION = "0.2.0"
HERE = Path(__file__).resolve().parent
ZOTERO = "http://127.0.0.1:23119"
ZOTERO_ONLINE = "https://api.zotero.org"
READWISE = "https://readwise.io"
BOOKFUSION = "https://www.bookfusion.com"
GITHUB = "https://api.github.com"
REPO = "Perlsowisdom/analog-to-digital-highlighter"
COLOR = "#ffd400"
SOURCE = "scan_to_ebook"        # the app's first name, kept so that Readwise adds to the same books


class Device:
    """What the app needs from the computer or phone it runs on."""
    kind = "computer"           # or phone
    folder: Path                # for the app's own files
    store = False               # installed from a store, which brings its own updates

    def link(self, the_pen: pen.Pen):
        """The Bluetooth connection: start() and stop()."""
        raise NotImplementedError

    def secret(self, name: str) -> str | None:
        raise NotImplementedError

    def keep(self, name: str, value: str | None) -> None:
        raise NotImplementedError


class Problem(Exception):
    """Something to tell the person, in words they can act on."""


# ---- requests ----

class _Careful(urllib.request.HTTPRedirectHandler):
    """Doesn't follow a redirect that would hand a sign-in to another host: that comes back as an answer."""
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        old, new = urllib.parse.urlparse(req.full_url), urllib.parse.urlparse(newurl)
        signed = any(k.lower() in ("authorization", "zotero-api-key") for k in req.headers)
        if (old.scheme, old.netloc) != (new.scheme, new.netloc) and (signed or new.scheme != "https"):
            return None
        return super().redirect_request(req, fp, code, msg, headers, newurl)


_opener = urllib.request.build_opener(_Careful)


def request(method: str, url: str, headers: dict | None = None, body=None, timeout: float = 30):
    """(status, headers, bytes). A refusal is a status, not an exception."""
    data = None if body is None else json.dumps(body).encode()
    head = {"User-Agent": f"analog-to-digital-highlighter/{VERSION}", **(headers or {})}
    if data is not None:
        head["Content-Type"] = "application/json"
    req = urllib.request.Request(url, data=data, method=method, headers=head)
    try:
        with _opener.open(req, timeout=timeout) as r:
            return r.status, r.headers, r.read()
    except urllib.error.HTTPError as e:
        return e.code, e.headers, e.read()


def reach(who: str, *args, **kw):
    try:
        return request(*args, **kw)
    except (urllib.error.URLError, OSError) as e:
        raise Problem(f"Couldn't reach {who}. Check that you're online and try again.") from e


def unpacked(data: bytes) -> bytes:
    """Zotero stores some files zipped. The book inside, or the file as it is."""
    with zipfile.ZipFile(io.BytesIO(data)) as z:
        inside = [n for n in z.namelist() if n.lower().endswith((".epub", ".pdf"))]
        return z.read(inside[0]) if len(inside) == 1 and "META-INF/container.xml" not in z.namelist() else data


def said(body: bytes) -> str:
    return re.sub(r"\s+", " ", body.decode("utf-8", "replace")).strip()[:200] or "no reason given"


# ---- what has been sent, so that nothing is sent twice ----

class Sent:
    def __init__(self, folder: Path):
        self.path = folder / "sent.json"
        self.lock = threading.Lock()
        self.log: dict[str, dict] = {}
        if self.path.exists():
            self.log = json.loads(self.path.read_text("utf-8"))

    @staticmethod
    def key(app: str, book: str, place: str) -> str:
        return f"{app}:{book}:{hashlib.sha256(place.encode()).hexdigest()[:20]}"

    def has(self, key: str) -> bool:
        return key in self.log

    def add(self, key: str, remote, quote: str) -> None:
        with self.lock:
            self.log[key] = {"id": remote, "quote": quote[:80], "at": int(time.time())}
            self.path.parent.mkdir(parents=True, exist_ok=True)
            fresh = self.path.with_suffix(".new")
            fresh.write_text(json.dumps(self.log, ensure_ascii=False, indent=1), "utf-8")
            os.replace(fresh, self.path)


# ---- Zotero, through its own local API (Zotero 10 or later) ----

class Zotero:
    def __init__(self, device: Device):
        self.device = device
        self.once = None        # a key good for one write

    def call(self, method, path, body=None, headers=None, timeout=60):
        try:
            status, head, data = request(method, ZOTERO + path, {"Zotero-API-Version": "3", **(headers or {})},
                                         body, timeout)
        except (urllib.error.URLError, OSError) as e:
            raise Problem("Zotero isn't open. Start Zotero and try again.") from e
        if status == 403 and b"not enabled" in data:
            raise Problem("Zotero isn't letting other apps in. In Zotero, open Settings, then Advanced, and tick "
                          "“Allow other applications on this computer to communicate with Zotero”.")
        return status, head, data

    def get(self, path):
        status, _, data = self.call("GET", path)
        if status != 200:
            raise Problem(f"Zotero answered {status}: {said(data)}")
        return json.loads(data)

    def ready(self) -> dict:
        try:
            self.call("GET", "/api/", timeout=4)
            return {"ready": True}
        except Problem as e:
            return {"ready": False, "why": str(e)}

    def items(self) -> tuple[list[dict], list[dict]]:
        return self.get("/api/users/0/items?itemType=attachment"), self.get("/api/users/0/items/top")

    def books(self) -> list[dict]:
        files, tops = self.items()
        files = [i["data"] for i in files]
        files = [f for f in files if f.get("contentType") in ("application/epub+zip", "application/pdf")]
        parents = {i["key"]: i for i in tops}
        out = []
        for f in files:
            parent = parents.get(f.get("parentItem")) or {}
            data = parent.get("data", {})
            out.append({"id": f["key"], "title": data.get("title") or f.get("title") or f.get("filename") or "Untitled",
                        "author": parent.get("meta", {}).get("creatorSummary", ""),
                        "format": "EPUB" if "epub" in f["contentType"] else "PDF"})
        return sorted(out, key=lambda b: (b["title"].lower(), b["format"]))

    def read(self, key: str) -> bytes:
        status, _, data = self.call("GET", f"/api/users/0/items/{key}/file/view/url")
        if status != 200:
            raise Problem("Zotero can't find that book's file on this computer.")
        url = urllib.parse.urlparse(data.decode().strip())
        name = f"//{url.netloc}{url.path}" if url.netloc else url.path
        path = Path(urllib.request.url2pathname(name))
        if not path.is_file():
            raise Problem(f"Zotero links to a file that isn't on this computer: {path}")
        return path.read_bytes()

    def authorize(self) -> str:
        status, _, data = self.call("POST", "/api/local/authorize", {"appName": NAME}, timeout=180)
        if status in (404, 501):
            raise Problem("This needs Zotero 10 or later.")
        if status != 200:
            raise Problem("Zotero didn't give permission. Send again and choose “Always Allow” in Zotero.")
        got = json.loads(data)
        if got.get("remember"):
            self.device.keep("zotero", got["key"])
        else:
            self.once = got["key"]
        return got["key"]

    def children(self, key: str) -> list[dict]:
        return self.get(f"/api/users/0/items/{key}/children")

    def write(self, items: list[dict]) -> dict:
        _, head, _ = self.call("GET", "/api/")
        server = head.get("Zotero-Server-ID") or ""
        key = self.once or self.device.secret("zotero") or self.authorize()
        for attempt in range(2):
            self.once = None
            status, _, data = self.call("POST", "/api/users/0/items", items,
                                        {"Zotero-API-Key": key, "Zotero-Server-ID": server})
            if status == 401 and not attempt:
                self.device.keep("zotero", None)
                key = self.authorize()
                continue
            break
        if status != 200:
            raise Problem(f"Zotero refused the highlights ({status}: {said(data)})")
        return json.loads(data)

    def send(self, book_id, book, items, sent: Sent):
        rows, new = [], []
        there = {(c["data"].get("annotationPosition"))
                 for c in self.children(book_id)
                 if c["data"].get("itemType") == "annotation"}
        for quote, near, note in items:
            span = book.locate(quote, near)
            if not span:
                rows.append(("lost", quote))
                continue
            place = book.zotero(span)
            if place["annotationPosition"] in there:
                rows.append(("already", quote))
                continue
            there.add(place["annotationPosition"])
            rows.append(["failed", quote])
            new.append((len(rows) - 1, {"itemType": "annotation", "parentItem": book_id,
                                        "annotationType": "highlight", "annotationText": book.quote(span),
                                        "annotationComment": note, "annotationColor": COLOR, "tags": [], **place}))
        for i in range(0, len(new), 50):
            part = new[i:i + 50]
            done = self.write([item for _, item in part])
            for n, (row, item) in enumerate(part):
                ok = done.get("successful", {}).get(str(n)) or done.get("success", {}).get(str(n))
                if ok:
                    rows[row] = ("sent", item["annotationText"])
        return rows


class ZoteroOnline(Zotero):
    """The library on zotero.org, for a phone. Highlights reach the other devices when they sync."""

    def signed(self) -> tuple[str, str]:
        user, _, key = (self.device.secret("zotero-online") or "").partition(":")
        if not key:
            raise Problem("Zotero isn't connected yet.")
        return user, key

    def ready(self) -> dict:
        return {"ready": bool(self.device.secret("zotero-online")), "online": True}

    def connect(self, key: str) -> None:
        if not re.fullmatch(r"[A-Za-z0-9]{10,64}", key):
            raise Problem("That isn't a Zotero key. Copy the whole key from zotero.org.")
        status, _, data = reach("Zotero", "GET", ZOTERO_ONLINE + "/keys/current",
                                {"Zotero-API-Version": "3", "Zotero-API-Key": key})
        if status != 200:
            raise Problem("Zotero didn't accept that key. Make a new one and copy it again.")
        got = json.loads(data)
        mine = got.get("access", {}).get("user", {})
        if not mine.get("library") or not mine.get("write"):
            raise Problem("That key can't add highlights. Make one with “Allow library access” and "
                          "“Allow write access” ticked.")
        self.device.keep("zotero-online", f"{got['userID']}:{key}")

    def call(self, method, path, body=None, headers=None, timeout=60):
        user, key = self.signed()
        for _ in range(3):
            status, head, data = reach("Zotero", method, f"{ZOTERO_ONLINE}/users/{user}{path}", {
                "Zotero-API-Version": "3", "Zotero-API-Key": key, **(headers or {})}, body, timeout)
            if status != 429 and status != 503:
                break
            time.sleep(min(int(head.get("Retry-After") or head.get("Backoff") or 5), 30))
        if status == 403:
            raise Problem("Zotero didn't accept the key. Connect Zotero again.")
        return status, head, data

    def all(self, path: str) -> list[dict]:
        out: list[dict] = []
        while True:
            join = "&" if "?" in path else "?"
            status, head, data = self.call("GET", f"{path}{join}limit=100&start={len(out)}")
            if status != 200:
                raise Problem(f"Zotero answered {status}: {said(data)}")
            fresh = json.loads(data)
            out += fresh
            if not fresh or len(out) >= int(head.get("Total-Results") or 0):
                return out

    def items(self) -> tuple[list[dict], list[dict]]:
        files = [f for f in self.all("/items?itemType=attachment")
                 if f["data"].get("contentType") in ("application/epub+zip", "application/pdf")]
        keys = sorted({f["data"]["parentItem"] for f in files if f["data"].get("parentItem")})
        tops: list[dict] = []
        for i in range(0, len(keys), 50):
            tops += self.all("/items?itemKey=" + ",".join(keys[i:i + 50]))
        return files, tops

    def read(self, key: str) -> bytes:
        status, head, data = self.call("GET", f"/items/{key}/file", timeout=180)
        if status in (301, 302, 303, 307):
            link = head.get("Location") or ""
            if not link.startswith("https://") and ZOTERO_ONLINE.startswith("https://"):
                raise Problem("Zotero didn't share that book's file.")
            # The file is on another host: the key is not sent there.
            status, _, data = reach("Zotero", "GET", link, timeout=180)
        if status == 404:
            raise Problem("That book's file isn't in Zotero's online storage, so it can't be opened here. In Zotero "
                          "on your computer, turn on file syncing under Settings, Sync, and sync once.")
        if status != 200:
            raise Problem(f"Zotero's copy of the book didn't download ({status}).")
        if data[:2] == b"PK" and not data[30:38] == b"mimetype":
            data = unpacked(data)
        return data

    def children(self, key: str) -> list[dict]:
        return self.all(f"/items/{key}/children")

    def write(self, items: list[dict]) -> dict:
        status, _, data = self.call("POST", "/items", items, {"Zotero-Write-Token": secrets.token_hex(16)})
        if status != 200:
            raise Problem(f"Zotero refused the highlights ({status}: {said(data)})")
        got = json.loads(data)
        for problem in got.get("failed", {}).values():
            print("Zotero refused a highlight:", problem.get("code"), problem.get("message"), file=sys.stderr)
        return got


# ---- Readwise ----

class Readwise:
    def __init__(self, device: Device):
        self.device = device

    def call(self, method, path, body=None):
        token = self.device.secret("readwise")
        if not token:
            raise Problem("Readwise isn't connected yet.")
        for _ in range(3):
            status, head, data = reach("Readwise", method, READWISE + path, {"Authorization": f"Token {token}"}, body)
            if status != 429:
                break
            time.sleep(min(int(head.get("Retry-After") or 20), 60))
        if status in (401, 403):
            raise Problem("Readwise didn't accept the access token. Connect Readwise again.")
        return status, data

    def connect(self, token: str):
        status, _, _ = reach("Readwise", "GET", READWISE + "/api/v2/auth/", {"Authorization": f"Token {token}"})
        if status != 204:
            raise Problem("Readwise didn't accept that access token. Copy it again from readwise.io/access_token.")
        self.device.keep("readwise", token)

    def books(self) -> list[dict]:
        out = []
        for kind in ("epub", "pdf"):
            cursor = ""
            while cursor is not None:
                query = {"category": kind, **({"pageCursor": cursor} if cursor else {})}
                status, data = self.call("GET", "/api/v3/list/?" + urllib.parse.urlencode(query))
                if status != 200:
                    raise Problem(f"Readwise answered {status}: {said(data)}")
                got = json.loads(data)
                out += [{"id": d["id"], "title": d.get("title") or "Untitled", "author": d.get("author") or "",
                         "format": kind.upper()} for d in got["results"]]
                cursor = got.get("nextPageCursor") or None
        return sorted(out, key=lambda b: b["title"].lower())

    def in_reader(self, book_id, items, sent: Sent):
        """Highlights on the page of a book in Readwise Reader. They reach Readwise from there."""
        query = urllib.parse.urlencode({"id": book_id, "withHtmlContent": "true"})
        status, data = self.call("GET", "/api/v3/list/?" + query)
        found = json.loads(data)["results"] if status == 200 else []
        if not found:
            raise Problem("Readwise couldn't open that book.")
        try:
            book = matcher.HtmlBook(found[0].get("html_content") or "")
        except Exception as e:
            raise Problem("Readwise didn't share that book's text, so highlights can't be placed in it.") from e
        if not book.letters:
            raise Problem("Readwise has no text for that book, so highlights can't be placed in it. "
                          "Choose “Highlights list only” instead.")
        rows = []
        for quote, near, note in items:
            span = book.locate(quote, near)
            if not span:
                rows.append(("lost", quote))
                continue
            key = sent.key("reader", book_id, f"{span.start}-{span.end}")
            if sent.has(key):
                rows.append(("already", quote))
                continue
            exact = book.sections[0].raw[span.start:span.end]
            for content in dict.fromkeys((exact, book.quote(span))):
                status, data = self.call("POST", "/api/v3/save/", {
                    "parent_id": book_id, "content": content, **({"notes": note} if note else {})})
                if status in (200, 201):
                    break
            if status in (200, 201):
                sent.add(key, json.loads(data).get("id"), quote)
                rows.append(("sent", quote))
            else:
                rows.append(("lost" if status == 400 else "failed", quote))
        return rows

    def in_list(self, title, author, book, items, sent: Sent):
        """Highlights in the Readwise list, in the book's order, with the page for a PDF."""
        rows, new, keys = [], [], []
        for quote, near, note in items:
            key = sent.key("readwise", title, matcher.fold_text(quote) + str(round(near, 3)))
            if sent.has(key):
                rows.append(("already", quote))
                continue
            row = {"text": quote[:8191], "title": title[:511], "category": "books", "source_type": SOURCE}
            if author:
                row["author"] = author[:1024]
            if note:
                row["note"] = note
            span = book.locate(quote, near)
            if span and book.kind == "pdf":
                row |= {"location": span.section + 1, "location_type": "page"}
            else:
                row |= {"location": int(near * 1_000_000), "location_type": "order"}
            rows.append(("sent", quote))
            new.append(row)
            keys.append(key)
        if new:
            status, data = self.call("POST", "/api/v2/highlights/", {"highlights": new})
            if status != 200:
                raise Problem(f"Readwise refused the highlights ({status}: {said(data)})")
            for key, row in zip(keys, new):
                sent.add(key, None, row["text"])
        return rows


# ---- BookFusion, the way its KOReader plugin talks to it ----

class BookFusion:
    HEAD = {"Accept": "application/json; api_version=10"}

    def __init__(self, device: Device):
        self.device = device
        self.code = None        # of a sign-in under way

    def call(self, method, path, body=None, signed=True):
        head = dict(self.HEAD)
        if signed:
            token = self.device.secret("bookfusion")
            if not token:
                raise Problem("BookFusion isn't connected yet.")
            head["Authorization"] = "Bearer " + token
        status, _, data = reach("BookFusion", method, BOOKFUSION + path, head, body)
        if signed and status == 401:
            self.device.keep("bookfusion", None)
            raise Problem("BookFusion signed this app out. Connect it again.")
        return status, data

    def begin(self) -> dict:
        status, data = self.call("POST", "/api/user/auth/device", {"client_id": "koreader"}, signed=False)
        if status != 200:
            raise Problem(f"BookFusion didn't start a sign-in ({status}: {said(data)})")
        got = json.loads(data)
        self.code = got["device_code"]
        link = got.get("verification_uri") or "https://www.bookfusion.com/device"
        host = urllib.parse.urlparse(link)
        if host.scheme != "https" or not (host.hostname or "").endswith("bookfusion.com"):
            link = "https://www.bookfusion.com/device"
        return {"code": got["user_code"], "link": link, "every": max(int(got.get("interval") or 5), 3)}

    def poll(self) -> dict:
        if not self.code:
            raise Problem("Start the BookFusion sign-in again.")
        _, data = self.call("POST", "/api/user/auth/token", {
            "grant_type": "urn:ietf:params:oauth:grant-type:device_code", "client_id": "koreader",
            "device_code": self.code}, signed=False)
        try:
            got = json.loads(data)
        except ValueError:
            return {"waiting": True}
        if got.get("access_token"):
            self.device.keep("bookfusion", got["access_token"])
            self.code = None
            return {"waiting": False}
        if got.get("error") in ("authorization_pending", "slow_down"):
            return {"waiting": True}
        self.code = None
        raise Problem("BookFusion didn't approve the sign-in. Start it again.")

    @staticmethod
    def rows(data: bytes) -> list[dict]:
        got = json.loads(data)
        return got if isinstance(got, list) else next((v for v in got.values() if isinstance(v, list)), [])

    def books(self) -> list[dict]:
        out: dict = {}
        for page in range(1, 60):
            status, data = self.call("POST", "/api/user/books/search",
                                     {"page": page, "per_page": 100, "sort": "added_at-desc"})
            if status not in (200, 201):
                raise Problem(f"BookFusion answered {status}: {said(data)}")
            fresh = [b for b in self.rows(data) if b.get("id") not in out]
            for b in fresh:
                names = [a.get("name", "") if isinstance(a, dict) else str(a) for a in b.get("authors") or []]
                out[b["id"]] = {"id": str(b["id"]), "title": b.get("title") or "Untitled",
                                "author": ", ".join(filter(None, names)), "format": (b.get("format") or "").upper()}
            if not fresh:
                break
        return sorted(out.values(), key=lambda b: b["title"].lower())

    def read(self, book_id: str) -> bytes:
        status, data = self.call("POST", f"/api/user/books/{int(book_id)}/download", {})
        url = json.loads(data).get("url") if status in (200, 201) else None
        if not url or not url.startswith("https://") and BOOKFUSION.startswith("https://"):
            raise Problem("BookFusion didn't share that book's file, so highlights can't be placed in it.")
        # The file is on another host: the sign-in is not sent there.
        status, _, data = reach("BookFusion", "GET", url, timeout=120)
        if status != 200:
            raise Problem(f"BookFusion's copy of the book didn't download ({status}).")
        return data

    def send(self, book_id, book, items, sent: Sent):
        if book.kind != "epub":
            raise Problem("BookFusion only takes placed highlights for EPUB books, and this one is a PDF.")
        rows = []
        for quote, near, note in items:
            span = book.locate(quote, near)
            if not span:
                rows.append(("lost", quote))
                continue
            key = sent.key("bookfusion", book_id, f"{span.section}:{span.start}-{span.end}")
            if sent.has(key):
                rows.append(("already", quote))
                continue
            status, data = self.call("POST", "/api/user/highlights", {
                "book_id": int(book_id), "color": COLOR, "quote_text": book.quote(span), **book.bookfusion(span),
                **({"note": note} if note else {})})
            if status in (200, 201):
                try:
                    remote = json.loads(data).get("id")
                except (ValueError, AttributeError):
                    remote = None
                sent.add(key, remote, quote)
                rows.append(("sent", quote))
            else:
                print("BookFusion refused a highlight:", status, said(data), file=sys.stderr)
                rows.append(("failed", quote))
        return rows


# ---- new versions ----

def newer(theirs: str, ours: str) -> bool:
    numbers = [re.fullmatch(r"v?(\d+)\.(\d+)\.(\d+)", v) for v in (theirs, ours)]
    return all(numbers) and tuple(map(int, numbers[0].groups())) > tuple(map(int, numbers[1].groups()))


def latest(kind: str) -> dict:
    """The newest version on GitHub, if it is newer than this one. Nothing about the person is sent."""
    try:
        status, _, data = request("GET", f"{GITHUB}/repos/{REPO}/releases/latest",
                                  {"Accept": "application/vnd.github+json"}, timeout=10)
        if status != 200:
            return {}
        got = json.loads(data)
        if not newer(got["tag_name"], VERSION):
            return {}
        ending = ".apk" if kind == "phone" else "-Setup.exe"
        links = [a["browser_download_url"] for a in got["assets"] if a["name"].endswith(ending)]
    except (OSError, ValueError, KeyError, TypeError):
        return {}                       # offline: there is always a next time
    ours = f"https://github.com/{REPO}/releases/"
    return {"version": got["tag_name"].removeprefix("v"), "link": links[0]} if links and links[0].startswith(ours) else {}


# ---- the page's requests ----

class App:
    def __init__(self, device: Device):
        self.device = device
        self.zotero = (ZoteroOnline if device.kind == "phone" else Zotero)(device)
        self.readwise, self.bookfusion = Readwise(device), BookFusion(device)
        self.sent = Sent(device.folder)
        self.pen = pen.Pen(device.folder / "pen")
        self.pen.link = device.link(self.pen)
        self.settings = device.folder / "settings.json"
        if self.settings.exists():
            self.pen.hand = json.loads(self.settings.read_text("utf-8")).get("hand", self.pen.hand)
        self.opened: dict[str, matcher.Book] = {}
        self.lists: dict[str, list] = {}
        self.busy = threading.Lock()
        self.asked = time.time()        # when the page last asked for something

    def open(self, source: str, book_id: str, data: bytes | None = None) -> matcher.Book:
        name = f"{source}:{book_id}"
        if name not in self.opened:
            if data is None:
                data = {"zotero": self.zotero, "bookfusion": self.bookfusion}[source].read(book_id)
            try:
                book = matcher.open_book(data)
            except ValueError as e:
                raise Problem(str(e)) from e
            while len(self.opened) > 5:
                self.opened.pop(next(iter(self.opened)))
            self.opened[name] = book
        return self.opened[name]

    def reading(self, book: matcher.Book) -> None:
        """The book being scanned helps to settle what a scan says."""
        self.pen.fits = lambda text: max((c[0] for c in book.candidates(text)[:1]), default=0.0)

    def status(self, _):
        return {"zotero": self.zotero.ready(), "readwise": {"ready": bool(self.device.secret("readwise"))},
                "bookfusion": {"ready": bool(self.device.secret("bookfusion"))}}

    def update(self, _):
        return {} if self.device.store else latest(self.device.kind)

    def books(self, q):
        where = q["from"]
        if where not in self.lists or q.get("again"):
            self.lists[where] = {"zotero": self.zotero, "readwise": self.readwise,
                                 "bookfusion": self.bookfusion}[where].books()
        return self.lists[where]

    def open_from(self, q):
        book = self.open(q["from"], q["id"])
        self.reading(book)
        return {"title": book.title, "author": book.author, "kind": book.kind}

    def open_file(self, data: bytes):
        book_id = hashlib.sha256(data).hexdigest()[:16]
        book = self.open("file", book_id, data)
        self.reading(book)
        return {"id": book_id, "title": book.title, "author": book.author, "kind": book.kind}

    def match(self, q):
        book = self.open(q["from"], q["id"]) if q["from"] != "file" else self.opened.get(f"file:{q['id']}")
        if not book:
            raise Problem("Choose the book file again.")
        rows = matcher.match_scans(book, q["text"][:200_000])
        for r in rows:
            for p in r["places"]:
                p["near"] = book.fraction(matcher.Span(p["section"], p["start"], p["end"]))
        return rows

    def send(self, q):
        items = [(i["quote"], float(i["near"]), i.get("note", "").strip()) for i in q["items"] if i["quote"].strip()]
        target, book_id = q["to"], q.get("id", "")
        with self.busy:
            if target == "zotero":
                rows = self.zotero.send(book_id, self.open("zotero", book_id), items, self.sent)
            elif target == "bookfusion":
                rows = self.bookfusion.send(book_id, self.open("bookfusion", book_id), items, self.sent)
            elif book_id:
                rows = self.readwise.in_reader(book_id, items, self.sent)
            else:
                main = self.opened.get(f"{q['from']}:{q['from_id']}")
                if not main:
                    raise Problem("Open the book again.")
                rows = self.readwise.in_list(q["title"], q.get("author", ""), main, items, self.sent)
        return [{"result": r, "quote": t} for r, t in rows]

    def connect_readwise(self, q):
        self.readwise.connect(q["token"].strip())
        return {}

    def connect_zotero(self, q):
        self.zotero.connect(q["token"].strip())
        self.lists.pop("zotero", None)
        return {}

    def connect_bookfusion(self, _):
        return self.bookfusion.begin()

    def poll_bookfusion(self, _):
        return self.bookfusion.poll()

    def pen_status(self, q):
        return self.pen.status(max(0, int(q.get("after", 0))), int(q.get("seen", -1)), float(q.get("wait", 0)))

    def pen_start(self, _):
        self.pen.start()
        return self.pen.status()

    def pen_stop(self, _):
        self.pen.stop()
        return self.pen.status()

    def pen_hand(self, q):
        if q["hand"] in ("left", "right", "auto"):
            self.pen.hand = q["hand"]
            self.device.folder.mkdir(parents=True, exist_ok=True)
            self.settings.write_text(json.dumps({"hand": self.pen.hand}), "utf-8")
        return {}

    def pen_recording(self, _):
        return self.pen.recording()

    def disconnect(self, q):
        if q["from"] in ("readwise", "bookfusion", "zotero"):
            self.device.keep("zotero-online" if q["from"] == "zotero" and self.device.kind == "phone" else q["from"], None)
            self.lists.pop(q["from"], None)
        return {}


ACTIONS = {"status", "update", "books", "open_from", "match", "send", "connect_readwise", "connect_zotero", "connect_bookfusion",
           "poll_bookfusion", "disconnect", "pen_status", "pen_start", "pen_stop", "pen_hand", "pen_recording"}


def make_server(device: Device, port: int) -> tuple[ThreadingHTTPServer, App, str]:
    """The page's server. The page is only served to who knows the address with its key in it, so
    other programs and apps on the device don't get in."""
    app, token = App(device), secrets.token_urlsafe(24)

    class Handler(BaseHTTPRequestHandler):
        def log_message(self, *_):
            pass

        def reply(self, status, body, kind="application/json; charset=utf-8"):
            body = body if isinstance(body, bytes) else json.dumps(body).encode()
            try:
                self.send_response(status)
                self.send_header("Content-Type", kind)
                self.send_header("Content-Length", str(len(body)))
                self.send_header("Cache-Control", "no-store")
                self.send_header("X-Frame-Options", "DENY")
                self.send_header("Referrer-Policy", "no-referrer")
                self.end_headers()
                self.wfile.write(body)
            except (BrokenPipeError, ConnectionError):
                pass                    # the page has gone

        def ours(self) -> bool:
            """Only this device's own page: not another site, whatever name it gives this address."""
            host = (self.headers.get("Host") or "").rsplit(":", 1)[0]
            return host in ("127.0.0.1", "localhost")

        def do_GET(self):
            url = urllib.parse.urlparse(self.path)
            if self.ours() and url.path == "/icon.png":
                return self.reply(200, (HERE / "icon.png").read_bytes(), "image/png")
            key = urllib.parse.parse_qs(url.query).get("key", [""])[0]
            if not self.ours() or url.path != "/" or not secrets.compare_digest(key.encode(), token.encode()):
                return self.reply(404, {"error": "Not found"})
            page = (HERE / "page.html").read_text("utf-8").replace("{{TOKEN}}", token).replace("{{DEVICE}}", device.kind)\
                .replace("{{VERSION}}", VERSION)
            self.reply(200, page.encode(), "text/html; charset=utf-8")

        def do_POST(self):
            size = int(self.headers.get("Content-Length") or 0)
            sent_token = self.headers.get("X-Token") or ""
            if not self.ours() or not secrets.compare_digest(sent_token.encode(), token.encode()):
                return self.reply(403, {"error": "Close the app and open it again."})
            if size > 400_000_000:
                return self.reply(413, {"error": "That file is too big."})
            app.asked = time.time()
            body, action = self.rfile.read(size), self.path.removeprefix("/api/")
            try:
                if action == "open_file":
                    self.reply(200, app.open_file(body))
                elif action in ACTIONS:
                    self.reply(200, getattr(app, action)(json.loads(body or b"{}")))
                else:
                    self.reply(404, {"error": "Not found"})
            except Problem as e:
                self.reply(400, {"error": str(e)})
            except Exception as e:
                import traceback
                traceback.print_exc()
                self.reply(500, {"error": f"Something went wrong ({type(e).__name__}). Try again."})

    ThreadingHTTPServer.daemon_threads = True
    return ThreadingHTTPServer(("127.0.0.1", port), Handler), app, token
