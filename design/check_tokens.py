"""Fails when a colour pair used on the screens is below WCAG 2.2 AA contrast, in either theme
or in any alternative palette.

Run:  python design/check_tokens.py
"""

import json
import pathlib
import sys

TOKENS = json.loads((pathlib.Path(__file__).resolve().parent / "tokens.json").read_text(encoding="utf-8"))

# (foreground, background, minimum ratio). 4.5 is AA for normal text, 3 for large text and
# for the parts of a control that must be visible.
PAIRS = [(fg, bg, 4.5) for fg in ("text/primary", "text/muted")
         for bg in ("bg/app", "bg/surface", "bg/subtle")]
PAIRS += [
    ("text/on-accent", "accent/default", 4.5),
    ("accent/default", "bg/surface", 4.5),
    ("accent/default", "accent/subtle", 4.5),
    ("text/primary", "accent/subtle", 4.5),
    ("status/danger", "bg/surface", 4.5),
    ("text/muted", "accent/subtle", 4.5),
    # The outline of an input or button is what makes it findable (WCAG 1.4.11).
    ("border/control", "bg/surface", 3.0),
    ("border/control", "bg/app", 3.0),
    ("status/danger", "bg/app", 3.0),
    ("nav/text", "nav/bg", 4.5),
    ("nav/text-strong", "nav/active", 4.5),
    ("nav/text-strong", "nav/bg", 4.5),
    ("nav/accent", "nav/bg", 4.5),
    ("nav/text", "nav/active", 4.5),
    ("nav/accent", "nav/active", 4.5),
    ("status/ok", "bg/surface", 4.5),
    ("status/warn", "bg/surface", 4.5),
    ("status/danger", "accent/subtle", 4.5),
]
PAIRS += [(f"status/{tone}", f"status/{tone}-subtle", 4.5) for tone in ("ok", "warn", "danger", "info")]


def luminance(colour):
    channels = [int(colour[i:i + 2], 16) / 255 for i in (1, 3, 5)]
    linear = [c / 12.92 if c <= 0.04045 else ((c + 0.055) / 1.055) ** 2.4 for c in channels]
    return 0.2126 * linear[0] + 0.7152 * linear[1] + 0.0722 * linear[2]


def ratio(first, second):
    high, low = sorted((luminance(first), luminance(second)), reverse=True)
    return (high + 0.05) / (low + 0.05)


def themes():
    """Light, dark, and each alternative palette laid over light."""
    for mode in ("light", "dark"):
        yield mode, {name: values[mode] for name, values in TOKENS["color"].items()}
    light = {name: values["light"] for name, values in TOKENS["color"].items()}
    for palette, overrides in TOKENS.get("palettes", {}).items():
        unknown = set(overrides) - set(light)
        assert not unknown, f"palette {palette} names unknown tokens: {unknown}"
        yield palette, {**light, **overrides}


def failures():
    for mode, colours in themes():
        for foreground, background, minimum in PAIRS:
            value = ratio(colours[foreground], colours[background])
            if value < minimum:
                yield f"{mode}: {foreground} on {background} is {value:.2f}:1, needs {minimum}:1"


if __name__ == "__main__":
    # The formula itself is checked against the two ends of the scale.
    assert round(ratio("#000000", "#FFFFFF"), 1) == 21.0
    assert round(ratio("#777777", "#777777"), 1) == 1.0
    found = list(failures())
    if found:
        sys.exit("\n".join(found))
    print(f"{len(PAIRS)} colour pairs pass in {len(list(themes()))} themes")
