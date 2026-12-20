use std::{
    collections::HashMap,
    error::Error,
    fmt,
    time::{Duration, Instant},
};

use futures_util::StreamExt;
use serde::Deserialize;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::{ApiKey, ChatMessage, ProviderConfig, ToolCall, sse::SseDecoder};

mod tls;
pub(crate) mod trust;
pub use trust::TrustRequest;
#[cfg(test)]
mod http_trust_tests;
#[cfg(test)]
mod tls_trust_tests;
mod windows;
pub use windows::WindowSource;

const MAX_STREAM_BYTES: usize = 64 * 1024 * 1024;
const MAX_TRANSIENT_RETRIES: usize = 2;
const MAX_CONTINUATION_BYTES: usize = 16_000;
const FINISH_GRACE: Duration = Duration::from_millis(500);
const MAX_ERROR_BYTES: usize = 16 * 1024;
const MAX_WRITE_PROGRESS_BYTES: usize = 16 * 1024;
const WRITE_PROGRESS_INTERVAL: Duration = Duration::from_millis(120);
const STREAM_IDLE_TIMEOUT: Duration = Duration::from_secs(120);
const STREAM_HEADER_TIMEOUT: Duration = Duration::from_secs(60);
#[cfg(not(test))]
const RETRY_BASE_DELAY: Duration = Duration::from_millis(300);
#[cfg(test)]
const RETRY_BASE_DELAY: Duration = Duration::from_millis(10);

#[derive(Clone, Debug, PartialEq)]
pub enum StreamEvent {
    ReasoningDelta(String),
    ContentDelta(String),
    ToolCalls(Vec<ToolCall>),
    WriteFileProgress {
        call_id: String,
        path: String,
        content: String,
        content_truncated: bool,
    },
    ToolResult {
        call_id: String,
        result: String,
    },
    Usage(serde_json::Value),
    Resuming {
        attempt: u8,
        max_attempts: u8,
    },
    Retrying {
        attempt: u8,
        max_attempts: u8,
        delay_ms: u64,
    },
    Compacting {
        window: usize,
    },
    WindowResolved {
        window: usize,
        source: WindowSource,
    },
    ContextUsage {
        input: usize,
        window: usize,
    },
    Error(String),
    Done,
}

#[derive(Debug)]
pub enum AiError {
    TrustDenied,
    Credentials(String),
    InvalidEndpoint(String),
    Transport(String),
    HttpStatus(u16, String),
    Protocol(String),
    Incomplete(String),
    TokenLimit,
    EmptyResponse,
    MalformedTool,
    Cancelled,
}

impl fmt::Display for AiError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TrustDenied => formatter.write_str("API connection denied. Reset connection permissions in AI settings to try again."),
            Self::Credentials(message) => write!(formatter, "Credential error: {message}"),
            Self::InvalidEndpoint(message) => write!(formatter, "Invalid API endpoint: {message}"),
            Self::Transport(message) => write!(formatter, "Network error: {message}"),
            Self::HttpStatus(status, message) => write!(formatter, "API error {status}: {message}"),
            Self::Protocol(message) => write!(formatter, "Invalid API response: {message}"),
            Self::Incomplete(message) => write!(formatter, "Incomplete AI response: {message}"),
            Self::TokenLimit => formatter.write_str("Incomplete AI response: the provider stopped at its token limit. The text may be partial."),
            Self::EmptyResponse => formatter.write_str("Incomplete AI response: the model returned no answer or tool action."),
            Self::MalformedTool => formatter.write_str("Incomplete tool call. No actions from this response were executed."),
            Self::Cancelled => write!(formatter, "Request cancelled"),
        }
    }
}

impl Error for AiError {}

#[derive(Clone, Copy)]
struct StreamTimeouts {
    header: Duration,
    idle: Duration,
    retry_base: Duration,
}

impl Default for StreamTimeouts {
    fn default() -> Self {
        Self {
            header: STREAM_HEADER_TIMEOUT,
            idle: STREAM_IDLE_TIMEOUT,
            retry_base: RETRY_BASE_DELAY,
        }
    }
}

pub struct AiClient {
    transport: trust::Transport,
    windows: windows::WindowCache,
    timeouts: StreamTimeouts,
}

impl AiClient {
    pub fn new() -> Result<Self, AiError> {
        Self::build(None)
    }

    pub fn with_trust_prompts() -> Result<(Self, mpsc::UnboundedReceiver<TrustRequest>), AiError> {
        let (sender, receiver) = mpsc::unbounded_channel();
        Ok((Self::build(Some(sender))?, receiver))
    }

    pub fn clear_trust(&self) {
        self.transport.clear();
    }

    #[cfg(test)]
    pub(crate) fn for_test_server() -> Result<Self, AiError> {
        let (client, mut prompts) = Self::with_trust_prompts()?;
        tokio::spawn(async move {
            while let Some(prompt) = prompts.recv().await {
                assert!(prompt.origin.starts_with("http://127.0.0.1:"));
                prompt.respond(true);
            }
        });
        Ok(client)
    }

    fn build(prompts: Option<mpsc::UnboundedSender<TrustRequest>>) -> Result<Self, AiError> {
        Ok(Self {
            transport: trust::Transport::new(prompts)?,
            windows: windows::WindowCache::default(),
            timeouts: StreamTimeouts::default(),
        })
    }

    #[cfg(test)]
    fn with_test_timeouts(mut self, header: Duration, idle: Duration) -> Self {
        self.timeouts.header = header;
        self.timeouts.idle = idle;
        self.timeouts.retry_base = Duration::from_millis(10);
        self
    }

    pub async fn stream_chat(
        &self,
        config: &ProviderConfig,
        api_key: &ApiKey,
        messages: &[ChatMessage],
        cancel: CancellationToken,
        events: mpsc::UnboundedSender<StreamEvent>,
    ) -> Result<(), AiError> {
        self.stream_chat_with_tools(config, api_key, messages, None, cancel, events)
            .await
    }

    pub async fn stream_chat_with_tools(
        &self,
        config: &ProviderConfig,
        api_key: &ApiKey,
        messages: &[ChatMessage],
        tools: Option<serde_json::Value>,
        cancel: CancellationToken,
        events: mpsc::UnboundedSender<StreamEvent>,
    ) -> Result<(), AiError> {
        self.stream_request(config, api_key, messages, tools, cancel, events, false)
            .await
    }

