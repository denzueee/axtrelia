/** Creates or changes a connection. The fields come from the connector's manifest. */
import { type FormEvent, useState } from "react";
import { Link, useNavigate, useParams } from "react-router";

import { SchemaFields } from "../components/SchemaFields.tsx";
import { useTenant } from "../components/Shell.tsx";
import { ErrorNotice, Loading, PageHead } from "../components/ui.tsx";
import { ApiError } from "../lib/api.ts";
import {
  type Connection,
  type Manifest,
  type TestResult,
  connectionsApiPath,
  mayAllowWrites,
} from "../lib/connections.ts";
import { type Value, build, initialValues, placeIssues, visibleFields } from "../lib/schema.ts";
import { notificationsPath } from "../lib/notifications.ts";
import { connectionsPath } from "../lib/tenant.ts";
import { useLoad } from "../lib/useLoad.ts";
import { useServices } from "../services.ts";
import { TestSummary } from "./TestSummary.tsx";

/**
 * Connections to systems, or, with `channels`, the channels messages are sent through. Both
 * are connections; they are kept on separate screens because people look for them apart.
 */
export function ConnectionForm({ channels = false }: { channels?: boolean }) {
  const { api } = useServices();
  const { organization, project, environment } = useTenant();
  const { connection: id } = useParams();
  const base = connectionsApiPath(organization.id, project.id, environment.id);
  const load = useLoad(`${base}/${id ?? "new"}`, async () => {
    const [manifests, connection] = await Promise.all([
      api.get<Manifest[]>(`/organizations/${organization.id}/connectors`),
      id ? api.get<Connection>(`${base}/${id}`) : Promise.resolve(undefined),
    ]);
    return { manifests, connection };
  });

  if (load.error !== undefined) return <ErrorNotice error={load.error} onRetry={load.reload} />;
  if (!load.data) return <Loading label="Loading the form" />;
  return (
    <Form
      key={`${base}/${id ?? "new"}`}
      base={base}
      channels={channels}
      manifests={load.data.manifests.filter(
        (m) =>
          (m.category === "messaging") === channels || m.id === load.data!.connection?.connector_id,
      )}
      connection={load.data.connection}
      back={(channels ? notificationsPath : connectionsPath)(
        organization.id,
        project.id,
        environment.id,
      )}
    />
  );
}

/** Settings in a fixed key order, to tell whether anything was changed. */
const canonical = (value: unknown): string =>
  JSON.stringify(value, (_, inner: unknown) =>
    inner && typeof inner === "object" && !Array.isArray(inner)
      ? Object.fromEntries(Object.entries(inner).sort(([a], [b]) => a.localeCompare(b)))
      : inner,
  );

const REENTER = "Enter the credentials again when settings change.";

