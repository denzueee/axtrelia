"""Every screen of the mockup. `ALL` at the end lists them in the order they are placed."""

from kit import *  # noqa: F403  (the kit is the drawing vocabulary of this file)

WIDE = 1140  # text column of the public pages
EDGE = (W - WIDE) // 2
CRUMB = ["Demo Industries", "Cooling loop"]

HOT = series(74, 1.6, 48, rise_from=34, rise_to=85)
CALM = series(3.2, 0.25)
# Runs in the last 24 hours: 40 succeeded and 1 failed, the 41 every screen reports.
PER_HOUR = [1, 1, 1, 1, 1, 1, 2, 3, 2, 2, 3, 2, 2, 2, 4, 2, 2, 1, 2, 1, 1, 1, 1, 1]
FAILED = [int(hour == 2) for hour in range(24)]


# ================================================================ public

def section(name, children, *, fill=None, pad_y=88, gap=40, cross="center"):
    return col(children, name=name, w=W, gap=gap, pad=[pad_y, EDGE, pad_y, EDGE], fill=fill, cross=cross)


def title_block(eyebrow, title, body, *, dark=False, align="center", w=720):
    ink = "nav/text-strong" if dark else "text/primary"
    soft = "nav/text" if dark else "text/muted"
    accent = "nav/accent" if dark else "accent/default"
    return col([text(eyebrow.upper(), "caption", accent, "bold", letterSpacing="12%"),
                text(title, "title", ink, "bold", px=38, w=w, align=align, letterSpacing="-2%", lineHeight="115%"),
                text(body, "subtitle", soft, w=w, align=align, lineHeight="155%")],
               gap=14, cross="center" if align == "center" else "min")


def preview_window():
    """The product itself, as the picture on the landing page."""
    def stat(label, value, note, tone, values):
        return row([col([text(label, "caption", "text/muted"), text(value, "title", weight="bold"),
                         text(note, "caption", f"status/{tone}", "semibold")], gap=2),
                    spacer(), spark(84, 36, values, f"status/{tone}" if tone != "ok" else "accent/default")],
                   name="Stat", w=348, h=88, pad=[0, 16, 0, 16], fill="bg/surface", stroke="border/default",
                   radius=12)

    flow = canvas("Flow", 360, 280, [
        edge(150, 46, 206, 134, "status/danger", 2.5), edge(150, 140, 206, 140), edge(150, 234, 206, 146,
                                                                                     "border/control", 2, [4, 5]),
        flow_node(0, 14, 150, "temp", "TT-201", "85.3 °C", tone="danger"),
        flow_node(0, 108, 150, "gauge", "PT-202", "3.2 bar"),
        flow_node(0, 202, 150, "device", "EM-07", "silent", tone="warn"),
        flow_node(206, 108, 154, "flow", "Ticket", "sent", selected=True),
    ])
    bar = row([circle("status/danger", 10), circle("status/warn", 10), circle("status/ok", 10), spacer(),
               text("app.axtrelia.example / Cooling loop", "caption", "text/muted", mono=True), spacer(),
               badge("Staging", "warn")], name="Window bar", w=1100, h=44, gap=8, pad=[0, 16, 0, 16],
              fill="bg/subtle")
    body = col([
        row([stat("Devices online", "5 of 6", "EM-07 is silent", "warn", [6, 6, 6, 6, 5, 5, 5]),
             stat("Open alerts", "2", "1 critical", "danger", [0, 0, 1, 0, 1, 2, 2]),
             stat("Runs today", "41", "1 failed overnight", "ok", [4, 6, 5, 9, 8, 11, 12])], gap=14),
        row([card("Temperature", [card_head("Chiller supply temperature", 648, badge("Above limit", "danger")),
                                  area_chart(648, 268, HOT, 68, 92, limit=80, ticks=(70, 75, 80, 85, 90),
                                             x_labels=("-60 min", "-30 min", "now"))], w=680, gap=10, pad=16),
             card("Live flow", [text("Live flow", "subtitle", weight="semibold"), flow], w=378, gap=10, pad=8)],
            gap=14, cross="min"),
    ], name="Window body", w=1100, gap=14, pad=14, fill="bg/app")
    return col([bar, body], name="Product window", w=1100, fill="bg/surface", radius=18, clip=True,
               effects=shadow(30, 70, "66"))


