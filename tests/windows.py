"""Tests the installed app's own parts on Windows: the window, the sign-ins and Bluetooth."""

import json
import os
import subprocess
import sys
import time
import urllib.request
from pathlib import Path

ROOT = Path(os.environ["ADH_ROOT"])
sys.path[:0] = [str(ROOT / "core"), str(ROOT / "desktop")]

import app
import main

computer = main.Computer()
computer.keep("test", "sign-in")
assert computer.secret("test") == "sign-in"
computer.keep("test", None)
assert computer.secret("test") is None
print("sign-ins: ok")

folder = main.FOLDER
process = subprocess.Popen([ROOT / "python/pythonw.exe", ROOT / "desktop/main.py"])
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
ask("open_file", (Path(__file__).parent / "data/alice.epub").read_bytes())
ask("pen_start")
time.sleep(12)
pen = ask("pen_status")
print("pen, on a computer without Bluetooth:", pen["state"], pen["why"])
assert pen["state"] == "looking" and pen["why"]
windows = subprocess.run(["powershell", "-c", "(Get-Process msedge,chrome -ErrorAction SilentlyContinue).MainWindowTitle"],
                         capture_output=True, text=True).stdout
print("window:", windows.strip())
assert app.NAME in windows
subprocess.run(["powershell", "-c", "Add-Type -AssemblyName System.Windows.Forms,System.Drawing;"
                "$b=[Windows.Forms.Screen]::PrimaryScreen.Bounds;$i=New-Object Drawing.Bitmap $b.Width,$b.Height;"
                "[Drawing.Graphics]::FromImage($i).CopyFromScreen(0,0,0,0,$i.Size);$i.Save('window.png')"])
if "SHOW" in os.environ:                # the screen, small enough for a log
    subprocess.run(["powershell", "-c", "Add-Type -AssemblyName System.Drawing;$i=[Drawing.Image]::FromFile((Resolve-Path window.png));"
                    "$m=New-Object IO.MemoryStream;$i.Save($m,[Drawing.Imaging.ImageFormat]::Jpeg);"
                    "'SCREEN '+[Convert]::ToBase64String($m.ToArray())"])

# Opening it again shows a window of the same app, and closing the windows ends it.
again = subprocess.run([ROOT / "python/pythonw.exe", ROOT / "desktop/main.py"], timeout=30)
assert again.returncode == 0
subprocess.run(["powershell", "-c", "Get-Process msedge,chrome -ErrorAction SilentlyContinue | "
                "ForEach-Object { $_.CloseMainWindow() } | Out-Null; Start-Sleep 3; "
                "Get-Process msedge,chrome -ErrorAction SilentlyContinue | Stop-Process -Force"])
process.wait(timeout=120)
print("closed: ok")
log = (folder / "log.txt").read_text("utf-8")
print("log:", log)
assert "Traceback" not in log
