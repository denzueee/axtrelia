/** A workflow as an ordered outline: what each node does and where it goes next. */
import { type Definition, outline } from "../lib/workflows.ts";

export function Flow({ definition, label }: { definition: Definition; label: string }) {
  const rows = outline(definition);
  if (rows.length === 0) return <p className="help">No nodes yet.</p>;
  return (
    <ol className="flow" aria-label={label}>
      {rows.map((row) => (
        <li key={row.id} className="flow-node">
          <span className="flow-kind">{row.kind}</span>
          <div>
            <strong className="mono">{row.id}</strong>
            <p className="help">{row.summary}</p>
            {row.goes.length === 0 ? (
              <p className="help flow-end">Ends here</p>
            ) : (
              <p className="help flow-goes">
                {row.goes.map((exit) => (
                  <span key={exit.to + (exit.why ?? "")}>
                    {exit.why ? `${exit.why}: ` : "then "}
                    <span className="mono">{exit.to}</span>{" "}
                  </span>
                ))}
              </p>
            )}
          </div>
        </li>
      ))}
    </ol>
  );
}
