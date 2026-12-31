"""Tries the Android app in an emulator: opens a book, plays pen scans into it and looks for the highlight.

    python tests/android.py app-debug.apk

Needs adb with one device, the websockets package, and a build with -PforEmulator.
"""

import asyncio
import base64
import json
import os
import re
import subprocess
import sys
import time
import urllib.request
from pathlib import Path

import websockets

DATA = Path(__file__).resolve().parent / "data"
NAME = "io.github.perlsowisdom.analogtodigital"
CODE = "io.github.perlsowisdom.highlighter"
SLOW = float(os.environ.get("SLOW", 1))         # for an emulator without a hardware boost
PASSAGE = "twice she had peeped into the book her sister was reading, but it had no pictures or conversations in it, “and"


def adb(*args, **kw):
    return subprocess.run(["adb", *args], capture_output=True, text=True, timeout=300 * SLOW, **kw).stdout


async def main():
    print(adb("install", "-r", "-g", sys.argv[1]))
    adb("logcat", "-c")
    adb("shell", "am", "start", "-n", f"{NAME}/{CODE}.MainActivity")
    direct = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    begun, page = time.time(), None
    while not page:
        if time.time() > begun + 120 * SLOW:
            print(adb("logcat", "-d", "-t", "200"))
            sys.exit("The app's page didn't open.")
        time.sleep(1)
        socket = re.search(r"webview_devtools_remote_\d+", adb("shell", "cat", "/proc/net/unix"))
        if socket:
            adb("forward", "tcp:9333", f"localabstract:{socket.group()}")
            try:
                pages = json.loads(direct.open("http://127.0.0.1:9333/json", timeout=30).read())
                page = next((p["webSocketDebuggerUrl"] for p in pages if "127.0.0.1:8766" in p["url"]), None)
            except OSError:
                pass
    print("page open after", round(time.time() - begun, 1), "s")

    async with websockets.connect(page, max_size=None, proxy=None, ping_interval=None) as web:
        async def run(code):
            await web.send(json.dumps({"id": 1, "method": "Runtime.evaluate", "params": {
                "expression": f"(async () => {{ {code} }})()", "awaitPromise": True, "returnByValue": True}}))
            while True:
                answer = json.loads(await web.recv())
                if answer.get("id") == 1:
                    result = answer["result"]
                    if "exceptionDetails" in result:
                        sys.exit(json.dumps(result["exceptionDetails"])[:900])
                    return result["result"].get("value")

        async def until(code, seconds=60):
            end = time.time() + seconds * SLOW
            while time.time() < end:
                value = await run(f"return {code}")
                if value:
                    return value
                await asyncio.sleep(0.2)
            print(adb("logcat", "-d", "-t", "150", "highlighter:V", "AndroidRuntime:E", "*:S"))
            sys.exit(f"Waited in vain for {code}. Page: {await run('return document.body.innerText')}")

        await until("typeof opened === 'function' && document.readyState === 'complete'")
        kinds = ["alice.epub"] + (["alice.pdf"] if "--pdf" in sys.argv else [])
        for name in kinds:
            book = base64.b64encode((DATA / name).read_bytes()).decode()
            await run(f"const f = new File([Uint8Array.from(atob('{book}'), c => c.charCodeAt(0))], '{name}');"
                      "const b = await ask('open_file', f);"
                      "opened({ from: 'file', id: b.id, title: 'Alice', author: '', format: b.kind.toUpperCase() });")
            for n in (1, 2, 3):
                scan = base64.b64encode((DATA / f"left{n}.scan").read_bytes()).decode()
                begun = time.time()
                adb("shell", "am", "broadcast", "-n", f"{NAME}/{CODE}.PretendPen", "--es", "scan", scan)
                await until(f"work.lines.filter(l => l.text).length >= {n}")
                print(name, "scan", n, "read after", round(time.time() - begun, 2), "s")
            print("reading took", await run("return (await ask('pen_status')).lines.map(l => l.took)"))
            await until("document.querySelector('.hit mark')?.textContent.includes('and')")
            found = await run("return document.querySelector('.hit mark').textContent")
            print(name, "found:", found)
            assert found == PASSAGE, found
        # A pen that types is a keyboard to Android. Its text gets in without a tap on the page.
        await run("await choosePen('types'); work.lines = []; work.hits = []; showBook()")
        # It may also be an on-screen keyboard, which needs a focused text box. Android's own keyboard stays away.
        await until("document.activeElement.id === 'line'")
        await asyncio.sleep(2)
        keyboard = adb("shell", "dumpsys", "input_method")
        print("keyboard:", re.findall(r"mInputShown=\w+|mServedInputConnection=.*|mStartedInputConnection=.*", keyboard))
        assert "mInputShown=true" not in keyboard, "the keyboard covers the page"
        adb("shell", "input", "text", "So%sshe%swas%sconsidering%sin%sher%sown%smind")
        await until("document.querySelector('.hit mark')?.textContent.includes('considering')")
        print("typed:", await run("return document.querySelector('.hit mark').textContent"))
        await run("await choosePen('air')")
        if "SHOW" in os.environ:
            await run("document.querySelector(" + repr(os.environ["SHOW"]) + ").scrollIntoView()")
        # Sign-ins go through the phone's key store, and the connection to the pen starts.
        why = await run("try { await ask('connect_zotero', { token: 'short' }) } catch (e) { return e.message }")
        assert "isn't a Zotero key" in why, why
        # An encrypted connection to the real Zotero, which refuses a made-up key
        why = await run("try { await ask('connect_zotero', { token: 'madeUpKeyForATest' }) } catch (e) { return e.message }")
        assert "didn't accept that key" in why, why
        await run("await ask('pen_start')")
        print("pen:", await until("pen.why.length > 25 && pen.why", 40))
        # Android's Back goes back through the screens, and then leaves the app without closing it.
        await until("at.screen === 'book'")
        adb("shell", "input", "keyevent", "BACK")
        await until("at.screen === 'books' && !at.depth")
        await run("await openBook(work.book)")
    with open("phone.png", "wb") as f:
        f.write(subprocess.run(["adb", "exec-out", "screencap", "-p"], capture_output=True).stdout)
    if "SHOW" in os.environ:            # the screen, small enough for a log
        from PIL import Image
        import io
        small = io.BytesIO()
        Image.open("phone.png").convert("RGB").resize((540, 1170)).save(small, "JPEG", quality=60)
        print("SCREEN " + base64.b64encode(small.getvalue()).decode())
    errors = adb("logcat", "-d", "highlighter:V", "AndroidRuntime:E", "DEBUG:V", "libc:F", "*:S")
    assert not re.search("Crash|FATAL|Fatal signal| E highlighter", errors), errors
    print("page: ok")


