use crate::{HistoryError, ProjectId};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::Path;

pub(crate) const CHECKPOINT_SCHEMA_VERSION: u32 = 1;
pub(crate) const MAX_CHECKPOINT_BYTES: usize = 1024 * 1024;
const REDACTED_LINE: &str = "[REDACTED]";

/// Durable, project-scoped task progress captured independently of chat history.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct TaskCheckpoint {
    pub task_id: String,
    #[serde(default)]
    pub provider_hash: String,
    pub goal: String,
    pub plan: String,
    pub memory: String,
    pub next_step: String,
    pub stages: Vec<String>,
    pub files: Vec<String>,
    pub checks: Vec<String>,
    pub completed_ids: Vec<String>,
    pub pending: Option<String>,
    pub steps: usize,
    pub paused: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CheckpointEnvelope {
    schema_version: u32,
    project: ProjectId,
    checksum: String,
    payload: TaskCheckpoint,
}

pub(crate) fn encode_checkpoint(
    project: &ProjectId,
    checkpoint: &TaskCheckpoint,
) -> Result<Vec<u8>, HistoryError> {
    let payload = redact_checkpoint(checkpoint);
    let payload_bytes = serde_json::to_vec(&payload).map_err(HistoryError::Serialization)?;
    let envelope = CheckpointEnvelope {
        schema_version: CHECKPOINT_SCHEMA_VERSION,
        project: project.clone(),
        checksum: sha256_hex(&payload_bytes),
        payload,
    };
    let bytes = serde_json::to_vec(&envelope).map_err(HistoryError::Serialization)?;
    if bytes.len() > MAX_CHECKPOINT_BYTES {
        return Err(HistoryError::LimitExceeded {
            resource: "serialized task checkpoint",
            actual: bytes.len(),
            limit: MAX_CHECKPOINT_BYTES,
        });
    }
    Ok(bytes)
}

pub(crate) fn decode_checkpoint(
    project: &ProjectId,
    bytes: &[u8],
    path: &Path,
) -> Result<TaskCheckpoint, HistoryError> {
    if bytes.len() > MAX_CHECKPOINT_BYTES {
        return Err(HistoryError::LimitExceeded {
            resource: "serialized task checkpoint",
            actual: bytes.len(),
            limit: MAX_CHECKPOINT_BYTES,
        });
    }
    let envelope: CheckpointEnvelope =
        serde_json::from_slice(bytes).map_err(|error| HistoryError::CorruptRecord {
            path: path.to_path_buf(),
            reason: error.to_string(),
        })?;
    if envelope.schema_version != CHECKPOINT_SCHEMA_VERSION {
        return Err(HistoryError::UnsupportedSchemaVersion {
            found: envelope.schema_version,
        });
    }
    if let Err(error) = envelope.project.validate() {
        return Err(HistoryError::CorruptRecord {
            path: path.to_path_buf(),
            reason: format!("invalid checkpoint project identity: {error}"),
        });
    }
    if envelope.project != *project {
        return Err(HistoryError::CorruptRecord {
            path: path.to_path_buf(),
            reason: "checkpoint project identity does not match its SHA-256 filename".into(),
        });
    }

    let payload_bytes =
        serde_json::to_vec(&envelope.payload).map_err(|error| HistoryError::CorruptRecord {
            path: path.to_path_buf(),
            reason: format!("could not serialize checkpoint payload for validation: {error}"),
        })?;
    let actual_checksum = sha256_hex(&payload_bytes);
    if !checksums_match(&envelope.checksum, &actual_checksum) {
        return Err(HistoryError::CorruptRecord {
            path: path.to_path_buf(),
            reason: "checkpoint payload SHA-256 checksum does not match".into(),
        });
    }

    Ok(envelope.payload)
}

