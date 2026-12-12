/** The channels a project can send messages through, a way to try each, and what was sent. */
import { useState } from "react";
import { Link } from "react-router";

import { useTenant } from "../components/Shell.tsx";
import { Badge, ErrorNotice, Loading, PageHead } from "../components/ui.tsx";
import { ApiError } from "../lib/api.ts";
import { type Connection, type Manifest, connectionsApiPath } from "../lib/connections.ts";
import { environmentApiPath } from "../lib/devices.ts";
import { type Delivery, STATE_TONE, STATE_WORD, excerpt } from "../lib/notifications.ts";
import { allFields } from "../lib/schema.ts";
import { useKept, useLoad } from "../lib/useLoad.ts";
import { runsPath, when } from "../lib/workflows.ts";
import { useServices } from "../services.ts";

export function Notifications() {
  const { api } = useServices();
  const { organization, project, environment } = useTenant();
  const env = environmentApiPath(organization.id, project.id, environment.id);
  const base = connectionsApiPath(organization.id, project.id, environment.id);
  const load = useLoad(env, async () => {
    const [connections, manifests, deliveries] = await Promise.all([
      api.get<Connection[]>(base),
      api.get<Manifest[]>(`/organizations/${organization.id}/connectors`),
      // Someone who may see connections but not the record still gets the channels.
      api.get<Delivery[]>(`${env}/deliveries`).catch((error: unknown) => {
        if (error instanceof ApiError && error.status === 403) return undefined;
        throw error;
      }),
    ]);
    const channels = connections.filter(
      (c) => manifests.find((m) => m.id === c.connector_id)?.category === "messaging",
    );
    return { channels, manifests, deliveries };
  });

  // Kept while it loads again after a test, so the card keeps what it just showed.
  const shown = useKept(env, load.data);

  return (
    <>
      <PageHead
        title="Notifications"
        subtitle={`Where ${project.name} sends messages from ${environment.name}`}
      >
        <Link className="button button-primary" to="new">
          Add a channel
        </Link>
      </PageHead>
      {load.error !== undefined && <ErrorNotice error={load.error} onRetry={load.reload} />}
      {!shown && load.error === undefined && <Loading label="Loading notifications" />}
      {shown?.channels.length === 0 && (
        <div className="card empty">
          <h2>No channels in {environment.name} yet</h2>
          <p>A channel is a chat that workflows tell when something needs attention.</p>
          <Link className="button button-primary" to="new">
            Add the first channel
          </Link>
        </div>
      )}
      <ul className="cards">
        {shown?.channels.map((channel) => (
          <ChannelCard
            key={channel.id}
            env={env}
            base={base}
            channel={channel}
            manifest={shown.manifests.find((m) => m.id === channel.connector_id)}
            onChanged={load.reload}
          />
        ))}
      </ul>
      {shown?.deliveries && (
        <Deliveries
          deliveries={shown.deliveries}
          channels={shown.channels}
          environment={environment.name}
          runs={runsPath(organization.id, project.id, environment.id)}
        />
      )}
    </>
  );
}

/** Where the channel goes: the first setting of its provider, such as a chat. */
function target(channel: Connection, manifest: Manifest | undefined) {
  const first = manifest && allFields(manifest).find((f) => f.part === "config");
  const value = first && channel.config[first.name];
  return value === undefined ? "" : String(value);
}

function ChannelCard({
  env,
  base,
  channel,
  manifest,
  onChanged,
}: {
  env: string;
  base: string;
  channel: Connection;
  manifest: Manifest | undefined;
  onChanged: () => void;
}) {
  const { api } = useServices();
  const [busy, setBusy] = useState(false);
  const [sent, setSent] = useState<Delivery>();
  const [error, setError] = useState<unknown>();
  const [confirming, setConfirming] = useState(false);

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
      setSent(undefined);
      setSent(await api.post<Delivery>(`${env}/notifications/test`, { channel: channel.id }));
      onChanged();
    });
  const remove = () =>
    act(async () => {
      await api.delete(`${base}/${channel.id}`);
      onChanged();
    });

  return (
    <li className="card" aria-label={channel.name}>
      <div className="card-head">
        <div>
          <h2>{channel.name}</h2>
          <p className="help">{manifest?.name ?? channel.connector_id}</p>
        </div>
      </div>
      <p className="target">{target(channel, manifest)}</p>
      <div aria-live="polite">
        {sent && <Outcome delivery={sent} />}
        {error !== undefined && <ErrorNotice error={error} />}
      </div>
      <div className="actions">
        {confirming ? (
          <>
            <span>Delete {channel.name}?</span>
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
              {busy ? "Sending…" : "Send a test message"}
            </button>
            <Link className="button" to={channel.id}>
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

/** What the provider said to a test message: it arrived, or why it did not. */
function Outcome({ delivery }: { delivery: Delivery }) {
  return (
    <div className="test-result">
      <Badge tone={STATE_TONE[delivery.state]}>{STATE_WORD[delivery.state]}</Badge>
      <span>
        {delivery.state === "sent"
          ? "The provider took the message."
          : (delivery.error?.message ?? "The provider has not answered yet.")}
      </span>
    </div>
  );
}

function Deliveries({
  deliveries,
  channels,
  environment,
  runs,
}: {
  deliveries: Delivery[];
  channels: Connection[];
  environment: string;
  runs: string;
}) {
  return (
    <section aria-labelledby="deliveries-title">
      <h2 id="deliveries-title">Recent messages</h2>
      {deliveries.length === 0 ? (
        <div className="card empty">
          <p>Nothing has been sent in {environment} yet.</p>
        </div>
      ) : (
        <div className="card">
          <table className="points">
            <caption className="visually-hidden">Messages sent in {environment}</caption>
            <thead>
              <tr>
                <th scope="col">Message</th>
                <th scope="col">Channel</th>
                <th scope="col">Result</th>
                <th scope="col">When</th>
                <th scope="col">From</th>
              </tr>
            </thead>
            <tbody>
              {deliveries.map((d) => (
                <tr key={d.id}>
                  <th scope="row">{excerpt(d.text)}</th>
                  <td>
                    {channels.find((c) => c.id === d.connection_id)?.name ?? "A deleted channel"}
                  </td>
                  <td>
                    <Badge tone={STATE_TONE[d.state]}>{STATE_WORD[d.state]}</Badge>
                    {d.error && <small className="why"> {d.error.message}</small>}
                  </td>
                  <td>{when(d.created_at)}</td>
                  <td>
                    {d.execution_id ? (
                      <Link to={`${runs}/${d.execution_id}`}>A run, step {d.node}</Link>
                    ) : (
                      "A test"
                    )}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
    </section>
  );
}
