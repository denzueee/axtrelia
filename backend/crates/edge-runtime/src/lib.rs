//! The part of AXTRELIA that runs next to the devices. It enrols with the control plane once,
//! then keeps four duties: fetch the signed bundle and run only what verifies, read the data
//! points the bundle lists, keep the readings on disk until the control plane has them, and
//! say it is alive.
//!
//! It only ever calls out. Nothing here listens, so a site needs no inbound rule.
//!
//! What it does not do yet: run workflows (they travel in the bundle but are not executed),
//! and use connections that need credentials (credentials are not sent to a runtime). Both are
//! reported, never skipped in silence.

pub mod client;
pub mod identity;
pub mod store;

use std::collections::BTreeMap;
use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use connector_sdk::host::{self, ConnectFailure};
use connector_sdk::{ConnectCtx, Connector, Egress, OpCtx, Secrets};
use edge_protocol::{
    Bundle, BundleError, BundlePoint, Expect, Heartbeat, MAX_BATCH, Reading, SigningKey,
    decode_verifying_key, encode_key, verify_bundle,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use shared_kernel::{OrganizationId, TenantContext};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use client::{ClientError, ControlClient};
use store::{Store, StoreError};

/// How long one connection may take, connecting included.
const DEADLINE: Duration = Duration::from_secs(15);
/// How often to poll before a bundle says otherwise.
const DEFAULT_POLL_SECONDS: u64 = 30;

#[derive(Debug, thiserror::Error)]
pub enum EdgeError {
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error(transparent)]
    Client(#[from] ClientError),
    #[error("this runtime is not enrolled yet")]
    NotEnrolled,
    #[error("the control plane's key is not usable")]
    BadControlKey,
    #[error("the enrolment on disk cannot be read")]
    BadEnrolment,
    #[error(
        "the control plane's address must start with https:// (pass --allow-http only on a network you trust: the key pinned at enrolment would be open to whoever sits in between)"
    )]
    InsecureControl,
}

/// The control plane's key is pinned from its first answer, so that answer must not be one
/// somebody else could write. `https` is required, except for this machine, or when the
/// operator says the network between is theirs.
pub fn check_control_url(url: &str, allow_http: bool) -> Result<(), EdgeError> {
    let lower = url.trim().to_ascii_lowercase();
    if lower.starts_with("https://") || allow_http {
        return Ok(());
    }
    let Some(rest) = lower.strip_prefix("http://") else {
        return Err(EdgeError::InsecureControl);
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host = host.rsplit('@').next().unwrap_or_default();
    let name = if let Some(inner) = host.strip_prefix('[') {
        inner.split(']').next().unwrap_or_default()
    } else {
        host.split(':').next().unwrap_or_default()
    };
    if matches!(name, "localhost" | "127.0.0.1" | "::1") {
        Ok(())
    } else {
        Err(EdgeError::InsecureControl)
    }
}

/// Where this runtime belongs and which control plane to trust. Saved at enrolment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Enrolment {
    pub control_url: String,
    pub organization: String,
    pub environment: String,
    pub runtime: String,
    /// The control plane's public key, pinned at enrolment.
    pub control_key: String,
}

#[derive(Debug, Clone)]
pub struct Settings {
    /// The most readings kept on disk while the control plane cannot be reached.
    pub buffer_cap: usize,
    /// Readings sent in one request.
    pub batch: usize,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            buffer_cap: 10_000,
            batch: 200,
        }
    }
}

pub fn now_unix() -> i64 {
    OffsetDateTime::now_utc().unix_timestamp()
}

/// Trades the one-time token for the control plane's key, and saves where this runtime belongs.
/// The private key stays here.
pub async fn enrol(
    store: &Store,
    key: &SigningKey,
    control_url: &str,
    token: &str,
) -> Result<Enrolment, EdgeError> {
    let client = ControlClient::new(control_url)?;
    let public = encode_key(key.verifying_key().as_bytes());
    let answer = client.enrol(token, &public).await?;
    let enrolment = Enrolment {
        control_url: control_url.trim_end_matches('/').to_string(),
        organization: answer.organization,
        environment: answer.environment,
        runtime: answer.runtime,
        control_key: answer.signing_key,
    };
    let text = serde_json::to_string(&enrolment).map_err(|_| EdgeError::BadEnrolment)?;
    store.set("enrolment", &text).await?;
    Ok(enrolment)
}

