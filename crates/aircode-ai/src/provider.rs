use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

const LOCAL_AUTO_CONTEXT_WINDOW: usize = 8_000;
const GIGACHAT_CONTEXT_WINDOW: usize = 8_192;
const DISABLED_CONTEXT_WINDOW: u32 = u32::MAX;
const MIN_AGENT_CONTEXT_WINDOW: usize = 1_024;
const MAX_AGENT_CONTEXT_WINDOW: usize = 1_048_576;
const DEFAULT_AGENT_CONTEXT_WINDOW: usize = 8_192;
const DEFAULT_AGENT_INPUT_TOKENS: usize = 4_800;
const DEFAULT_AGENT_OUTPUT_TOKENS: usize = 1_800;
const DEFAULT_AGENT_MAX_STEPS: usize = 64;
const DEFAULT_AGENT_CONTINUATIONS: usize = 12;
const MAX_AGENT_STEPS: usize = 512;
const MAX_AGENT_CONTINUATIONS: usize = 32;
const GIGACHAT_4_MODEL: &str = "gigachat4";

pub const KIMI_CODE_MODELS: &[&str] = &[
    "k3.1-pro",
    "k3.1-pro-highspeed",
    "k3",
    "k3-256k",
    "kimi-for-coding",
    "kimi-for-coding-highspeed",
];

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderKind {
    KimiCode,
    KimiPlatform,
    DeepSeek,
    RouterAi,
    OpenAiCompatible,
}

