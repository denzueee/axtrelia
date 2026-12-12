//! Connections of an environment. Settings are checked against the connector's manifest;
//! credentials go in and never come back out.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::time::{Duration, Instant as StdInstant};

use audit::{AuditEvent, Outcome};
use authz::Permission;
use authz::permissions::{SECRET_MANAGE, SECRET_VIEW_METADATA};
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use connections::{Actor, Change, Connection, Credential, NewConnection};
use connector_sdk::host::{self, ConnectFailure};
use connector_sdk::{
    ConfigError, ConnectCtx, Connector, ConnectorError, Egress, Health, OpCtx, Secrets,
};
use secrets::Keyring;
use serde::Deserialize;
use serde_json::{Value, json};
use shared_infra::db::begin;
use shared_kernel::{AppError, ConnectionId, EnvironmentId, ErrorDetail, TenantContext};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use uuid::Uuid;

use crate::access::{Tenant, audit_refusal};
use crate::caller::Caller;
use crate::error::{ApiError, REQUEST_ID, current_request_id, ok};
use crate::http::AppState;
use crate::input::{ApiJson, clean_name, invalid};

/// How long a connection test may take altogether.
pub(super) const TEST_DEADLINE: Duration = Duration::from_secs(15);

#[derive(Deserialize)]
pub struct Draft {
    connector_id: String,
    config: Value,
    #[serde(default)]
    credentials: BTreeMap<String, String>,
}

#[derive(Deserialize)]
pub struct NewBody {
    name: String,
    #[serde(default)]
    writes: bool,
    #[serde(flatten)]
    draft: Draft,
}

/// An absent field keeps what is stored; `credentials` replaces the whole set.
#[derive(Deserialize)]
pub struct ChangeBody {
    name: Option<String>,
    config: Option<Value>,
    writes: Option<bool>,
    credentials: Option<BTreeMap<String, String>>,
}

pub(super) fn environment(tenant: &Tenant) -> Result<EnvironmentId, ApiError> {
    Ok(tenant
        .resource
        .environment
        .map(|(id, _)| EnvironmentId(id))
        .ok_or(AppError::NotFound)?)
}

fn connection_id(params: &HashMap<String, String>) -> Result<ConnectionId, ApiError> {
    Ok(params
        .get("connection")
        .and_then(|v| ConnectionId::from_public(v))
        .ok_or(AppError::NotFound)?)
}

pub(super) fn connector(state: &AppState, id: &str) -> Result<Arc<dyn Connector>, ApiError> {
    state
        .connectors
        .iter()
        .find(|c| c.manifest().id() == id)
        .cloned()
        .ok_or_else(|| invalid("connector_id", "no such connector"))
}

pub(super) fn keyring(state: &AppState) -> Result<&Keyring, ApiError> {
    state
        .keyring
        .as_deref()
        .ok_or_else(|| ApiError(AppError::Unavailable("no key file is configured".into())))
}

pub(super) fn to_secrets<'a>(values: impl Iterator<Item = (&'a str, &'a str)>) -> Secrets {
    values.fold(Secrets::new(), |all, (name, value)| all.with(name, value))
}

fn body_secrets(values: &BTreeMap<String, String>) -> Secrets {
    to_secrets(values.iter().map(|(k, v)| (k.as_str(), v.as_str())))
}

fn to_credentials(values: &BTreeMap<String, String>) -> Vec<Credential> {
    values
        .iter()
        .map(|(name, value)| Credential::new(name.clone(), value.clone()))
        .collect()
}

fn settings_refused(error: ConfigError) -> ApiError {
    let details = error
        .0
        .into_iter()
        .map(|i| ErrorDetail {
            field: Some(i.field),
            issue: i.issue,
        })
        .collect();
    ApiError(AppError::Validation(details))
}

/// Whether any name or text in the settings holds a NUL.
pub(super) fn holds_nul(value: &Value) -> bool {
    match value {
        Value::String(text) => text.contains('\0'),
        Value::Array(items) => items.iter().any(holds_nul),
        Value::Object(map) => map.iter().any(|(k, v)| k.contains('\0') || holds_nul(v)),
        _ => false,
    }
}

