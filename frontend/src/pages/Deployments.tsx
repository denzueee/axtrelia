/** What runs in this environment: versions of each workflow, who approved them, and rollback. */
import { type FormEvent, useState } from "react";

import { useTenant } from "../components/Shell.tsx";
import { Badge, ErrorNotice, Loading, PageHead } from "../components/ui.tsx";
import {
  type Deployment,
  STATUS_TONE,
  STATUS_WORD,
  type Version,
  stateOf,
} from "../lib/deployments.ts";
import { environmentApiPath } from "../lib/devices.ts";
import { useKept, useLoad } from "../lib/useLoad.ts";
import { type Workflow, projectApiPath, when } from "../lib/workflows.ts";
import { useServices } from "../services.ts";

export function Deployments() {
  const { api } = useServices();
  const { organization, project, environment } = useTenant();
  const env = environmentApiPath(organization.id, project.id, environment.id);
  const projectPath = projectApiPath(organization.id, project.id);
  const load = useLoad(env, async () => {
    const [workflows, deployments] = await Promise.all([
      api.get<Workflow[]>(`${projectPath}/workflows`),
      api.get<Deployment[]>(`${env}/deployments`),
    ]);
    const versions = await Promise.all(
      workflows.map((w) => api.get<Version[]>(`${projectPath}/workflows/${w.id}/versions`)),
    );
    return {
      workflows,
      deployments,
      versions: new Map(workflows.map((w, i) => [w.id, versions[i]!])),
    };
  });
  const shown = useKept(env, load.data);
  const production = environment.kind === "production";

  return (
    <>
      <PageHead
        title="Deployments"
        subtitle={
          production
            ? `What ${project.name} runs in ${environment.name}. A second person approves every change.`
            : `What ${project.name} runs in ${environment.name}. A deployment takes effect at once.`
        }
      />
      {load.error !== undefined && <ErrorNotice error={load.error} onRetry={load.reload} />}
      {!shown && load.error === undefined && <Loading label="Loading deployments" />}
      {shown?.workflows.length === 0 && (
        <div className="card empty">
          <h2>No workflows yet</h2>
          <p>Design a workflow first, then keep a version of it here and put it to work.</p>
        </div>
      )}
      <ul className="cards cards-wide">
        {shown?.workflows.map((workflow) => (
          <WorkflowCard
            key={workflow.id}
            workflow={workflow}
            versions={shown.versions.get(workflow.id) ?? []}
            deployments={shown.deployments}
            env={env}
            projectPath={projectPath}
            environmentName={environment.name}
            production={production}
            onChanged={load.reload}
          />
        ))}
      </ul>
    </>
  );
}

