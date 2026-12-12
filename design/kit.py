"""Building blocks of the mockup: nodes, components, icons, charts and the app shell."""

import json
import pathlib

TOKENS = json.loads((pathlib.Path(__file__).resolve().parent / "tokens.json").read_text(encoding="utf-8"))

W = TOKENS["layout"]["frameWidth"]
H = TOKENS["layout"]["frameHeight"]
SIDEBAR = TOKENS["layout"]["sidebarWidth"]
TOPBAR = TOKENS["layout"]["topbarHeight"]
MAIN = W - SIDEBAR
PAD = 28
CONTENT = MAIN - 2 * PAD
SIZE = TOKENS["font"]["size"]
WEIGHT = TOKENS["font"]["weight"]
FAMILY = TOKENS["font"]["family"]
MONO = TOKENS["font"]["mono"]
CARD = TOKENS["radius"]["card"]
CONTROL = TOKENS["radius"]["control"]
PILL = TOKENS["radius"]["pill"]


def var(name):
    assert name in TOKENS["color"], name
    return {"$var": name}


def shadow(y=6, blur=20, alpha="14"):
    return [{"type": "dropShadow", "color": f"#0B1230{alpha}", "offset": [0, y], "radius": blur, "spread": 0}]


# ---------------------------------------------------------------- nodes

def frame(name, children=(), *, w=None, h=None, direction="vertical", gap=0, pad=0, fill=None,
          stroke=None, radius=None, main=None, cross=None, grow=False, x=None, y=None, link=None,
          lift=False, **extra):
    """A frame. With `direction=None` the children are placed by their own x and y."""
    props = {"clip": False}
    if direction:
        props["layout"] = direction
        props["gap"] = gap
        props["padding"] = pad
        props["sizingH"] = "fixed" if w else ("fill" if grow else "hug")
        props["sizingV"] = "fixed" if h else "hug"
    if main:
        props["mainAlign"] = main
    if cross:
        props["crossAlign"] = cross
    props["fill"] = var(fill) if fill else "none"
    if stroke:
        props["stroke"] = var(stroke)
        props["strokeWeight"] = 1
    if radius is not None:
        props["cornerRadius"] = radius
    if lift:
        props["effects"] = shadow()
    props.update(extra)
    node = {"type": "frame", "name": name, "props": props, "children": list(children)}
    for key, value in (("width", w), ("height", h), ("x", x), ("y", y)):
        if value is not None:
            node[key] = value
    if link:
        node["_link"] = link
    return node


def row(children, **kw):
    kw.setdefault("cross", "center")
    return frame(kw.pop("name", "Row"), children, direction="horizontal", **kw)


def col(children, **kw):
    return frame(kw.pop("name", "Column"), children, direction="vertical", **kw)


def canvas(name, w, h, children, **kw):
    return frame(name, children, direction=None, w=w, h=h, **kw)


def spacer():
    return frame("Spacer", direction="horizontal", grow=True, h=1)


def text(value, size="body", color="text/primary", weight="regular", *, mono=False, w=None, x=None,
         y=None, align=None, px=None, **extra):
    props = {
        "fontFamily": MONO if mono else FAMILY,
        "fontSize": px or SIZE[size],
        "fontWeight": WEIGHT[weight],
        "fill": var(color),
    }
    node = {"type": "text", "name": value[:32], "text": value, "props": props}
    if w:
        node["width"] = w
        props["textAutoResize"] = "height"
    if align:
        props["textAlign"] = align
    if x is not None:
        node["x"], node["y"] = x, y
    props.update(extra)
    return node


def rect(name, w, h, fill, radius=0, x=None, y=None, **extra):
    node = {"type": "rectangle", "name": name, "width": w, "height": h,
            "props": {"fill": var(fill), "cornerRadius": radius, **extra}}
    if x is not None:
        node["x"], node["y"] = x, y
    return node


def circle(color, size=8, x=None, y=None, stroke=None):
    node = {"type": "ellipse", "name": "Dot", "width": size, "height": size, "props": {"fill": var(color)}}
    if stroke:
        node["props"].update(stroke=var(stroke), strokeWeight=2)
    if x is not None:
        node["x"], node["y"] = x, y
    return node