fn redact_checkpoint(task: &TaskCheckpoint) -> TaskCheckpoint {
    TaskCheckpoint {
        task_id: redact_task_text(&task.task_id),
        provider_hash: redact_task_text(&task.provider_hash),
        goal: redact_task_text(&task.goal),
        plan: redact_task_text(&task.plan),
        memory: redact_task_text(&task.memory),
        next_step: redact_task_text(&task.next_step),
        stages: task
            .stages
            .iter()
            .map(|value| redact_task_text(value))
            .collect(),
        files: task
            .files
            .iter()
            .map(|value| redact_task_text(value))
            .collect(),
        checks: task
            .checks
            .iter()
            .map(|value| redact_task_text(value))
            .collect(),
        completed_ids: task
            .completed_ids
            .iter()
            .map(|value| redact_task_text(value))
            .collect(),
        pending: task.pending.as_deref().map(redact_task_text),
        steps: task.steps,
        paused: task.paused,
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut output = String::with_capacity(digest.len() * 2);
    for byte in digest {
        output.push(HEX[(byte >> 4) as usize] as char);
        output.push(HEX[(byte & 0x0f) as usize] as char);
    }
    output
}

fn checksums_match(expected: &str, actual: &str) -> bool {
    if expected.len() != 64
        || actual.len() != 64
        || !expected.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return false;
    }
    let mut difference = 0u8;
    for (expected_byte, actual_byte) in expected.bytes().zip(actual.bytes()) {
        difference |= expected_byte.to_ascii_lowercase() ^ actual_byte.to_ascii_lowercase();
    }
    difference == 0
}

/// Scrubs best-effort secret material from checkpoint free text.
///
/// Matching is line-oriented and case-insensitive for credential markers.
/// Paths and ordinary prose that merely mention words such as "password" or
/// "token" are preserved.
pub fn redact_task_text(input: &str) -> String {
    if input.is_empty() {
        return String::new();
    }

    let mut output = String::with_capacity(input.len());
    let mut in_private_key_block = false;

    for piece in input.split_inclusive('\n') {
        let (line, ending) = split_line_ending(piece);
        if in_private_key_block {
            output.push_str(REDACTED_LINE);
            output.push_str(ending);
            if is_private_key_end(line) {
                in_private_key_block = false;
            }
            continue;
        }

        if is_private_key_begin(line) {
            output.push_str(REDACTED_LINE);
            output.push_str(ending);
            if !is_private_key_end(line) {
                in_private_key_block = true;
            }
            continue;
        }

        if is_sensitive_line(line) {
            output.push_str(REDACTED_LINE);
        } else {
            output.push_str(line);
        }
        output.push_str(ending);
    }

    output
}

fn split_line_ending(piece: &str) -> (&str, &str) {
    if let Some(line) = piece.strip_suffix("\r\n") {
        (line, "\r\n")
    } else if let Some(line) = piece.strip_suffix('\n') {
        (line, "\n")
    } else {
        (piece, "")
    }
}

fn contains_ignore_ascii_case(haystack: &str, needle: &str) -> bool {
    let haystack = haystack.as_bytes();
    let needle = needle.as_bytes();
    !needle.is_empty()
        && haystack.len() >= needle.len()
        && haystack
            .windows(needle.len())
            .any(|window| window.eq_ignore_ascii_case(needle))
}

fn is_private_key_begin(line: &str) -> bool {
    contains_ignore_ascii_case(line, "-----BEGIN ")
        && contains_ignore_ascii_case(line, "PRIVATE KEY")
        && line.contains("-----")
}

fn is_private_key_end(line: &str) -> bool {
    contains_ignore_ascii_case(line, "-----END ")
        && contains_ignore_ascii_case(line, "PRIVATE KEY")
        && line.contains("-----")
}

fn is_sensitive_line(line: &str) -> bool {
    if line.trim().is_empty() {
        return false;
    }
    is_private_key_begin(line)
        || is_private_key_end(line)
        || contains_jwt(line)
        || contains_prefixed_api_key(line)
        || contains_bearer_credential(line)
        || contains_url_with_password(line)
        || contains_sensitive_assignment(line)
}

fn is_key_char(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-'
}

