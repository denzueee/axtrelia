/** Creates or changes a data point. The input fields come from the chosen operation. */
import { type FormEvent, useState } from "react";
import { Link, useNavigate, useParams } from "react-router";

import { SchemaFields } from "../components/SchemaFields.tsx";
import { useTenant } from "../components/Shell.tsx";
import { ErrorNotice, Loading, PageHead } from "../components/ui.tsx";
import { ApiError } from "../lib/api.ts";
import type { Connection, Manifest } from "../lib/connections.ts";
import {
  type Asset,
  type DataPoint,
  devicesPath,
  environmentApiPath,
  pick,
} from "../lib/devices.ts";
import {
  type Value,
  buildInput,
  defaultValuePath,
  initialInput,
  issueText,
  operationFields,
  placeIssues,
} from "../lib/schema.ts";
import { useLoad } from "../lib/useLoad.ts";
import { useServices } from "../services.ts";

export function PointForm() {
  const { api } = useServices();
  const { organization, project, environment } = useTenant();
  const { asset: assetId = "", point: pointId } = useParams();
  const base = environmentApiPath(organization.id, project.id, environment.id);
  const load = useLoad(`${base}/${assetId}/${pointId ?? "new"}`, async () => {
    const [assets, connections, manifests, points] = await Promise.all([
      api.get<Asset[]>(`${base}/assets`),
      api.get<Connection[]>(`${base}/connections`),
      api.get<Manifest[]>(`/organizations/${organization.id}/connectors`),
      pointId ? api.get<DataPoint[]>(`${base}/data-points`) : Promise.resolve([]),
    ]);
    return {
      asset: pick(assets, assetId),
      connections,
      manifests,
      point: pointId ? pick(points, pointId) : null,
    };
  });

  if (load.error !== undefined) return <ErrorNotice error={load.error} onRetry={load.reload} />;
  if (!load.data) return <Loading label="Loading the form" />;
  return (
    <Form
      key={`${assetId}/${pointId ?? "new"}`}
      base={base}
      back={devicesPath(organization.id, project.id, environment.id)}
      {...load.data}
    />
  );
}

/** The operations of a connection's connector that only read. */
const readOperations = (manifest: Manifest | undefined) =>
  manifest?.operations.filter((o) => o.kind === "read") ?? [];

