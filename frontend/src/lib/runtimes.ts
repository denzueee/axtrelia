/** Edge runtimes: the small programs that sit next to devices and report to the control plane. */

export type RuntimeStatus = "pending" | "active" | "revoked";

export interface Runtime {
  id: string;
  environment_id: string;
  name: string;
  poll_seconds: number;
  status: RuntimeStatus;
  enrolled_at: string | null;
  last_seen_at: string | null;
  bundle_sequence: number | null;
  buffered: number;
  dropped: number;
  created_at: string | null;
}

/** What making a runtime answers with. The token is not kept by the server and shows once. */
export interface MadeRuntime extends Runtime {
  enrolment_token: string;
  enrolment_valid_hours: number;
}

/** One reading a runtime sent. */
export interface StoredReading {
  key: string;
  data_point: string;
  occurred_at: string;
  received_at: string;
  value: unknown;
}

export const runtimesPath = (organization: string, project: string, environment: string) =>
  `/o/${organization}/p/${project}/e/${environment}/runtimes`;

/** A runtime that has been silent for this many polls is offline. */
const MISSED_POLLS = 3;

export type Health = { tone: "ok" | "warn" | "danger" | "info"; word: string };

/** What to tell a person about a runtime, from what the control plane last heard. */
export function healthOf(runtime: Runtime, now: Date): Health {
  if (runtime.status === "revoked") return { tone: "danger", word: "Revoked" };
  if (runtime.status === "pending") return { tone: "info", word: "Waiting for enrolment" };
  const seen = runtime.last_seen_at ? Date.parse(runtime.last_seen_at) : Number.NaN;
  if (Number.isNaN(seen)) return { tone: "warn", word: "Offline" };
  const quiet = (now.getTime() - seen) / 1000;
  // A little slack on top of the polls: a round also takes time to run.
  return quiet <= runtime.poll_seconds * MISSED_POLLS + 10
    ? { tone: "ok", word: "Online" }
    : { tone: "warn", word: "Offline" };
}

/** The line to run on the device. `control` is where the device reaches this installation. */
export function enrolCommand(control: string, token: string): string {
  return `axtrelia-edge enrol --control ${control} --token ${token}`;
}