fn contains_prefixed_api_key(line: &str) -> bool {
    const PREFIXES: &[(&[u8], usize)] = &[
        (b"sk-", 6),
        (b"sk_live_", 8),
        (b"sk_test_", 8),
        (b"ghp_", 6),
        (b"github_pat_", 6),
        (b"gho_", 6),
        (b"ghu_", 6),
        (b"ghs_", 6),
        (b"ghr_", 6),
    ];

    let bytes = line.as_bytes();
    for (prefix, min_suffix) in PREFIXES {
        let prefix_len = prefix.len();
        if bytes.len() < prefix_len + *min_suffix {
            continue;
        }
        let mut index = 0;
        while index + prefix_len + *min_suffix <= bytes.len() {
            if bytes[index..index + prefix_len].eq_ignore_ascii_case(prefix) {
                let previous_ok = index == 0 || {
                    let previous = bytes[index - 1];
                    !is_key_char(previous) && previous != b'/' && previous != b'\\'
                };
                if previous_ok {
                    let mut suffix_len = 0;
                    let mut cursor = index + prefix_len;
                    while cursor < bytes.len() && is_key_char(bytes[cursor]) {
                        suffix_len += 1;
                        cursor += 1;
                    }
                    let followed_by_path_separator =
                        cursor < bytes.len() && (bytes[cursor] == b'/' || bytes[cursor] == b'\\');
                    let followed_by_file_extension =
                        if cursor < bytes.len() && bytes[cursor] == b'.' {
                            let extension_start = cursor + 1;
                            let mut extension_end = extension_start;
                            while extension_end < bytes.len()
                                && bytes[extension_end].is_ascii_alphanumeric()
                            {
                                extension_end += 1;
                            }
                            extension_end > extension_start
                                && line.get(extension_start..extension_end).is_some_and(
                                    |extension| is_file_extension(&extension.to_ascii_lowercase()),
                                )
                        } else {
                            false
                        };
                    if suffix_len >= *min_suffix
                        && !followed_by_path_separator
                        && !followed_by_file_extension
                    {
                        return true;
                    }
                }
            }
            index += 1;
        }
    }
    false
}

fn contains_jwt(line: &str) -> bool {
    let bytes = line.as_bytes();
    if bytes.len() < 15 {
        return false;
    }
    let mut index = 0;
    while index + 3 <= bytes.len() {
        if bytes[index].eq_ignore_ascii_case(&b'e')
            && bytes[index + 1].eq_ignore_ascii_case(&b'y')
            && bytes[index + 2].eq_ignore_ascii_case(&b'j')
            && (index == 0 || !is_jwt_char(bytes[index - 1]))
            && is_jwt_at(&bytes[index..])
        {
            return true;
        }
        index += 1;
    }
    false
}

fn is_jwt_at(slice: &[u8]) -> bool {
    if slice.len() < 15 {
        return false;
    }
    let header_len = consume_jwt_chars(slice, 0);
    if header_len < 6 {
        return false;
    }
    let mut cursor = header_len;
    if slice.get(cursor) != Some(&b'.') {
        return false;
    }
    cursor += 1;

    let payload_len = consume_jwt_chars(slice, cursor);
    if payload_len < 3 {
        return false;
    }
    cursor += payload_len;
    if slice.get(cursor) != Some(&b'.') {
        return false;
    }
    cursor += 1;

    consume_jwt_chars(slice, cursor) >= 3
}

fn consume_jwt_chars(bytes: &[u8], start: usize) -> usize {
    let mut cursor = start;
    while cursor < bytes.len() && is_jwt_char(bytes[cursor]) {
        cursor += 1;
    }
    cursor - start
}

fn is_jwt_char(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'=')
}

fn contains_bearer_credential(line: &str) -> bool {
    const MARKER: &[u8] = b"bearer";

    let bytes = line.as_bytes();
    if bytes.len() < MARKER.len() {
        return false;
    }
    let mut index = 0;
    while index + MARKER.len() <= bytes.len() {
        if bytes[index..index + MARKER.len()].eq_ignore_ascii_case(MARKER) {
            let previous_ok = index == 0 || !is_word_char(bytes[index - 1]);
            let after_marker = index + MARKER.len();
            let next_ok = after_marker >= bytes.len() || !is_word_char(bytes[after_marker]);
            if previous_ok && next_ok {
                let mut cursor = after_marker;
                while cursor < bytes.len() && (bytes[cursor] == b' ' || bytes[cursor] == b'\t') {
                    cursor += 1;
                }
                if cursor > after_marker {
                    if bytes
                        .get(cursor)
                        .is_some_and(|byte| *byte == b'"' || *byte == b'\'')
                    {
                        cursor += 1;
                    }
                    let token_start = cursor;
                    while cursor < bytes.len() && is_bearer_token_char(bytes[cursor]) {
                        cursor += 1;
                    }
                    if let Some(token) = line.get(token_start..cursor) {
                        if token.len() >= 4 && !is_bearer_placeholder(token) {
                            return true;
                        }
                    }
                }
            }
        }
        index += 1;
    }
    false
}

