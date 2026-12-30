"""Builds what goes into the Android app beside its Java code: the shared part in Rust, ONNX Runtime, PDFium, the
recognition model and the licenses. Gradle runs this.

    python tools/build_android.py android|emulator

Needs the Android NDK, and `rustup target add aarch64-linux-android x86_64-linux-android`."""

import os
import shutil
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
TARGETS = {"android": ("aarch64-linux-android", "arm64-v8a"), "emulator": ("x86_64-linux-android", "x86_64")}
ANDROID = 26            # minSdk


def main(platform: str):
    target, abi = TARGETS[platform]
    sdk = Path(os.environ.get("ANDROID_HOME") or os.environ["ANDROID_SDK_ROOT"])
    ndk = max((sdk / "ndk").iterdir(), key=lambda p: [int(n) for n in p.name.split(".")])
    (tools,) = (ndk / "toolchains/llvm/prebuilt").glob("*/bin")
    clang = str(tools / f"{target}{ANDROID}-clang")
    name = target.replace("-", "_")
    env = {**os.environ, f"CC_{name}": clang, f"AR_{name}": str(tools / "llvm-ar"),
           f"CARGO_TARGET_{name.upper()}_LINKER": clang,
           # Phones with memory pages of 16 KB
           f"CARGO_TARGET_{name.upper()}_RUSTFLAGS": "-C link-arg=-Wl,-z,max-page-size=16384"}
    for tool, *args in (["get_model.py"], ["get_parts.py", platform]):
        subprocess.run([sys.executable, ROOT / "tools" / tool, *args], check=True, stdout=subprocess.DEVNULL)
    subprocess.run(["cargo", "build", "--release", "--locked", "--package", "highlighter-android", "--target", target],
                   check=True, cwd=ROOT, env=env)
    out = ROOT / "parts" / f"{platform}-app"
    shutil.rmtree(out, ignore_errors=True)
    libraries, assets = out / "lib" / abi, out / "assets"
    libraries.mkdir(parents=True)
    assets.mkdir()
    for library in (ROOT / "target" / target / "release/libhighlighter_android.so",
                    ROOT / "parts" / platform / "libonnxruntime.so", ROOT / "parts" / platform / "libpdfium.so"):
        shutil.copy(library, libraries)
    shutil.copy(ROOT / "model/recognise.onnx", assets)
    if platform == "android":
        subprocess.run([sys.executable, ROOT / "tools/licenses.py", "android", assets], check=True)


main(sys.argv[1])
