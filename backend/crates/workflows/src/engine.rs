//! Drives an execution node by node, keeping its state in the database.
//!
//! Before an input or output node runs, its step is written as `running`; when it returns, the
//! outcome is written, and only then does the run move on. A worker that dies stops renewing
//! its lease, another picks the run up, skips what succeeded and runs again what was in
//! flight, with the idempotency key of that step unchanged. So a side effect is delivered at
//! least once, and the receiver can make it once.

use std::collections::BTreeMap;
use std::future::Future;
use std::time::Duration;

use futures_util::StreamExt;
use futures_util::stream;
use serde_json::{Map, Value, json};

use shared_infra::db::{RlsContext, begin, begin_tenant};
use shared_kernel::{EnvironmentId, ExecutionId, OrganizationId, TenantContext};
use sqlx::PgPool;
use uuid::Uuid;

use crate::WorkflowError;
use crate::definition::{Definition, INPUT, MAX_TEXT, Node, render, resolve};
use crate::eval::compare;
use crate::store::{
    Actor, Execution, Failure, NewExecution, Status, Step, record, start_execution, step_of,
};

/// Runs that are picked up again at the same time.
const RECOVER_AT_ONCE: usize = 8;

/// The most a step may output. Later steps read it from the database, so a larger one fails.
const MAX_STEP_BYTES: usize = 64 * 1024;

/// What is written about a step.
struct Record<'a> {
    status: Status,
    attempt: i32,
    input: Option<&'a Value>,
    output: Option<&'a Value>,
    error: Option<&'a Failure>,
}

/// What a node that touches the outside world is asked to do.
#[derive(Debug, Clone, Copy)]
pub enum Io<'a> {
    ReadPoint {
        asset: &'a str,
        data_point: &'a str,
    },
    Call {
        connection: &'a str,
        operation: &'a str,
        /// The templates already filled in.
        input: &'a Value,
    },
    /// A message, with its text already filled in.
    Notify {
        channel: &'a str,
        text: &'a str,
    },
}

#[derive(Debug, Clone, Copy)]
pub struct Job<'a> {
    pub organization: OrganizationId,
    pub environment: EnvironmentId,
    pub execution: ExecutionId,
    pub node: &'a str,
    /// 1 for the first try, more after a retry or after a crash.
    pub attempt: i32,
    /// Stable across every attempt of this step.
    pub idempotency_key: &'a str,
    pub io: Io<'a>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepError {
    pub class: String,
    pub message: String,
    /// Another attempt may succeed.
    pub retryable: bool,
}

/// The part of the system that reaches devices and other systems.
pub trait Runner: Send + Sync + 'static {
    fn run(&self, job: Job<'_>) -> impl Future<Output = Result<Value, StepError>> + Send;
}

#[derive(Debug, Clone, Copy)]
pub struct Policy {
    /// How long a worker owns a run without renewing. Longer than any single step may take.
    pub lease: Duration,
    /// Tries of one step, the first included.
    pub max_attempts: i32,
    /// Waited after a failed try, times the number of the try.
    pub backoff: Duration,
}

impl Default for Policy {
    fn default() -> Self {
        Self {
            lease: Duration::from_secs(60),
            max_attempts: 3,
            backoff: Duration::from_secs(1),
        }
    }
}

pub struct Engine<R> {
    pool: PgPool,
    runner: R,
    policy: Policy,
}

struct Claim {
    tenant: TenantContext,
    execution: ExecutionId,
    environment: EnvironmentId,
    by: Uuid,
    definition: Definition,
    input: Value,
}

enum Done {
    Output(Value),
    Failed(Failure),
}

fn failure(class: &str, message: impl Into<String>) -> Failure {
    Failure {
        class: class.to_string(),
        message: message.into(),
    }
}

