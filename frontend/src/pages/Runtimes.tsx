/** The runtimes of this environment: who is out there, whether they are alive, what they sent. */
import { type FormEvent, useEffect, useState } from "react";

import { useTenant } from "../components/Shell.tsx";
import { Badge, ErrorNotice, Loading, PageHead } from "../components/ui.tsx";
import { environmentApiPath, showValue } from "../lib/devices.ts";
import {
  type MadeRuntime,
  type Runtime,
  type StoredReading,
  enrolCommand,
  healthOf,
} from "../lib/runtimes.ts";
import { useKept, useLoad } from "../lib/useLoad.ts";
import { when } from "../lib/workflows.ts";
import { useServices } from "../services.ts";

/** How often the list asks again while it is open, so a runtime that comes alive shows up. */
const REFRESH_MS = 15_000;

export function Runtimes() {
  const { api } = useServices();
  const { organization, project, environment } = useTenant();
  const env = environmentApiPath(organization.id, project.id, environment.id);
  const load = useLoad(`${env}/runtimes`, () => api.get<Runtime[]>(`${env}/runtimes`));
  const shown = useKept(env, load.data);
  const [adding, setAdding] = useState(false);
  const [made, setMade] = useState<MadeRuntime>();
  const { reload } = load;

  useEffect(() => {
    const timer = setInterval(() => {
      if (document.visibilityState === "visible") reload();
    }, REFRESH_MS);
    return () => clearInterval(timer);
  }, [reload]);

  return (
    <>
      <PageHead
        title="Runtimes"
        subtitle={`The edge runtimes that report ${project.name} readings from ${environment.name}`}
      >
        {!adding && !made && (
          <button type="button" className="button button-primary" onClick={() => setAdding(true)}>
            Add a runtime
          </button>
        )}
        <button type="button" className="button" onClick={reload}>
          Refresh
        </button>
      </PageHead>
      {load.error !== undefined && <ErrorNotice error={load.error} onRetry={load.reload} />}
      {adding && (
        <NewRuntime
          env={env}
          onCancel={() => setAdding(false)}
          onMade={(runtime) => {
            setAdding(false);
            setMade(runtime);
            reload();
          }}
        />
      )}
      {made && <Enrol runtime={made} onDone={() => setMade(undefined)} />}
      {!shown && load.error === undefined && <Loading label="Loading runtimes" />}
      {shown?.length === 0 && !adding && !made && (
        <div className="card empty">
          <h2>No runtimes in {environment.name} yet</h2>
          <p>
            A runtime sits next to your devices, reads the data points you registered and sends the
            readings here. It keeps them safe when the network is down.
          </p>
          <button type="button" className="button button-primary" onClick={() => setAdding(true)}>
            Add the first runtime
          </button>
        </div>
      )}
      <ul className="cards cards-wide">
        {shown?.map((runtime) => (
          <RuntimeCard key={runtime.id} env={env} runtime={runtime} onChanged={reload} />
        ))}
      </ul>
    </>
  );
}

function NewRuntime({
  env,
  onCancel,
  onMade,
}: {
  env: string;
  onCancel: () => void;
  onMade: (runtime: MadeRuntime) => void;
}) {
  const { api } = useServices();
  const [name, setName] = useState("");
  const [seconds, setSeconds] = useState("30");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<unknown>();
  const polls = Number(seconds);
  const valid = name.trim() !== "" && Number.isInteger(polls) && polls >= 5 && polls <= 3600;

  async function submit(event: FormEvent) {
    event.preventDefault();
    if (!valid) return;
    setBusy(true);
    setError(undefined);
    try {
      onMade(
        await api.post<MadeRuntime>(`${env}/runtimes`, {
          name: name.trim(),
          poll_seconds: polls,
        }),
      );
    } catch (failure) {
      setError(failure);
      setBusy(false);
    }
  }

  return (
    <form className="card runform" onSubmit={(event) => void submit(event)} noValidate>
      <h2>Add a runtime</h2>
      <div className="field">
        <label htmlFor="runtime-name">Name</label>
        <input
          id="runtime-name"
          value={name}
          maxLength={60}
          autoFocus
          onChange={(event) => setName(event.target.value)}
        />
        <small className="help">Where it runs, for example Boiler room.</small>
      </div>
      <div className="field">
        <label htmlFor="runtime-poll">Read every (seconds)</label>
        <input
          id="runtime-poll"
          inputMode="numeric"
          value={seconds}
          onChange={(event) => setSeconds(event.target.value)}
          aria-invalid={seconds !== "" && !valid && name.trim() !== ""}
        />
        <small className="help">Between 5 and 3600.</small>
      </div>
      <div aria-live="polite">{error !== undefined && <ErrorNotice error={error} />}</div>
      <div className="actions">
        <button type="submit" className="button button-primary" disabled={busy || !valid}>
          {busy ? "Adding…" : "Add the runtime"}
        </button>
        <button type="button" className="button button-ghost" onClick={onCancel}>
          Cancel
        </button>
      </div>
    </form>
  );
}

