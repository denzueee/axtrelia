/** Assets and the data points read from them, with a reading on demand. */
import { useState } from "react";
import { Link } from "react-router";

import { useTenant } from "../components/Shell.tsx";
import { Badge, ErrorNotice, Loading, PageHead } from "../components/ui.tsx";
import { ApiError } from "../lib/api.ts";
import type { Connection } from "../lib/connections.ts";
import {
  type Asset,
  type DataPoint,
  type Reading,
  environmentApiPath,
  showValue,
} from "../lib/devices.ts";
import { useLoad } from "../lib/useLoad.ts";
import { useServices } from "../services.ts";

/** Where a data point stands: being read, read, or the request itself failed. */
type Outcome = "reading" | Reading | { requestFailed: unknown };

export function Devices() {
  const { api } = useServices();
  const { organization, project, environment } = useTenant();
  const base = environmentApiPath(organization.id, project.id, environment.id);
  const [outcomes, setOutcomes] = useState<Record<string, Outcome>>({});
  const load = useLoad(base, async () => {
    const [assets, points, connections] = await Promise.all([
      api.get<Asset[]>(`${base}/assets`),
      api.get<DataPoint[]>(`${base}/data-points`),
      api.get<Connection[]>(`${base}/connections`),
    ]);
    return { assets, points, connections };
  });

  async function read(point: DataPoint) {
    setOutcomes((now) => ({ ...now, [point.id]: "reading" }));
    let outcome: Outcome;
    try {
      outcome = await api.post<Reading>(`${base}/data-points/${point.id}/read`);
    } catch (error) {
      outcome = { requestFailed: error };
    }
    setOutcomes((now) => ({ ...now, [point.id]: outcome }));
  }

  return (
    <>
      <PageHead
        title="Devices"
        subtitle={`What ${project.name} reads from its systems in ${environment.name}`}
      >
        <Link className="button button-primary" to="new">
          New asset
        </Link>
      </PageHead>
      {load.error !== undefined && <ErrorNotice error={load.error} onRetry={load.reload} />}
      {!load.data && load.error === undefined && <Loading label="Loading devices" />}
      {load.data?.assets.length === 0 && (
        <div className="card empty">
          <h2>No assets in {environment.name} yet</h2>
          <p>
            An asset is a machine or system you watch. Its data points are the values read from it,
            through a connection.
          </p>
          <Link className="button button-primary" to="new">
            Add the first asset
          </Link>
        </div>
      )}
      <ul className="cards cards-wide">
        {load.data?.assets.map((asset) => (
          <AssetCard
            key={asset.id}
            base={base}
            asset={asset}
            points={load.data!.points.filter((p) => p.asset_id === asset.id)}
            connections={load.data!.connections}
            outcomes={outcomes}
            onRead={read}
            onChanged={load.reload}
          />
        ))}
      </ul>
    </>
  );
}

