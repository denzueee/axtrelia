# 05 - Connector and notification provider contracts

Contracts are `[rec]` and version 0. They freeze only after the first vertical slice proves them.

## Concepts

- **Connector**: reusable adapter code. **Connection**: a configured instance owned by a project.
- **Provider**: notification adapter. **Channel**: a configured provider instance with routing.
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

`config_schema`, `auth_schema` and operation schemas are JSON Schema. Fields marked `"x-secret": true` are stored through the secrets module and masked everywhere. The web app renders forms only from these schemas; no connector-specific form code lives in the frontend.

## Connector trait (Rust sketch)

```rust
#[async_trait]
pub trait Connector: Send + Sync {
    fn manifest(&self) -> &Manifest;
    fn validate_config(&self, cfg: &Value) -> Result<(), ConfigError>;
    async fn connect(&self, ctx: ConnectCtx, cfg: Value) -> Result<Box<dyn Session>, ConnectorError>;
}

#[async_trait]
pub trait Session: Send + Sync {
    async fn health(&self, ctx: &OpCtx) -> Health;
    async fn execute(&self, ctx: &OpCtx, op: &str, input: Value) -> Result<Value, ConnectorError>;
    async fn subscribe(&self, ctx: &OpCtx, spec: Value) -> Result<EventStream, ConnectorError> { Err(ConnectorError::Unsupported) }
    async fn close(&self);
}
```

`OpCtx` carries tenant context, cancellation token, deadline, a secrets resolver, a metrics and tracing handle. Timeout, retry, backoff and circuit-breaker logic live in `shared-infra`, applied by the host around `execute`; adapters do not reimplement them. Request/response is not forced: `subscribe` models polling and push.

Writes: `kind: "write"` operations are rejected by the host unless the connection's policy allows them, the caller has `device.command.write`, the environment permits it and an approval exists. The adapter never decides authorization.

## Error taxonomy (shared)

`network`, `dns`, `tls`, `authentication`, `authorization`, `protocol`, `schema`, `timeout`, `unsupported_operation`, `rate_limited`, `internal`. Each error carries `retryable: bool` and a redacted message.

## Notification provider trait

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

Precedence, highest first: mandatory organization policy, project routing, workspace default, organization default, user preference (only for channels the policy allows). Lower levels cannot remove a mandatory channel.

Templates use a sandboxed engine without custom functions or I/O (candidate: MiniJinja, `[unverified]`; `[poc]` check autoescape and recursion limits). Variables come from a typed context (`tenant`, `project`, `device`, `alert`, `execution`, `event`). Outbound URLs go through the shared SSRF guard: no private ranges, loopback, link-local or metadata addresses unless a connector manifest explicitly allows private egress and the organization policy agrees.

## Conformance suite

`connector-sdk::testkit` and `provider-sdk::testkit` run against any implementation:

- manifest and schemas validate; secret fields are marked;
- config with unknown or invalid fields is rejected with the right error class;
- `health`, `execute`, `close` respect cancellation and deadline;
- errors map to the taxonomy; no secret appears in an error string or log;
- unsupported operations return `Unsupported`;
- providers: message validation, `test`, state mapping, idempotent `send` with the same key;
- a mock server (Modbus simulator, HTTP stub) ships with each plugin so CI needs no real device.

A plugin that fails the suite cannot be registered (the registry test iterates all registered plugins).
