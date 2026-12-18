"""Writes THIRD-PARTY-NOTICES.txt: the licence of every library inside the program file, as
those licences ask. Run it after changing what Cargo.toml depends on.

    python scripts/notices.py           writes the file
    python scripts/notices.py --check   only says whether it is up to date
"""

import json
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "THIRD-PARTY-NOTICES.txt"
TARGET = "x86_64-pc-windows-msvc"
LINE = "=" * 78
# Which licence text to take where a library offers a choice, best first.
WANTED = ("LICENSE-MIT", "LICENSE", "COPYING")

INTRO = """DeskReplay is under the MIT licence; its text is in the file LICENSE, and at
https://github.com/Rover1218/DeskReplay

The program file also contains the libraries below. Thanks to the people who
made them. Where a library can be had under one of several licences, the one
printed here was taken.
"""

# Not a package, so Cargo does not list it.
RUST = ("The Rust standard library", "https://www.rust-lang.org",
        "Copyright (c) The Rust Project Contributors")


def metadata():
    command = ["cargo", "metadata", "--format-version", "1", "--locked",
               "--filter-platform", TARGET]
    done = subprocess.run(command, cwd=ROOT, check=True, capture_output=True)
    return json.loads(done.stdout)


def is_macro(package):
    """Whether it only runs while the program is built."""
    return any("proc-macro" in target["kind"] for target in package["targets"])


def libraries(data):
    """The packages that end up in the program file, by name."""
    packages = {p["id"]: p for p in data["packages"]}
    needs = {n["id"]: n["deps"] for n in data["resolve"]["nodes"]}
    root = data["resolve"]["root"]
    found, waiting = set(), [root]
    while waiting:
        for need in needs[waiting.pop()]:
            normal = any(kind["kind"] is None for kind in need["dep_kinds"])
            if normal and need["pkg"] not in found and not is_macro(packages[need["pkg"]]):
                found.add(need["pkg"])
                waiting.append(need["pkg"])
    return sorted((packages[i] for i in found), key=lambda p: (p["name"], p["version"]))


def licence(package):
    """The text of its licence, from the package itself."""
    folder = Path(package["manifest_path"]).parent
    files = {f.name.upper(): f for f in folder.iterdir() if f.is_file()}
    for name in WANTED:
        if name in files:
            return files[name].read_text(encoding="utf-8")
    raise SystemExit(f"{package['name']} has no licence file this script knows")


def tidy(text):
    lines = [line.rstrip() for line in text.replace("\r\n", "\n").split("\n")]
    return re.sub(r"\n{3,}", "\n\n", "\n".join(lines)).strip()


def notices():
    """The whole file. Libraries with the very same text share it."""
    by_text = {}
    for package in libraries(metadata()):
        title = f"{package['name']} {package['version']}"
        by_text.setdefault(tidy(licence(package)), []).append((title, package["repository"]))
    permission = next(t[t.index("Permission is hereby granted"):] for t in by_text
                      if "Permission is hereby granted" in t)
    name, address, copyright_line = RUST
    parts = [INTRO.strip()]
    for text, users in [(f"{copyright_line}\n\n{permission}", [(name, address)]),
                        *by_text.items()]:
        heading = "\n".join(f"{title}  {address or ''}".rstrip() for title, address in users)
        parts.append(f"{LINE}\n{heading}\n{LINE}\n\n{text}")
    return "\n\n".join(parts) + "\n"


def main():
    text = notices()
    if "--check" not in sys.argv:
        OUT.write_text(text, encoding="utf-8", newline="\n")
        print(f"{OUT.name}: {len(text):,} characters")
    elif not OUT.exists() or OUT.read_text(encoding="utf-8") != text:
        raise SystemExit(f"{OUT.name} is out of date: run python scripts/notices.py")


if __name__ == "__main__":
    main()
