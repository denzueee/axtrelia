import { expect, test } from "vitest";

import { safeReturnTo } from "./auth.ts";

test("returns to a path of the app and never elsewhere", () => {
  expect(safeReturnTo("/o/org_1/p/prj_1/e/env_1/connections")).toBe(
    "/o/org_1/p/prj_1/e/env_1/connections",
  );
  for (const state of [
    undefined,
    7,
    "",
    "https://evil.example",
    "//evil.example",
    "/\\evil.example",
    "javascript:alert(1)",
    "/sign-in",
    "/callback?code=1",
  ]) {
    expect(safeReturnTo(state)).toBe("/");
  }
});
