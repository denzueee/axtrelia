/** Who may do what, what was done, and how the organization is laid out. */
import type { Environment, Project, Tree, Workspace } from "./tenant.ts";

export type ScopeType = "organization" | "workspace" | "project" | "environment";

export interface Binding {
  id: string;
  role: string;
  scope_type: ScopeType;
  scope_id: string;
  expires_at: string | null;
}

export type MemberStatus = "active" | "suspended";

export interface Member {
  id: string;
  user_id: string;
  display_name: string | null;
  status: MemberStatus;
  role_bindings: Binding[];
}

export interface Role {
  name: string;
  permissions: { permission: string; restricted: boolean }[];
}

export type Outcome = "allowed" | "denied" | "failed";

export interface AuditEntry {
  id: string;
  at: string | null;
  actor_type: string;
  actor_id: string | null;
  actor_name: string | null;
  action: string;
  resource_type: string | null;
  resource_id: string | null;
  outcome: Outcome;
  request_id: string | null;
  detail: unknown;
}

export interface AuditPage {
  events: AuditEntry[];
  next: string | null;
}

export const orgApiPath = (organization: string) => `/organizations/${organization}`;

const screen = (name: string) => (organization: string, project: string, environment: string) =>
  `/o/${organization}/p/${project}/e/${environment}/${name}`;

export const membersPath = screen("members");
export const auditPath = screen("audit");
export const settingsPath = screen("settings");

/** `organization_owner` as a person reads it. */
export function roleWord(name: string): string {
  const words = name.replaceAll("_", " ");
  return words.charAt(0).toUpperCase() + words.slice(1);
}

export const SCOPE_WORD: Record<ScopeType, string> = {
  organization: "Whole organization",
  workspace: "Workspace",
  project: "Project",
  environment: "Environment",
};

/** Everything a scope can be pointed at, with the name a person knows it by. */
export interface Places {
  organization: { id: string; name: string };
  workspaces: Workspace[];
  projects: Project[];
  environments: Environment[];
}

export function placesOf(
  organization: { id: string; name: string },
  tree: Tree,
  environments: Environment[],
): Places {
  return {
    organization,
    workspaces: tree.map((node) => node.workspace),
    projects: tree.flatMap((node) => node.projects),
    environments,
  };
}

/** The name of what a grant covers. An id that is not known is shown as it is. */
export function scopeName(binding: Pick<Binding, "scope_type" | "scope_id">, places: Places) {
  const named = (list: { id: string; name: string }[]) =>
    list.find((item) => item.id === binding.scope_id)?.name ?? binding.scope_id;
  switch (binding.scope_type) {
    case "organization":
      return places.organization.name;
    case "workspace":
      return named(places.workspaces);
    case "project":
      return named(places.projects);
    case "environment":
      return named(places.environments);
  }
}

/** The choices for a scope type: what a grant could be limited to. */
export function placesFor(type: ScopeType, places: Places): { id: string; name: string }[] {
  switch (type) {
    case "organization":
      return [places.organization];
    case "workspace":
      return places.workspaces;
    case "project":
      return places.projects;
    case "environment":
      return places.environments;
  }
}

/** A grant that ends soon or has ended. */
export function expiryWord(expiresAt: string | null, now: Date): string | null {
  if (!expiresAt) return null;
  const at = Date.parse(expiresAt);
  if (Number.isNaN(at)) return null;
  const day = expiresAt.slice(0, 10);
  return at <= now.getTime() ? `ended ${day}` : `until ${day}`;
}

/** Who did it, for a row of the trail. */
export function actorWord(entry: AuditEntry): string {
  if (entry.actor_name) return entry.actor_name;
  if (entry.actor_type === "user") return entry.actor_id ?? "A user";
  if (entry.actor_type === "runtime")
    return entry.actor_id ? `Runtime ${entry.actor_id}` : "A runtime";
  return entry.actor_type === "system" ? "The system" : entry.actor_type.replaceAll("_", " ");
}

export function auditQuery(filter: { action: string; outcome: string; before?: string | null }) {
  const query = new URLSearchParams({ limit: "50" });
  if (filter.action.trim()) query.set("action", filter.action.trim());
  if (filter.outcome) query.set("outcome", filter.outcome);
  if (filter.before) query.set("before", filter.before);
  return query.toString();
}
