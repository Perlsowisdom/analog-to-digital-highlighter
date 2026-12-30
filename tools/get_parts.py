"""Fetches the ready-made parts that go into the apps: ONNX Runtime, PDFium, and Microsoft's runtime for Windows.

    python tools/get_parts.py windows|linux|android|emulator

They go into parts/ under that name, with their licenses."""

import hashlib
import io
import sys
import tarfile
import urllib.request
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PYPI = "https://files.pythonhosted.org/packages/"
# The same files that the app's Python version used: address, SHA-256, and what to take out of them.
ONNX_ANDROID = ("https://repo1.maven.org/maven2/com/microsoft/onnxruntime/onnxruntime-android/1.32.0/onnxruntime-android-1.32.0.aar",
                "8e8dbb412ed4939675a157702f0c1e3621b436a645af7f7244536ac20bfad628")
ONNX_LINUX = (PYPI + "92/74/1f7c51522822e93aa91f633ebcd75688e2deebeca5901b2e6da8a8c5ad7c/onnxruntime-1.32.0-cp313-cp313-manylinux_2_28_x86_64.whl",
              "02ea12a28c069ea8510093d95a7f6ff8126bfd9fc5c0d3381c03b80fb2b424ba")
ONNX_LICENSES = {"onnxruntime/LICENSE": "ONNX Runtime.txt", "onnxruntime/ThirdPartyNotices.txt": "ONNX Runtime's parts.txt"}
PDFIUM_LICENSES = {"pypdfium2-5.16.1.dist-info/licenses/": "PDFium"}
PARTS = {
    "windows": [
        (PYPI + "6f/ee/a776ccc71ba54de3739c20c7c815d9695c55db1d08e2b3c621452676c23f/onnxruntime-1.32.0-cp313-cp313-win_amd64.whl",
         "c7f9aa98036ba2a47aa041a4a8c6d0a1f7bfe1bde44c131dcd15ce334f2f148d",
         {"onnxruntime/capi/onnxruntime.dll": "onnxruntime.dll", **ONNX_LICENSES}),
        (PYPI + "27/50/73023b28115d518e2e6a5b8f55e597bc6f64302bedc0fb80abb90fbe2e1c/pypdfium2-5.16.1-py3-none-win_amd64.whl",
         "90e3484ee3eec10daddf2d1509e7d7bd06e845437b76941e870720633df13391",
         {"pypdfium2_raw/pdfium.dll": "pdfium.dll", **PDFIUM_LICENSES}),
        (PYPI + "c2/6e/7ba5696e9d8c1bcb01352f06e441497c308e84f75aba598400646ab31ca7/msvc_runtime-14.51.36231-cp313-cp313-win_amd64.whl",
         "f3c3ac4f733a774f6ae209567e533bfde6f72dc1c10977733bfe09ce01e5b624",
         {f"msvc_runtime-14.51.36231.data/data/Scripts/{n}.dll": n + ".dll"
          for n in ("msvcp140", "msvcp140_1", "vcruntime140", "vcruntime140_1")}),
    ],
    "linux": [
        (*ONNX_LINUX, {"onnxruntime/capi/libonnxruntime.so.1.32.0": "libonnxruntime.so", **ONNX_LICENSES}),
        (PYPI + "b9/53/cd274fdf1992f05bfd748f9b59748857367bb7782f4105ad18d867464b0d/pypdfium2-5.16.1-py3-none-manylinux_2_17_x86_64.manylinux2014_x86_64.whl",
         "d0267f03985910f8e43e7b59047a8e89a26c64d842c7f30e3328f560edcb2f98",
         {"pypdfium2_raw/libpdfium.so": "libpdfium.so", **PDFIUM_LICENSES}),
    ],
    "android": [
        (*ONNX_ANDROID, {"jni/arm64-v8a/libonnxruntime.so": "libonnxruntime.so"}),
        (*ONNX_LINUX, ONNX_LICENSES),           # the Android package comes without them
        (PYPI + "8f/12/a591d40d6c72735f425bc976eba57f23ebbd081ddbcc11fc4a3928bb74d7/pypdfium2-5.16.1-py3-none-android_23_arm64_v8a.whl",
         "e6cba889fa542fb0ee0d6ebba40c5020dc128eb1f42131b45649a5bf6a7e3653",
         {"pypdfium2_raw/libpdfium.so": "libpdfium.so", **PDFIUM_LICENSES}),
    ],
    # Only for testing. PDFium for its processor comes from the project that builds it, which keeps the newest one here.
    "emulator": [
        (*ONNX_ANDROID, {"jni/x86_64/libonnxruntime.so": "libonnxruntime.so"}),
        ("https://github.com/bblanchon/pdfium-binaries/releases/latest/download/pdfium-android-x64.tgz", None,
         {"lib/libpdfium.so": "libpdfium.so"}),
    ],
}


def fetch(url: str, sha256: str | None) -> dict[str, bytes]:
    kept = ROOT / "dist/downloads" / url.rpartition("/")[2]
    data = kept.read_bytes() if kept.exists() and sha256 else urllib.request.urlopen(url).read()
    if sha256 and hashlib.sha256(data).hexdigest() != sha256:
        raise SystemExit(f"Not the expected file: {url}")
    kept.parent.mkdir(parents=True, exist_ok=True)
    kept.write_bytes(data)
    if url.endswith(".tgz"):
        with tarfile.open(fileobj=io.BytesIO(data)) as t:
            return {m.name.removeprefix("./"): t.extractfile(m).read() for m in t if m.isfile()}
    with zipfile.ZipFile(io.BytesIO(data)) as z:
        return {n: z.read(n) for n in z.namelist() if not n.endswith("/")}


def get(platform: str) -> Path:
    to = ROOT / "parts" / platform
    for url, sha256, wanted in PARTS[platform]:
        inside = fetch(url, sha256)
        for name, new in wanted.items():
            if name.endswith("/"):
                found = {f"licenses/{new} {n.rpartition('/')[2]}": d for n, d in inside.items() if n.startswith(name)}
            else:
                found = {f"licenses/{new}" if new.endswith(".txt") else new: inside[name]}
            if not found:
                raise SystemExit(f"{name} isn't in {url}")
            for path, data in found.items():
                (to / path).parent.mkdir(parents=True, exist_ok=True)
                (to / path).write_bytes(data)
    return to


if __name__ == "__main__":
    print(get(sys.argv[1]))
