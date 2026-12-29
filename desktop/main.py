"""Analog to Digital Highlighter on a computer: the app in a window of its own."""

from __future__ import annotations

import json
import os
import shutil
import subprocess
import sys
import threading
import time
import urllib.request
import webbrowser
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE.parent / "core"), str(HERE)]

import keyring

import app
import bluetooth
import pen
import reader

BASE = Path(os.environ.get("LOCALAPPDATA") or Path.home() / ".local/share")
FOLDER = Path(os.environ.get("ADH_FOLDER") or BASE / "AnalogToDigitalHighlighter")
OLD_FOLDER, OLD_NAME = BASE / "ScanToEbook", "Scan to Ebook"       # from before the app had its name
PORT = 8766


class Computer(app.Device):
    kind = "computer"
    folder = FOLDER

    def link(self, the_pen: pen.Pen):
        return bluetooth.Link(the_pen)

    def secret(self, name):
        return keyring.get_password(app.NAME, name) or keyring.get_password(OLD_NAME, name)

    def keep(self, name, value):
        if value:
            keyring.set_password(app.NAME, name, value)
        else:
            for service in (app.NAME, OLD_NAME):
                if keyring.get_password(service, name):
                    keyring.delete_password(service, name)


def move_in() -> None:
    """Takes over what the first version of the app remembered."""
    if FOLDER.exists():
        return
    FOLDER.mkdir(parents=True)
    for name in ("sent.json", "settings.json"):
        if (OLD_FOLDER / name).exists():
            shutil.copy2(OLD_FOLDER / name, FOLDER / name)


def get_ready() -> None:
    """Loads the text recognition while the window opens."""
    from recogniser import Recogniser
    model = Recogniser(HERE.parent / "model" / "recognise.onnx")
    reader.use(model)
    import numpy as np
    model.run(np.zeros((1, 3, 48, 480), np.float32))


def browser() -> str | None:
    """Microsoft Edge, which comes with Windows, or Chrome."""
    places = []
    for root in ("ProgramFiles(x86)", "ProgramFiles", "LOCALAPPDATA"):
        if os.environ.get(root):
            places += [Path(os.environ[root]) / "Microsoft/Edge/Application/msedge.exe",
                       Path(os.environ[root]) / "Google/Chrome/Application/chrome.exe"]
    places.sort(key=lambda p: p.name == "chrome.exe")
    found = next((str(p) for p in places if p.exists()), None)
    return found or next(filter(None, map(shutil.which, ("microsoft-edge", "google-chrome", "chromium"))), None)


def open_window(url: str):
    """The app's window, as a process that ends when it closes, or None if a normal browser tab was opened."""
    program = browser()
    if not program:
        webbrowser.open(url)
        return None
    return subprocess.Popen([program, f"--app={url}", f"--user-data-dir={FOLDER / 'window'}", "--window-size=960,1000",
                             "--no-first-run", "--no-default-browser-check", "--disable-background-mode",
                             "--disable-extensions", *os.environ.get("ADH_BROWSER_ARGS", "").split()])


def already_open(note: Path) -> str | None:
    """The address of the app if it is running."""
    try:
        url = json.loads(note.read_text("utf-8"))["url"]
        direct = urllib.request.build_opener(urllib.request.ProxyHandler({}))
        with direct.open(url, timeout=2) as answer:
            return url if app.NAME.encode() in answer.read() else None
    except (OSError, ValueError, KeyError):
        return None


def main() -> None:
    if sys.stderr is None or "--log" in sys.argv:       # no console: keep a log
        FOLDER.parent.mkdir(parents=True, exist_ok=True)
        move_in()
        sys.stdout = sys.stderr = open(FOLDER / "log.txt", "w", encoding="utf-8", buffering=1)
    move_in()
    note = FOLDER / "running.json"
    running = already_open(note)
    if running:
        open_window(running)
        return
    device = Computer()
    try:
        server, the_app, key = app.make_server(device, PORT)
    except OSError:                                     # another program has that port
        server, the_app, key = app.make_server(device, 0)
    url = f"http://127.0.0.1:{server.server_address[1]}/?key={key}"
    threading.Thread(target=server.serve_forever, daemon=True).start()
    threading.Thread(target=get_ready, daemon=True).start()
    note.write_text(json.dumps({"url": url}), "utf-8")
    window = open_window(url) if "--no-window" not in sys.argv else None
    the_app.asked = time.time() + 30                    # time to open
    try:
        while True:
            time.sleep(1)
            quiet = time.time() - the_app.asked
            # The page asks for news at least every 20 seconds while it is open.
            if quiet > 90 or quiet > 3 and window and window.poll() is not None and the_app.asked < time.time() - 25:
                break
    except KeyboardInterrupt:
        pass
    the_app.pen.stop()
    time.sleep(0.5)                                     # let the pen go
    note.unlink(missing_ok=True)


if __name__ == "__main__":
    main()