fn is_word_char(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-'
}

fn is_bearer_token_char(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~' | b'+' | b'=')
}

fn is_bearer_placeholder(token: &str) -> bool {
    matches!(
        token.to_ascii_lowercase().as_str(),
        "auth"
            | "authentication"
            | "authorization"
            | "token"
            | "tokens"
            | "scheme"
            | "header"
            | "headers"
            | "credentials"
            | "support"
            | "supported"
            | "supports"
            | "flow"
            | "middleware"
            | "handling"
            | "only"
            | "based"
            | "access"
            | "over"
            | "under"
            | "via"
            | "from"
            | "to"
            | "of"
            | "on"
            | "at"
            | "by"
            | "as"
            | "be"
            | "can"
            | "should"
            | "must"
            | "will"
            | "may"
            | "not"
            | "yes"
            | "per"
            | "into"
            | "type"
            | "format"
            | "prefix"
            | "parser"
            | "using"
            | "required"
            | "missing"
            | "invalid"
            | "and"
            | "or"
            | "is"
            | "for"
            | "in"
            | "with"
    )
}

fn contains_url_with_password(line: &str) -> bool {
    let bytes = line.as_bytes();
    let mut search_from = 0;
    while let Some(relative) = find_bytes(&bytes[search_from..], b"://") {
        let separator = search_from + relative;
        let mut scheme_start = separator;
        while scheme_start > 0 && is_scheme_char(bytes[scheme_start - 1]) {
            scheme_start -= 1;
        }
        let valid_scheme = scheme_start < separator
            && bytes[scheme_start].is_ascii_alphabetic()
            && bytes[scheme_start..separator]
                .iter()
                .all(|byte| is_scheme_char(*byte));
        if valid_scheme {
            let authority_start = separator + 3;
            let mut authority_end = authority_start;
            while authority_end < bytes.len() && !is_authority_delimiter(bytes[authority_end]) {
                authority_end += 1;
            }
            let authority = &bytes[authority_start..authority_end];
            if let Some(at) = authority.iter().rposition(|byte| *byte == b'@') {
                let userinfo = &authority[..at];
                if let Some(colon) = userinfo.iter().position(|byte| *byte == b':') {
                    let password = &userinfo[colon + 1..];
                    if !password.is_empty() && at + 1 < authority.len() {
                        return true;
                    }
                }
            }
        }
        search_from = separator + 3;
    }
    false
}

fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

fn is_scheme_char(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'.' | b'-')
}

fn is_authority_delimiter(byte: u8) -> bool {
    byte.is_ascii_whitespace()
        || matches!(
            byte,
            b'/' | b'?'
                | b'#'
                | b'"'
                | b'\''
                | b'`'
                | b'<'
                | b'>'
                | b')'
                | b']'
                | b'}'
                | b','
                | b';'
        )
}

fn contains_sensitive_assignment(line: &str) -> bool {
    let bytes = line.as_bytes();
    if bytes.len() < 3 {
        return false;
    }

    for index in 0..bytes.len() {
        let separator = bytes[index];
        if separator != b'=' && separator != b':' {
            continue;
        }
        if separator == b'=' {
            if index > 0 && matches!(bytes[index - 1], b'=' | b'!' | b'<' | b'>' | b':') {
                continue;
            }
            if index + 1 < bytes.len() && matches!(bytes[index + 1], b'=' | b'>') {
                continue;
            }
        } else {
            if index > 0 && bytes[index - 1] == b':' {
                continue;
            }
            if index + 1 < bytes.len() && bytes[index + 1] == b':' {
                continue;
            }
        }

        let mut value_start = index + 1;
        while value_start < bytes.len() && bytes[value_start].is_ascii_whitespace() {
            value_start += 1;
        }
        if value_start >= bytes.len() {
            continue;
        }

        let mut key_end = index;
        while key_end > 0 && bytes[key_end - 1].is_ascii_whitespace() {
            key_end -= 1;
        }
        if key_end == 0 {
            continue;
        }
        if let Some(raw_key) = extract_assignment_key(bytes, key_end) {
            if is_sensitive_assignment_key(raw_key) {
                return true;
            }
        }
    }
    false
}

