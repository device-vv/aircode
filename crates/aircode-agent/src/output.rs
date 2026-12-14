use std::{
    fs::{self, File, OpenOptions},
    io::{self, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};

use serde_json::{Value, json};

pub(crate) const COMMAND_LOG_LIMIT: u64 = 16 * 1024 * 1024;
const SUMMARY_LIMIT: usize = 1700;
const SUMMARY_HEAD_KEEP: usize = 1024;
const SUMMARY_TAIL_KEEP: usize = 1024;
const LOG_TRUNCATION_MARKER: &[u8] =
    b"\n[command output log truncated at 16 MiB; remaining output was drained]\n";

#[derive(Clone, Debug)]
pub(crate) struct CommandLogConfig {
    pub(crate) directory: PathBuf,
    pub(crate) id: String,
}

pub(crate) fn valid_log_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
}

pub(crate) struct LogSink {
    file: File,
    written: u64,
    overflowed: bool,
}

impl LogSink {
    pub(crate) fn write(&mut self, bytes: &[u8]) -> Result<(), &'static str> {
        if self.overflowed {
            return Ok(());
        }
        let projected = self.written.saturating_add(bytes.len() as u64);
        if projected <= COMMAND_LOG_LIMIT {
            self.file
                .write_all(bytes)
                .map_err(|_| "writing command output log failed")?;
            self.written = projected;
            return Ok(());
        }
        let raw_limit = COMMAND_LOG_LIMIT - LOG_TRUNCATION_MARKER.len() as u64;
        if self.written > raw_limit {
            self.file
                .set_len(raw_limit)
                .map_err(|_| "writing command output log failed")?;
            self.file
                .seek(SeekFrom::Start(raw_limit))
                .map_err(|_| "writing command output log failed")?;
            self.written = raw_limit;
        }
        let keep = (raw_limit - self.written).min(bytes.len() as u64) as usize;
        if keep > 0 {
            self.file
                .write_all(&bytes[..keep])
                .map_err(|_| "writing command output log failed")?;
            self.written += keep as u64;
        }
        self.file
            .write_all(LOG_TRUNCATION_MARKER)
            .map_err(|_| "writing command output log failed")?;
        self.written += LOG_TRUNCATION_MARKER.len() as u64;
        self.overflowed = true;
        Ok(())
    }
}

pub(crate) fn open_log_sink(config: &CommandLogConfig, stream: &str) -> Result<LogSink, String> {
    if !valid_log_id(&config.id) {
        return Err("invalid command log id".into());
    }
    let directory = prepare_log_directory(&config.directory)?;
    let path = directory.join(format!("{}.{}.log", config.id, stream));
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let file = options.open(&path).map_err(|error| match error.kind() {
        io::ErrorKind::AlreadyExists => "command log file already exists".to_string(),
        io::ErrorKind::PermissionDenied => "command log file is not writable".to_string(),
        _ => "could not create command log file".to_string(),
    })?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).is_err() {
            let _ = fs::remove_file(&path);
            return Err("could not secure command log file".to_string());
        }
    }
    let metadata = match fs::symlink_metadata(&path) {
        Ok(metadata) => metadata,
        Err(_) => {
            let _ = fs::remove_file(&path);
            return Err("could not verify command log file".to_string());
        }
    };
    if metadata.file_type().is_symlink() || !metadata.file_type().is_file() {
        let _ = fs::remove_file(&path);
        return Err("command log entry is not a regular file".to_string());
    }
    Ok(LogSink {
        file,
        written: 0,
        overflowed: false,
    })
}

fn prepare_log_directory(directory: &Path) -> Result<PathBuf, String> {
    if directory.as_os_str().is_empty() {
        return Err("invalid command log directory".into());
    }
    match fs::symlink_metadata(directory) {
        Ok(metadata) => {
            if metadata.file_type().is_symlink() {
                return Err("command log directory must not be a symbolic link".into());
            }
            if !metadata.file_type().is_dir() {
                return Err("command log path is not a directory".into());
            }
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            create_private_log_directory(directory)?;
        }
        Err(_) => return Err("command log directory is not accessible".into()),
    }
    let metadata = fs::symlink_metadata(directory)
        .map_err(|_| "command log directory is not accessible".to_string())?;
    if metadata.file_type().is_symlink() || !metadata.file_type().is_dir() {
        return Err("command log directory is not usable".into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(directory, fs::Permissions::from_mode(0o700))
            .map_err(|_| "could not secure command log directory".to_string())?;
    }
    let canonical = directory
        .canonicalize()
        .map_err(|_| "command log directory is not accessible".to_string())?;
    let canonical_metadata = fs::metadata(&canonical)
        .map_err(|_| "command log directory is not accessible".to_string())?;
    if !canonical_metadata.is_dir() {
        return Err("command log path is not a directory".into());
    }
    Ok(canonical)
}

#[cfg(unix)]
fn create_private_log_directory(directory: &Path) -> Result<(), String> {
    use std::os::unix::fs::DirBuilderExt;
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true).mode(0o700);
    builder
        .create(directory)
        .map_err(|_| "could not create command log directory".to_string())
}

