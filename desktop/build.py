"""Builds the Windows installer, on Windows or Linux. Needs Rust and NSIS (makensis), and on Linux also mingw-w64
and `rustup target add x86_64-pc-windows-gnu`.

    python desktop/build.py
"""

import re
import shutil
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "dist"
APP = OUT / "windows"
PROGRAM = "Analog to Digital Highlighter.exe"


def main():
    version = re.search(r'^version = "([\d.]+)"', (ROOT / "Cargo.toml").read_text("utf-8"), re.M).group(1)
    target = "x86_64-pc-windows-msvc" if sys.platform == "win32" else "x86_64-pc-windows-gnu"
    tool = lambda name, *args: subprocess.run([sys.executable, ROOT / "tools" / name, *args], check=True)
    tool("get_model.py")
    tool("get_parts.py", "windows")
    subprocess.run(["cargo", "build", "--release", "--locked", "--package", "analog-to-digital-highlighter",
                    "--target", target], check=True, cwd=ROOT)

    shutil.rmtree(APP, ignore_errors=True)
    APP.mkdir(parents=True)
    shutil.copy(ROOT / "target" / target / "release/analog-to-digital-highlighter.exe", APP / PROGRAM)
    for file in (ROOT / "parts/windows").glob("*.dll"):
        shutil.copy(file, APP / file.name)
    shutil.copy(ROOT / "model/recognise.onnx", APP / "recognise.onnx")
    tool("licenses.py", "windows", APP)

    size = sum(f.stat().st_size for f in APP.iterdir()) // 1024
    subprocess.run(["makensis", "-V2", f"-DVERSION={version}", f"-DSIZE={size}", f"-DFROM={APP}", f"-DPROGRAM={PROGRAM}",
                    f"-DTO={OUT / f'Analog-to-Digital-Highlighter-{version}-Setup.exe'}",
                    ROOT / "desktop/installer.nsi"], check=True)


main()
