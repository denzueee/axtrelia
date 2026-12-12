/** The drawn workflow: nodes on a canvas, and a panel to change the one you picked. */
import { useId, useState } from "react";

import {
  KINDS,
  KIND_HELP,
  KIND_WORD,
  has,
  isNode,
  kindWord,
  NODE_H,
  NODE_W,
  OPERATORS,
  SLOT_WORD,
  type Edge,
  type Kind,
  addNode,
  layout,
  removeNode,
  renameNode,
  setExit,
  setStart,
  slotsOf,
  target,
  textToValue,
  updateNode,
  valueToText,
} from "../lib/designer.ts";
import { type Definition, type Node, outline } from "../lib/workflows.ts";

interface Props {
  definition: Definition;
  onChange: (next: Definition) => void;
  /** Nodes the server said something about. */
  flagged: ReadonlySet<string>;
}

export function Designer({ definition, onChange, flagged }: Props) {
  const [picked, setPicked] = useState<string>();
  const nodes = definition.nodes ?? {};
  const selected = picked && has(nodes, picked) && isNode(nodes[picked]) ? picked : undefined;

  const add = (kind: Kind) => {
    const made = addNode(definition, kind);
    onChange(made.definition);
    setPicked(made.id);
  };

  return (
    <div className="designer">
      <div className="palette" role="group" aria-label="Add a node">
        {KINDS.map((kind) => (
          <button
            key={kind}
            type="button"
            className="button"
            title={KIND_HELP[kind]}
            onClick={() => add(kind)}
          >
            Add {KIND_WORD[kind].toLowerCase()}
          </button>
        ))}
      </div>
      <div className="split designer-body">
        <Canvas definition={definition} selected={selected} flagged={flagged} onPick={setPicked} />
        {selected ? (
          <NodePanel
            key={selected}
            id={selected}
            definition={definition}
            onChange={onChange}
            onRenamed={setPicked}
            onRemoved={() => setPicked(undefined)}
          />
        ) : (
          <aside className="card" aria-label="Node">
            <h2>Node</h2>
            <p className="help">
              {Object.keys(nodes).length === 0
                ? "Add a node to begin. The first one is where the workflow starts."
                : "Pick a node on the canvas to change what it does and where it goes next."}
            </p>
          </aside>
        )}
      </div>
    </div>
  );
}

function summaryOf(id: string, definition: Definition): string {
  return outline(definition).find((row) => row.id === id)?.summary ?? "";
}

function Canvas({
  definition,
  selected,
  flagged,
  onPick,
}: {
  definition: Definition;
  selected: string | undefined;
  flagged: ReadonlySet<string>;
  onPick: (id: string) => void;
}) {
  const { nodes, edges, width, height } = layout(definition);
  const at = new Map(nodes.map((n) => [n.id, n]));
  const arrow = useId();
  if (nodes.length === 0) return <div className="canvas canvas-empty">Nothing here yet.</div>;

  return (
    <div className="canvas" role="group" aria-label="Workflow canvas">
      <div className="canvas-inner" style={{ width, height }}>
        <svg width={width} height={height} aria-hidden="true" focusable="false">
          <defs>
            <marker
              id={arrow}
              viewBox="0 0 10 10"
              refX="9"
              refY="5"
              markerWidth="7"
              markerHeight="7"
              orient="auto"
            >
              <path d="M0 0L10 5L0 10z" className="edge-head" />
            </marker>
          </defs>
          {edges.map((edge) => {
            const from = at.get(edge.from)!;
            const to = at.get(edge.to)!;
            return (
              <Path
                key={`${edge.from}-${edge.slot}`}
                edge={edge}
                from={from}
                to={to}
                arrow={arrow}
              />
            );
          })}
        </svg>
        {nodes.map((placed, index) => {
          const node = definition.nodes[placed.id]!;
          const problem = flagged.has(placed.id);
          const about = `${arrow}-about-${index}`;
          const name = [
            `${kindWord(node)} ${placed.id}`,
            definition.start === placed.id ? "start" : "",
            placed.reached ? "" : "not reached",
            problem ? "needs attention" : "",
          ]
            .filter(Boolean)
            .join(", ");
          return (
            <button
              key={placed.id}
              type="button"
              className={[
                "canvas-node",
                `canvas-node-${node.type}`,
                placed.id === selected ? "is-selected" : "",
                problem ? "has-problem" : "",
                placed.reached ? "" : "not-reached",
              ].join(" ")}
              style={{ left: placed.x, top: placed.y, width: NODE_W, height: NODE_H }}
              aria-label={name}
              aria-describedby={about}
              aria-pressed={placed.id === selected}
              onClick={() => onPick(placed.id)}
            >
              <span className="flow-kind">{kindWord(node)}</span>
              <strong className="mono">{placed.id}</strong>
              {definition.start === placed.id && <span className="tag">Start</span>}
              {!placed.reached && <span className="tag">Not reached</span>}
              {problem && <span className="tag tag-danger">Needs attention</span>}
              <small id={about}>{summaryOf(placed.id, definition)}</small>
            </button>
          );
        })}
      </div>
    </div>
  );
}

