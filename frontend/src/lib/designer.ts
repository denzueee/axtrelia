/**
 * What the workflow designer does to a definition, as functions that return a new one. The
 * screen holds no state of its own about the graph: the definition is the only truth, and the
 * server decides whether it can run.
 */
import type { Definition, Node } from "./workflows.ts";

export type Kind = Node["type"];
export type Slot = "next" | "then" | "else";

export const KIND_WORD: Record<Kind, string> = {
  read_point: "Read",
  condition: "Decide",
  map: "Shape",
  call: "Call",
  notify: "Notify",
};

export const KIND_HELP: Record<Kind, string> = {
  read_point: "Reads a data point of a device.",
  condition: "Goes one way or the other, depending on a comparison.",
  map: "Builds a new value from what the run has so far.",
  call: "Calls an operation of a connection, such as a business system.",
  notify: "Sends a message through a notification channel.",
};

export const KINDS = Object.keys(KIND_WORD) as Kind[];

/** The ways out of a node: one, or two for a decision. */
export const slotsOf = (node: Node): Slot[] =>
  node.type === "condition" ? ["then", "else"] : ["next"];

export const SLOT_WORD: Record<Slot, string> = {
  next: "Then go to",
  then: "If true, go to",
  else: "Otherwise, go to",
};

export const OPERATORS = [
  ["eq", "is equal to"],
  ["ne", "is not equal to"],
  ["gt", "is greater than"],
  ["gte", "is at least"],
  ["lt", "is less than"],
  ["lte", "is at most"],
] as const;

/** Where a node goes through one slot, if anywhere. */
export function target(node: Node, slot: Slot): string | undefined {
  return (node as Record<string, unknown>)[slot] as string | undefined;
}

/** The same node with a slot pointing at `to`, or without that slot when `to` is empty. */
function pointed(node: Node, slot: Slot, to: string | undefined): Node {
  const rest = Object.entries(node).filter(([key]) => key !== slot);
  return Object.fromEntries(to ? [...rest, [slot, to]] : rest) as unknown as Node;
}

const blank = (kind: Kind): Node => {
  switch (kind) {
    case "read_point":
      return { type: "read_point", asset: "", data_point: "" };
    case "condition":
      return { type: "condition", left: { $ref: "/input/value" }, op: "gt", right: 0 };
    case "map":
      return { type: "map", output: {} };
    case "call":
      return {
        type: "call",
        connection: "",
        operation: "send",
        input: { method: "POST", path: "/" },
      };
    case "notify":
      return { type: "notify", channel: "", text: "" };
  }
};

const BASE: Record<Kind, string> = {
  read_point: "read",
  condition: "check",
  map: "shape",
  call: "call",
  notify: "notify",
};

/** `base`, or `base_2`, `base_3`… the first that no node uses. */
export function freeId(definition: Definition, base: string): string {
  const taken = definition.nodes ?? {};
  if (!(base in taken)) return base;
  for (let n = 2; ; n++) if (!(`${base}_${n}` in taken)) return `${base}_${n}`;
}

/** Adds a node of this kind. The first node of a workflow is where it starts. */
export function addNode(
  definition: Definition,
  kind: Kind,
): { definition: Definition; id: string } {
  const id = freeId(definition, BASE[kind]);
  const nodes = { ...definition.nodes, [id]: blank(kind) };
  const start =
    definition.start && definition.start in (definition.nodes ?? {}) ? definition.start : id;
  return { definition: { ...definition, start, nodes }, id };
}

/** Removes a node and every way into it. The start moves to another node when it was this one. */
export function removeNode(definition: Definition, id: string): Definition {
  const nodes: Record<string, Node> = {};
  for (const [other, node] of Object.entries(definition.nodes ?? {})) {
    if (other === id) continue;
    let next = node;
    for (const slot of slotsOf(node))
      if (target(node, slot) === id) next = pointed(next, slot, undefined);
    nodes[other] = next;
  }
  const start = definition.start === id ? (Object.keys(nodes)[0] ?? "") : definition.start;
  return { ...definition, start, nodes };
}