impl ProviderKind {
    pub const ALL: [Self; 5] = [
        Self::KimiCode,
        Self::KimiPlatform,
        Self::DeepSeek,
        Self::RouterAi,
        Self::OpenAiCompatible,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::KimiCode => "Kimi Code",
            Self::KimiPlatform => "Kimi Platform",
            Self::DeepSeek => "DeepSeek",
            Self::RouterAi => "RouterAI",
            Self::OpenAiCompatible => "OpenAI compatible",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Region {
    China,
    Overseas,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ReasoningEffort {
    Low,
    High,
    Max,
}

impl ReasoningEffort {
    pub const ALL: [Self; 3] = [Self::Low, Self::High, Self::Max];

    pub fn label(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::High => "high",
            Self::Max => "max",
        }
    }
}

#[derive(Default, Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentLimits {
    pub input_tokens: usize,
    pub output_tokens: usize,
    pub max_steps: usize,
    pub continuations: usize,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ProviderConfig {
    pub kind: ProviderKind,
    pub region: Region,
    pub base_url: String,
    pub model: String,
    pub effort: ReasoningEffort,
    #[serde(default)]
    pub context_window_tokens: u32,
    #[serde(default)]
    pub limits: AgentLimits,
}

impl Default for ProviderConfig {
    fn default() -> Self {
        Self::kimi_code(Region::China)
    }
}

impl ProviderConfig {
    pub fn kimi_code(region: Region) -> Self {
        Self {
            kind: ProviderKind::KimiCode,
            region,
            base_url: match region {
                Region::China => "https://api.kimi.com/coding/v1",
                Region::Overseas => "https://api.kimi.ai/coding/v1",
            }
            .into(),
            model: "k3.1-pro".into(),
            effort: ReasoningEffort::High,
            context_window_tokens: 0,
            limits: AgentLimits::default(),
        }
    }

    pub fn new(kind: ProviderKind) -> Self {
        match kind {
            ProviderKind::KimiCode => Self::kimi_code(Region::China),
            ProviderKind::KimiPlatform => Self {
                kind,
                region: Region::China,
                base_url: "https://api.moonshot.cn/v1".into(),
                model: String::new(),
                effort: ReasoningEffort::High,
                context_window_tokens: 0,
                limits: AgentLimits::default(),
            },
            ProviderKind::DeepSeek => Self {
                kind,
                region: Region::Overseas,
                base_url: "https://api.deepseek.com".into(),
                model: "deepseek-flash".into(),
                effort: ReasoningEffort::High,
                context_window_tokens: 0,
                limits: AgentLimits::default(),
            },
            ProviderKind::RouterAi | ProviderKind::OpenAiCompatible => Self {
                kind,
                region: Region::Overseas,
                base_url: if kind == ProviderKind::RouterAi {
                    "https://routerai.ru/api/v1".into()
                } else {
                    String::new()
                },
                model: String::new(),
                effort: ReasoningEffort::High,
                context_window_tokens: 0,
                limits: AgentLimits::default(),
            },
        }
    }

    pub fn with_region(mut self, region: Region) -> Self {
        if matches!(
            self.kind,
            ProviderKind::KimiCode | ProviderKind::KimiPlatform
        ) {
            let model = self.model;
            let effort = self.effort;
            let context_window_tokens = self.context_window_tokens;
            let limits = self.limits;
            self = Self::new(self.kind);
            self.region = region;
            self.base_url = match (self.kind, region) {
                (ProviderKind::KimiCode, Region::China) => "https://api.kimi.com/coding/v1",
                (ProviderKind::KimiCode, Region::Overseas) => "https://api.kimi.ai/coding/v1",
                (ProviderKind::KimiPlatform, Region::China) => "https://api.moonshot.cn/v1",
                (ProviderKind::KimiPlatform, Region::Overseas) => "https://api.moonshot.ai/v1",
                _ => unreachable!(),
            }
            .into();
            self.model = model;
            self.effort = effort;
            self.context_window_tokens = context_window_tokens;
            self.limits = limits;
        }
        self
    }

    pub fn effective_context_window(&self) -> Option<usize> {
        if self.kind != ProviderKind::OpenAiCompatible {
            return None;
        }
        match self.context_window_tokens {
            0 if self.model.trim().eq_ignore_ascii_case(GIGACHAT_4_MODEL) => {
                Some(GIGACHAT_CONTEXT_WINDOW)
            }
            0 => is_local_endpoint(&self.base_url).then_some(LOCAL_AUTO_CONTEXT_WINDOW),
            DISABLED_CONTEXT_WINDOW => None,
            tokens => Some(tokens as usize),
        }
    }

    pub fn uses_auto_window(&self) -> bool {
        self.kind == ProviderKind::OpenAiCompatible && self.context_window_tokens == 0
    }

    /// Conservative starting budget until the server reports its loaded context.
    pub fn agent_window(&self) -> Option<usize> {
        self.effective_context_window().or_else(|| {
            self.uses_auto_window()
                .then_some(DEFAULT_AGENT_CONTEXT_WINDOW)
        })
    }

    pub fn agent_limits(&self) -> AgentLimits {
        self.agent_limits_for_window(self.agent_window().unwrap_or(DEFAULT_AGENT_CONTEXT_WINDOW))
    }

    pub fn agent_limits_for_window(&self, window: usize) -> AgentLimits {
        let window = window.clamp(MIN_AGENT_CONTEXT_WINDOW, MAX_AGENT_CONTEXT_WINDOW);
        // Treat the 8000-token local default as the same 8k class as GigaChat's 8192.
        let scaling_window = if window == LOCAL_AUTO_CONTEXT_WINDOW {
            GIGACHAT_CONTEXT_WINDOW
        } else {
            window
        };
        let default_input = scaled_agent_default(DEFAULT_AGENT_INPUT_TOKENS, scaling_window);
        let default_output =
            scaled_agent_default(DEFAULT_AGENT_OUTPUT_TOKENS, scaling_window).min(8192);
        let reserve = (window / 6).max(256);
        let available = window.saturating_sub(reserve);

        let input_explicit = self.limits.input_tokens > 0;
        let output_explicit = self.limits.output_tokens > 0;
        let mut input_tokens = if input_explicit {
            self.limits.input_tokens
        } else {
            default_input
        };
        let mut output_tokens = if output_explicit {
            self.limits.output_tokens
        } else {
            default_output
        };
        input_tokens = input_tokens.clamp(1, available.saturating_sub(1).max(1));
        output_tokens = output_tokens.clamp(1, available.saturating_sub(1).max(1));
        if input_tokens.saturating_add(output_tokens) > available {
            match (input_explicit, output_explicit) {
                (true, false) => {
                    let min_auto_output = (default_output / 4).max(1);
                    if input_tokens <= available.saturating_sub(min_auto_output) {
                        output_tokens = available - input_tokens;
                    } else {
                        output_tokens = min_auto_output;
                        input_tokens = available - output_tokens;
                    }
                }
                (false, true) => {
                    let min_auto_input = (default_input / 4).max(1);
                    if output_tokens <= available.saturating_sub(min_auto_input) {
                        input_tokens = available - output_tokens;
                    } else {
                        input_tokens = min_auto_input;
                        output_tokens = available - input_tokens;
                    }
                }
                _ => {
                    let total = input_tokens as u128 + output_tokens as u128;
                    input_tokens = ((input_tokens as u128 * available as u128) / total) as usize;
                    output_tokens = ((output_tokens as u128 * available as u128) / total) as usize;
                    input_tokens = input_tokens.max(1);
                    output_tokens = output_tokens.max(1);
                    while input_tokens.saturating_add(output_tokens) > available {
                        if input_tokens >= output_tokens && input_tokens > 1 {
                            input_tokens -= 1;
                        } else if output_tokens > 1 {
                            output_tokens -= 1;
                        } else {
                            break;
                        }
                    }
                }
            }
        }

        // A large context does not imply a higher tolerance for retries.
        let scaling_window = scaling_window.min(DEFAULT_AGENT_CONTEXT_WINDOW);
        let default_steps =
            scaled_agent_default(DEFAULT_AGENT_MAX_STEPS, scaling_window).clamp(1, MAX_AGENT_STEPS);
        let default_continuations =
            scaled_agent_default(DEFAULT_AGENT_CONTINUATIONS, scaling_window)
                .clamp(1, MAX_AGENT_CONTINUATIONS);
        let max_steps = if self.limits.max_steps == 0 {
            default_steps
        } else {
            self.limits.max_steps.clamp(1, MAX_AGENT_STEPS)
        };
        let continuations = if self.limits.continuations == 0 {
            default_continuations
        } else {
            self.limits.continuations.clamp(1, MAX_AGENT_CONTINUATIONS)
        };

        AgentLimits {
            input_tokens,
            output_tokens,
            max_steps,
            continuations,
        }
    }

    pub fn model_options(&self) -> &'static [&'static str] {
        match self.kind {
            ProviderKind::KimiCode => KIMI_CODE_MODELS,
            _ => &[],
        }
    }

    pub fn supports_effort(&self) -> bool {
        self.kind == ProviderKind::KimiCode && self.model != "kimi-for-coding-highspeed"
    }

    pub fn endpoint(&self) -> String {
        let base = self.base_url.trim_end_matches('/');
        if base.ends_with("/chat/completions") {
            base.into()
        } else {
            format!("{base}/chat/completions")
        }
    }

    pub fn credential_id(&self) -> String {
        format!("{}:{}", self.kind.label(), self.base_url)
    }

    pub fn session_compatible_with(&self, other: &Self) -> bool {
        self.kind == other.kind
            && self.region == other.region
            && self.base_url == other.base_url
            && self.model == other.model
            && self.effort == other.effort
            && self.context_window_tokens == other.context_window_tokens
            && self.limits == other.limits
    }

    pub fn request_body(&self, messages: &[ChatMessage]) -> Value {
        let mut body = json!({
            "model": self.model,
            "messages": messages,
            "stream": true,
        });
        if self.kind == ProviderKind::KimiCode {
            body["thinking"] = json!({"type": "enabled"});
            if self.supports_effort() {
                body["reasoning_effort"] = Value::String(self.effort.label().into());
            }
        }
        body
    }

    pub fn request_body_with_tools(&self, messages: &[ChatMessage], tools: Option<Value>) -> Value {
        let mut body = self.request_body(messages);
        if let Some(tools) = tools {
            body["tools"] = tools;
            body["tool_choice"] = Value::String("auto".into());
        }
        body
    }
}

fn scaled_agent_default(base: usize, window: usize) -> usize {
    ((base as u128 * window as u128) / GIGACHAT_CONTEXT_WINDOW as u128) as usize
}

fn is_local_endpoint(base_url: &str) -> bool {
    let Ok(url) = reqwest::Url::parse(base_url.trim()) else {
        return false;
    };
    let Some(host) = url.host_str() else {
        return false;
    };
    let host = host.trim_end_matches('.');
    let lower = host.to_ascii_lowercase();
    if lower == "localhost" || lower.ends_with(".localhost") {
        return true;
    }
    let ip = host
        .strip_prefix('[')
        .and_then(|host| host.strip_suffix(']'))
        .unwrap_or(host);
    match ip.parse::<std::net::IpAddr>() {
        Ok(std::net::IpAddr::V4(ip)) => ip.is_loopback() || ip.is_private(),
        Ok(std::net::IpAddr::V6(ip)) => ip.is_loopback() || ip.is_unique_local(),
        Err(_) => false,
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub arguments: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MessageRole {
    System,
    User,
    Assistant,
    Tool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ChatMessage {
    pub role: MessageRole,
    pub content: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_content: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tool_calls: Vec<AssistantToolCall>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct AssistantToolCall {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: ToolCallKind,
    pub function: AssistantToolFunction,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ToolCallKind {
    Function,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct AssistantToolFunction {
    pub name: String,
    pub arguments: String,
}

impl ChatMessage {
    pub fn user(content: impl Into<String>) -> Self {
        Self {
            role: MessageRole::User,
            content: content.into(),
            reasoning_content: None,
            tool_calls: Vec::new(),
            tool_call_id: None,
        }
    }

    pub fn assistant(content: impl Into<String>) -> Self {
        Self {
            role: MessageRole::Assistant,
            content: content.into(),
            reasoning_content: None,
            tool_calls: Vec::new(),
            tool_call_id: None,
        }
    }

    pub fn system(content: impl Into<String>) -> Self {
        Self {
            role: MessageRole::System,
            content: content.into(),
            reasoning_content: None,
            tool_calls: Vec::new(),
            tool_call_id: None,
        }
    }

    pub fn assistant_tool_calls(
        content: impl Into<String>,
        reasoning_content: String,
        calls: &[ToolCall],
    ) -> Self {
        Self {
            role: MessageRole::Assistant,
            content: content.into(),
            reasoning_content: Some(reasoning_content),
            tool_calls: calls
                .iter()
                .map(|call| AssistantToolCall {
                    id: call.id.clone(),
                    kind: ToolCallKind::Function,
                    function: AssistantToolFunction {
                        name: call.name.clone(),
                        arguments: call.arguments.clone(),
                    },
                })
                .collect(),
            tool_call_id: None,
        }
    }

    pub fn tool_result(call_id: impl Into<String>, content: impl Into<String>) -> Self {
        Self {
            role: MessageRole::Tool,
            content: content.into(),
            reasoning_content: None,
            tool_calls: Vec::new(),
            tool_call_id: Some(call_id.into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kimi_k31_pro_always_enables_thinking() {
        let config = ProviderConfig::default();
        let body = config.request_body(&[ChatMessage::user("Hello")]);

        assert_eq!(body["model"], "k3.1-pro");
        assert_eq!(body["thinking"]["type"], "enabled");
        assert_eq!(body["reasoning_effort"], "high");
        assert_eq!(body["stream"], true);
    }

    #[test]
    fn kimi_highspeed_does_not_send_adjustable_effort() {
        let config = ProviderConfig {
            model: "kimi-for-coding-highspeed".into(),
            ..ProviderConfig::default()
        };

        let body = config.request_body(&[]);

        assert_eq!(body["thinking"]["type"], "enabled");
        assert!(body.get("reasoning_effort").is_none());
    }

    #[test]
    fn region_selects_official_kimi_endpoint() {
        let config = ProviderConfig::default().with_region(Region::Overseas);

        assert_eq!(config.base_url, "https://api.kimi.ai/coding/v1");
        assert_eq!(
            config.endpoint(),
            "https://api.kimi.ai/coding/v1/chat/completions"
        );
    }

    #[test]
    fn endpoint_does_not_duplicate_path() {
        let config = ProviderConfig {
            base_url: "https://api.kimi.com/coding/v1/chat/completions/".into(),
            ..ProviderConfig::default()
        };

        assert_eq!(
            config.endpoint(),
            "https://api.kimi.com/coding/v1/chat/completions"
        );
    }

    #[test]
    fn model_or_effort_change_requires_new_session() {
        let original = ProviderConfig::default();
        let mut changed = original.clone();
        changed.model = "k3".into();

        assert!(!original.session_compatible_with(&changed));
        assert!(original.session_compatible_with(&original.clone()));
    }

    #[test]
    fn non_kimi_request_does_not_get_kimi_fields() {
        let mut config = ProviderConfig::new(ProviderKind::DeepSeek);
        let body = config.request_body(&[]);

        assert!(body.get("thinking").is_none());
        assert!(body.get("reasoning_effort").is_none());
        config.base_url = "https://routerai.ru/api/v1".into();
        assert_eq!(config.kind, ProviderKind::DeepSeek);
    }

    #[test]
    fn tool_followup_uses_openai_messages_and_preserves_kimi_reasoning() {
        let calls = vec![ToolCall {
            id: "call-1".into(),
            name: "read_file".into(),
            arguments: "{\"path\":\"src/lib.rs\"}".into(),
        }];
        let messages = vec![
            ChatMessage::assistant_tool_calls("Checking", "Kimi reasoning".into(), &calls),
            ChatMessage::tool_result("call-1", "file contents"),
        ];
        let body = ProviderConfig::default().request_body(&messages);

        assert_eq!(body["messages"][0]["tool_calls"][0]["id"], "call-1");
        assert_eq!(body["messages"][0]["tool_calls"][0]["type"], "function");
        assert_eq!(
            body["messages"][0]["tool_calls"][0]["function"]["name"],
            "read_file"
        );
        assert_eq!(body["messages"][0]["reasoning_content"], "Kimi reasoning");
        assert_eq!(body["messages"][1]["role"], "tool");
        assert_eq!(body["messages"][1]["tool_call_id"], "call-1");
        assert!(body["messages"][1].get("reasoning_content").is_none());
    }

    fn openai_config(base_url: &str, context_window_tokens: u32) -> ProviderConfig {
        ProviderConfig {
            kind: ProviderKind::OpenAiCompatible,
            base_url: base_url.into(),
            context_window_tokens,
            ..ProviderConfig::default()
        }
    }

    #[test]
    fn old_settings_without_context_window_deserialize_as_auto() {
        let mut legacy =
            serde_json::to_value(openai_config("http://localhost:11434/v1", 0)).unwrap();
        legacy
            .as_object_mut()
            .unwrap()
            .remove("context_window_tokens");
        let migrated: ProviderConfig = serde_json::from_value(legacy).unwrap();
        assert_eq!(migrated.context_window_tokens, 0);
        assert_eq!(migrated.effective_context_window(), Some(8_000));

        let mut cloud =
            serde_json::to_value(openai_config("https://api.example.com/v1", 0)).unwrap();
        cloud
            .as_object_mut()
            .unwrap()
            .remove("context_window_tokens");
        let migrated: ProviderConfig = serde_json::from_value(cloud).unwrap();
        assert_eq!(migrated.context_window_tokens, 0);
        assert_eq!(migrated.effective_context_window(), None);

        let toml_text =
            toml::to_string_pretty(&openai_config("http://localhost:11434/v1", 0)).unwrap();
        let legacy_toml = toml_text
            .lines()
            .filter(|line| !line.trim_start().starts_with("context_window_tokens"))
            .collect::<Vec<_>>()
            .join("\n");
        let migrated: ProviderConfig = toml::from_str(&legacy_toml).unwrap();
        assert_eq!(migrated.context_window_tokens, 0);
        assert_eq!(migrated.effective_context_window(), Some(8_000));
    }

    #[test]
    fn explicit_context_window_overrides_auto_and_can_be_disabled() {
        for tokens in [4_000, 8_000, 8_192, 16_000, 32_000, 64_000, 128_000] {
            assert_eq!(
                openai_config("http://localhost:11434/v1", tokens).effective_context_window(),
                Some(tokens as usize)
            );
            assert_eq!(
                openai_config("https://api.example.com/v1", tokens).effective_context_window(),
                Some(tokens as usize)
            );
        }
        assert_eq!(
            openai_config("http://localhost:11434/v1", u32::MAX).effective_context_window(),
            None
        );
        assert_eq!(
            openai_config("https://api.example.com/v1", u32::MAX).effective_context_window(),
            None
        );
    }

    #[test]
    fn gigachat4_auto_context_window_is_8192_for_cloud_and_local() {
        for model in ["gigachat4", "GigaChat4", " GIGACHAT4 "] {
            for base_url in [
                "https://gigachat.example/v1",
                "http://localhost:11434/v1",
                "http://192.168.1.20:8000/v1",
            ] {
                let mut config = openai_config(base_url, 0);
                config.model = model.into();
                assert_eq!(config.effective_context_window(), Some(8_192), "{base_url}");
                let limits = config.agent_limits();
                assert_eq!(limits.input_tokens, 4_800);
                assert_eq!(limits.output_tokens, 1_800);
                assert_eq!(limits.max_steps, 64);
                assert_eq!(limits.continuations, 12);
            }
        }

        let mut disabled = openai_config("https://gigachat.example/v1", u32::MAX);
        disabled.model = "gigachat4".into();
        assert_eq!(disabled.effective_context_window(), None);
    }

    #[test]
    fn auto_context_window_detects_loopback_and_private_lan() {
        for url in [
            "http://localhost:11434/v1",
            "https://LOCALHOST/v1",
            "http://localhost./v1",
            "http://127.0.0.1:1234/v1",
            "http://[::1]:8080/v1",
            "http://192.168.1.20:8000/v1",
            "http://10.1.2.3/v1",
            "http://172.16.0.1/v1",
            "http://172.31.255.254/v1",
            "http://[fd00::1]:8000/v1",
        ] {
            assert_eq!(
                openai_config(url, 0).effective_context_window(),
                Some(8_000),
                "{url}"
            );
        }
        for url in [
            "https://api.example.com/v1",
            "http://8.8.8.8/v1",
            "http://172.32.0.1/v1",
            "http://192.169.1.1/v1",
            "http://localhost.example.com/v1",
            "http://[2001:db8::1]:8080/v1",
            "not a url",
            "",
        ] {
            assert_eq!(
                openai_config(url, 0).effective_context_window(),
                None,
                "{url}"
            );
        }
    }

    #[test]
    fn legacy_config_without_limits_uses_auto_defaults() {
        let mut legacy =
            serde_json::to_value(openai_config("http://localhost:11434/v1", 0)).unwrap();
        legacy.as_object_mut().unwrap().remove("limits");
        let migrated: ProviderConfig = serde_json::from_value(legacy).unwrap();
        assert_eq!(migrated.limits, AgentLimits::default());
        assert_eq!(
            migrated.agent_limits(),
            AgentLimits {
                input_tokens: 4_800,
                output_tokens: 1_800,
                max_steps: 64,
                continuations: 12,
            }
        );

        let partial: AgentLimits =
            serde_json::from_value(serde_json::json!({"input_tokens": 1_200})).unwrap();
        assert_eq!(
            partial,
            AgentLimits {
                input_tokens: 1_200,
                ..AgentLimits::default()
            }
        );
    }

    #[test]
    fn agent_limits_scale_with_window_and_stay_bounded() {
        let auto_8k = openai_config("http://localhost:11434/v1", 0).agent_limits();
        let explicit_8k = openai_config("http://localhost:11434/v1", 8_192).agent_limits();
        assert_eq!(auto_8k, explicit_8k);
        assert_eq!(
            auto_8k,
            AgentLimits {
                input_tokens: 4_800,
                output_tokens: 1_800,
                max_steps: 64,
                continuations: 12,
            }
        );

        let four_k = openai_config("http://localhost:11434/v1", 4_000).agent_limits();
        assert!((800..=1_000).contains(&four_k.output_tokens));
        assert!(four_k.input_tokens + four_k.output_tokens < 4_000);
        let four_k_window = openai_config("https://api.example.com/v1", 4_096).agent_limits();
        assert_eq!(four_k_window.output_tokens, 900);
        assert_eq!(four_k_window.input_tokens, 2_400);

        for tokens in [
            1_u32,
            100,
            4_000,
            8_000,
            16_000,
            128_000,
            2_000_000,
            u32::MAX - 1,
        ] {
            let limits = openai_config("https://api.example.com/v1", tokens).agent_limits();
            let window = (tokens as usize).clamp(4_000, 1_048_576);
            assert!(
                limits.input_tokens + limits.output_tokens <= window,
                "{tokens}"
            );
            assert!(
                limits.input_tokens + limits.output_tokens <= window - (window / 6).max(256),
                "{tokens}"
            );
            assert!((1..=512).contains(&limits.max_steps), "{tokens}");
            assert!((1..=32).contains(&limits.continuations), "{tokens}");
        }

        let disabled = openai_config("https://api.example.com/v1", u32::MAX).agent_limits();
        assert_eq!(
            disabled,
            AgentLimits {
                input_tokens: 4_800,
                output_tokens: 1_800,
                max_steps: 64,
                continuations: 12,
            }
        );
    }

    #[test]
    fn agent_limits_allow_overrides_and_clamp_invalid_values() {
        let mut config = openai_config("http://localhost:11434/v1", 0);
        config.limits = AgentLimits {
            input_tokens: 1_200,
            output_tokens: 600,
            max_steps: 20,
            continuations: 5,
        };
        assert_eq!(config.agent_limits(), config.limits);

        let mut four_k = openai_config("https://api.example.com/v1", 4_000);
        four_k.limits.output_tokens = 1_200;
        let limits = four_k.agent_limits();
        assert_eq!(limits.output_tokens, 1_200);
        assert!(limits.input_tokens + limits.output_tokens <= 4_000 - 4_000 / 6);

        config.limits = AgentLimits {
            input_tokens: usize::MAX,
            output_tokens: usize::MAX,
            max_steps: usize::MAX,
            continuations: usize::MAX,
        };
        let clamped = config.agent_limits();
        assert!(clamped.input_tokens >= 1);
        assert!(clamped.output_tokens >= 1);
        assert!(clamped.input_tokens + clamped.output_tokens <= 8_192 - (8_192 / 6));
        assert_eq!(clamped.max_steps, 512);
        assert_eq!(clamped.continuations, 32);

        config.limits = AgentLimits {
            input_tokens: usize::MAX,
            ..AgentLimits::default()
        };
        let input_heavy = config.agent_limits();
        assert!(input_heavy.output_tokens >= 450);
        assert!(input_heavy.input_tokens + input_heavy.output_tokens <= 8_192 - (8_192 / 6));

        config.limits = AgentLimits {
            output_tokens: usize::MAX,
            ..AgentLimits::default()
        };
        let output_heavy = config.agent_limits();
        assert!(output_heavy.input_tokens >= 1_200);
        assert!(output_heavy.input_tokens + output_heavy.output_tokens <= 8_192 - (8_192 / 6));

        config.limits.max_steps = 1;
        config.limits.continuations = 1;
        let minimum = config.agent_limits();
        assert_eq!(minimum.max_steps, 1);
        assert_eq!(minimum.continuations, 1);
    }

    #[test]
    fn limits_require_new_session_and_survive_region_changes() {
        let local = openai_config("http://localhost:11434/v1", 0);
        let mut changed = local.clone();
        changed.limits.input_tokens = 1_000;
        assert!(!local.session_compatible_with(&changed));
        assert!(local.session_compatible_with(&local.clone()));

        let mut kimi = ProviderConfig::new(ProviderKind::KimiCode);
        kimi.limits.max_steps = 12;
        let regional = kimi.clone().with_region(Region::Overseas);
        assert_eq!(regional.limits, kimi.limits);
        assert_eq!(regional.limits.max_steps, 12);
    }

    #[test]
    fn effective_context_window_only_applies_to_openai_compatible() {
        let mut kimi = ProviderConfig::new(ProviderKind::KimiCode);
        kimi.base_url = "http://localhost:11434/v1".into();
        kimi.context_window_tokens = 8_000;
        assert_eq!(kimi.effective_context_window(), None);

        let mut deepseek = ProviderConfig::new(ProviderKind::DeepSeek);
        deepseek.base_url = "http://127.0.0.1:8000/v1".into();
        deepseek.context_window_tokens = 0;
        assert_eq!(deepseek.effective_context_window(), None);

        let router = ProviderConfig {
            base_url: "http://localhost:8000/v1".into(),
            ..ProviderConfig::new(ProviderKind::RouterAi)
        };
        assert_eq!(router.effective_context_window(), None);
    }

    #[test]
    fn context_window_change_requires_new_session_and_region_keeps_value() {
        let local = openai_config("http://localhost:11434/v1", 0);
        let mut changed = local.clone();
        changed.context_window_tokens = 16_000;
        assert!(!local.session_compatible_with(&changed));
        assert!(local.session_compatible_with(&local.clone()));

        let mut kimi = ProviderConfig::new(ProviderKind::KimiCode);
        kimi.context_window_tokens = 32_000;
        let regional = kimi.clone().with_region(Region::Overseas);
        assert_eq!(regional.context_window_tokens, 32_000);
        assert_eq!(regional.base_url, "https://api.kimi.ai/coding/v1");
    }
}