def landing():
    nav = row([wordmark(size=32), row([text(label, "body", "text/muted", "medium")
                                       for label in ("Product", "How it works", "Security", "Documentation")],
                                      gap=32, pad=[0, 0, 0, 40]),
               spacer(), button("Sign in", "ghost", link="signin"), button("Get started", "primary", link="onboarding")],
              name="Site header", w=W, h=80, gap=12, pad=[0, EDGE, 0, EDGE], fill="bg/surface")

    hero = col([
        row([circle("nav/accent", 7), text("Early access · read-only on every device", "label", "nav/text", "medium")],
            gap=8, pad=[7, 14, 7, 14], fill="nav/active", radius=PILL),
        text("When the plant speaks,\nyour systems should answer.", "display", "nav/text-strong", "bold", w=900,
             align="center", px=60, letterSpacing="-2.5%", lineHeight="108%"),
        text("Axtrelia connects industrial devices to the tools your team already uses. Draw the decision once, "
             "and every alert, ticket and message follows, with a record of each step.", "subtitle", "nav/text",
             w=640, align="center", px=18, lineHeight="160%"),
        row([button("Get started", "secondary", "onboarding", big=True),
             button("See the product", "nav", "dashboard", "arrow", big=True)], gap=12),
        frame("Gap", direction="horizontal", w=10, h=20),
        preview_window(),
    ], name="Hero", w=W, gap=24, pad=[80, EDGE - 0, 72, EDGE], fill="nav/bg", cross="center")

    def protocol(ic, name, status, tone):
        return col([tile(ic, 48), text(name, "body", weight="semibold"), badge(status, tone, dot=False)],
                   name=f"Protocol/{name}", w=175, gap=10, pad=20, cross="center", fill="bg/surface",
                   stroke="border/default", radius=CARD)

    works = section("Connects to", [
        text("Speaks to the floor and to the office", "subtitle", "text/muted", "semibold"),
        row([protocol("globe", "REST API", "Available", "ok"), protocol("device", "Modbus TCP", "Next", "info"),
             protocol("db", "PostgreSQL", "Planned", "warn"), protocol("send", "Telegram", "Planned", "warn"),
             protocol("log", "Email", "Planned", "warn"), protocol("plug", "Webhook", "Planned", "warn")], gap=18),
    ], pad_y=56, gap=24)

    def step(number, ic, title, body, visual):
        return card(f"Step/{number}", [
            row([tile(ic, 44), spacer(), text(number, "title", "border/control", "bold", mono=True)], w=324),
            text(title, "subtitle", weight="bold", px=20),
            text(body, "body", "text/muted", w=324, lineHeight="155%"),
            col([visual], name="Visual", w=324, h=132, pad=14, fill="bg/subtle", radius=12, main="center"),
        ], w=368, pad=22, gap=14, lift=True)

    how = section("How it works", [
        title_block("How it works", "From a sensor to the right person",
                    "Three things to set up. After that the platform watches, decides and tells."),
        row([
            step("01", "plug", "Connect", "Pick a connector and fill in the form it describes. Test it before you save.",
                 col([row([text("Chiller PLC", "label", weight="semibold"), spacer(), badge("Healthy", "ok")], w=296),
                      beats("111111111111"), text("10.20.0.15:502 · 14 ms", "caption", "text/muted", mono=True)],
                     gap=10)),
            step("02", "branch", "Decide", "Draw the rule as steps and branches. Try it on sample data first.",
                 canvas("Mini flow", 296, 100, [
                     edge(96, 50, 140, 22, "accent/default"), edge(96, 50, 140, 78),
                     row([text("> 80 °C ?", "label", weight="semibold")], name="If", w=96, h=40, main="center",
                         fill="bg/surface", stroke="accent/default", radius=10, x=0, y=30),
                     row([text("Ticket", "label", "text/on-accent", "semibold")], name="Yes", w=110, h=34,
                         main="center", fill="accent/default", radius=10, x=140, y=5),
                     row([text("Do nothing", "label", "text/muted")], name="No", w=110, h=34, main="center",
                         fill="bg/surface", stroke="border/default", radius=10, x=140, y=61),
                 ])),
            step("03", "send", "Act", "Open the ticket, message the on-call group, and keep the receipt.",
                 bubble(["High temperature, chiller 2", "85.3 °C for 60 s. Ticket CRM-1042."], 296)),
        ], gap=18, cross="min"),
    ])

    def point(value):
        return row([tile("check", 24), text(value, "body", w=380)], gap=12)

    def feature(name, eyebrow, title, body, points, visual, flip=False, fill=None):
        words = col([title_block(eyebrow, title, body, align="left", w=430),
                     col([point(p) for p in points], gap=12)], w=430, gap=24)
        parts = [visual, words] if flip else [words, visual]
        return col([row(parts, gap=70, cross="center")], name=name, w=W, pad=[72, EDGE, 72, EDGE], fill=fill)

    chart_card = card("Device preview", [
        card_head("TT-201 · supply temperature", 596, text("85.3 °C", "title", "status/danger", "bold", mono=True)),
        area_chart(596, 270, HOT, 68, 92, limit=80, ticks=(70, 80, 90), x_labels=("-60 min", "-30 min", "now")),
    ], w=640, pad=22, lift=True)

    flow_card = card("Workflow preview", [canvas("Canvas", 638, 300, [
        dot_grid(638, 300),
        edge(188, 150, 232, 150, "accent/default"), edge(400, 150, 444, 74, "accent/default"),
        edge(400, 150, 444, 226),
        flow_node(20, 118, 168, "temp", "Read TT-201", "every 5 s"),
        flow_node(232, 118, 168, "branch", "Above 80?", "for 60 s", selected=True),
        flow_node(444, 42, 176, "ticket", "Open ticket", "CRM"),
        flow_node(444, 194, 176, "check", "End quietly", "nothing sent"),
        text("yes", "caption", "accent/default", "bold", x=402, y=88),
        text("no", "caption", "text/muted", "bold", x=406, y=196),
    ])], w=640, pad=0, lift=True)

    def run_row(label, start, length, tone, took):
        return row([col([text(label, "label", weight="medium")], w=150),
                    canvas("Track", 330, 14, [rect("Track", 330, 4, "bg/subtle", 2, x=0, y=5),
                                              rect("Span", length, 14, f"status/{tone}", 4, x=start, y=0)]),
                    text(took, "caption", "text/muted", mono=True)], name="Run row", w=596, h=40, gap=16)

    run_card = card("Run preview", [
        card_head("run_0041", 596, badge("Succeeded", "ok")),
        run_row("Read TT-201", 0, 6, "ok", "14 ms"), run_row("Scale to °C", 4, 4, "ok", "1 ms"),
        run_row("Above 80?", 7, 4, "ok", "1 ms"), run_row("Open ticket · 1st", 10, 24, "danger", "503"),
        run_row("Open ticket · 2nd", 260, 30, "ok", "201"), run_row("Tell maintenance", 292, 30, "ok", "230 ms"),
    ], w=640, pad=22, gap=6, lift=True)

    features = [
        feature("Feature/See", "See", "A reading with its history, not a green dot",
                "Every point keeps its trend and its limit, so you can tell a spike from a slow climb.",
                ["Limits drawn where they matter", "Alerts keep the reading that raised them",
                 "Devices that stop answering are named"], chart_card, fill="bg/surface"),
        feature("Feature/Build", "Build", "Workflows anyone on the team can read",
                "Branches are branches. What runs in production is a version that someone approved.",
                ["Draft, test, approve, deploy", "Roll back to the previous version",
                 "Writing to equipment stays switched off"], flow_card, flip=True),
        feature("Feature/Trace", "Trace", "When something fails, you see where",
                "Each run records what went in, what came out, how long it took and every retry.",
                ["Retries without duplicate tickets", "Secrets blanked from the record",
                 "Search by run, device or workflow"], run_card, fill="bg/surface"),
    ]

    def guard(ic, title, body):
        return col([tile(ic, 44, "nav/accent", "nav/active"), text(title, "subtitle", "nav/text-strong", "bold"),
                    text(body, "body", "nav/text", w=222, lineHeight="155%")], name=f"Guard/{title}", w=270,
                   gap=14, pad=24, stroke="nav/active", radius=CARD)

    security = section("Security", [
        title_block("Security", "Careful by default, because it is a plant",
                    "The rules that cannot be switched off are the ones that protect equipment and tenants.",
                    dark=True),
        row([guard("lock", "Read-only devices", "The platform refuses writes to industrial equipment."),
             guard("shield", "Isolated tenants", "The database enforces it on every row, below the application."),
             guard("plug", "Sealed secrets", "Credentials are encrypted on save and never shown again."),
             guard("log", "Audited actions", "Sensitive actions and refusals go to an append-only log.")],
            gap=20, cross="min"),
    ], fill="nav/bg")

    def persona(ic, who, wants, sees):
        return card(f"Persona/{who}", [tile(ic, 44), text(who, "subtitle", weight="bold", px=19),
                                       text(wants, "body", "text/muted", w=320, lineHeight="155%"), divider(320),
                                       text(sees, "label", "accent/default", "semibold")], w=368, pad=24, gap=14)

    people = section("For your team", [
        title_block("For your team", "Each person opens what they need", "One platform, different first screens."),
        row([persona("bell", "Facility operator", "Knows what is wrong now and acknowledges it in one click.",
                     "Dashboard · Alerts · Devices"),
             persona("flow", "Integration developer", "Builds connections and workflows, and tests before anything runs.",
                     "Connections · Workflows · Runs"),
             persona("shield", "Security administrator", "Sees who can do what, and who did it.",
                     "Members · Audit log · Settings")], gap=18, cross="min"),
    ])

    cta = section("Call to action", [col([
        text("Start with one device and one rule", "title", "text/on-accent", "bold", px=34),
        text("Create an organization, connect a system and test it in a few minutes.", "subtitle", "text/on-accent"),
        row([button("Get started", "secondary", "onboarding", big=True),
             button("Read the documentation", "secondary", big=True)], gap=12),
    ], name="Banner", w=WIDE, gap=16, pad=56, fill="accent/default", radius=24, cross="center")], pad_y=72)

    def column(title, items):
        return col([text(title, "label", weight="bold"), *[text(i, "label", "text/muted") for i in items]], w=180,
                   gap=12)

    footer = row([col([wordmark(), text("Industrial integration and orchestration.\nEarly development: names and "
                                        "contracts are provisional.", "label", "text/muted", w=320,
                                        lineHeight="160%")], gap=14), spacer(),
                  column("Product", ["Devices", "Workflows", "Alerts", "Connections"]),
                  column("Resources", ["Documentation", "API reference", "Changelog", "Source code"]),
                  column("Trust", ["Security", "Audit and access", "Responsible use"])],
                 name="Site footer", w=W, gap=24, pad=[56, EDGE, 72, EDGE], fill="bg/surface", cross="min")

    page = col([nav, hero, works, how, *features, security, people, cta, footer], name="01 Landing", w=W,
               fill="bg/app")
    page["height"] = 4700
    page["props"]["sizingV"] = "hug"
    return page


def signin():
    art = canvas("Art", 480, 300, [
        edge(160, 60, 250, 150, "nav/accent", 2.5), edge(160, 240, 250, 150, "nav/accent", 2.5),
        flow_node(0, 28, 160, "temp", "TT-201", "85.3 °C"), flow_node(0, 208, 160, "gauge", "PT-202", "3.2 bar"),
        flow_node(250, 118, 180, "flow", "High temperature", "decides", selected=True),
    ])
    left = col([wordmark("nav/text-strong", link="landing"),
                col([art, text("Plant and office,\non one page.", "title", "nav/text-strong", "bold", px=40,
                               lineHeight="115%", letterSpacing="-2%"),
                     text("See what is connected, what it is doing and who changed it.", "subtitle", "nav/text")],
                    gap=18),
                text("Sample data shown. Early development.", "caption", "nav/text")],
               name="Brand panel", w=640, h=H, pad=56, fill="nav/bg", main="spaceBetween")
    form = col([
        text("Welcome back", "title", weight="bold", px=32),
        text("Sign in with your organization's account.", "subtitle", "text/muted"),
        frame("Gap", direction="horizontal", w=10, h=8),
        field("Work email", "ada@demo-industries.example", 400, hint="We use it to find your identity provider."),
        button("Continue", "primary", "idp", big=True, w=400),
        row([divider(178), text("or", "caption", "text/muted"), divider(178)], gap=12),
        button("Continue with single sign-on", "secondary", "idp", "lock", big=True, w=400),
        row([icon("shield", 16, "status/ok"),
             text("Axtrelia never sees your password. Your identity provider asks for it.", "caption",
                  "text/muted", w=350)], gap=10, pad=12, w=400, fill="bg/subtle", radius=CONTROL),
        row([text("New here?", "label", "text/muted"), more("Create an organization", "onboarding")], gap=8),
    ], name="Form", gap=18)
    right = col([form], name="Form side", w=W - 640, h=H, main="center", cross="center", fill="bg/surface")
    return frame("02 Sign in", [left, right], direction="horizontal", w=W, h=H)