    /// Only interactive agent turns may continue a partial answer. Inline
    /// completions, summaries and structured team plans must remain atomic.
    pub async fn stream_agent(
        &self,
        config: &ProviderConfig,
        api_key: &ApiKey,
        messages: &[ChatMessage],
        tools: Option<serde_json::Value>,
        cancel: CancellationToken,
        events: mpsc::UnboundedSender<StreamEvent>,
    ) -> Result<(), AiError> {
        self.stream_request(config, api_key, messages, tools, cancel, events, true)
            .await
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "Shared transport for strict and resumable requests"
    )]
    async fn stream_request(
        &self,
        config: &ProviderConfig,
        api_key: &ApiKey,
        messages: &[ChatMessage],
        tools: Option<serde_json::Value>,
        cancel: CancellationToken,
        events: mpsc::UnboundedSender<StreamEvent>,
        resumable: bool,
    ) -> Result<(), AiError> {
        if config.model.trim().is_empty() {
            return Err(AiError::InvalidEndpoint(
                "Enter a model ID before sending a message".into(),
            ));
        }
        if config.base_url.trim().is_empty() {
            return Err(AiError::InvalidEndpoint("Enter a base URL".into()));
        }
        let endpoint = reqwest::Url::parse(&config.endpoint())
            .map_err(|error| AiError::InvalidEndpoint(error.to_string()))?;
        if !matches!(endpoint.scheme(), "http" | "https") {
            return Err(AiError::InvalidEndpoint(
                "Only HTTP and HTTPS are supported".into(),
            ));
        }
        if resumable && let Some(initial) = config.agent_window() {
            let (window, source) = self
                .windows
                .resolve(&self.transport, config, api_key, &cancel, initial)
                .await?;
            if cancel.is_cancelled() {
                return Err(AiError::Cancelled);
            }
            let _ = events.send(StreamEvent::WindowResolved { window, source });
            return self
                .stream_local(
                    &endpoint, api_key, config, messages, &tools, &cancel, &events, window,
                )
                .await;
        }
        let mut body = config.request_body_with_tools(messages, tools);
        let mut attempt = 0usize;
        let mut tail = String::new();
        loop {
            let mut progress = StreamProgress::default();
            let result = self
                .stream_once(
                    &endpoint,
                    api_key,
                    &body,
                    config,
                    &cancel,
                    &events,
                    &mut progress,
                )
                .await;
            let Err(error) = result else { return Ok(()) };
            if cancel.is_cancelled() {
                return Err(AiError::Cancelled);
            }
            if attempt >= MAX_TRANSIENT_RETRIES {
                return Err(error);
            }
            let resume = resumable
                && (matches!(
                    error,
                    AiError::TokenLimit | AiError::EmptyResponse | AiError::MalformedTool
                ) || (progress.exposed && matches!(error, AiError::Transport(_))));
            if !resume && (progress.exposed || !is_transient(&error)) {
                return Err(error);
            }
            attempt += 1;
            let delay = self.timeouts.retry_base.saturating_mul(attempt as u32);
            let event = if resume {
                // ToolCalls are published only on successful finalization. Discard
                // any unfinished JSON and retain the original completed exchanges.
                append_tail(&mut tail, &progress.tail);
                let outbound = body["messages"]
                    .as_array_mut()
                    .expect("request message array");
                outbound.truncate(messages.len());
                let excerpt = if tail.trim().is_empty() {
                    "The previous response was interrupted."
                } else {
                    tail.as_str()
                };
                outbound.push(serde_json::json!(ChatMessage::assistant(excerpt)));
                outbound.push(serde_json::json!(ChatMessage::user(
                    "The last response was interrupted. Continue the original task from the visible answer excerpt without repeating text. No tools from the interrupted response ran. If needed, issue fresh, complete, smaller calls. Do not repeat completed actions from earlier tool results. Respect all existing instructions and permissions."
                )));
                StreamEvent::Resuming {
                    attempt: attempt as u8,
                    max_attempts: MAX_TRANSIENT_RETRIES as u8,
                }
            } else {
                StreamEvent::Retrying {
                    attempt: attempt as u8,
                    max_attempts: MAX_TRANSIENT_RETRIES as u8,
                    delay_ms: delay.as_millis().min(u64::MAX as u128) as u64,
                }
            };
            let _ = events.send(event);
            tokio::select! {
                biased;
                _ = cancel.cancelled() => return Err(AiError::Cancelled),
                _ = tokio::time::sleep(delay) => {}
            }
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "Shared transport for resumable local context-budgeted requests"
    )]
    async fn stream_local(
        &self,
        endpoint: &reqwest::Url,
        api_key: &ApiKey,
        config: &ProviderConfig,
        messages: &[ChatMessage],
        tools: &Option<serde_json::Value>,
        cancel: &CancellationToken,
        events: &mpsc::UnboundedSender<StreamEvent>,
        mut window: usize,
    ) -> Result<(), AiError> {
        let mut limits = config.agent_limits_for_window(window);
        let mut input_budget = limits.input_tokens;
        let mut reply_extra = 0;
        let mut tail = String::new();
        let mut instruction: Option<String> = None;
        let mut continuation_attempts = 0usize;
        let mut no_progress_attempts = 0usize;
        let mut transient_attempts = 0usize;
        let mut overflow_attempts = 0usize;
        let mut last_output = String::new();

        loop {
            if cancel.is_cancelled() {
                return Err(AiError::Cancelled);
            }
            let continuation = instruction.as_deref().map(|instruction| {
                let excerpt = if tail.trim().is_empty() {
                    "The previous response was interrupted."
                } else {
                    tail.as_str()
                };
                (excerpt, instruction)
            });
            // Some reasoning models exhaust a whole generation before they
            // emit a single token of visible text. Only in Auto mode, borrow
            // space from history for the next attempt. Keep the same reserve
            // and fall back to the full input if mandatory context needs it.
            let target = input_budget.saturating_sub(reply_extra);
            let prepared = crate::context::prepare(messages, tools.as_ref(), target, continuation)
                .or_else(|error| {
                    if reply_extra == 0 {
                        return Err(error);
                    }
                    crate::context::prepare(messages, tools.as_ref(), input_budget, continuation)
                })?;
            let max_tokens =
                limits.output_tokens + reply_extra.min(input_budget - prepared.estimated);
            if prepared.compacted {
                let _ = events.send(StreamEvent::Compacting { window });
            }
            let _ = events.send(StreamEvent::ContextUsage {
                input: prepared.estimated,
                window,
            });
            let mut body = config.request_body_with_tools(&prepared.messages, tools.clone());
            body["max_tokens"] = serde_json::json!(max_tokens);

            let mut progress = StreamProgress::default();
            let result = self
                .stream_once(
                    endpoint,
                    api_key,
                    &body,
                    config,
                    cancel,
                    events,
                    &mut progress,
                )
                .await;
            let Err(error) = result else { return Ok(()) };
            if cancel.is_cancelled() {
                return Err(AiError::Cancelled);
            }

            if let Some(next_budget) = context_overflow_budget(&error, input_budget)
                && overflow_attempts < MAX_TRANSIENT_RETRIES
            {
                overflow_attempts += 1;
                input_budget = next_budget;
                reply_extra = 0;
                if config.uses_auto_window()
                    && let AiError::HttpStatus(_, message) | AiError::Protocol(message) = &error
                {
                    let smaller = crate::model_window::overflow_window(message)
                        .filter(|&reported| reported < window)
                        .unwrap_or_else(|| (window * 3 / 4).max(1024));
                    if smaller < window {
                        window = smaller;
                        limits = config.agent_limits_for_window(window);
                        input_budget = input_budget.min(limits.input_tokens);
                        self.windows.save(config, window, WindowSource::Adjusted);
                        let _ = events.send(StreamEvent::WindowResolved {
                            window,
                            source: WindowSource::Adjusted,
                        });
                    }
                }
                let delay = self
                    .timeouts
                    .retry_base
                    .saturating_mul(overflow_attempts as u32);
                let _ = events.send(StreamEvent::Retrying {
                    attempt: attempt_u8(overflow_attempts),
                    max_attempts: attempt_u8(MAX_TRANSIENT_RETRIES),
                    delay_ms: delay_ms(delay),
                });
                wait_retry(cancel, delay).await?;
                continue;
            }

            let token_progress = matches!(error, AiError::TokenLimit)
                && meaningful_new_text(&progress, &last_output, &tail);
            let exposed_transport = progress.exposed && matches!(error, AiError::Transport(_));
            let resumable_error = matches!(
                error,
                AiError::TokenLimit | AiError::EmptyResponse | AiError::MalformedTool
            ) || exposed_transport;

            if resumable_error {
                let max_continuations = limits.continuations;
                if continuation_attempts >= max_continuations {
                    return Err(error);
                }
                continuation_attempts += 1;
                if matches!(error, AiError::TokenLimit)
                    && config.limits.output_tokens == 0
                    && progress.has_reasoning
                    && !progress.has_content
                    && !progress.has_tool_delta
                {
                    reply_extra = (reply_extra + limits.output_tokens / 2)
                        .min(limits.output_tokens)
                        .min(input_budget / 2);
                }
                let (attempt, max_attempts, delay) = if token_progress {
                    no_progress_attempts = 0;
                    (
                        continuation_attempts,
                        max_continuations.max(1),
                        Duration::ZERO,
                    )
                } else if exposed_transport {
                    if transient_attempts >= MAX_TRANSIENT_RETRIES {
                        return Err(error);
                    }
                    transient_attempts += 1;
                    let delay = self
                        .timeouts
                        .retry_base
                        .saturating_mul(transient_attempts as u32);
                    (transient_attempts, MAX_TRANSIENT_RETRIES, delay)
                } else {
                    let repeated = !progress.tail.trim().is_empty()
                        && progress.tail.trim() == last_output.trim();
                    if no_progress_attempts >= MAX_TRANSIENT_RETRIES
                        || (repeated && no_progress_attempts > 0)
                    {
                        return Err(error);
                    }
                    no_progress_attempts += 1;
                    let delay = self
                        .timeouts
                        .retry_base
                        .saturating_mul(no_progress_attempts as u32);
                    (no_progress_attempts, MAX_TRANSIENT_RETRIES, delay)
                };
                if (token_progress || exposed_transport) && !progress.tail.trim().is_empty() {
                    append_tail(&mut tail, &progress.tail);
                    last_output = progress.tail.clone();
                }
                instruction = Some(continuation_instruction(&progress, &error).into());
                let _ = events.send(StreamEvent::Resuming {
                    attempt: attempt_u8(attempt),
                    max_attempts: attempt_u8(max_attempts),
                });
                wait_retry(cancel, delay).await?;
                continue;
            }

            if is_transient(&error) {
                if transient_attempts >= MAX_TRANSIENT_RETRIES {
                    return Err(error);
                }
                transient_attempts += 1;
                let delay = self
                    .timeouts
                    .retry_base
                    .saturating_mul(transient_attempts as u32);
                let _ = events.send(StreamEvent::Retrying {
                    attempt: attempt_u8(transient_attempts),
                    max_attempts: attempt_u8(MAX_TRANSIENT_RETRIES),
                    delay_ms: delay_ms(delay),
                });
                wait_retry(cancel, delay).await?;
                continue;
            }
            return Err(error);
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "One attempt shares the request, cancellation, and retry exposure state"
    )]
    async fn stream_once(
        &self,
        endpoint: &reqwest::Url,
        api_key: &ApiKey,
        body: &serde_json::Value,
        config: &ProviderConfig,
        cancel: &CancellationToken,
        events: &mpsc::UnboundedSender<StreamEvent>,
        progress: &mut StreamProgress,
    ) -> Result<(), AiError> {
        let response = self
            .transport
            .send(endpoint, api_key, Some(body), self.timeouts.header, cancel)
            .await?;
        let status = response.status();
        if !status.is_success() {
            let message = tokio::select! {
                _ = cancel.cancelled() => return Err(AiError::Cancelled),
                text = tokio::time::timeout(self.timeouts.idle, error_details(response)) =>
                    text.unwrap_or_else(|_| "No error details returned".into()),
            };
            let message = message.replace(api_key.expose(), "[REDACTED]");
            let message = match status.as_u16() {
                400 if config.kind == crate::ProviderKind::KimiCode => format!(
                    "{message}. Check the model ID, context limit, and keep thinking enabled."
                ),
                401 => {
                    format!("{message}. Check that the API key belongs to the selected service.")
                }
                403 if config.kind == crate::ProviderKind::KimiCode => format!(
                    "{message}. Check your Kimi membership model access and context allowance."
                ),
                429 => format!("{message}. Rate limit or quota reached; retry later."),
                _ => message,
            };
            return Err(AiError::HttpStatus(status.as_u16(), message));
        }

        let mut decoder = SseDecoder::new();
        let mut tool_calls = HashMap::new();
        let mut stream = response.bytes_stream();
        let mut received = 0usize;
        let mut finished = false;
        let mut last_progress = Instant::now();
        loop {
            // Some providers keep the connection open after finish_reason.
            // Give trailing usage a short window without waiting another 120s.
            let idle = if finished {
                FINISH_GRACE.min(self.timeouts.idle)
            } else {
                self.timeouts.idle
            };
            let deadline = tokio::time::Instant::from_std(last_progress + idle);
            if tokio::time::Instant::now() >= deadline {
                if finished {
                    break;
                }
                return Err(AiError::Transport(format!(
                    "The AI stream stalled for {} seconds",
                    self.timeouts.idle.as_secs_f32()
                )));
            }
            let chunk = tokio::select! {
                biased;
                _ = cancel.cancelled() => return Err(AiError::Cancelled),
                chunk = tokio::time::timeout_at(deadline, stream.next()) => {
                    if finished && matches!(chunk, Err(_) | Ok(Some(Err(_)))) {
                        break;
                    }
                    chunk.map_err(|_| AiError::Transport(format!(
                        "The AI stream stalled for {} seconds",
                        self.timeouts.idle.as_secs_f32()
                    )))?
                },
            };
            let (batch, closed) = match chunk {
                Some(chunk) => {
                    let chunk = chunk.map_err(|error| AiError::Transport(error.to_string()))?;
                    received += chunk.len();
                    if received > MAX_STREAM_BYTES {
                        return Err(AiError::Protocol("Response exceeded 64 MiB".into()));
                    }
                    (decoder.push(&chunk).map_err(AiError::Protocol)?, false)
                }
                None => (decoder.finish().map_err(AiError::Protocol)?, true),
            };
            for data in batch {
                if forward_event(
                    &data,
                    events,
                    &mut finished,
                    &mut tool_calls,
                    api_key.expose(),
                    &mut last_progress,
                    progress,
                )? {
                    return finalize_response(&mut tool_calls, progress, events, cancel);
                }
            }
            if closed {
                break;
            }
        }
        if !finished {
            return Err(AiError::Transport(
                "The stream ended before the response was complete".into(),
            ));
        }
        finalize_response(&mut tool_calls, progress, events, cancel)
    }
}

