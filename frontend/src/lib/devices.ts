import { ApiError } from "./api.ts";

/** Assets, the data points read from them, and a reading, in the shapes the API sends. */
export interface Asset {
  id: string;
  environment_id: string;
  name: string;
  description: string;
}

export interface DataPoint {
  id: string;
  environment_id: string;
  asset_id: string;
  connection_id: string;
  name: string;
  unit: string;
  operation: string;
  input: Record<string, unknown>;
  /** A JSON pointer into the reading; empty means all of it. */
  value_path: string;
}

export type Reading =
  | {
      ok: true;
      value: unknown;
      output: unknown;
      output_omitted: boolean;
      latency_ms: number;
      read_at: string | null;
    }
  | {
      ok: false;
      error_class: string;
      message: string;
      retryable: boolean;
      status: number | null;
      latency_ms: number;
      read_at: string | null;
    };

/** The API lists assets and data points; one is picked from the list. */
export function pick<T extends { id: string }>(list: T[], id: string | undefined): T {
  const found = list.find((item) => item.id === id);
  if (!found)
    throw new ApiError(404, "NOT_FOUND", "This does not exist, or you cannot see it.", [], "");
  return found;
}

export const environmentApiPath = (organization: string, project: string, environment: string) =>
  `/organizations/${organization}/projects/${project}/environments/${environment}`;

export const devicesPath = (organization: string, project: string, environment: string) =>
  `/o/${organization}/p/${project}/e/${environment}/devices`;

/** A reading as one line of text. No value is a dash, never a zero. */
export function showValue(value: unknown): string {
  if (value === undefined || value === null) return "—";
  if (typeof value === "string") return value;
  if (typeof value === "number" || typeof value === "boolean") return String(value);
  return JSON.stringify(value);
}