def idp():
    address = row([icon("lock", 15, "status/ok"),
                   text("https://id.demo-industries.example/realms/plant/login", "label", "text/muted", mono=True)],
                  name="Address bar", w=W, h=48, gap=10, pad=[0, 24, 0, 24], fill="bg/subtle")
    box = card("Sign-in card", [
        row([avatar("DI", 44, "nav/bg", "nav/accent"),
             col([text("Demo Industries", "subtitle", weight="bold"),
                  text("Identity provider", "caption", "text/muted")], gap=2)], gap=12),
        field("Username or email", "ada@demo-industries.example", 360, ic="users"),
        field("Password", "••••••••••••", 360, ic="lock"),
        row([row([rect("Box", 16, 16, "accent/default", 4), text("Remember this device", "label")], gap=8), spacer(),
             text("Forgot password?", "label", "accent/default", "semibold")], w=360),
        button("Sign in", "primary", "dashboard", big=True, w=360),
        text("Protected by your organization. You may be asked for a second factor.", "caption", "text/muted", w=360,
             align="center"),
    ], w=424, pad=32, gap=18, lift=True)
    body = col([box, text("This page belongs to your identity provider, not to Axtrelia.", "label", "text/muted")],
               w=W, h=H - 48, gap=18, main="center", cross="center")
    return frame("03 Identity provider", [address, body], w=W, h=H, fill="bg/app")


def onboarding():
    def step(n, title, sub, state):
        done = state == "on"
        return row([row([text(n, "label", "text/on-accent" if done else "text/muted", "bold")], w=32, h=32,
                        main="center", fill="accent/default" if done else "bg/subtle", radius=PILL),
                    col([text(title, "label", weight="semibold"), text(sub, "caption", "text/muted")], gap=1)],
                   gap=12)

    header = row([wordmark(link="landing"), spacer(), text("Signed in as ada@demo-industries.example", "label",
                                                           "text/muted"), button("Sign out", "ghost", "signin")],
                 name="Header", w=W, h=72, gap=16, pad=[0, 40, 0, 40], fill="bg/surface", stroke="border/default")
    steps = col([step("1", "Organization", "Who this is for", "on"), step("2", "Workspace and project", "A site, then a system", ""),
                 step("3", "First connection", "Something to watch", "")], name="Steps", w=240, gap=28)
    form = card("Organization form", [
        text("Name your organization", "title", weight="bold"),
        text("Everything you connect belongs to it. No one outside it can see it.", "body", "text/muted"),
        field("Organization name", "Demo Industries", 520, ic="building"),
        field("First workspace", "Plant North", 520, hint="Usually a site, a building or a team."),
        field("First project", "Cooling loop", 520, hint="One system or line you want to watch."),
        field("Time zone", "Asia/Jakarta (UTC+7)", 520, select=True),
        row([spacer(), button("Create organization", "primary", "connections", "arrow", big=True)], w=520),
    ], w=584, pad=32, gap=18, lift=True)
    tip = card("What happens next", [
        text("What happens next", "subtitle", weight="bold"),
        *[row([icon("check", 16, "status/ok"), text(t, "label", w=220)], gap=10, cross="min")
          for t in ("You become the organization owner", "The project gets a staging and a production environment",
                    "You can invite people and give them roles")],
    ], w=300, fill="bg/subtle")
    return frame("04 Create organization", [header, row([steps, form, tip], gap=40, pad=[56, 40, 40, 80],
                                                        cross="min")], w=W, h=H, fill="bg/app")


# ================================================================ monitor

def stat(label, value, note, tone, values, link=None, w=272):
    color = "accent/default" if tone == "ok" else f"status/{tone}"
    return card(f"Stat/{label}", [
        text(label, "label", "text/muted", "medium"),
        row([text(value, "title", weight="bold", px=30), spacer(), spark(96, 38, values, color)], w=w - 36),
        row([circle(f"status/{tone}", 7), text(note, "caption", f"status/{tone}", "semibold")], gap=6),
    ], w=w, pad=18, gap=8, link=link)


def alert_item(title, meta, tone, state, w, link="alerts", selected=False):
    return row([rect("Severity", 4, 44, f"status/{tone}", 2),
                col([text(title, "label", weight="semibold"), text(meta, "caption", "text/muted")], gap=3), spacer(),
                badge(state, tone)], name="Alert", w=w, h=60, gap=12, pad=[0, 10, 0, 6],
               fill="accent/subtle" if selected else None, radius=CONTROL, link=link)


def topology(w=700, link="devices"):
    k = w / 704
    return canvas("Data flow", w, 250, [
        dot_grid(w, 250),
        edge(172 * k, 45, 262 * k, 122, "status/danger", 2.5), edge(172 * k, 125, 262 * k, 125, "accent/default"),
        edge(172 * k, 205, 262 * k, 128, "status/warn", 2, [4, 6]),
        edge(440 * k, 125, 530 * k, 70, "accent/default", 2.5), edge(440 * k, 125, 530 * k, 180, "accent/default"),
        flow_node(0, 13, 172 * k, "temp", "TT-201", "85.3 °C · above", tone="danger", link="device"),
        flow_node(0, 93, 172 * k, "gauge", "PT-202", "3.2 bar", link=link),
        flow_node(0, 173, 172 * k, "device", "EM-07", "no answer", tone="warn", link=link),
        flow_node(262 * k, 93, 178 * k, "flow", "High temperature", "ran 14:07", selected=True, link="designer"),
        flow_node(530 * k, 38, 174 * k, "ticket", "Service desk", "CRM-1042", link="connections"),
        flow_node(530 * k, 148, 174 * k, "send", "On-call group", "delivered", link="notifications"),
    ])


def run_line(run_id, what, when, took, tone, state, w):
    return row([tile("runs", 34), col([text(what, "label", weight="semibold"),
                                       text(f"{run_id} · {when}", "caption", "text/muted", mono=True)], gap=2),
                spacer(), text(took, "caption", "text/muted", mono=True), badge(state, tone)],
               name="Run", w=w, h=52, gap=12, link="rundetail")