def path(name, d, *, stroke=None, width=2, fill=None, dashes=None, opacity=None, link=None):
    """A vector in the coordinates of the canvas that holds it."""
    props = {"fill": var(fill) if fill else "none"}
    if stroke:
        props.update(stroke=var(stroke), strokeWeight=width, strokeCap="round", strokeJoin="round")
    if dashes:
        props["dashes"] = dashes
    if opacity is not None:
        props["opacity"] = opacity
    node = {"type": "vector", "name": name, "x": 0, "y": 0, "path": d, "props": props}
    if link:
        node["_link"] = link
    return node


def divider(width, color="border/default"):
    return rect("Divider", width, 1, color)


# ---------------------------------------------------------------- icons (24 grid)

def _ring(cx, cy, r):
    k = r * 0.5523
    return (f"M{cx} {cy - r}C{cx + k} {cy - r} {cx + r} {cy - k} {cx + r} {cy}C{cx + r} {cy + k} {cx + k} {cy + r} "
            f"{cx} {cy + r}C{cx - k} {cy + r} {cx - r} {cy + k} {cx - r} {cy}C{cx - r} {cy - k} {cx - k} {cy - r} "
            f"{cx} {cy - r}Z")


def _box(x, y, w, h):
    return f"M{x} {y}L{x + w} {y}L{x + w} {y + h}L{x} {y + h}Z"


GLYPHS = {
    "home": _box(3, 3, 7, 8) + _box(14, 3, 7, 5) + _box(14, 11, 7, 10) + _box(3, 14, 7, 7),
    "device": _box(5, 5, 14, 14) + "M9 2L9 5M15 2L15 5M9 19L9 22M15 19L15 22M2 9L5 9M2 15L5 15M19 9L22 9M19 15L22 15",
    "bell": "M6 16L6 10C6 6 8.5 4 12 4C15.5 4 18 6 18 10L18 16L20 18L4 18ZM10 21L14 21",
    "flow": _box(3, 3, 7, 6) + _box(14, 15, 7, 6) + "M10 6L17 6L17 15",
    "plug": "M9 3L9 8M15 3L15 8M6 8L18 8L18 11C18 14.5 15.5 17 12 17C8.5 17 6 14.5 6 11ZM12 17L12 21",
    "send": "M21 3L3 11L10 13L12 20ZM10 13L15 8",
    "runs": "M4 6L13 6M8 12L18 12M12 18L20 18",
    "rocket": "M14 4C17 3 20 3 21 3C21 4 21 7 20 10L13 17L7 11ZM7 11L4 12L7 8L11 8M13 17L12 20L16 17L16 13M5 19L8 16",
    "users": _ring(9, 8, 3.5) + "M3 20C3 16 5.5 14 9 14C12.5 14 15 16 15 20M16 5C18 5 19.5 6.500 19.500 8.500C19.500 10.500 18 12 16 12M17 14C19.500 14.500 21 16.500 21 20",
    "log": _box(5, 3, 14, 18) + "M8 8L16 8M8 12L16 12M8 16L13 16",
    "gear": _ring(12, 12, 3) + "M12 2L12 5M12 19L12 22M2 12L5 12M19 12L22 12M5 5L7 7M17 17L19 19M19 5L17 7M7 17L5 19",
    "search": _ring(11, 11, 6.5) + "M16 16L21 21",
    "plus": "M12 5L12 19M5 12L19 12",
    "chevron": "M7 10L12 15L17 10",
    "arrow": "M4 12L20 12M14 6L20 12L14 18",
    "check": "M5 13L10 18L19 7",
    "cross": "M6 6L18 18M18 6L6 18",
    "wave": "M2 12L6 12L9 5L13 19L16 10L18 12L22 12",
    "branch": "M6 3L6 9C6 13 9 15 13 15L18 15M6 9L6 21M15 12L18 15L15 18",
    "ticket": "M4 7L20 7L20 11C17.500 11 17.500 15 20 15L20 18L4 18L4 15C6.500 15 6.500 11 4 11ZM14 7L14 18",
    "temp": "M10 4C10 2.500 14 2.500 14 4L14 14C17.500 16 16 21 12 21C8 21 6.500 16 10 14ZM12 9L12 16",
    "gauge": "M4 18C2 10 7 5 12 5C17 5 22 10 20 18M12 15L16 10",
    "shield": "M12 3L20 6L20 12C20 17 16.500 20 12 21C7.500 20 4 17 4 12L4 6ZM9 12L11 14L15 10",
    "lock": _box(5, 11, 14, 10) + "M8 11L8 8C8 2.500 16 2.500 16 8L16 11",
    "building": "M4 21L4 5L13 3L13 21M13 9L20 9L20 21M2 21L22 21M7 8L10 8M7 12L10 12M7 16L10 16",
    "db": "M5 6C5 2.500 19 2.500 19 6C19 9.500 5 9.500 5 6ZM5 6L5 18C5 21.500 19 21.500 19 18L19 6M5 12C5 15.500 19 15.500 19 12",
    "globe": _ring(12, 12, 9) + "M3 12L21 12M12 3C9 6 8 9 8 12C8 15 9 18 12 21C15 18 16 15 16 12C16 9 15 6 12 3",
}