async fn error_details(response: reqwest::Response) -> String {
    let mut buffer = Vec::new();
    let mut stream = response.bytes_stream();
    while let Some(Ok(chunk)) = stream.next().await {
        if buffer.len() + chunk.len() > MAX_ERROR_BYTES {
            return "Provider error details exceeded the size limit".into();
        }
        buffer.extend_from_slice(&chunk);
    }
    String::from_utf8_lossy(&buffer).into_owned()
}

fn append_tail(tail: &mut String, delta: &str) {
    tail.push_str(delta);
    if tail.len() > MAX_CONTINUATION_BYTES {
        let mut start = tail.len() - MAX_CONTINUATION_BYTES;
        while !tail.is_char_boundary(start) {
            start += 1;
        }
        tail.drain(..start);
    }
}

fn is_transient(error: &AiError) -> bool {
    matches!(
        error,
        AiError::Transport(_) | AiError::HttpStatus(408 | 429 | 500 | 502 | 503 | 504, _)
    )
}

fn context_overflow_budget(error: &AiError, budget: usize) -> Option<usize> {
    let (AiError::HttpStatus(400 | 413 | 422, message) | AiError::Protocol(message)) = error else {
        return None;
    };
    let message = message.to_ascii_lowercase();
    let overflow = [
        "maximum context length",
        "context_length_exceeded",
        "context window too small",
        "context window is too small",
        "context length exceeded",
        "exceeds context length",
        "exceeds the available context",
        "exceed_context_size_error",
        "exceed the available context",
        "context overflow",
        "exceeds the context",
        "exceeds context window",
        "prompt is too long",
        "too many tokens",
        "context size exceeded",
        "превышен лимит контекста",
        "превышена длина контекста",
    ]
    .iter()
    .any(|needle| message.contains(needle));
    if !overflow {
        return None;
    }
    let next = budget.saturating_sub((budget / 4).max(1));
    (next > 0 && next < budget).then_some(next)
}

fn continuation_instruction(progress: &StreamProgress, error: &AiError) -> &'static str {
    if progress.has_tool_delta || progress.expects_tools || matches!(error, AiError::MalformedTool)
    {
        return "Interrupted tool batch discarded. No actions in it ran. Continue the task. Use one complete small call. To create a long file, write a minimal working section first, then extend it with edit_file in later turns. Never repeat completed actions.";
    }
    if progress.has_reasoning && !progress.has_content && !progress.has_tool_delta {
        return "The previous response only produced reasoning. Continue the original task with concise output now. Do not repeat reasoning or completed actions from earlier tool results. Respect all existing instructions and permissions.";
    }
    "The last response was interrupted. Continue the original task from the visible answer excerpt without repeating text. No tools from the interrupted response ran. If needed, issue fresh, complete, smaller calls. Do not repeat completed actions from earlier tool results. Respect all existing instructions and permissions."
}

fn meaningful_new_text(progress: &StreamProgress, previous: &str, tail: &str) -> bool {
    let output = progress.tail.trim();
    if output.is_empty() {
        return false;
    }
    if !previous.trim().is_empty() && previous.trim() == output {
        return false;
    }
    if output.len() >= 8 && !tail.is_empty() && tail.trim_end().ends_with(output) {
        return false;
    }
    true
}

fn attempt_u8(attempt: usize) -> u8 {
    attempt.min(u8::MAX as usize) as u8
}

fn delay_ms(delay: Duration) -> u64 {
    delay.as_millis().min(u64::MAX as u128) as u64
}

async fn wait_retry(cancel: &CancellationToken, delay: Duration) -> Result<(), AiError> {
    tokio::select! {
        biased;
        _ = cancel.cancelled() => Err(AiError::Cancelled),
        _ = tokio::time::sleep(delay) => Ok(()),
    }
}