/** A new name for a node, in every place that names it. Refused when the name is used. */
export function renameNode(
  definition: Definition,
  from: string,
  to: string,
): Definition | undefined {
  if (to === from) return definition;
  if (!to || to in (definition.nodes ?? {})) return undefined;
  const nodes: Record<string, Node> = {};
  for (const [id, node] of Object.entries(definition.nodes ?? {})) {
    let next = node;
    for (const slot of slotsOf(node))
      if (target(node, slot) === from) next = pointed(next, slot, to);
    nodes[id === from ? to : id] = next;
  }
  return { ...definition, start: definition.start === from ? to : definition.start, nodes };
}

export function setExit(
  definition: Definition,
  id: string,
  slot: Slot,
  to: string | undefined,
): Definition {
  const node = definition.nodes[id];
  if (!node) return definition;
  return { ...definition, nodes: { ...definition.nodes, [id]: pointed(node, slot, to) } };
}

export function setStart(definition: Definition, id: string): Definition {
  return id in (definition.nodes ?? {}) ? { ...definition, start: id } : definition;
}

/** Changes fields of one node; the kind cannot be changed this way. */
export function updateNode(
  definition: Definition,
  id: string,
  patch: Record<string, unknown>,
): Definition {
  const node = definition.nodes[id];
  if (!node) return definition;
  return {
    ...definition,
    nodes: { ...definition.nodes, [id]: { ...node, ...patch, type: node.type } as Node },
  };
}

/** A value as it is typed in a field: a pointer into the run reads `/read/value`. */
export function valueToText(value: unknown): string {
  if (typeof value === "object" && value !== null && "$ref" in value) {
    return String((value as { $ref: unknown }).$ref);
  }
  return JSON.stringify(value) ?? "";
}

/** The other way: `/read/value` is a pointer, `20` and `"text"` are values, other text is text. */
export function textToValue(text: string): unknown {
  const trimmed = text.trim();
  if (trimmed.startsWith("/")) return { $ref: trimmed };
  try {
    return JSON.parse(trimmed) as unknown;
  } catch {
    return trimmed;
  }
}

export const NODE_W = 196;
export const NODE_H = 68;
const GAP_X = 36;
const GAP_Y = 52;

export interface Placed {
  id: string;
  x: number;
  y: number;
  /** False for a node that no path from the start reaches. */
  reached: boolean;
}

export interface Edge {
  from: string;
  to: string;
  slot: Slot;
}

export interface Layout {
  nodes: Placed[];
  edges: Edge[];
  width: number;
  height: number;
}

/**
 * Rows by distance from the start, in the order the nodes were met. Nodes nothing leads to go in
 * a row of their own below the rest. Never throws on a definition that does not hold together.
 */
export function layout(definition: Definition): Layout {
  const nodes = definition.nodes ?? {};
  const edges: Edge[] = [];
  for (const [from, node] of Object.entries(nodes)) {
    for (const slot of slotsOf(node)) {
      const to = target(node, slot);
      if (to && to in nodes) edges.push({ from, to, slot });
    }
  }
  const depth = new Map<string, number>();
  const queue: string[] = [];
  if (definition.start in nodes) {
    depth.set(definition.start, 0);
    queue.push(definition.start);
  }
  while (queue.length > 0) {
    const id = queue.shift()!;
    for (const edge of edges) {
      if (edge.from === id && !depth.has(edge.to)) {
        depth.set(edge.to, depth.get(id)! + 1);
        queue.push(edge.to);
      }
    }
  }
  const last = Math.max(-1, ...depth.values());
  const rows: Placed[][] = [];
  const place = (id: string, row: number, reached: boolean) => {
    (rows[row] ??= []).push({ id, x: 0, y: 0, reached });
  };
  for (const id of [...depth.keys()].sort((a, b) => depth.get(a)! - depth.get(b)!)) {
    place(id, depth.get(id)!, true);
  }
  for (const id of Object.keys(nodes)) if (!depth.has(id)) place(id, last + 1, false);

  const widest = Math.max(1, ...rows.map((row) => row?.length ?? 0));
  const width = widest * NODE_W + (widest - 1) * GAP_X;
  const placed: Placed[] = [];
  rows.forEach((row, index) => {
    if (!row) return;
    const used = row.length * NODE_W + (row.length - 1) * GAP_X;
    row.forEach((item, column) => {
      placed.push({
        ...item,
        x: (width - used) / 2 + column * (NODE_W + GAP_X),
        y: index * (NODE_H + GAP_Y),
      });
    });
  });
  const count = rows.filter(Boolean).length;
  return { nodes: placed, edges, width, height: Math.max(0, count * NODE_H + (count - 1) * GAP_Y) };
}
