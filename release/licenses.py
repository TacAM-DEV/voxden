"""Prints the license texts of all libraries that end up in the programs."""
import json
import pathlib
import subprocess

command = ["cargo", "metadata", "--locked", "--format-version", "1"]
for target in ("x86_64-unknown-linux-gnu", "x86_64-pc-windows-gnu"):
    command += ["--filter-platform", target]
metadata = json.loads(subprocess.check_output(command))
nodes = {n["id"]: n for n in metadata["resolve"]["nodes"]}

# Only what is linked: no build or test dependencies.
todo, used = list(metadata["workspace_members"]), set()
while todo:
    package = todo.pop()
    if package in used:
        continue
    used.add(package)
    for dep in nodes[package]["deps"]:
        if any(kind["kind"] is None for kind in dep["dep_kinds"]):
            todo.append(dep["pkg"])

NAMES = ("license", "licence", "copying", "notice", "copyright", "ofl", "unlicense")
texts = {}
missing = []
for package in metadata["packages"]:
    if package["id"] not in used or package["source"] is None:
        continue
    name = f"{package['name']} {package['version']} ({package['license']})"
    root = pathlib.Path(package["manifest_path"]).parent
    files = [
        f
        for f in sorted(root.rglob("*"))
        if f.is_file()
        and f.name.lower().startswith(NAMES)
        and f.suffix.lower() in ("", ".txt", ".md", ".mit", ".apache", ".bsd")
    ]
    if not files:
        missing.append(name)
    for file in files:
        text = file.read_text(errors="replace").strip()
        texts.setdefault(text, set()).add(name)

print("VoxDen uses these libraries.\n")
if missing:
    print("Without a license text of their own; the license is named in brackets:\n")
    print("\n".join(f"  {name}" for name in missing))
for text, names in sorted(texts.items(), key=lambda item: min(item[1])):
    print("\n" + "=" * 80)
    print("\n".join(sorted(names)))
    print("-" * 80)
    print(text)
