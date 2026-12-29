"""Builds the Windows installer, on Linux or Windows. Needs uv and NSIS (makensis).

    python desktop/build.py
"""

import hashlib
import io
import re
import shutil
import subprocess
import sys
import urllib.request
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "dist"
APP = OUT / "windows"
# Python itself, from its own packages for build machines on nuget.org.
PYTHON = "3.13.17"
PYTHON_SHA256 = "dce409744b088f94c6e37ba41f8100c384c27e029e843237364c602d30d475e5"


def main():
    version = re.search(r'VERSION = "([\d.]+)"', (ROOT / "core/app.py").read_text("utf-8")).group(1)
    shutil.rmtree(APP, ignore_errors=True)
    APP.mkdir(parents=True)
    subprocess.run([sys.executable, ROOT / "tools/get_model.py"], check=True)

    kept = OUT / f"python-{PYTHON}.nupkg"
    if not kept.exists():
        kept.write_bytes(urllib.request.urlopen(
            f"https://api.nuget.org/v3-flatcontainer/python/{PYTHON}/python.{PYTHON}.nupkg").read())
    data = kept.read_bytes()
    if hashlib.sha256(data).hexdigest() != PYTHON_SHA256:
        sys.exit("The downloaded Python isn't the expected one.")
    leave_out = re.compile(r"tools/(include|libs|Scripts|Lib/(test|idlelib|tkinter|turtledemo|ensurepip|lib2to3|site-packages|venv)"
                           r"|DLLs/(_test\w*|_tkinter|tcl\w*|tk\w*|xxlimited\w*))[/.]", re.I)
    with zipfile.ZipFile(io.BytesIO(data)) as z:
        for name in z.namelist():
            if name.startswith("tools/") and not name.endswith("/") and not leave_out.match(name):
                to = APP / "python" / name.removeprefix("tools/")
                to.parent.mkdir(parents=True, exist_ok=True)
                to.write_bytes(z.read(name))

    subprocess.run(["uv", "pip", "install", "--quiet", "--python-platform", "windows", "--python-version", "3.13",
                    "--only-binary", ":all:", "--require-hashes", "--link-mode", "copy",
                    "--target", APP / "python/Lib/site-packages", "-r", ROOT / "desktop/requirements.lock"], check=True)
    for junk in ("bin", "numpy/tests", "onnxruntime/tools", "onnxruntime/transformers", "onnxruntime/quantization"):
        shutil.rmtree(APP / "python/Lib/site-packages" / junk, ignore_errors=True)
    # Microsoft's runtime libraries go beside Python, where Windows looks for them.
    packages = APP / "python/Lib/site-packages"
    for name in ("msvcp140.dll", "msvcp140_1.dll", "vcruntime140.dll", "vcruntime140_1.dll"):
        shutil.copy(packages / "Scripts" / name, APP / "python" / name)
    for file in packages.glob("*.dll"):
        file.unlink()
    shutil.rmtree(packages / "Scripts")

    skip = shutil.ignore_patterns("__pycache__")
    shutil.copytree(ROOT / "core", APP / "core", ignore=skip)
    shutil.copytree(ROOT / "model", APP / "model", ignore=skip)
    (APP / "desktop").mkdir()
    for name in ("main.py", "bluetooth.py", "recogniser.py", "icon.ico"):
        shutil.copy(ROOT / "desktop" / name, APP / "desktop" / name)
    for name in ("LICENSE", "THIRD-PARTY.md"):
        if (ROOT / name).exists():
            shutil.copy(ROOT / name, APP / name)

    size = sum(f.stat().st_size for f in APP.rglob("*") if f.is_file()) // 1024
    subprocess.run(["makensis", "-V2", f"-DVERSION={version}", f"-DSIZE={size}", f"-DFROM={APP}",
                    f"-DTO={OUT / f'Analog-to-Digital-Highlighter-{version}-Setup.exe'}",
                    ROOT / "desktop/installer.nsi"], check=True)


main()
