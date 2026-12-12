import { describe, expect, test } from "vitest";

import {
  NODE_H,
  NODE_W,
  addNode,
  freeId,
  layout,
  removeNode,
  renameNode,
  setExit,
  setStart,
  textToValue,
  updateNode,
  valueToText,
} from "./designer.ts";
import type { Definition } from "./workflows.ts";

const chain: Definition = {
  start: "read",
  nodes: {
    read: { type: "read_point", asset: "A", data_point: "P", next: "check" },
    check: {
      type: "condition",
      left: { $ref: "/read/value" },
      op: "gt",
      right: 20,
      then: "tell",
      else: "log",
    },
    tell: { type: "notify", channel: "Ops", text: "hot" },
    log: { type: "map", output: {} },
  },
};

describe("adding and removing nodes", () => {
  test("the first node of an empty workflow is where it starts", () => {
    const { definition, id } = addNode({ start: "", nodes: {} }, "read_point");
    expect(id).toBe("read");
    expect(definition.start).toBe("read");
    expect(definition.nodes.read).toEqual({ type: "read_point", asset: "", data_point: "" });
  });

  test("a later node keeps the start and gets a free name", () => {
    const first = addNode({ start: "", nodes: {} }, "read_point").definition;
    const second = addNode(first, "read_point");
    expect(second.id).toBe("read_2");
    expect(second.definition.start).toBe("read");
    expect(freeId(second.definition, "read")).toBe("read_3");
  });

  test("removing a node removes every way into it and leaves the rest alone", () => {
    const after = removeNode(chain, "tell");
    expect(Object.keys(after.nodes)).toEqual(["read", "check", "log"]);
    const check = after.nodes.check!;
    expect("then" in check).toBe(false);
    expect(check).toMatchObject({ else: "log" });
    // The original is not touched.
    expect(chain.nodes.check).toMatchObject({ then: "tell" });
  });

  test("removing the start moves it to another node, and to nothing when none is left", () => {
    expect(removeNode(chain, "read").start).toBe("check");
    expect(removeNode({ start: "a", nodes: { a: { type: "map", output: {} } } }, "a").start).toBe(
      "",
    );
  });
});

describe("renaming", () => {
  test("changes the name everywhere it is used", () => {
    const after = renameNode(chain, "check", "too_hot")!;
    expect(Object.keys(after.nodes)).toContain("too_hot");
    expect(after.nodes.read).toMatchObject({ next: "too_hot" });
    expect(renameNode(chain, "read", "start_here")!.start).toBe("start_here");
  });

  test("follows the rename into the pointers that name the node", () => {
    const wired = {
      start: "read",
      nodes: {
        read: { type: "read_point", asset: "A", data_point: "P", next: "tell" },
        tell: {
          type: "notify",
          channel: "Ops",
          text: "now {{/read/value}} of {{ /read/unit }}, not {{/reader/value}}",
          input: { value: { $ref: "/read/value" }, other: [{ $ref: "/reader" }] },
        },
      },
    } as unknown as Definition;

    const after = renameNode(wired, "read", "temp/1")!;
    expect(after.nodes["tell"]).toMatchObject({
      text: "now {{/temp~11/value}} of {{ /temp~11/unit }}, not {{/reader/value}}",
      input: { value: { $ref: "/temp~11/value" }, other: [{ $ref: "/reader" }] },
    });
  });

  test("refuses a name that is empty or already used", () => {
    expect(renameNode(chain, "check", "")).toBeUndefined();
    expect(renameNode(chain, "check", "tell")).toBeUndefined();
    expect(renameNode(chain, "check", "check")).toBe(chain);
  });
});

