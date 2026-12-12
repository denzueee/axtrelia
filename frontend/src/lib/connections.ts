/** Connector manifests and connections, in the shapes the API sends. */
import type { JsonSchema } from "./schema.ts";

export interface Manifest {
  id: string;
  name: string;
  version: string;
  category: "industrial" | "web" | "database" | "messaging";
  protocol: string;
  capabilities: string[];
  config_schema: JsonSchema;
  auth_schema: JsonSchema;
  ui_schema?: {
    order?: { config?: string[]; auth?: string[] };
    show_when?: Record<string, Record<string, unknown[]>>;
  } | null;
}

export interface Connection {
  id: string;
  environment_id: string;
  connector_id: string;
  connector_version: string;
  name: string;
  config: Record<string, unknown>;
  writes: boolean;
  /** Absent for a caller without `secret.view_metadata`. Values are never sent. */
  credentials?: { name: string; version: number; updated_at: string | null }[];
}

export interface TestResult {
  ok: boolean;
  error_class: string | null;
  message: string | null;
  retryable: boolean | null;
  status: number | null;
  latency_ms: number;
  checked_at: string | null;
}

/** Devices are never written to, whatever a connection says (the host refuses). */
export const mayAllowWrites = (manifest: Manifest) =>
  manifest.capabilities.includes("write") && manifest.category !== "industrial";

export const connectionsApiPath = (organization: string, project: string, environment: string) =>
  `/organizations/${organization}/projects/${project}/environments/${environment}/connections`;
