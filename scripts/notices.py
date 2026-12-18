"""Writes THIRD-PARTY-NOTICES.txt: the licence of every library inside the program file, and of
every project whose code a part of it is based on, as those licences ask. Run it after changing what Cargo.toml depends on.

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

The program file also contains the libraries below, and parts of it are based on
code of the projects named here. Thanks to the people who made them. Where a
library can be had under one of several licences, the one printed here was taken.
"""

# Not packages, so Cargo does not list them. All are under the MIT licence.
BORROWED = [
    ("The Rust standard library", "https://www.rust-lang.org",
     "Copyright (c) The Rust Project Contributors"),
    ("SlimFrames (parts of the encoders and of the picture converter)",
     "https://github.com/AgentNoobff/SlimFrames", "Copyright (c) 2026 AgentNoobff"),
]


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


def check_credits():
    """Whoever is credited in the code must be in the notices too."""
    known = {line for _, _, line in BORROWED}
    for file in sorted((ROOT / "src").rglob("*.rs")):
        for line in re.findall(r"Copyright \(c\)[^).]*", file.read_text(encoding="utf-8")):
            if line.strip() not in known:
                raise SystemExit(f"{file.relative_to(ROOT)} credits '{line}': add it to BORROWED")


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
    borrowed = [(f"{line}\n\n{permission}", [(name, address)]) for name, address, line in BORROWED]
    parts = [INTRO.strip()]
    for text, users in [*borrowed, *by_text.items()]:
        heading = "\n".join(f"{title}  {address or ''}".rstrip() for title, address in users)
        parts.append(f"{LINE}\n{heading}\n{LINE}\n\n{text}")
    return "\n\n".join(parts) + "\n"


def main():
    check_credits()
    text = notices()
    if "--check" not in sys.argv:
        OUT.write_text(text, encoding="utf-8", newline="\n")
        print(f"{OUT.name}: {len(text):,} characters")
    elif not OUT.exists() or OUT.read_text(encoding="utf-8") != text:
        raise SystemExit(f"{OUT.name} is out of date: run python scripts/notices.py")


if __name__ == "__main__":
    main()