/// The database cannot hold a NUL, and a URL parser drops one, so such settings could reach a
/// target and then fail to be recorded. They are refused before the connector sees them.
fn check_settings(
    connector: &dyn Connector,
    config: &Value,
    secrets: &Secrets,
) -> Result<(), ApiError> {
    if holds_nul(config) {
        return Err(invalid("config", "must not contain a NUL character"));
    }
    connector
        .validate(config, secrets)
        .map_err(settings_refused)
}

/// A second permission on the same environment, refused and recorded like the first.
async fn require(
    state: &AppState,
    caller: &Caller,
    tenant: &Tenant,
    permission: Permission,
) -> Result<(), ApiError> {
    let authz::Decision::Deny(reason) = tenant.allows(permission) else {
        return Ok(());
    };
    let mut tx = begin(&state.pool, &tenant.rls).await?;
    audit_refusal(
        &mut tx,
        tenant,
        caller.user.id.0,
        permission,
        &format!("{reason:?}"),
    )
    .await?;
    tx.commit().await?;
    Err(AppError::PermissionDenied.into())
}

/// Credential names and versions are shown only with `secret.view_metadata`. Values never.
fn connection_json(tenant: &Tenant, connection: &Connection) -> Value {
    let mut body = json!({
        "id": connection.id.public(),
        "environment_id": connection.environment_id.public(),
        "connector_id": connection.connector_id,
        "connector_version": connection.connector_version,
        "name": connection.name,
        "config": connection.config,
        "writes": connection.writes,
    });
    if tenant.allows(SECRET_VIEW_METADATA).is_allowed() {
        body["credentials"] = connection
            .credentials
            .iter()
            .map(|c| {
                json!({
                    "name": c.name,
                    "version": c.version,
                    "updated_at": c.updated_at.format(&Rfc3339).ok(),
                })
            })
            .collect();
    }
    body
}

pub async fn list(
    State(state): State<AppState>,
    tenant: Tenant,
) -> Result<impl IntoResponse, ApiError> {
    let environment = environment(&tenant)?;
    let mut tx = begin(&state.pool, &tenant.rls).await?;
    let all = connections::list(&mut tx, tenant.organization, environment).await?;
    let all: Vec<Value> = all.iter().map(|c| connection_json(&tenant, c)).collect();
    Ok(ok(json!(all)))
}

pub async fn get(
    State(state): State<AppState>,
    tenant: Tenant,
    Path(params): Path<HashMap<String, String>>,
) -> Result<impl IntoResponse, ApiError> {
    let id = connection_id(&params)?;
    let environment = environment(&tenant)?;
    let mut tx = begin(&state.pool, &tenant.rls).await?;
    let connection = connections::get(&mut tx, tenant.organization, environment, id).await?;
    Ok(ok(connection_json(&tenant, &connection)))
}

pub async fn create(
    State(state): State<AppState>,
    caller: Caller,
    tenant: Tenant,
    ApiJson(body): ApiJson<NewBody>,
) -> Result<impl IntoResponse, ApiError> {
    let environment = environment(&tenant)?;
    let name = clean_name(&body.name, 100)?;
    let draft = body.draft;
    let connector = connector(&state, &draft.connector_id)?;
    if !draft.credentials.is_empty() {
        require(&state, &caller, &tenant, SECRET_MANAGE).await?;
    }
    check_settings(
        connector.as_ref(),
        &draft.config,
        &body_secrets(&draft.credentials),
    )?;

    let manifest = connector.manifest().spec();
    let credentials = to_credentials(&draft.credentials);
    let keyring = keyring(&state)?;
    let request_id = current_request_id();
    let mut tx = begin(&state.pool, &tenant.rls).await?;
    let id = connections::create(
        &mut tx,
        keyring,
        tenant.organization,
        NewConnection {
            environment,
            connector_id: &manifest.id,
            connector_version: &manifest.version,
            name: &name,
            config: &draft.config,
            writes: body.writes,
            credentials: &credentials,
        },
        Actor {
            user: caller.user.id,
            request_id: Some(&request_id),
        },
    )
    .await?;
    let connection = connections::get(&mut tx, tenant.organization, environment, id).await?;
    tx.commit().await?;
    Ok((
        StatusCode::CREATED,
        ok(connection_json(&tenant, &connection)),
    ))
}

