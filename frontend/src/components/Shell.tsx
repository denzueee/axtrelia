/** The frame of every signed-in screen: where you are, and in which environment. */
import {
  Link,
  NavLink,
  Outlet,
  useLocation,
  useNavigate,
  useOutletContext,
  useParams,
} from "react-router";

import {
  type Environment,
  type Organization,
  type Project,
  connectionsPath,
  loadEnvironments,
  loadOrganizations,
  loadTree,
} from "../lib/tenant.ts";
import { useLoad } from "../lib/useLoad.ts";
import { useServices } from "../services.ts";
import { devicesPath } from "../lib/devices.ts";
import { ErrorNotice, Loading, Logo } from "./ui.tsx";

export interface Tenant {
  organization: Organization;
  project: Project;
  environment: Environment;
}

export const useTenant = () => useOutletContext<Tenant>();

export function Shell() {
  const { api, auth } = useServices();
  const navigate = useNavigate();
  // Switching environment keeps the section you are in.
  const inDevices = useLocation().pathname.split("/")[7] === "devices";
  const { org = "", project: projectId = "", env = "" } = useParams();
  const load = useLoad(`${org}/${projectId}`, async () => {
    const [{ me, organizations }, tree, environments] = await Promise.all([
      loadOrganizations(api),
      loadTree(api, org),
      loadEnvironments(api, org, projectId),
    ]);
    return { me, organizations, tree, environments };
  });

  if (load.error)
    return (
      <main className="alone">
        <ErrorNotice error={load.error} onRetry={load.reload} />
        <Link to="/">Go to your projects</Link>
      </main>
    );
  if (!load.data) return <Loading label="Loading your workspace" />;

  const { me, organizations, tree, environments } = load.data;
  const organization = organizations.find((o) => o.id === org);
  const project = tree.flatMap((node) => node.projects).find((p) => p.id === projectId);
  const environment = environments.find((e) => e.id === env);
  if (!organization || !project || !environment)
    return (
      <main className="alone">
        <h1>Not found</h1>
        <p>This project or environment does not exist, or you cannot see it.</p>
        <Link to="/">Go to your projects</Link>
      </main>
    );

  return (
    <div className="shell">
      <nav className="sidebar" aria-label="Main">
        <Logo />
        <div className="switcher">
          <label>
            Organization
            <select
              value={organization.id}
              onChange={(event) => navigate(`/o/${event.target.value}`)}
            >
              {organizations.map((o) => (
                <option key={o.id} value={o.id}>
                  {o.name}
                </option>
              ))}
            </select>
          </label>
          <label>
            Project
            <select
              value={project.id}
              onChange={(event) => navigate(`/o/${org}/p/${event.target.value}`)}
            >
              {tree.map(({ workspace, projects }) => (
                <optgroup key={workspace.id} label={workspace.name}>
                  {projects.map((p) => (
                    <option key={p.id} value={p.id}>
                      {p.name}
                    </option>
                  ))}
                </optgroup>
              ))}
            </select>
          </label>
        </div>
        <p className="group">Build</p>
        <NavLink to={connectionsPath(org, project.id, environment.id)}>Connections</NavLink>
        <p className="group">Monitor</p>
        <NavLink to={devicesPath(org, project.id, environment.id)}>Devices</NavLink>
        <div className="user">
          <span>{me.user.display_name ?? "Signed in"}</span>
          <button type="button" className="button button-nav" onClick={() => void auth.signOut()}>
            Sign out
          </button>
        </div>
      </nav>
      <div className="main">
        <header className="topbar">
          <p className="crumbs">
            {organization.name} <span aria-hidden="true">/</span> <strong>{project.name}</strong>
          </p>
          <label className={`environment environment-${environment.kind}`}>
            Environment
            <select
              value={environment.id}
              onChange={(event) =>
                navigate(
                  (inDevices ? devicesPath : connectionsPath)(org, project.id, event.target.value),
                )
              }
            >
              {environments.map((e) => (
                <option key={e.id} value={e.id}>
                  {e.name}
                </option>
              ))}
            </select>
          </label>
        </header>
        <main className="content">
          <Outlet context={{ organization, project, environment } satisfies Tenant} />
        </main>
      </div>
    </div>
  );
}