function WorkflowCard({
  workflow,
  versions,
  deployments,
  env,
  projectPath,
  environmentName,
  production,
  onChanged,
}: {
  workflow: Workflow;
  versions: Version[];
  deployments: Deployment[];
  env: string;
  projectPath: string;
  environmentName: string;
  production: boolean;
  onChanged: () => void;
}) {
  const { api } = useServices();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<unknown>();
  const [saying, setSaying] = useState(false);
  const [note, setNote] = useState("");
  const [reason, setReason] = useState("");
  const { live, waiting, history } = stateOf(deployments, workflow.id);

  async function act(action: () => Promise<unknown>) {
    setBusy(true);
    setError(undefined);
    try {
      await action();
      onChanged();
    } catch (failure) {
      setError(failure);
    }
    setBusy(false);
  }

  const keep = (event: FormEvent) => {
    event.preventDefault();
    void act(async () => {
      await api.post(
        `${projectPath}/workflows/${workflow.id}/versions`,
        note.trim() ? { note: note.trim() } : {},
      );
      setNote("");
      setSaying(false);
    });
  };
  const deploy = (version: number) =>
    act(() => api.post(`${env}/deployments`, { workflow: workflow.id, version }));
  const decide = (deployment: Deployment, what: "approve" | "reject") =>
    act(async () => {
      await api.post(
        `${env}/deployments/${deployment.id}/${what}`,
        what === "reject" && reason.trim() ? { note: reason.trim() } : {},
      );
      setReason("");
    });
  const rollback = (deployment: Deployment) =>
    act(() => api.post(`${env}/deployments/${deployment.id}/rollback`, {}));

  return (
    <li className="card" aria-label={workflow.name}>
      <div className="card-head">
        <div>
          <h2>{workflow.name}</h2>
          <p className="help">
            {live
              ? `Version ${live.version} runs in ${environmentName}.`
              : production
                ? `Nothing runs in ${environmentName} until a version is approved.`
                : `No version is deployed, so ${environmentName} runs the draft.`}
          </p>
        </div>
        {live ? (
          <Badge tone="ok">Live: version {live.version}</Badge>
        ) : (
          <Badge tone="info">Not deployed</Badge>
        )}
      </div>

      {waiting && (
        <div
          className="notice"
          role="group"
          aria-label={`Version ${waiting.version} waits for approval`}
        >
          <strong>Version {waiting.version} waits for approval.</strong>
          <span>Someone other than the person who asked has to decide.</span>
          <div className="field">
            <label htmlFor={`why-${workflow.id}`}>Reason, when rejecting</label>
            <input
              id={`why-${workflow.id}`}
              value={reason}
              maxLength={200}
              onChange={(event) => setReason(event.target.value)}
            />
          </div>
          <div className="actions">
            <button
              type="button"
              className="button button-primary"
              disabled={busy}
              onClick={() => void decide(waiting, "approve")}
            >
              Approve version {waiting.version}
            </button>
            <button
              type="button"
              className="button"
              disabled={busy}
              onClick={() => void decide(waiting, "reject")}
            >
              Reject
            </button>
          </div>
        </div>
      )}

      <div aria-live="polite">{error !== undefined && <ErrorNotice error={error} />}</div>

      <h3>Versions</h3>
      {versions.length === 0 ? (
        <p className="help">No version yet. Keep the draft as one to deploy it.</p>
      ) : (
        <table className="points">
          <caption className="visually-hidden">Versions of {workflow.name}</caption>
          <thead>
            <tr>
              <th scope="col">Version</th>
              <th scope="col">Note</th>
              <th scope="col">Kept</th>
              <th scope="col">
                <span className="visually-hidden">Deploy</span>
              </th>
            </tr>
          </thead>
          <tbody>
            {versions.map((v) => (
              <tr key={v.id}>
                <th scope="row">{v.number}</th>
                <td>{v.note || "—"}</td>
                <td>{when(v.created_at)}</td>
                <td>
                  {live?.version === v.number ? (
                    <Badge tone="ok">Live</Badge>
                  ) : (
                    <button
                      type="button"
                      className="button"
                      disabled={busy || waiting !== undefined}
                      aria-label={`${production ? "Ask to deploy" : "Deploy"} version ${v.number} to ${environmentName}`}
                      onClick={() => void deploy(v.number)}
                    >
                      {production ? "Ask to deploy" : "Deploy"}
                    </button>
                  )}
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      )}

      {saying ? (
        <form className="runform" onSubmit={keep} noValidate>
          <div className="field">
            <label htmlFor={`note-${workflow.id}`}>What changed (optional)</label>
            <input
              id={`note-${workflow.id}`}
              value={note}
              maxLength={200}
              onChange={(event) => setNote(event.target.value)}
            />
          </div>
          <div className="actions">
            <button type="submit" className="button button-primary" disabled={busy}>
              {busy ? "Keeping…" : "Keep this version"}
            </button>
            <button type="button" className="button button-ghost" onClick={() => setSaying(false)}>
              Cancel
            </button>
          </div>
        </form>
      ) : (
        <div className="actions">
          <button type="button" className="button" onClick={() => setSaying(true)}>
            Keep the draft as a version
          </button>
          {live && (
            <button
              type="button"
              className="button button-ghost"
              disabled={busy}
              onClick={() => void rollback(live)}
            >
              Roll back to the version before
            </button>
          )}
        </div>
      )}

      {history.length > 0 && (
        <>
          <h3>History</h3>
          <ol className="steps">
            {history.map((d) => (
              <li key={d.id} className="step">
                <div className="card-head">
                  <strong>
                    Version {d.version}
                    {d.rollback_of ? " (rollback)" : ""}
                  </strong>
                  <Badge tone={STATUS_TONE[d.status]}>{STATUS_WORD[d.status]}</Badge>
                </div>
                <small className="help">
                  Asked {when(d.requested_at)}
                  {d.decided_at ? ` · decided ${when(d.decided_at)}` : ""}
                  {d.note ? ` · ${d.note}` : ""}
                </small>
              </li>
            ))}
          </ol>
        </>
      )}
    </li>
  );
}
