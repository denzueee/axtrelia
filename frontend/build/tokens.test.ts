// @vitest-environment node
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

import { expect, test } from "vitest";

import { type Tokens, tokensCss } from "./tokens.ts";

test("every design colour becomes a variable in light and dark", () => {
  const path = fileURLToPath(new URL("../../design/tokens.json", import.meta.url));
  const tokens = JSON.parse(readFileSync(path, "utf-8")) as Tokens;
  const css = tokensCss(tokens);
  const [light = "", dark = ""] = css.split("@media (prefers-color-scheme: dark)");

  for (const [name, value] of Object.entries(tokens.color)) {
    const variable = `--${name.replace("/", "-")}: `;
    expect(light).toContain(variable + value.light);
    expect(dark).toContain(variable + value.dark);
  }
});
