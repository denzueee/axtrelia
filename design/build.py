"""Generates the AXTRELIA mockup with FigCraft.

Run from anywhere:  python design/build.py
Needs figcraft-cli (set FIGCRAFT_CLI if it is not at the default Windows path).

Outputs next to this file: axtrelia.figcraft, exports/*.png and prototype.html.
All names, hosts and values on the screens are invented sample data.
"""

import json
import math
import os
import pathlib
import subprocess
import sys
import tempfile

import screens
from kit import H, TOKENS, W

HERE = pathlib.Path(__file__).resolve().parent
CLI = os.environ.get("FIGCRAFT_CLI", r"C:\Program Files\ArtCraft\FigCraft\figcraft-cli.exe")

MODES = ["light", "dark", *TOKENS["palettes"]]
COLUMNS = 5


def variables():
    """One variable per colour token, with a mode per theme and alternative palette."""
    steps = [{"command": "variable.createCollection", "params": {"name": "color", "modes": MODES}}]
    for name, values in TOKENS["color"].items():
        modes = dict(values)
        for palette, overrides in TOKENS["palettes"].items():
            modes[palette] = overrides.get(name, values["light"])
        steps.append({"command": "variable.create",
                      "params": {"collection": "color", "name": name, "type": "color", "values": modes}})
    return steps


def strip(node):
    clean = {k: v for k, v in node.items() if k not in ("_link", "children")}
    if "children" in node:
        clean["children"] = [strip(child) for child in node["children"]]
    return clean


def links(node, result):
    """The node.create result mirrors the tree, so walk both to learn the ids of linked nodes."""
    if node.get("_link"):
        yield result["id"], node["_link"]
    for child, child_result in zip(node.get("children", []), result.get("children", [])):
        yield from links(child, child_result)


def run(steps, work, out, source=None):
    script = work / "script.json"
    script.write_text(json.dumps(steps), encoding="utf-8")
    command = [CLI, "--no-system-fonts", "run", str(script), "--out", str(out)]
    if source:
        command += ["--in", str(source)]
    done = subprocess.run(command, capture_output=True, text=True, encoding="utf-8", cwd=work)
    results = [json.loads(line) for line in done.stdout.splitlines() if line.startswith("{")]
    if done.returncode != 0:
        failed = [r for r in results if not r.get("ok")]
        sys.exit(f"figcraft failed: {done.stderr.strip()} {failed[:1]}")
    return results


def place(trees):
    """Rows of five, each row as tall as its tallest frame. A frame that hugs its content has no known
    height, so those come last, where they have nothing below them."""
    hug = [tree for tree in trees if tree["props"].get("sizingV") == "hug"]
    fixed = [tree for tree in trees if tree not in hug]
    y = 0
    for start in range(0, len(fixed), COLUMNS):
        row = fixed[start:start + COLUMNS]
        for column, tree in enumerate(row):
            tree["x"], tree["y"] = column * (W + 160), y
        y += max(tree.get("height", H) for tree in row) + 240
    for column, tree in enumerate(hug):
        tree["x"], tree["y"] = column * (W + 160), y


def main():
    only = set(sys.argv[1:])  # screen keys to export, for a quick look while editing
    unknown = only - {spec[0] for spec in screens.ALL}
    if unknown:
        sys.exit(f"unknown screen keys: {', '.join(sorted(unknown))}")
    exports = HERE / "exports"
    exports.mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory() as tmp:
        work = pathlib.Path(tmp)
        base = work / "base.figcraft"

        steps = variables()
        offset = len(steps)
        specs = screens.ALL
        trees = [build() for _, _, build, _ in specs]
        place(trees)
        steps += [{"command": "node.create", "params": strip(tree)} for tree in trees]
        results = run(steps, work, base)

        ids = {spec[0]: results[offset + i]["result"]["id"] for i, spec in enumerate(specs)}
        more = [{"command": "variable.setMode",
                 "params": {"ids": [ids[key]], "collection": "color", "mode": mode}}
                for key, _, _, mode in specs if mode != "light"]
        variants = {key for key, _, _, mode in specs if mode != "light"}
        for i, tree in enumerate(trees):
            source = specs[i][0]
            if source in variants or source == "foundations":
                continue
            for node_id, target in links(tree, results[offset + i]["result"]):
                if target != source:
                    more.append({"command": "proto.interaction.add",
                                 "params": {"id": node_id, "trigger": {"type": "onClick"},
                                            "action": {"type": "navigate", "dest": ids[target]}}})
        more.append({"command": "proto.flow.add", "params": {"start": ids["landing"], "name": "Product"}})

        final = HERE / "axtrelia.figcraft"
        run(more, work, final, source=base)

        if not only:
            for stale in exports.glob("*.png"):
                stale.unlink()
        for key, filename, _, _ in specs:
            if only and key not in only:
                continue
            done = subprocess.run([CLI, "--no-system-fonts", "export", str(final), "--node", str(ids[key]),
                                   "--out", str(exports / f"{filename}.png")],
                                  capture_output=True, text=True, encoding="utf-8")
            if done.returncode != 0:
                sys.exit(f"export of {filename} failed: {done.stderr.strip()}")

        warnings = []
        if not only:
            # The prototype plays every top-level frame, so the variants are removed from its copy.
            proto = [{"command": "select.set",
                      "params": {"ids": [ids[k] for k in (*sorted(variants), "foundations")]}},
                     {"command": "edit.delete", "params": {}},
                     {"command": "file.exportPrototypeHtml", "params": {"path": "prototype.html"}}]
            outcome = run(proto, work, work / "proto.figcraft", source=final)
            warnings = outcome[-1]["result"].get("warnings", [])
            (HERE / "prototype.html").write_bytes((work / "prototype.html").read_bytes())

    print(f"{len(specs)} frames built, prototype warnings: {warnings}")


if __name__ == "__main__":
    main()
