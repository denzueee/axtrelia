/** Creates or changes an asset. */
import { type FormEvent, useState } from "react";
import { Link, useNavigate, useParams } from "react-router";

import { useTenant } from "../components/Shell.tsx";
import { ErrorNotice, Loading, PageHead } from "../components/ui.tsx";
import { ApiError } from "../lib/api.ts";
import { type Asset, devicesPath, environmentApiPath, pick } from "../lib/devices.ts";
import { issueText } from "../lib/schema.ts";
import { useLoad } from "../lib/useLoad.ts";
import { useServices } from "../services.ts";

export function AssetForm() {
  const { api } = useServices();
  const { organization, project, environment } = useTenant();
  const { asset: id } = useParams();
  const base = environmentApiPath(organization.id, project.id, environment.id);
  const load = useLoad(`${base}/assets/${id ?? "new"}`, async () =>
    id ? pick(await api.get<Asset[]>(`${base}/assets`), id) : null,
  );

  if (load.error !== undefined) return <ErrorNotice error={load.error} onRetry={load.reload} />;
  if (load.data === undefined) return <Loading label="Loading the form" />;
  return (
    <Form
      key={id ?? "new"}
      base={base}
      asset={load.data}
      back={devicesPath(organization.id, project.id, environment.id)}
    />
  );
}

function Form({ base, asset, back }: { base: string; asset: Asset | null; back: string }) {
  const { api } = useServices();
  const navigate = useNavigate();
  const [name, setName] = useState(asset?.name ?? "");
  const [description, setDescription] = useState(asset?.description ?? "");
  const [problem, setProblem] = useState<string>();
  const [failure, setFailure] = useState<unknown>();
  const [busy, setBusy] = useState(false);

  async function save(event: FormEvent) {
    event.preventDefault();
    setFailure(undefined);
    if (!name.trim()) {
      setProblem("Required.");
      return;
    }
    setProblem(undefined);
    setBusy(true);
    try {
      const body = { name: name.trim(), description: description.trim() };
      if (asset) await api.patch(`${base}/assets/${asset.id}`, body);
      else await api.post(`${base}/assets`, body);
      navigate(back);
    } catch (error) {
      const named = error instanceof ApiError && error.details.find((d) => d.field === "name");
      if (named) setProblem(issueText(named.issue));
      else setFailure(error);
    }
    setBusy(false);
  }

  return (
    <>
      <PageHead
        title={asset ? `Edit ${asset.name}` : "New asset"}
        subtitle="A machine or system whose values you want to watch"
      >
        <Link className="button button-ghost" to={back}>
          Back to devices
        </Link>
      </PageHead>
      <form className="card narrow" onSubmit={(event) => void save(event)} noValidate>
        <div className="field">
          <label htmlFor="asset-name">
            Name<span className="required"> (required)</span>
          </label>
          <input
            id="asset-name"
            maxLength={100}
            value={name}
            aria-invalid={problem ? true : undefined}
            aria-describedby={problem ? "asset-name-error" : undefined}
            onChange={(event) => setName(event.target.value)}
          />
          {problem && (
            <p className="error" id="asset-name-error">
              {problem}
            </p>
          )}
        </div>
        <div className="field">
          <label htmlFor="asset-description">Description</label>
          <textarea
            id="asset-description"
            rows={3}
            maxLength={500}
            value={description}
            onChange={(event) => setDescription(event.target.value)}
          />
        </div>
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