def dashboard(name="05 Dashboard"):
    temperature = card("Temperature", [
        card_head("Chiller supply temperature", 700, row([chip("1 h", True), chip("24 h"), chip("7 d")], gap=6),
                  "TT-201 · limit 80 °C"),
        area_chart(700, 280, HOT, 68, 92, limit=80, ticks=(70, 75, 80, 85, 90),
                   x_labels=("13:10", "13:25", "13:40", "13:55", "14:10")),
    ], w=740, h=372, link="device")
    alerts = card("Active alerts", [
        card_head("Active alerts", 340, more("All alerts", "alerts")),
        alert_item("Supply temperature high", "TT-201 · 14:07 · 85.3 °C", "danger", "Critical", 340),
        alert_item("Meter gateway unreachable", "EM-07 · 13:40 · 3 polls", "warn", "Warning", 340),
        divider(340),
        text("Resolved today", "label", weight="semibold"),
        row([text("Pump vibration high", "label", "text/muted"), spacer(), badge("Resolved", "ok")], w=340),
        row([text("Door left open", "label", "text/muted"), spacer(), badge("Resolved", "ok")], w=340),
        row([text("Loop pressure low", "label", "text/muted"), spacer(), badge("Resolved", "ok")], w=340),
    ], w=380, h=372)
    live = card("Live flow", [card_head("What is flowing now", 700, more("Devices", "devices")), topology()], w=740, h=324)
    runs = card("Recent runs", [
        card_head("Recent runs", 340, more("All runs", "runs")),
        run_line("run_0041", "High temperature", "14:07", "2.6 s", "ok", "Done", 340),
        run_line("run_0040", "High temperature", "12:30", "2.4 s", "ok", "Done", 340),
        run_line("run_0039", "Daily energy report", "06:00", "8.1 s", "ok", "Done", 340),
        run_line("run_0038", "High temperature", "02:14", "31 s", "danger", "Failed", 340),
    ], w=380, h=324, gap=8)
    volume = card("Run volume", [card_head("Runs per hour, last 24 hours", 700, legend()),
                                 bars(700, 96, PER_HOUR, FAILED)], w=740, h=188, link="runs")
    health = card("Connection health", [
        card_head("Connection health", 340, more("Manage", "connections")),
        *[row([text(n, "label", weight="medium"), spacer(), beats(p, 18)], w=340)
          for n, p in (("Chiller PLC", "111111111111"), ("Service desk CRM", "111111011111"),
                       ("Meter gateway", "111111110000"))],
    ], w=380, h=188, gap=14)
    return app(name, "Dashboard", CRUMB + ["Dashboard"], [
        heading("Good afternoon, Ada", "Cooling loop is running. One reading needs you.",
                [button("Last 24 hours", "secondary", ic="chevron"),
                 button("New workflow", "primary", "designer", "plus")]),
        row([stat("Devices online", "5 of 6", "EM-07 is silent", "warn", [6, 6, 6, 6, 6, 5, 5, 5], "devices"),
             stat("Open alerts", "2", "1 critical", "danger", [0, 0, 0, 1, 0, 1, 1, 2], "alerts"),
             stat("Runs today", "41", "1 failed overnight", "ok", [4, 6, 5, 9, 8, 11, 12, 14], "runs"),
             stat("Median run time", "2.6 s", "0.3 s faster", "ok", [31, 30, 32, 29, 28, 27, 26, 26], "runs")],
            gap=16),
        row([temperature, alerts], gap=16, cross="min"),
        row([live, runs], gap=16, cross="min"),
        row([volume, health], gap=16, cross="min"),
    ], h=1260)


def devices():
    def device(tag, name, value, unit, via, tone, state, values, link="device", silent_after=None):
        color = "accent/default" if tone == "ok" else f"status/{tone}"
        return card(f"Device/{tag}", [
            row([tile("temp" if unit == "°C" else "gauge" if unit == "bar" else "device", 38, color,
                      "accent/subtle" if tone == "ok" else f"status/{tone}-subtle"),
                 col([text(tag, "body", weight="bold", mono=True), text(name, "caption", "text/muted")], gap=2),
                 spacer(), badge(state, tone)], w=326, gap=10),
            row([text(value, "title", "text/primary" if tone == "ok" else f"status/{tone}", "bold", px=34, mono=True),
                 text(unit, "label", "text/muted")], gap=6, cross="max"),
            spark(326, 54, values, color, silent_after=silent_after),
            divider(326),
            row([text(via, "caption", "text/muted", mono=True), spacer(), text("every 5 s", "caption", "text/muted")],
                w=326),
        ], w=368, pad=20, gap=12, link=link)

    return app("06 Devices", "Devices", CRUMB + ["Devices"], [
        heading("Devices", "6 devices across 2 gateways. Read-only.",
                [button("Import register map", "secondary"), button("Add device", "primary", "newconnection", "plus")]),
        row([chip("All 6", True), chip("Needs attention 2"), chip("Chiller plant 4"), chip("Utilities 2"), spacer(),
             row([icon("search", 16), text("Find by tag or name", "label", "text/muted")], name="Find", w=260, h=36,
                 gap=8, pad=[0, 12, 0, 12], fill="bg/surface", stroke="border/control", radius=CONTROL)],
            w=CONTENT, gap=8),
        row([device("TT-201", "Supply temperature", "85.3", "°C", "Chiller PLC · 40001", "danger", "Above limit",
                    HOT),
             device("TT-202", "Return temperature", "90.5", "°C", "Chiller PLC · 40002", "warn", "Rising",
                    series(84, 1.4, 48, 32, 90)),
             device("PT-202", "Loop pressure", "3.21", "bar", "Chiller PLC · 40004", "ok", "Normal", CALM)],
            gap=16, cross="min"),
        row([device("FT-204", "Flow rate", "41.8", "m³/h", "Chiller PLC · 40006", "ok", "Normal",
                    series(42, 2.4)),
             device("EM-07", "Energy meter", "--", "kW", "Meter gateway · unit 7", "warn", "Silent",
                    series(210, 14), silent_after=30),
             device("P-101", "Pump vibration", "2.4", "mm/s", "Chiller PLC · 40010", "ok", "Normal",
                    series(2.4, 0.6))],
            gap=16, cross="min"),
    ], h=940)


def device():
    facts = card("About", [
        text("About this device", "subtitle", weight="semibold"),
        *[row([text(k, "label", "text/muted"), spacer(), text(v, "label", weight="medium", mono=m)], w=300)
          for k, v, m in (("Connection", "Chiller PLC", False), ("Protocol", "Modbus TCP", False),
                          ("Address", "10.20.0.15:502", True), ("Unit id", "1", True), ("Poll every", "5 s", True),
                          ("Last answer", "2 s ago", False), ("Asset", "Chiller 2", False))],
        divider(300),
        text("Used by", "label", weight="semibold"),
        row([tile("flow", 34), col([text("High temperature ticket", "label", weight="semibold"),
                                    text("v3 · above 80 °C for 60 s", "caption", "text/muted")], gap=2)], gap=10,
            link="designer"),
        row([tile("bell", 34), col([text("Alert rule: temperature high", "label", weight="semibold"),
                                    text("One alert until resolved", "caption", "text/muted")], gap=2)], gap=10,
            link="alerts"),
    ], w=340, gap=12)
    big = card("History", [
        row([text("85.3", "title", "status/danger", "bold", px=52, mono=True), text("°C", "subtitle", "text/muted"),
             badge("Above limit for 3 min", "danger"), spacer(),
             row([chip("1 h", True), chip("24 h"), chip("7 d"), chip("30 d")], gap=6)], w=740, gap=12),
        area_chart(740, 320, HOT, 68, 92, limit=80, ticks=(70, 75, 80, 85, 90),
                   x_labels=("13:10", "13:25", "13:40", "13:55", "14:10")),
        row([col([text(k, "caption", "text/muted"), text(v, "subtitle", weight="bold", mono=True)], gap=2)
             for k, v in (("Lowest", "73.6 °C"), ("Highest", "85.6 °C"), ("Average", "76.9 °C"),
                          ("Time above limit", "3 min 10 s"))], gap=56),
    ], w=780, gap=16)
    registers = table("Registers", [("Address", 100), ("Point", 250), ("Type", 130), ("Raw", 90), ("Value", 110)], [
        [text("40001", "label", mono=True), "Supply temperature", "int16, ÷10", text("853", "label", mono=True),
         text("85.3 °C", "label", "status/danger", "bold", mono=True)],
        [text("40002", "label", mono=True), "Return temperature", "int16, ÷10", text("905", "label", mono=True),
         text("90.5 °C", "label", mono=True)],
        [text("40003", "label", mono=True), "Compressor state", "uint16", text("1", "label", mono=True), "Running"],
    ], 780, row_h=48)
    return app("07 Device", "Devices", CRUMB + ["Devices", "TT-201"], [
        heading("TT-201 · Supply temperature", "Chiller 2 · Chiller PLC · read-only",
                [badge("Online", "ok"), button("Edit limits", "secondary"),
                 button("Create workflow", "primary", "designer", "plus")]),
        row([chip("Overview", True), chip("Registers"), chip("Alerts"), chip("Settings")], gap=8),
        row([col([big, registers], gap=16), facts], gap=16, cross="min"),
    ], h=1040)


