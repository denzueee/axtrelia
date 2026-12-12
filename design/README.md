# Design

The screens are generated from code with [FigCraft](https://www.getartcraft.com/apps/figcraft), so a change is a diff that can be reviewed. What each screen does is described in [docs/11-ui-screens.md](../docs/11-ui-screens.md).

| Path | Content |
|---|---|
| `tokens.json` | Colours (light, dark and alternative accents), type, spacing and radius. The frontend uses the same values |
| `kit.py` | Building blocks: components, icons, charts and the app shell |
| `screens.py` | One function per screen, listed at the end of the file |
| `build.py` | Sends the screens to FigCraft, links the prototype and exports the pictures |
| `check_tokens.py` | Fails when a colour pair is below WCAG 2.2 AA; runs in CI |
| `check_screens.py` | Fails on overflow, a dead link, an unreachable screen or a missing picture; runs in CI |
| `axtrelia.figcraft` | The generated document. Open it in FigCraft to inspect layers |
| `exports/` | One picture per screen |
| `prototype.html` | Clickable prototype, generated locally and not committed. Open it in a browser |

## Rebuild

Needs Python 3 and FigCraft. Set `FIGCRAFT_CLI` if `figcraft-cli` is not at the default Windows path.

```sh
python design/check_tokens.py
python design/build.py
python design/check_screens.py
```

While editing, `python design/build.py dashboard devices` exports only the screens with those keys and leaves the prototype as it was.

Change the sources, not the generated files: the next build overwrites them. CI cannot run FigCraft, so rebuild and commit the outputs in the same pull request as the source change. `check_screens.py` knows sizes that are set in the source, not how long a text renders, so look at the pictures too.

## Status

The landing page, sign-in and every menu entry are drawn in their filled state, with invented sample data. The mark and the name are provisional: trademark, domain and registry availability have not been checked.