fn next_of<'a>(node: &'a Node, output: &Value) -> Option<&'a str> {
    match node {
        Node::Condition {
            then, otherwise, ..
        } => {
            let chosen = if output["result"] == json!(true) {
                then
            } else {
                otherwise
            };
            chosen.as_deref()
        }
        other => other.targets().first().copied(),
    }
}

impl<R: Runner> Engine<R> {
    pub fn new(pool: PgPool, runner: R, policy: Policy) -> Self {
        Self {
            pool,
            runner,
            policy,
        }
    }

    /// Starts a run, or finds the one this key started before. Whether it was created says
    /// whether the caller should [`run`](Self::run) it; a worker that finds it unfinished will
    /// anyway, so a caller that does not is only slower.
    pub async fn start(
        &self,
        tenant: TenantContext,
        new: &NewExecution<'_>,
        actor: Actor<'_>,
    ) -> Result<(Execution, bool), WorkflowError> {
        let mut tx = begin_tenant(&self.pool, &tenant).await?;
        let started = start_execution(&mut tx, tenant.organization_id(), new, actor).await?;
        tx.commit().await?;
        Ok(started)
    }

    /// Runs an execution to its end. `None` when another worker holds it or it is finished.
    pub async fn run(
        &self,
        tenant: TenantContext,
        id: ExecutionId,
    ) -> Result<Option<Status>, WorkflowError> {
        let Some(claim) = self.claim(tenant, id).await? else {
            return Ok(None);
        };
        match self.drive(&claim).await {
            Ok(status) => Ok(Some(status)),
            Err(WorkflowError::LostLease) => Ok(None),
            Err(other) => Err(other),
        }
    }

    /// Picks up every run whose worker stopped, in every organization. Safe to call from
    /// several processes at once: a run has one owner at a time.
    pub async fn recover(
        &self,
        limit: i64,
    ) -> Result<Vec<(ExecutionId, Result<Option<Status>, WorkflowError>)>, WorkflowError> {
        let mut tx = begin(&self.pool, &RlsContext::dispatcher()).await?;
        let found: Vec<(Uuid, Uuid)> = sqlx::query_as(
            "SELECT id, organization_id FROM executions
              WHERE status = 'running' AND lease_until <= now()
              ORDER BY lease_until LIMIT $1",
        )
        .bind(limit)
        .fetch_all(&mut *tx)
        .await?;
        drop(tx);
        // Several at once, so a long run does not hold up the ones behind it. The scan only
        // named the organization; each is driven inside its own context.
        Ok(stream::iter(found)
            .map(|(id, organization)| async move {
                let tenant = TenantContext::from_authenticated(OrganizationId(organization));
                let id = ExecutionId(id);
                (id, self.run(tenant, id).await)
            })
            .buffer_unordered(RECOVER_AT_ONCE)
            .collect()
            .await)
    }

    async fn claim(
        &self,
        tenant: TenantContext,
        id: ExecutionId,
    ) -> Result<Option<Claim>, WorkflowError> {
        let by = Uuid::now_v7();
        let mut tx = begin_tenant(&self.pool, &tenant).await?;
        let row: Option<(Uuid, Value, Value)> = sqlx::query_as(
            "UPDATE executions
                SET lease_until = now() + make_interval(secs => $3), claimed_by = $4
              WHERE organization_id = $1 AND id = $2 AND status = 'running' AND lease_until <= now()
              RETURNING environment_id, definition, input",
        )
        .bind(tenant.organization_id().0)
        .bind(id.0)
        .bind(self.policy.lease.as_secs_f64())
        .bind(by)
        .fetch_optional(&mut *tx)
        .await?;
        tx.commit().await?;
        let Some((environment, definition, input)) = row else {
            return Ok(None);
        };
        let definition: Definition = serde_json::from_value(definition)
            .map_err(|e| WorkflowError::Database(sqlx::Error::Decode(Box::new(e))))?;
        Ok(Some(Claim {
            tenant,
            execution: id,
            environment: EnvironmentId(environment),
            by,
            definition,
            input,
        }))
    }