/** The one place the enrolment token is shown. Leaving this screen loses it for good. */
function Enrol({ runtime, onDone }: { runtime: MadeRuntime; onDone: () => void }) {
  const [copied, setCopied] = useState(false);
  const command = enrolCommand(window.location.origin, runtime.enrolment_token);
  async function copy() {
    try {
      await navigator.clipboard.writeText(command);
      setCopied(true);
    } catch {
      // The command is on the screen to select by hand.
    }
  }
  return (
    <section className="card notice" aria-label={`Enrol ${runtime.name}`}>
      <h2>Enrol {runtime.name}</h2>
      <p>
        Run this on the device. The token works once and for {runtime.enrolment_valid_hours} hours,
        and it is not shown again.
      </p>
      <pre className="target" tabIndex={0} aria-label="Enrolment command">
        {command}
      </pre>
      <div className="actions">
        <button type="button" className="button" onClick={() => void copy()}>
          {copied ? "Copied" : "Copy the command"}
        </button>
        <button type="button" className="button button-primary" onClick={onDone}>
          I have enrolled it
        </button>
      </div>
      <p className="help">
        The device needs to reach this address, <code>{window.location.origin}</code>, and nothing
        needs to reach the device.
      </p>
    </section>
  );
}

function RuntimeCard({
  env,
  runtime,
  onChanged,
}: {
  env: string;
  runtime: Runtime;
  onChanged: () => void;
}) {
  const { api } = useServices();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<unknown>();
  const [confirming, setConfirming] = useState(false);
  const [readings, setReadings] = useState<StoredReading[]>();
  const health = healthOf(runtime, new Date());
  const path = `${env}/runtimes/${runtime.id}`;

  async function act(action: () => Promise<unknown>) {
    setBusy(true);
    setError(undefined);
    try {
      await action();
    } catch (failure) {
      setError(failure);
    }
    setBusy(false);
  }

  const showReadings = () =>
    act(async () => setReadings(await api.get<StoredReading[]>(`${path}/readings?limit=20`)));
  const revoke = () =>
    act(async () => {
      await api.post(`${path}/revoke`, {});
      setConfirming(false);
      onChanged();
    });

  return (
    <li className="card" aria-label={runtime.name}>
      <div className="card-head">
        <div>
          <h2>{runtime.name}</h2>
          <p className="help">Reads every {runtime.poll_seconds} seconds</p>
        </div>
        <Badge tone={health.tone}>{health.word}</Badge>
      </div>
      <dl className="facts">
        <dt>Last heard</dt>
        <dd>{when(runtime.last_seen_at)}</dd>
        <dt>Configuration</dt>
        <dd>
          {runtime.bundle_sequence === null ? "none yet" : `bundle ${runtime.bundle_sequence}`}
        </dd>
        <dt>Waiting to be sent</dt>
        <dd>{runtime.buffered}</dd>
        <dt>Dropped for lack of room</dt>
        <dd>{runtime.dropped}</dd>
      </dl>
      {runtime.dropped > 0 && (
        <p className="notice notice-danger" role="note">
          This runtime was cut off for so long that its buffer filled up and the oldest readings
          were let go.
        </p>
      )}
      <div aria-live="polite">{error !== undefined && <ErrorNotice error={error} />}</div>
      {readings && <ReadingsTable name={runtime.name} readings={readings} />}
      <div className="actions">
        {confirming ? (
          <>
            <span>Revoke {runtime.name}? It stops being heard at once.</span>
            <button
              type="button"
              className="button button-danger"
              disabled={busy}
              onClick={() => void revoke()}
            >
              Revoke it
            </button>
            <button type="button" className="button" onClick={() => setConfirming(false)}>
              Keep it
            </button>
          </>
        ) : (
          <>
            <button
              type="button"
              className="button"
              disabled={busy}
              onClick={() => void showReadings()}
            >
              {readings ? "Refresh readings" : "Recent readings"}
            </button>
            {runtime.status !== "revoked" && (
              <button
                type="button"
                className="button button-ghost"
                onClick={() => setConfirming(true)}
              >
                Revoke
              </button>
            )}
          </>
        )}
      </div>
    </li>
  );
}

function ReadingsTable({ name, readings }: { name: string; readings: StoredReading[] }) {
  if (readings.length === 0) return <p className="help">{name} has not sent any readings yet.</p>;
  return (
    <table className="points">
      <caption className="visually-hidden">Recent readings from {name}</caption>
      <thead>
        <tr>
          <th scope="col">Data point</th>
          <th scope="col">Value</th>
          <th scope="col">Read</th>
        </tr>
      </thead>
      <tbody>
        {readings.map((reading) => (
          <tr key={reading.key}>
            <th scope="row">{reading.data_point}</th>
            <td>{showValue(reading.value)}</td>
            <td>{when(reading.occurred_at)}</td>
          </tr>
        ))}
      </tbody>
    </table>
  );
}
