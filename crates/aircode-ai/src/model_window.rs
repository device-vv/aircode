use std::time::Duration;

use futures_util::StreamExt;
use reqwest::Url;
use serde_json::Value;

const MIN_WINDOW: usize = 1024;
const MAX_WINDOW: usize = 1_048_576;
const MAX_BODY_BYTES: usize = 1024 * 1024;
const MAX_METADATA_DEPTH: u8 = 6;
const DISCOVERY_TIMEOUT: Duration = Duration::from_secs(2);

pub(crate) async fn discover(
    config: &crate::ProviderConfig,
    key: &crate::ApiKey,
    cancel: &tokio_util::sync::CancellationToken,
) -> Option<usize> {
    if cancel.is_cancelled() || config.model.trim().is_empty() {
        return None;
    }
    let url = models_url(config)?;
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(DISCOVERY_TIMEOUT)
        .build()
        .ok()?;
    let body = tokio::select! {
        biased;
        _ = cancel.cancelled() => return None,
        result = tokio::time::timeout(DISCOVERY_TIMEOUT, fetch(&client, &url, key)) => result.ok()??,
    };
    let response: Value = serde_json::from_slice(&body).ok()?;
    window_for_model(&response, &config.model)
}

async fn fetch(client: &reqwest::Client, url: &Url, key: &crate::ApiKey) -> Option<Vec<u8>> {
    let response = client
        .get(url.clone())
        .bearer_auth(key.expose())
        .header(reqwest::header::ACCEPT, "application/json")
        .send()
        .await
        .ok()?;
    if !response.status().is_success() || !same_origin(url, response.url()) {
        return None;
    }
    if response
        .content_length()
        .is_some_and(|n| n > MAX_BODY_BYTES as u64)
    {
        return None;
    }
    let mut stream = response.bytes_stream();
    let mut body = Vec::new();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.ok()?;
        if body.len().saturating_add(chunk.len()) > MAX_BODY_BYTES {
            return None;
        }
        body.extend_from_slice(&chunk);
    }
    Some(body)
}

fn models_url(config: &crate::ProviderConfig) -> Option<Url> {
    models_url_from_endpoint(config.endpoint().trim())
}
fn models_url_from_endpoint(endpoint: &str) -> Option<Url> {
    let authority = endpoint
        .split_once("://")
        .and_then(|(_, rest)| rest.split('/').next());
    if authority.is_some_and(|authority| authority.contains('@')) {
        return None;
    }
    let mut url = Url::parse(endpoint).ok()?;
    let safe = matches!(url.scheme(), "http" | "https")
        && url.username().is_empty()
        && url.password().is_none()
        && url.query().is_none()
        && url.fragment().is_none()
        && url.host_str().is_some();
    if !safe {
        return None;
    }
    let original = url.clone();
    let segments: Vec<&str> = url.path_segments()?.collect();
    if !segments.ends_with(&["chat", "completions"]) {
        return None;
    }
    url.path_segments_mut().ok()?.pop().pop().push("models");
    (same_origin(&original, &url)
        && url.username().is_empty()
        && url.password().is_none()
        && url.query().is_none()
        && url.fragment().is_none())
    .then_some(url)
}
fn same_origin(a: &Url, b: &Url) -> bool {
    a.scheme().eq_ignore_ascii_case(b.scheme())
        && a.host_str()
            .zip(b.host_str())
            .is_some_and(|(a, b)| a.eq_ignore_ascii_case(b))
        && a.port_or_known_default() == b.port_or_known_default()
}

fn model_entries(value: &Value) -> Vec<&Value> {
    if let Some(items) = value.as_array() {
        return items.iter().collect();
    }
    let items = value.as_object().and_then(|map| {
        ["data", "models"]
            .iter()
            .find_map(|key| map.get(*key).and_then(Value::as_array))
    });
    items.map_or_else(Vec::new, |items| items.iter().collect())
}
fn model_entry_id(entry: &Value) -> Option<&str> {
    let map = entry.as_object()?;
    ["id", "name", "model"].iter().find_map(|key| {
        map.get(*key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|id| !id.is_empty())
    })
}

fn window_for_model(value: &Value, model: &str) -> Option<usize> {
    let model = model.trim();
    if model.is_empty() {
        return None;
    }
    let entries = model_entries(value);
    let mut exact = entries
        .iter()
        .copied()
        .filter(|entry| model_entry_id(entry) == Some(model));
    if let Some(entry) = exact.next() {
        if exact.next().is_some() {
            return None;
        }
        return context_window(entry);
    }
    let mut folded = entries
        .iter()
        .copied()
        .filter(|entry| model_entry_id(entry).is_some_and(|id| id.eq_ignore_ascii_case(model)));
    let entry = folded.next()?;
    if folded.next().is_some() {
        return None;
    }
    context_window(entry)
}