def _scaled(d, factor, dx=0, dy=0):
    """Scales a path of absolute M, L, C and Z commands."""
    out, numbers, command = [], [], None

    def flush():
        for i, value in enumerate(numbers):
            numbers[i] = f"{value * factor + (dx if i % 2 == 0 else dy):.2f}"
        if command:
            out.append(command + " ".join(numbers))
        numbers.clear()

    token = ""
    for ch in d + "Z":
        if ch in "MLCZ":
            if token:
                numbers.append(float(token))
                token = ""
            flush()
            command = ch
        elif ch == " ":
            if token:
                numbers.append(float(token))
                token = ""
        else:
            token += ch
    return "".join(out)


def icon(name, size=18, color="text/muted", x=None, y=None):
    node = canvas(f"Icon/{name}", size, size,
                  [path("Glyph", _scaled(GLYPHS[name], size / 24), stroke=color, width=max(1.4, size / 12))])
    if x is not None:
        node["x"], node["y"] = x, y
    return node


def tile(name, size=40, color="accent/default", fill="accent/subtle"):
    """An icon on a soft square."""
    return frame(f"Tile/{name}", [icon(name, int(size * 0.5), color)], direction="horizontal", w=size, h=size,
                 main="center", cross="center", fill=fill, radius=int(size * 0.28))


# ---------------------------------------------------------------- components

def button(label, kind="secondary", link=None, ic=None, big=False, w=None):
    styles = {
        "primary": ("accent/default", "text/on-accent", None),
        "secondary": ("bg/surface", "text/primary", "border/control"),
        "ghost": (None, "text/muted", None),
        "danger": ("bg/surface", "status/danger", "border/control"),
        "nav": ("nav/active", "nav/text-strong", None),
    }
    fill, color, stroke = styles[kind]
    parts = [icon(ic, 16, color)] if ic else []
    parts.append(text(label, "body" if big else "label", color, "semibold"))
    pad = [13, 22, 13, 22] if big else [9, 14, 9, 14]
    return row(parts, name=f"Button/{kind}", gap=8, pad=pad, fill=fill, stroke=stroke, radius=CONTROL,
               link=link, w=w, main="center")


def badge(label, tone="info", dot=True):
    """Status is never colour alone: a badge always carries its word."""
    parts = [circle(f"status/{tone}", 6)] if dot else []
    parts.append(text(label, "caption", f"status/{tone}", "semibold"))
    return row(parts, name=f"Badge/{tone}", gap=6, pad=[4, 10, 4, 10], fill=f"status/{tone}-subtle", radius=PILL)


def chip(label, active=False, link=None):
    return row([text(label, "label", "accent/default" if active else "text/muted", "semibold" if active else "medium")],
               name=f"Chip/{label}", pad=[7, 14, 7, 14], fill="accent/subtle" if active else "bg/surface",
               stroke=None if active else "border/default", radius=PILL, link=link)