/// Forward one SSE payload. Returns true for the terminal `[DONE]` sentinel.
fn forward_event(
    data: &str,
    events: &mpsc::UnboundedSender<StreamEvent>,
    finished: &mut bool,
    tool_calls: &mut HashMap<usize, ToolCall>,
    api_key: &str,
    last_progress: &mut Instant,
    progress: &mut StreamProgress,
) -> Result<bool, AiError> {
    if data.trim() == "[DONE]" {
        *finished = true;
        return Ok(true);
    }
    let chunk: ChatCompletionChunk =
        serde_json::from_str(data).map_err(|error| AiError::Protocol(error.to_string()))?;
    if let Some(error) = chunk.error {
        let message = error
            .get("message")
            .and_then(|value| value.as_str())
            .map(str::to_owned)
            .unwrap_or_else(|| error.to_string());
        return Err(AiError::Protocol(message.replace(api_key, "[REDACTED]")));
    }
    if let Some(usage) = chunk.usage {
        let _ = events.send(StreamEvent::Usage(usage));
    }
    for choice in chunk.choices {
        if *finished {
            // Some providers attach an empty choice to the usage trailer.
            if choice.finish_reason.is_none()
                && choice.delta.as_ref().is_none_or(|delta| {
                    delta.tool_calls.as_ref().is_none_or(Vec::is_empty)
                        && delta.content.as_ref().is_none_or(String::is_empty)
                        && delta
                            .reasoning_content
                            .as_ref()
                            .is_none_or(String::is_empty)
                })
            {
                continue;
            }
            return Err(AiError::Protocol(
                "Additional choice after finish_reason".into(),
            ));
        }
        progress.expects_tools |= matches!(
            choice.finish_reason.as_deref(),
            Some("tool_calls" | "function_call")
        );
        let Some(delta) = choice.delta else {
            check_finish_reason(choice.finish_reason, finished)?;
            if *finished {
                *last_progress = Instant::now();
            }
            continue;
        };
        if let Some(calls) = delta.tool_calls.filter(|calls| !calls.is_empty()) {
            progress.exposed = true;
            progress.has_tool_delta = true;
            merge_tool_calls(tool_calls, calls);
            *last_progress = Instant::now();
            emit_write_progress(tool_calls, events, progress);
        }
        if let Some(reasoning) = delta.reasoning_content
            && !reasoning.is_empty()
        {
            progress.exposed = true;
            progress.has_reasoning = true;
            *last_progress = Instant::now();
            let _ = events.send(StreamEvent::ReasoningDelta(reasoning));
        }
        if let Some(content) = delta.content
            && !content.is_empty()
        {
            progress.has_content |= !content.trim().is_empty();
            progress.exposed = true;
            // Trim in chunks instead of shifting the whole buffer per token.
            if progress.tail.len() + content.len() > MAX_CONTINUATION_BYTES * 2 {
                append_tail(&mut progress.tail, &content);
            } else {
                progress.tail.push_str(&content);
            }
            *last_progress = Instant::now();
            let _ = events.send(StreamEvent::ContentDelta(content));
        }
        check_finish_reason(choice.finish_reason, finished)?;
        if *finished {
            *last_progress = Instant::now();
        }
    }
    Ok(false)
}

fn check_finish_reason(reason: Option<String>, finished: &mut bool) -> Result<(), AiError> {
    let Some(reason) = reason else {
        return Ok(());
    };
    match reason.as_str() {
        "stop" | "tool_calls" | "function_call" => {
            *finished = true;
            Ok(())
        }
        "length" => Err(AiError::TokenLimit),
        "content_filter" => Err(AiError::Incomplete(
            "the provider blocked the response with a content filter. The text above may be partial.".into(),
        )),
        "error" => Err(AiError::Incomplete(
            "the provider reported an error finish reason. The text above may be partial.".into(),
        )),
        other => Err(AiError::Protocol(format!(
            "unsupported finish_reason: {other}"
        ))),
    }
}

#[derive(Deserialize)]
struct ChatCompletionChunk {
    #[serde(default)]
    choices: Vec<Choice>,
    usage: Option<serde_json::Value>,
    error: Option<serde_json::Value>,
}

#[derive(Deserialize)]
struct Choice {
    delta: Option<Delta>,
    finish_reason: Option<String>,
}

#[derive(Deserialize)]
struct Delta {
    content: Option<String>,
    reasoning_content: Option<String>,
    tool_calls: Option<Vec<ToolCallDelta>>,
}

#[derive(Deserialize)]
struct ToolCallDelta {
    index: usize,
    id: Option<String>,
    function: ToolFunctionDelta,
}

#[derive(Deserialize)]
struct ToolFunctionDelta {
    name: Option<String>,
    arguments: Option<String>,
}

fn merge_tool_calls(map: &mut HashMap<usize, ToolCall>, deltas: Vec<ToolCallDelta>) {
    for delta in deltas {
        let call = map.entry(delta.index).or_insert_with(|| ToolCall {
            id: String::new(),
            name: String::new(),
            arguments: String::new(),
        });
        if let Some(id) = delta.id {
            call.id = id;
        }
        if let Some(name) = delta.function.name {
            call.name = name;
        }
        if let Some(arguments) = delta.function.arguments {
            call.arguments.push_str(&arguments);
        }
    }
}

#[derive(Default)]
struct StreamProgress {
    exposed: bool,
    expects_tools: bool,
    tail: String,
    has_content: bool,
    has_reasoning: bool,
    has_tool_delta: bool,
    last_emit: Option<Instant>,
    last_signature: Option<(String, String, usize, bool)>,
}

fn finalize_response(
    calls: &mut HashMap<usize, ToolCall>,
    progress: &StreamProgress,
    events: &mpsc::UnboundedSender<StreamEvent>,
    cancel: &CancellationToken,
) -> Result<(), AiError> {
    if cancel.is_cancelled() {
        return Err(AiError::Cancelled);
    }
    if progress.expects_tools && calls.is_empty() {
        return Err(AiError::MalformedTool);
    }
    if !progress.has_content && calls.is_empty() {
        return Err(AiError::EmptyResponse);
    }
    emit_tool_calls(calls, events)?;
    let _ = events.send(StreamEvent::Done);
    Ok(())
}

fn emit_write_progress(
    tool_calls: &HashMap<usize, ToolCall>,
    events: &mpsc::UnboundedSender<StreamEvent>,
    state: &mut StreamProgress,
) {
    let Some((_, call)) = tool_calls
        .iter()
        .filter(|(_, call)| call.name == "write_file")
        .min_by_key(|(index, _)| **index)
    else {
        return;
    };
    let now = Instant::now();
    if let Some(last_emit) = state.last_emit
        && now.duration_since(last_emit) < WRITE_PROGRESS_INTERVAL
    {
        return;
    }
    let Some((path, content, content_truncated)) = extract_write_file_progress(&call.arguments)
    else {
        return;
    };
    let signature = (
        call.id.clone(),
        path.clone(),
        content.len(),
        content_truncated,
    );
    state.last_emit = Some(now);
    if state.last_signature.as_ref() == Some(&signature) {
        return;
    }
    state.last_signature = Some(signature);
    let _ = events.send(StreamEvent::WriteFileProgress {
        call_id: call.id.clone(),
        path,
        content,
        content_truncated,
    });
}

fn extract_write_file_progress(arguments: &str) -> Option<(String, String, bool)> {
    let bytes = arguments.as_bytes();
    let mut index = skip_json_ws(arguments, 0);
    if bytes.get(index) != Some(&b'{') {
        return None;
    }
    index += 1;
    let mut path = None;
    let mut content = None;
    let mut content_truncated = false;
    loop {
        index = skip_json_ws(arguments, index);
        match bytes.get(index) {
            None | Some(&b'}') => break,
            Some(&b',') => {
                index += 1;
                continue;
            }
            Some(&b'"') => {}
            _ => return None,
        }
        let (key, key_closed, _, next) = parse_json_string_prefix(arguments, index + 1, 256)?;
        if !key_closed {
            return None;
        }
        index = skip_json_ws(arguments, next);
        if bytes.get(index) != Some(&b':') {
            return None;
        }
        index = skip_json_ws(arguments, index + 1);
        match key.as_str() {
            "path" => {
                if bytes.get(index) != Some(&b'"') {
                    return None;
                }
                let (value, closed, truncated, next) =
                    parse_json_string_prefix(arguments, index + 1, MAX_WRITE_PROGRESS_BYTES)?;
                if !closed || truncated {
                    return None;
                }
                path = Some(value);
                index = next;
            }
            "content" => {
                if bytes.get(index) != Some(&b'"') {
                    return None;
                }
                let (value, closed, truncated, next) =
                    parse_json_string_prefix(arguments, index + 1, MAX_WRITE_PROGRESS_BYTES)?;
                content = Some(value);
                content_truncated = truncated;
                index = next;
                if !closed {
                    break;
                }
            }
            _ => index = skip_json_value(arguments, index)?,
        }
        index = skip_json_ws(arguments, index);
        match bytes.get(index) {
            None | Some(&b'}') => break,
            Some(&b',') => index += 1,
            _ => return None,
        }
    }
    Some((path?, content.unwrap_or_default(), content_truncated))
}

fn skip_json_ws(input: &str, mut index: usize) -> usize {
    let bytes = input.as_bytes();
    while let Some(byte) = bytes.get(index) {
        if !matches!(*byte, b' ' | b'\n' | b'\r' | b'\t') {
            break;
        }
        index += 1;
    }
    index
}

fn skip_json_value(input: &str, index: usize) -> Option<usize> {
    match *input.as_bytes().get(index)? {
        b'"' => {
            let (_, closed, _, next) = parse_json_string_prefix(input, index + 1, 0)?;
            closed.then_some(next)
        }
        b'{' | b'[' => skip_json_container(input, index),
        _ => {
            let bytes = input.as_bytes();
            let mut end = index;
            while let Some(byte) = bytes.get(end)
                && !matches!(*byte, b',' | b'}' | b']')
            {
                end += 1;
            }
            Some(end)
        }
    }
}

