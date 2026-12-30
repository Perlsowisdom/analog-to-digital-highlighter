"""Stands in for Zotero, Readwise and BookFusion. Nothing here reaches the real ones."""

import json
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

KEY = "testkey0123456789"


class Services:
    def __init__(self, book: bytes, path: str):
        self.annotations: list[dict] = []
        self.leaks: list[str] = []          # sign-ins that reached a place they shouldn't
        self.release: dict = {}
        outer = self
        attachment = {"key": "EPUB0001", "data": {"key": "EPUB0001", "parentItem": "BOOK0001", "title": "file",
                                                  "contentType": "application/epub+zip"}}
        parent = {"key": "BOOK0001", "data": {"title": "Alice"}, "meta": {"creatorSummary": "Carroll"}}

        class Handler(BaseHTTPRequestHandler):
            def log_message(self, *_):
                pass

            def out(self, status, body, headers=None):
                body = body if isinstance(body, bytes) else json.dumps(body).encode()
                self.send_response(status)
                for name, value in {"Zotero-Server-ID": "S", **(headers or {})}.items():
                    self.send_header(name, value)
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)

            def do_GET(self):
                size = int(self.headers.get("Content-Length") or 0)
                body = json.loads(self.rfile.read(size) or b"null") if size else None
                path = self.path
                if path == "/stored-file":
                    if self.headers.get("Authorization") or self.headers.get("Zotero-API-Key"):
                        outer.leaks.append(path)
                    return self.out(200, book)
                # Zotero, on the computer and online
                if path == "/keys/current":
                    return self.out(200, {"userID": 5, "access": {"user": {"library": True, "write": True}}})
                if path == "/api/local/authorize":
                    return self.out(200, {"key": KEY, "remember": True})
                if path.startswith("/users/5/") and self.headers.get("Zotero-API-Key") != KEY:
                    return self.out(403, b"Forbidden")
                if path.startswith(("/users/5/", "/api/users/0/")):
                    if path.endswith("/file"):
                        elsewhere = f"http://localhost:{outer.server.server_address[1]}/stored-file"
                        return self.out(302, b"", {"Location": elsewhere})
                    if path.endswith("/file/view/url"):
                        return self.out(200, Path(outer.path).resolve().as_uri().encode())
                    if "/children" in path:
                        rows = [{"data": a} for a in outer.annotations]
                        return self.out(200, rows, {"Total-Results": str(len(rows))})
                    if self.command == "POST":
                        outer.annotations.extend(body)
                        return self.out(200, {"successful": {str(i): a for i, a in enumerate(body)}, "failed": {}})
                    return self.out(200, [attachment if "itemType=attachment" in path else parent], {"Total-Results": "1"})
                if path.endswith("/releases/latest"):
                    return self.out(200, outer.release)
                # Readwise
                if path == "/api/v2/auth/":
                    return self.out(204 if self.headers.get("Authorization") == f"Token {KEY}" else 401, b"")
                if path == "/api/v2/highlights/":
                    return self.out(200, [])
                # BookFusion
                if path == "/api/user/auth/device":
                    return self.out(200, {"device_code": "d", "user_code": "ABCD", "interval": 1})
                if path == "/api/user/auth/token":
                    return self.out(200, {"access_token": KEY})
                if path == "/api/user/books/77/download":
                    return self.out(200, {"url": f"http://localhost:{outer.server.server_address[1]}/stored-file"})
                if path == "/api/user/highlights":
                    return self.out(201, {"id": 1})
                self.out(404, b"Not found")

            do_POST = do_GET

        self.path = path
        self.server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.address = f"http://127.0.0.1:{self.server.server_address[1]}"
        threading.Thread(target=self.server.serve_forever, daemon=True).start()

    def close(self):
        self.server.shutdown()
        self.server.server_close()