function Form({
  base,
  manifests,
  connection,
  channels,
  back,
}: {
  channels: boolean;
  base: string;
  manifests: Manifest[];
  connection: Connection | undefined;
  back: string;
}) {
  const { api } = useServices();
  const navigate = useNavigate();
  const [connectorId, setConnectorId] = useState(connection?.connector_id ?? manifests[0]?.id);
  const manifest = manifests.find((m) => m.id === connectorId);
  const [name, setName] = useState(connection?.name ?? "");
  const [writes, setWrites] = useState(connection?.writes ?? false);
  const [values, setValues] = useState(() =>
    manifest ? initialValues(manifest, connection?.config) : {},
  );
  const [errors, setErrors] = useState<Record<string, string>>({});
  const [refusals, setRefusals] = useState<string[]>([]);
  const [failure, setFailure] = useState<unknown>();
  const [result, setResult] = useState<TestResult>();
  const [busy, setBusy] = useState<"test" | "save">();

  if (!manifest)
    return <p role="alert">The connector of this connection is not installed any more.</p>;

  const fields = visibleFields(manifest, values);
  const stored = connection?.credentials?.map((c) => c.name) ?? [];

  const clear = () => {
    setErrors({});
    setRefusals([]);
    setFailure(undefined);
    setResult(undefined);
  };
  const change = (key: string, value: Value) => {
    clear();
    setValues({ ...values, [key]: value });
  };
  const choose = (next: Manifest) => {
    clear();
    setConnectorId(next.id);
    setValues(initialValues(next));
    setWrites(false);
  };

  /** What would be sent, or nothing when the form already shows why it cannot be. */
  function prepare(saving: boolean) {
    const built = build(manifest!, values);
    // A credential that is stored is not missing; it only has to be entered again when the
    // settings change, which is checked below.
    const storedKeys = new Set(
      fields.filter((f) => f.part === "auth" && stored.includes(f.name)).map((f) => f.key),
    );
    const problems = Object.fromEntries(
      Object.entries(built.problems).filter(
        ([key, text]) => !(storedKeys.has(key) && text === "Required."),
      ),
    );
    if (saving && !name.trim()) problems.name = "Required.";
    const before = connection && build(manifest!, initialValues(manifest!, connection.config));
    const configChanged = !before || canonical(before.config) !== canonical(built.config);
    const entered = Object.keys(built.credentials).length > 0;
    const authFields = fields.filter((f) => f.part === "auth");
    // Stored credentials are never sent to settings they were not entered for.
    if (configChanged && !entered && stored.length > 0) {
      for (const field of authFields) problems[field.key] ??= REENTER;
    }
    if (Object.keys(problems).length > 0) {
      clear();
      setErrors(problems);
      return undefined;
    }
    return { built, configChanged, entered, authFields };
  }

  function refuse(error: unknown) {
    if (error instanceof ApiError && error.details.length > 0) {
      const placed = placeIssues([...fields.map((f) => f.key), "name"], error.details);
      setErrors(placed.byField);
      setRefusals(placed.other);
      if (placed.other.length === 0) return;
    }
    setFailure(error);
  }

  async function run(kind: "test" | "save", action: () => Promise<void>) {
    clear();
    setBusy(kind);
    try {
      await action();
    } catch (error) {
      refuse(error);
    }
    setBusy(undefined);
  }

  function test() {
    const ready = prepare(false);
    if (!ready) return;
    const { built, configChanged, entered } = ready;
    void run("test", async () => {
      // Unchanged settings are tested with the stored credentials; anything else is a draft,
      // which only ever uses what is typed here.
      const answer =
        connection && !configChanged && !entered
          ? await api.post<TestResult>(`${base}/${connection.id}/test`)
          : await api.post<TestResult>(`${base}/test`, {
              connector_id: manifest!.id,
              config: built.config,
              credentials: built.credentials,
            });
      setResult(answer);
    });
  }

  function save(event: FormEvent) {
    event.preventDefault();
    const ready = prepare(true);
    if (!ready) return;
    const { built, configChanged, entered, authFields } = ready;
    const allowWrites = mayAllowWrites(manifest!) && writes;
    void run("save", async () => {
      if (!connection) {
        await api.post(base, {
          connector_id: manifest!.id,
          name: name.trim(),
          config: built.config,
          ...(entered ? { credentials: built.credentials } : {}),
          writes: allowWrites,
        });
      } else {
        // An empty set removes what is stored, for a choice that uses no credential.
        const drop = configChanged && stored.length > 0 && authFields.length === 0;
        const changes = {
          ...(name.trim() !== connection.name ? { name: name.trim() } : {}),
          ...(allowWrites !== connection.writes ? { writes: allowWrites } : {}),
          ...(configChanged ? { config: built.config } : {}),
          ...(entered || drop ? { credentials: built.credentials } : {}),
        };
        if (Object.keys(changes).length > 0) {
          await api.patch(`${base}/${connection.id}`, changes);
        }
      }
      navigate(back);
    });
  }

  return (
    <>
      <PageHead
        title={connection ? `Edit ${connection.name}` : channels ? "New channel" : "New connection"}
        subtitle={
          channels
            ? "Where messages go. The form comes from the provider"
            : "The form comes from the connector, so every connector gets one"
        }
      >
        <Link className="button button-ghost" to={back}>
          {channels ? "Back to notifications" : "Back to connections"}
        </Link>
      </PageHead>
      <div className="form-grid">
        <fieldset className="card connectors" disabled={connection !== undefined}>
          <legend>{channels ? "Provider" : "Connector"}</legend>
          {manifests.map((m) => (
            <label key={m.id} className="choice">
              <input
                type="radio"
                name="connector"
                checked={m.id === manifest.id}
                onChange={() => choose(m)}
              />
              <span>
                <strong>{m.name}</strong>
                <small>{m.protocol}</small>
              </span>
            </label>
          ))}
        </fieldset>

        <form className="card" onSubmit={save} noValidate>
          <h2>Settings</h2>
          <div className="field">
            <label htmlFor="connection-name">
              Name<span className="required"> (required)</span>
            </label>
            <input
              id="connection-name"
              maxLength={100}
              value={name}
              aria-invalid={errors.name ? true : undefined}
              aria-describedby={errors.name ? "connection-name-error" : undefined}
              onChange={(event) => {
                clear();
                setName(event.target.value);
              }}
            />
            {errors.name && (
              <p className="error" id="connection-name-error">
                {errors.name}
              </p>
            )}
          </div>
          <SchemaFields
            fields={fields}
            values={values}
            errors={errors}
            stored={stored}
            onChange={change}
          />
          {mayAllowWrites(manifest) && (
            <div className="field">
              <label className="check">
                <input
                  type="checkbox"
                  checked={writes}
                  onChange={(event) => setWrites(event.target.checked)}
                />
                Allow writes
              </label>
              <p className="help">Off: only reads are possible.</p>
            </div>
          )}
          {refusals.map((text) => (
            <p key={text} className="error" role="alert">
              {text}
            </p>
          ))}
          {failure !== undefined && <ErrorNotice error={failure} />}
          <div className="actions">
            <button type="button" className="button" disabled={busy !== undefined} onClick={test}>
              {busy === "test" ? "Testing…" : channels ? "Test channel" : "Test connection"}
            </button>
            <button type="submit" className="button button-primary" disabled={busy !== undefined}>
              {busy === "save" ? "Saving…" : "Save"}
            </button>
          </div>
        </form>

        <section className="card" aria-live="polite">
          <h2>Test</h2>
          {result ? (
            <TestSummary result={result} />
          ) : (
            <p className="help">Check that the settings work before you save them.</p>
          )}
          <p className="help">Testing saves nothing.</p>
        </section>
      </div>
    </>
  );
}
