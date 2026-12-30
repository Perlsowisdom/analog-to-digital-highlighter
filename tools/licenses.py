"""Collects the licenses of everything in an app into one text.

    python tools/licenses.py windows|android folder/to/put/it"""

import json
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
TARGETS = {"windows": ("desktop", "x86_64-pc-windows-msvc"), "android": ("android/native", "aarch64-linux-android")}


def collect(platform: str) -> str:
    package, target = TARGETS[platform]
    got = json.loads(subprocess.run(["cargo", "metadata", "--format-version", "1", "--filter-platform", target, "--manifest-path",
                                     ROOT / package / "Cargo.toml"], check=True, capture_output=True, encoding="utf-8").stdout)
    needs = {n["id"]: [d["pkg"] for d in n["deps"] if any(k["kind"] is None for k in d["dep_kinds"])] for n in got["resolve"]["nodes"]}
    todo, used = [got["resolve"]["root"]], set()
    while todo:
        if (this := todo.pop()) not in used:
            used.add(this)
            todo += needs[this]
    texts: dict[str, list[str]] = {}            # many share the same text
    for p in sorted(got["packages"], key=lambda p: p["name"]):
        if p["id"] in used and p["source"]:
            name = f"{p['name']} {p['version']} ({p['license']})"
            files = [f for f in sorted(Path(p["manifest_path"]).parent.iterdir())
                     if f.is_file() and f.name.upper().startswith(("LICENSE", "LICENCE", "COPYING", "NOTICE", "UNLICENSE"))]
            for text in [f.read_text("utf-8", "replace").strip() for f in files] or ["See " + (p["repository"] or "crates.io")]:
                texts.setdefault(text, []).append(name)
    for file in sorted((ROOT / "parts" / platform / "licenses").iterdir()):
        texts.setdefault(file.read_text("utf-8", "replace").strip(), []).append(file.stem)
    return ("\n\n" + "=" * 80 + "\n\n").join(
        [(ROOT / "THIRD-PARTY.md").read_text("utf-8").strip()] + ["\n".join(names) + "\n\n" + text for text, names in texts.items()]) + "\n"


if __name__ == "__main__":
    to = Path(sys.argv[2])
    to.mkdir(parents=True, exist_ok=True)
    (to / "licenses.txt").write_text(collect(sys.argv[1]), "utf-8")