def avatar(initials, size=34, fill="accent/subtle", color="accent/default"):
    return row([text(initials, "caption", color, "bold")], name="Avatar", w=size, h=size, main="center",
               fill=fill, radius=PILL)


def field(label, value, w, *, hint=None, error=None, mono=False, placeholder=False, ic=None, select=False):
    inside = [icon(ic, 16)] if ic else []
    inside.append(text(value, "body", "text/muted" if placeholder else "text/primary", mono=mono))
    if select:
        inside += [spacer(), icon("chevron", 16)]
    box = row(inside, name="Input", w=w, h=42, gap=10, pad=[0, 14, 0, 14], fill="bg/surface",
              stroke="status/danger" if error else "border/control", radius=CONTROL)
    parts = [text(label, "label", weight="semibold"), box]
    if error:
        parts.append(text(error, "caption", "status/danger", w=w))
    elif hint:
        parts.append(text(hint, "caption", "text/muted", w=w))
    return col(parts, name=f"Field/{label}", gap=7)


def card(name, children, *, w=None, h=None, gap=14, pad=20, link=None, lift=False, fill="bg/surface",
         stroke="border/default"):
    return col(children, name=name, w=w, h=h, gap=gap, pad=pad, fill=fill, stroke=stroke, radius=CARD,
               link=link, lift=lift)


def card_head(title, w, right=None, sub=None):
    left = [text(title, "subtitle", weight="semibold")]
    if sub:
        left.append(text(sub, "caption", "text/muted"))
    parts = [col(left, gap=2), spacer()]
    if right:
        parts.append(right)
    return row(parts, name="Card head", w=w, gap=10)


def more(label, link=None):
    return row([text(label, "label", "accent/default", "semibold"), icon("arrow", 14, "accent/default")],
               name="Link", gap=6, link=link)


def table(name, columns, rows, width, row_links=(), row_h=56):
    padded = width - 40
    used = sum(w for _, w in columns) + 8 * (len(columns) - 1)
    assert used <= padded, f"table {name}: columns need {used}px, only {padded}px fit"
    head = row([row([text(t.upper(), "caption", "text/muted", "semibold")], w=w) for t, w in columns],
               name="Table head", w=width, h=40, gap=8, pad=[0, 20, 0, 20], fill="bg/subtle")
    body = []
    for index, values in enumerate(rows):
        cells = [row([text(v, "label") if isinstance(v, str) else v], name="Cell", w=w)
                 for v, (_, w) in zip(values, columns)]
        body.append(divider(width))
        body.append(row(cells, name="Table row", w=width, h=row_h, gap=8, pad=[0, 20, 0, 20],
                        link=row_links[index] if index < len(row_links) else None))
    return col([head, *body], name=name, w=width, fill="bg/surface", stroke="border/default", radius=CARD,
               clip=True)


def bubble(lines, w):
    return col([text(line, "label", weight="semibold" if i == 0 else "regular", w=w - 32)
                for i, line in enumerate(lines)],
               name="Message", gap=4, pad=16, w=w, fill="accent/subtle", radius=[4, 16, 16, 16])


def code(lines, w):
    return col([text(line, "caption", mono=True) for line in lines], name="Code", gap=5, pad=14, w=w,
               fill="bg/subtle", radius=CONTROL)


# ---------------------------------------------------------------- charts

def legend():
    """Names the two bar colours, whatever the accent of the theme is."""
    items = [row([rect("Key", 10, 10, color, 3), text(label, "caption", "text/muted")], gap=6)
             for label, color in (("Succeeded", "accent/default"), ("Failed", "status/danger"))]
    return row(items, name="Legend", gap=14)


def series(base, swing, n=48, rise_from=None, rise_to=None):
    """A repeatable wiggly series, optionally climbing near the end."""
    values, seed = [], 11
    for i in range(n):
        seed = (seed * 48271) % 2147483647
        value = base + (seed / 2147483647 - 0.5) * swing
        if rise_from is not None and i >= rise_from:
            t = min(1.0, (i - rise_from) / 9)
            value += (rise_to - base) * (t * t * (3 - 2 * t))
        values.append(value)
    return values


