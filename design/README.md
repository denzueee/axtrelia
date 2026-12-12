# Design

The current design is the clickable mockup in `mockup/`: open `mockup/index.html` in a browser. One simulated plant drives every screen, so "Overheat the chiller" can be followed from the landing page to the alert. What each screen does is described in [docs/11-ui-screens.md](../docs/11-ui-screens.md).

| Path | Content |
|---|---|
| `mockup/` | The design: `app.js` (screens and simulation), `styles.css`, and `check.mjs`, which drives every screen in Edge or Chrome and runs in CI |
| `tokens.json` | Colours (light and dark), type, spacing and radius. The mockup and the frontend use the same values |
| `check_tokens.py` | Fails when a colour pair is below WCAG 2.2 AA; runs in CI |
| `build.py`, `axtrelia.figcraft`, `exports/` | The first pass, static screens made with [FigCraft](https://www.getartcraft.com/apps/figcraft). Superseded by the mockup and kept for history |

```sh
node design/mockup/check.mjs                  # needs Node 24 and Edge or Chrome
SHOTS=shots node design/mockup/check.mjs      # also saves a picture of every screen
```

## Rebuilding the first pass

Needs Python 3 and FigCraft. Set `FIGCRAFT_CLI` if `figcraft-cli` is not at the default Windows path.

```sh
python design/check_tokens.py
python design/build.py
```

Change `build.py` or `tokens.json`, not the generated files: the next build overwrites them. CI cannot run FigCraft, so rebuild and commit the outputs in the same pull request as the source change.

## Status

Second pass of the slice screens; not yet tried with users. The mark and the name are provisional: trademark, domain and registry availability have not been checked.
