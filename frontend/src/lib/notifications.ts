/** Notification channels and the record of what was sent through them. */

export interface Failure {
  class: string;
  message: string;
}

export type DeliveryState = "accepted" | "sent" | "failed";

/** One message, from the moment it was handed to a provider to the answer. */
export interface Delivery {
  id: string;
  connection_id: string;
  execution_id: string | null;
  node: string | null;
  kind: "workflow" | "test";
  text: string;
  state: DeliveryState;
  attempt: number;
  message_id: string | null;
  error: Failure | null;
  created_at: string | null;
  updated_at: string | null;
}

export const STATE_TONE = { accepted: "info", sent: "ok", failed: "danger" } as const;
export const STATE_WORD = {
  accepted: "Sending",
  sent: "Sent",
  failed: "Not sent",
} as const;

export const notificationsPath = (organization: string, project: string, environment: string) =>
  `/o/${organization}/p/${project}/e/${environment}/notifications`;

/** The start of a long message, for a table. */
export const excerpt = (text: string, length = 80) =>
  text.length <= length ? text : `${text.slice(0, length - 1).trimEnd()}…`;
