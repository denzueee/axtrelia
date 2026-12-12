# Design

The screens are generated from code with [FigCraft](https://www.getartcraft.com/apps/figcraft), so a change is a diff that can be reviewed. What each screen does is described in [docs/11-ui-screens.md](../docs/11-ui-screens.md).

| Path | Content |
|---|---|
| `tokens.json` | Colours (light and dark), type, spacing and radius. The frontend uses the same values |
| `build.py` | Draws every screen and component |
| `check_tokens.py` | Fails when a colour pair is below WCAG 2.2 AA; runs in CI |
| `axtrelia.figcraft` | The generated document. Open it in FigCraft to inspect layers |
| `exports/` | One picture per screen |
| `prototype.html` | Clickable prototype, generated locally and not committed. Open it in a browser |

## Rebuild

Needs Python 3 and FigCraft. Set `FIGCRAFT_CLI` if `figcraft-cli` is not at the default Windows path.

```sh
python design/check_tokens.py
python design/build.py
```

Change `build.py` or `tokens.json`, not the generated files: the next build overwrites them. CI cannot run FigCraft, so rebuild and commit the outputs in the same pull request as the source change.

## Status

First pass of the slice screens. The mark and the name are provisional: trademark, domain and registry availability have not been checked.
