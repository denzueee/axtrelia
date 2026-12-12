/** Workflows and their runs, in the shapes the API sends. */

export interface Failure {
  class: string;
  message: string;
}

export type Status = "running" | "succeeded" | "failed";

export type Node =
  | { type: "read_point"; asset: string; data_point: string; next?: string }
  | { type: "condition"; left: unknown; op: string; right: unknown; then?: string; else?: string }
  | { type: "map"; output: unknown; next?: string }
  | { type: "call"; connection: string; operation: string; input: unknown; next?: string }
  | { type: "notify"; channel: string; text: string; next?: string };

export interface Definition {
  start: string;
  nodes: Record<string, Node>;
}

export interface Workflow {
  id: string;
  project_id: string;
  name: string;
  description: string;
  definition: Definition;
}

export interface Execution {
  id: string;
  environment_id: string;
  workflow_id: string;
  /** The deployed version it ran, or null when it ran the draft. */
  version: number | null;
  status: Status;
  input: Record<string, unknown>;
  idempotency_key: string | null;
  error: Failure | null;
  started_at: string | null;
  finished_at: string | null;
}

export interface Step {
  node: string;
  status: Status;
  attempt: number;
  input: unknown;
  output: unknown;
  error: Failure | null;
  started_at: string | null;
  finished_at: string | null;
}

export interface ExecutionDetail extends Execution {
  steps: Step[];
}

export interface Started {
  execution: Execution;
  created: boolean;
}

export const projectApiPath = (organization: string, project: string) =>
  `/organizations/${organization}/projects/${project}`;

export const workflowsPath = (organization: string, project: string, environment: string) =>
  `/o/${organization}/p/${project}/e/${environment}/workflows`;

export const runsPath = (organization: string, project: string, environment: string) =>
  `/o/${organization}/p/${project}/e/${environment}/runs`;

/** What a new workflow starts from: the shape of a definition, to be changed. */
export const STARTER: Definition = {
  start: "read",
  nodes: {
    read: {
      type: "read_point",
      asset: "Chiller 1",
      data_point: "Supply temperature",
      next: "check",
    },
    check: {
      type: "condition",
      left: { $ref: "/read/value" },
      op: "gt",
      right: { $ref: "/input/limit" },
      then: "tell",
    },
    tell: {
      type: "call",
      connection: "Service desk",
      operation: "send",
      input: { method: "POST", path: "/tickets", body: { temperature: { $ref: "/read/value" } } },
    },
  },
};

export interface Row {
  id: string;
  kind: string;
  summary: string;
  /** Where it goes next, with the reason when there is more than one way. */
  goes: { to: string; why?: string }[];
}

const KINDS: Record<Node["type"], string> = {
  read_point: "Read",
  condition: "Decide",
  map: "Shape",
  call: "Call",
  notify: "Notify",
};

function summary(node: Node): string {
  switch (node.type) {
    case "read_point":
      return `${node.asset} / ${node.data_point}`;
    case "condition":
      return `${show(node.left)} ${node.op} ${show(node.right)}`;
    case "map":
      return "Builds a new value";
    case "call":
      return `${node.connection} · ${node.operation}`;
    case "notify":
      return `${node.channel} · ${node.text}`;
  }
}

function show(value: unknown): string {
  if (typeof value === "object" && value !== null && "$ref" in value) {
    return String((value as { $ref: unknown }).$ref);
  }
  return JSON.stringify(value);
}

/**
 * The nodes in the order a run meets them, from the start along the first way out of each,
 * then whatever is left. A definition the server refused may not hold together; this reads
 * what is there and never throws.
 */
export function outline(definition: Definition): Row[] {
  // Only what is an object is a node; the server says what is wrong with the rest.
  const nodes = Object.fromEntries(
    Object.entries(definition.nodes ?? {}).filter(
      ([, node]) => typeof node === "object" && node !== null && !Array.isArray(node),
    ),
  );
  const seen = new Set<string>();
  const order: string[] = [];
  const queue = [definition.start];
  while (queue.length > 0) {
    const id = queue.shift()!;
    if (seen.has(id) || !Object.hasOwn(nodes, id)) continue;
    seen.add(id);
    order.push(id);
    queue.push(...exits(nodes[id]!).map((exit) => exit.to));
  }
  for (const id of Object.keys(nodes)) if (!seen.has(id)) order.push(id);
  return order.map((id) => {
    const node = nodes[id]!;
    return { id, kind: KINDS[node.type] ?? node.type, summary: summary(node), goes: exits(node) };
  });
}

function exits(node: Node): { to: string; why?: string }[] {
  if (node.type === "condition") {
    return [
      ...(node.then ? [{ to: node.then, why: "if true" }] : []),
      ...(node.else ? [{ to: node.else, why: "otherwise" }] : []),
    ];
  }
  return node.next ? [{ to: node.next }] : [];
}

/** A moment as the person reads it: date and time to the second, or a dash. */
export function when(stamp: string | null): string {
  if (!stamp) return "—";
  return stamp.replace("T", " ").replace(/\.\d+Z$|Z$/, "");
}

/** How long a run took, once it has finished. */
export function took(from: string | null, to: string | null): string {
  if (!from || !to) return "—";
  const ms = Date.parse(to) - Date.parse(from);
  if (Number.isNaN(ms) || ms < 0) return "—";
  return ms < 1000 ? `${ms} ms` : `${(ms / 1000).toFixed(1)} s`;
}

export const STATUS_TONE = { running: "info", succeeded: "ok", failed: "danger" } as const;
export const STATUS_WORD = {
  running: "Running",
  succeeded: "Succeeded",
  failed: "Failed",
} as const;
