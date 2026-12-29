"""What a Scanmarker Air sends over Bluetooth, taken in without Scanmarker's app.

The pen sends no text. It sends each scan as a compressed black and white
picture, between a start and an end mark. reader.py turns it into words. The
last scans are also kept as they came, to look into any that read badly.

The Bluetooth connection itself is the device's part: a link has start() and stop(),
calls take() with what arrives and tell() when the connection changes.
"""

from __future__ import annotations

import json
import queue
import threading
import time
from pathlib import Path

SERVICE = "7c6b5200-a002-b001-c001-0709147c6b52"
FROM_PEN = "7c6b5200-a002-b001-c003-0709147c6b52"

# Two generations of pen mark the parts of what they send differently.
MARKS = {
    1: {"start": b"\xff\xff\xff\x00", "end": b"\xff\xff\xff\x07"},
    2: {"start": b"\xff\xff\xff\x04\x00", "end": b"\xff\xff\xff\x04\x07"},
}
QUIET = 2.0         # seconds without data that end a scan whose end mark got lost
LONGEST = 2_000_000
KEEP = 40
NOT_FOUND = ("No pen found yet. Turn the pen on, and close the Scanmarker app on your phone and computer, "
             "because the pen talks to one device at a time.")


class Pen:
    def __init__(self, folder: Path):
        self.folder = folder
        self.link = None                # set by the device
        self.state = "off"              # off, looking, connected
        self.why = ""
        self.scans = len(list(folder.glob("scan-*.json"))) if folder.exists() else 0
        self.packets: list[tuple[float, bytes]] = []
        self.size = 0
        self.last = 0.0
        self.lock = threading.Lock()
        self.changed = threading.Condition()
        self.version = 0
        self.wanted = False
        self.hand = "left"
        self.fits = None                # how well a text fits the open book
        self.lines: list[dict] = []     # what has been read, in order
        self.todo: queue.Queue[bytes] = queue.Queue()
        threading.Thread(target=self.read, daemon=True).start()
        threading.Thread(target=self.watch, daemon=True).start()

    def news(self) -> None:
        with self.changed:
            self.version += 1
            self.changed.notify_all()

    def status(self, after: int = 0, seen: int = -1, wait: float = 0) -> dict:
        """seen and wait: answer only once something is new since version seen, or after so many seconds."""
        with self.changed:
            self.changed.wait_for(lambda: self.version != seen, timeout=min(wait, 25))
        return {"state": self.state, "why": self.why, "scans": self.scans, "lines": self.lines[after:],
                "read": len(self.lines), "hand": self.hand, "reading": self.todo.unfinished_tasks > 0,
                "version": self.version}

    def tell(self, state: str, why: str = "") -> None:
        if (state, why) != (self.state, self.why):
            self.state, self.why = state, why
            self.news()

    def read(self) -> None:
        while True:
            data = self.todo.get()
            try:
                import reader
                begun = time.time()
                text, sure = reader.words(data, self.hand, self.fits)
                line = {"text": text, "sure": round(sure, 2), "took": round(time.time() - begun, 2)}
            except Exception as e:
                if type(e).__name__ != "Unreadable":
                    import traceback
                    traceback.print_exc()
                    e = "Something went wrong while reading that scan. Scan it again."
                line = {"text": "", "why": str(e)}
            self.lines.append(line)
            self.todo.task_done()
            self.news()

    def start(self) -> None:
        if not self.wanted:
            self.wanted = True
            self.tell("looking")
            self.link.start()

    def stop(self) -> None:
        if self.wanted:
            self.wanted = False
            self.link.stop()
            self.save()
            self.tell("off")

    # ---- one scan ----

    def take(self, data) -> None:
        data = bytes(data)
        with self.lock:
            if self.size < LONGEST:
                self.packets.append((time.time(), data))
                self.size += len(data)
            self.last = time.time()
            # A mark can be cut in two by the end of a packet.
            tail = b"".join(d for _, d in self.packets[-3:])
            done = any(m["end"] in tail for m in MARKS.values())
        if done:
            self.save()

    def watch(self) -> None:
        while True:
            time.sleep(0.5)
            if self.packets and time.time() - self.last > QUIET:
                self.save()

    def save(self) -> None:
        with self.lock:
            packets, self.packets, self.size = self.packets, [], 0
        data = b"".join(d for _, d in packets)
        # Battery reports come between scans and are not kept.
        if not any(m["start"] in data for m in MARKS.values()):
            return
        self.todo.put(data)
        self.news()
        self.folder.mkdir(parents=True, exist_ok=True)
        self.scans += 1
        begun = packets[0][0]
        path = self.folder / f"scan-{int(begun * 1000)}-{self.scans:04d}.json"
        path.write_text(json.dumps({"packets": [[round(t - begun, 4), d.hex()] for t, d in packets]}), "utf-8")
        for old in sorted(self.folder.glob("scan-*.json"))[:-KEEP]:
            old.unlink()

    def recording(self) -> list[dict]:
        files = sorted(self.folder.glob("scan-*.json"))[-KEEP:] if self.folder.exists() else []
        return [{"name": f.name, **json.loads(f.read_text("utf-8"))} for f in files]