def _points(values, x0, y0, w, h, lo, hi):
    step = w / (len(values) - 1)
    return [(x0 + i * step, y0 + h - (min(hi, max(lo, v)) - lo) / (hi - lo) * h) for i, v in enumerate(values)]


def _line(points):
    return "".join(f"{'M' if i == 0 else 'L'}{x:.1f} {y:.1f}" for i, (x, y) in enumerate(points))


def spark(w, h, values, color="accent/default", x=None, y=None, silent_after=None):
    pts = _points(values, 2, 3, w - 5, h - 6, min(values) - 0.5, max(values) + 0.5)
    seen = pts[:silent_after]
    nodes = [path("Line", _line(seen), stroke=color, width=2), circle(color, 6, seen[-1][0] - 3, seen[-1][1] - 3)]
    if silent_after:
        nodes.append(path("No data", f"M{seen[-1][0] + 6:.1f} {seen[-1][1]:.1f}L{w - 2} {seen[-1][1]:.1f}",
                          stroke="border/control", width=2, dashes=[2, 6]))
    node = canvas("Sparkline", w, h, nodes)
    if x is not None:
        node["x"], node["y"] = x, y
    return node


def area_chart(w, h, values, lo, hi, *, limit=None, ticks=(), x_labels=(), x=None, y=None):
    left, top, bottom = 36, 10, 24
    pw, ph = w - left - 8, h - top - bottom
    pts = _points(values, left, top, pw, ph, lo, hi)
    to_y = lambda v: top + ph - (v - lo) / (hi - lo) * ph
    nodes = []
    for tick in ticks:
        nodes.append(rect("Grid", pw, 1, "border/default", x=left, y=to_y(tick)))
        nodes.append(text(str(tick), "caption", "text/muted", mono=True, x=4, y=to_y(tick) - 8))
    base = top + ph
    nodes.append(path("Area", f"{_line(pts)}L{pts[-1][0]:.1f} {base}L{pts[0][0]:.1f} {base}Z",
                      fill="accent/subtle", opacity=0.75))
    nodes.append(path("Line", _line(pts), stroke="accent/default", width=2.5))
    if limit is not None:
        ly = to_y(limit)
        over = []
        for (ax, ay), (bx, by) in zip(pts, pts[1:]):
            if ay <= ly or by <= ly:
                if ay > ly:
                    ax, ay = ax + (bx - ax) * (ay - ly) / (ay - by), ly
                if by > ly:
                    bx, by = bx - (bx - ax) * (by - ly) / (by - ay), ly
                over.append(f"M{ax:.1f} {ay:.1f}L{bx:.1f} {by:.1f}")
        if over:
            nodes.append(path("Over limit", "".join(over), stroke="status/danger", width=2.5))
        nodes.append(path("Limit", f"M{left} {ly:.1f}L{left + pw} {ly:.1f}", stroke="status/danger", width=1,
                          dashes=[6, 4]))
        nodes.append(text(f"limit {limit}", "caption", "status/danger", "semibold", x=left + 6, y=ly - 18))
    hot = limit is not None and values[-1] > limit
    nodes.append(circle("status/danger" if hot else "accent/default", 10, pts[-1][0] - 5, pts[-1][1] - 5,
                        stroke="bg/surface"))
    for i, label in enumerate(x_labels):
        at = left + pw * i / max(1, len(x_labels) - 1)
        width = len(label) * 7.2  # monospace caption
        offset = 0 if i == 0 else (width - 6 if i == len(x_labels) - 1 else width / 2)
        nodes.append(text(label, "caption", "text/muted", mono=True, x=at - offset, y=h - 16))
    node = canvas("Chart", w, h, nodes)
    if x is not None:
        node["x"], node["y"] = x, y
    return node


