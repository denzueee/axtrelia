//! Messages sent through notification channels, and a test message to try a channel.
//!
//! A channel is a connection of a messaging provider, so it is made, changed and removed like
//! any connection. Here the messages sent through channels are read, and one is sent on demand.

use audit::{AuditEvent, Outcome};
use axum::extract::{Query, State};
use axum::response::IntoResponse;
use notifications::{Delivery, Kind, NotificationError};
use serde::Deserialize;
use serde_json::{Value, json};
use shared_infra::db::begin;
use shared_kernel::{AppError, ConnectionId, DeliveryId};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use super::connections::environment;
use crate::access::Tenant;
use crate::caller::Caller;
use crate::error::{ApiError, current_request_id, ok};
use crate::http::AppState;
use crate::input::{ApiJson, invalid};
use crate::workflow_runner::{Channel, Message};

const DEFAULT_TEXT: &str = "Test message from AXTRELIA. If you can read this, the channel works.";
const MAX_TEXT: usize = 500;
/// A test message goes out at most once in this many seconds per channel.
const TEST_EVERY: i32 = 10;

#[derive(Deserialize)]
pub struct TestBody {
    channel: String,
    text: Option<String>,
}

#[derive(Deserialize)]
pub struct Filter {
    limit: Option<i64>,
}

fn stamp(at: OffsetDateTime) -> Option<String> {
    at.format(&Rfc3339).ok()
}

fn delivery_json(d: &Delivery) -> Value {
    json!({
        "id": d.id.public(),
        "connection_id": d.connection_id.public(),
        "execution_id": d.execution_id.map(|e| e.public()),
        "node": d.node_id,
        "kind": match d.kind { Kind::Workflow => "workflow", Kind::Test => "test" },
        "text": d.text,
        "state": d.state.as_str(),
        "attempt": d.attempt,
        "message_id": d.provider_message_id,
        "error": d.error_class.as_ref().map(|class| json!({
            "class": class,
            "message": d.error_message,
        })),
        "created_at": stamp(d.created_at),
        "updated_at": stamp(d.updated_at),
    })
}

pub async fn list(
    State(state): State<AppState>,
    tenant: Tenant,
    Query(filter): Query<Filter>,
) -> Result<impl IntoResponse, ApiError> {
    let environment = environment(&tenant)?;
    let limit = filter.limit.unwrap_or(50).clamp(1, 200);
    let mut tx = begin(&state.pool, &tenant.rls).await?;
    let all = notifications::list(&mut tx, tenant.organization, environment, limit).await?;
    Ok(ok(all.iter().map(delivery_json).collect::<Vec<_>>()))
}

/// Sends one message through a channel to see that it works. The answer is the delivery, which
/// says whether the provider took it; a provider that refuses is an answer, not an error.
pub async fn test(
    State(state): State<AppState>,
    caller: Caller,
    tenant: Tenant,
    ApiJson(body): ApiJson<TestBody>,
) -> Result<impl IntoResponse, ApiError> {
    let environment = environment(&tenant)?;
    let channel = ConnectionId::from_public(&body.channel)
        .ok_or_else(|| invalid("channel", "not_a_connection_id"))?;
    let text = body.text.as_deref().map_or(DEFAULT_TEXT, str::trim);
    if text.is_empty() || text.chars().count() > MAX_TEXT {
        return Err(invalid("text", "must_be_1_to_500_characters"));
    }

    let mut tx = begin(&state.pool, &tenant.rls).await?;
    if notifications::tested_within(
        &mut tx,
        tenant.organization,
        environment,
        channel,
        TEST_EVERY,
    )
    .await?
    {
        return Err(AppError::RateLimited.into());
    }
    drop(tx);

    let key = format!("test:{}", DeliveryId::new().public());
    // Done in a task of its own: a caller that hangs up drops the handler, and by then the
    // message may have been sent.
    let runner = state.runner();
    let organization = tenant.organization;
    let sending = {
        let key = key.clone();
        let text = text.to_string();
        tokio::spawn(async move {
            runner
                .send_message(Message {
                    organization,
                    environment,
                    execution: None,
                    node: None,
                    kind: Kind::Test,
                    channel: Channel::Id(channel),
                    text: &text,
                    key: &key,
                    attempt: 1,
                })
                .await
        })
    };
    let sent = sending.await.map_err(|e| AppError::Internal(Box::new(e)))?;

    let mut tx = begin(&state.pool, &tenant.rls).await?;
    let delivery =
        notifications::get_by_key(&mut tx, tenant.organization, environment, &key).await?;
    if let Err((_, error)) = &sent
        && delivery.is_none()
    {
        // Nothing was sent: the channel is not there, is not a channel, or cannot be opened.
        return Err(match error.class.as_str() {
            "not_found" => AppError::NotFound.into(),
            "not_a_channel" => invalid("channel", "not_a_notification_channel"),
            _ => AppError::Unavailable(error.message.clone()).into(),
        });
    }
    let delivery = delivery.ok_or(AppError::NotFound)?;
    audit::record(
        &mut tx,
        &AuditEvent {
            organization_id: tenant.organization,
            actor_type: "user",
            actor_id: Some(caller.user.id.0),
            action: "notification.test",
            resource_type: Some("connection"),
            resource_id: Some(channel.0),
            outcome: if sent.is_ok() {
                Outcome::Allowed
            } else {
                Outcome::Failed
            },
            request_id: Some(&current_request_id()),
            detail: Some(json!({ "delivery_id": delivery.id.public() })),
        },
    )
    .await?;
    tx.commit().await?;
    Ok(ok(delivery_json(&delivery)))
}

impl From<NotificationError> for ApiError {
    fn from(error: NotificationError) -> Self {
        Self(match error {
            NotificationError::NotFound => AppError::NotFound,
            NotificationError::Database(e) => crate::error::database_error(e),
        })
    }
}