#[cfg(not(unix))]
fn create_private_log_directory(directory: &Path) -> Result<(), String> {
    fs::create_dir_all(directory).map_err(|_| "could not create command log directory".to_string())
}

fn verified_log_directory(directory: &Path) -> Result<PathBuf, String> {
    let metadata = fs::symlink_metadata(directory)
        .map_err(|_| "Command log directory is not available".to_string())?;
    if metadata.file_type().is_symlink() {
        return Err("Command log directory must not be a symbolic link".into());
    }
    if !metadata.file_type().is_dir() {
        return Err("Command log path is not a directory".into());
    }
    let canonical = directory
        .canonicalize()
        .map_err(|_| "Command log directory is not available".to_string())?;
    let canonical_metadata = fs::metadata(&canonical)
        .map_err(|_| "Command log directory is not available".to_string())?;
    if !canonical_metadata.is_dir() {
        return Err("Command log path is not a directory".into());
    }
    Ok(canonical)
}

pub(crate) fn resolve_log_file(
    config: &CommandLogConfig,
    id: &str,
    stream: &str,
) -> Result<PathBuf, String> {
    if !valid_log_id(id) {
        return Err("Invalid command output id".into());
    }
    if stream != "stdout" && stream != "stderr" {
        return Err("stream must be \"stdout\" or \"stderr\"".into());
    }
    let base = verified_log_directory(&config.directory)?;
    let candidate = base.join(format!("{id}.{stream}.log"));
    let metadata = fs::symlink_metadata(&candidate).map_err(|error| match error.kind() {
        io::ErrorKind::NotFound => "Command output log not found".to_string(),
        _ => "Could not access command output log".to_string(),
    })?;
    if metadata.file_type().is_symlink() || !metadata.file_type().is_file() {
        return Err("Command output log is not a regular file".into());
    }
    let resolved = candidate
        .canonicalize()
        .map_err(|_| "Could not access command output log".to_string())?;
    if resolved.parent() != Some(base.as_path()) || !resolved.starts_with(&base) {
        return Err("Command output log is outside the log directory".into());
    }
    Ok(resolved)
}

#[derive(Default)]
pub(crate) struct StreamSummary {
    head: Vec<u8>,
    tail: Vec<u8>,
    pub(crate) total: u64,
}

enum StreamContent {
    Full(String),
    Parts { head: String, tail: String },
}

impl StreamSummary {
    pub(crate) fn push(&mut self, bytes: &[u8]) {
        self.total = self.total.saturating_add(bytes.len() as u64);
        let head_room = SUMMARY_HEAD_KEEP.saturating_sub(self.head.len());
        if head_room > 0 {
            let take = bytes.len().min(head_room);
            self.head.extend_from_slice(&bytes[..take]);
        }
        if bytes.len() >= SUMMARY_TAIL_KEEP {
            self.tail.clear();
            self.tail
                .extend_from_slice(&bytes[bytes.len() - SUMMARY_TAIL_KEEP..]);
        } else {
            let overflow = (self.tail.len() + bytes.len()).saturating_sub(SUMMARY_TAIL_KEEP);
            if overflow > 0 {
                self.tail.drain(..overflow);
            }
            self.tail.extend_from_slice(bytes);
        }
    }

