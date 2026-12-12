/** What the dashboard says about an environment, worked out from the lists the API already has. */
import type { Deployment } from "./deployments.ts";
import type { Delivery } from "./notifications.ts";
import { type Runtime, healthOf, runtimesPath } from "./runtimes.ts";
import { deploymentsPath } from "./deployments.ts";
import { notificationsPath } from "./notifications.ts";
import { type Execution, type Workflow, runsPath } from "./workflows.ts";

export interface Where {
  organization: string;
  project: string;
  environment: string;
}

/** Something a person should look at, with where to go to deal with it. */
export interface Attention {
  id: string;
  tone: "danger" | "warn";
  title: string;
  detail: string;
  to: string;
}

export interface Facts {
  runs: Execution[];
  workflows: Workflow[];
  deployments: Deployment[];
  deliveries: Delivery[];
  runtimes: Runtime[];
}

const at = (where: Where, path: (o: string, p: string, e: string) => string) =>
  path(where.organization, where.project, where.environment);

/** Only recent history counts: an old failure is not news. */
const RECENT = 20;

/** Failures first, then what waits; within each, newest first as the lists arrive. */
export function attentionOf(facts: Facts, where: Where, now: Date): Attention[] {
  const name = (id: string) => facts.workflows.find((w) => w.id === id)?.name ?? "A workflow";
  const found: Attention[] = [];
  for (const run of facts.runs.slice(0, RECENT)) {
    if (run.status !== "failed") continue;
    found.push({
      id: `run-${run.id}`,
      tone: "danger",
      title: `${name(run.workflow_id)} failed`,
      detail: run.error?.message ?? "A step could not be done.",
      to: `${at(where, runsPath)}/${run.id}`,
    });
  }
  for (const runtime of facts.runtimes) {
    if (runtime.status === "active" && healthOf(runtime, now).word === "Offline") {
      found.push({
        id: `offline-${runtime.id}`,
        tone: "danger",
        title: `${runtime.name} is offline`,
        detail:
          runtime.buffered > 0
            ? `${runtime.buffered} readings wait on the device until it is back.`
            : "It has not been heard from for a while.",
        to: at(where, runtimesPath),
      });
    }
    if (runtime.dropped > 0) {
      found.push({
        id: `dropped-${runtime.id}`,
        tone: "danger",
        title: `${runtime.name} dropped readings`,
        detail: `${runtime.dropped} readings were let go because its buffer was full.`,
        to: at(where, runtimesPath),
      });
    }
  }
  for (const delivery of facts.deliveries.slice(0, RECENT)) {
    if (delivery.state !== "failed") continue;
    found.push({
      id: `delivery-${delivery.id}`,
      tone: "danger",
      title: "A message was not sent",
      detail: delivery.error?.message ?? "The provider refused it.",
      to: at(where, notificationsPath),
    });
  }
  for (const deployment of facts.deployments) {
    if (deployment.status !== "pending_approval") continue;
    found.push({
      id: `approval-${deployment.id}`,
      tone: "warn",
      title: `Version ${deployment.version} of ${name(deployment.workflow_id)} waits for approval`,
      detail: "Someone other than the person who asked has to decide.",
      to: at(where, deploymentsPath),
    });
  }
  return found;
}

export interface Counts {
  runtimesOnline: number;
  runtimes: number;
  recentSucceeded: number;
  recentFailed: number;
  recentRunning: number;
  live: number;
}

export function countsOf(facts: Facts, now: Date): Counts {
  const recent = facts.runs.slice(0, RECENT);
  const active = facts.runtimes.filter((r) => r.status === "active");
  return {
    runtimes: active.length,
    runtimesOnline: active.filter((r) => healthOf(r, now).word === "Online").length,
    recentSucceeded: recent.filter((r) => r.status === "succeeded").length,
    recentFailed: recent.filter((r) => r.status === "failed").length,
    recentRunning: recent.filter((r) => r.status === "running").length,
    live: facts.deployments.filter((d) => d.status === "active").length,
  };
}

export const dashboardPath = (organization: string, project: string, environment: string) =>
  `/o/${organization}/p/${project}/e/${environment}/dashboard`;
