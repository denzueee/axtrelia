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
import { dashboardPath } from "../lib/overview.ts";
import { auditPath, membersPath, settingsPath } from "../lib/govern.ts";
import { deploymentsPath } from "../lib/deployments.ts";
import { devicesPath } from "../lib/devices.ts";
import { notificationsPath } from "../lib/notifications.ts";
import { runtimesPath } from "../lib/runtimes.ts";
import { runsPath, workflowsPath } from "../lib/workflows.ts";
import { ErrorNotice, Loading, Logo } from "./ui.tsx";

export interface Tenant {
  organization: Organization;
  project: Project;
  environment: Environment;
  /** Asks the frame to read the layout again, after a workspace, project or environment is added. */
  reload: () => void;
}

export const useTenant = () => useOutletContext<Tenant>();

export function Shell() {
  const { api, auth } = useServices();
  const navigate = useNavigate();
  // Switching environment keeps the section you are in.
  const section = useLocation().pathname.split("/")[7];
  const sections: Record<string, typeof connectionsPath> = {
    devices: devicesPath,
    workflows: workflowsPath,
    notifications: notificationsPath,
    runs: runsPath,
    runtimes: runtimesPath,
    dashboard: dashboardPath,
    members: membersPath,
    audit: auditPath,
    settings: settingsPath,
    deployments: deploymentsPath,
  };
  const pathOfSection = (section && sections[section]) || connectionsPath;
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
        <p className="group">Monitor</p>
        <NavLink to={dashboardPath(org, project.id, environment.id)}>Dashboard</NavLink>
        <p className="group">Build</p>
        <NavLink to={connectionsPath(org, project.id, environment.id)}>Connections</NavLink>
        <NavLink to={workflowsPath(org, project.id, environment.id)}>Workflows</NavLink>
        <NavLink to={notificationsPath(org, project.id, environment.id)}>Notifications</NavLink>
        <p className="group">Operate</p>
        <NavLink to={deploymentsPath(org, project.id, environment.id)}>Deployments</NavLink>
        <NavLink to={devicesPath(org, project.id, environment.id)}>Devices</NavLink>
        <NavLink to={runtimesPath(org, project.id, environment.id)}>Runtimes</NavLink>
        <NavLink to={runsPath(org, project.id, environment.id)}>Runs</NavLink>
        <p className="group">Govern</p>
        <NavLink to={membersPath(org, project.id, environment.id)}>Members</NavLink>
        <NavLink to={auditPath(org, project.id, environment.id)}>Audit log</NavLink>
        <NavLink to={settingsPath(org, project.id, environment.id)}>Settings</NavLink>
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
              onChange={(event) => navigate(pathOfSection(org, project.id, event.target.value))}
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
          <Outlet
            context={{ organization, project, environment, reload: load.reload } satisfies Tenant}
          />
        </main>
      </div>
    </div>
  );
}