def alerts():
    listing = card("Alert list", [
        row([chip("Open 2", True), chip("Acknowledged 0"), chip("Resolved 12")], gap=6),
        alert_item("Supply temperature high", "TT-201 · today 14:07", "danger", "Critical", 388, selected=True),
        alert_item("Meter gateway unreachable", "EM-07 · today 13:40", "warn", "Warning", 388),
        divider(388),
        text("Earlier", "label", weight="semibold"),
        alert_item("Pump vibration high", "P-101 · yesterday 16:40", "ok", "Resolved", 388),
        alert_item("Door left open", "DR-3 · yesterday 09:12", "ok", "Resolved", 388),
    ], w=420, pad=16, gap=10)

    def event(ic, title, meta):
        return row([tile(ic, 30), col([text(title, "label", weight="medium"), text(meta, "caption", "text/muted")],
                                      gap=1)], gap=12)

    detail = card("Alert detail", [
        row([col([text("Supply temperature high", "title", weight="bold"),
                  text("TT-201 · Chiller 2 · raised 14:07:00", "label", "text/muted")], gap=4), spacer(),
             badge("Critical", "danger")], w=660),
        area_chart(660, 220, HOT, 68, 92, limit=80, ticks=(70, 80, 90), x_labels=("13:40", "13:55", "raised 14:07")),
        row([button("Acknowledge", "primary", ic="check"), button("Resolve"), button("Open run", "secondary",
                                                                                    "rundetail"),
             button("Mute for 1 hour", "ghost")], gap=10),
        divider(660),
        text("Timeline", "subtitle", weight="semibold"),
        event("bell", "Alert raised", "14:07:00 · above 80 °C for 60 s"),
        event("ticket", "Ticket CRM-1042 opened", "14:07:02 · by High temperature ticket, run_0041"),
        event("send", "On-call group messaged", "14:07:03 · delivered to Telegram"),
    ], w=700, pad=20, gap=14)
    return app("08 Alerts", "Alerts", CRUMB + ["Alerts"], [
        heading("Alerts", "Acknowledge to say you have it. Resolve when it is fixed.",
                [button("Alert rules", "secondary", ic="gear")]),
        row([listing, detail], gap=16, cross="min"),
    ], h=960)


# ================================================================ build

def workflows():
    def mini(spots, links):
        nodes = [edge(spots[a][0] + 36, spots[a][1] + 10, spots[b][0], spots[b][1] + 10, "accent/default")
                 for a, b in links]
        nodes += [row([], name="N", w=36, h=20, fill="bg/surface", stroke="accent/default", radius=6, x=x, y=y)
                  for x, y in spots]
        return canvas("Shape", 304, 64, nodes)

    ticket = mini([(0, 22), (92, 22), (184, 4), (184, 40), (268, 4)], [(0, 1), (1, 2), (1, 3), (2, 4)])
    report = mini([(0, 22), (89, 22), (178, 22), (268, 22)], [(0, 1), (1, 2), (2, 3)])
    watch = mini([(0, 22), (134, 22), (268, 4), (268, 40)], [(0, 1), (1, 2), (1, 3)])

    def workflow(title, about, tone, state, last, success, shape, pattern):
        history = beats(pattern, 16) if pattern else row(
            [text("Deploy it to start a history", "caption", "text/muted")], h=16)
        return card(f"Workflow/{title}", [
            row([tile("flow", 38), text(title, "body", weight="bold"), spacer(), badge(state, tone)], w=326, gap=10),
            text(about, "label", "text/muted", w=326),
            col([shape], name="Preview", w=326, h=96, main="center", cross="center", fill="bg/subtle", radius=10),
            row([col([text("Last run", "caption", "text/muted"), text(last, "label", weight="semibold")], gap=2),
                 spacer(), col([text("Success, 30 runs", "caption", "text/muted"),
                                text(success, "label", weight="semibold")], gap=2)], w=326),
            history,
        ], w=368, pad=20, gap=14, link="designer")

    new = col([tile("plus", 52), text("New workflow", "subtitle", weight="bold"),
               text("Start empty or from a template", "label", "text/muted")], name="New", w=368, h=296, gap=12,
              main="center", cross="center", stroke="border/control", radius=CARD, dashes=[6, 6], link="designer")
    return app("09 Workflows", "Workflows", CRUMB + ["Workflows"], [
        heading("Workflows", "What happens when the plant says something",
                [button("Import"), button("New workflow", "primary", "designer", "plus")]),
        row([chip("All 3", True), chip("Deployed 2"), chip("Draft 1")], gap=8),
        row([workflow("High temperature ticket", "Above 80 °C for 60 s: ticket and message.", "ok", "v3 live",
                      "14:07 today", "29 of 30", ticket, "1" * 20 + "0" + "1" * 9),
             workflow("Daily energy report", "06:00 every day: total use by meter.", "ok", "v1 live",
                      "06:00 today", "30 of 30", report, "1" * 30),
             workflow("Pump vibration watch", "Above 4 mm/s: create an inspection task.", "warn", "Draft",
                      "never", "no runs", watch, "")], gap=16, cross="min"),
        row([new], gap=16),
    ], h=1000)


def designer():
    def palette_item(ic, name):
        return row([tile(ic, 30), text(name, "label", weight="medium")], name=f"Step/{name}", w=168, h=44, gap=10,
                   pad=[0, 8, 0, 8], fill="bg/surface", stroke="border/default", radius=10)

    palette = card("Steps", [
        row([icon("search", 15), text("Find a step", "label", "text/muted")], w=168, h=34, gap=8, pad=[0, 10, 0, 10],
            fill="bg/subtle", radius=CONTROL),
        text("TRIGGERS", "caption", "text/muted", "bold"),
        palette_item("temp", "Device value"), palette_item("globe", "Webhook"),
        text("LOGIC", "caption", "text/muted", "bold"),
        palette_item("branch", "Condition"), palette_item("wave", "Transform"),
        text("ACTIONS", "caption", "text/muted", "bold"),
        palette_item("globe", "HTTP request"), palette_item("send", "Notify"), palette_item("db", "Database"),
    ], w=196, h=660, pad=14, gap=10)

    cw, ch = 648, 660
    minimap = canvas("Minimap", 140, 86, [
        *[rect("M", 24, 10, "border/control", 3, x=x, y=y)
          for x, y in ((14, 14), (58, 14), (58, 38), (32, 62), (90, 62))],
    ], fill="bg/surface", stroke="border/default", radius=10, x=cw - 156, y=ch - 102)
    board = canvas("Canvas", cw, ch, [
        dot_grid(cw, ch),
        edge(324, 100, 324, 140, "accent/default"), edge(324, 204, 324, 244, "accent/default"),
        path("Yes", "M324 308C324 340 196 340 196 372", stroke="accent/default", width=2),
        path("No", "M324 308C324 340 496 340 496 372", stroke="border/control", width=2),
        edge(196, 436, 196, 476, "accent/default"),
        flow_node(212, 36, 224, "temp", "Read TT-201", "every 5 s"),
        flow_node(212, 140, 224, "wave", "Scale to °C", "raw ÷ 10"),
        flow_node(212, 244, 224, "branch", "Above 80 °C?", "for 60 s", selected=True),
        flow_node(84, 372, 224, "ticket", "Open service ticket", "Service desk CRM"),
        flow_node(384, 372, 224, "check", "End quietly", "nothing is sent"),
        flow_node(84, 476, 224, "send", "Tell maintenance", "Telegram on-call"),
        row([text("yes", "caption", "text/on-accent", "bold")], w=36, h=20, main="center", fill="accent/default",
            radius=PILL, x=216, y=332),
        row([text("no", "caption", "text/muted", "bold")], w=32, h=20, main="center", fill="bg/surface",
            stroke="border/control", radius=PILL, x=446, y=332),
        row([button("−", "ghost"), text("100%", "label", mono=True), button("+", "ghost")], name="Zoom", gap=4,
            pad=4, fill="bg/surface", stroke="border/default", radius=10, x=16, y=ch - 56),
        minimap,
    ], fill="bg/surface", stroke="border/default", radius=CARD)

    inspector = card("Inspector", [
        row([tile("branch", 36), col([text("Condition", "subtitle", weight="bold"),
                                      text("Above 80 °C?", "caption", "text/muted")], gap=2)], gap=10),
        row([chip("Settings", True), chip("Test"), chip("Notes")], gap=4),
        field("Value", "temperature", 236, mono=True, select=True),
        field("Operator", "is greater than", 236, select=True),
        field("Threshold", "80", 236, mono=True),
        field("For at least", "60 seconds", 236, hint="Ignores a single noisy reading."),
        divider(236),
        text("Last test", "label", weight="semibold"),
        code(['{ "temperature": 84.2,', '  "result": true }'], 236),
    ], w=268, h=660, pad=16, gap=12)
    return app("10 Workflow designer", "Workflows", CRUMB + ["Workflows", "High temperature ticket"], [
        heading("High temperature ticket", "Draft v4 · v3 is deployed to staging",
                [badge("Unsaved changes", "warn"), button("Test run", "secondary", "rundetail"), button("Save draft"),
                 button("Deploy", "primary", "deployments", "rocket")]),
        row([palette, board, inspector], gap=12, cross="min"),
    ])


# ================================================================ operate