fn skip_json_container(input: &str, start: usize) -> Option<usize> {
    let bytes = input.as_bytes();
    let mut depth = 0usize;
    let mut index = start;
    loop {
        match *bytes.get(index)? {
            b'"' => {
                let (_, closed, _, next) = parse_json_string_prefix(input, index + 1, 0)?;
                if !closed {
                    return None;
                }
                index = next;
            }
            b'{' | b'[' => {
                depth += 1;
                index += 1;
            }
            b'}' | b']' => {
                depth = depth.checked_sub(1)?;
                index += 1;
                if depth == 0 {
                    return Some(index);
                }
            }
            _ => index += 1,
        }
    }
}

fn parse_json_string_prefix(
    input: &str,
    mut index: usize,
    max_bytes: usize,
) -> Option<(String, bool, bool, usize)> {
    let mut value = String::new();
    let mut truncated = false;
    loop {
        let Some(ch) = input[index..].chars().next() else {
            return Some((value, false, truncated, index));
        };
        if ch == '"' {
            return Some((value, true, truncated, index + 1));
        }
        if ch != '\\' {
            index += ch.len_utf8();
            if !push_bounded_json_char(&mut value, ch, max_bytes) {
                truncated = true;
            }
            continue;
        }
        let Some(&escape) = input.as_bytes().get(index + 1) else {
            return Some((value, false, truncated, index));
        };
        let (decoded, consumed) = match escape {
            b'"' => ('"', 2),
            b'\\' => ('\\', 2),
            b'/' => ('/', 2),
            b'b' => ('\u{8}', 2),
            b'f' => ('\u{c}', 2),
            b'n' => ('\n', 2),
            b'r' => ('\r', 2),
            b't' => ('\t', 2),
            b'u' => {
                if input.len() < index + 6 {
                    return Some((value, false, truncated, index));
                }
                let unit = hex4(input, index + 2)?;
                let (code, consumed) = if (0xD800..=0xDBFF).contains(&unit) {
                    if input.len() < index + 12 {
                        return Some((value, false, truncated, index));
                    }
                    if input.get(index + 6..index + 8) != Some("\\u") {
                        return None;
                    }
                    let low = hex4(input, index + 8)?;
                    if !(0xDC00..=0xDFFF).contains(&low) {
                        return None;
                    }
                    (
                        0x10000 + (((unit as u32) - 0xD800) << 10) + ((low as u32) - 0xDC00),
                        12,
                    )
                } else {
                    (unit as u32, 6)
                };
                (char::from_u32(code)?, consumed)
            }
            _ => return None,
        };
        index += consumed;
        if !push_bounded_json_char(&mut value, decoded, max_bytes) {
            truncated = true;
        }
    }
}

fn push_bounded_json_char(value: &mut String, ch: char, max_bytes: usize) -> bool {
    if value.len().saturating_add(ch.len_utf8()) > max_bytes {
        return false;
    }
    value.push(ch);
    true
}

fn hex4(input: &str, start: usize) -> Option<u16> {
    let bytes = input.as_bytes().get(start..start.checked_add(4)?)?;
    let mut value = 0u16;
    for byte in bytes {
        value = (value << 4)
            | match *byte {
                b'0'..=b'9' => (*byte - b'0') as u16,
                b'a'..=b'f' => (*byte - b'a' + 10) as u16,
                b'A'..=b'F' => (*byte - b'A' + 10) as u16,
                _ => return None,
            };
    }
    Some(value)
}

fn emit_tool_calls(
    map: &mut HashMap<usize, ToolCall>,
    events: &mpsc::UnboundedSender<StreamEvent>,
) -> Result<(), AiError> {
    let mut calls = map.drain().collect::<Vec<_>>();
    calls.sort_by_key(|(index, _)| *index);
    let calls = calls.into_iter().map(|(_, call)| call).collect::<Vec<_>>();
    if calls.iter().any(|call| {
        call.id.trim().is_empty()
            || call.name.trim().is_empty()
            || !matches!(
                serde_json::from_str::<serde_json::Value>(&call.arguments),
                Ok(serde_json::Value::Object(_))
            )
    }) {
        return Err(AiError::MalformedTool);
    }
    if !calls.is_empty() {
        let _ = events.send(StreamEvent::ToolCalls(calls));
    }
    Ok(())
}

#[cfg(test)]
fn assert_tool_call_protocol_errors() {
    let mut calls = HashMap::from([(
        0,
        ToolCall {
            id: String::new(),
            name: "read_file".into(),
            arguments: "{}".into(),
        },
    )]);
    let (sender, _) = mpsc::unbounded_channel();
    assert!(emit_tool_calls(&mut calls, &sender).is_err());
}

#[cfg(test)]
mod protocol_tests {
    #[test]
    fn incomplete_tool_calls_are_rejected() {
        super::assert_tool_call_protocol_errors();
    }
}

#[cfg(test)]
mod local_tests;

