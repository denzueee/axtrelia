/** The workflows of a project, and starting a run of one in the environment you are in. */
import { type FormEvent, useState } from "react";
import { Link, useNavigate } from "react-router";

import { Flow } from "../components/Flow.tsx";
import { useTenant } from "../components/Shell.tsx";
import { ErrorNotice, Loading, PageHead } from "../components/ui.tsx";
import { ApiError } from "../lib/api.ts";
import { issueText } from "../lib/schema.ts";
import { useLoad } from "../lib/useLoad.ts";
import { environmentApiPath } from "../lib/devices.ts";
import { type Started, type Workflow, projectApiPath, runsPath } from "../lib/workflows.ts";
import { useServices } from "../services.ts";

export function Workflows() {
  const { api } = useServices();
  const { organization, project, environment } = useTenant();
  const base = projectApiPath(organization.id, project.id);
  const load = useLoad(base, () => api.get<Workflow[]>(`${base}/workflows`));

  return (
    <>
      <PageHead
        title="Workflows"
        subtitle={`What ${project.name} does with what it reads. A run happens in ${environment.name}.`}
      >
        <Link className="button button-primary" to="new">
          New workflow
        </Link>
      </PageHead>
      {load.error !== undefined && <ErrorNotice error={load.error} onRetry={load.reload} />}
      {!load.data && load.error === undefined && <Loading label="Loading workflows" />}
      {load.data?.length === 0 && (
        <div className="card empty">
          <h2>No workflows yet</h2>
          <p>
            A workflow reads a data point, decides, and calls another system. It is saved only if it
            can run.
          </p>
          <Link className="button button-primary" to="new">
            Create the first workflow
          </Link>
        </div>
      )}
      <ul className="cards cards-wide">
        {load.data?.map((workflow) => (
          <WorkflowCard key={workflow.id} workflow={workflow} onChanged={load.reload} />
        ))}
      </ul>
    </>
  );
}

function WorkflowCard({ workflow, onChanged }: { workflow: Workflow; onChanged: () => void }) {
  const { api } = useServices();
  const { organization, project, environment } = useTenant();
  const navigate = useNavigate();
  const [mode, setMode] = useState<"run" | "delete">();
  const [input, setInput] = useState('{\n  "limit": 20\n}');
  const [problem, setProblem] = useState<string>();
  const [failure, setFailure] = useState<unknown>();
  const [busy, setBusy] = useState(false);

  async function run(event: FormEvent) {
    event.preventDefault();
    setFailure(undefined);
    let parsed: unknown;
    try {
      parsed = JSON.parse(input.trim() === "" ? "{}" : input);
    } catch {
      setProblem("This is not valid JSON.");
      return;
    }
    if (typeof parsed !== "object" || parsed === null || Array.isArray(parsed)) {
      setProblem(issueText("must_be_an_object"));
      return;
    }
    setProblem(undefined);
    setBusy(true);
    try {
      const env = environmentApiPath(organization.id, project.id, environment.id);
      const started = await api.post<Started>(`${env}/workflows/${workflow.id}/run`, {
        input: parsed,
      });
      navigate(`${runsPath(organization.id, project.id, environment.id)}/${started.execution.id}`);
      return;
    } catch (error) {
      const named = error instanceof ApiError && error.details.find((d) => d.field === "input");
      if (named) setProblem(issueText(named.issue));
      else setFailure(error);
    }
    setBusy(false);
  }

  async function remove() {
    setFailure(undefined);
    try {
      await api.delete(`${projectApiPath(organization.id, project.id)}/workflows/${workflow.id}`);
      onChanged();
    } catch (error) {
      setFailure(error);
    }
  }

  return (
    <li className="card" aria-label={workflow.name}>
      <div className="card-head">
        <div>
          <h2>{workflow.name}</h2>
          {workflow.description && <p className="help">{workflow.description}</p>}
        </div>
        <div className="actions">
          <button type="button" className="button button-primary" onClick={() => setMode("run")}>
            Run in {environment.name}
          </button>
          <Link className="button" to={workflow.id}>
            Edit
          </Link>
        </div>
      </div>
      <Flow definition={workflow.definition} label={`Steps of ${workflow.name}`} />

      {mode === "run" && (
        <form className="runform" onSubmit={(event) => void run(event)} noValidate>
          <div className="field">
            <label htmlFor={`input-${workflow.id}`}>Input for this run (JSON object)</label>
            <textarea
              id={`input-${workflow.id}`}
              className="code"
              rows={4}
              spellCheck={false}
              value={input}
              aria-invalid={problem ? true : undefined}
              aria-describedby={problem ? `input-${workflow.id}-error` : undefined}
              onChange={(event) => setInput(event.target.value)}
            />
            {problem && (
              <p className="error" id={`input-${workflow.id}-error`}>
                {problem}
              </p>
            )}
          </div>
          <div className="actions">
            <button type="submit" className="button button-primary" disabled={busy}>
              {busy ? "Starting…" : "Start run"}
            </button>
            <button type="button" className="button" onClick={() => setMode(undefined)}>
              Cancel
            </button>
          </div>
        </form>
      )}
      {failure !== undefined && <ErrorNotice error={failure} />}
      <div className="actions">
        {mode === "delete" ? (
          <>
            <span>
              Delete {workflow.name}? Its runs go with it; the audit log keeps what happened.
            </span>
            <button type="button" className="button button-danger" onClick={() => void remove()}>
              Delete it
            </button>
            <button type="button" className="button" onClick={() => setMode(undefined)}>
              Keep it
            </button>
          </>
        ) : (
          <button
            type="button"
            className="button button-ghost"
            aria-label={`Delete ${workflow.name}`}
            onClick={() => setMode("delete")}
          >
            Delete workflow
          </button>
        )}
      </div>
    </li>
  );
}