    async fn drive(&self, claim: &Claim) -> Result<Status, WorkflowError> {
        let mut tx = begin_tenant(&self.pool, &claim.tenant).await?;
        let mut steps: BTreeMap<String, Step> = sqlx::query(concat!(
            "SELECT ",
            step_columns!(),
            " FROM execution_steps WHERE organization_id = $1 AND execution_id = $2"
        ))
        .bind(claim.tenant.organization_id().0)
        .bind(claim.execution.0)
        .fetch_all(&mut *tx)
        .await?
        .iter()
        .map(|row| step_of(row).map(|s| (s.node_id.clone(), s)))
        .collect::<Result<_, _>>()?;
        drop(tx);

        let mut context = Map::new();
        context.insert(INPUT.to_string(), claim.input.clone());
        let mut current = Some(claim.definition.start.clone());
        while let Some(id) = current {
            let Some(node) = claim.definition.nodes.get(&id) else {
                let bad = failure("invalid_definition", format!("no node {id}"));
                self.finish(claim, Some(&bad)).await?;
                return Ok(Status::Failed);
            };
            let output = match steps.get(&id) {
                Some(done) if done.status == Status::Succeeded => {
                    done.output.clone().unwrap_or(Value::Null)
                }
                // A step that already failed for good: the crash came before the run was
                // finished. Doing it again could repeat a side effect that was given up on.
                Some(done) if done.status == Status::Failed => {
                    let failed = done
                        .failure
                        .clone()
                        .unwrap_or_else(|| failure("interrupted", "the run was interrupted"));
                    self.finish(claim, Some(&failed)).await?;
                    return Ok(Status::Failed);
                }
                previous => match self.step(claim, &id, node, &context, previous).await? {
                    Done::Output(output) => output,
                    Done::Failed(failed) => {
                        self.finish(claim, Some(&failed)).await?;
                        return Ok(Status::Failed);
                    }
                },
            };
            steps.remove(&id);
            current = next_of(node, &output).map(str::to_string);
            context.insert(id, output);
        }
        self.finish(claim, None).await?;
        Ok(Status::Succeeded)
    }

    async fn step(
        &self,
        claim: &Claim,
        id: &str,
        node: &Node,
        context: &Map<String, Value>,
        previous: Option<&Step>,
    ) -> Result<Done, WorkflowError> {
        let unresolved = |pointer: String| {
            failure(
                "unresolved_reference",
                format!("{pointer} points at nothing"),
            )
        };
        match node {
            Node::Condition {
                left, op, right, ..
            } => {
                let (l, r) = match (resolve(left, context), resolve(right, context)) {
                    (Ok(l), Ok(r)) => (l, r),
                    (Err(e), _) | (_, Err(e)) => {
                        return self.refuse(claim, id, unresolved(e.0)).await;
                    }
                };
                let Ok(result) = compare(&l, *op, &r) else {
                    let failed = failure("not_comparable", "only numbers can be put in order");
                    return self.refuse(claim, id, failed).await;
                };
                let output = json!({ "result": result });
                let input = json!({ "left": l, "op": op, "right": r });
                self.succeed(claim, id, 1, input, output).await
            }
            Node::Map { output, .. } => match resolve(output, context) {
                Ok(value) => self.succeed(claim, id, 1, Value::Null, value).await,
                Err(e) => self.refuse(claim, id, unresolved(e.0)).await,
            },
            Node::ReadPoint {
                asset, data_point, ..
            } => {
                let input = json!({ "asset": asset, "data_point": data_point });
                let io = Io::ReadPoint { asset, data_point };
                self.io(claim, id, previous, input, io).await
            }
            Node::Call {
                connection,
                operation,
                input,
                ..
            } => {
                let filled = match resolve(input, context) {
                    Ok(value) => value,
                    Err(e) => return self.refuse(claim, id, unresolved(e.0)).await,
                };
                let io = Io::Call {
                    connection,
                    operation,
                    input: &filled,
                };
                self.io(claim, id, previous, filled.clone(), io).await
            }
            Node::Notify { channel, text, .. } => {
                let text = match render(text, context) {
                    Ok(text) => text,
                    Err(e) => return self.refuse(claim, id, unresolved(e.0)).await,
                };
                // The template was short enough, but what is filled into it may not be.
                if text.trim().is_empty() || text.chars().count() > MAX_TEXT {
                    return self
                        .refuse(
                            claim,
                            id,
                            failure(
                                "invalid_message",
                                format!(
                                    "the message must be 1 to {MAX_TEXT} characters once filled in"
                                ),
                            ),
                        )
                        .await;
                }
                let input = json!({ "channel": channel, "text": text });
                let io = Io::Notify {
                    channel,
                    text: &text,
                };
                self.io(claim, id, previous, input, io).await
            }
        }
    }