/// Why a bundle was not taken. The one that runs keeps running.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    BadSignature,
    Malformed,
    WrongTarget,
    Stale,
    /// Signed and well formed, but it points at something it does not hold.
    Inconsistent(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Sync {
    /// The bundle that runs is the one the control plane holds.
    Current(i64),
    Activated(i64),
    Refused(Refusal),
    /// The control plane could not be reached; the bundle that runs keeps running.
    Offline,
    /// The control plane does not accept this runtime any more.
    Rejected,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub data_point: String,
    pub reason: String,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Polled {
    pub read: u32,
    pub problems: Vec<Problem>,
    /// Readings the buffer let go of to make room.
    pub dropped: u32,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Flushed {
    pub stored: u32,
    pub duplicates: u32,
    pub offline: bool,
    pub rejected: bool,
    /// Readings the control plane refused as invalid (a `4xx` that is not about who is asking).
    /// They are dropped and counted: sent again, they would block every reading after them.
    pub discarded: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tick {
    pub sync: Sync,
    pub polled: Polled,
    pub flushed: Flushed,
    pub heartbeat: bool,
}

pub struct Edge {
    store: Store,
    key: SigningKey,
    enrolment: Enrolment,
    client: ControlClient,
    connectors: Vec<Arc<dyn Connector>>,
    settings: Settings,
}

impl Edge {
    /// A runtime that has enrolled. `control_url` overrides the address saved at enrolment, for
    /// a control plane that moved.
    pub async fn open(
        store: Store,
        key: SigningKey,
        control_url: Option<&str>,
        connectors: Vec<Arc<dyn Connector>>,
        settings: Settings,
    ) -> Result<Edge, EdgeError> {
        let text = store
            .get("enrolment")
            .await?
            .ok_or(EdgeError::NotEnrolled)?;
        let mut enrolment: Enrolment =
            serde_json::from_str(&text).map_err(|_| EdgeError::BadEnrolment)?;
        if let Some(url) = control_url {
            enrolment.control_url = url.trim_end_matches('/').to_string();
        }
        let client = ControlClient::new(&enrolment.control_url)?;
        Ok(Edge {
            store,
            key,
            enrolment,
            client,
            connectors,
            settings,
        })
    }

    pub fn enrolment(&self) -> &Enrolment {
        &self.enrolment
    }

    pub fn store(&self) -> &Store {
        &self.store
    }

    fn who(&self) -> (&str, &str) {
        (&self.enrolment.organization, &self.enrolment.runtime)
    }

    /// The bundle that runs, checked again against the pinned key: the database is a file on a
    /// disk, and a file can be changed.
    async fn running(&self) -> Result<Option<Bundle>, EdgeError> {
        let Some((_, signed)) = self.store.active_bundle().await? else {
            return Ok(None);
        };
        let key = decode_verifying_key(&self.enrolment.control_key)
            .map_err(|_| EdgeError::BadControlKey)?;
        Ok(verify_bundle(&signed, &key, &self.expect(None)).ok())
    }

    fn expect(&self, running: Option<i64>) -> Expect<'_> {
        Expect {
            organization: &self.enrolment.organization,
            environment: &self.enrolment.environment,
            runtime: &self.enrolment.runtime,
            running,
        }
    }

    /// Fetches the bundle and, if it verifies and is newer, runs it from now on. The one that
    /// ran is kept as the previous one.
    pub async fn sync_bundle(&self) -> Result<Sync, EdgeError> {
        let signed = match self.client.bundle(&self.key, self.who()).await {
            Ok(signed) => signed,
            Err(ClientError::Rejected) => return Ok(Sync::Rejected),
            Err(ClientError::Unreachable | ClientError::Failed(_) | ClientError::Unreadable) => {
                return Ok(Sync::Offline);
            }
        };
        let key = decode_verifying_key(&self.enrolment.control_key)
            .map_err(|_| EdgeError::BadControlKey)?;
        let running = self
            .store
            .active_bundle()
            .await?
            .map(|(sequence, _)| sequence);
        let bundle = match verify_bundle(&signed, &key, &self.expect(running)) {
            Ok(bundle) => bundle,
            Err(error) => {
                return Ok(Sync::Refused(match error {
                    BundleError::BadSignature => Refusal::BadSignature,
                    BundleError::Malformed => Refusal::Malformed,
                    BundleError::WrongTarget => Refusal::WrongTarget,
                    BundleError::Stale { .. } => Refusal::Stale,
                }));
            }
        };
        if let Some(have) = self.running().await?
            && same_content(&have, &bundle)
        {
            return Ok(Sync::Current(have.sequence));
        }
        if let Some(missing) = dangling(&bundle) {
            return Ok(Sync::Refused(Refusal::Inconsistent(missing)));
        }
        self.store.activate(&signed, bundle.sequence).await?;
        Ok(Sync::Activated(bundle.sequence))
    }

    /// Reads every data point of the bundle that runs and puts the readings in the buffer.
    /// One connection is opened once for all its points. A point that cannot be read is a
    /// problem in the report; the others carry on.
    pub async fn poll(&self) -> Result<Polled, EdgeError> {
        let mut polled = Polled::default();
        let Some(bundle) = self.running().await? else {
            return Ok(polled);
        };
        let mut by_connection: BTreeMap<&str, Vec<&BundlePoint>> = BTreeMap::new();
        for point in &bundle.data_points {
            by_connection
                .entry(point.connection.as_str())
                .or_default()
                .push(point);
        }
        let Some(organization) = OrganizationId::from_public(&self.enrolment.organization) else {
            return Err(EdgeError::BadEnrolment);
        };
        for (name, points) in by_connection {
            let problem = |point: &BundlePoint, reason: &str| Problem {
                data_point: point.name.clone(),
                reason: reason.to_string(),
            };
            let Some(connection) = bundle.connections.iter().find(|c| c.name == name) else {
                continue;
            };
            if connection.has_credentials {
                polled.problems.extend(points.iter().map(|p| {
                    problem(
                        p,
                        "the connection needs credentials, which a runtime does not hold yet",
                    )
                }));
                continue;
            }
            let Some(connector) = self
                .connectors
                .iter()
                .find(|c| c.manifest().id() == connection.connector_id)
            else {
                polled.problems.extend(
                    points
                        .iter()
                        .map(|p| problem(p, "this runtime has no such connector")),
                );
                continue;
            };
            let tenant = TenantContext::from_authenticated(organization);
            let op = OpCtx::new(tenant, tokio::time::Instant::now() + DEADLINE);
            let connect = ConnectCtx {
                tenant,
                secrets: Secrets::new(),
                // A runtime sits on the site network; that is where the devices are.
                egress: Egress::PrivateAllowed,
            };
            let session =
                match host::connect(connector.as_ref(), &op, connect, connection.config.clone())
                    .await
                {
                    Ok(session) => session,
                    Err(ConnectFailure::Config(_)) => {
                        polled.problems.extend(points.iter().map(|p| {
                            problem(
                                p,
                                "the connection's settings are not valid for this runtime",
                            )
                        }));
                        continue;
                    }
                    Err(ConnectFailure::Connector(error)) => {
                        polled
                            .problems
                            .extend(points.iter().map(|p| problem(p, &error.to_string())));
                        continue;
                    }
                };
            for point in points {
                let output = host::execute(
                    connector.manifest(),
                    session.as_ref(),
                    &op,
                    &point.operation,
                    point.input.clone(),
                )
                .await;
                let value = match output {
                    Ok(output) if point.value_path.is_empty() => Some(output),
                    Ok(output) => output.pointer(&point.value_path).cloned(),
                    Err(error) => {
                        polled.problems.push(problem(point, &error.to_string()));
                        continue;
                    }
                };
                let Some(value) = value else {
                    polled
                        .problems
                        .push(problem(point, "the value path finds nothing in the answer"));
                    continue;
                };
                let reading = reading_of(point, value)?;
                polled.dropped += self.store.push(&reading, self.settings.buffer_cap).await?;
                polled.read += 1;
            }
            // A device that does not take the goodbye does not change what was read.
            let _ = host::close(session.as_ref()).await;
        }
        Ok(polled)
    }

    /// Sends what is buffered, oldest first, a batch at a time. A batch leaves the buffer only
    /// once the control plane has answered for it, so a lost answer means a second send, which
    /// the control plane stores once.
    pub async fn flush(&self) -> Result<Flushed, EdgeError> {
        let mut flushed = Flushed::default();
        let size = self.settings.batch.clamp(1, MAX_BATCH);
        loop {
            let batch = self.store.oldest(size).await?;
            if batch.is_empty() {
                return Ok(flushed);
            }
            let keys: Vec<String> = batch.iter().map(|r| r.key.clone()).collect();
            match self.client.readings(&self.key, self.who(), batch).await {
                Ok(result) => {
                    self.store.remove(&keys).await?;
                    flushed.stored += result.stored;
                    flushed.duplicates += result.duplicates;
                }
                Err(ClientError::Rejected) => {
                    flushed.rejected = true;
                    return Ok(flushed);
                }
                // The batch itself is wrong and will be wrong every time. Timeouts and
                // "too many requests" are the exceptions: those pass.
                Err(ClientError::Failed(status))
                    if (400..500).contains(&status) && status != 408 && status != 429 =>
                {
                    self.store.discard(&keys).await?;
                    flushed.discarded += u32::try_from(keys.len()).unwrap_or(u32::MAX);
                }
                Err(_) => {
                    flushed.offline = true;
                    return Ok(flushed);
                }
            }
        }
    }

    pub async fn heartbeat(&self) -> Result<bool, EdgeError> {
        let beat = Heartbeat {
            bundle_sequence: self.store.active_bundle().await?.map(|(s, _)| s),
            buffered: self.store.buffered().await?,
            dropped: self.store.dropped().await?,
        };
        Ok(self
            .client
            .heartbeat(&self.key, self.who(), &beat)
            .await
            .is_ok())
    }

    /// One round of everything. Used by the run loop, and by tests that want to step it.
    pub async fn tick(&self) -> Result<Tick, EdgeError> {
        let sync = self.sync_bundle().await?;
        let polled = self.poll().await?;
        let flushed = self.flush().await?;
        let heartbeat = self.heartbeat().await?;
        Ok(Tick {
            sync,
            polled,
            flushed,
            heartbeat,
        })
    }

    /// How long to wait between rounds: what the bundle that runs asks for.
    pub async fn interval(&self) -> Duration {
        let seconds = match self.running().await {
            Ok(Some(bundle)) => u64::from(bundle.poll_seconds),
            _ => DEFAULT_POLL_SECONDS,
        };
        Duration::from_secs(seconds.max(1))
    }

    /// Rounds until `stop` finishes. A round that fails is logged and the next one tries again.
    pub async fn run(&self, stop: impl Future<Output = ()>) {
        tokio::pin!(stop);
        loop {
            match self.tick().await {
                Ok(tick) => tracing::info!(
                    sync = ?tick.sync,
                    read = tick.polled.read,
                    problems = tick.polled.problems.len(),
                    sent = tick.flushed.stored,
                    offline = tick.flushed.offline,
                    "round done"
                ),
                Err(error) => tracing::error!(%error, "round failed"),
            }
            let wait = self.interval().await;
            tokio::select! {
                () = &mut stop => return,
                () = tokio::time::sleep(wait) => {}
            }
        }
    }
}

/// The control plane numbers every bundle it makes, so two bundles with nothing different but
/// the number are the same configuration. Switching to the second would only shuffle the
/// previous one out for a copy of itself.
fn same_content(running: &Bundle, fetched: &Bundle) -> bool {
    let mut fetched = fetched.clone();
    fetched.sequence = running.sequence;
    fetched.issued_at.clone_from(&running.issued_at);
    *running == fetched
}

/// A data point or workflow that names a connection the bundle does not hold.
fn dangling(bundle: &Bundle) -> Option<String> {
    bundle
        .data_points
        .iter()
        .find(|p| !bundle.connections.iter().any(|c| c.name == p.connection))
        .map(|p| format!("data point {} names a connection the bundle lacks", p.name))
}

/// Counts readings made by this process, so two made in the same microsecond differ.
static MADE: AtomicU64 = AtomicU64::new(0);

fn reading_of(point: &BundlePoint, value: Value) -> Result<Reading, EdgeError> {
    let now = OffsetDateTime::now_utc();
    let occurred_at = now.format(&Rfc3339).map_err(|_| EdgeError::BadEnrolment)?;
    Ok(Reading {
        // Made once per reading and kept with it, so a second send is recognised. It says
        // nothing about the point, which keeps it short whatever the names are.
        key: format!(
            "{}-{}",
            now.unix_timestamp_nanos() / 1000,
            MADE.fetch_add(1, Ordering::Relaxed)
        ),
        // A name is only unique within its asset.
        data_point: format!("{} / {}", point.asset, point.name),
        occurred_at,
        value,
    })
}
