//! The runtime's calls to the control plane. Outbound only: nothing here listens.

use std::time::Duration;

use edge_protocol::{
    BatchResult, EnrolRequest, EnrolResponse, Heartbeat, Reading, ReadingBatch, SignedBundle,
    SigningKey, sign_request,
};
use reqwest::Method;
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::now_unix;

#[derive(Debug, thiserror::Error)]
pub enum ClientError {
    /// The control plane could not be reached: the network is down, or it is.
    #[error("the control plane cannot be reached")]
    Unreachable,
    /// It answered 401 or 403: the runtime is not known, was revoked, or the token is no good.
    #[error("the control plane does not accept this runtime")]
    Rejected,
    #[error("the control plane answered {0}")]
    Failed(u16),
    #[error("the answer cannot be read")]
    Unreadable,
}

pub struct ControlClient {
    base: String,
    http: reqwest::Client,
}

#[derive(serde::Deserialize)]
struct Envelope<T> {
    data: T,
}

impl ControlClient {
    pub fn new(base: &str) -> Result<ControlClient, ClientError> {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(15))
            .connect_timeout(Duration::from_secs(5))
            .build()
            .map_err(|_| ClientError::Unreachable)?;
        Ok(ControlClient {
            base: base.trim_end_matches('/').to_string(),
            http,
        })
    }

    async fn send<T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        body: Vec<u8>,
        authorization: Option<String>,
    ) -> Result<T, ClientError> {
        let mut request = self
            .http
            .request(method, format!("{}{path}", self.base))
            .header("content-type", "application/json")
            .body(body);
        if let Some(header) = authorization {
            request = request.header("authorization", header);
        }
        let response = request.send().await.map_err(|_| ClientError::Unreachable)?;
        let status = response.status();
        if status == reqwest::StatusCode::UNAUTHORIZED || status == reqwest::StatusCode::FORBIDDEN {
            return Err(ClientError::Rejected);
        }
        if !status.is_success() {
            return Err(ClientError::Failed(status.as_u16()));
        }
        let envelope: Envelope<T> = response.json().await.map_err(|_| ClientError::Unreadable)?;
        Ok(envelope.data)
    }

    pub async fn enrol(&self, token: &str, public_key: &str) -> Result<EnrolResponse, ClientError> {
        let body = serde_json::to_vec(&EnrolRequest {
            token: token.to_string(),
            public_key: public_key.to_string(),
        })
        .map_err(|_| ClientError::Unreadable)?;
        self.send(Method::POST, "/runtime/v1/enrol", body, None)
            .await
    }

    async fn signed<T: DeserializeOwned, B: Serialize>(
        &self,
        key: &SigningKey,
        who: (&str, &str),
        method: Method,
        path: &str,
        body: Option<&B>,
    ) -> Result<T, ClientError> {
        let bytes = match body {
            Some(body) => serde_json::to_vec(body).map_err(|_| ClientError::Unreadable)?,
            None => Vec::new(),
        };
        let header = sign_request(key, method.as_str(), path, &bytes, who.0, who.1, now_unix());
        self.send(method, path, bytes, Some(header)).await
    }

    pub async fn bundle(
        &self,
        key: &SigningKey,
        who: (&str, &str),
    ) -> Result<SignedBundle, ClientError> {
        self.signed::<_, ()>(key, who, Method::GET, "/runtime/v1/bundle", None)
            .await
    }

    pub async fn readings(
        &self,
        key: &SigningKey,
        who: (&str, &str),
        readings: Vec<Reading>,
    ) -> Result<BatchResult, ClientError> {
        self.signed(
            key,
            who,
            Method::POST,
            "/runtime/v1/readings",
            Some(&ReadingBatch { readings }),
        )
        .await
    }

    pub async fn heartbeat(
        &self,
        key: &SigningKey,
        who: (&str, &str),
        beat: &Heartbeat,
    ) -> Result<(), ClientError> {
        let _: serde_json::Value = self
            .signed(key, who, Method::POST, "/runtime/v1/heartbeat", Some(beat))
            .await?;
        Ok(())
    }
}