    /// A node that cannot even start: it is recorded as failed, so the run shows which one.
    async fn refuse(
        &self,
        claim: &Claim,
        id: &str,
        failed: Failure,
    ) -> Result<Done, WorkflowError> {
        self.write(
            claim,
            id,
            Record {
                status: Status::Failed,
                attempt: 1,
                input: None,
                output: None,
                error: Some(&failed),
            },
        )
        .await?;
        Ok(Done::Failed(failed))
    }

    /// Runs a node that reaches outside, with retries.
    async fn io(
        &self,
        claim: &Claim,
        id: &str,
        previous: Option<&Step>,
        input: Value,
        io: Io<'_>,
    ) -> Result<Done, WorkflowError> {
        let key = format!("{}:{id}", claim.execution.public());
        // A step found `running` was cut short by a crash: it goes on with the next attempt.
        let mut attempt = previous.map_or(0, |s| s.attempt) + 1;
        let mut last = previous.and_then(|s| s.failure.clone());
        loop {
            if attempt > self.policy.max_attempts {
                let gave_up =
                    last.unwrap_or_else(|| failure("interrupted", "the run was interrupted"));
                self.write(
                    claim,
                    id,
                    Record {
                        status: Status::Failed,
                        attempt: attempt - 1,
                        input: Some(&input),
                        output: None,
                        error: Some(&gave_up),
                    },
                )
                .await?;
                return Ok(Done::Failed(gave_up));
            }
            self.write(
                claim,
                id,
                Record {
                    status: Status::Running,
                    attempt,
                    input: Some(&input),
                    output: None,
                    error: last.as_ref(),
                },
            )
            .await?;
            let job = Job {
                organization: claim.tenant.organization_id(),
                environment: claim.environment,
                execution: claim.execution,
                node: id,
                attempt,
                idempotency_key: &key,
                io,
            };
            match self.runner.run(job).await {
                Ok(output) => return self.succeed(claim, id, attempt, input, output).await,
                Err(error) => {
                    let failed = Failure {
                        class: error.class,
                        message: error.message,
                    };
                    if error.retryable && attempt < self.policy.max_attempts {
                        last = Some(failed);
                        tokio::time::sleep(
                            self.policy.backoff * u32::try_from(attempt).unwrap_or(1),
                        )
                        .await;
                        attempt += 1;
                        continue;
                    }
                    self.write(
                        claim,
                        id,
                        Record {
                            status: Status::Failed,
                            attempt,
                            input: Some(&input),
                            output: None,
                            error: Some(&failed),
                        },
                    )
                    .await?;
                    return Ok(Done::Failed(failed));
                }
            }
        }
    }

