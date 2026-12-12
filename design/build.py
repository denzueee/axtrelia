"""Generates the AXTRELIA screens with FigCraft.

Run from anywhere:  python design/build.py
Needs figcraft-cli (set FIGCRAFT_CLI if it is not at the default Windows path).

Outputs next to this file: axtrelia.figcraft, exports/*.png and prototype.html.
All names, hosts and values on the screens are invented sample data.
"""

import json
import os
import pathlib
import subprocess
import sys
import tempfile

HERE = pathlib.Path(__file__).resolve().parent
TOKENS = json.loads((HERE / "tokens.json").read_text(encoding="utf-8"))
CLI = os.environ.get("FIGCRAFT_CLI", r"C:\Program Files\ArtCraft\FigCraft\figcraft-cli.exe")

W = TOKENS["layout"]["frameWidth"]
H = TOKENS["layout"]["frameHeight"]
SIDEBAR = TOKENS["layout"]["sidebarWidth"]
TOPBAR = TOKENS["layout"]["topbarHeight"]
MAIN = W - SIDEBAR
SIZE = TOKENS["font"]["size"]
WEIGHT = TOKENS["font"]["weight"]
FAMILY = TOKENS["font"]["family"]
MONO = TOKENS["font"]["mono"]
RADIUS = TOKENS["radius"]


def var(name):
    assert name in TOKENS["color"], name
    return {"$var": name}


# ---------------------------------------------------------------- primitives

def frame(name, children=(), *, w=None, h=None, direction="vertical", gap=0, pad=0,
          fill=None, stroke=None, radius=None, main=None, cross=None, grow=False,
          x=None, y=None, link=None, **extra):
    props = {}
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


def spacer():
    return frame("Spacer", direction="horizontal", grow=True)


def text(value, size="body", color="text/primary", weight="regular", *, mono=False, w=None, **extra):
    props = {
        "fontFamily": MONO if mono else FAMILY,
        "fontSize": SIZE[size],
        "fontWeight": WEIGHT[weight],
        "fill": var(color),
    }
    node = {"type": "text", "name": value[:32], "text": value, "props": props}
    if w:
        node["width"] = w
        props["textAutoResize"] = "height"
    props.update(extra)
    return node


def rect(name, w, h, fill, radius=0, x=None, y=None):
    node = {"type": "rectangle", "name": name, "width": w, "height": h,
            "props": {"fill": var(fill), "cornerRadius": radius}}
    if x is not None:
        node["x"], node["y"] = x, y
    return node


def dot(color, size=8):
    return {"type": "ellipse", "name": "Dot", "width": size, "height": size, "props": {"fill": var(color)}}


def divider(width):
    return rect("Divider", width, 1, "border/default")


# ---------------------------------------------------------------- components

def button(label, kind="secondary", link=None):
    styles = {
        "primary": ("accent/default", "text/on-accent", None),
        "secondary": ("bg/surface", "text/primary", "border/control"),
        "danger": ("bg/surface", "status/danger", "border/control"),
    }
    fill, color, stroke = styles[kind]
    return row([text(label, "label", color, "medium")], name=f"Button/{kind}", pad=[8, 14, 8, 14],
               fill=fill, stroke=stroke, radius=RADIUS["control"], link=link)


def badge(label, tone="info"):
    """Status is never colour alone: a badge always carries its word."""
    return row([dot(f"status/{tone}", 6), text(label, "caption", f"status/{tone}", "medium")],
               name=f"Badge/{tone}", gap=6, pad=[3, 8, 3, 8], fill=f"status/{tone}-subtle",
               radius=RADIUS["pill"])


def field(label, value, w, *, hint=None, error=None, mono=False, placeholder=False):
    box = row([text(value, "body", "text/muted" if placeholder else "text/primary", mono=mono)],
              name="Input", w=w, h=36, pad=[0, 12, 0, 12], fill="bg/surface",
              stroke="status/danger" if error else "border/control", radius=RADIUS["control"])
    parts = [text(label, "label", weight="medium"), box]
    if error:
        parts.append(text(error, "caption", "status/danger", w=w))
    elif hint:
        parts.append(text(hint, "caption", "text/muted", w=w))
    return col(parts, name=f"Field/{label}", gap=6)


def card(name, children, *, w=None, gap=12, pad=16, link=None, grow=False):
    return col(children, name=name, w=w, gap=gap, pad=pad, fill="bg/surface",
               stroke="border/default", radius=RADIUS["card"], link=link, grow=grow)