describe("exits and fields", () => {
  test("points a slot at a node, or clears it", () => {
    const pointed = setExit(chain, "tell", "next", "log");
    expect(pointed.nodes.tell).toMatchObject({ next: "log" });
    const cleared = setExit(pointed, "tell", "next", undefined);
    expect("next" in cleared.nodes.tell!).toBe(false);
    expect(setExit(chain, "nobody", "next", "log")).toBe(chain);
  });

  test("changes the fields of a node but never its kind", () => {
    const after = updateNode(chain, "tell", { channel: "Night shift", type: "call" });
    expect(after.nodes.tell).toEqual({ type: "notify", channel: "Night shift", text: "hot" });
  });

  test("the start can only be a node that exists", () => {
    expect(setStart(chain, "log").start).toBe("log");
    expect(setStart(chain, "nobody")).toBe(chain);
  });
});

describe("values as they are typed", () => {
  test("a path is a pointer, a number or quoted text is a value, other text is text", () => {
    expect(textToValue("/read/value")).toEqual({ $ref: "/read/value" });
    expect(textToValue(" 20 ")).toBe(20);
    expect(textToValue('"/x"')).toBe("/x");
    expect(textToValue("true")).toBe(true);
    expect(textToValue("high")).toBe("high");
  });

  test("and back again", () => {
    for (const value of [{ $ref: "/read/value" }, 20, "high", true, null]) {
      expect(textToValue(valueToText(value))).toEqual(value);
    }
    expect(valueToText({ $ref: "/read/value" })).toBe("/read/value");
  });
});

describe("layout", () => {
  test("puts each node one row below the one that leads to it", () => {
    const { nodes, edges } = layout(chain);
    const at = Object.fromEntries(nodes.map((n) => [n.id, n]));
    expect(at.read!.y).toBe(0);
    expect(at.check!.y).toBe(NODE_H + 52);
    expect(at.tell!.y).toBe(at.log!.y);
    expect(at.tell!.y).toBeGreaterThan(at.check!.y);
    expect(at.tell!.x).toBeLessThan(at.log!.x);
    expect(edges.map((e) => `${e.from}>${e.to}:${e.slot}`)).toEqual([
      "read>check:next",
      "check>tell:then",
      "check>log:else",
    ]);
  });

  test("centres a narrow row under a wide one and sizes the canvas to fit", () => {
    const { nodes, width, height } = layout(chain);
    const read = nodes.find((n) => n.id === "read")!;
    expect(read.x).toBe((width - NODE_W) / 2);
    expect(height).toBe(3 * NODE_H + 2 * 52);
  });

  test("a node that nothing leads to goes in a row of its own and is marked", () => {
    const { nodes } = layout({
      ...chain,
      nodes: { ...chain.nodes, loose: { type: "map", output: {} } },
    });
    const loose = nodes.find((n) => n.id === "loose")!;
    expect(loose.reached).toBe(false);
    expect(loose.y).toBeGreaterThan(Math.max(...nodes.filter((n) => n.reached).map((n) => n.y)));
  });

  test("draws what it can of a definition typed by hand", () => {
    const odd = {
      start: "a",
      nodes: { a: { type: "map", output: {}, next: "constructor" }, b: null, c: "text" },
    } as unknown as Definition;
    const { nodes, edges } = layout(odd);
    expect(nodes.map((n) => n.id)).toEqual(["a"]);
    expect(edges).toEqual([]);
  });

  test("does not loop on a cycle and ignores exits to nodes that are not there", () => {
    const cyclic: Definition = {
      start: "a",
      nodes: {
        a: { type: "map", output: {}, next: "b" },
        b: { type: "map", output: {}, next: "a" },
        c: { type: "map", output: {}, next: "nowhere" },
      },
    };
    const { nodes, edges } = layout(cyclic);
    expect(nodes).toHaveLength(3);
    expect(edges.map((e) => e.to)).toEqual(["b", "a"]);
  });

  test("an empty definition, or a start that is not a node, still lays out", () => {
    expect(layout({ start: "", nodes: {} })).toMatchObject({ nodes: [], edges: [], height: 0 });
    const odd = layout({ start: "gone", nodes: { a: { type: "map", output: {} } } });
    expect(odd.nodes).toEqual([{ id: "a", x: 0, y: 0, reached: false }]);
  });
});