pub async fn update(
    State(state): State<AppState>,
    caller: Caller,
    tenant: Tenant,
    Path(params): Path<HashMap<String, String>>,
    ApiJson(body): ApiJson<ChangeBody>,
) -> Result<impl IntoResponse, ApiError> {
    let id = connection_id(&params)?;
    let environment = environment(&tenant)?;
    let name = body
        .name
        .as_deref()
        .map(|n| clean_name(n, 100))
        .transpose()?;
    if body.credentials.is_some() {
        require(&state, &caller, &tenant, SECRET_MANAGE).await?;
    }

    let keyring = keyring(&state)?;
    let request_id = current_request_id();
    let mut tx = begin(&state.pool, &tenant.rls).await?;
    let current =
        connections::get_for_update(&mut tx, tenant.organization, environment, id).await?;
    let config = body.config.as_ref();
    // What will be stored must be valid as a whole. New settings without new credentials are
    // only possible when none are stored; the store refuses the other case.
    let checked = match &body.credentials {
        Some(values) => Some(body_secrets(values)),
        None if config.is_some() && current.credentials.is_empty() => Some(Secrets::new()),
        None => None,
    };
    // Settings that pass here are now those of the installed version.
    let mut version = None;
    if let Some(secrets) = checked {
        let connector = connector(&state, &current.connector_id)?;
        check_settings(
            connector.as_ref(),
            config.unwrap_or(&current.config),
            &secrets,
        )?;
        version = Some(connector.manifest().spec().version.clone());
    }

    let credentials = body.credentials.as_ref().map(to_credentials);
    connections::update(
        &mut tx,
        keyring,
        tenant.organization,
        environment,
        id,
        Change {
            name: name.as_deref(),
            config,
            writes: body.writes,
            credentials: credentials.as_deref(),
            connector_version: version.as_deref(),
        },
        Actor {
            user: caller.user.id,
            request_id: Some(&request_id),
        },
    )
    .await?;
    let connection = connections::get(&mut tx, tenant.organization, environment, id).await?;
    tx.commit().await?;
    Ok(ok(connection_json(&tenant, &connection)))
}