def cell(content, w):
    return row([content], name="Cell", w=w)


def table(name, columns, rows, width, row_links=()):
    padded = width - 32
    used = sum(w for _, w in columns)
    assert used <= padded, f"table {name}: columns need {used}px, only {padded}px fit"
    head = row([cell(text(title, "caption", "text/muted", "semibold"), w) for title, w in columns],
               name="Table head", w=width, h=36, pad=[0, 16, 0, 16], fill="bg/subtle")
    body = []
    for index, values in enumerate(rows):
        cells = []
        for value, (_, w) in zip(values, columns):
            content = text(value, "label") if isinstance(value, str) else value
            cells.append(cell(content, w))
        link = row_links[index] if index < len(row_links) else None
        body.append(divider(width))
        body.append(row(cells, name="Table row", w=width, h=48, pad=[0, 16, 0, 16], link=link))
    return col([head, *body], name=name, w=width, fill="bg/surface", stroke="border/default",
               radius=RADIUS["card"], clip=True)


def logo(size=28):
    """Provisional mark: two sources joined into one flow. The name is not cleared yet."""
    s = size / 28
    line = {"type": "vector", "name": "Links",
            "path": f"M {8*s} {8*s} L {14*s} {14*s} L {8*s} {20*s} M {14*s} {14*s} L {20*s} {14*s}",
            "props": {"stroke": var("text/on-accent"), "strokeWeight": 2 * s, "fill": "none",
                      "strokeCap": "round", "strokeJoin": "round"}}
    dots = [{"type": "ellipse", "name": "Node", "x": x * s, "y": y * s, "width": 6 * s, "height": 6 * s,
             "props": {"fill": var("text/on-accent")}} for x, y in ((5, 5), (5, 17), (17, 11))]
    return frame("Logo mark", [line, *dots], direction=None, w=size, h=size, fill="accent/default",
                 radius=7 * s)


def wordmark():
    return row([logo(), text("AXTRELIA", "subtitle", weight="semibold", letterSpacing="4%")],
               name="Logo", gap=10)


# ---------------------------------------------------------------- app shell

NAV = [("Projects", "projects"), ("Connections", "connections"), ("Workflows", "designer"),
       ("Executions", "execution"), ("Alerts", "alerts"), ("Notifications", "notification")]


def sidebar(active):
    items = []
    for label, target in NAV:
        on = label == active
        items.append(row(
            [text(label, "body", "accent/default" if on else "text/primary",
                  "semibold" if on else "regular")],
            name=f"Nav/{label}", w=SIDEBAR - 24, h=36, pad=[0, 12, 0, 12],
            fill="accent/subtle" if on else None, radius=RADIUS["control"], link=target))
    org = col([text("Organization", "caption", "text/muted"),
               text("Demo Industries", "label", weight="semibold"),
               text("Plant North / Cooling loop", "caption", "text/muted")],
              name="Organization switcher", gap=2, pad=12, w=SIDEBAR - 24,
              stroke="border/control", radius=RADIUS["control"])
    return col([row([wordmark()], pad=[4, 8, 12, 8]), org, col(items, name="Nav", gap=2)],
               name="Sidebar", w=SIDEBAR, h=H, gap=12, pad=12, fill="bg/surface",
               stroke="border/default")


def topbar(crumbs, environment):
    tone = {"production": "danger", "staging": "warn", "development": "info"}[environment]
    return row([text(crumbs, "label", "text/muted"), spacer(), badge(environment.title(), tone),
                row([text("AR", "caption", "accent/default", "semibold")], name="Avatar", w=32, h=32,
                    main="center", fill="accent/subtle", radius=RADIUS["pill"])],
               name="Top bar", w=MAIN, h=TOPBAR, gap=16, pad=[0, 24, 0, 24], fill="bg/surface",
               stroke="border/default")


def heading(title, subtitle, actions=()):
    return row([col([text(title, "title", weight="semibold"), text(subtitle, "body", "text/muted")], gap=4),
                spacer(), *actions], name="Page heading", w=MAIN - 48, gap=8)


def app(name, active, crumbs, body, environment="staging"):
    main = col([topbar(crumbs, environment), col(body, name="Content", w=MAIN, gap=16, pad=24)],
               name="Main", w=MAIN, h=H)
    return frame(name, [sidebar(active), main], direction="horizontal", w=W, h=H, fill="bg/app", clip=True)


