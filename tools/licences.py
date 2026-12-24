"""The licence texts of the Rust crates in the program, in one file: `python tools/licences.py <file> [target]`.

Lists what `cargo metadata` resolves for the GUI's crate (fs-bridge) on the target (the machine's
own when none is named), without the crates used only to build or test, each with its version,
licence and the licence files it was published with. Texts several crates share are printed once.
Fails when a crate brings neither a licence file nor a licence name.
"""

import json
import re
import subprocess
import sys
from pathlib import Path

LICENCE = re.compile(r"(un)?licen[cs]e|copying|copyright|notice", re.I)
ROOT = Path(__file__).resolve().parent.parent


def crates(target):
    """The crates linked into the program, by name."""
    data = json.loads(subprocess.check_output(
        ["cargo", "metadata", "--locked", "--format-version", "1", "--filter-platform", target], cwd=ROOT))
    packages = {p["id"]: p for p in data["packages"]}
    nodes = {n["id"]: n for n in data["resolve"]["nodes"]}
    todo = [i for i, p in packages.items() if p["name"] == "fs-bridge"]
    seen = set(todo)
    while todo:
        for dep in nodes[todo.pop()]["deps"]:
            package = packages[dep["pkg"]]
            macro = any("proc-macro" in t["kind"] for t in package["targets"])
            if any(k["kind"] is None for k in dep["dep_kinds"]) and not macro and dep["pkg"] not in seen:
                seen.add(dep["pkg"])
                todo.append(dep["pkg"])
    return sorted((packages[i] for i in seen if packages[i]["source"]), key=lambda p: (p["name"], p["version"]))


def texts(package):
    """The crate's licence files, those of the C library a -sys or -src crate builds included."""
    root = Path(package["manifest_path"]).parent
    files = [p for p in root.iterdir() if p.is_file()]
    if package["name"].endswith(("-sys", "-src")):
        files += [p for d in root.iterdir() if d.is_dir() for p in d.iterdir() if p.is_file()]
    for p in sorted(files):
        if LICENCE.match(p.name) and p.suffix not in (".rs", ".c", ".h"):
            yield p.relative_to(root).as_posix(), p.read_text("utf-8", "replace").strip()


def main(out, target=None):
    if target is None:
        target = re.search(r"^host: (.+)$", subprocess.check_output(["rustc", "-vV"], cwd=ROOT, text=True), re.M)[1]
    printed, parts = {}, []
    packages = crates(target)
    for p in packages:
        name = f"{p['name']} {p['version']}"
        found = list(texts(p))
        if not found and not p["license"]:
            sys.exit(f"{name}: no licence file and no licence name")
        lines = ["=" * 80, name, f"Licence: {p['license'] or 'see the text'}", p["repository"] or "", ""]
        for file, text in found:
            key = re.sub(r"\s+", " ", text)
            if key in printed:
                lines += [f"{file}: the same text as {printed[key]}", ""]
            else:
                printed[key] = f"{file} of {name}"
                lines += [f"--- {file}", "", text, ""]
        parts.append("\n".join(lines))
    head = f"The Rust crates in FS Editor for {target}, their licences and the texts they come with.\n"
    Path(out).write_text(head + "\n" + "\n".join(parts), "utf-8", newline="\n")
    print(f"{out}: {len(packages)} crates, {len(printed)} texts")


if __name__ == "__main__":
    main(*sys.argv[1:])
