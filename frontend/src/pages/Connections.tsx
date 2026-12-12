import { useState } from "react";
import { Link } from "react-router";

import { useTenant } from "../components/Shell.tsx";
import { Badge, ErrorNotice, Loading, PageHead } from "../components/ui.tsx";
import {
  type Connection,
  type Manifest,
  type TestResult,
  connectionsApiPath,
} from "../lib/connections.ts";
import { allFields } from "../lib/schema.ts";
import { useLoad } from "../lib/useLoad.ts";
import { useServices } from "../services.ts";
import { TestSummary } from "./TestSummary.tsx";

export function Connections() {
  const { api } = useServices();
  const { organization, project, environment } = useTenant();
  const base = connectionsApiPath(organization.id, project.id, environment.id);
  const load = useLoad(base, async () => {
    const [connections, manifests] = await Promise.all([
      api.get<Connection[]>(base),
      api.get<Manifest[]>(`/organizations/${organization.id}/connectors`),
    ]);
    // Channels have their own screen, Notifications.
    const systems = connections.filter(
      (c) => manifests.find((m) => m.id === c.connector_id)?.category !== "messaging",
    );
    return { connections: systems, manifests };
  });

  return (
    <>
      <PageHead
        title="Connections"
        subtitle={`The systems ${project.name} can reach in ${environment.name}`}
      >
        <Link className="button button-primary" to="new">
          New connection
        </Link>
      </PageHead>
      {load.error !== undefined && <ErrorNotice error={load.error} onRetry={load.reload} />}
      {!load.data && load.error === undefined && <Loading label="Loading connections" />}
      {load.data?.connections.length === 0 && (
        <div className="card empty">
          <h2>No connections in {environment.name} yet</h2>
          <p>A connection is one system or device this project may talk to.</p>
          <Link className="button button-primary" to="new">
            Add the first connection
          </Link>
        </div>
      )}
      <ul className="cards">
        {load.data?.connections.map((connection) => (
          <ConnectionCard
            key={connection.id}
            base={base}
            connection={connection}
            manifest={load.data!.manifests.find((m) => m.id === connection.connector_id)}
            onDeleted={load.reload}
          />
        ))}
      </ul>
    </>
  );
}

/** What the connection points at: the first setting of its connector. */
function target(connection: Connection, manifest: Manifest | undefined) {
  const first = manifest && allFields(manifest)[0];
  const value = first && connection.config[first.name];
  return value === undefined ? "" : String(value);
}

function ConnectionCard({
  base,
  connection,
  manifest,
  onDeleted,
}: {
  base: string;
  connection: Connection;
  manifest: Manifest | undefined;
  onDeleted: () => void;
}) {
  const { api } = useServices();
  const [busy, setBusy] = useState(false);
  const [result, setResult] = useState<TestResult>();
  const [error, setError] = useState<unknown>();
  const [confirming, setConfirming] = useState(false);
  const path = `${base}/${connection.id}`;

  async function act(action: () => Promise<void>) {
    setBusy(true);
    setError(undefined);
    try {
      await action();
    } catch (failure) {
      setError(failure);
    }
    setBusy(false);
  }

  const test = () =>
    act(async () => {
      setResult(undefined);
      setResult(await api.post<TestResult>(`${path}/test`));
    });
  const remove = () =>
    act(async () => {
      await api.delete(path);
      onDeleted();
    });

  return (
    <li className="card" aria-label={connection.name}>
      <div className="card-head">
        <div>
          <h2>{connection.name}</h2>
          <p className="help">{manifest?.name ?? connection.connector_id}</p>
        </div>
        <Badge tone={connection.writes ? "warn" : "info"}>
          {connection.writes ? "Can write" : "Read-only"}
        </Badge>
      </div>
      <p className="target">{target(connection, manifest)}</p>
      <div aria-live="polite">
        {result && <TestSummary result={result} />}
        {error !== undefined && <ErrorNotice error={error} />}
      </div>
      <div className="actions">
        {confirming ? (
          <>
            <span>Delete {connection.name}?</span>
            <button type="button" className="button button-danger" disabled={busy} onClick={remove}>
              Delete it
            </button>
            <button type="button" className="button" onClick={() => setConfirming(false)}>
              Keep it
            </button>
          </>
        ) : (
          <>
            <button type="button" className="button" disabled={busy} onClick={test}>
              {busy ? "Working…" : "Test"}
            </button>
            <Link className="button" to={connection.id}>
              Edit
            </Link>
            <button
              type="button"
              className="button button-ghost"
              onClick={() => setConfirming(true)}
            >
              Delete
            </button>
          </>
        )}
      </div>
    </li>
  );
}