# ---------------------------------------------------------------- screens

def sign_in():
    box = card("Sign-in card", [
        wordmark(),
        text("Sign in", "title", weight="semibold"),
        text("Use your organization's identity provider. AXTRELIA does not store passwords.",
             "body", "text/muted", w=336),
        row([text("Continue to sign in", "body", "text/on-accent", "semibold")], name="Button/primary",
            w=336, h=40, main="center", fill="accent/default", radius=RADIUS["control"], link="projects"),
        text("Trouble signing in? Ask your organization administrator.", "caption", "text/muted", w=336),
    ], w=400, gap=16, pad=32)
    return frame("01 Sign in", [box], w=W, h=H, fill="bg/app", main="center", cross="center")


def projects():
    def project(title, envs, summary, link):
        return card(f"Project/{title}", [
            text(title, "subtitle", weight="semibold"),
            text(summary, "label", "text/muted"),
            row([badge(label, tone) for label, tone in envs], name="Environments", gap=8),
        ], w=376, link=link)

    attention = table("Needs attention", [("Item", 420), ("Project", 260), ("State", 200), ("Since", 160)], [
        ["High supply temperature on chiller 2", "Cooling loop", badge("Critical", "danger"), "12 minutes"],
        ["Telegram channel failed its last delivery", "Cooling loop", badge("Degraded", "warn"), "1 hour"],
        ["Workflow version 4 waits for approval", "Energy reporting", badge("Waiting", "info"), "Yesterday"],
    ], MAIN - 48, row_links=("alerts", "notification", "designer"))
    return app("02 Projects", "Projects", "Demo Industries", [
        heading("Projects", "Workspace: Plant North", [button("New workspace"), button("New project", "primary")]),
        row([
            project("Cooling loop", [("Production: healthy", "ok"), ("Staging: healthy", "ok")],
                    "3 connections, 2 workflows", "connections"),
            project("Energy reporting", [("Staging: degraded", "warn")], "1 connection, 1 workflow", "connections"),
            project("Line 4 counters", [("Development: not set up", "info")], "No connections yet", "wizard"),
        ], name="Project cards", gap=16, cross="min"),
        text("Needs attention", "subtitle", weight="semibold"),
        attention,
    ])


def connections():
    listing = table("Connections",
                    [("Name", 300), ("Type", 180), ("Target", 300), ("Status", 180), ("Last test", 160)], [
                        ["Chiller PLC", "Modbus TCP", text("10.20.0.15:502", "label", mono=True),
                         badge("Healthy", "ok"), "2 minutes ago"],
                        ["Service desk CRM", "REST API", text("crm.example.com", "label", mono=True),
                         badge("Healthy", "ok"), "1 hour ago"],
                        ["Meter gateway", "Modbus TCP", text("10.20.0.31:502", "label", mono=True),
                         badge("Failing", "danger"), "5 minutes ago"],
                    ], MAIN - 48)
    return app("03 Connections", "Connections", "Demo Industries / Cooling loop / Connections", [
        heading("Connections", "Devices and systems this project can reach.",
                [button("New connection", "primary", link="wizard")]),
        listing,
        text("Device writes are disabled for every connection.", "caption", "text/muted"),
    ])


def wizard():
    steps = row([badge("1 Type: Modbus TCP", "ok"), badge("2 Settings", "info"),
                 text("3 Review", "caption", "text/muted")], name="Steps", gap=12)
    form = card("Connection form", [
        field("Name", "Chiller PLC", 560),
        row([field("Host", "10.20.0.15", 372, mono=True), field("Port", "502", 176, mono=True)],
            gap=12, cross="min"),
        row([field("Unit id", "1", 176, mono=True),
             field("Timeout (ms)", "3000", 372, mono=True, hint="Between 100 and 30000.")],
            gap=12, cross="min"),
        field("Access", "Read only", 560, hint="This connector version cannot write to devices."),
        row([button("Back", link="connections"), spacer(), button("Test connection"),
             button("Save connection", "primary", link="connections")], name="Actions", w=560, gap=8),
    ], w=592, gap=16, pad=16)
    result = card("Test result", [
        row([text("Connection test", "subtitle", weight="semibold"), spacer(), badge("Failed", "danger")],
            w=520),
        text("The device did not answer in time.", "body", weight="medium", w=520),
        text("Error class: TIMEOUT. The TCP connection opened, but no reply arrived within 3000 ms. "
             "Check the unit id and that the device accepts another client.", "label", "text/muted", w=520),
        divider(520),
        *[row([text(label, "label"), spacer(), text(duration, "label", "text/muted", mono=True),
               badge(state, tone)], name="Test step", w=520, gap=12)
          for label, duration, state, tone in (("Resolve host", "1 ms", "Passed", "ok"),
                                               ("Open TCP connection", "14 ms", "Passed", "ok"),
                                               ("Read one register", "3000 ms", "Failed", "danger"))],
        text("Request id req_01EXAMPLE", "caption", "text/muted", mono=True),
    ], w=552)
    return app("04 New connection", "Connections", "Demo Industries / Cooling loop / Connections / New", [
        heading("New connection", "The form is built from the connector's manifest."),
        steps,
        row([form, result], name="Wizard body", gap=16, cross="min"),
    ])


