import type { Definition } from "./workflows.ts";

/** Versions of a workflow, and which of them runs in an environment. */

export type DeploymentStatus =
  "pending_approval" | "active" | "superseded" | "rejected" | "rolled_back";

/** A draft kept as it was: it never changes after this. */
export interface Version {
  id: string;
  workflow_id: string;
  number: number;
  definition: Definition;
  note: string;
  created_by: string | null;
  created_at: string | null;
}

/** One request to run a version in an environment, and what became of it. */
export interface Deployment {
  id: string;
  environment_id: string;
  workflow_id: string;
  version: number;
  status: DeploymentStatus;
  requested_by: string | null;
  decided_by: string | null;
  note: string | null;
  rollback_of: string | null;
  requested_at: string | null;
  decided_at: string | null;
}

export const STATUS_TONE = {
  pending_approval: "warn",
  active: "ok",
  superseded: "info",
  rejected: "danger",
  rolled_back: "info",
} as const;

export const STATUS_WORD = {
  pending_approval: "Waits for approval",
  active: "Live",
  superseded: "Replaced",
  rejected: "Rejected",
  rolled_back: "Rolled back",
} as const;

export const deploymentsPath = (organization: string, project: string, environment: string) =>
  `/o/${organization}/p/${project}/e/${environment}/deployments`;

/** The deployment that decides what runs, and the one that waits, for one workflow. */
export function stateOf(deployments: Deployment[], workflow: string) {
  const mine = deployments.filter((d) => d.workflow_id === workflow);
  return {
    live: mine.find((d) => d.status === "active"),
    waiting: mine.find((d) => d.status === "pending_approval"),
    history: mine,
  };
}