def runs():
    def duration(length, tone):
        return canvas("Duration", 150, 10, [rect("Track", 150, 6, "bg/subtle", 3, x=0, y=2),
                                            rect("Span", length, 6, f"status/{tone}", 3, x=0, y=2)])

    def line(run_id, name, trigger, started, took, length, tone, state):
        return [text(run_id, "label", "accent/default", "semibold", mono=True), name, trigger,
                text(started, "label", mono=True), duration(length, tone), text(took, "label", mono=True),
                badge(state, tone)]

    listing = table("Runs", [("Run", 100), ("Workflow", 210), ("Trigger", 150), ("Started", 100), ("Duration", 160),
                             ("", 60), ("Result", 130)], [
        line("run_0041", "High temperature ticket", "TT-201 = 85.3", "14:07:00", "2.6 s", 26, "ok", "Succeeded"),
        line("run_0040", "High temperature ticket", "TT-201 = 81.3", "12:30:00", "2.4 s", 24, "ok", "Succeeded"),
        line("run_0039", "Daily energy report", "Schedule", "06:00:00", "8.1 s", 68, "ok", "Succeeded"),
        line("run_0038", "High temperature ticket", "TT-201 = 80.6", "02:14:12", "31 s", 150, "danger", "Failed"),
        line("run_0037", "High temperature ticket", "TT-201 = 82.0", "00:51:40", "2.5 s", 25, "ok", "Succeeded"),
        line("run_0036", "Daily energy report", "Schedule", "yesterday", "7.9 s", 66, "ok", "Succeeded"),
    ], CONTENT, row_links=("rundetail",) * 6, row_h=52)
    return app("11 Runs", "Runs", CRUMB + ["Runs"], [
        heading("Runs", "Every time a workflow acted", [button("Export"), button("Last 24 hours", ic="chevron")]),
        row([stat("Runs, 24 hours", "41", "up 3 on yesterday", "ok", [4, 6, 5, 9, 8, 11, 12, 14]),
             stat("Success rate", "97.6%", "1 failed", "warn", [99, 99, 98, 99, 98, 98, 98]),
             stat("Median duration", "2.6 s", "steady", "ok", [27, 26, 26, 27, 26, 26, 26]),
             stat("Retries", "1", "recovered", "ok", [0, 0, 1, 0, 0, 0, 1])], gap=16),
        card("Volume", [card_head("Runs per hour", CONTENT - 40, legend()),
                        bars(CONTENT - 40, 80, PER_HOUR, FAILED)], w=CONTENT),
        row([chip("All", True), chip("Failed 1"), chip("High temperature ticket"),
             chip("Daily energy report")], gap=8),
        listing,
    ], h=1100)


def rundetail():
    def bar(start, length, tone):
        return canvas("Track", 420, 16, [rect("Track", 420, 2, "border/default", 1, x=0, y=7),
                                         rect("Span", length, 16, f"status/{tone}", 4, x=start, y=0)])

    def step(ic, name, note, track, took, selected=False):
        return row([tile(ic, 34), col([text(name, "label", weight="semibold"), text(note, "caption", "text/muted")],
                                      w=170, gap=2), track, text(took, "label", "text/muted", mono=True)],
                   name=f"Run step/{name}", w=728, h=56, gap=14, pad=[0, 8, 0, 8],
                   fill="accent/subtle" if selected else None, radius=10)

    timeline = card("Timeline", [
        card_head("Timeline", 728, text("2.6 s in total", "label", "text/muted", mono=True),
                  "The condition held for 60 s before the run started"),
        step("temp", "Read TT-201", "Trigger", bar(0, 6, "ok"), "14 ms"),
        step("wave", "Scale to °C", "Transform", bar(6, 4, "ok"), "1 ms"),
        step("branch", "Above 80 °C?", "true", bar(10, 4, "ok"), "1 ms"),
        step("ticket", "Open service ticket", "2 attempts", canvas("Track", 420, 16, [
            rect("Track", 420, 2, "border/default", 1, x=0, y=7),
            rect("Attempt 1", 30, 16, "status/danger", 4, x=14, y=0),
            rect("Wait", 310, 4, "border/control", 2, x=46, y=6),
            rect("Attempt 2", 36, 16, "status/ok", 4, x=358, y=0)]), "2.4 s", True),
        step("send", "Tell maintenance", "Delivered", bar(384, 36, "ok"), "230 ms"),
    ], w=768, gap=4)
    detail = card("Step detail", [
        row([text("Open service ticket", "subtitle", weight="bold"), spacer(), badge("Succeeded", "ok")], w=308),
        text("Input", "label", weight="semibold"),
        code(['{ "asset": "chiller-2",', '  "temperature": 85.3,', '  "authorization": "[redacted]" }'], 308),
        text("Output", "label", weight="semibold"),
        code(['{ "status": 201,', '  "ticket_id": "CRM-1042" }'], 308),
        text("Attempts", "label", weight="semibold"),
        row([badge("503", "danger"), text("14:07:00 · retried after 2 s", "caption", "text/muted")], gap=8),
        row([badge("201", "ok"), text("14:07:02 · created", "caption", "text/muted")], gap=8),
        text("Same idempotency key on both, so one ticket.", "caption", "text/muted", w=308),
    ], w=348, gap=10)
    path_card = card("Path", [card_head("Path taken", 728, more("Open workflow", "designer")), canvas("Path", 728, 90, [
        *[edge(x + 124, 45, x + 150, 45, "status/ok") for x in (0, 150, 300, 450)],
        *[row([icon(ic, 14, "status/ok"), text(n, "caption", weight="semibold")], name=n, w=124, h=40, gap=6,
              main="center", fill="status/ok-subtle", radius=10, x=x, y=25)
          for x, ic, n in ((0, "temp", "Read"), (150, "wave", "Scale"), (300, "branch", "Above 80"),
                           (450, "ticket", "Ticket"), (600, "send", "Notify"))],
    ])], w=768)
    return app("12 Run", "Runs", CRUMB + ["Runs", "run_0041"], [
        heading("run_0041", "High temperature ticket v3 · started 14:07:00 by TT-201",
                [badge("Succeeded", "ok"), button("Run again"), button("Open alert", "secondary", "alerts", "bell")]),
        row([col([timeline, path_card], gap=16), detail], gap=16, cross="min"),
    ], h=940)


def deployments():
    def environment(name, version, tone, state, note, actions):
        return card(f"Environment/{name}", [
            row([circle(f"status/{tone}", 10), text(name, "subtitle", weight="bold"), spacer(), badge(state, tone)],
                w=290, gap=10),
            text(version, "title", weight="bold", px=34, mono=True),
            text(note, "label", "text/muted", w=290),
            row(actions, gap=8),
        ], w=330, h=192, pad=20, gap=12)

    def arrow():
        return col([icon("arrow", 28, "border/control")], w=44, cross="center")

    pipeline = row([
        environment("Development", "v4", "info", "Draft", "Edited 10 minutes ago by Ada.",
                    [button("Promote to staging", "secondary")]), arrow(),
        environment("Staging", "v3", "ok", "Running", "Since 12 Dec 09:14. 41 runs today.",
                    [button("Roll back", "secondary")]), arrow(),
        environment("Production", "v2", "ok", "Running", "Since 3 Dec. 1,204 runs, 2 failed.",
                    [button("History", "secondary")]),
    ], w=CONTENT, gap=14)
    approval = card("Approval", [
        row([tile("shield", 40, "status/warn", "status/warn-subtle"),
             col([text("v3 waits for approval to run in production", "body", weight="bold"),
                  text("Requested by Agus Wijaya, 20 minutes ago. A second person has to approve.", "label",
                       "text/muted")], gap=3), spacer(), button("View changes"), button("Reject", "danger"),
             button("Approve", "primary", ic="check")], w=CONTENT - 40, gap=14),
    ], w=CONTENT)
    history = table("History", [("Version", 90), ("Workflow", 250), ("Environment", 150), ("By", 170),
                                ("When", 150), ("Result", 140)], [
        ["v3", "High temperature ticket", "Staging", "Ada Rivera", "12 Dec 09:14", badge("Deployed", "ok")],
        ["v2", "High temperature ticket", "Production", "Sari Putri", "3 Dec 15:02", badge("Deployed", "ok")],
        ["v1", "High temperature ticket", "Production", "Sari Putri", "28 Nov 11:30", badge("Replaced", "info")],
        ["v1", "Daily energy report", "Production", "Budi Santoso", "26 Nov 08:45", badge("Deployed", "ok")],
    ], CONTENT, row_h=52)
    return app("13 Deployments", "Deployments", CRUMB + ["Deployments"], [
        heading("Deployments", "What runs where, and who let it",
                [button("Compare versions")]),
        pipeline, approval, text("History", "subtitle", weight="bold"), history,
    ], environment="Production", h=940)


