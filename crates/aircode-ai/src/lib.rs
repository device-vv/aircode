mod client;
mod completion;
mod context;
mod credentials;
mod model_window;
mod provider;
mod settings;
mod sse;

pub use client::{AiClient, AiError, StreamEvent, TrustRequest, WindowSource};
pub use completion::{
    completion_messages, request_completion, summarize_conversation, summary_messages,
};
pub use credentials::{ApiKey, CredentialStore};
pub use provider::{
    AgentLimits, AssistantToolCall, AssistantToolFunction, ChatMessage, MessageRole,
    ProviderConfig, ProviderKind, ReasoningEffort, Region, ToolCall, ToolCallKind,
};
pub use settings::{AgentProfile, AppSettings, MAX_AGENT_PROFILES, SettingsStore, normalize_alias};
