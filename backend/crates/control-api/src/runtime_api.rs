//! The calls an edge runtime makes. They are not made by a signed-in person, so they are not
//! part of `/api/v1`: a runtime proves who it is by signing each request with its own key
//! (see `edge-protocol`), and speaks for one environment of one organization only.
//!
//! Every failure to authenticate is the same `401`, whether the runtime is unknown, revoked or
//! wrong, so a caller learns nothing about which runtimes exist.

use axum::Router;
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, OriginalUri, State};
use axum::http::{HeaderMap, Method, StatusCode, header::AUTHORIZATION};
use axum::response::IntoResponse;
use axum::routing::{get, post};
use edge_protocol::{
    EnrolRequest, EnrolResponse, EnrolmentToken, Heartbeat, MAX_BATCH, ReadingBatch,
    decode_verifying_key, encode_key, key_id, parse_authorization, sign_bundle, verify_request,
};
use shared_infra::db::{RlsContext, begin};
use shared_kernel::{AppError, EnvironmentId, OrganizationId, RuntimeId, TenantContext};
use time::OffsetDateTime;

use crate::error::{ApiError, ok};
use crate::http::AppState;
use crate::input::invalid;

/// The most a runtime sends in one request. A batch of readings is far below it.
const MAX_BODY: usize = 1024 * 1024;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/enrol", post(enrol))
        .route("/bundle", get(bundle))
        .route("/readings", post(readings))
        .route("/heartbeat", post(heartbeat))
        .layer(DefaultBodyLimit::max(MAX_BODY))
}

struct Authed {
    organization: OrganizationId,
    runtime: RuntimeId,
    environment: EnvironmentId,
    context: RlsContext,
}

