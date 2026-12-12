import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

import type { Plugin } from "vite";

/** The colours of the design, shared with the mockup generator. */
const SOURCE = fileURLToPath(new URL("../../design/tokens.json", import.meta.url));
const ID = "virtual:tokens.css";
const RESOLVED = "\0" + ID;

export interface Tokens {
  color: Record<string, { light: string; dark: string }>;
  font: { family: string; mono: string };
  radius: { control: number; card: number; pill: number };
}

/** `bg/surface` becomes `--bg-surface`. Light is the default, dark follows the system. */
export function tokensCss(tokens: Tokens): string {
  const colours = (mode: "light" | "dark") =>
    Object.entries(tokens.color)
      .map(([name, value]) => `--${name.replace("/", "-")}: ${value[mode]};`)
      .join("\n  ");
  const { font, radius } = tokens;
  return `:root {
  ${colours("light")}
  --font: "${font.family}", system-ui, sans-serif;
  --font-mono: "${font.mono}", ui-monospace, monospace;
  --radius-control: ${radius.control}px;
  --radius-card: ${radius.card}px;
  --radius-pill: ${radius.pill}px;
  color-scheme: light;
}
@media (prefers-color-scheme: dark) {
  :root {
  ${colours("dark")}
  color-scheme: dark;
  }
}
`;
}

export function designTokens(): Plugin {
  return {
    name: "design-tokens",
    resolveId: (id) => (id === ID ? RESOLVED : undefined),
    load(id) {
      if (id !== RESOLVED) return undefined;
      this.addWatchFile(SOURCE);
      return tokensCss(JSON.parse(readFileSync(SOURCE, "utf-8")) as Tokens);
    },
  };
}
