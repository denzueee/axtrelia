/**
 * Turns a connector manifest into form fields, and what was typed back into settings. Nothing
 * here knows a particular connector.
 */
import type { Manifest } from "./connections.ts";

export interface JsonSchema {
  type?: string;
  title?: string;
  description?: string;
  default?: unknown;
  enum?: unknown[];
  properties?: Record<string, JsonSchema>;
  required?: string[];
  additionalProperties?: boolean | JsonSchema;
  "x-secret"?: boolean;
  maxLength?: number;
}

export type Part = "config" | "auth" | "input";

export type Kind =
  "text" | "secret" | "choice" | "integer" | "number" | "boolean" | "pairs" | "json";

export interface Field {
  /** `config/base_url`, the same name a refusal of the server uses. */
  key: string;
  part: Part;
  name: string;
  kind: Kind;
  label: string;
  help?: string;
  required: boolean;
  options: unknown[];
  fallback?: unknown;
  maxLength?: number;
}

export type Pair = [name: string, value: string];
export type Value = string | boolean | Pair[];
export type Values = Record<string, Value>;

export interface Built {
  config: Record<string, unknown>;
  credentials: Record<string, string>;
  /** Field key to message, for what cannot be sent. */
  problems: Record<string, string>;
}

function kindOf(schema: JsonSchema): Kind {
  if (schema.enum) return "choice";
  if (schema["x-secret"]) return "secret";
  switch (schema.type) {
    case "string":
      return "text";
    case "integer":
    case "number":
    case "boolean":
      return schema.type;
    case "object": {
      const extra = schema.additionalProperties;
      return !schema.properties && typeof extra === "object" && extra.type === "string"
        ? "pairs"
        : "json";
    }
    default:
      return "json";
  }
}

const readable = (name: string) =>
  name.charAt(0).toUpperCase() + name.slice(1).replaceAll("_", " ");

function fieldsOf(schema: JsonSchema, order: string[] | undefined, part: Part): Field[] {
  const properties = schema.properties ?? {};
  return (order ?? Object.keys(properties)).flatMap((name) => {
    const property = properties[name];
    if (!property) return [];
    return [
      {
        key: `${part}/${name}`,
        part,
        name,
        kind: kindOf(property),
        label: property.title ?? readable(name),
        help: property.description,
        required: schema.required?.includes(name) ?? false,
        options: property.enum ?? [],
        fallback: property.default,
        maxLength: property.maxLength,
      },
    ];
  });
}

const partFields = (manifest: Manifest, part: "config" | "auth") =>
  fieldsOf(
    part === "config" ? manifest.config_schema : manifest.auth_schema,
    manifest.ui_schema?.order?.[part],
    part,
  );

export const allFields = (manifest: Manifest) => [
  ...partFields(manifest, "config"),
  ...partFields(manifest, "auth"),
];

/** The fields of one operation's input, in the order `ui_schema.order.input` gives. */
export function operationFields(manifest: Manifest, operation: string): Field[] {
  const found = manifest.operations.find((o) => o.id === operation);
  return found
    ? fieldsOf(found.input_schema, manifest.ui_schema?.order?.input?.[operation], "input")
    : [];
}

/** Where a reading is found by default: the first decoded value, when the operation has any. */
export function defaultValuePath(manifest: Manifest, operation: string): string {
  const found = manifest.operations.find((o) => o.id === operation);
  return found?.output_schema.properties?.values ? "/values/0" : "";
}

/** The fields that apply to what is chosen now (`ui_schema.show_when`). */
export function visibleFields(manifest: Manifest, values: Values): Field[] {
  const rules = manifest.ui_schema?.show_when ?? {};
  return allFields(manifest).filter((field) => {
    const rule = Object.entries(rules[field.key] ?? {})[0];
    if (!rule) return true;
    const [choice, allowed] = rule;
    const chosen = values[`config/${choice}`];
    const effective =
      chosen === undefined || chosen === ""
        ? String(manifest.config_schema.properties?.[choice]?.default ?? "")
        : String(chosen);
    return allowed.some((value) => String(value) === effective);
  });
}

function shown(field: Field, stored: unknown): Value {
  if (field.kind === "pairs") return Object.entries((stored ?? {}) as Record<string, string>);
  if (field.kind === "boolean") return stored === true;
  if (stored === undefined) return "";
  return field.kind === "json" ? JSON.stringify(stored, null, 2) : String(stored);
}

/** What the form shows at first: stored settings, else the defaults. Secrets start empty. */
export function initialValues(manifest: Manifest, config: Record<string, unknown> = {}): Values {
  const values: Values = {};
  for (const field of allFields(manifest)) {
    const stored = field.part === "config" ? (config[field.name] ?? field.fallback) : undefined;
    values[field.key] = shown(field, stored);
  }
  return values;
}

/** The same for an operation's input. */
export function initialInput(fields: Field[], input: Record<string, unknown> = {}): Values {
  return Object.fromEntries(
    fields.map((field) => [field.key, shown(field, input[field.name] ?? field.fallback)]),
  );
}

type Read = { value?: unknown; problem?: string };

