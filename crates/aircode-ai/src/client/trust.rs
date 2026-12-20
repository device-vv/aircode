use std::{collections::HashMap, sync::Mutex, time::Duration};

use reqwest::{Client, Response, Url};
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

use super::{
    AiError, ApiKey,
    tls::{self, Fingerprint},
};

/// Only the normalized origin and the public certificate fingerprint reach the UI.
pub struct TrustRequest {
    pub origin: String,
    pub sha256: Option<String>,
    answer: oneshot::Sender<bool>,
    finished: CancellationToken,
}

impl TrustRequest {
    pub fn respond(self, allow: bool) {
        let _ = self.answer.send(allow);
    }

    pub fn finished(&self) -> CancellationToken {
        self.finished.child_token()
    }
}

struct Decision {
    pin: Option<Fingerprint>,
    client: Option<Client>,
}

#[derive(Default)]
struct Session {
    decisions: HashMap<String, Decision>,
    reset: CancellationToken,
}

pub(crate) struct Transport {
    standard: Client,
    prompts: Option<mpsc::UnboundedSender<TrustRequest>>,
    prompt_lock: tokio::sync::Mutex<()>,
    session: Mutex<Session>,
}

impl Transport {
    pub(super) fn new(
        prompts: Option<mpsc::UnboundedSender<TrustRequest>>,
    ) -> Result<Self, AiError> {
        Ok(Self {
            standard: tls::client(None)?,
            prompts,
            prompt_lock: tokio::sync::Mutex::new(()),
            session: Mutex::default(),
        })
    }

    pub(super) fn clear(&self) {
        let mut session = self.session.lock().unwrap();
        session.reset.cancel();
        *session = Session::default();
    }

    async fn confirm(
        &self,
        origin: &str,
        pin: Option<Fingerprint>,
        cancel: &CancellationToken,
        reset: &CancellationToken,
    ) -> Result<Client, AiError> {
        let prompts = self.prompts.as_ref().ok_or(AiError::TrustDenied)?;
        let _lock = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err(AiError::Cancelled),
            _ = reset.cancelled() => return Err(AiError::Cancelled),
            lock = self.prompt_lock.lock() => lock,
        };
        {
            let session = self.session.lock().unwrap();
            if let Some(decision) = session.decisions.get(origin)
                && decision.pin == pin
            {
                return decision.client.clone().ok_or(AiError::TrustDenied);
            }
        }
        let (answer, response) = oneshot::channel();
        let finished = CancellationToken::new();
        let _finish = finished.clone().drop_guard();
        let sha256 = pin.map(|hash| {
            hash.iter()
                .map(|b| format!("{b:02X}"))
                .collect::<Vec<_>>()
                .join(":")
        });
        prompts
            .send(TrustRequest {
                origin: origin.to_owned(),
                sha256,
                answer,
                finished,
            })
            .map_err(|_| AiError::TrustDenied)?;
        let allow = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err(AiError::Cancelled),
            _ = reset.cancelled() => return Err(AiError::Cancelled),
            result = response => result.map_err(|_| AiError::TrustDenied)?,
        };
        let client = match (allow, pin) {
            (false, _) => None,
            (true, None) => Some(self.standard.clone()),
            (true, Some(hash)) => Some(tls::client(Some(hash))?),
        };
        let mut session = self.session.lock().unwrap();
        if reset.is_cancelled() || cancel.is_cancelled() {
            return Err(AiError::Cancelled);
        }
        session.decisions.insert(
            origin.to_owned(),
            Decision {
                pin,
                client: client.clone(),
            },
        );
        client.ok_or(AiError::TrustDenied)
    }

    pub(crate) async fn send(
        &self,
        url: &Url,
        key: &ApiKey,
        body: Option<&serde_json::Value>,
        timeout: Duration,
        cancel: &CancellationToken,
    ) -> Result<Response, AiError> {
        if !matches!(url.scheme(), "http" | "https")
            || !url.username().is_empty()
            || url.password().is_some()
        {
            return Err(AiError::InvalidEndpoint(
                "Expected an HTTP(S) URL without embedded credentials".into(),
            ));
        }
        let origin = url.origin().ascii_serialization();
        let (reset, cached) = {
            let session = self.session.lock().unwrap();
            (
                session.reset.clone(),
                session
                    .decisions
                    .get(&origin)
                    .and_then(|d| d.client.clone()),
            )
        };
        let mut client = match cached {
            Some(client) => client,
            None if url.scheme() == "http" => self.confirm(&origin, None, cancel, &reset).await?,
            None => self.standard.clone(),
        };
        let mut retried = false;
        loop {
            let request = match body {
                Some(json) => client.post(url.clone()).json(json),
                None => client
                    .get(url.clone())
                    .header(reqwest::header::ACCEPT, "application/json"),
            }
            .bearer_auth(key.expose());
            let result = tokio::select! {
                biased;
                _ = cancel.cancelled() => return Err(AiError::Cancelled),
                _ = reset.cancelled() => return Err(AiError::Cancelled),
                result = tokio::time::timeout(timeout, request.send()) => result.map_err(|_| {
                    AiError::Transport(format!(
                        "The AI response stalled for {} seconds while waiting for headers",
                        timeout.as_secs_f32()
                    ))
                })?,
            };
            let error = match result {
                Ok(response) => return Ok(response),
                Err(error) => error,
            };
            let Some(tls) = tls::handshake_failure(&error) else {
                return Err(AiError::Transport(error.without_url().to_string()));
            };
            // Only reconnect after a pre-HTTP handshake failure. Never replay a POST
            // if the server changes certificates again during the prompt.
            if !retried
                && url.scheme() == "https"
                && let Some(hash) = tls::candidate(tls)
            {
                client = self.confirm(&origin, Some(hash), cancel, &reset).await?;
                retried = true;
            } else {
                return Err(AiError::InvalidEndpoint(format!("TLS: {tls}")));
            }
        }
    }
}