    fn content(&self) -> StreamContent {
        if self.total <= SUMMARY_HEAD_KEEP as u64 {
            return StreamContent::Full(String::from_utf8_lossy(&self.head).into_owned());
        }
        if self.total <= (SUMMARY_HEAD_KEEP + SUMMARY_TAIL_KEEP) as u64 {
            let total = self.total as usize;
            let head_len = self.head.len();
            let tail_len = self.tail.len();
            let tail_start = total.saturating_sub(tail_len);
            let mut bytes = Vec::with_capacity(total);
            bytes.extend_from_slice(&self.head);
            if tail_start < head_len {
                bytes.extend_from_slice(&self.tail[head_len - tail_start..]);
            } else {
                bytes.extend_from_slice(&self.tail);
            }
            return StreamContent::Full(String::from_utf8_lossy(&bytes).into_owned());
        }
        StreamContent::Parts {
            head: String::from_utf8_lossy(&self.head).into_owned(),
            tail: String::from_utf8_lossy(&self.tail).into_owned(),
        }
    }
}

pub(crate) fn status_first_line(status: std::process::ExitStatus) -> String {
    let outcome = if status.success() {
        "succeeded"
    } else {
        "failed"
    };
    let exit = match status.code() {
        Some(code) => format!("exit status: {code}"),
        None => format!("exit status: none ({status})"),
    };
    format!("Command {outcome} ({exit}).")
}

pub(crate) fn build_command_summary(
    id: &str,
    first_line: &str,
    stdout: &StreamSummary,
    stderr: &StreamSummary,
    capture_errors: &[String],
) -> String {
    let mut out = String::new();
    out.push_str(take_prefix(first_line, SUMMARY_LIMIT));
    out.push_str("\nlog id: ");
    if valid_log_id(id) {
        out.push_str(id);
        out.push_str(" (use read_command_output)");
    } else {
        out.push_str("(invalid)");
    }
    if !capture_errors.is_empty() {
        let mut unique: Vec<&str> = Vec::new();
        for error in capture_errors {
            if !unique.contains(&error.as_str()) {
                unique.push(error.as_str());
            }
        }
        let joined = unique.join("; ");
        out.push_str("\ncommand output capture failed: ");
        out.push_str(take_prefix(&joined, 256));
    }
    if stdout.total > COMMAND_LOG_LIMIT {
        out.push_str("\nstdout log incomplete: capped at 16 MiB; remaining output was drained");
    }
    if stderr.total > COMMAND_LOG_LIMIT {
        out.push_str("\nstderr log incomplete: capped at 16 MiB; remaining output was drained");
    }
    if out.len() + 2 >= SUMMARY_LIMIT {
        return take_prefix(&out, SUMMARY_LIMIT).to_string();
    }
    let has_stdout = stdout.total > 0;
    let has_stderr = stderr.total > 0;
    if !has_stdout && !has_stderr {
        let empty = "\nstdout: (empty)\nstderr: (empty)";
        if out.len() + empty.len() <= SUMMARY_LIMIT {
            out.push_str(empty);
        }
        return out;
    }
    let empty_stdout = if has_stdout {
        0
    } else {
        "\nstdout: (empty)".len()
    };
    let empty_stderr = if has_stderr {
        0
    } else {
        "\nstderr: (empty)".len()
    };
    let content_budget = SUMMARY_LIMIT.saturating_sub(out.len() + 2 + empty_stdout + empty_stderr);
    let stdout_share = match (has_stdout, has_stderr) {
        (true, true) => (content_budget * 2) / 5,
        (true, false) => content_budget,
        _ => 0,
    };
    if has_stdout {
        let section = render_stream_section("stdout", stdout, stdout_share);
        if !section.is_empty() && out.len() + 1 + section.len() <= SUMMARY_LIMIT {
            out.push('\n');
            out.push_str(&section);
        }
    } else if out.len() + empty_stdout <= SUMMARY_LIMIT {
        out.push_str("\nstdout: (empty)");
    }
    if has_stderr {
        let available = SUMMARY_LIMIT.saturating_sub(out.len() + 1 + empty_stderr);
        let section = render_stream_section("stderr", stderr, available);
        if !section.is_empty() && out.len() + 1 + section.len() <= SUMMARY_LIMIT {
            out.push('\n');
            out.push_str(&section);
        }
    } else if out.len() + empty_stderr <= SUMMARY_LIMIT {
        out.push_str("\nstderr: (empty)");
    }
    if out.len() > SUMMARY_LIMIT {
        take_prefix(&out, SUMMARY_LIMIT).to_string()
    } else {
        out
    }
}