pub async fn delete(
    State(state): State<AppState>,
    caller: Caller,
    tenant: Tenant,
    Path(params): Path<HashMap<String, String>>,
) -> Result<impl IntoResponse, ApiError> {
    let id = connection_id(&params)?;
    let environment = environment(&tenant)?;
    let request_id = current_request_id();
    let mut tx = begin(&state.pool, &tenant.rls).await?;
    connections::delete(
        &mut tx,
        tenant.organization,
        environment,
        id,
        Actor {
            user: caller.user.id,
            request_id: Some(&request_id),
        },
    )
    .await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Opens the connection and asks the target whether it is well. Nothing is changed there.
async fn probe(
    state: &AppState,
    tenant: &Tenant,
    connector: &dyn Connector,
    config: Value,
    secrets: Secrets,
) -> Result<Result<(), ConnectorError>, ConfigError> {
    let context = TenantContext::from_authenticated(tenant.organization);
    let op = OpCtx::new(context, tokio::time::Instant::now() + TEST_DEADLINE);
    let connect = ConnectCtx {
        tenant: context,
        secrets,
        egress: if state.private_egress {
            Egress::PrivateAllowed
        } else {
            Egress::Public
        },
    };
    let session = match host::connect(connector, &op, connect, config).await {
        Ok(session) => session,
        Err(ConnectFailure::Config(error)) => return Err(error),
        Err(ConnectFailure::Connector(error)) => return Ok(Err(error)),
    };
    let health = host::health(session.as_ref(), &op).await;
    // A target that does not take the goodbye does not change the result.
    let _ = host::close(session.as_ref()).await;
    Ok(match health {
        Health::Healthy => Ok(()),
        Health::Unhealthy(error) => Err(error),
    })
}

/// A failed test is a successful request: the answer says what failed.
fn test_json(result: &Result<(), ConnectorError>, started: StdInstant) -> Value {
    let error = result.as_ref().err();
    json!({
        "ok": error.is_none(),
        "error_class": error.map(|e| e.class),
        "message": error.map(|e| e.message),
        "retryable": error.map(|e| e.retryable),
        "status": error.and_then(|e| e.status),
        "latency_ms": u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
        "checked_at": OffsetDateTime::now_utc().format(&Rfc3339).ok(),
    })
}

async fn record_test(
    state: &AppState,
    user: Uuid,
    tenant: &Tenant,
    connection: Option<Uuid>,
    result: &Result<(), ConnectorError>,
    mut detail: Value,
) -> Result<(), ApiError> {
    detail["error_class"] = json!(result.as_ref().err().map(|e| e.class));
    let request_id = current_request_id();
    let mut tx = begin(&state.pool, &tenant.rls).await?;
    audit::record(
        &mut tx,
        &AuditEvent {
            organization_id: tenant.organization,
            actor_type: "user",
            actor_id: Some(user),
            action: "connection.test",
            resource_type: Some(if connection.is_some() {
                "connection"
            } else {
                "environment"
            }),
            resource_id: connection.or_else(|| tenant.resource.environment.map(|(id, _)| id)),
            outcome: if result.is_ok() {
                Outcome::Allowed
            } else {
                Outcome::Failed
            },
            request_id: Some(&request_id),
            detail: Some(detail),
        },
    )
    .await?;
    tx.commit().await?;
    Ok(())
}

/// One connection test: what to open and what to write down about it.
struct Test {
    connector: Arc<dyn Connector>,
    config: Value,
    secrets: Secrets,
    /// The stored connection, or none for a draft.
    connection: Option<Uuid>,
    detail: Value,
}

/// Probes and records in a task of its own. A caller that hangs up drops the handler, and by
/// then the target may have been reached.
async fn run_test(
    state: AppState,
    user: Uuid,
    tenant: Tenant,
    test: Test,
) -> Result<Value, ApiError> {
    let task = async move {
        let started = StdInstant::now();
        let result = probe(
            &state,
            &tenant,
            test.connector.as_ref(),
            test.config,
            test.secrets,
        )
        .await
        .map_err(settings_refused)?;
        record_test(&state, user, &tenant, test.connection, &result, test.detail).await?;
        Ok::<_, ApiError>(test_json(&result, started))
    };
    tokio::spawn(REQUEST_ID.scope(current_request_id(), task))
        .await
        .map_err(|e| ApiError(AppError::Internal(Box::new(e))))?
}

/// Tests settings that are not saved. Credentials come from the body only, never from a stored
/// connection, so a draft cannot borrow them for another server.
pub async fn test_draft(
    State(state): State<AppState>,
    caller: Caller,
    tenant: Tenant,
    ApiJson(draft): ApiJson<Draft>,
) -> Result<impl IntoResponse, ApiError> {
    let connector = connector(&state, &draft.connector_id)?;
    let secrets = body_secrets(&draft.credentials);
    check_settings(connector.as_ref(), &draft.config, &secrets)?;
    let test = Test {
        // The settings hold no secret, and recording them shows which addresses were tried.
        detail: json!({ "connector": draft.connector_id, "config": draft.config }),
        connector,
        config: draft.config,
        secrets,
        connection: None,
    };
    Ok(ok(run_test(state, caller.user.id.0, tenant, test).await?))
}

pub async fn test_stored(
    State(state): State<AppState>,
    caller: Caller,
    tenant: Tenant,
    Path(params): Path<HashMap<String, String>>,
) -> Result<impl IntoResponse, ApiError> {
    let id = connection_id(&params)?;
    let environment = environment(&tenant)?;
    let keyring = keyring(&state)?;
    // Settings and credentials are read together; the lock is released before the network
    // call, which works on that consistent copy.
    let mut tx = begin(&state.pool, &tenant.rls).await?;
    let (connection, credentials) =
        connections::resolve(&mut tx, keyring, tenant.organization, environment, id).await?;
    tx.commit().await?;

    let test = Test {
        connector: connector(&state, &connection.connector_id)?,
        detail: json!({ "connector": connection.connector_id }),
        secrets: to_secrets(
            credentials
                .iter()
                .map(|c| (c.name.as_str(), c.value.as_str())),
        ),
        config: connection.config,
        connection: Some(id.0),
    };
    Ok(ok(run_test(state, caller.user.id.0, tenant, test).await?))
}
