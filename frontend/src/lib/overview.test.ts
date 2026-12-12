import { describe, expect, test } from "vitest";

import type { Deployment } from "./deployments.ts";
import type { Delivery } from "./notifications.ts";
import { attentionOf, countsOf } from "./overview.ts";
import type { Runtime } from "./runtimes.ts";
import type { Execution, Workflow } from "./workflows.ts";

const where = { organization: "org_1", project: "prj_1", environment: "env_1" };
const now = new Date("2026-01-01T12:00:00Z");

const workflow = { id: "wfl_1", name: "Too hot" } as Workflow;
const run = (id: string, status: Execution["status"], message?: string) =>
  ({
    id,
    workflow_id: "wfl_1",
    status,
    error: message ? { class: "x", message } : null,
  }) as Execution;
const runtime = (change: Partial<Runtime>): Runtime => ({
  id: "rtm_1",
  environment_id: "env_1",
  name: "Gate",
  poll_seconds: 30,
  status: "active",
  enrolled_at: null,
  last_seen_at: "2026-01-01T11:59:50Z",
  bundle_sequence: 1,
  buffered: 0,
  dropped: 0,
  created_at: null,
  ...change,
});
const deployment = (status: Deployment["status"]) =>
  ({ id: "dep_1", workflow_id: "wfl_1", version: 2, status }) as Deployment;
const delivery = (state: Delivery["state"]) => ({ id: "dlv_1", state, error: null }) as Delivery;
const facts = (change: Partial<Parameters<typeof attentionOf>[0]> = {}) => ({
  runs: [],
  workflows: [workflow],
  deployments: [],
  deliveries: [],
  runtimes: [],
  ...change,
});

describe("what needs a person", () => {
  test("a healthy environment needs nobody", () => {
    expect(
      attentionOf(
        facts({
          runs: [run("exe_1", "succeeded")],
          runtimes: [runtime({})],
          deployments: [deployment("active")],
          deliveries: [delivery("sent")],
        }),
        where,
        now,
      ),
    ).toEqual([]);
  });

  test("a failed run says what failed and links to the run", () => {
    const [item] = attentionOf(facts({ runs: [run("exe_7", "failed", "no write")] }), where, now);
    expect(item).toMatchObject({
      tone: "danger",
      title: "Too hot failed",
      detail: "no write",
      to: "/o/org_1/p/prj_1/e/env_1/runs/exe_7",
    });
    // A failure with no message still says something, and a workflow that is gone is not blank.
    const [bare] = attentionOf(
      facts({ runs: [run("exe_8", "failed")], workflows: [] }),
      where,
      now,
    );
    expect(bare?.title).toBe("A workflow failed");
    expect(bare?.detail).toBe("A step could not be done.");
  });

  test("only the twenty latest runs and messages count", () => {
    const runs = [
      ...Array.from({ length: 20 }, (_, i) => run(`ok_${i}`, "succeeded")),
      run("old", "failed"),
    ];
    const deliveries = [...Array.from({ length: 20 }, () => delivery("sent")), delivery("failed")];
    expect(attentionOf(facts({ runs, deliveries }), where, now)).toEqual([]);
  });

  test("a runtime that went quiet is a problem, and a new or revoked one is not", () => {
    const quiet = runtime({ last_seen_at: "2026-01-01T11:00:00Z", buffered: 3 });
    const [item] = attentionOf(facts({ runtimes: [quiet] }), where, now);
    expect(item).toMatchObject({ title: "Gate is offline", tone: "danger" });
    expect(item?.detail).toContain("3 readings wait");
    for (const status of ["pending", "revoked"] as const) {
      expect(
        attentionOf(facts({ runtimes: [runtime({ status, last_seen_at: null })] }), where, now),
      ).toEqual([]);
    }
  });

  test("dropped readings are a problem even when the runtime is online", () => {
    const [item] = attentionOf(facts({ runtimes: [runtime({ dropped: 5 })] }), where, now);
    expect(item).toMatchObject({ title: "Gate dropped readings", tone: "danger" });
  });

  test("a version that waits for approval is a wait, not a problem", () => {
    const [item] = attentionOf(
      facts({ deployments: [deployment("pending_approval"), deployment("rejected")] }),
      where,
      now,
    );
    expect(item).toMatchObject({
      tone: "warn",
      title: "Version 2 of Too hot waits for approval",
      to: "/o/org_1/p/prj_1/e/env_1/deployments",
    });
  });

  test("problems come before what waits", () => {
    const items = attentionOf(
      facts({
        deployments: [deployment("pending_approval")],
        deliveries: [delivery("failed")],
        runs: [run("exe_1", "failed")],
      }),
      where,
      now,
    );
    expect(items.map((i) => i.tone)).toEqual(["danger", "danger", "warn"]);
  });
});

describe("counting", () => {
  test("counts the recent runs by outcome, and runtimes by whether they are heard", () => {
    const counts = countsOf(
      facts({
        runs: [
          run("a", "succeeded"),
          run("b", "failed"),
          run("c", "running"),
          run("d", "succeeded"),
        ],
        runtimes: [
          runtime({ id: "r1" }),
          runtime({ id: "r2", last_seen_at: "2026-01-01T10:00:00Z" }),
          runtime({ id: "r3", status: "pending", last_seen_at: null }),
          runtime({ id: "r4", status: "revoked" }),
        ],
        deployments: [deployment("active"), deployment("superseded")],
      }),
      now,
    );
    expect(counts).toEqual({
      runtimes: 2,
      runtimesOnline: 1,
      recentSucceeded: 2,
      recentFailed: 1,
      recentRunning: 1,
      live: 1,
    });
  });
});