def settle():
    """Waits until a freshly booted emulator has set itself up. Meanwhile it changes system packages and restarts
    Play services, and then Android closes other apps' windows and opens them anew."""
    begun = time.time()
    while time.time() < begun + 180 * SLOW:
        adb("logcat", "-c")
        time.sleep(15)
        if not re.search(r"\(adj -?\d+\): change |Process com\.google\.android\.gms\S* .*has died", adb("logcat", "-d")):
            break
    print("emulator settled after", round(time.time() - begun), "s")


def taken_down() -> bool:
    """Whether Android ended the app because Google Play services stopped. WebView uses its fonts, so that ends every
    app with a page in it. In a fresh emulator Play services restarts now and then. Any other end is the app's own."""
    return bool(re.search(rf"Killing \d+:{NAME}/\S+ .*depends on provider com\.google\.android\.gms/", adb("logcat", "-d")))


def again(what, *args):
    """Does it once more for each time that Play services took the app down, at most three times."""
    for left in (3, 2, 1, 0):
        adb("logcat", "-c")
        try:
            return what(*args)
        except (Exception, SystemExit):
            if not left or not taken_down():
                raise
            print("Play services stopped, and Android ended the app with it. Once more.")


def start(n: int):
    """Opens the app from nothing. Everything loads at once then."""
    adb("shell", "am", "force-stop", NAME)
    adb("shell", "am", "start", "-W", "-n", f"{NAME}/{CODE}.MainActivity")
    first = adb("shell", "pidof", NAME).split()
    time.sleep(4)
    assert first and adb("shell", "pidof", NAME).split()[:1] == first[:1], f"The app stopped by itself at start {n}."
    crashes = adb("logcat", "-d", "-b", "crash")
    assert NAME not in crashes, "Something crashed."


settle()
try:
    again(lambda: asyncio.run(main()))
    for n in range(12):
        again(start, n + 1)
    print("started 12 times")
except BaseException:
    # Windows that Android opened anew, with what had changed as a number: android.content.pm.ActivityInfo.CONFIG_*
    print("ANEW", "\n".join(l for l in adb("logcat", "-d", "-b", "events").splitlines() if "relaunch" in l or "wm_on_destroy" in l))
    print("CRASHES", adb("logcat", "-d", "-b", "crash"))
    print("LAST", "\n".join(l for l in adb("logcat", "-d", "-t", "1500").splitlines()
                            if re.search("highlighter|analogtodigital|chromium|cr_|WebView|lowmemory|libc |DEBUG|Zygote|ActivityManager", l)))
    raise