function Path({
  edge,
  from,
  to,
  arrow,
}: {
  edge: Edge;
  from: { x: number; y: number };
  to: { x: number; y: number };
  arrow: string;
}) {
  const x1 = from.x + NODE_W / 2;
  const y1 = from.y + NODE_H;
  const x2 = to.x + NODE_W / 2;
  const y2 = to.y;
  const back = y2 <= from.y;
  const lift = back ? 60 : (y2 - y1) / 2;
  const d = back
    ? `M${x1} ${y1} C${x1 + NODE_W} ${y1 + lift}, ${x2 + NODE_W} ${y2 - lift}, ${x2} ${y2}`
    : `M${x1} ${y1} C${x1} ${y1 + lift}, ${x2} ${y2 - lift}, ${x2} ${y2}`;
  const label = edge.slot === "then" ? "yes" : edge.slot === "else" ? "no" : "";
  return (
    <g>
      <path d={d} className="edge" markerEnd={`url(#${arrow})`} />
      {label && (
        <text
          x={(x1 + x2) / 2 + (edge.slot === "then" ? -14 : 14)}
          y={y1 + 16}
          className="edge-label"
        >
          {label}
        </text>
      )}
    </g>
  );
}

function NodePanel({
  id,
  definition,
  onChange,
  onRenamed,
  onRemoved,
}: {
  id: string;
  definition: Definition;
  onChange: (next: Definition) => void;
  onRenamed: (id: string) => void;
  onRemoved: () => void;
}) {
  const node = definition.nodes[id]!;
  const [name, setName] = useState(id);
  const [nameProblem, setNameProblem] = useState<string>();
  const [confirming, setConfirming] = useState(false);
  const patch = (fields: Record<string, unknown>) => onChange(updateNode(definition, id, fields));
  const others = Object.keys(definition.nodes).filter((other) => other !== id);

  function rename() {
    const next = name.trim();
    const renamed = renameNode(definition, id, next);
    if (!renamed) {
      setNameProblem(next ? "That name is already used." : "Required.");
      return;
    }
    setNameProblem(undefined);
    // The same name changes nothing, so nothing is marked as edited.
    if (renamed !== definition) onChange(renamed);
    onRenamed(next);
  }

  return (
    <aside className="card node-panel" aria-label={`Node ${id}`}>
      <div className="card-head">
        <h2>
          {kindWord(node)} <span className="mono">{id}</span>
        </h2>
        {definition.start === id ? (
          <span className="tag">Start</span>
        ) : (
          <button
            type="button"
            className="button button-ghost"
            onClick={() => onChange(setStart(definition, id))}
          >
            Make this the start
          </button>
        )}
      </div>
      <p className="help">
        {Object.hasOwn(KIND_HELP, node.type)
          ? KIND_HELP[node.type]
          : "This step is not one the designer knows; edit it in the JSON tab."}
      </p>

      <div className="field">
        <label htmlFor="node-name">Name</label>
        <div className="pair">
          <input
            id="node-name"
            value={name}
            maxLength={60}
            aria-invalid={nameProblem ? true : undefined}
            aria-describedby={nameProblem ? "node-name-error" : undefined}
            onChange={(event) => setName(event.target.value)}
          />
          <button type="button" className="button" onClick={rename}>
            Rename
          </button>
        </div>
        {nameProblem && (
          <p className="error" id="node-name-error">
            {nameProblem}
          </p>
        )}
      </div>

      <Fields node={node} patch={patch} />

      {slotsOf(node).map((slot) => (
        <div className="field" key={slot}>
          <label htmlFor={`exit-${slot}`}>{SLOT_WORD[slot]}</label>
          <select
            id={`exit-${slot}`}
            value={target(node, slot) ?? ""}
            onChange={(event) =>
              onChange(setExit(definition, id, slot, event.target.value || undefined))
            }
          >
            <option value="">Nothing: the run ends here</option>
            {others.map((other) => (
              <option key={other} value={other}>
                {other}
              </option>
            ))}
          </select>
        </div>
      ))}

      <div className="actions">
        {confirming ? (
          <>
            <span>Delete {id}?</span>
            <button
              type="button"
              className="button button-danger"
              onClick={() => {
                onChange(removeNode(definition, id));
                onRemoved();
              }}
            >
              Delete the node
            </button>
            <button type="button" className="button" onClick={() => setConfirming(false)}>
              Keep it
            </button>
          </>
        ) : (
          <button type="button" className="button button-ghost" onClick={() => setConfirming(true)}>
            Delete node
          </button>
        )}
      </div>
    </aside>
  );
}