# ================================================================ connections and notifications

def connection_card(ic, name, kind, target, tone, state, note, pattern):
    return card(f"Connection/{name}", [
        row([tile(ic, 44), col([text(name, "body", weight="bold"), text(kind, "caption", "text/muted")], gap=2),
             spacer(), badge(state, tone)], w=326, gap=12),
        row([text(target, "label", mono=True)], w=326, h=36, pad=[0, 12, 0, 12], fill="bg/subtle", radius=CONTROL),
        row([col([text("Last 24 tests", "caption", "text/muted"), beats(pattern, 20)], gap=6), spacer(),
             col([text("Latency", "caption", "text/muted"), text(note, "label", weight="semibold", mono=True)], gap=6)],
            w=326),
        divider(326),
        row([button("Test now"), button("Edit"), spacer(), text("Staging", "caption", "text/muted")], w=326, gap=8),
    ], w=368, pad=20, gap=14)


def connections():
    return app("14 Connections", "Connections", CRUMB + ["Connections"], [
        heading("Connections", "The devices and systems this project can reach",
                [button("Connector catalogue"), button("New connection", "primary", "newconnection", "plus")]),
        row([chip("All 4", True), chip("Devices 2"), chip("Systems 2")], gap=8),
        row([connection_card("device", "Chiller PLC", "Modbus TCP", "10.20.0.15:502", "ok", "Healthy", "14 ms",
                             "1" * 24),
             connection_card("ticket", "Service desk CRM", "REST API", "https://crm.example.com/api", "ok", "Healthy",
                             "180 ms", "1" * 15 + "0" + "1" * 8),
             connection_card("device", "Meter gateway", "Modbus TCP", "10.20.0.31:502", "danger", "Timeout", "--",
                             "1" * 18 + "0" * 6)], gap=16, cross="min"),
        row([connection_card("send", "Maintenance bot", "Telegram", "api.telegram.org", "ok", "Healthy", "210 ms",
                             "1" * 24)], gap=16),
    ], h=1000)


def newconnection():
    def kind(ic, name, about, note=None, on=False):
        return row([tile(ic, 38), col([text(name, "label", weight="bold"), text(about, "caption", "text/muted")],
                                      gap=2), spacer(), *([badge(note, "info", dot=False)] if note else [])],
                   name=f"Connector/{name}", w=276, h=62, gap=10, pad=[0, 10, 0, 10],
                   fill="accent/subtle" if on else "bg/surface", stroke="accent/default" if on else "border/default",
                   radius=12)

    catalogue = card("Choose a connector", [
        text("1 · Choose a connector", "subtitle", weight="bold"),
        kind("globe", "REST API", "Any HTTP service", on=True),
        kind("device", "Modbus TCP", "PLC, meters, drives", "Read-only"),
        kind("db", "PostgreSQL", "Query a database"),
        kind("send", "Telegram", "Send messages"),
        kind("plug", "Webhook", "Receive events"),
    ], w=308, pad=16, gap=10)
    form = card("Settings form", [
        text("2 · Settings", "subtitle", weight="bold"),
        field("Name", "Ticketing", 392),
        field("Base URL", "https://crm.example.com/api", 392, mono=True),
        field("Authentication", "Bearer token", 392, select=True),
        field("Token", "••••••••••••••••", 392, ic="lock", hint="Encrypted on save. It is never shown again."),
        field("Health check path", "/health", 392, mono=True),
        row([rect("Switch", 36, 20, "bg/subtle", 10, stroke=var("border/control")),
             col([text("Allow writes", "label", weight="semibold"),
                  text("Off: only reads are possible", "caption", "text/muted")], gap=1)], gap=12),
        row([button("Test connection", "secondary", ic="wave"), spacer(), button("Cancel", "ghost", "connections"),
             button("Save", "primary", "connections")], w=392, gap=8),
    ], w=432, gap=14)

    def check(name, took):
        return row([icon("check", 16, "status/ok"), text(name, "label"), spacer(),
                    text(took, "caption", "text/muted", mono=True)], w=332, h=34, gap=10)

    result = card("Test result", [
        text("3 · Test", "subtitle", weight="bold"),
        col([tile("check", 52, "status/ok", "status/ok-subtle"), text("It works", "title", weight="bold"),
             text("The target answered in 180 ms.", "label", "text/muted")], w=332, gap=8, cross="center", pad=12),
        check("Resolve host", "2 ms"), check("Secure handshake", "41 ms"), check("Sign in with token", "0 ms"),
        check("GET /health", "137 ms"),
        divider(332),
        text("Nothing was saved by testing.", "caption", "text/muted"),
        text("req_01EXAMPLE", "caption", "text/muted", mono=True),
    ], w=364, pad=16, gap=8)
    return app("15 New connection", "Connections", CRUMB + ["Connections", "New"], [
        heading("New connection", "The form comes from the connector, so every connector gets one",
                [button("Back to connections", "ghost", "connections")]),
        row([catalogue, form, result], gap=16, cross="min"),
    ], h=960)


def notifications():
    def channel(ic, name, kind, tone, state, on=False):
        return row([tile(ic, 40), col([text(name, "label", weight="bold"), text(kind, "caption", "text/muted")],
                                      gap=2), spacer(), badge(state, tone)], name=f"Channel/{name}", w=300, h=66,
                   gap=10, pad=[0, 12, 0, 12], fill="accent/subtle" if on else "bg/surface",
                   stroke="accent/default" if on else "border/default", radius=12)

    listing = card("Channels", [
        text("Channels", "subtitle", weight="bold"),
        channel("send", "Maintenance on-call", "Telegram", "ok", "Ready", True),
        channel("log", "Plant managers", "Email", "ok", "Ready"),
        channel("globe", "Incident board", "Webhook", "warn", "Slow"),
        button("Add channel", "secondary", ic="plus", w=300),
    ], w=332, pad=16, gap=10)
    form = card("Channel settings", [
        card_head("Maintenance on-call", 412, badge("Ready", "ok")),
        field("Provider", "Telegram", 412, select=True),
        field("Bot token", "Stored. Enter a new value to replace it.", 412, placeholder=True, ic="lock"),
        field("Chat id", "-1001234567890", 412, mono=True),
        field("Quiet hours", "22:00 to 06:00, critical still sends", 412, select=True),
        field("At most", "1 message per alert every 10 minutes", 412),
        row([button("Send test", "secondary", ic="send"), spacer(), button("Save channel", "primary")], w=412),
    ], w=452, gap=14)
    preview = col([
        card("Preview", [text("What people receive", "subtitle", weight="bold"),
                         bubble(["High temperature, chiller 2", "Supply 85.3 °C, limit 80 °C.",
                                 "Ticket CRM-1042 is open."], 288),
                         text("{{asset.name}}  {{value}}  {{limit}}  {{ticket.id}}", "caption", "text/muted",
                              mono=True, w=288)], w=320, pad=16),
        card("Deliveries", [text("Recent deliveries", "subtitle", weight="bold"),
                            *[row([text(t, "caption", "text/muted", mono=True), spacer(), badge(s, tone)], w=288)
                              for t, s, tone in (("14:07:03", "Delivered", "ok"), ("12:30:02", "Delivered", "ok"),
                                                 ("02:14:40", "Failed", "danger"), ("00:51:42", "Delivered", "ok"))]],
             w=320, pad=16, gap=10),
    ], gap=16)
    return app("16 Notifications", "Notifications", CRUMB + ["Notifications"], [
        heading("Notifications", "Who hears about it, and how"),
        row([listing, form, preview], gap=16, cross="min"),
    ], h=940)


# ================================================================ govern

def person(initials, name, email):
    return row([avatar(initials), col([text(name, "label", weight="semibold"),
                                       text(email, "caption", "text/muted")], gap=1)], gap=10)


