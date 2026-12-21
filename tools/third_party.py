"""Writes THIRD-PARTY-LICENSES.txt: the licences of the libraries in the .exe.

    python tools/third_party.py

Run it again after changing the dependencies.
"""

import json
import pathlib
import re
import subprocess

TARGET = "x86_64-pc-windows-msvc"


def cargo(*args):
    return subprocess.run(["cargo", *args], check=True, capture_output=True, encoding="utf-8").stdout


# Only what ends up in the .exe: no build tools and no test libraries.
tree = cargo("tree", "--target", TARGET, "--edges", "normal,no-proc-macro", "--prefix", "none", "--format", "{p}")
used = {tuple(line.split()[:2]) for line in tree.splitlines() if line.strip()}
meta = json.loads(cargo("metadata", "--format-version", "1", "--filter-platform", TARGET))

texts = {}
listing = []
missing = []
for p in sorted(meta["packages"], key=lambda p: (p["name"], p["version"])):
    if (p["name"], "v" + p["version"]) not in used or p["name"] == "ja-llegit":
        continue
    name = f"{p['name']} {p['version']}"
    listing.append(f"{name}: {p['license'] or 'see its text'} ({p['repository'] or 'crates.io'})")
    folder = pathlib.Path(p["manifest_path"]).parent
    names = ("license", "licence", "copying", "notice", "unlicense", "copyright")
    files = [f for f in folder.rglob("*") if f.is_file() and f.name.lower().startswith(names) and f.suffix not in (".rs", ".py")]
    files += [f for f in folder.glob("LICENSES/*") if f.is_file()]
    if not files:
        missing.append((name, p))
    for f in sorted(set(files)):
        text = "\n".join(line.rstrip() for line in f.read_text("utf-8", errors="replace").strip().splitlines())
        texts.setdefault(text, []).append(name)

# Some libraries only name their licence: give them its standard text.
mit = pathlib.Path("LICENSE").read_text("utf-8").split("\n\n", 2)[2].strip()
for name, p in missing:
    authors = ", ".join(re.sub(r" *<[^>]*>", "", a) for a in p["authors"])
    if "MIT" in p["license"]:
        text = f"MIT License\n\nCopyright (c) {authors}\n\n{mit}"
    else:
        title = {"Apache-2.0": "Apache License", "BSL-1.0": "Boost Software License"}[p["license"]]
        text = next(t for t in texts if t.lstrip().startswith(title))
    texts.setdefault(text, []).append(name)

line = "=" * 78
out = ["Ja Llegit includes these libraries. Thank you to all their authors.", "", *listing, ""]
for text, names in texts.items():
    out += [line, "Used by: " + ", ".join(dict.fromkeys(names)), line, "", text, ""]
pathlib.Path("THIRD-PARTY-LICENSES.txt").write_text("\n".join(out), "utf-8", newline="\n")
print(len(listing), "libraries,", len(texts), "different texts")
print("standard text used for:", ", ".join(name for name, _ in missing) or "none")