def bars(w, h, good, bad):
    """Stacked bars: succeeded below, failed above, two pixels apart."""
    n, gap = len(good), 6
    bw = (w - gap * (n - 1)) / n
    top = max(g + b for g, b in zip(good, bad)) or 1
    nodes = []
    for i, (g, b) in enumerate(zip(good, bad)):
        gh, bh = g / top * (h - 4), b / top * (h - 4)
        x = i * (bw + gap)
        nodes.append(rect("Ok", bw, max(2, gh), "accent/default", radius=[3, 3, 0, 0], x=x, y=h - gh))
        if b:
            nodes.append(rect("Failed", bw, max(4, bh), "status/danger", radius=[3, 3, 0, 0], x=x,
                              y=h - gh - 2 - max(4, bh)))
    return canvas("Bars", w, h, nodes)


def beats(pattern, h=22):
    """One mark per test: tall when it passed, short and red when it did not."""
    nodes = [rect("Beat", 6, h if c == "1" else h * 0.5, "status/ok" if c == "1" else "status/danger", radius=2,
                  x=i * 9, y=0 if c == "1" else h * 0.5) for i, c in enumerate(pattern)]
    return canvas("Test history", len(pattern) * 9, h, nodes)


def edge(x1, y1, x2, y2, color="border/control", width=2, dashes=None):
    bend = max(32, abs(x2 - x1) / 2)
    d = f"M{x1} {y1}L{x2} {y2}" if x1 == x2 else f"M{x1} {y1}C{x1 + bend} {y1} {x2 - bend} {y2} {x2} {y2}"
    return path("Edge", d, stroke=color, width=width, dashes=dashes)