def designer(name="05 Workflow designer"):
    canvas_w, canvas_h = 640, 700
    node_w = 340
    left = (canvas_w - node_w) // 2
    steps = [("Trigger", "Modbus reading", "Chiller PLC, register 40001, every 5 s", "info"),
             ("Transform", "Normalize", "raw / 10 to temperature (celsius)", "info"),
             ("Condition", "Above 80 celsius", "for 60 seconds", "warn"),
             ("Action", "Create service ticket", "Service desk CRM, POST /tickets", "info"),
             ("Notify", "Telegram: maintenance", "Template: high temperature", "info")]
    drawn = []
    for index, (kind, title, detail, tone) in enumerate(steps):
        y = 24 + index * 132
        if index:
            drawn.append(rect("Edge", 2, 36, "border/default", x=canvas_w // 2 - 1, y=y - 36))
        selected = index == 2
        drawn.append(frame(f"Step/{kind}", [
            row([text(title, "body", weight="semibold"), spacer(), badge(kind, tone)], w=node_w - 24),
            text(detail, "caption", "text/muted"),
        ], w=node_w, h=96, gap=8, pad=12, x=left, y=y, fill="bg/surface",
            stroke="accent/default" if selected else "border/default", radius=RADIUS["card"]))
    canvas = frame("Canvas", drawn, direction=None, w=canvas_w, h=canvas_h, fill="bg/subtle",
                   radius=RADIUS["card"])

    palette = card("Step palette", [text("Add a step", "label", weight="semibold")] + [
        row([text(label, "label")], name="Palette item", w=152, h=32, pad=[0, 10, 0, 10],
            stroke="border/control", radius=RADIUS["control"])
        for label in ("Condition", "Transform", "HTTP request", "Database query", "Notify", "Wait")
    ], w=176, gap=8, pad=12)

    inspector = card("Inspector", [
        text("Condition", "subtitle", weight="semibold"),
        field("Value", "payload.temperature", 270, mono=True),
        field("Operator", "greater than", 270),
        field("Threshold", "80", 270, mono=True),
        field("For at least (seconds)", "60", 270, hint="Avoids alerts from one noisy reading."),
        divider(270),
        text("When false", "label", weight="medium"),
        text("End the run. No ticket, no message.", "caption", "text/muted", w=270),
    ], w=302)

    return app(name, "Workflows", "Demo Industries / Cooling loop / Workflows / High temperature", [
        heading("High temperature ticket", "Version 4, draft. Version 3 runs in staging.",
                [badge("Draft", "warn"), button("Test run", link="execution"), button("Save draft"),
                 button("Request deployment", "primary")]),
        row([palette, canvas, inspector], name="Designer", gap=16, cross="min"),
    ])


def notification():
    form = card("Channel form", [
        field("Channel name", "Maintenance team", 560),
        field("Provider", "Telegram", 560, hint="Installed providers appear here."),
        field("Bot token", "Stored. Enter a new value to replace it.", 560, placeholder=True,
              hint="Write only: the token is never shown again."),
        field("Chat id", "-1001234567890", 560, mono=True),
        row([button("Cancel", link="projects"), spacer(), button("Send test message"),
             button("Save channel", "primary")], name="Actions", w=560, gap=8),
    ], w=592, gap=16)
    preview = card("Message preview", [
        text("Message preview", "subtitle", weight="semibold"),
        col([text("High temperature on chiller 2", "body", weight="semibold"),
             text("Supply temperature 84.2 celsius (limit 80).", "label"),
             text("Ticket CRM-1042 was created.", "label")],
            name="Bubble", gap=4, pad=12, w=520, fill="bg/subtle", radius=RADIUS["card"]),
        text("Variables: {{asset.name}}, {{value}}, {{limit}}, {{ticket.id}}", "caption",
             "text/muted", mono=True, w=520),
        divider(520),
        row([text("Last test", "label"), spacer(), badge("Delivered", "ok")], w=520),
    ], w=552)
    return app("06 Notification channel", "Notifications", "Demo Industries / Cooling loop / Notifications / New", [
        heading("New notification channel", "Each organization configures its own providers."),
        row([form, preview], name="Channel body", gap=16, cross="min"),
    ])


def execution():
    def step(title, duration, tone, state, selected=False):
        return row([dot(f"status/{tone}", 10),
                    col([text(title, "body", weight="medium"), text(duration, "caption", "text/muted", mono=True)],
                        gap=2),
                    spacer(), badge(state, tone)],
                   name="Run step", w=440, h=60, gap=12, pad=[0, 12, 0, 12],
                   fill="accent/subtle" if selected else None, radius=RADIUS["control"])

    timeline = card("Timeline", [
        text("Steps", "subtitle", weight="semibold"),
        step("Modbus reading", "0 ms", "ok", "Succeeded"),
        step("Normalize", "1 ms", "ok", "Succeeded"),
        step("Above 80 celsius", "60 s", "ok", "True"),
        step("Create service ticket", "412 ms, attempt 2 of 5", "ok", "Succeeded", selected=True),
        step("Telegram: maintenance", "230 ms", "ok", "Delivered"),
    ], w=472, gap=4)

    def code(title, lines):
        return col([text(title, "label", weight="medium"),
                    col([text(line, "caption", mono=True) for line in lines], name="Code", gap=4,
                        pad=12, w=600, fill="bg/subtle", radius=RADIUS["control"])],
                   name=title, gap=6)

    detail = card("Step detail", [
        row([text("Create service ticket", "subtitle", weight="semibold"), spacer(),
             text("Idempotency key run_01EXAMPLE:4", "caption", "text/muted", mono=True)], w=600),
        code("Input", ['{ "asset": "chiller-2",', '  "temperature": 84.2,', '  "authorization": "[redacted]" }']),
        code("Output", ['{ "status": 201,', '  "ticket_id": "CRM-1042" }']),
        code("Attempts", ["1  503 from crm.example.com, retried after 2 s", "2  201 created"]),
    ], w=632)
    return app("07 Execution", "Executions", "Demo Industries / Cooling loop / Executions / run_01EXAMPLE", [
        heading("Run run_01EXAMPLE", "High temperature ticket, version 3. Started 14:02:11 local time.",
                [badge("Succeeded", "ok"), button("Open workflow", link="designer")]),
        row([timeline, detail], name="Run body", gap=16, cross="min"),
    ])


def alerts():
    listing = table("Alerts",
                    [("Alert", 320), ("Severity", 140), ("State", 160), ("Asset", 160), ("Raised", 120),
                     ("Actions", 220)], [
                        ["High supply temperature", badge("Critical", "danger"), badge("Open", "danger"),
                         "Chiller 2", "14:02",
                         row([button("Acknowledge"), button("Resolve")], gap=8)],
                        ["Meter gateway unreachable", badge("Warning", "warn"), badge("Acknowledged", "warn"),
                         "Meter 7", "13:40", row([button("Resolve")], gap=8)],
                        ["Pump vibration high", badge("Warning", "warn"), badge("Resolved", "ok"),
                         "Pump 1", "Yesterday", text("Resolved by A. Rivera", "caption", "text/muted")],
                    ], MAIN - 48, row_links=("execution",))
    return app("08 Alerts", "Alerts", "Demo Industries / Cooling loop / Alerts", [
        heading("Alerts", "Acknowledge or resolve. Every action is audited.",
                [button("Filter: all states")]),
        listing,
    ], environment="production")


def foundations():
    def swatch(name):
        return col([frame("Chip", direction="horizontal", w=150, h=48, fill=name, stroke="border/default",
                          radius=RADIUS["control"]),
                    text(name, "caption", "text/muted", mono=True)], name=f"Swatch/{name}", gap=4)

    names = list(TOKENS["color"])
    swatches = [row([swatch(n) for n in names[i:i + 6]], name="Swatch row", gap=16, cross="min")
                for i in range(0, len(names), 6)]
    return frame("Foundations", [
        wordmark(),
        text("Colour tokens", "subtitle", weight="semibold"), *swatches,
        text("Type", "subtitle", weight="semibold"),
        col([text(f"{key} {value}px", key, mono=False) for key, value in SIZE.items()], gap=6),
        text("Controls", "subtitle", weight="semibold"),
        row([button("Primary", "primary"), button("Secondary"), button("Danger", "danger")], gap=12),
        row([badge("OK", "ok"), badge("Warning", "warn"), badge("Critical", "danger"), badge("Info", "info")], gap=12),
        row([field("Label", "Value", 240), field("With error", "99999", 240, error="Port must be 1 to 65535."),
             field("With hint", "3000", 240, hint="Milliseconds.")], gap=16, cross="min"),
    ], w=W, h=H + 100, gap=14, pad=40, fill="bg/app")


SCREENS = [("signin", "01-sign-in", sign_in), ("projects", "02-projects", projects),
           ("connections", "03-connections", connections), ("wizard", "04-new-connection", wizard),
           ("designer", "05-workflow-designer", designer), ("notification", "06-notification-channel", notification),
           ("execution", "07-execution", execution), ("alerts", "08-alerts", alerts)]
EXTRAS = [("designer-dark", "09-workflow-designer-dark", lambda: designer("09 Workflow designer (dark)")),
          ("foundations", "00-foundations", foundations)]


# ---------------------------------------------------------------- run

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
        sys.exit(f"figcraft failed: {done.stderr.strip()}")
    return results


def main():
    (HERE / "exports").mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory() as tmp:
        work = pathlib.Path(tmp)
        base = work / "base.figcraft"

        steps = [{"command": "variable.createCollection", "params": {"name": "color", "modes": ["light", "dark"]}}]
        steps += [{"command": "variable.create",
                   "params": {"collection": "color", "name": name, "type": "color", "values": modes}}
                  for name, modes in TOKENS["color"].items()]
        offset = len(steps)

        specs = SCREENS + EXTRAS
        trees = []
        for index, (_, _, build) in enumerate(specs):
            tree = build()
            tree["x"] = (index % 4) * (W + 120)
            tree["y"] = (index // 4) * (H + 200)
            trees.append(tree)
            steps.append({"command": "node.create", "params": strip(tree)})
        results = run(steps, work, base)

        ids = {key: results[offset + i]["result"]["id"] for i, (key, _, _) in enumerate(specs)}
        more = [{"command": "variable.setMode",
                 "params": {"ids": [ids["designer-dark"]], "collection": "color", "mode": "dark"}}]
        for i, tree in enumerate(trees[: len(SCREENS)]):
            for node_id, target in links(tree, results[offset + i]["result"]):
                if ids[target] == ids[specs[i][0]]:
                    continue
                more.append({"command": "proto.interaction.add",
                             "params": {"id": node_id, "trigger": {"type": "onClick"},
                                        "action": {"type": "navigate", "dest": ids[target]}}})
        more.append({"command": "proto.flow.add", "params": {"start": ids["signin"], "name": "Slice"}})

        final = HERE / "axtrelia.figcraft"
        run(more, work, final, source=base)

        for key, filename, _ in specs:
            done = subprocess.run([CLI, "--no-system-fonts", "export", str(final), "--node", str(ids[key]),
                                   "--out", str(HERE / "exports" / f"{filename}.png")],
                                  capture_output=True, text=True, encoding="utf-8")
            if done.returncode != 0:
                sys.exit(f"export of {filename} failed: {done.stderr.strip()}")

        # The prototype plays every top-level frame, so the extras are removed from its copy.
        proto = [{"command": "select.set", "params": {"ids": [ids[k] for k, _, _ in EXTRAS]}},
                 {"command": "edit.delete", "params": {}},
                 {"command": "file.exportPrototypeHtml", "params": {"path": "prototype.html"}}]
        outcome = run(proto, work, work / "proto.figcraft", source=final)
        warnings = outcome[-1]["result"].get("warnings", [])
        (HERE / "prototype.html").write_bytes((work / "prototype.html").read_bytes())

    print(f"{len(specs)} frames exported, prototype warnings: {warnings}")


if __name__ == "__main__":
    main()