fn extract_assignment_key(bytes: &[u8], end: usize) -> Option<&str> {
    if end == 0 {
        return None;
    }
    let last = bytes[end - 1];

    if matches!(last, b'"' | b'\'' | b'`') {
        let quote = last;
        let mut cursor = end - 1;
        while cursor > 0 {
            cursor -= 1;
            if bytes[cursor] == quote {
                let content = std::str::from_utf8(&bytes[cursor + 1..end - 1]).ok()?;
                if content.is_empty() {
                    return None;
                }
                return Some(content);
            }
        }
        return None;
    }

    if last == b']' {
        let mut cursor = end - 1;
        while cursor > 0 {
            cursor -= 1;
            if bytes[cursor] == b'[' {
                let mut content = &bytes[cursor + 1..end - 1];
                while !content.is_empty() && content[0].is_ascii_whitespace() {
                    content = &content[1..];
                }
                while !content.is_empty() && content[content.len() - 1].is_ascii_whitespace() {
                    content = &content[..content.len() - 1];
                }
                let content = std::str::from_utf8(content).ok()?;
                let content = content.trim_matches(|character| {
                    character == '"' || character == '\'' || character == '`'
                });
                if !content.is_empty() {
                    return Some(content);
                }
                return None;
            }
            if bytes[cursor].is_ascii_whitespace() || bytes[cursor] == b']' {
                return None;
            }
        }
        return None;
    }

    let mut start = end;
    while start > 0 && is_assignment_key_char(bytes[start - 1]) {
        start -= 1;
    }
    if start == end {
        return None;
    }
    std::str::from_utf8(&bytes[start..end]).ok()
}

fn is_assignment_key_char(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.' | b'/' | b'\\' | b'$' | b'@')
}

fn is_sensitive_assignment_key(raw_key: &str) -> bool {
    let raw_key = raw_key.trim();
    if raw_key.is_empty() || raw_key.len() > 128 || looks_like_path_key(raw_key) {
        return false;
    }

    let words = key_words(raw_key);
    if words.is_empty() {
        return false;
    }
    let last_word = words[words.len() - 1].as_str();
    if NON_SECRET_KEY_SUFFIXES.contains(&last_word) {
        return false;
    }

    for pair in words.windows(2) {
        if matches!(
            (pair[0].as_str(), pair[1].as_str()),
            ("api", "key")
                | ("access", "key")
                | ("private", "key")
                | ("secret", "key")
                | ("auth", "key")
                | ("signing", "key")
                | ("encryption", "key")
                | ("session", "key")
                | ("session", "id")
                | ("auth", "token")
                | ("access", "token")
                | ("refresh", "token")
                | ("id", "token")
                | ("set", "cookie")
                | ("client", "secret")
                | ("api", "secret")
                | ("app", "secret")
        ) {
            return true;
        }
    }

    let compact: String = raw_key
        .chars()
        .filter(|character| character.is_ascii_alphanumeric())
        .map(|character| character.to_ascii_lowercase())
        .collect();
    const COMPOUND_SENSITIVE: &[&str] = &[
        "apikey",
        "accesskey",
        "privatekey",
        "secretkey",
        "authkey",
        "sessionkey",
        "sessionid",
        "accesstoken",
        "refreshtoken",
        "authtoken",
        "idtoken",
        "clientsecret",
        "apisecret",
        "appsecret",
        "bearertoken",
        "githubtoken",
    ];
    if COMPOUND_SENSITIVE
        .iter()
        .any(|needle| compact.contains(*needle))
    {
        return true;
    }

    for word in &words {
        match word.as_str() {
            "password" | "passwd" | "passphrase" | "passcode" | "pwd" | "secret" | "credential"
            | "credentials" | "cookie" | "cookies" | "authorization" | "bearer" | "auth"
            | "token" | "session" => return true,
            "tokens"
                if words
                    .iter()
                    .take(words.len().saturating_sub(1))
                    .any(|earlier| {
                        matches!(
                            earlier.as_str(),
                            "api" | "access" | "auth" | "refresh" | "github" | "bearer" | "session"
                        )
                    }) =>
            {
                return true;
            }
            _ => {}
        }
    }

    compact.ends_with("password")
        || compact.ends_with("passwd")
        || compact.ends_with("passphrase")
        || compact.ends_with("passcode")
        || compact.ends_with("secret")
        || compact.ends_with("token")
}

