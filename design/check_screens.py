"""Checks the mockup without FigCraft, so that CI can run it.

Fails when a screen overflows its box, a link leads nowhere, a screen cannot be reached from the
landing page, or the exported pictures do not match the list of screens.

Run:  python design/check_screens.py
"""

import pathlib
import re
import sys

import build
import kit
import screens

HERE = pathlib.Path(__file__).resolve().parent
NOT_IN_PROTOTYPE = {"foundations"}


def walk(node):
    yield node
    for child in node.get("children", []):
        yield from walk(child)


def sides(padding):
    """(top, right, bottom, left) from a number or a four-item list."""
    return tuple(padding) if isinstance(padding, list) else (padding,) * 4


def overflow(node, where):
    """Children that need more room than their parent has. Only fixed sizes are known here."""
    props, children = node.get("props", {}), node.get("children", [])
    width, height = node.get("width"), node.get("height")
    layout = props.get("layout")
    if layout:
        top, right, bottom, left = sides(props.get("padding", 0))
        for axis, size, outer, inset, along in (("width", width, "width", left + right, "horizontal"),
                                                ("height", height, "height", top + bottom, "vertical")):
            if size is None:
                continue
            sizes = [child.get(outer, 0) for child in children]
            if layout == along:
                needed = sum(sizes) + props.get("gap", 0) * max(0, len(children) - 1)
            else:
                needed = max(sizes, default=0)
            if needed + inset > size + 0.5:
                yield f"{where}: needs {needed + inset} {axis}, has {size}"
    elif node["type"] == "frame":
        for child in children:
            if child["type"] == "vector":
                numbers = [float(n) for n in re.findall(r"-?\d+(?:\.\d+)?", child["path"])]
                right, bottom = max(numbers[0::2], default=0), max(numbers[1::2], default=0)
            else:
                right = child.get("x", 0) + child.get("width", 0)
                bottom = child.get("y", 0) + child.get("height", 0)
            if right > width + 0.5 or bottom > height + 0.5:
                yield f"{where}/{child['name']}: reaches {right:g}x{bottom:g} in a {width}x{height} canvas"
    for child in children:
        yield from overflow(child, f"{where}/{child['name']}")


def overlaps(trees):
    """Frames that share canvas space. A hug frame may grow to any height."""
    build.place(list(trees.values()))
    boxes = [(key, t["x"], t["y"], float("inf") if t["props"].get("sizingV") == "hug" else t["height"])
             for key, t in trees.items()]
    for i, (first, x1, y1, h1) in enumerate(boxes):
        for second, x2, y2, h2 in boxes[i + 1:]:
            if abs(x1 - x2) < kit.W and y1 < y2 + h2 and y2 < y1 + h1:
                yield f"{first} and {second} overlap on the canvas"


def failures():
    keys = [key for key, _, _, _ in screens.ALL]
    if len(set(keys)) != len(keys):
        yield "screen keys are not unique"
    trees = {key: make() for key, _, make, _ in screens.ALL}
    variants = {key for key, _, _, mode in screens.ALL if mode != "light"}

    links = {}
    for key, tree in trees.items():
        links[key] = {node["_link"] for node in walk(tree) if node.get("_link")}
        for target in sorted(links[key] - set(keys)):
            yield f"{key}: link to unknown screen {target!r}"
        yield from overflow(tree, key)

    yield from overlaps(trees)

    for _, entries in kit.MENU:
        for label, _, target in entries:
            if target not in keys:
                yield f"menu entry {label!r} leads to unknown screen {target!r}"

    reached, queue = set(), ["landing"]
    while queue:
        key = queue.pop()
        if key in reached or key not in trees:
            continue
        reached.add(key)
        queue.extend(links[key])
    for key in sorted(set(keys) - reached - variants - NOT_IN_PROTOTYPE):
        yield f"{key}: cannot be reached from the landing page"

    expected = {f"{name}.png" for _, name, _, _ in screens.ALL}
    found = {path.name for path in (HERE / "exports").glob("*.png")}
    for name in sorted(expected - found):
        yield f"exports/{name} is missing: run design/build.py"
    for name in sorted(found - expected):
        yield f"exports/{name} belongs to no screen: run design/build.py"


if __name__ == "__main__":
    found = list(failures())
    if found:
        sys.exit("\n".join(found))
    print(f"{len(screens.ALL)} screens fit, link to each other and have their pictures")
