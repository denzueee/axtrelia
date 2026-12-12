/** Where a person lands: how the environment is doing, and what needs them. */
import { useEffect } from "react";
import { Link } from "react-router";

import { useTenant } from "../components/Shell.tsx";
import { Badge, ErrorNotice, Loading, PageHead } from "../components/ui.tsx";
import type { Connection } from "../lib/connections.ts";
import { type Deployment, deploymentsPath } from "../lib/deployments.ts";
import { type Asset, type DataPoint, devicesPath, environmentApiPath } from "../lib/devices.ts";
import { type Delivery, notificationsPath } from "../lib/notifications.ts";
import { type Facts, attentionOf, countsOf } from "../lib/overview.ts";
import { type Runtime, runtimesPath } from "../lib/runtimes.ts";
import { connectionsPath } from "../lib/tenant.ts";
import { useKept, useLoad } from "../lib/useLoad.ts";
import {
  type Execution,
  STATUS_TONE,
  STATUS_WORD,
  type Workflow,
  projectApiPath,
  runsPath,
  when,
} from "../lib/workflows.ts";
import { useServices } from "../services.ts";

const REFRESH_MS = 15_000;

export function Dashboard() {
  const { api } = useServices();
  const { organization, project, environment } = useTenant();
  const env = environmentApiPath(organization.id, project.id, environment.id);
  const load = useLoad(env, async () => {
    const [connections, assets, points, runtimes, runs, workflows, deployments, deliveries] =
      await Promise.all([
        api.get<Connection[]>(`${env}/connections`),
        api.get<Asset[]>(`${env}/assets`),
        api.get<DataPoint[]>(`${env}/data-points`),
        api.get<Runtime[]>(`${env}/runtimes`),
        api.get<Execution[]>(`${env}/executions`),
        api.get<Workflow[]>(`${projectApiPath(organization.id, project.id)}/workflows`),
        api.get<Deployment[]>(`${env}/deployments`),
        api.get<Delivery[]>(`${env}/deliveries`),
      ]);
    return {
      connections,
      assets,
      points,
      facts: { runs, workflows, deployments, deliveries, runtimes },
    };
  });
  const shown = useKept(env, load.data);
  const { reload } = load;

  useEffect(() => {
    const timer = setInterval(() => {
      if (document.visibilityState === "visible") reload();
    }, REFRESH_MS);
    return () => clearInterval(timer);
  }, [reload]);

  const where = { organization: organization.id, project: project.id, environment: environment.id };
  const now = new Date();
  const attention = shown ? attentionOf(shown.facts as Facts, where, now) : [];
  const counts = shown ? countsOf(shown.facts as Facts, now) : undefined;
  const name = (id: string) =>
    shown?.facts.workflows.find((w) => w.id === id)?.name ?? "A workflow";

  return (
    <>
      <PageHead title="Dashboard" subtitle={`How ${project.name} is doing in ${environment.name}`}>
        <button type="button" className="button" onClick={reload}>
          Refresh
        </button>
      </PageHead>
      {load.error !== undefined && <ErrorNotice error={load.error} onRetry={load.reload} />}
      {!shown && load.error === undefined && <Loading label="Loading the dashboard" />}
      {shown && counts && (
        <>
          <section aria-label="Needs attention" className="card">
            <h2>Needs attention</h2>
            {attention.length === 0 ? (
              <p className="help">Nothing needs you in {environment.name} right now.</p>
            ) : (
              <ul className="grants">
                {attention.map((item) => (
                  <li key={item.id} className="grant">
                    <span>
                      <Badge tone={item.tone}>
                        {item.tone === "danger" ? "Problem" : "Waiting"}
                      </Badge>{" "}
                      <strong>{item.title}</strong>
                      <span className="help"> · {item.detail}</span>
                    </span>
                    <Link className="button" to={item.to} aria-label={`Look into: ${item.title}`}>
                      Look into it
                    </Link>
                  </li>
                ))}
              </ul>
            )}
          </section>

          <ul className="tiles" aria-label="Summary">
            <Tile
              to={connectionsPath(organization.id, project.id, environment.id)}
              label="Connections"
              value={String(shown.connections.length)}
              note="systems this project can reach"
            />
            <Tile
              to={devicesPath(organization.id, project.id, environment.id)}
              label="Devices"
              value={String(shown.assets.length)}
              note={`${shown.points.length} data points`}
            />
            <Tile
              to={runtimesPath(organization.id, project.id, environment.id)}
              label="Runtimes online"
              value={`${counts.runtimesOnline} of ${counts.runtimes}`}
              note={counts.runtimes === 0 ? "none enrolled yet" : "reporting from the site"}
            />
            <Tile
              to={runsPath(organization.id, project.id, environment.id)}
              label="Recent runs"
              value={`${counts.recentSucceeded} succeeded`}
              note={`${counts.recentFailed} failed, ${counts.recentRunning} running`}
            />
            <Tile
              to={deploymentsPath(organization.id, project.id, environment.id)}
              label="Live workflows"
              value={String(counts.live)}
              note={`of ${shown.facts.workflows.length} designed`}
            />
            <Tile
              to={notificationsPath(organization.id, project.id, environment.id)}
              label="Messages"
              value={String(shown.facts.deliveries.filter((d) => d.state === "sent").length)}
              note={`${shown.facts.deliveries.filter((d) => d.state === "failed").length} not sent`}
            />
          </ul>

          <section aria-label="Latest runs" className="card">
            <h2>Latest runs</h2>
            {shown.facts.runs.length === 0 ? (
              <p className="help">Nothing has run in {environment.name} yet.</p>
            ) : (
              <table className="points">
                <caption className="visually-hidden">Latest runs in {environment.name}</caption>
                <thead>
                  <tr>
                    <th scope="col">Workflow</th>
                    <th scope="col">Status</th>
                    <th scope="col">Started</th>
                  </tr>
                </thead>
                <tbody>
                  {shown.facts.runs.slice(0, 5).map((run) => (
                    <tr key={run.id}>
                      <th scope="row">
                        <Link
                          to={`${runsPath(organization.id, project.id, environment.id)}/${run.id}`}
                        >
                          {name(run.workflow_id)}
                        </Link>
                      </th>
                      <td>
                        <Badge tone={STATUS_TONE[run.status]}>{STATUS_WORD[run.status]}</Badge>
                      </td>
                      <td>{when(run.started_at)}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            )}
          </section>
        </>
      )}
    </>
  );
}

function Tile({
  to,
  label,
  value,
  note,
}: {
  to: string;
  label: string;
  value: string;
  note: string;
}) {
  return (
    <li>
      <Link className="tile" to={to} aria-label={`${label}: ${value}, ${note}`}>
        <span className="tile-label">{label}</span>
        <strong className="tile-value">{value}</strong>
        <span className="help">{note}</span>
      </Link>
    </li>
  );
}