#[cfg(test)]
mod tests {
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };

    use super::*;
    use crate::{ProviderKind, Region};

    async fn server(
        status: &'static str,
        content_type: &'static str,
        body: &'static str,
        fragments: usize,
    ) -> (String, tokio::task::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let task = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = Vec::new();
            let mut buffer = [0u8; 4096];
            loop {
                let count = socket.read(&mut buffer).await.unwrap();
                if count == 0 {
                    break;
                }
                request.extend_from_slice(&buffer[..count]);
                if let Some(headers_end) = request.windows(4).position(|part| part == b"\r\n\r\n") {
                    let headers = String::from_utf8_lossy(&request[..headers_end]);
                    let length = headers
                        .lines()
                        .find_map(|line| {
                            line.to_ascii_lowercase()
                                .strip_prefix("content-length:")
                                .and_then(|value| value.trim().parse::<usize>().ok())
                        })
                        .unwrap_or(0);
                    if request.len() >= headers_end + 4 + length {
                        break;
                    }
                }
            }
            let response = format!(
                "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            for fragment in response.as_bytes().chunks(fragments.max(1)) {
                socket.write_all(fragment).await.unwrap();
                socket.flush().await.unwrap();
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
            String::from_utf8(request).unwrap()
        });
        (format!("http://{address}/v1"), task)
    }

    pub(super) async fn read_request(socket: &mut (impl tokio::io::AsyncRead + Unpin)) -> String {
        let mut request = Vec::new();
        let mut buffer = [0u8; 4096];
        loop {
            let count = socket.read(&mut buffer).await.unwrap();
            if count == 0 {
                break;
            }
            request.extend_from_slice(&buffer[..count]);
            if let Some(headers_end) = request.windows(4).position(|part| part == b"\r\n\r\n") {
                let headers = String::from_utf8_lossy(&request[..headers_end]);
                let length = headers
                    .lines()
                    .find_map(|line| {
                        line.to_ascii_lowercase()
                            .strip_prefix("content-length:")
                            .and_then(|value| value.trim().parse::<usize>().ok())
                    })
                    .unwrap_or(0);
                if request.len() >= headers_end + 4 + length {
                    break;
                }
            }
        }
        String::from_utf8(request).unwrap()
    }

    async fn retry_server() -> (String, tokio::task::JoinHandle<usize>) {
        const OK_BODY: &str = concat!(
            "data: {\"choices\":[{\"delta\":{\"content\":\"recovered\"},\"finish_reason\":\"stop\"}]}\n\n",
            "data: [DONE]\n\n"
        );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let task = tokio::spawn(async move {
            let mut requests = 0;
            while requests < 2 {
                let (mut socket, _) = listener.accept().await.unwrap();
                requests += 1;
                let _ = read_request(&mut socket).await;
                let (status, body) = if requests == 1 {
                    (
                        "429 Too Many Requests",
                        "{\"error\":{\"message\":\"slow down\"}}",
                    )
                } else {
                    ("200 OK", OK_BODY)
                };
                let response = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                socket.write_all(response.as_bytes()).await.unwrap();
            }
            requests
        });
        (format!("http://{address}/v1"), task)
    }

    pub(super) fn key() -> ApiKey {
        ApiKey::new("sk-test-secret".into()).unwrap()
    }

    pub(super) async fn scripted_streams(
        bodies: Vec<&str>,
    ) -> (
        ProviderConfig,
        tokio::task::JoinHandle<Vec<serde_json::Value>>,
    ) {
        let bodies = bodies.into_iter().map(str::to_owned).collect::<Vec<_>>();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let task = tokio::spawn(async move {
            let mut requests = Vec::new();
            for body in bodies {
                let (mut socket, _) =
                    tokio::time::timeout(Duration::from_secs(3), listener.accept())
                        .await
                        .unwrap()
                        .unwrap();
                let request = read_request(&mut socket).await;
                let (_, payload) = request.split_once("\r\n\r\n").unwrap();
                requests.push(serde_json::from_str(payload).unwrap());
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                socket.write_all(response.as_bytes()).await.unwrap();
            }
            requests
        });
        (
            ProviderConfig {
                base_url: format!("http://{address}/v1"),
                ..ProviderConfig::default()
            },
            task,
        )
    }

    #[tokio::test]
    async fn agent_recovers_partial_text_in_the_same_turn_and_preserves_completed_tools() {
        let first = "data: {\"choices\":[{\"delta\":{\"content\":\"Привет \"}}]}\n\n";
        let second = "data: {\"choices\":[{\"delta\":{\"content\":\"из \"},\"finish_reason\":\"length\"}]}\n\n";
        let last = "data: {\"choices\":[{\"delta\":{\"content\":\"Rust\",\"tool_calls\":null},\"finish_reason\":\"stop\"}]}\n\n";
        let (config, server) = scripted_streams(vec![first, second, last]).await;
        let (sender, mut receiver) = mpsc::unbounded_channel();
        let messages = vec![
            ChatMessage::user("Check this file"),
            ChatMessage::assistant_tool_calls(
                "",
                String::new(),
                &[ToolCall {
                    id: "previous".into(),
                    name: "read_file".into(),
                    arguments: "{}".into(),
                }],
            ),
            ChatMessage::tool_result("previous", "contents"),
        ];
        AiClient::for_test_server()
            .unwrap()
            .stream_agent(
                &config,
                &key(),
                &messages,
                Some(serde_json::json!([])),
                CancellationToken::new(),
                sender,
            )
            .await
            .unwrap();
        let requests = server.await.unwrap();
        assert_eq!(requests.len(), 3);
        assert_eq!(requests[1]["messages"][3]["content"], "Привет ");
        assert_eq!(requests[2]["messages"][3]["content"], "Привет из ");
        assert_eq!(requests[2]["messages"][2]["tool_call_id"], "previous");
        assert_eq!(requests[2]["messages"].as_array().unwrap().len(), 5);
        let mut events = Vec::new();
        while let Some(event) = receiver.recv().await {
            events.push(event);
        }
        assert_eq!(
            events,
            vec![
                StreamEvent::ContentDelta("Привет ".into()),
                StreamEvent::Resuming {
                    attempt: 1,
                    max_attempts: 2
                },
                StreamEvent::ContentDelta("из ".into()),
                StreamEvent::Resuming {
                    attempt: 2,
                    max_attempts: 2
                },
                StreamEvent::ContentDelta("Rust".into()),
                StreamEvent::Done,
            ]
        );
    }

    #[tokio::test]
    async fn incomplete_batch_does_not_dispatch_even_its_valid_first_call() {
        let batch = "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"old\",\"function\":{\"name\":\"run_command\",\"arguments\":\"{}\"}},{\"index\":1,\"id\":\"bad\",\"function\":{\"name\":\"write_file\",\"arguments\":\"{\"}}]}}]}\n\n";
        let valid = "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"fresh\",\"function\":{\"name\":\"list_files\",\"arguments\":\"{}\"}}]},\"finish_reason\":\"tool_calls\"}]}\n\n";
        let missing = "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"tool_calls\"}]}\n\n";
        for interrupted in [batch, &format!("{batch}data: [DONE]\n\n")[..], missing] {
            let (config, server) = scripted_streams(vec![interrupted, valid]).await;
            let (sender, mut receiver) = mpsc::unbounded_channel();
            AiClient::for_test_server()
                .unwrap()
                .stream_agent(
                    &config,
                    &key(),
                    &[ChatMessage::user("check")],
                    Some(serde_json::json!([])),
                    CancellationToken::new(),
                    sender,
                )
                .await
                .unwrap();
            let requests = server.await.unwrap();
            assert!(!requests[1]["messages"].to_string().contains("run_command"));
            assert!(matches!(
                receiver.recv().await,
                Some(StreamEvent::Resuming { .. })
            ));
            assert!(
                matches!(receiver.recv().await, Some(StreamEvent::ToolCalls(calls)) if calls.len() == 1 && calls[0].id == "fresh")
            );
            assert_eq!(receiver.recv().await, Some(StreamEvent::Done));
            assert_eq!(receiver.recv().await, None);
        }
    }

    #[tokio::test]
    async fn empty_agent_responses_are_bounded_and_filter_is_final() {
        let empty = "data: [DONE]\n\n";
        let filter = "data: {\"choices\":[{\"finish_reason\":\"content_filter\"}]}\n\n";
        for (bodies, retries) in [(vec![empty; 3], 2), (vec![filter], 0)] {
            let (config, server) = scripted_streams(bodies).await;
            let (sender, mut receiver) = mpsc::unbounded_channel();
            let err = AiClient::for_test_server()
                .unwrap()
                .stream_agent(
                    &config,
                    &key(),
                    &[ChatMessage::user("check")],
                    None,
                    CancellationToken::new(),
                    sender,
                )
                .await
                .unwrap_err();
            assert!(matches!(
                err,
                AiError::EmptyResponse | AiError::Incomplete(_)
            ));
            assert_eq!(server.await.unwrap().len(), retries + 1);
            let mut actual = 0;
            while let Some(event) = receiver.recv().await {
                assert!(matches!(event, StreamEvent::Resuming { .. }));
                actual += 1;
            }
            assert_eq!(actual, retries);
        }
    }

    #[tokio::test]
    async fn stop_during_recovery_never_starts_another_request() {
        let (config, server) = scripted_streams(vec!["data: [DONE]\n\n"]).await;
        let (sender, mut receiver) = mpsc::unbounded_channel();
        let cancel = CancellationToken::new();
        let mut client = AiClient::for_test_server().unwrap();
        client.timeouts.retry_base = Duration::from_secs(3);
        let stop = cancel.clone();
        let task = tokio::spawn(async move {
            client
                .stream_agent(&config, &key(), &[], None, cancel, sender)
                .await
        });
        assert!(matches!(
            receiver.recv().await,
            Some(StreamEvent::Resuming { .. })
        ));
        stop.cancel();
        assert!(matches!(
            tokio::time::timeout(Duration::from_secs(1), task)
                .await
                .unwrap()
                .unwrap(),
            Err(AiError::Cancelled)
        ));
        assert_eq!(server.await.unwrap().len(), 1);
        assert!(receiver.recv().await.is_none());
    }

    #[tokio::test]
    async fn explicit_finish_does_not_wait_for_socket_close() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let task = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            read_request(&mut socket).await;
            socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {\"choices\":[{\"delta\":{\"content\":\"done\"},\"finish_reason\":\"stop\"}]}\n\ndata: {\"choices\":[],\"usage\":{\"total_tokens\":42}}\n\n").await.unwrap();
            tokio::time::sleep(Duration::from_secs(10)).await;
        });
        let config = ProviderConfig {
            base_url: format!("http://{address}/v1"),
            ..ProviderConfig::default()
        };
        let (sender, mut receiver) = mpsc::unbounded_channel();
        tokio::time::timeout(
            Duration::from_secs(3),
            AiClient::for_test_server().unwrap().stream_chat(
                &config,
                &key(),
                &[],
                CancellationToken::new(),
                sender,
            ),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(
            receiver.recv().await,
            Some(StreamEvent::ContentDelta("done".into()))
        );
        assert!(matches!(receiver.recv().await, Some(StreamEvent::Usage(_))));
        assert_eq!(receiver.recv().await, Some(StreamEvent::Done));
        task.abort();
    }

    #[test]
    fn write_progress_extracts_fragmented_escapes_and_unicode() {
        let arguments = concat!(
            r#"{"path":"src/\ud83e\udd80.rs","content":"first line\n"#,
            r#"\"quoted\"\t\u041f\u0440\u0438\u0432\u0435\u0442 \ud83e\udd80"}"#
        );
        let path = "src/🦀.rs";
        let content = "first line\n\"quoted\"\tПривет 🦀";
        let mut fragment = String::new();
        let mut saw_path = false;
        let mut saw_content = false;

        for ch in arguments.chars() {
            fragment.push(ch);
            if let Some((fragment_path, fragment_content, truncated)) =
                extract_write_file_progress(&fragment)
            {
                assert_eq!(fragment_path, path);
                assert!(content.starts_with(fragment_content.as_str()));
                assert!(!truncated);
                saw_path = true;
                saw_content |= !fragment_content.is_empty();
            }
        }

        assert!(saw_path);
        assert!(saw_content);
        assert_eq!(
            extract_write_file_progress(arguments).unwrap(),
            (path.into(), content.into(), false)
        );
    }

    #[test]
    fn write_progress_accepts_any_key_order_and_incomplete_content() {
        let arguments = concat!(
            r#"{"content":"fn main() {\n    // Привет 🦀\n}","#,
            r#""path":"src/main.rs"}"#
        );
        assert_eq!(
            extract_write_file_progress(arguments).unwrap(),
            (
                "src/main.rs".into(),
                "fn main() {\n    // Привет 🦀\n}".into(),
                false,
            )
        );

        let incomplete = r#"{"content":"unterminated \u041"#;
        assert!(extract_write_file_progress(incomplete).is_none());
        let with_path = r#"{"path":"src/lib.rs","content":"unterminated \u041"#;
        assert_eq!(
            extract_write_file_progress(with_path).unwrap(),
            ("src/lib.rs".into(), "unterminated ".into(), false)
        );
    }

    #[test]
    fn write_progress_snapshot_is_bounded_on_a_character_boundary() {
        let content = "🦀".repeat(MAX_WRITE_PROGRESS_BYTES / 4 + 100);
        let arguments = serde_json::json!({
            "path": "src/large.rs",
            "content": content,
        })
        .to_string();
        let (path, snapshot, truncated) = extract_write_file_progress(&arguments).unwrap();

        assert_eq!(path, "src/large.rs");
        assert!(truncated);
        assert!(snapshot.len() <= MAX_WRITE_PROGRESS_BYTES);
        assert!(snapshot.is_char_boundary(snapshot.len()));
        assert!(content.starts_with(snapshot.as_str()));
    }

    #[tokio::test]
    async fn streams_reasoning_content_and_usage() {
        let body = concat!(
            "data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"Think \"}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"content\":\"Hello\"}}],\"usage\":{\"total_tokens\":8}}\n\n",
            "data: [DONE]\n\n"
        );
        let (base_url, request) = server("200 OK", "text/event-stream", body, 7).await;
        let mut config = ProviderConfig::default().with_region(Region::China);
        config.base_url = base_url;
        let (sender, mut receiver) = mpsc::unbounded_channel();

        AiClient::for_test_server()
            .unwrap()
            .stream_chat(
                &config,
                &key(),
                &[ChatMessage::user("Hi")],
                CancellationToken::new(),
                sender,
            )
            .await
            .unwrap();

        let mut received = Vec::new();
        while let Some(event) = receiver.recv().await {
            received.push(event);
        }
        assert_eq!(
            received,
            vec![
                StreamEvent::ReasoningDelta("Think ".into()),
                StreamEvent::Usage(serde_json::json!({"total_tokens": 8})),
                StreamEvent::ContentDelta("Hello".into()),
                StreamEvent::Done,
            ]
        );
        let request = request.await.unwrap();
        assert!(request.contains("AIRcode/"));
        assert!(request.contains("\"model\":\"k3.1-pro\""));
        assert!(request.contains("\"thinking\":{\"type\":\"enabled\"}"));
    }

    #[tokio::test]
    async fn assembles_tool_calls_from_fragments() {
        let body = concat!(
            "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call-1\",\"function\":{\"name\":\"write_file\",\"arguments\":\"{\\\"path\\\":\"}}]}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"\\\"src/main.rs\\\",\\\"content\\\":\\\"fn main() {}\\\"}\"}}]}}]}\n\n",
            "data: [DONE]\n\n"
        );
        let (base_url, _) = server("200 OK", "text/event-stream", body, 3).await;
        let config = ProviderConfig {
            base_url,
            ..ProviderConfig::default()
        };
        let (sender, mut receiver) = mpsc::unbounded_channel();

        AiClient::for_test_server()
            .unwrap()
            .stream_chat_with_tools(
                &config,
                &key(),
                &[],
                Some(serde_json::json!([])),
                CancellationToken::new(),
                sender,
            )
            .await
            .unwrap();

        let mut events = Vec::new();
        while let Some(event) = receiver.recv().await {
            events.push(event);
        }
        assert_eq!(
            events,
            vec![
                StreamEvent::WriteFileProgress {
                    call_id: "call-1".into(),
                    path: "src/main.rs".into(),
                    content: "fn main() {}".into(),
                    content_truncated: false,
                },
                StreamEvent::ToolCalls(vec![ToolCall {
                    id: "call-1".into(),
                    name: "write_file".into(),
                    arguments: "{\"path\":\"src/main.rs\",\"content\":\"fn main() {}\"}".into(),
                }]),
                StreamEvent::Done,
            ]
        );
    }

    #[tokio::test]
    async fn batches_multiple_tool_calls_in_index_order_with_reasoning() {
        let body = concat!(
            "data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"Keep this\",\"tool_calls\":[{\"index\":1,\"id\":\"call-2\",\"function\":{\"name\":\"search_text\",\"arguments\":\"{}\"}}]}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call-1\",\"function\":{\"name\":\"read_file\"}}]}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"{\\\"path\\\":\\\"src/lib.rs\\\"}\"}}]}}]}\n\n",
            "data: [DONE]\n\n"
        );
        let (base_url, _) = server("200 OK", "text/event-stream", body, 2).await;
        let config = ProviderConfig {
            base_url,
            ..ProviderConfig::default()
        };
        let (sender, mut receiver) = mpsc::unbounded_channel();

        AiClient::for_test_server()
            .unwrap()
            .stream_chat_with_tools(
                &config,
                &key(),
                &[],
                Some(serde_json::json!([])),
                CancellationToken::new(),
                sender,
            )
            .await
            .unwrap();

        let mut events = Vec::new();
        while let Some(event) = receiver.recv().await {
            events.push(event);
        }
        assert_eq!(
            events,
            vec![
                StreamEvent::ReasoningDelta("Keep this".into()),
                StreamEvent::ToolCalls(vec![
                    ToolCall {
                        id: "call-1".into(),
                        name: "read_file".into(),
                        arguments: "{\"path\":\"src/lib.rs\"}".into(),
                    },
                    ToolCall {
                        id: "call-2".into(),
                        name: "search_text".into(),
                        arguments: "{}".into(),
                    },
                ]),
                StreamEvent::Done,
            ]
        );
    }

    #[tokio::test]
    async fn http_errors_are_readable_and_redact_the_key() {
        let (base_url, _) = server(
            "401 Unauthorized",
            "application/json",
            "{\"error\":{\"message\":\"bad key sk-test-secret\"}}",
            1024,
        )
        .await;
        let mut config = ProviderConfig::new(ProviderKind::DeepSeek);
        config.base_url = base_url;
        let (sender, _) = mpsc::unbounded_channel();

        let error = AiClient::for_test_server()
            .unwrap()
            .stream_chat(&config, &key(), &[], CancellationToken::new(), sender)
            .await
            .unwrap_err()
            .to_string();

        assert!(error.contains("401"));
        assert!(error.contains("Check that the API key"));
        assert!(!error.contains("sk-test-secret"));
    }

    #[tokio::test]
    async fn cancellation_stops_the_stream() {
        let (base_url, _) = server(
            "200 OK",
            "text/event-stream",
            "data: {\"choices\":[{\"delta\":{\"content\":\"hello\"}}]}\n\n",
            1,
        )
        .await;
        let config = ProviderConfig {
            base_url,
            ..ProviderConfig::default()
        };
        let cancel = CancellationToken::new();
        cancel.cancel();
        let (sender, _) = mpsc::unbounded_channel();

        let result = AiClient::for_test_server()
            .unwrap()
            .stream_chat(&config, &key(), &[], cancel, sender)
            .await;

        assert!(matches!(result, Err(AiError::Cancelled)));
    }

    #[tokio::test]
    async fn eof_flushes_a_complete_final_event() {
        let body =
            "data: {\"choices\":[{\"delta\":{\"content\":\"tail\"},\"finish_reason\":\"stop\"}]}\n";
        let (base_url, _) = server("200 OK", "text/event-stream", body, 5).await;
        let config = ProviderConfig {
            base_url,
            ..ProviderConfig::default()
        };
        let (sender, mut receiver) = mpsc::unbounded_channel();

        AiClient::for_test_server()
            .unwrap()
            .stream_chat(&config, &key(), &[], CancellationToken::new(), sender)
            .await
            .unwrap();

        let events = receiver.recv().await.unwrap();
        assert_eq!(events, StreamEvent::ContentDelta("tail".into()));
        assert_eq!(receiver.recv().await.unwrap(), StreamEvent::Done);
    }

    #[tokio::test]
    async fn truncated_stream_is_not_reported_as_done() {
        let body = "data: {\"choices\":[{\"delta\":{\"content\":\"partial\"}}]}\n\n";
        let (base_url, _) = server("200 OK", "text/event-stream", body, 1024).await;
        let config = ProviderConfig {
            base_url,
            ..ProviderConfig::default()
        };
        let (sender, _) = mpsc::unbounded_channel();

        let error = AiClient::for_test_server()
            .unwrap()
            .stream_chat(&config, &key(), &[], CancellationToken::new(), sender)
            .await
            .unwrap_err();

        assert!(
            error
                .to_string()
                .contains("before the response was complete")
        );
    }

    #[tokio::test]
    async fn in_stream_errors_are_surfaced_and_redacted() {
        let body = concat!(
            "data: {\"error\":{\"message\":\"bad key sk-test-secret\"}}\n\n",
            "data: [DONE]\n\n"
        );
        let (base_url, _) = server("200 OK", "text/event-stream", body, 1024).await;
        let config = ProviderConfig {
            base_url,
            ..ProviderConfig::default()
        };
        let (sender, _) = mpsc::unbounded_channel();

        let error = AiClient::for_test_server()
            .unwrap()
            .stream_chat(&config, &key(), &[], CancellationToken::new(), sender)
            .await
            .unwrap_err()
            .to_string();

        assert!(error.contains("[REDACTED]"));
        assert!(!error.contains("sk-test-secret"));
    }

    #[tokio::test]
    async fn cancellation_interrupts_an_active_stream() {
        let body = concat!(
            "data: {\"choices\":[{\"delta\":{\"content\":\"first\"}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"content\":\"second\"}}]}\n\n",
            "data: [DONE]\n\n"
        );
        let (base_url, _) = server("200 OK", "text/event-stream", body, 1).await;
        let config = ProviderConfig {
            base_url,
            ..ProviderConfig::default()
        };
        let cancel = CancellationToken::new();
        let (sender, mut receiver) = mpsc::unbounded_channel();
        let client = std::sync::Arc::new(AiClient::for_test_server().unwrap());
        let task = {
            let cancel = cancel.clone();
            tokio::spawn(async move {
                client
                    .stream_chat(&config, &key(), &[], cancel, sender)
                    .await
            })
        };

        let first = tokio::time::timeout(Duration::from_secs(10), receiver.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(first, StreamEvent::ContentDelta("first".into()));
        cancel.cancel();

        assert!(matches!(task.await.unwrap(), Err(AiError::Cancelled)));
    }

    #[tokio::test]
    async fn length_and_content_filter_are_incomplete_not_done() {
        for (reason, expected) in [
            ("length", "token limit"),
            ("content_filter", "content filter"),
        ] {
            let body = Box::leak(
                format!(
                    "data: {{\"choices\":[{{\"delta\":{{\"content\":\"partial\"}},\"finish_reason\":\"{reason}\"}}]}}\n\ndata: [DONE]\n\n"
                )
                .into_boxed_str(),
            );
            let (base_url, _) = server("200 OK", "text/event-stream", body, 1024).await;
            let config = ProviderConfig {
                base_url,
                ..ProviderConfig::default()
            };
            let (sender, mut receiver) = mpsc::unbounded_channel();
            let error = AiClient::for_test_server()
                .unwrap()
                .stream_chat(&config, &key(), &[], CancellationToken::new(), sender)
                .await
                .unwrap_err();
            assert!(matches!(
                &error,
                AiError::TokenLimit | AiError::Incomplete(_)
            ));
            assert!(error.to_string().contains(expected), "{error}");
            let mut events = Vec::new();
            while let Some(event) = receiver.recv().await {
                events.push(event);
            }
            assert_eq!(
                events,
                vec![StreamEvent::ContentDelta("partial".into())],
                "an incomplete response must not emit Done"
            );
        }
    }

    #[tokio::test]
    async fn empty_and_reasoning_only_responses_never_complete_a_task() {
        for body in [
            "data: [DONE]\n\n",
            "data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"thinking\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n",
        ] {
            let (base_url, request) = server("200 OK", "text/event-stream", body, 1024).await;
            let config = ProviderConfig {
                base_url,
                ..ProviderConfig::default()
            };
            let (sender, mut receiver) = mpsc::unbounded_channel();
            let error = AiClient::for_test_server()
                .unwrap()
                .stream_chat(&config, &key(), &[], CancellationToken::new(), sender)
                .await
                .unwrap_err();
            assert!(matches!(error, AiError::EmptyResponse));
            while let Some(event) = receiver.recv().await {
                assert!(!matches!(
                    event,
                    StreamEvent::Done | StreamEvent::ToolCalls(_)
                ));
            }
            request.await.unwrap();
        }
    }

    #[tokio::test]
    async fn response_header_stall_has_a_bounded_deadline() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            loop {
                let (mut socket, _) = listener.accept().await.unwrap();
                tokio::spawn(async move {
                    let _ = read_request(&mut socket).await;
                    tokio::time::sleep(Duration::from_secs(5)).await;
                });
            }
        });
        let config = ProviderConfig {
            base_url: format!("http://{address}/v1"),
            ..ProviderConfig::default()
        };
        let (sender, _) = mpsc::unbounded_channel();
        let error = tokio::time::timeout(
            Duration::from_secs(4),
            AiClient::for_test_server()
                .unwrap()
                .with_test_timeouts(Duration::from_millis(250), STREAM_IDLE_TIMEOUT)
                .stream_chat(&config, &key(), &[], CancellationToken::new(), sender),
        )
        .await
        .expect("stalled stream exceeded the test deadline")
        .unwrap_err();
        assert!(error.to_string().contains("stalled"), "{error}");
        assert!(error.to_string().contains("headers"), "{error}");
        server.abort();
    }

    #[tokio::test]
    async fn heartbeat_only_stream_does_not_extend_the_semantic_deadline() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let _ = read_request(&mut socket).await;
            socket
                .write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n",
                )
                .await
                .unwrap();
            for _ in 0..40 {
                if socket.write_all(b": keepalive\n\n").await.is_err() {
                    break;
                }
                let _ = socket.flush().await;
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            tokio::time::sleep(Duration::from_secs(5)).await;
        });
        let config = ProviderConfig {
            base_url: format!("http://{address}/v1"),
            ..ProviderConfig::default()
        };
        let (sender, _) = mpsc::unbounded_channel();
        let error = tokio::time::timeout(
            Duration::from_secs(4),
            AiClient::for_test_server()
                .unwrap()
                .with_test_timeouts(Duration::from_millis(250), Duration::from_millis(250))
                .stream_chat(&config, &key(), &[], CancellationToken::new(), sender),
        )
        .await
        .expect("heartbeat-only stream exceeded the test deadline")
        .unwrap_err();
        assert!(error.to_string().contains("stalled"), "{error}");
        server.abort();
    }

    #[tokio::test]
    async fn cancellation_interrupts_the_response_header_wait() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let _ = read_request(&mut socket).await;
            tokio::time::sleep(Duration::from_secs(2)).await;
        });
        let config = ProviderConfig {
            base_url: format!("http://{address}/v1"),
            ..ProviderConfig::default()
        };
        let cancel = CancellationToken::new();
        let (sender, _) = mpsc::unbounded_channel();
        let client = std::sync::Arc::new(AiClient::for_test_server().unwrap());
        let task = {
            let cancel = cancel.clone();
            tokio::spawn(async move {
                client
                    .stream_chat(&config, &key(), &[], cancel, sender)
                    .await
            })
        };
        tokio::time::sleep(Duration::from_millis(40)).await;
        cancel.cancel();

        let result = tokio::time::timeout(Duration::from_secs(1), task)
            .await
            .expect("header cancellation exceeded the test deadline")
            .unwrap();
        assert!(matches!(result, Err(AiError::Cancelled)));
        server.abort();
    }

    #[tokio::test]
    async fn transient_rate_limit_retries_before_exposing_output() {
        let (base_url, requests) = retry_server().await;
        let config = ProviderConfig {
            base_url,
            ..ProviderConfig::default()
        };
        let (sender, mut receiver) = mpsc::unbounded_channel();
        AiClient::for_test_server()
            .unwrap()
            .stream_chat(&config, &key(), &[], CancellationToken::new(), sender)
            .await
            .unwrap();
        let mut events = Vec::new();
        while let Some(event) = receiver.recv().await {
            events.push(event);
        }
        assert!(matches!(
            events[0],
            StreamEvent::Retrying { attempt: 1, .. }
        ));
        assert!(events.contains(&StreamEvent::ContentDelta("recovered".into())));
        assert_eq!(events.last(), Some(&StreamEvent::Done));
        assert_eq!(requests.await.unwrap(), 2);
    }

    #[tokio::test]
    async fn partial_output_prevents_a_retry_and_duplicate_actions() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let attempts = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let server_attempts = attempts.clone();
        let server = tokio::spawn(async move {
            loop {
                let (mut socket, _) = listener.accept().await.unwrap();
                server_attempts.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let _ = read_request(&mut socket).await;
                let body = "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call-1\",\"function\":{\"name\":\"write_file\",\"arguments\":\"{\\\"path\\\":\\\"src/main.rs\\\"}\"}}]}}]}\n\n";
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                socket.write_all(response.as_bytes()).await.unwrap();
            }
        });
        let config = ProviderConfig {
            base_url: format!("http://{address}/v1"),
            ..ProviderConfig::default()
        };
        let (sender, _) = mpsc::unbounded_channel();
        let error = AiClient::for_test_server()
            .unwrap()
            .stream_chat_with_tools(
                &config,
                &key(),
                &[],
                Some(serde_json::json!([])),
                CancellationToken::new(),
                sender,
            )
            .await
            .unwrap_err();
        assert!(
            error
                .to_string()
                .contains("before the response was complete")
        );
        tokio::time::sleep(Duration::from_millis(30)).await;
        assert_eq!(
            attempts.load(std::sync::atomic::Ordering::SeqCst),
            1,
            "a retry after exposed tool output could duplicate an action"
        );
        server.abort();
    }
}