function read(field: Field, raw: Value | undefined): Read {
  if (field.kind === "boolean") return { value: raw === true };
  if (field.kind === "pairs") {
    const pairs = ((raw ?? []) as Pair[]).filter(([name, value]) => name || value);
    if (pairs.length === 0) return {};
    if (pairs.some(([name]) => !name)) return { problem: "Give every line a name." };
    const names = new Set(pairs.map(([name]) => name.toLowerCase()));
    if (names.size !== pairs.length) return { problem: "A name is listed twice." };
    return { value: Object.fromEntries(pairs) };
  }
  const text = String(raw ?? "");
  if (text === "") return {};
  switch (field.kind) {
    case "choice":
      return { value: field.options.find((option) => String(option) === text) ?? text };
    case "integer":
    case "number": {
      const number = Number(text);
      const whole = field.kind === "integer";
      if (!Number.isFinite(number) || (whole && !Number.isInteger(number))) {
        return { problem: whole ? "Enter a whole number." : "Enter a number." };
      }
      return { value: number };
    }
    case "json":
      try {
        return { value: JSON.parse(text) as unknown };
      } catch {
        return { problem: "Enter valid JSON." };
      }
    default:
      return { value: text };
  }
}

/** The settings and credentials to send. Hidden and empty fields are left out. */
export function build(manifest: Manifest, values: Values): Built {
  const built: Built = { config: {}, credentials: {}, problems: {} };
  for (const field of visibleFields(manifest, values)) {
    const { value, problem } = read(field, values[field.key]);
    if (problem) built.problems[field.key] = problem;
    else if (value === undefined) {
      if (field.required) built.problems[field.key] = "Required.";
    } else if (field.part === "config") built.config[field.name] = value;
    else built.credentials[field.name] = value as string;
  }
  return built;
}

/** What an operation's input comes to; empty fields are left out. */
export function buildInput(fields: Field[], values: Values) {
  const input: Record<string, unknown> = {};
  const problems: Record<string, string> = {};
  for (const field of fields) {
    const { value, problem } = read(field, values[field.key]);
    if (problem) problems[field.key] = problem;
    else if (value === undefined) {
      if (field.required) problems[field.key] = "Required.";
    } else input[field.name] = value;
  }
  return { input, problems };
}

const ISSUES: Record<string, string> = {
  does_not_match_the_operation: "These values do not fit the operation. Check the ranges.",
  no_such_operation: "The connector has no such operation.",
  must_be_a_read_operation: "Only reading is possible here.",
  must_be_a_json_pointer: "Start with a slash, like /values/0.",
  no_such_thing_in_this_environment: "Not found in this environment.",
  too_long: "Too long.",
  operation_and_input_change_together: "The operation and its input change together.",
  must_not_contain_nul: "Has a character that cannot be stored.",
  required: "Required.",
  address_not_allowed: "This address is not allowed.",
  not_an_http_url: "Enter an http or https address.",
  must_not_have_query_or_fragment: "Leave out everything from ? or #.",
  not_allowed: "Not allowed here.",
  not_allowed_in_a_header: "Has characters a header cannot carry.",
  has_control_characters: "Has control characters.",
  must_not_contain_a_colon: "Must not contain a colon.",
  looks_like_a_credential: "Looks like a credential. Use the authentication fields.",
  not_used_by_this_authentication: "Not used by this authentication.",
  required_when_settings_change: "Enter the credentials again when settings change.",
  pattern: "Not in the expected form.",
  format: "Not in the expected form.",
  maxLength: "Too long.",
  minLength: "Too short.",
  minimum: "Too small.",
  maximum: "Too large.",
  enum: "Not one of the choices.",
  type: "Wrong kind of value.",
  has_a_cycle: "The workflow loops back on itself. A run must always end.",
  no_such_node: "Goes to a node that is not defined.",
  not_reachable_from_start: "Nothing leads to this node from the start.",
  refers_to_a_node_that_has_not_run: "Uses the result of a node that may not have run by now.",
  not_a_reference: 'A reference must be {"$ref": "/node/field"}.',
  idempotency_key_is_set_by_the_engine: "Leave the idempotency key out: each run sets its own.",
  invalid_node_id:
    "A node id is lower case letters, digits and underscores, starting with a letter.",
  too_many_nodes: "At most 50 nodes.",
  too_large: "Too large.",
  too_deep: "Nested too deeply.",
  no_nodes: "Add at least one node.",
  must_be_an_object: "Must be a JSON object.",
  must_be_1_to_200_plain_characters: "Use 1 to 200 plain characters.",
  not_a_notification_channel: "This is not a notification channel.",
  must_be_1_to_500_characters: "Use 1 to 500 characters.",
  must_name_a_channel: "Name the channel to send through.",
  must_be_1_to_2000_characters: "Use 1 to 2000 characters.",
  bad_text_template: "The text has a {{/reference}} that is not closed or not valid.",
};

export const issueText = (issue: string) => ISSUES[issue] ?? `Refused (${issue}).`;

/**
 * Sorts the server's refusals onto the fields of the form. What belongs to no field shown is
 * returned apart, so that nothing is swallowed.
 */
export function placeIssues(keys: string[], details: { field: string | null; issue: string }[]) {
  const byField: Record<string, string> = {};
  const other: string[] = [];
  for (const { field, issue } of details) {
    const key = keys.find((k) => field === k || field?.startsWith(`${k}/`));
    if (!key) other.push(`${field ?? "Settings"}: ${issueText(issue)}`);
    else {
      const inside = field!.slice(key.length + 1);
      byField[key] ??= inside ? `${inside}: ${issueText(issue)}` : issueText(issue);
    }
  }
  return { byField, other };
}
