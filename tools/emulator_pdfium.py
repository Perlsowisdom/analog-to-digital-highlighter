"""Makes a PDFium package for the emulator, whose processor PyPI's Android packages leave out. Only for testing.

    python tools/emulator_pdfium.py folder
"""

import base64
import hashlib
import io
import json
import sys
import tarfile
import urllib.request
import zipfile
from pathlib import Path

VERSION = "5.16.1"
get = lambda url: urllib.request.urlopen(url).read()

files = json.loads(get(f"https://pypi.org/pypi/pypdfium2/{VERSION}/json"))["urls"]
phone = zipfile.ZipFile(io.BytesIO(get(next(f["url"] for f in files if "android_23_arm64" in f["filename"]))))
engine = tarfile.open(fileobj=io.BytesIO(get(
    "https://github.com/bblanchon/pdfium-binaries/releases/latest/download/pdfium-android-x64.tgz")))
inside = {n: phone.read(n) for n in phone.namelist()}
inside["pypdfium2_raw/libpdfium.so"] = engine.extractfile("lib/libpdfium.so").read()
info = f"pypdfium2-{VERSION}.dist-info/"
inside[info + "WHEEL"] = inside[info + "WHEEL"].replace(b"arm64_v8a", b"x86_64")
hashed = lambda data: base64.urlsafe_b64encode(hashlib.sha256(data).digest()).rstrip(b"=").decode()
inside[info + "RECORD"] = "\n".join(
    f"{n},," if n == info + "RECORD" else f"{n},sha256={hashed(b)},{len(b)}" for n, b in inside.items()).encode()
to = Path(sys.argv[1]).resolve() / f"pypdfium2-{VERSION}-py3-none-android_23_x86_64.whl"
with zipfile.ZipFile(to, "w", zipfile.ZIP_DEFLATED) as z:
    for n, b in inside.items():
        z.writestr(n, b)
print(to)