def dot_grid(w, h, step=24):
    d = "".join(f"M{x} {y}L{x + 0.1} {y}" for x in range(step // 2, w, step) for y in range(step // 2, h, step))
    return path("Dot grid", d, stroke="border/default", width=2)


def flow_node(x, y, w, ic, title, sub, *, tone=None, selected=False, link=None):
    border = f"status/{tone}" if tone else ("accent/default" if selected else "border/default")
    inner = row([tile(ic, 36, f"status/{tone}" if tone else "accent/default",
                      f"status/{tone}-subtle" if tone else "accent/subtle"),
                 col([text(title, "label", weight="semibold"), text(sub, "caption", "text/muted")], gap=2)],
                name=f"Node/{title}", w=w, h=64, gap=10, pad=[0, 12, 0, 12], fill="bg/surface", stroke=border,
                radius=12, x=x, y=y, lift=True, link=link)
    if selected or tone:
        inner["props"]["strokeWeight"] = 2
    return inner


# ---------------------------------------------------------------- brand

def mark(size=30, fill="accent/default", ink="text/on-accent"):
    """Two sources joined into one flow. The name is not cleared yet."""
    s = size / 28
    line = path("Links", _scaled("M8 8L14 14L8 20M14 14L20 14", s), stroke=ink, width=2 * s)
    dots = [circle(ink, 6 * s, x * s, y * s) for x, y in ((5, 5), (5, 17), (17, 11))]
    return canvas("Logo mark", size, size, [line, *dots], fill=fill, radius=8 * s)


def wordmark(color="text/primary", size=30, link=None):
    on_bar = color.startswith("nav/")
    logo = mark(size, "nav/accent", "nav/bg") if on_bar else mark(size)
    return row([logo, text("Axtrelia", "subtitle", color, "bold", px=size * 0.62)], name="Logo", gap=10,
               link=link)


# ---------------------------------------------------------------- app shell

MENU = [
    ("MONITOR", [("Dashboard", "home", "dashboard"), ("Devices", "device", "devices"), ("Alerts", "bell", "alerts")]),
    ("BUILD", [("Workflows", "flow", "workflows"), ("Connections", "plug", "connections"),
               ("Notifications", "send", "notifications")]),
    ("OPERATE", [("Runs", "runs", "runs"), ("Deployments", "rocket", "deployments")]),
    ("GOVERN", [("Members", "users", "members"), ("Audit log", "log", "audit"), ("Settings", "gear", "settings")]),
]


def sidebar(active, h):
    inner = SIDEBAR - 28
    org = row([avatar("DI", 34, "nav/bg", "nav/accent"),
               col([text("Demo Industries", "label", "nav/text-strong", "semibold"),
                    text("Plant North", "caption", "nav/text"),
                    text("Cooling loop", "caption", "nav/text-strong", "semibold")], gap=1),
               spacer(), icon("chevron", 16, "nav/text")],
              name="Organization switcher", w=inner, h=70, gap=10, pad=[0, 10, 0, 10], fill="nav/active", radius=12)
    groups = []
    for title, entries in MENU:
        items = [row([text(title, "caption", "nav/text", "semibold", letterSpacing="8%")], pad=[0, 0, 4, 12])]
        for label, ic, target in entries:
            on = label == active
            parts = [icon(ic, 18, "nav/accent" if on else "nav/text"),
                     text(label, "body", "nav/text-strong" if on else "nav/text", "semibold" if on else "medium")]
            if label == "Alerts":
                parts += [spacer(), row([text("2", "caption", "nav/bg", "bold")], w=22, h=18,
                                        main="center", fill="nav/accent", radius=PILL)]
            items.append(row(parts, name=f"Nav/{label}", w=inner, h=36, gap=12, pad=[0, 12, 0, 12],
                             fill="nav/active" if on else None, radius=CONTROL, link=target))
        groups.append(col(items, name=title.title(), gap=2))
    user = row([avatar("AR", 34, "nav/active", "nav/text-strong"),
                col([text("Ada Rivera", "label", "nav/text-strong", "semibold"),
                     text("Organization owner", "caption", "nav/text")], gap=1)],
               name="User", gap=10, pad=[8, 8, 8, 8], w=inner, link="signin")
    top = col([row([wordmark("nav/text-strong", link="dashboard")], pad=[6, 8, 6, 8]), org, *groups],
              name="Top", gap=16)
    return col([top, user], name="Sidebar", w=SIDEBAR, h=h, pad=[14, 14, 14, 14], fill="nav/bg",
               main="spaceBetween")


def topbar(crumbs, environment):
    tone = {"Production": "danger", "Staging": "warn", "Development": "info"}[environment]
    trail = []
    for i, crumb in enumerate(crumbs):
        if i:
            trail.append(text("/", "label", "border/control"))
        last = i == len(crumbs) - 1
        trail.append(text(crumb, "label", "text/primary" if last else "text/muted", "semibold" if last else "regular"))
    search = row([icon("search", 16), text("Search devices, workflows, runs", "label", "text/muted"), spacer(),
                  text("Ctrl K", "caption", "text/muted", mono=True)],
                 name="Search", w=340, h=38, gap=10, pad=[0, 12, 0, 12], fill="bg/subtle", radius=CONTROL)
    env = row([circle(f"status/{tone}", 8), text(environment, "label", f"status/{tone}", "semibold"),
               icon("chevron", 14, f"status/{tone}")], name="Environment", gap=8, pad=[8, 12, 8, 12],
              fill=f"status/{tone}-subtle", radius=CONTROL)
    return row([row(trail, gap=8), spacer(), search, env,
                row([icon("bell", 18)], w=38, h=38, main="center", stroke="border/default", radius=CONTROL,
                    link="alerts")],
               name="Top bar", w=MAIN, h=TOPBAR, gap=14, pad=[0, PAD, 0, PAD], fill="bg/surface",
               stroke="border/default")


def heading(title, subtitle, actions=()):
    return row([col([text(title, "title", weight="bold", letterSpacing="-1%"), text(subtitle, "body", "text/muted")],
                    gap=4), spacer(), *actions], name="Page heading", w=CONTENT, gap=10)


def app(name, active, crumbs, body, *, environment="Staging", h=H):
    main = col([topbar(crumbs, environment), col(body, name="Content", w=MAIN, gap=18, pad=PAD)],
               name="Main", w=MAIN, h=h)
    return frame(name, [sidebar(active, h), main], direction="horizontal", w=W, h=h, fill="bg/app", clip=True)
