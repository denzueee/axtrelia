/** How the organization is laid out: workspaces, projects and environments, and your account. */
import { type FormEvent, useState } from "react";

import { useTenant } from "../components/Shell.tsx";
import { Badge, ErrorNotice, Loading, PageHead } from "../components/ui.tsx";
import { orgApiPath } from "../lib/govern.ts";
import {
  type Environment,
  type EnvironmentKind,
  type Project,
  type Workspace,
  loadEnvironments,
  loadOrganizations,
  loadTree,
} from "../lib/tenant.ts";
import { useKept, useLoad } from "../lib/useLoad.ts";
import { useServices } from "../services.ts";

const KINDS: EnvironmentKind[] = ["development", "staging", "production"];
const KIND_TONE = { development: "info", staging: "warn", production: "danger" } as const;

export function Settings() {
  const { api } = useServices();
  const { organization, reload: reloadFrame } = useTenant();
  const base = orgApiPath(organization.id);
  const load = useLoad(`${base}/settings`, async () => {
    const [{ me }, tree] = await Promise.all([
      loadOrganizations(api),
      loadTree(api, organization.id),
    ]);
    const projects = tree.flatMap((node) => node.projects);
    const lists = await Promise.all(
      projects.map((p) => loadEnvironments(api, organization.id, p.id)),
    );
    return {
      me,
      tree,
      environments: new Map(projects.map((p, i) => [p.id, lists[i]!])),
    };
  });
  const shown = useKept(base, load.data);
  // The switchers in the frame list the same things, so they are asked to read them again.
  const changed = () => {
    load.reload();
    reloadFrame();
  };

  return (
    <>
      <PageHead title="Settings" subtitle={`How ${organization.name} is laid out`} />
      {load.error !== undefined && <ErrorNotice error={load.error} onRetry={load.reload} />}
      {!shown && load.error === undefined && <Loading label="Loading settings" />}
      {shown && (
        <>
          <section className="card" aria-label="Your account">
            <h2>Your account</h2>
            <dl className="facts">
              <dt>Name</dt>
              <dd>{shown.me.user.display_name ?? "—"}</dd>
              <dt>User id</dt>
              <dd>
                <code>{shown.me.user.id}</code>
              </dd>
            </dl>
            <p className="help">
              Send your user id to an administrator and they can add you to an organization.
            </p>
          </section>

          <h2>Workspaces and projects</h2>
          <ul className="cards cards-wide">
            {shown.tree.map(({ workspace, projects }) => (
              <WorkspaceCard
                key={workspace.id}
                base={base}
                workspace={workspace}
                projects={projects}
                environments={shown.environments}
                onChanged={changed}
              />
            ))}
          </ul>
          <Adder
            label="Add a workspace"
            field="Workspace name"
            path={`${base}/workspaces`}
            onAdded={changed}
          />
        </>
      )}
    </>
  );
}

function WorkspaceCard({
  base,
  workspace,
  projects,
  environments,
  onChanged,
}: {
  base: string;
  workspace: Workspace;
  projects: Project[];
  environments: Map<string, Environment[]>;
  onChanged: () => void;
}) {
  return (
    <li className="card" aria-label={workspace.name}>
      <h3>{workspace.name}</h3>
      {projects.length === 0 && <p className="help">No project yet.</p>}
      {projects.map((project) => (
        <section key={project.id} className="project" aria-label={project.name}>
          <h4>{project.name}</h4>
          <ul className="grants">
            {(environments.get(project.id) ?? []).map((environment) => (
              <li key={environment.id} className="grant">
                <span>{environment.name}</span>
                <Badge tone={KIND_TONE[environment.kind]}>{environment.kind}</Badge>
              </li>
            ))}
          </ul>
          <EnvironmentAdder
            path={`${base}/projects/${project.id}/environments`}
            project={project.name}
            onAdded={onChanged}
          />
        </section>
      ))}
      <Adder
        label={`Add a project to ${workspace.name}`}
        field="Project name"
        path={`${base}/workspaces/${workspace.id}/projects`}
        onAdded={onChanged}
      />
    </li>
  );
}

/** A form of one name that makes one thing, closed until asked for. */
function Adder({
  label,
  field,
  path,
  onAdded,
}: {
  label: string;
  field: string;
  path: string;
  onAdded: () => void;
}) {
  const { api } = useServices();
  const [open, setOpen] = useState(false);
  const [name, setName] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<unknown>();

  async function submit(event: FormEvent) {
    event.preventDefault();
    if (!name.trim()) return;
    setBusy(true);
    setError(undefined);
    try {
      await api.post(path, { name: name.trim() });
      setName("");
      setOpen(false);
      onAdded();
    } catch (failure) {
      setError(failure);
    }
    setBusy(false);
  }

  if (!open)
    return (
      <div className="actions">
        <button type="button" className="button" onClick={() => setOpen(true)}>
          {label}
        </button>
      </div>
    );
  return (
    <form className="runform" onSubmit={(event) => void submit(event)} noValidate>
      <div className="field">
        <label htmlFor={path}>{field}</label>
        <input
          id={path}
          value={name}
          maxLength={60}
          autoFocus
          onChange={(event) => setName(event.target.value)}
        />
      </div>
      <div aria-live="polite">{error !== undefined && <ErrorNotice error={error} />}</div>
      <div className="actions">
        <button type="submit" className="button button-primary" disabled={busy || !name.trim()}>
          {busy ? "Adding…" : "Add"}
        </button>
        <button type="button" className="button button-ghost" onClick={() => setOpen(false)}>
          Cancel
        </button>
      </div>
    </form>
  );
}

function EnvironmentAdder({
  path,
  project,
  onAdded,
}: {
  path: string;
  project: string;
  onAdded: () => void;
}) {
  const { api } = useServices();
  const [open, setOpen] = useState(false);
  const [name, setName] = useState("");
  const [kind, setKind] = useState<EnvironmentKind>("staging");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<unknown>();

  async function submit(event: FormEvent) {
    event.preventDefault();
    if (!name.trim()) return;
    setBusy(true);
    setError(undefined);
    try {
      await api.post(path, { name: name.trim(), kind });
      setName("");
      setOpen(false);
      onAdded();
    } catch (failure) {
      setError(failure);
    }
    setBusy(false);
  }

  if (!open)
    return (
      <div className="actions">
        <button type="button" className="button" onClick={() => setOpen(true)}>
          Add an environment to {project}
        </button>
      </div>
    );
  return (
    <form className="runform" onSubmit={(event) => void submit(event)} noValidate>
      <div className="field">
        <label htmlFor={`${path}-name`}>Environment name</label>
        <input
          id={`${path}-name`}
          value={name}
          maxLength={60}
          autoFocus
          onChange={(event) => setName(event.target.value)}
        />
      </div>
      <div className="field">
        <label htmlFor={`${path}-kind`}>Kind</label>
        <select
          id={`${path}-kind`}
          value={kind}
          onChange={(event) => setKind(event.target.value as EnvironmentKind)}
        >
          {KINDS.map((k) => (
            <option key={k} value={k}>
              {k}
            </option>
          ))}
        </select>
        <small className="help">
          Production needs a second person to approve every deployment.
        </small>
      </div>
      <div aria-live="polite">{error !== undefined && <ErrorNotice error={error} />}</div>
      <div className="actions">
        <button type="submit" className="button button-primary" disabled={busy || !name.trim()}>
          {busy ? "Adding…" : "Add"}
        </button>
        <button type="button" className="button button-ghost" onClick={() => setOpen(false)}>
          Cancel
        </button>
      </div>
    </form>
  );
}
