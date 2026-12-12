/** Creates or changes a workflow. The server checks the definition and says what is wrong. */
import { type FormEvent, type KeyboardEvent, useEffect, useState } from "react";
import { Link, useNavigate, useParams } from "react-router";

import { Designer } from "../components/Designer.tsx";
import { Flow } from "../components/Flow.tsx";
import { useTenant } from "../components/Shell.tsx";
import { ErrorNotice, Loading, PageHead } from "../components/ui.tsx";
import { ApiError, type Issue } from "../lib/api.ts";
import { pick } from "../lib/devices.ts";
import { issueText } from "../lib/schema.ts";
import { useLoad } from "../lib/useLoad.ts";
import {
  type Definition,
  STARTER,
  type Workflow,
  projectApiPath,
  workflowsPath,
} from "../lib/workflows.ts";
import { useServices } from "../services.ts";

export function WorkflowForm() {
  const { api } = useServices();
  const { organization, project, environment } = useTenant();
  const { workflow: id } = useParams();
  const base = projectApiPath(organization.id, project.id);
  const load = useLoad(`${base}/workflows/${id ?? "new"}`, async () =>
    id ? pick(await api.get<Workflow[]>(`${base}/workflows`), id) : null,
  );

  if (load.error !== undefined) return <ErrorNotice error={load.error} onRetry={load.reload} />;
  if (load.data === undefined) return <Loading label="Loading the form" />;
  return (
    <Form
      key={id ?? "new"}
      base={base}
      workflow={load.data}
      back={workflowsPath(organization.id, project.id, environment.id)}
    />
  );
}

const pretty = (definition: Definition) => JSON.stringify(definition, null, 2);

/** `definition/nodes/check/then` read as `check › then`. */
function place(field: string | null): string {
  const parts = (field ?? "").split("/").slice(1);
  return parts[0] === "nodes" ? parts.slice(1).join(" › ") || "nodes" : parts.join(" › ");
}

/** The node a place in the definition belongs to: `definition/nodes/check/then` is `check`. */
function nodeOf(field: string | null): string[] {
  const parts = (field ?? "").split("/");
  return parts[1] === "nodes" && parts[2] ? [parts[2]] : [];
}