fn render_stream_section(name: &str, stream: &StreamSummary, budget: usize) -> String {
    if stream.total == 0 || budget == 0 {
        return String::new();
    }
    let incomplete = stream.total > COMMAND_LOG_LIMIT;
    let header = format!(
        "{name} ({} bytes{}):",
        stream.total,
        if incomplete { ", incomplete" } else { "" }
    );
    if budget <= header.len() + 1 {
        return take_prefix(&header, budget).to_string();
    }
    let body_budget = budget - header.len() - 1;
    let body = match stream.content() {
        StreamContent::Full(text) => shorten_head_tail(&text, body_budget),
        StreamContent::Parts { head, tail } => shorten_parts(&head, &tail, body_budget),
    };
    let mut section = header;
    if !body.is_empty() {
        section.push('\n');
        section.push_str(&body);
    }
    if section.len() > budget {
        take_prefix(&section, budget).to_string()
    } else {
        section
    }
}

fn shorten_head_tail(text: &str, budget: usize) -> String {
    if text.len() <= budget {
        return text.to_string();
    }
    const SEPARATOR: &str = "\n...\n";
    if budget <= SEPARATOR.len() + 4 {
        return take_prefix(text, budget).to_string();
    }
    let available = budget - SEPARATOR.len();
    let head_budget = available.div_ceil(2);
    let tail_budget = available - head_budget;
    let head = take_prefix(text, head_budget);
    let tail = take_suffix(text, tail_budget);
    format!("{head}{SEPARATOR}{tail}")
}

fn shorten_parts(head: &str, tail: &str, budget: usize) -> String {
    const SEPARATOR: &str = "\n...\n";
    if budget <= SEPARATOR.len() + 4 {
        return take_prefix(head, budget).to_string();
    }
    let available = budget - SEPARATOR.len();
    let head_budget = available.div_ceil(2);
    let tail_budget = available - head_budget;
    let head_part = take_prefix(head, head_budget);
    let tail_part = take_suffix(tail, tail_budget);
    format!("{head_part}{SEPARATOR}{tail_part}")
}

fn take_prefix(text: &str, max: usize) -> &str {
    if text.len() <= max {
        return text;
    }
    let mut end = max;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

fn take_suffix(text: &str, max: usize) -> &str {
    if text.len() <= max {
        return text;
    }
    let mut start = text.len() - max;
    while start < text.len() && !text.is_char_boundary(start) {
        start += 1;
    }
    &text[start..]
}

pub fn command_output_tool() -> Value {
    json!({
        "type": "function",
        "function": {
            "name": "read_command_output",
            "description": "Read a bounded page of a logged command output stream by opaque log id. Use offset_bytes from a partial page notice to continue.",
            "parameters": {
                "type": "object",
                "properties": {
                    "id": {"type": "string"},
                    "stream": {"type": "string", "enum": ["stdout", "stderr"]},
                    "offset_bytes": {"type": "integer", "minimum": 0}
                },
                "required": ["id", "stream"]
            }
        }
    })
}

pub fn clear_command_logs(directory: &Path) -> Result<(), String> {
    let metadata = match fs::symlink_metadata(directory) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(_) => return Err("Could not access command log directory".into()),
    };
    if metadata.file_type().is_symlink() {
        return Err("Refusing to clear a symbolic link log directory".into());
    }
    if !metadata.file_type().is_dir() {
        return Err("Command log path is not a directory".into());
    }
    let base = directory
        .canonicalize()
        .map_err(|_| "Could not access command log directory".to_string())?;
    let entries =
        fs::read_dir(&base).map_err(|_| "Could not read command log directory".to_string())?;
    let mut remove_failed = false;
    for entry in entries {
        let Ok(entry) = entry else {
            remove_failed = true;
            continue;
        };
        let file_type = match entry.file_type() {
            Ok(file_type) => file_type,
            Err(_) => {
                remove_failed = true;
                continue;
            }
        };
        if file_type.is_symlink() || !file_type.is_file() {
            continue;
        }
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if !controlled_log_file_name(name) {
            continue;
        }
        if fs::remove_file(entry.path()).is_err() {
            remove_failed = true;
        }
    }
    if remove_failed {
        Err("Could not remove all command log files".into())
    } else {
        Ok(())
    }
}

fn controlled_log_file_name(name: &str) -> bool {
    let Some(id) = name
        .strip_suffix(".stdout.log")
        .or_else(|| name.strip_suffix(".stderr.log"))
    else {
        return false;
    };
    valid_log_id(id)
}
