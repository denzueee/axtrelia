# 05 - Connector and notification provider contracts

Contracts are `[rec]` and version 0. They freeze only after the first vertical slice proves them. The slice has run (M7); [what it taught](#review-after-the-first-slice) is at the end of this page.

## Concepts

- **Connector**: reusable adapter code. **Connection**: a configured instance owned by an environment.
- **Provider**: notification adapter. **Channel**: a configured provider instance. A provider is a connector of category `messaging` and a channel is a connection of it (see below), so the manifest form, the encrypted credentials, the address guard and the catalogue are the ones every connector already has.
- Protocol-specific behavior stays inside the adapter crate. Workflows see only typed operations and canonical events.

## Manifest (one JSON file per plugin, validated at build and at install)

```json
{
  "manifest_version": 1,
  "id": "modbus-tcp",
  "name": "Modbus TCP",
  "version": "0.1.0",
  "category": "industrial",
  "protocol": "modbus-tcp",
  "runtime_compat": ">=0.1 <0.2",
  "capabilities": ["read", "subscribe-poll"],
  "operations": [
    { "id": "read_registers", "kind": "read", "input_schema": {}, "output_schema": {} }
  ],
  "config_schema": {},
  "auth_schema": {},
  "ui_schema": {},
  "required_permissions": ["connection.test"],
  "network": { "egress": "private-allowed" },
  "security": { "writes": "none" },
  "docs_url": ""
}
```

`config_schema`, `auth_schema` and operation schemas are JSON Schema (draft 2020-12). The web app renders forms only from these schemas; no connector-specific form code lives in the frontend. JSON objects carry no order, so `ui_schema.order.config` and `.auth` list the fields in the order a form shows them, and `ui_schema.order.input` does the same per operation (`{ "read_registers": ["table", "address", ...] }`). Every list names each property of its schema exactly once.

Some fields apply only to one choice, for example a token only to bearer authentication. `ui_schema.show_when` says so: `{ "auth/token": { "auth_type": ["bearer"] } }` shows the field `auth/token` only while the config field `auth_type` is one of the listed values. While the choice is unset it takes its schema `default`, so the choice must be `required` or have one. A form sends no hidden field. The choice is a config field with an `enum` that is itself always shown, and a hidden field cannot be `required` by the schema; a rule that is stricter than this stays in `Connector::validate`.

A manifest is checked when it is loaded (`connector-sdk`), and these are refused:

- `config_schema`, `auth_schema` or an operation's input schema that does not set `additionalProperties: false`;
- in `config_schema` and `auth_schema`, at any depth: a node without exactly one `type`, an array without `items`, an object whose other properties are neither refused nor of a declared shape, or a keyword outside `type`, `title`, `description`, `default`, `properties`, `required`, `additionalProperties`, `items`, `enum`, `const`, `format`, `pattern`, the length, range and count limits and `x-secret`. There are no `$ref`, combinators or pattern properties; a rule that needs them goes in `Connector::validate`;
- a secret in `config_schema`: anything marked `"x-secret": true`, or a property named like one (it ends in `password`, `passphrase`, `secret`, `secret key`, `access key`, `private key`, `api key`, `token`, `credential`, `authorization` or `cookie`, however it is spelled). Settings are stored as sent;
- a credential that is not a string, or one named like a secret without `"x-secret": true`;
- write operations, the `write` capability and `security.writes` that do not agree;
- a `ui_schema` with keys other than `order` and `show_when`;
- a `show_when` rule that names an undeclared or required field, or a choice that is not a listed value of an always shown `enum` field that is required or has a default;
- a `$ref` to a file or a URL anywhere. Validation never reads either.

A refused setting names the field and the broken rule, never the value.

## Connector traits

```rust
#[async_trait]
pub trait Connector: Send + Sync {
    fn manifest(&self) -> &Manifest;
    fn validate(&self, config: &Value, secrets: &Secrets) -> Result<(), ConfigError>; // default: the schemas
    async fn connect(&self, ctx: ConnectCtx, config: Value) -> Result<Box<dyn Session>, ConnectorError>;
}

#[async_trait]
pub trait Session: Send + Sync {
    async fn health(&self, ctx: &OpCtx) -> Health;
    async fn execute(&self, ctx: &OpCtx, op: &str, input: Value) -> Result<Value, ConnectorError>;
    async fn close(&self) {}
}
```

`ConnectCtx` carries the tenant, the connection's credentials already resolved, and the egress the connection is allowed. `OpCtx` carries the tenant, a cancellation token and a deadline. Polling is the runtime's job (M5): it calls a read operation on a schedule, so no `subscribe` exists in the trait yet. It is added when a push source needs it. Metrics and tracing handles come with the runtime.

Hosts call adapters only through `connector_sdk::host`, which validates settings before connecting, refuses undeclared operations, checks input and output against the schemas, cuts a call off at the deadline or on cancellation, never gives a public-only connector private egress, and closes a session even after a cancelled call. Retry, backoff and circuit breaking will wrap the same calls (M5); adapters do not implement them.

Writes (`kind: "write"`) are decided by the host, never by the adapter:

- **devices** (`category: industrial`): always refused. Enabling them needs a connection policy, `device.command.write`, an environment that permits it and an approval;
- **everything else**, for example creating a ticket over REST: refused unless the connection was opened for writes (`OpCtx.writes`, denied by default).

## Error taxonomy (shared)

`network`, `dns`, `tls`, `authentication`, `authorization`, `protocol`, `schema`, `timeout`, `unsupported_operation`, `rate_limited`, `internal`. Each error carries `retryable`, an optional remote status code and a message that is fixed text in the code, so it cannot carry a secret, a URL or part of a response.

## REST connector (built)

`connectors/rest`. Operations: `get` (read) and `send` (write: POST, PUT, PATCH, DELETE).

- Authentication: none, bearer token, basic, or an API key in a named header. Credentials over plain `http` need private egress, and then only private addresses are dialled.
- A path is appended to the base URL and cannot leave it; dot segments, encoded separators and `..;` are refused. Redirects are not followed; answers are limited to 1 MiB.
- `send` accepts an `idempotency_key`, sent as `Idempotency-Key`. Without one, a failed POST or PATCH is not marked retryable, because repeating it may repeat the effect; the host applies the same rule to any write it cuts off at the deadline.
- Extra headers may not be the reserved ones or look like a credential. Secrets of six characters or more are blanked out of answers that repeat them.

## Modbus TCP connector (built)

`connectors/modbus-tcp`, category `industrial`, no write operation and no credentials. One operation, `read_registers`: `table` (`holding`, `input`, `coils`, `discrete`), `address`, `count`, and optionally `data_type` (`u16`, `i16`, `u32`, `i32`, `f32`), `byte_order`, `word_order`, `scale`, `offset`.

- Settings: `host`, `port` (502), `unit_id` (1) and `timeout_ms` (3000). Only private addresses are dialled, and only where the installation allows private egress.
- A request asks for at most 125 registers or 2000 bits and may not pass address 65535. The device never sees anything else.
- Raw words are always returned. With a `data_type`, `values` holds the decoded numbers, `value * scale + offset`; a value that is not a number (a float NaN) is `null`. Devices lay 32-bit values out in four ways, so both orders are chosen per read: with `0x12345678`, `big`/`big` is `1234 5678`, `big` bytes with `little` words is `5678 1234`, and `little` bytes swaps the two bytes of each register. A wrong guess is silent, which is why the settings are explicit.
- One connection is kept and requests go one at a time. A call that is cut off drops the connection, so a late answer can never be taken for the next one. A connection the device closed while idle is replaced once, since a read changes nothing.
- A device's exception answers map to the shared taxonomy and keep the code as the status: 1 `unsupported_operation`, 2 and 3 `schema`, 4 `internal`, 5 and 6 `rate_limited` (retryable), 10 and 11 `network` (retryable), anything else `protocol`. Health means a Modbus server answered, an exception included.
- `modbus-sim` is the stand-in: a device in memory that can fall silent, hang up, send garbage, answer for another transaction or unit, send short data or a given exception. It refuses every write and keeps what it was asked.

## Telegram and Discord (built)

`connectors/telegram` and `connectors/discord`, category `messaging`, one write operation each: `send_message` with `text` and an `idempotency_key`. Sending is what a channel is for, so a messaging connection needs no "allow writes" switch. These two are the providers for now; a generic webhook, SMTP and others come later.

- Telegram: settings `chat_id`; credential `bot_token`. Text is 1 to 4096 characters, sent as plain text with link previews off. Health is `getMe`. The answer is a numeric `message_id`.
- Discord: a channel webhook. Credential `webhook_url`, checked against Discord's own hosts; optional setting `username`. Text is 1 to 2000 characters, sent with `allowed_mentions` empty so a message pings nobody, with `?wait=true` so the answer names the message. Health reads the webhook.
- Both map status to the shared taxonomy: 401 and 404 `authentication`, 403 `authorization`, 400 `protocol` (not retried), 429 `rate_limited` (retried), 5xx retryable. Errors carry fixed texts, never the provider's words, so a token or webhook address cannot leak through one.
- Neither service deduplicates, so a retry after an answer that was lost can send a message twice. Delivery is at least once; the operation takes the key, but neither service can use it, so only the record of deliveries keeps it.
- The facts about both APIs are in [the research note](research/2026-12-12-notification-providers.md).

A message is recorded in `deliveries` before it is sent and finished after: `accepted` (handed to the provider), `sent` (the provider named the message) or `failed` (with the class and a fixed text). `delivered` is not used: neither provider confirms reading or delivery. A `notify` node of a workflow and the test endpoint share one path, so both are recorded and audited the same way.

## Notification provider trait (planned)

Not built. The providers above are connectors, which kept the first two small. This trait stays here as the design for what a connector cannot express, such as delivery status lookups or message formats per provider.

```rust
#[async_trait]
pub trait Provider: Send + Sync {
    fn manifest(&self) -> &ProviderManifest;       // config_schema, secret fields, formats, limits, features
    fn validate_config(&self, cfg: &Value) -> Result<(), ConfigError>;
    async fn test(&self, ctx: &ProviderCtx, cfg: &Value) -> Result<TestReport, ProviderError>;
    fn validate_message(&self, msg: &Message) -> Result<(), MessageError>;
    async fn send(&self, ctx: &ProviderCtx, cfg: &Value, msg: RenderedMessage) -> Result<SendOutcome, ProviderError>;
    async fn status(&self, ctx: &ProviderCtx, handle: &DeliveryHandle) -> Result<DeliveryState, ProviderError> { Ok(DeliveryState::Unknown) }
}
```

Delivery states: `accepted` (our API took it), `queued`, `sent` (provider accepted), `delivered` (provider confirmed, only where supported), `failed`, `unknown`. A provider that cannot confirm delivery never reports `delivered`.

Provider details (token fields, limits, template rules) are read from each provider's official documentation when its crate is written. The earlier brief's examples for Telegram, Discord, WhatsApp, WebSocket and SMTP are `[unverified]` starting points.

## Routing and templates

Not built (templates are limited to `{{/pointer}}` filled in from the run, and a project cannot yet route by run result). Precedence, highest first: mandatory organization policy, project routing, workspace default, organization default, user preference (only for channels the policy allows). Lower levels cannot remove a mandatory channel.

Templates use a sandboxed engine without custom functions or I/O (candidate: MiniJinja, `[unverified]`; `[poc]` check autoescape and recursion limits). Variables come from a typed context (`tenant`, `project`, `device`, `alert`, `execution`, `event`). Outbound URLs go through the shared SSRF guard: no private ranges, loopback, link-local or metadata addresses unless a connector manifest explicitly allows private egress and the organization policy agrees.

## Conformance suite

`connector_sdk::testkit::check` runs a plugin against a stand-in for its target (a simulator or a stub server that ships with the plugin), with settings that work and one input per read operation:

- the settings are accepted; an unknown setting, an unknown credential and settings that are not an object are refused;
- it connects, reports healthy, and every read operation returns output matching its schema;
- no output repeats a credential marked `x-secret`;
- an unknown operation returns `unsupported_operation`;
- every step finishes within its deadline.

The suite also runs each write operation that is not industrial: a fixture names the input for it, and a write is exercised with writes allowed, so a plugin cannot ship a write the suite never ran.

A plugin that fails the suite must not be registered. Each one runs the suite in its own tests, where its stand-in target lives; the registry test fails for a registered connector that does not.


## Review after the first slice

The slice (a Modbus read, a threshold, a business system, a chat) ran through REST, Modbus, Telegram and Discord, the workflow engine and the API. What held, and what changed:

**Held, and now treated as stable until a second user of it asks otherwise**
- The manifest: one JSON file with settings and credential schemas, `x-secret` fields, operations with input and output schemas, and a `ui_schema` for order. Four connectors, four different forms, no screen written for any of them.
- The shared error taxonomy and its retry default. Both a Modbus exception and a Telegram `429` fit it, and the engine's retry needed nothing else.
- Operations of kind `read` and `write`, with the host (not the connector) deciding whether a write is allowed.
- The conformance suite as the gate for registering a connector.

**Changed because of what was built**
- Providers are connectors of category `messaging`. A separate provider trait would have duplicated the manifest, the secret handling, the address guard and the screens for no gain. The trait below stays as the place for what a connector cannot say.
- The suite now runs write operations. It did not, and a connector could ship a write it never exercised.
- A messaging connection needs no "allow writes": sending is what it is for. A channel keeps its own screen, though it is a connection.
- Idempotency keys belong to an environment, not to an organization: the same workflow runs in staging and production.
- Delivery states are three, not six: `accepted`, `sent`, `failed`. Neither provider reports more.
- A message that already went out is never sent again, because neither provider can tell a repeat from a new message. The key protects a business system; the record of deliveries protects a chat.
- Errors of connectors carry fixed texts. A provider's own words may repeat a token.

**Still open, to settle with a second case**
- Routing (which channel for which result) and templates beyond `{{/pointer}}`. Nothing in the slice needed them.
- Whether `read` operations of a messaging provider (listing chats) are wanted.
- Streaming and subscriptions: every connector so far answers one request with one result.