function Fields({ node, patch }: { node: Node; patch: (fields: Record<string, unknown>) => void }) {
  switch (node.type) {
    case "read_point":
      return (
        <>
          <Text label="Asset" value={node.asset ?? ""} onChange={(asset) => patch({ asset })} />
          <Text
            label="Data point"
            value={node.data_point ?? ""}
            onChange={(data_point) => patch({ data_point })}
          />
        </>
      );
    case "condition":
      return (
        <>
          <Value label="Compare" value={node.left} onChange={(left) => patch({ left })} />
          <div className="field">
            <label htmlFor="node-op">Operator</label>
            <select
              id="node-op"
              value={node.op}
              onChange={(event) => patch({ op: event.target.value })}
            >
              {OPERATORS.map(([op, word]) => (
                <option key={op} value={op}>
                  {word}
                </option>
              ))}
            </select>
          </div>
          <Value label="With" value={node.right} onChange={(right) => patch({ right })} />
        </>
      );
    case "map":
      return (
        <Json label="Output (JSON)" value={node.output} onChange={(output) => patch({ output })} />
      );
    case "call":
      return (
        <>
          <Text
            label="Connection"
            value={node.connection ?? ""}
            onChange={(connection) => patch({ connection })}
          />
          <Text
            label="Operation"
            value={node.operation ?? ""}
            onChange={(operation) => patch({ operation })}
          />
          <Json label="Input (JSON)" value={node.input} onChange={(input) => patch({ input })} />
        </>
      );
    case "notify":
      return (
        <>
          <Text
            label="Channel"
            value={node.channel ?? ""}
            onChange={(channel) => patch({ channel })}
          />
          <div className="field">
            <label htmlFor="node-text">Message</label>
            <textarea
              id="node-text"
              rows={3}
              value={node.text ?? ""}
              onChange={(event) => patch({ text: event.target.value })}
            />
            <p className="help">
              {"Write {{/read/value}} to put a value of the run in the message."}
            </p>
          </div>
        </>
      );
  }
}

function Text({
  label,
  value,
  onChange,
}: {
  label: string;
  value: string;
  onChange: (next: string) => void;
}) {
  const id = useId();
  return (
    <div className="field">
      <label htmlFor={id}>{label}</label>
      <input id={id} value={value} onChange={(event) => onChange(event.target.value)} />
    </div>
  );
}

/** A value or a pointer into the run: `/read/value`, `20`, `"text"`. */
function Value({
  label,
  value,
  onChange,
}: {
  label: string;
  value: unknown;
  onChange: (next: unknown) => void;
}) {
  const id = useId();
  const [text, setText] = useState(valueToText(value));
  return (
    <div className="field">
      <label htmlFor={id}>{label}</label>
      <input
        id={id}
        className="mono"
        value={text}
        onChange={(event) => {
          setText(event.target.value);
          onChange(textToValue(event.target.value));
        }}
      />
      <p className="help">
        A path such as /read/value points into the run; 20 or "text" is the value itself.
      </p>
    </div>
  );
}

/** JSON that is kept only while it is valid, so the definition never holds half-typed text. */
function Json({
  label,
  value,
  onChange,
}: {
  label: string;
  value: unknown;
  onChange: (next: unknown) => void;
}) {
  const id = useId();
  const [text, setText] = useState(JSON.stringify(value, null, 2));
  const [bad, setBad] = useState(false);
  return (
    <div className="field">
      <label htmlFor={id}>{label}</label>
      <textarea
        id={id}
        className="code"
        rows={6}
        spellCheck={false}
        value={text}
        aria-invalid={bad ? true : undefined}
        onChange={(event) => {
          setText(event.target.value);
          try {
            onChange(JSON.parse(event.target.value) as unknown);
            setBad(false);
          } catch {
            setBad(true);
          }
        }}
      />
      {bad && <p className="error">This is not valid JSON, so the last valid version is kept.</p>}
    </div>
  );
}
