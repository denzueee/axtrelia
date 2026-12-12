import { type FormEvent, useState } from "react";
import { useNavigate, useSearchParams } from "react-router";

import { ErrorNotice, Logo } from "../components/ui.tsx";
import { setUp } from "../lib/setup.ts";
import { connectionsPath } from "../lib/tenant.ts";
import { useServices } from "../services.ts";

export function Welcome() {
  const { api, auth } = useServices();
  const navigate = useNavigate();
  const [params] = useSearchParams();
  const [organizationId, setOrganizationId] = useState(params.get("organization") ?? undefined);
  const [organization, setOrganization] = useState("");
  const [workspace, setWorkspace] = useState("");
  const [project, setProject] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<unknown>();

  async function submit(event: FormEvent) {
    event.preventDefault();
    setBusy(true);
    setError(undefined);
    try {
      const input = { organizationId, organization, workspace, project };
      const made = await setUp(api, input, setOrganizationId);
      navigate(connectionsPath(made.organization, made.project, made.environment));
    } catch (failure) {
      setError(failure);
      setBusy(false);
    }
  }

  const text = (label: string, value: string, set: (value: string) => void, help?: string) => (
    <div className="field">
      <label>
        {label}
        <input
          required
          maxLength={200}
          value={value}
          onChange={(event) => set(event.target.value)}
        />
      </label>
      {help && <p className="help">{help}</p>}
    </div>
  );

  return (
    <>
      <header className="plain-header">
        <Logo />
        <button type="button" className="button button-ghost" onClick={() => void auth.signOut()}>
          Sign out
        </button>
      </header>
      <main className="alone">
        <form className="card" onSubmit={submit}>
          <h1>{organizationId ? "Set up a project" : "Name your organization"}</h1>
          <p>Everything you connect belongs to it. No one outside it can see it.</p>
          {!organizationId && text("Organization name", organization, setOrganization)}
          {text(
            "First workspace",
            workspace,
            setWorkspace,
            "Usually a site, a building or a team.",
          )}
          {text("First project", project, setProject, "One system or line you want to watch.")}
          <p className="help">The project gets a staging and a production environment.</p>
          {error !== undefined && <ErrorNotice error={error} />}
          <button type="submit" className="button button-primary button-big" disabled={busy}>
            {busy ? "Creating…" : "Create"}
          </button>
        </form>
      </main>
    </>
  );
}