/// The runtime a request is from, if it signed the request with the key it enrolled with. The
/// organization it names only chooses where to look: row-level security finds nothing for a
/// runtime that is not in it.
async fn authenticate(
    state: &AppState,
    headers: &HeaderMap,
    method: &Method,
    path: &str,
    body: &[u8],
) -> Result<Authed, ApiError> {
    let unauthenticated = || ApiError(AppError::Unauthenticated);
    let header = headers
        .get(AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .ok_or_else(unauthenticated)?;
    let auth = parse_authorization(header).map_err(|_| unauthenticated())?;
    let organization =
        OrganizationId::from_public(&auth.organization).ok_or_else(unauthenticated)?;
    let runtime = RuntimeId::from_public(&auth.runtime).ok_or_else(unauthenticated)?;
    let context = RlsContext::tenant(TenantContext::from_authenticated(organization));
    let mut tx = begin(&state.pool, &context).await?;
    let (environment, key) = match runtimes::key_of(&mut tx, organization, runtime).await {
        Ok(found) => found,
        Err(runtimes::RuntimeError::Database(e)) => {
            return Err(crate::error::database_error(e).into());
        }
        Err(_) => return Err(unauthenticated()),
    };
    drop(tx);
    verify_request(
        &auth,
        &key,
        method.as_str(),
        path,
        body,
        OffsetDateTime::now_utc().unix_timestamp(),
    )
    .map_err(|_| unauthenticated())?;
    Ok(Authed {
        organization,
        runtime,
        environment,
        context,
    })
}

fn parse<T: serde::de::DeserializeOwned>(body: &[u8]) -> Result<T, ApiError> {
    serde_json::from_slice(body)
        .map_err(|_| invalid("body", "expected a JSON object with the required fields"))
}

/// Trades the one-time token and the runtime's public key for the control plane's public key.
/// No signature is possible yet, so the token is the proof; it works once.
async fn enrol(State(state): State<AppState>, body: Bytes) -> Result<impl IntoResponse, ApiError> {
    let request: EnrolRequest = parse(&body)?;
    let key = state.signing_key.as_ref().ok_or_else(|| {
        ApiError(AppError::Unavailable(
            "no bundle signing key is configured".into(),
        ))
    })?;
    let token = EnrolmentToken::parse(&request.token).ok_or(AppError::PermissionDenied)?;
    let organization =
        OrganizationId::from_public(&token.organization).ok_or(AppError::PermissionDenied)?;
    let runtime = RuntimeId::from_public(&token.runtime).ok_or(AppError::PermissionDenied)?;
    let public = decode_verifying_key(&request.public_key)
        .map_err(|_| invalid("public_key", "not_a_valid_key"))?;
    let mut tx = begin(
        &state.pool,
        &RlsContext::tenant(TenantContext::from_authenticated(organization)),
    )
    .await?;
    let enrolled = runtimes::enrol(
        &mut tx,
        organization,
        runtime,
        &token.secret,
        public.as_bytes(),
    )
    .await?;
    tx.commit().await?;
    tracing::info!(runtime = %runtime.public(), key = %key_id(&public), "a runtime enrolled");
    Ok(ok(EnrolResponse {
        organization: organization.public(),
        environment: enrolled.environment.public(),
        runtime: runtime.public(),
        signing_key: encode_key(key.verifying_key().as_bytes()),
    }))
}

/// What the runtime should run, signed. Asking is also how the control plane learns it is alive.
async fn bundle(
    State(state): State<AppState>,
    OriginalUri(uri): OriginalUri,
    method: Method,
    headers: HeaderMap,
) -> Result<impl IntoResponse, ApiError> {
    let who = authenticate(&state, &headers, &method, uri.path(), b"").await?;
    let key = state.signing_key.as_ref().ok_or_else(|| {
        ApiError(AppError::Unavailable(
            "no bundle signing key is configured".into(),
        ))
    })?;
    let mut tx = begin(&state.pool, &who.context).await?;
    let made =
        runtimes::assemble_bundle(&mut tx, who.organization, who.environment, who.runtime).await?;
    runtimes::heard(&mut tx, who.organization, who.runtime, None).await?;
    tx.commit().await?;
    let signed = sign_bundle(&made, key).map_err(|e| AppError::Internal(Box::new(e)))?;
    Ok(ok(signed))
}

/// A batch of readings. Each carries the key the runtime made for it, so sending a batch again
/// after an outage stores nothing twice.
async fn readings(
    State(state): State<AppState>,
    OriginalUri(uri): OriginalUri,
    method: Method,
    headers: HeaderMap,
    body: Bytes,
) -> Result<impl IntoResponse, ApiError> {
    let who = authenticate(&state, &headers, &method, uri.path(), &body).await?;
    let batch: ReadingBatch = parse(&body)?;
    if batch.readings.is_empty() || batch.readings.len() > MAX_BATCH {
        return Err(invalid("readings", "must_hold_1_to_500"));
    }
    for reading in &batch.readings {
        let keyed = !reading.key.is_empty() && reading.key.len() <= 200;
        let named = !reading.data_point.is_empty() && reading.data_point.len() <= 200;
        if !keyed || !named {
            return Err(invalid(
                "readings",
                "key_and_data_point_must_be_1_to_200_characters",
            ));
        }
    }
    let mut tx = begin(&state.pool, &who.context).await?;
    let result = runtimes::ingest(&mut tx, who.organization, who.runtime, &batch.readings)
        .await
        .map_err(|error| match error {
            // A time that does not parse is the sender's mistake.
            runtimes::RuntimeError::Refused => invalid("readings", "occurred_at_must_be_rfc3339"),
            other => other.into(),
        })?;
    runtimes::heard(&mut tx, who.organization, who.runtime, None).await?;
    tx.commit().await?;
    Ok((StatusCode::OK, ok(result)))
}

/// What the runtime says about itself, for the person looking at the screen.
async fn heartbeat(
    State(state): State<AppState>,
    OriginalUri(uri): OriginalUri,
    method: Method,
    headers: HeaderMap,
    body: Bytes,
) -> Result<impl IntoResponse, ApiError> {
    let who = authenticate(&state, &headers, &method, uri.path(), &body).await?;
    let beat: Heartbeat = parse(&body)?;
    let mut tx = begin(&state.pool, &who.context).await?;
    runtimes::heard(
        &mut tx,
        who.organization,
        who.runtime,
        Some((
            beat.bundle_sequence,
            i32::try_from(beat.buffered).unwrap_or(i32::MAX),
            i32::try_from(beat.dropped).unwrap_or(i32::MAX),
        )),
    )
    .await?;
    tx.commit().await?;
    Ok(ok(serde_json::json!({})))
}