def members():
    listing = table("Members", [("Person", 260), ("Role", 180), ("Scope", 110), ("Status", 100), ("", 20)], [
        [person("AR", "Ada Rivera", "ada@demo-industries.example"), "Organization owner", "Everything",
         badge("Active", "ok"), text("···", "body", "text/muted", "bold")],
        [person("SP", "Sari Putri", "sari@demo-industries.example"), "Security administrator", "Everything",
         badge("Active", "ok"), text("···", "body", "text/muted", "bold")],
        [person("AW", "Agus Wijaya", "agus@demo-industries.example"), "Project administrator", "Cooling loop",
         badge("Active", "ok"), text("···", "body", "text/muted", "bold")],
        [person("BS", "Budi Santoso", "budi@demo-industries.example"), "Integration developer", "Plant North",
         badge("Active", "ok"), text("···", "body", "text/muted", "bold")],
        [person("DW", "Dewi Wulandari", "dewi@demo-industries.example"), "Operator", "Cooling loop",
         badge("Active", "ok"), text("···", "body", "text/muted", "bold")],
        [person("RH", "Rudi Hartono", "rudi@demo-industries.example"), "Viewer", "Cooling loop",
         badge("Suspended", "warn"), text("···", "body", "text/muted", "bold")],
    ], 752, row_h=64)
    can = [("See devices and connections", True), ("Change connections outside production", True),
           ("Store secrets outside production", True), ("Change production", False), ("Manage members", False),
           ("Write to equipment", False)]
    role = card("Role", [
        text("Integration developer", "subtitle", weight="bold"),
        text("Builds and tests; cannot touch production.", "label", "text/muted", w=328),
        divider(328),
        *[row([icon("check" if ok else "cross", 16, "status/ok" if ok else "status/danger"),
               text(label, "label", "text/primary" if ok else "text/muted")], gap=10, h=28) for label, ok in can],
        divider(328),
        text("Nobody can give access they do not have, or change their own.", "caption", "text/muted", w=328),
    ], w=368, gap=8)
    return app("17 Members", "Members", ["Demo Industries", "Members"], [
        heading("Members and roles", "6 people. Access is granted per organization, workspace or project.",
                [button("Manage roles"), button("Add member", "primary", ic="plus")]),
        row([col([row([chip("All 6", True), chip("Active 5"), chip("Suspended 1")], gap=8), listing], gap=12), role],
            gap=16, cross="min"),
    ])


def audit():
    def line(at, who, what, on, tone, outcome):
        return [text(at, "label", mono=True), who, text(what, "label", mono=True), on, badge(outcome, tone)]

    listing = table("Audit events", [("Time", 150), ("Who", 180), ("Action", 240), ("On", 320), ("Outcome", 130)], [
        line("14:07:02", "workflow", "connection.use", "Service desk CRM", "ok", "Allowed"),
        line("13:52:10", "Ada Rivera", "connection.test", "Service desk CRM", "ok", "Allowed"),
        line("13:40:44", "Budi Santoso", "authorization.denied", "Production · connection.update", "danger", "Denied"),
        line("11:05:31", "Sari Putri", "role.bind", "Dewi Wulandari → Operator", "ok", "Allowed"),
        line("09:14:00", "Ada Rivera", "deployment.create", "High temperature v3 → Staging", "ok", "Allowed"),
        line("09:02:17", "Ada Rivera", "connection.test", "Meter gateway", "danger", "Failed"),
        line("08:55:03", "Budi Santoso", "connection.create", "Meter gateway", "ok", "Allowed"),
        line("08:41:19", "Sari Putri", "membership.status", "Rudi Hartono → suspended", "ok", "Allowed"),
    ], CONTENT, row_h=54)
    return app("18 Audit log", "Audit log", ["Demo Industries", "Audit log"], [
        heading("Audit log", "Append-only. Nobody can edit or remove an entry.", [button("Export CSV")]),
        row([field("Who", "Anyone", 220, select=True), field("Action", "Any action", 260, select=True),
             field("Outcome", "Any outcome", 200, select=True), field("Between", "12 Dec 00:00 – now", 300)],
            gap=12, cross="min"),
        listing,
    ])


def settings():
    menu = col([chip("General", True), chip("Environments"), chip("Security"), chip("API access"),
                chip("Billing (later)")], name="Settings menu", w=200, gap=8)
    general = card("General", [
        text("General", "subtitle", weight="bold"),
        field("Organization name", "Demo Industries", 520),
        field("Time zone", "Asia/Jakarta (UTC+7)", 520, select=True),
        field("Temperature unit", "Celsius", 520, select=True),
        row([spacer(), button("Save changes", "primary")], w=520),
    ], w=560, gap=14)
    environments = card("Environments", [
        card_head("Environments", 520, button("Add", "secondary", ic="plus"), "Of the project Cooling loop"),
        *[row([circle(f"status/{tone}", 9), text(n, "label", weight="semibold"), spacer(),
               text(rule, "caption", "text/muted")], w=520, h=40, gap=10)
          for n, rule, tone in (("Development", "Anyone who can build", "info"), ("Staging", "Developers", "warn"),
                                ("Production", "Needs approval", "danger"))],
    ], w=560, gap=6)
    danger = card("Danger", [
        text("Delete organization", "subtitle", "status/danger", "bold"),
        text("Removes its workspaces, connections and secrets. This cannot be undone.", "label", "text/muted", w=520),
        button("Delete organization", "danger"),
    ], w=560, stroke="status/danger")
    return app("19 Settings", "Settings", ["Demo Industries", "Settings"], [
        heading("Settings", "The organization, and the environments of the current project"),
        row([menu, col([general, environments, danger], gap=16)], gap=24, cross="min"),
    ], h=1040)


def foundations():
    def swatch(name):
        return col([frame("Chip", direction="horizontal", w=166, h=56, fill=name, stroke="border/default", radius=10),
                    text(name, "caption", "text/muted", mono=True)], name=f"Swatch/{name}", gap=4)

    names = list(TOKENS["color"])
    swatches = [row([swatch(n) for n in names[i:i + 7]], gap=16, cross="min") for i in range(0, len(names), 7)]
    return frame("00 Foundations", [
        wordmark(size=40),
        text("Colour", "subtitle", weight="bold"), *swatches,
        text("Type", "subtitle", weight="bold"),
        col([text(f"{key} {value}", key, weight="semibold") for key, value in SIZE.items() if key != "display"], gap=6),
        text("Controls", "subtitle", weight="bold"),
        row([button("Primary", "primary"), button("Secondary"), button("Danger", "danger"), chip("Selected", True),
             chip("Chip")], gap=12),
        row([badge("Healthy", "ok"), badge("Warning", "warn"), badge("Critical", "danger"), badge("Info", "info")],
            gap=12),
        row([field("Label", "Value", 260), field("With error", "99999", 260, error="Port must be 1 to 65535."),
             field("With hint", "3000", 260, hint="Milliseconds.")], gap=16, cross="min"),
    ], w=W, h=1040, gap=16, pad=48, fill="bg/app")


# key, export name, builder, colour mode
ALL = [
    ("landing", "01-landing", landing, "light"),
    ("signin", "02-sign-in", signin, "light"),
    ("idp", "03-identity-provider", idp, "light"),
    ("onboarding", "04-create-organization", onboarding, "light"),
    ("dashboard", "05-dashboard", dashboard, "light"),
    ("devices", "06-devices", devices, "light"),
    ("device", "07-device", device, "light"),
    ("alerts", "08-alerts", alerts, "light"),
    ("workflows", "09-workflows", workflows, "light"),
    ("designer", "10-workflow-designer", designer, "light"),
    ("runs", "11-runs", runs, "light"),
    ("rundetail", "12-run", rundetail, "light"),
    ("deployments", "13-deployments", deployments, "light"),
    ("connections", "14-connections", connections, "light"),
    ("newconnection", "15-new-connection", newconnection, "light"),
    ("notifications", "16-notifications", notifications, "light"),
    ("members", "17-members", members, "light"),
    ("audit", "18-audit-log", audit, "light"),
    ("settings", "19-settings", settings, "light"),
    ("dashboard-dark", "20-dashboard-dark", lambda: dashboard("20 Dashboard dark"), "dark"),
    ("dashboard-ember", "21-dashboard-ember", lambda: dashboard("21 Dashboard ember"), "ember"),
    ("dashboard-violet", "22-dashboard-violet", lambda: dashboard("22 Dashboard violet"), "violet"),
    ("dashboard-ink", "23-dashboard-ink", lambda: dashboard("23 Dashboard ink"), "ink"),
    ("foundations", "00-foundations", foundations, "light"),
]
