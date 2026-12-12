/** The runs of an environment, newest first, and one run with every step it took. */
import { useEffect } from "react";
import { Link, useParams } from "react-router";

import { Flow } from "../components/Flow.tsx";
import { useTenant } from "../components/Shell.tsx";
import { Badge, ErrorNotice, Loading, PageHead } from "../components/ui.tsx";
import { environmentApiPath, showValue } from "../lib/devices.ts";
import { useKept, useLoad } from "../lib/useLoad.ts";
import {
  type Execution,
  type ExecutionDetail,
  STATUS_TONE,
  STATUS_WORD,
  type Workflow,
  projectApiPath,
  runsPath,
  took,
  when,
} from "../lib/workflows.ts";
import { useServices } from "../services.ts";

/** Asks again while something is still running. */
function useWhileRunning(running: boolean, reload: () => void) {
  useEffect(() => {
    if (!running) return;
    // An interval, not a timeout: the effect does not run again while the run stays "running".
    const timer = setInterval(reload, 1000);
    return () => clearInterval(timer);
  }, [running, reload]);
}

/** The deployed version a run used; a run of the draft says so. */
const versionOf = (run: Execution) => (run.version === null ? "Draft" : `Version ${run.version}`);

function StatusBadge({ status }: { status: Execution["status"] }) {
  return <Badge tone={STATUS_TONE[status]}>{STATUS_WORD[status]}</Badge>;
}

export function Runs() {
  const { api } = useServices();
  const { organization, project, environment } = useTenant();
  const env = environmentApiPath(organization.id, project.id, environment.id);
  const load = useLoad(env, async () => {
    const [runs, workflows] = await Promise.all([
      api.get<Execution[]>(`${env}/executions`),
      api.get<Workflow[]>(`${projectApiPath(organization.id, project.id)}/workflows`),
    ]);
    return { runs, workflows };
  });
  const shown = useKept(env, load.data);
  useWhileRunning(shown?.runs.some((r) => r.status === "running") ?? false, load.reload);
  const here = runsPath(organization.id, project.id, environment.id);

  return (
    <>
      <PageHead title="Runs" subtitle={`What ${project.name} ran in ${environment.name}`}>
        <button type="button" className="button" onClick={load.reload}>
          Refresh
        </button>
      </PageHead>
      {load.error !== undefined && <ErrorNotice error={load.error} onRetry={load.reload} />}
      {!shown && load.error === undefined && <Loading label="Loading runs" />}
      {shown?.runs.length === 0 && (
        <div className="card empty">
          <h2>No runs in {environment.name} yet</h2>
          <p>Start one from a workflow. Every step it takes is kept here.</p>
        </div>
      )}
      {shown && shown.runs.length > 0 && (
        <div className="card">
          <table className="points">
            <caption className="visually-hidden">Runs in {environment.name}</caption>
            <thead>
              <tr>
                <th scope="col">Workflow</th>
                <th scope="col">Version</th>
                <th scope="col">Status</th>
                <th scope="col">Started</th>
                <th scope="col">Took</th>
                <th scope="col">
                  <span className="visually-hidden">Open</span>
                </th>
              </tr>
            </thead>
            <tbody>
              {shown.runs.map((run) => {
                const name = shown.workflows.find((w) => w.id === run.workflow_id)?.name;
                return (
                  <tr key={run.id}>
                    <th scope="row">{name ?? "A deleted workflow"}</th>
                    <td>{versionOf(run)}</td>
                    <td>
                      <StatusBadge status={run.status} />
                    </td>
                    <td>{when(run.started_at)}</td>
                    <td>{took(run.started_at, run.finished_at)}</td>
                    <td>
                      <Link
                        className="button"
                        aria-label={`Open run of ${name ?? "a deleted workflow"} from ${when(run.started_at)}`}
                        to={`${here}/${run.id}`}
                      >
                        Open
                      </Link>
                    </td>
                  </tr>
                );
              })}
            </tbody>
          </table>
        </div>
      )}
    </>
  );
}

export function RunDetail() {
  const { api } = useServices();
  const { organization, project, environment } = useTenant();
  const { execution = "" } = useParams();
  const env = environmentApiPath(organization.id, project.id, environment.id);
  const load = useLoad(`${env}/${execution}`, async () => {
    const run = await api.get<ExecutionDetail>(`${env}/executions/${execution}`);
    const workflows = await api.get<Workflow[]>(
      `${projectApiPath(organization.id, project.id)}/workflows`,
    );
    return { run, workflow: workflows.find((w) => w.id === run.workflow_id) };
  });
  const shown = useKept(`${env}/${execution}`, load.data);
  useWhileRunning(shown?.run.status === "running", load.reload);

  if (load.error !== undefined) return <ErrorNotice error={load.error} onRetry={load.reload} />;
  if (!shown) return <Loading label="Loading the run" />;
  const { run, workflow } = shown;

  return (
    <>
      <PageHead
        title={workflow?.name ?? "A deleted workflow"}
        subtitle={`Started ${when(run.started_at)} · took ${took(run.started_at, run.finished_at)}`}
      >
        <StatusBadge status={run.status} />
        <Link
          className="button button-ghost"
          to={runsPath(organization.id, project.id, environment.id)}
        >
          Back to runs
        </Link>
      </PageHead>
      {run.error && (
        <div className="notice notice-danger" role="alert">
          <strong>{run.error.message}</strong>
          <code>{run.error.class}</code>
        </div>
      )}
      <div className="split">
        <section className="card" aria-label="Steps">
          <h2>Steps</h2>
          {run.steps.length === 0 && <p className="help">No step has started yet.</p>}
          <ol className="steps">
            {run.steps.map((step) => (
              <li key={step.node} className="step">
                <div className="card-head">
                  <strong className="mono">{step.node}</strong>
                  <span>
                    <StatusBadge status={step.status} />
                    {step.attempt > 1 && <small className="help"> attempt {step.attempt}</small>}
                  </span>
                </div>
                {step.error && (
                  <p className="error">
                    {step.error.message} ({step.error.class})
                  </p>
                )}
                {step.input !== null && step.input !== undefined && (
                  <details>
                    <summary>Input of {step.node}</summary>
                    <pre className="json">{JSON.stringify(step.input, null, 2)}</pre>
                  </details>
                )}
                {step.output !== null && step.output !== undefined && (
                  <details>
                    <summary>Output of {step.node}</summary>
                    <pre className="json">{JSON.stringify(step.output, null, 2)}</pre>
                  </details>
                )}
              </li>
            ))}
          </ol>
        </section>
        <aside className="card" aria-label="About this run">
          <h2>About this run</h2>
          <dl className="facts">
            <dt>Input</dt>
            <dd className="mono">{showValue(run.input)}</dd>
            {run.idempotency_key && (
              <>
                <dt>Delivery key</dt>
                <dd className="mono">{run.idempotency_key}</dd>
              </>
            )}
            <dt>Version</dt>
            <dd>{versionOf(run)}</dd>
            <dt>Finished</dt>
            <dd>{when(run.finished_at)}</dd>
          </dl>
          {workflow && <Flow definition={workflow.definition} label="Flow of this workflow" />}
        </aside>
      </div>
    </>
  );
}
