/** Organizations, workspaces, projects and environments, as the caller may see them. */
import type { Api } from "./api.ts";

export interface Organization {
  id: string;
  name: string;
}

export interface Workspace {
  id: string;
  name: string;
}

export interface Project {
  id: string;
  workspace_id: string;
  name: string;
}

export type EnvironmentKind = "development" | "staging" | "production";

export interface Environment {
  id: string;
  project_id: string;
  name: string;
  kind: EnvironmentKind;
}

export interface Me {
  user: { id: string; display_name: string | null };
  memberships: { id: string; organization_id: string; status: string }[];
}

export type Tree = { workspace: Workspace; projects: Project[] }[];

export async function loadOrganizations(api: Api) {
  const me = await api.get<Me>("/me");
  const active = me.memberships.filter((m) => m.status === "active");
  const organizations = await Promise.all(
    active.map((m) => api.get<Organization>(`/organizations/${m.organization_id}`)),
  );
  organizations.sort((a, b) => a.name.localeCompare(b.name));
  return { me, organizations };
}

export async function loadTree(api: Api, organization: string): Promise<Tree> {
  const base = `/organizations/${organization}/workspaces`;
  const workspaces = await api.get<Workspace[]>(base);
  return Promise.all(
    workspaces.map(async (workspace) => ({
      workspace,
      projects: await api.get<Project[]>(`${base}/${workspace.id}/projects`),
    })),
  );
}

export const loadEnvironments = (api: Api, organization: string, project: string) =>
  api.get<Environment[]>(`/organizations/${organization}/projects/${project}/environments`);

/** Where someone lands. Production is never picked for them. */
export function defaultEnvironment(environments: Environment[]): Environment | undefined {
  return (
    environments.find((e) => e.kind === "staging") ??
    environments.find((e) => e.kind === "development") ??
    environments[0]
  );
}

export const connectionsPath = (organization: string, project: string, environment: string) =>
  `/o/${organization}/p/${project}/e/${environment}/connections`;
