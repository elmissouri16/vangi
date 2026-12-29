"""Writes the licences of all Rust libraries in the app into the folder given, as one text file. Run by make.sh."""
import json
import pathlib
import subprocess
import sys

meta = json.loads(subprocess.check_output(["cargo", "metadata", "--format-version", "1", "--locked", "--filter-platform", "aarch64-apple-darwin"]))
packages = {p["id"]: p for p in meta["packages"]}
nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}

# What is only used while building does not end up in the app.
used, todo = set(), [meta["resolve"]["root"]]
while todo:
    here = todo.pop()
    if here in used:
        continue
    used.add(here)
    todo += [d["pkg"] for d in nodes[here]["deps"] if any(k["kind"] is None for k in d["dep_kinds"])]
used.remove(meta["resolve"]["root"])

NAMES = ("LICENSE", "LICENCE", "COPYING", "NOTICE", "UNLICENSE", "OFL", "THIRD_PARTY")
texts, without = {}, []
for p in sorted((packages[i] for i in used), key=lambda p: (p["name"], p["version"])):
    folder = pathlib.Path(p["manifest_path"]).parent
    files = [f for f in sorted(folder.iterdir()) if f.is_file() and f.name.upper().startswith(NAMES)]
    # Several crates in one repository share the files at its top.
    top = folder
    while (p["source"] or "").startswith("git+") and not files and top != top.parent and not (top / ".git").exists():
        top = top.parent
        files = [f for f in sorted(top.iterdir()) if f.is_file() and f.name.upper().startswith(NAMES)]
    name = f'{p["name"]} {p["version"]} ({p["license"] or "see its text"})'
    if not files:
        without.append(name + (f' {p["repository"]}' if p["repository"] else ""))
    for f in files:
        texts.setdefault(f.read_text(errors="replace").strip(), []).append(name)

line = "=" * 78
out = ["The app is built with these Rust libraries. Each text stands once, under all that it is for.\n"]
for text, names in sorted(texts.items(), key=lambda t: t[1]):
    out.append(f"{line}\n" + "\n".join(dict.fromkeys(names)) + f"\n{line}\n\n{text}\n")
if without:
    out.append(f"{line}\nThese name their licence but come without its text:\n{line}\n\n" + "\n".join(without) + "\n")
file = pathlib.Path(sys.argv[1]) / "Rust libraries.txt"
file.write_text("\n".join(out))
print(f"Licences of {len(used)} Rust libraries, {len(without)} of them without a text of their own")
