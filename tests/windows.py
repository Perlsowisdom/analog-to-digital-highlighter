"""Tests the installed app on Windows: the window, the pen's part, the sign-ins and closing.

    python tests/windows.py FOLDER_OF_THE_APP

Needs the keyring package, which kept the sign-ins up to version 0.2.
"""

import json
import os
import subprocess
import sys
import time
import urllib.error
import urllib.request
from pathlib import Path

import keyring

NAME = "Analog to Digital Highlighter"
DATA = Path(__file__).parent / "data"
program = Path(sys.argv[1]) / f"{NAME}.exe"
assert not (program.parent / "python").exists(), "the earlier version is still there"
folder = Path(os.environ["LOCALAPPDATA"]) / "AnalogToDigitalHighlighter"
for name in ("bookfusion", "readwise"):             # the first one moves aside for the second
    keyring.set_password(NAME, name, "a sign-in")
(folder / "running.json").unlink(missing_ok=True)

process = subprocess.Popen([program, "--play", *(DATA / f"left{n}.scan" for n in (1, 2, 3))])
direct = urllib.request.build_opener(urllib.request.ProxyHandler({}))
end = time.time() + 60
while not (folder / "running.json").exists() and time.time() < end:
    time.sleep(0.5)
url = json.loads((folder / "running.json").read_text())["url"]
key = url.partition("key=")[2]


def ask(action, body=b"{}"):
    with direct.open(urllib.request.Request(url.partition("?")[0] + "api/" + action, body, {"X-Token": key}), timeout=40) as r:
        return json.loads(r.read())


status = ask("status")
print("status:", status)
assert "Zotero isn't open" in status["zotero"]["why"]
assert status["readwise"]["ready"] and status["bookfusion"]["ready"], "the earlier version's sign-ins are lost"
ask("disconnect", b'{"from": "readwise"}')
status = ask("status")
assert not status["readwise"]["ready"] and status["bookfusion"]["ready"], status
ask("disconnect", b'{"from": "bookfusion"}')
assert not keyring.get_password(NAME, "readwise") and not keyring.get_password(NAME, "bookfusion")
print("sign-ins: ok")
# An encrypted connection to the real Readwise, which refuses a made-up token
try:
    ask("connect_readwise", b'{"token": "made-up-for-a-test"}')
    sys.exit("Readwise took a made-up token")
except urllib.error.HTTPError as e:
    why = json.loads(e.read())["error"]
assert "didn't accept" in why, why
print("encrypted connection: ok")
for name in ("alice.epub", "alice.pdf"):
    book = ask("open_file", (DATA / name).read_bytes())
    while (pen := ask("pen_status"))["read"] < 3:
        time.sleep(0.2)
    text = "\n".join(line["text"] for line in pen["lines"])
    (hit,) = ask("match", json.dumps({"from": "file", "id": book["id"], "text": text}).encode())
    print(name, hit["status"], hit["places"][0]["quote"], "reading took", [line["took"] for line in pen["lines"]])
    assert hit["status"] == "found"
ask("pen_start")
time.sleep(12)
pen = ask("pen_status")
print("pen, on a computer without Bluetooth:", pen["state"], pen["why"])
assert pen["state"] == "looking" and pen["why"]
windows = subprocess.run(["powershell", "-c", "(Get-Process msedge,chrome -ErrorAction SilentlyContinue).MainWindowTitle"],
                         capture_output=True, text=True).stdout
print("window:", windows.strip())
assert NAME in windows
subprocess.run(["powershell", "-c", "Add-Type -AssemblyName System.Windows.Forms,System.Drawing;"
                "$b=[Windows.Forms.Screen]::PrimaryScreen.Bounds;$i=New-Object Drawing.Bitmap $b.Width,$b.Height;"
                "[Drawing.Graphics]::FromImage($i).CopyFromScreen(0,0,0,0,$i.Size);$i.Save('window.png')"])
if "SHOW" in os.environ:                # the screen, small enough for a log
    subprocess.run(["powershell", "-c", "Add-Type -AssemblyName System.Drawing;$i=[Drawing.Image]::FromFile((Resolve-Path window.png));"
                    "$m=New-Object IO.MemoryStream;$i.Save($m,[Drawing.Imaging.ImageFormat]::Jpeg);"
                    "'SCREEN '+[Convert]::ToBase64String($m.ToArray())"])

# Opening it again shows a window of the same app, and closing the windows ends it.
again = subprocess.run([program], timeout=30)
assert again.returncode == 0
subprocess.run(["powershell", "-c", "Get-Process msedge,chrome -ErrorAction SilentlyContinue | "
                "ForEach-Object { $_.CloseMainWindow() } | Out-Null; Start-Sleep 3; "
                "Get-Process msedge,chrome -ErrorAction SilentlyContinue | Stop-Process -Force"])
process.wait(timeout=120)
print("closed: ok")
log = (folder / "log.txt").read_text("utf-8")
print("log:", log)
assert "Crash" not in log
