import { describe, expect, test } from "vitest";

import {
  type AuditEntry,
  type Places,
  actorWord,
  auditQuery,
  expiryWord,
  placesFor,
  roleWord,
  scopeName,
} from "./govern.ts";

const places: Places = {
  organization: { id: "org_1", name: "Demo Industries" },
  workspaces: [{ id: "wsp_1", name: "Plant North" }],
  projects: [{ id: "prj_1", workspace_id: "wsp_1", name: "Cooling loop" }],
  environments: [{ id: "env_1", project_id: "prj_1", name: "Staging", kind: "staging" }],
};

describe("naming what a grant covers", () => {
  test("each scope is looked up by its own kind", () => {
    const name = (
      scope_type: "organization" | "workspace" | "project" | "environment",
      id: string,
    ) => scopeName({ scope_type, scope_id: id }, places);
    expect(name("organization", "org_1")).toBe("Demo Industries");
    expect(name("workspace", "wsp_1")).toBe("Plant North");
    expect(name("project", "prj_1")).toBe("Cooling loop");
    expect(name("environment", "env_1")).toBe("Staging");
  });

  test("an id that is not known is shown as it is, not hidden", () => {
    expect(scopeName({ scope_type: "project", scope_id: "prj_9" }, places)).toBe("prj_9");
    // The same id under another kind is not the same thing.
    expect(scopeName({ scope_type: "workspace", scope_id: "prj_1" }, places)).toBe("prj_1");
  });

  test("the choices follow the kind", () => {
    expect(placesFor("organization", places)).toEqual([places.organization]);
    expect(placesFor("workspace", places).map((p) => p.name)).toEqual(["Plant North"]);
    expect(placesFor("environment", places).map((p) => p.name)).toEqual(["Staging"]);
  });
});

test("role names read as words", () => {
  expect(roleWord("organization_owner")).toBe("Organization owner");
  expect(roleWord("viewer")).toBe("Viewer");
});

describe("when a grant ends", () => {
  const now = new Date("2026-06-15T12:00:00Z");
  test("no end, a future end and a past end", () => {
    expect(expiryWord(null, now)).toBeNull();
    expect(expiryWord("2026-07-01T23:59:59Z", now)).toBe("until 2026-07-01");
    expect(expiryWord("2026-06-01T00:00:00Z", now)).toBe("ended 2026-06-01");
    expect(expiryWord("not a time", now)).toBeNull();
  });
});

describe("who did it", () => {
  const entry = (change: Partial<AuditEntry>): AuditEntry => ({
    id: "aud_1",
    at: null,
    actor_type: "user",
    actor_id: "usr_1",
    actor_name: null,
    action: "x",
    resource_type: null,
    resource_id: null,
    outcome: "allowed",
    request_id: null,
    detail: null,
    ...change,
  });
  test("a name when there is one, then what is known", () => {
    expect(actorWord(entry({ actor_name: "Ada" }))).toBe("Ada");
    expect(actorWord(entry({}))).toBe("usr_1");
    expect(actorWord(entry({ actor_id: null }))).toBe("A user");
    expect(actorWord(entry({ actor_type: "system", actor_id: null }))).toBe("The system");
    expect(actorWord(entry({ actor_type: "runtime", actor_id: "rtm_1" }))).toBe("Runtime rtm_1");
    expect(actorWord(entry({ actor_type: "service_account", actor_id: null }))).toBe(
      "service account",
    );
  });
});

describe("asking for the trail", () => {
  test("only what is set is sent, and the action is trimmed", () => {
    expect(auditQuery({ action: "", outcome: "" })).toBe("limit=50");
    expect(auditQuery({ action: " runtime. ", outcome: "denied" })).toBe(
      "limit=50&action=runtime.&outcome=denied",
    );
    expect(auditQuery({ action: "", outcome: "", before: "aud_9" })).toBe("limit=50&before=aud_9");
  });

  test("what is typed cannot add a parameter of its own", () => {
    expect(auditQuery({ action: "a&outcome=allowed", outcome: "" })).toBe(
      "limit=50&action=a%26outcome%3Dallowed",
    );
  });
});