    async fn succeed(
        &self,
        claim: &Claim,
        id: &str,
        attempt: i32,
        input: Value,
        output: Value,
    ) -> Result<Done, WorkflowError> {
        if serde_json::to_vec(&output).map_or(usize::MAX, |b| b.len()) > MAX_STEP_BYTES {
            let big = failure("output_too_large", "the step output is too large to keep");
            self.write(
                claim,
                id,
                Record {
                    status: Status::Failed,
                    attempt,
                    input: Some(&input),
                    output: None,
                    error: Some(&big),
                },
            )
            .await?;
            return Ok(Done::Failed(big));
        }
        self.write(
            claim,
            id,
            Record {
                status: Status::Succeeded,
                attempt,
                input: Some(&input),
                output: Some(&output),
                error: None,
            },
        )
        .await?;
        Ok(Done::Output(output))
    }

    /// Writes a step and renews the lease in one transaction. Fails if the run is not ours.
    async fn write(
        &self,
        claim: &Claim,
        node: &str,
        record: Record<'_>,
    ) -> Result<(), WorkflowError> {
        let Record {
            status,
            attempt,
            input,
            output,
            error,
        } = record;
        let organization = claim.tenant.organization_id();
        let mut tx = begin_tenant(&self.pool, &claim.tenant).await?;
        self.renew(&mut tx, claim).await?;
        sqlx::query(
            "INSERT INTO execution_steps
               (organization_id, execution_id, node_id, status, attempt, input, output,
                error_class, error_message, finished_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9,
                     CASE WHEN $4 = 'running' THEN NULL ELSE now() END)
             ON CONFLICT (execution_id, node_id) DO UPDATE SET
               status = EXCLUDED.status, attempt = EXCLUDED.attempt, input = EXCLUDED.input,
               output = EXCLUDED.output, error_class = EXCLUDED.error_class,
               error_message = EXCLUDED.error_message, finished_at = EXCLUDED.finished_at,
               started_at = CASE WHEN EXCLUDED.status = 'running' THEN now()
                                 ELSE execution_steps.started_at END",
        )
        .bind(organization.0)
        .bind(claim.execution.0)
        .bind(node)
        .bind(status.as_str())
        .bind(attempt)
        .bind(input)
        .bind(output)
        .bind(error.map(|e| e.class.as_str()))
        .bind(error.map(|e| e.message.as_str()))
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    async fn renew(&self, tx: &mut sqlx::PgConnection, claim: &Claim) -> Result<(), WorkflowError> {
        let renewed = sqlx::query(
            "UPDATE executions SET lease_until = now() + make_interval(secs => $4)
              WHERE organization_id = $1 AND id = $2 AND claimed_by = $3 AND status = 'running'",
        )
        .bind(claim.tenant.organization_id().0)
        .bind(claim.execution.0)
        .bind(claim.by)
        .bind(self.policy.lease.as_secs_f64())
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if renewed == 0 {
            return Err(WorkflowError::LostLease);
        }
        Ok(())
    }

    async fn finish(&self, claim: &Claim, failed: Option<&Failure>) -> Result<(), WorkflowError> {
        let organization = claim.tenant.organization_id();
        let mut tx = begin_tenant(&self.pool, &claim.tenant).await?;
        let changed = sqlx::query(
            "UPDATE executions SET status = $4, finished_at = now(), error_class = $5,
                    error_message = $6
              WHERE organization_id = $1 AND id = $2 AND claimed_by = $3 AND status = 'running'",
        )
        .bind(organization.0)
        .bind(claim.execution.0)
        .bind(claim.by)
        .bind(if failed.is_some() {
            "failed"
        } else {
            "succeeded"
        })
        .bind(failed.map(|f| f.class.as_str()))
        .bind(failed.map(|f| f.message.as_str()))
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if changed == 0 {
            return Err(WorkflowError::LostLease);
        }
        record(
            &mut tx,
            organization,
            Actor {
                user: None,
                request_id: None,
            },
            if failed.is_some() {
                "execution.fail"
            } else {
                "execution.succeed"
            },
            "execution",
            claim.execution.0,
            json!({ "error_class": failed.map(|f| f.class.as_str()) }),
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }
}