function Form({
  base,
  back,
  asset,
  connections,
  manifests,
  point,
}: {
  base: string;
  back: string;
  asset: Asset;
  connections: Connection[];
  manifests: Manifest[];
  point: DataPoint | null;
}) {
  const { api } = useServices();
  const navigate = useNavigate();
  const manifestOf = (connection: string) =>
    manifests.find((m) => m.id === connections.find((c) => c.id === connection)?.connector_id);

  const [name, setName] = useState(point?.name ?? "");
  const [unit, setUnit] = useState(point?.unit ?? "");
  const [connectionId, setConnectionId] = useState(point?.connection_id ?? "");
  const [operation, setOperation] = useState(point?.operation ?? "");
  const [valuePath, setValuePath] = useState(point?.value_path ?? "");
  const manifest = manifestOf(connectionId);
  const fields = manifest ? operationFields(manifest, operation) : [];
  const [values, setValues] = useState(() => (manifest ? initialInput(fields, point?.input) : {}));
  const [errors, setErrors] = useState<Record<string, string>>({});
  const [refusals, setRefusals] = useState<string[]>([]);
  const [failure, setFailure] = useState<unknown>();
  const [busy, setBusy] = useState(false);

  const clear = () => {
    setErrors({});
    setRefusals([]);
    setFailure(undefined);
  };

  function chooseOperation(next: string, from: Manifest | undefined = manifest) {
    clear();
    setOperation(next);
    setValues(from ? initialInput(operationFields(from, next)) : {});
    setValuePath(from ? defaultValuePath(from, next) : "");
  }

  function chooseConnection(next: string) {
    setConnectionId(next);
    const picked = manifestOf(next);
    const first = readOperations(picked)[0]?.id ?? "";
    chooseOperation(first, picked);
  }

  async function save(event: FormEvent) {
    event.preventDefault();
    const problems: Record<string, string> = {};
    if (!name.trim()) problems.name = "Required.";
    if (!connectionId) problems.connection_id = "Choose a connection.";
    if (valuePath && !valuePath.startsWith("/")) {
      problems.value_path = "Start with a slash, like /values/0.";
    }
    const built = buildInput(fields, values);
    Object.assign(problems, built.problems);
    clear();
    if (Object.keys(problems).length > 0) {
      setErrors(problems);
      return;
    }
    setBusy(true);
    try {
      const common = {
        name: name.trim(),
        unit: unit.trim(),
        operation,
        input: built.input,
        value_path: valuePath,
      };
      if (point) await api.patch(`${base}/data-points/${point.id}`, common);
      else
        await api.post(`${base}/data-points`, {
          ...common,
          asset_id: asset.id,
          connection_id: connectionId,
        });
      navigate(back);
    } catch (error) {
      if (error instanceof ApiError && error.details.length > 0) {
        const keys = [...fields.map((f) => f.key), "name", "unit", "value_path", "connection_id"];
        const placed = placeIssues(keys, error.details);
        // `input` is refused as a whole, with no field to blame.
        const whole = placed.other.filter((text) => !text.startsWith("input:"));
        if (placed.other.length > whole.length) {
          const issue = error.details.find((d) => d.field === "input")?.issue ?? "";
          whole.push(issueText(issue));
        }
        setErrors(placed.byField);
        setRefusals(whole);
        if (whole.length === 0) setBusy(false);
        if (whole.length === 0) return;
      } else setFailure(error);
    }
    setBusy(false);
  }

  const readable = readOperations(manifest);
  const fieldError = (key: string) =>
    errors[key] && (
      <p className="error" id={`${key}-error`}>
        {errors[key]}
      </p>
    );

  return (
    <>
      <PageHead
        title={point ? `Edit ${point.name}` : "New data point"}
        subtitle={`A value read from ${asset.name}`}
      >
        <Link className="button button-ghost" to={back}>
          Back to devices
        </Link>
      </PageHead>
      <form className="card narrow" onSubmit={(event) => void save(event)} noValidate>
        <div className="field">
          <label htmlFor="point-name">
            Name<span className="required"> (required)</span>
          </label>
          <input
            id="point-name"
            maxLength={100}
            value={name}
            aria-invalid={errors.name ? true : undefined}
            aria-describedby={errors.name ? "name-error" : undefined}
            onChange={(event) => setName(event.target.value)}
          />
          {fieldError("name")}
        </div>
        <div className="field">
          <label htmlFor="point-unit">Unit</label>
          <input
            id="point-unit"
            maxLength={20}
            value={unit}
            aria-describedby={errors.unit ? "unit-error" : undefined}
            onChange={(event) => setUnit(event.target.value)}
          />
          {fieldError("unit")}
        </div>
        <div className="field">
          <label htmlFor="point-connection">
            Connection<span className="required"> (required)</span>
          </label>
          <select
            id="point-connection"
            value={connectionId}
            disabled={point !== null}
            aria-invalid={errors.connection_id ? true : undefined}
            aria-describedby={errors.connection_id ? "connection_id-error" : undefined}
            onChange={(event) => chooseConnection(event.target.value)}
          >
            <option value="">Choose one</option>
            {connections.map((c) => (
              <option key={c.id} value={c.id}>
                {c.name}
              </option>
            ))}
          </select>
          {point ? (
            <p className="help">The connection of a data point does not change.</p>
          ) : (
            connections.length === 0 && (
              <p className="help">Add a connection first; a data point is read through one.</p>
            )
          )}
          {fieldError("connection_id")}
        </div>
        {manifest && (
          <>
            <div className="field">
              <label htmlFor="point-operation">Operation</label>
              <select
                id="point-operation"
                value={operation}
                onChange={(event) => chooseOperation(event.target.value)}
              >
                {readable.map((o) => (
                  <option key={o.id} value={o.id}>
                    {o.id}
                  </option>
                ))}
              </select>
            </div>
            <SchemaFields
              fields={fields}
              values={values}
              errors={errors}
              onChange={(key: string, value: Value) => {
                clear();
                setValues({ ...values, [key]: value });
              }}
            />
            <div className="field">
              <label htmlFor="point-path">Value in the reading</label>
              <input
                id="point-path"
                className="mono"
                value={valuePath}
                spellCheck={false}
                aria-describedby="point-path-help"
                onChange={(event) => setValuePath(event.target.value)}
              />
              <p className="help" id="point-path-help">
                A path such as /values/0 picks one value out of the reading. Empty shows all of it.
              </p>
              {fieldError("value_path")}
            </div>
          </>
        )}
        {refusals.map((text) => (
          <p key={text} className="error" role="alert">
            {text}
          </p>
        ))}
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