function Form({ base, workflow, back }: { base: string; workflow: Workflow | null; back: string }) {
  const { api } = useServices();
  const navigate = useNavigate();
  const [name, setName] = useState(workflow?.name ?? "");
  const [description, setDescription] = useState(workflow?.description ?? "");
  const [text, setText] = useState(pretty(workflow?.definition ?? STARTER));
  const [nameProblem, setNameProblem] = useState<string>();
  const [problems, setProblems] = useState<string[]>([]);
  const [flagged, setFlagged] = useState<ReadonlySet<string>>(new Set());
  const [tab, setTab] = useState<"designer" | "json">("designer");
  const [changed, setChanged] = useState(false);
  const [failure, setFailure] = useState<unknown>();
  const [busy, setBusy] = useState(false);

  let definition: Definition | undefined;
  try {
    definition = JSON.parse(text) as Definition;
  } catch {
    definition = undefined;
  }

  // Leaving the page with changes that were not saved asks first.
  useEffect(() => {
    if (!changed) return;
    const ask = (event: BeforeUnloadEvent) => event.preventDefault();
    window.addEventListener("beforeunload", ask);
    return () => window.removeEventListener("beforeunload", ask);
  }, [changed]);

  const edit = (next: string) => {
    setText(next);
    setChanged(true);
    // What the server said was about the text before this edit.
    setFlagged(new Set());
  };

  // Left and Right move between the tabs, as a tab list does.
  const move = (event: KeyboardEvent<HTMLButtonElement>) => {
    if (event.key !== "ArrowLeft" && event.key !== "ArrowRight") return;
    event.preventDefault();
    const next = tab === "designer" ? "json" : "designer";
    setTab(next);
    document.getElementById(`tab-${next}`)?.focus();
  };

  async function save(event: FormEvent) {
    event.preventDefault();
    setFailure(undefined);
    setProblems([]);
    setFlagged(new Set());
    setNameProblem(undefined);
    if (!name.trim()) {
      setNameProblem("Required.");
      return;
    }
    if (!definition) {
      setProblems(["This is not valid JSON."]);
      return;
    }
    setBusy(true);
    try {
      const body = { name: name.trim(), description: description.trim(), definition };
      if (workflow) await api.patch(`${base}/workflows/${workflow.id}`, body);
      else await api.post(`${base}/workflows`, body);
      setChanged(false);
      navigate(back);
      return;
    } catch (error) {
      if (error instanceof ApiError && error.details.length > 0) {
        const rest: Issue[] = [];
        for (const detail of error.details) {
          if (detail.field === "name") setNameProblem(issueText(detail.issue));
          else rest.push(detail);
        }
        setFlagged(new Set(rest.flatMap((d) => nodeOf(d.field))));
        setProblems(
          rest.map((d) => {
            const where = place(d.field);
            const what = d.issue.startsWith("malformed:") ? d.issue : issueText(d.issue);
            return where ? `${where}: ${what}` : what;
          }),
        );
      } else setFailure(error);
    }
    setBusy(false);
  }

  return (
    <>
      <PageHead
        title={workflow ? `Edit ${workflow.name}` : "New workflow"}
        subtitle="Nodes are named, so the same workflow runs in every environment of the project"
      >
        <Link className="button button-ghost" to={back}>
          Back to workflows
        </Link>
      </PageHead>
      <form className="card" onSubmit={(event) => void save(event)} noValidate>
        <div className="field">
          <label htmlFor="wf-name">
            Name<span className="required"> (required)</span>
          </label>
          <input
            id="wf-name"
            maxLength={100}
            value={name}
            aria-invalid={nameProblem ? true : undefined}
            aria-describedby={nameProblem ? "wf-name-error" : undefined}
            onChange={(event) => {
              setName(event.target.value);
              setChanged(true);
            }}
          />
          {nameProblem && (
            <p className="error" id="wf-name-error">
              {nameProblem}
            </p>
          )}
        </div>
        <div className="field">
          <label htmlFor="wf-description">Description</label>
          <textarea
            id="wf-description"
            rows={2}
            maxLength={500}
            value={description}
            onChange={(event) => {
              setDescription(event.target.value);
              setChanged(true);
            }}
          />
        </div>
        <div className="tabs" role="tablist" aria-label="How to edit the workflow">
          {(["designer", "json"] as const).map((which) => (
            <button
              key={which}
              type="button"
              role="tab"
              id={`tab-${which}`}
              aria-selected={tab === which}
              aria-controls={tab === which ? `panel-${which}` : undefined}
              tabIndex={tab === which ? 0 : -1}
              onKeyDown={move}
              onClick={() => setTab(which)}
            >
              {which === "designer" ? "Designer" : "JSON"}
            </button>
          ))}
        </div>
        {tab === "designer" ? (
          <div role="tabpanel" id="panel-designer" aria-labelledby="tab-designer">
            {definition && typeof definition === "object" ? (
              <Designer
                definition={definition}
                flagged={flagged}
                onChange={(next) => edit(pretty(next))}
              />
            ) : (
              <p className="help">
                The definition is not valid JSON, so it cannot be drawn. Fix it in the JSON tab.
              </p>
            )}
          </div>
        ) : (
          <div className="split" role="tabpanel" id="panel-json" aria-labelledby="tab-json">
            <div className="field">
              <label htmlFor="wf-definition">Definition (JSON)</label>
              <textarea
                id="wf-definition"
                className="code"
                rows={22}
                spellCheck={false}
                value={text}
                aria-invalid={problems.length > 0 ? true : undefined}
                aria-describedby={problems.length > 0 ? "wf-definition-errors" : undefined}
                onChange={(event) => edit(event.target.value)}
              />
            </div>
            <div>
              <h2>Flow</h2>
              {definition && typeof definition === "object" ? (
                <Flow definition={definition} label="Flow of this definition" />
              ) : (
                <p className="help">The flow shows once the JSON is valid.</p>
              )}
            </div>
          </div>
        )}
        {problems.length > 0 && (
          <div className="notice notice-danger" role="alert" id="wf-definition-errors">
            <strong>This workflow cannot run yet:</strong>
            <ul>
              {problems.map((problem) => (
                <li key={problem}>{problem}</li>
              ))}
            </ul>
          </div>
        )}
        {failure !== undefined && <ErrorNotice error={failure} />}
        <div className="actions">
          <button type="submit" className="button button-primary" disabled={busy}>
            {busy ? "Saving…" : "Save"}
          </button>
        </div>
      </form>
    </>
  );
}
