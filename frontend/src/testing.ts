/** A stand-in for the control API, for tests: it keeps what is created and records each call. */
import { type Api, ApiError } from "./lib/api.ts";
import type { Connection, Manifest, TestResult } from "./lib/connections.ts";
import type { Environment, Organization, Project, Workspace } from "./lib/tenant.ts";

// The real manifest, so the form is tested against what the server sends.
import modbusManifest from "../../backend/crates/connectors/modbus-tcp/manifest.json";
import restManifest from "../../backend/crates/connectors/rest/manifest.json";

export const rest = restManifest as unknown as Manifest;
export const modbus = modbusManifest as unknown as Manifest;

export interface FakeData {
  organizations: Organization[];
  workspaces: (Workspace & { organization: string })[];
  projects: Project[];
  environments: Environment[];
  connections: (Connection & { environment: string })[];
  manifests: Manifest[];
}

export interface Call {
  method: string;
  path: string;
  body?: unknown;
}

export function seeded(): Partial<FakeData> {
  return {
    organizations: [{ id: "org_1", name: "Demo Industries" }],
    workspaces: [{ id: "wsp_1", name: "Plant North", organization: "org_1" }],
    projects: [{ id: "prj_1", workspace_id: "wsp_1", name: "Cooling loop" }],
    environments: [
      { id: "env_1", project_id: "prj_1", name: "Staging", kind: "staging" },
      { id: "env_2", project_id: "prj_1", name: "Production", kind: "production" },
    ],
  };
}

export function fakeApi(initial: Partial<FakeData> = {}) {
  const data: FakeData = {
    organizations: [],
    workspaces: [],
    projects: [],
    environments: [],
    connections: [],
    ...structuredClone(initial),
    manifests: initial.manifests ?? [rest],
  };
  const calls: Call[] = [];
  const failures: { method: string; suffix: string; error: ApiError }[] = [];
  let testResult: TestResult = {
    ok: true,
    error_class: null,
    message: null,
    retryable: null,
    status: null,
    latency_ms: 12,
    checked_at: "2026-01-01T00:00:00Z",
  };

  async function handle(method: string, path: string, body?: unknown): Promise<unknown> {
    calls.push({ method, path, body });
    const failing = failures.findIndex((f) => f.method === method && path.endsWith(f.suffix));
    if (failing >= 0) throw failures.splice(failing, 1)[0]!.error;

    const parts = path.split("/").slice(1);
    const [root, organization] = parts;
    const input = (body ?? {}) as Record<string, unknown>;
    if (path === "/me") {
      return {
        user: { id: "usr_1", display_name: "Ada Rivera" },
        memberships: data.organizations.map((o, i) => ({
          id: `mbr_${i + 1}`,
          organization_id: o.id,
          status: "active",
        })),
      };
    }
    if (root !== "organizations") throw notFound();
    if (parts.length === 1) {
      const created = { id: `org_${data.organizations.length + 1}`, name: String(input.name) };
      data.organizations.push(created);
      return created;
    }
    const org = organization!;
    if (parts.length === 2) return data.organizations.find((o) => o.id === org) ?? fail();
    if (parts[2] === "connectors") return data.manifests;
    if (parts[2] === "workspaces" && parts.length === 3) {
      if (method === "GET") return data.workspaces.filter((w) => w.organization === org);
      const created = {
        id: `wsp_${data.workspaces.length + 1}`,
        name: String(input.name),
        organization: org,
      };
      data.workspaces.push(created);
      return created;
    }
    if (parts[2] === "workspaces") {
      const workspace = parts[3]!;
      if (method === "GET") return data.projects.filter((p) => p.workspace_id === workspace);
      const created = {
        id: `prj_${data.projects.length + 1}`,
        workspace_id: workspace,
        name: String(input.name),
      };
      data.projects.push(created);
      return created;
    }
    const project = parts[3]!;
    if (parts.length === 5) {
      if (method === "GET") return data.environments.filter((e) => e.project_id === project);
      const created = {
        ...(input as { name: string; kind: Environment["kind"] }),
        id: `env_${data.environments.length + 1}`,
        project_id: project,
      };
      data.environments.push(created);
      return created;
    }
    const environment = parts[5]!;
    const [id, action] = parts.slice(7);
    if (id === "test" && !action) return testResult;
    if (action === "test") return testResult;
    if (!id) {
      if (method === "GET") {
        return data.connections.filter((c) => c.environment === environment);
      }
      const created = {
        id: `conn_${data.connections.length + 1}`,
        environment,
        environment_id: environment,
        connector_id: String(input.connector_id),
        connector_version: "0.1.0",
        name: String(input.name),
        config: input.config as Record<string, unknown>,
        writes: Boolean(input.writes),
        credentials: Object.keys((input.credentials ?? {}) as object).map((name) => ({
          name,
          version: 1,
          updated_at: null,
        })),
      };
      data.connections.push(created);
      return created;
    }
    const found = data.connections.find((c) => c.id === id) ?? fail();
    if (method === "DELETE") {
      data.connections.splice(data.connections.indexOf(found), 1);
      return undefined;
    }
    if (method === "PATCH") Object.assign(found, { ...input, credentials: found.credentials });
    return found;
  }

  const notFound = () => new ApiError(404, "NOT_FOUND", "Not found.", [], "req_test");
  const fail = (): never => {
    throw notFound();
  };

  const api: Api = {
    get: (path) => handle("GET", path) as never,
    post: (path, body) => handle("POST", path, body) as never,
    patch: (path, body) => handle("PATCH", path, body) as never,
    delete: (path) => handle("DELETE", path) as never,
  };

  return {
    ...api,
    data,
    calls,
    /** The next matching call is refused. */
    failNext(
      method: string,
      suffix: string,
      error = new ApiError(500, "INTERNAL", "Something went wrong.", [], "req_test"),
    ) {
      failures.push({ method, suffix, error });
    },
    answerTests(result: Partial<TestResult>) {
      testResult = { ...testResult, ...result };
    },
  };
}