fn context_window(entry: &Value) -> Option<usize> {
    let mut limits = Vec::new();
    collect_limits(entry, 0, &mut limits);
    limits.into_iter().min().and_then(validate_window)
}

fn collect_limits(value: &Value, depth: u8, limits: &mut Vec<u64>) {
    if depth > MAX_METADATA_DEPTH {
        return;
    }
    let Value::Object(map) = value else {
        return;
    };
    for (key, val) in map {
        if is_context_key(key) {
            limits.extend(positive_number(val));
        }
        if val.is_object() {
            collect_limits(val, depth + 1, limits);
        }
    }
}

fn is_context_key(key: &str) -> bool {
    let normalized = key.to_ascii_lowercase().replace(['_', '-'], "");
    matches!(
        normalized.as_str(),
        "contextlength"
            | "contextwindow"
            | "contextsize"
            | "maxcontextlength"
            | "maxmodellen"
            | "maxpositionembeddings"
            | "nctx"
            | "loadedcontextlength"
            | "contextwindowtokens"
            | "contextlengthtokens"
            | "maxcontextwindow"
            | "maxcontexttokens"
    )
}

fn positive_number(value: &Value) -> Option<u64> {
    let number = match value {
        Value::Number(number) => number.as_u64().or_else(|| {
            let float = number.as_f64()?;
            (float.is_finite() && float > 0.0 && float.fract() == 0.0 && float < u64::MAX as f64)
                .then_some(float as u64)
        })?,
        Value::String(text) => text.trim().parse::<u64>().ok()?,
        _ => return None,
    };
    (number > 0).then_some(number)
}

fn validate_window(raw: u64) -> Option<usize> {
    if !(MIN_WINDOW as u64..=MAX_WINDOW as u64).contains(&raw) {
        return None;
    }
    Some(raw as usize)
}

#[derive(Clone, Copy)]
enum Token<'a> {
    Word(&'a str),
    Number(u64),
    Join,
    Break,
}