fn key_words(raw_key: &str) -> Vec<String> {
    let characters: Vec<char> = raw_key.chars().collect();
    let mut words = Vec::new();
    let mut current = String::new();

    for (index, character) in characters.iter().copied().enumerate() {
        if !character.is_ascii_alphanumeric() {
            push_word(&mut words, &mut current);
            continue;
        }
        if character.is_ascii_uppercase() && !current.is_empty() {
            let previous = characters[index - 1];
            let next_is_lower = characters
                .get(index + 1)
                .is_some_and(|next| next.is_ascii_lowercase());
            if previous.is_ascii_lowercase()
                || previous.is_ascii_digit()
                || (previous.is_ascii_uppercase() && next_is_lower)
            {
                push_word(&mut words, &mut current);
            }
        }
        current.push(character.to_ascii_lowercase());
    }
    push_word(&mut words, &mut current);
    words
}

fn push_word(words: &mut Vec<String>, current: &mut String) {
    if !current.is_empty() {
        words.push(std::mem::take(current));
    }
}

fn looks_like_path_key(raw_key: &str) -> bool {
    if raw_key.contains('/') || raw_key.contains('\\') {
        return true;
    }
    let lower = raw_key.to_ascii_lowercase();
    if let Some((_, extension)) = lower.rsplit_once('.') {
        if is_file_extension(extension) {
            return true;
        }
    }
    false
}

fn is_file_extension(extension: &str) -> bool {
    matches!(
        extension,
        "rs" | "md"
            | "txt"
            | "json"
            | "jsonl"
            | "toml"
            | "yaml"
            | "yml"
            | "lock"
            | "pem"
            | "key"
            | "crt"
            | "cer"
            | "log"
            | "env"
            | "py"
            | "js"
            | "jsx"
            | "ts"
            | "tsx"
            | "go"
            | "java"
            | "rb"
            | "sh"
            | "bash"
            | "zsh"
            | "ps1"
            | "bat"
            | "cmd"
            | "cfg"
            | "ini"
            | "conf"
            | "html"
            | "htm"
            | "css"
            | "scss"
            | "sql"
            | "xml"
            | "csv"
            | "tsv"
            | "svg"
            | "png"
            | "jpg"
            | "jpeg"
            | "gif"
            | "pdf"
            | "zip"
            | "gz"
            | "tar"
            | "exe"
            | "dll"
    )
}

const NON_SECRET_KEY_SUFFIXES: &[&str] = &[
    "path",
    "paths",
    "file",
    "files",
    "dir",
    "directory",
    "folder",
    "name",
    "names",
    "field",
    "fields",
    "label",
    "labels",
    "hint",
    "hints",
    "help",
    "policy",
    "policies",
    "rule",
    "rules",
    "requirement",
    "requirements",
    "validator",
    "validation",
    "length",
    "len",
    "size",
    "count",
    "limit",
    "budget",
    "max",
    "min",
    "timeout",
    "ttl",
    "expiry",
    "expires",
    "expiration",
    "type",
    "kind",
    "mode",
    "format",
    "algorithm",
    "alg",
    "scheme",
    "header",
    "headers",
    "flow",
    "method",
    "mechanism",
    "strategy",
    "provider",
    "authentication",
    "required",
    "env",
    "var",
    "parameter",
    "param",
    "setting",
    "settings",
    "option",
    "options",
    "config",
    "configuration",
    "template",
    "placeholder",
    "prompt",
    "title",
    "description",
    "doc",
    "docs",
    "documentation",
    "example",
    "examples",
    "test",
    "tests",
    "testing",
    "mock",
    "mocks",
    "fixture",
    "fixtures",
    "helper",
    "helpers",
    "util",
    "utils",
    "url",
    "uri",
    "endpoint",
    "prefix",
    "suffix",
    "regex",
    "pattern",
    "command",
    "args",
    "argument",
    "arguments",
];