function AssetCard({
  base,
  asset,
  points,
  connections,
  outcomes,
  onRead,
  onChanged,
}: {
  base: string;
  asset: Asset;
  points: DataPoint[];
  connections: Connection[];
  outcomes: Record<string, Outcome>;
  onRead: (point: DataPoint) => Promise<void>;
  onChanged: () => void;
}) {
  const { api } = useServices();
  const [confirming, setConfirming] = useState<"asset" | string>();
  const [error, setError] = useState<unknown>();
  const reading = points.some((p) => outcomes[p.id] === "reading");

  async function remove(path: string) {
    setError(undefined);
    try {
      await api.delete(path);
      setConfirming(undefined);
      onChanged();
    } catch (failure) {
      setError(failure);
    }
  }

  async function readAll() {
    // One after another: each read opens its own session on the device.
    for (const point of points) await onRead(point);
  }

  return (
    <li className="card" aria-label={asset.name}>
      <div className="card-head">
        <div>
          <h2>{asset.name}</h2>
          {asset.description && <p className="help">{asset.description}</p>}
        </div>
        <div className="actions">
          <button
            type="button"
            className="button"
            disabled={reading || points.length === 0}
            onClick={() => void readAll()}
          >
            {reading ? "Reading…" : "Read all"}
          </button>
          <Link className="button" to={asset.id}>
            Edit
          </Link>
          <Link className="button" to={`${asset.id}/points/new`}>
            Add data point
          </Link>
        </div>
      </div>

      {points.length === 0 ? (
        <p className="help">No data points yet.</p>
      ) : (
        <table className="points">
          <caption className="visually-hidden">Data points of {asset.name}</caption>
          <thead>
            <tr>
              <th scope="col">Data point</th>
              <th scope="col">Value</th>
              <th scope="col">Read through</th>
              <th scope="col">
                <span className="visually-hidden">Actions</span>
              </th>
            </tr>
          </thead>
          <tbody>
            {points.map((point) => (
              <tr key={point.id}>
                <th scope="row">{point.name}</th>
                <td aria-live="polite">
                  <Value point={point} outcome={outcomes[point.id]} />
                </td>
                <td>{connections.find((c) => c.id === point.connection_id)?.name ?? "—"}</td>
                <td>
                  {confirming === point.id ? (
                    <div className="actions">
                      <button
                        type="button"
                        className="button button-danger"
                        onClick={() => void remove(`${base}/data-points/${point.id}`)}
                      >
                        Delete {point.name}
                      </button>
                      <button
                        type="button"
                        className="button"
                        onClick={() => setConfirming(undefined)}
                      >
                        Keep it
                      </button>
                    </div>
                  ) : (
                    <div className="actions">
                      <button
                        type="button"
                        className="button"
                        aria-label={`Read ${point.name}`}
                        disabled={outcomes[point.id] === "reading"}
                        onClick={() => void onRead(point)}
                      >
                        Read
                      </button>
                      <Link
                        className="button"
                        aria-label={`Edit ${point.name}`}
                        to={`${asset.id}/points/${point.id}`}
                      >
                        Edit
                      </Link>
                      <button
                        type="button"
                        className="button button-ghost"
                        aria-label={`Remove ${point.name}`}
                        onClick={() => setConfirming(point.id)}
                      >
                        Remove
                      </button>
                    </div>
                  )}
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      )}

      {error !== undefined && <ErrorNotice error={error} />}
      <div className="actions">
        {confirming === "asset" ? (
          <>
            <span>
              Delete {asset.name}
              {points.length > 0 && ` and its ${points.length} data points`}?
            </span>
            <button
              type="button"
              className="button button-danger"
              onClick={() => void remove(`${base}/assets/${asset.id}`)}
            >
              Delete it
            </button>
            <button type="button" className="button" onClick={() => setConfirming(undefined)}>
              Keep it
            </button>
          </>
        ) : (
          <button
            type="button"
            className="button button-ghost"
            aria-label={`Delete ${asset.name}`}
            onClick={() => setConfirming("asset")}
          >
            Delete asset
          </button>
        )}
      </div>
    </li>
  );
}

function Value({ point, outcome }: { point: DataPoint; outcome: Outcome | undefined }) {
  if (outcome === undefined) return <span className="muted">Not read yet</span>;
  if (outcome === "reading") return <span className="muted">Reading…</span>;
  if ("requestFailed" in outcome) {
    const message =
      outcome.requestFailed instanceof ApiError ? outcome.requestFailed.message : "Request failed.";
    return (
      <span className="reading">
        <Badge tone="danger">Failed</Badge> {message}
      </span>
    );
  }
  if (!outcome.ok) {
    return (
      <span className="reading">
        <Badge tone="danger">Failed</Badge> {outcome.message} ({outcome.error_class}
        {outcome.status ? `, status ${outcome.status}` : ""})
      </span>
    );
  }
  return (
    <span className="reading">
      <strong className="reading-value">{showValue(outcome.value)}</strong>
      {outcome.value !== undefined && outcome.value !== null && point.unit && (
        <span className="reading-unit"> {point.unit}</span>
      )}
      <small className="help"> {outcome.latency_ms} ms</small>
    </span>
  );
}