fn tokenize(text: &str) -> Vec<Token<'_>> {
    let mut tokens = Vec::new();
    let (bytes, mut index) = (text.as_bytes(), 0);
    while index < bytes.len() {
        let byte = bytes[index];
        if byte.is_ascii_digit() {
            let mut value = 0_u64;
            while index < bytes.len() {
                let current = bytes[index];
                if current.is_ascii_digit() {
                    value = value
                        .saturating_mul(10)
                        .saturating_add(u64::from(current - b'0'));
                    index += 1;
                } else if matches!(current, b',' | b'_')
                    && bytes.get(index + 1).is_some_and(u8::is_ascii_digit)
                {
                    index += 1;
                } else {
                    break;
                }
            }
            tokens.push(Token::Number(value));
        } else if byte.is_ascii_alphabetic() {
            let mut part = index;
            index += 1;
            while index < bytes.len() && bytes[index].is_ascii_alphabetic() {
                if bytes[index - 1].is_ascii_lowercase() && bytes[index].is_ascii_uppercase() {
                    tokens.push(Token::Word(&text[part..index]));
                    part = index;
                }
                index += 1;
            }
            tokens.push(Token::Word(&text[part..index]));
        } else {
            if matches!(byte, b':' | b'=' | b'(' | b'[' | b'{') {
                tokens.push(Token::Join);
            } else if matches!(byte, b'.' | b';' | b'!' | b'?') {
                tokens.push(Token::Break);
            }
            index += 1;
        }
    }
    tokens
}
fn label_len(tokens: &[Token<'_>], index: usize) -> Option<usize> {
    let at = |offset: usize, expected: &str| {
        matches!(tokens.get(index + offset),
        Some(Token::Word(word)) if word.eq_ignore_ascii_case(expected))
    };
    for (prefix, len) in [
        (&["max", "context", "length"][..], 3),
        (&["loaded", "context", "length"][..], 3),
        (&["max", "position", "embeddings"][..], 3),
        (&["context", "length"][..], 2),
        (&["context", "window"][..], 2),
        (&["context", "size"][..], 2),
        (&["context", "limit"][..], 2),
        (&["n", "ctx"][..], 2),
    ] {
        if prefix.iter().enumerate().all(|(i, word)| at(i, word)) {
            return Some(len);
        }
    }
    (at(0, "max") && at(1, "model") && (at(2, "len") || at(2, "length"))).then_some(3)
}
fn is_connector_word(word: &str) -> bool {
    [
        "a",
        "about",
        "an",
        "approximately",
        "are",
        "at",
        "equal",
        "equals",
        "for",
        "has",
        "have",
        "is",
        "its",
        "limit",
        "limited",
        "max",
        "maximum",
        "model",
        "models",
        "of",
        "only",
        "s",
        "set",
        "size",
        "supports",
        "that",
        "the",
        "this",
        "to",
        "up",
        "value",
        "was",
        "were",
    ]
    .iter()
    .any(|connector| word.eq_ignore_ascii_case(connector))
}
pub(crate) fn overflow_window(message: &str) -> Option<usize> {
    let tokens = tokenize(message);
    let mut found = Vec::new();
    for (index, _) in tokens.iter().enumerate() {
        let Some(label) = label_len(&tokens, index) else {
            continue;
        };
        let end = (index + label + 8).min(tokens.len());
        for token in &tokens[index + label..end] {
            match token {
                Token::Join => {}
                Token::Word(word) if is_connector_word(word) => {}
                Token::Number(value) if *value > 0 => {
                    found.push(*value);
                    break;
                }
                _ => break,
            }
        }
    }
    found.into_iter().min().and_then(validate_window)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn model_window(model: Value, name: &str) -> Option<usize> {
        window_for_model(&json!({"data": [model]}), name)
    }

    #[test]
    fn models_url_preserves_path_and_rejects_unsafe_shapes() {
        for (endpoint, expected) in [
            (
                "https://api.example.com/v1/chat/completions",
                "https://api.example.com/v1/models",
            ),
            (
                "https://api.example.com/proxy/v2/chat/completions",
                "https://api.example.com/proxy/v2/models",
            ),
            (
                "https://api.example.com/a%20b/chat/completions",
                "https://api.example.com/a%20b/models",
            ),
            (
                "http://127.0.0.1:8080/chat/completions",
                "http://127.0.0.1:8080/models",
            ),
        ] {
            assert_eq!(
                models_url_from_endpoint(endpoint).unwrap().as_str(),
                expected
            );
        }
        for endpoint in [
            "https://api.example.com/v1/chat/completions?key=1",
            "https://api.example.com/v1/chat/completions#frag",
            "https://user:pass@api.example.com/v1/chat/completions",
            "https://user@api.example.com/v1/chat/completions",
            "https://api.example.com/v1/responses",
            "https://api.example.com/v1/chat/completions/",
            "ftp://api.example.com/v1/chat/completions",
            "not a url",
        ] {
            assert!(models_url_from_endpoint(endpoint).is_none(), "{endpoint}");
        }
    }

    #[test]
    fn finds_exact_and_unambiguous_case_insensitive_models() {
        let response = json!({"data": [{
            "id": "Qwen/Qwen3-32B",
            "context_length": 32768, "max_model_len": 65536, "loaded_context_length": 8192,
            "meta": {"n_ctx": 16384, "n_ctx_train": 131072},
            "config": {"max_position_embeddings": 32768},
            "top_provider": {"context_length": 4096, "max_completion_tokens": 2048},
            "max_tokens": 1024
        }]});
        assert_eq!(window_for_model(&response, "Qwen/Qwen3-32B"), Some(4096));
        assert_eq!(window_for_model(&response, "qwen/qwen3-32b"), Some(4096));
        assert_eq!(window_for_model(&response, "qwen/qwen3-33b"), None);
        let ambiguous = json!({"models": [
            {"model": "Model-X", "context_window": 8192},
            {"id": "model-x", "context_window": 4096}
        ]});
        assert_eq!(window_for_model(&ambiguous, "Model-X"), Some(8192));
        assert_eq!(window_for_model(&ambiguous, "MODEL-X"), None);
    }

    #[test]
    fn validates_bounds_and_ignores_output_limits() {
        for value in [0_usize, 1023, 1_048_577] {
            assert_eq!(
                model_window(json!({"id": "m", "context_length": value}), "m"),
                None
            );
        }
        for value in [1024_usize, 1_048_576] {
            assert_eq!(
                model_window(json!({"id": "m", "context_length": value}), "m"),
                Some(value)
            );
        }
        let outputs = json!({"id": "m", "max_tokens": 4096,
            "top_provider": {"max_completion_tokens": 2048}});
        assert_eq!(model_window(outputs, "m"), None);
    }

    #[test]
    fn parses_overflow_windows_without_requested_tokens() {
        assert_eq!(
            overflow_window(
                "This model's maximum context length is 8192 tokens. However, you requested 10700 tokens"
            ),
            Some(8192)
        );
        assert_eq!(overflow_window("n_ctx = 4096"), Some(4096));
        assert_eq!(
            overflow_window("request exceeds context length of 32768 tokens"),
            Some(32768)
        );
        assert_eq!(
            overflow_window("prompt exceeds the context window of 128000 tokens"),
            Some(128000)
        );
        assert_eq!(overflow_window("{\"max_model_len\": 16384}"), Some(16384));
        assert_eq!(
            overflow_window("request exceeds the available context size (4096 tokens)"),
            Some(4096)
        );
        assert_eq!(
            overflow_window("You requested 10700 tokens (max_tokens=10700)"),
            None
        );
        assert_eq!(
            overflow_window("context window exceeded by 10700 requested tokens"),
            None
        );
        assert_eq!(overflow_window("context length of 512 tokens"), None);
        assert_eq!(
            overflow_window("maximum context length is 2097152 tokens"),
            None
        );
    }
}
