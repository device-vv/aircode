use std::{
    fs::{self, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Component, Path, PathBuf},
    process::Stdio,
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

use serde_json::{Value, json};
use similar::TextDiff;
use tokio::{
    io::AsyncReadExt,
    process::{Child, ChildStderr, ChildStdout, Command},
};

mod output;
mod project_checks;
pub use output::{clear_command_logs, command_output_tool};
pub use project_checks::is_project_check;

const DISCOVERY_LIMIT: usize = 500;
const SEARCH_MATCH_LIMIT: usize = 100;
const SEARCH_FILE_BYTES: u64 = 2 * 1024 * 1024;
// Leave space for the next offset inside the UI's 32,000-byte tool limit.
const READ_PAGE_BYTES: usize = 30_000;
const MIN_READ_PAGE_BYTES: usize = 256;
const DEFAULT_COMMAND_TIMEOUT: Duration = Duration::from_secs(120);
const MAX_COMMAND_TIMEOUT_SECS: u64 = 600;
const MAX_COMMAND_OUTPUT_BYTES: usize = 200_000;
const MAX_WRITE_BYTES: usize = 1_000_000;
const OUTPUT_DRAIN_GRACE: Duration = Duration::from_millis(500);
const CANCELLED_ACTION: &str = "Action cancelled by user";
static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PermissionMode {
    AskEvery,
    AskImportant,
    FullAccess,
}

impl PermissionMode {
    pub fn from_code(code: &str) -> Self {
        match code {
            "ask_every" => Self::AskEvery,
            "full_access" => Self::FullAccess,
            _ => Self::AskImportant,
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Self::AskEvery => "ask_every",
            Self::AskImportant => "ask_important",
            Self::FullAccess => "full_access",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::AskEvery => Self::AskImportant,
            Self::AskImportant => Self::FullAccess,
            Self::FullAccess => Self::AskEvery,
        }
    }

    pub fn requires_approval(self, action: &AgentAction) -> bool {
        match self {
            Self::AskEvery => true,
            Self::AskImportant => !action.is_read_only(),
            Self::FullAccess => false,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AgentAction {
    pub name: String,
    pub arguments: String,
}

impl AgentAction {
    pub fn is_read_only(&self) -> bool {
        matches!(
            self.name.as_str(),
            "list_files" | "read_file" | "search_text" | "read_command_output"
        )
    }
}

pub struct AgentExecutor {
    root: PathBuf,
    root_alias: PathBuf,
    read_page_bytes: usize,
    command_log: Option<output::CommandLogConfig>,
    project_checks: bool,
}

impl AgentExecutor {
    pub fn new(root: impl AsRef<Path>) -> Result<Self, String> {
        let root_alias = if root.as_ref().is_absolute() {
            root.as_ref().to_path_buf()
        } else {
            std::env::current_dir()
                .map_err(|error| error.to_string())?
                .join(root.as_ref())
        };
        let root = root
            .as_ref()
            .canonicalize()
            .map_err(|error| error.to_string())?;
        Ok(Self {
            root,
            root_alias,
            read_page_bytes: READ_PAGE_BYTES,
            command_log: None,
            project_checks: false,
        })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn with_read_page_bytes(mut self, bytes: usize) -> Self {
        self.read_page_bytes = bytes.clamp(MIN_READ_PAGE_BYTES, READ_PAGE_BYTES);
        self
    }

    pub fn with_command_log(mut self, directory: PathBuf, id: String) -> Self {
        self.command_log = Some(output::CommandLogConfig { directory, id });
        self
    }

    /// Opt in to direct, shell-free execution of exact allowlisted project
    /// validation commands.
    ///
    /// Only enable this for trusted projects: build scripts, test runners,
    /// macros, and plugins can execute arbitrary code. When enabled,
    /// `run_command` rejects commands that are not accepted by
    /// [`is_project_check`] instead of falling back to a shell.
    pub fn with_project_checks(mut self) -> Self {
        self.project_checks = true;
        self
    }

    pub async fn execute(&self, action: &AgentAction) -> Result<String, String> {
        self.execute_with_cancel(action, &tokio_util::sync::CancellationToken::new())
            .await
    }

    pub async fn execute_with_cancel(
        &self,
        action: &AgentAction,
        cancel: &tokio_util::sync::CancellationToken,
    ) -> Result<String, String> {
        if cancel.is_cancelled() {
            return Err(CANCELLED_ACTION.into());
        }
        match action.name.as_str() {
            "list_files" => {
                let path = self.resolve(&action_path(&action.arguments, "path", ".")?, false)?;
                self.list_files(&path)
            }
            "read_file" => {
                let path = self.resolve(&action_path(&action.arguments, "path", "")?, false)?;
                let arguments: Value =
                    serde_json::from_str(&action.arguments).map_err(|e| e.to_string())?;
                let offset = match arguments.get("offset_bytes") {
                    None => 0,
                    Some(value) => value
                        .as_u64()
                        .ok_or("offset_bytes must be a non-negative integer")?,
                };
                read_page(&path, offset, self.read_page_bytes).map_err(|error| error.to_string())
            }
            "search_text" => {
                let query = action_string(&action.arguments, "query")?;
                let base = self.resolve(&action_path(&action.arguments, "path", ".")?, false)?;
                self.search(&base, &query, cancel)
            }
            "write_file" => {
                let path = self.resolve(&action_path(&action.arguments, "path", "")?, true)?;
                let content = action_string(&action.arguments, "content")?;
                if content.len() > MAX_WRITE_BYTES {
                    return Err("write_file content exceeds 1 MB".into());
                }
                if cancel.is_cancelled() {
                    return Err(CANCELLED_ACTION.into());
                }
                if let Some(parent) = path.parent() {
                    fs::create_dir_all(parent).map_err(|error| error.to_string())?;
                }
                self.atomic_write(&path, content.as_bytes(), cancel)?;
                Ok(format!(
                    "Wrote {} bytes to {}",
                    content.len(),
                    self.relative(&path)
                ))
            }
            "edit_file" => {
                let edit = self.prepare_edit(&action.arguments)?;
                if cancel.is_cancelled() {
                    return Err(CANCELLED_ACTION.into());
                }
                self.atomic_write(&edit.path, edit.new_content.as_bytes(), cancel)?;
                Ok(format!(
                    "Edited {} ({} bytes)",
                    self.relative(&edit.path),
                    edit.new_content.len()
                ))
            }
            "create_directory" => {
                let path = self.resolve(&action_path(&action.arguments, "path", "")?, true)?;
                if cancel.is_cancelled() {
                    return Err(CANCELLED_ACTION.into());
                }
                fs::create_dir_all(&path).map_err(|error| error.to_string())?;
                Ok(format!("Created directory {}", self.relative(&path)))
            }
            "move_file" => {
                let from = self.resolve(&action_path(&action.arguments, "from", "")?, false)?;
                let to = self.resolve(&action_path(&action.arguments, "to", "")?, true)?;
                if cancel.is_cancelled() {
                    return Err(CANCELLED_ACTION.into());
                }
                fs::rename(&from, &to).map_err(|error| error.to_string())?;
                Ok(format!(
                    "Moved {} to {}",
                    self.relative(&from),
                    self.relative(&to)
                ))
            }
            "delete_file" => {
                let path = self.resolve(&action_path(&action.arguments, "path", "")?, false)?;
                if !path.is_file() {
                    return Err("Only files can be deleted".into());
                }
                if cancel.is_cancelled() {
                    return Err(CANCELLED_ACTION.into());
                }
                fs::remove_file(&path).map_err(|error| error.to_string())?;
                Ok(format!("Deleted {}", self.relative(&path)))
            }
            "run_command" => self.run_command(&action.arguments, cancel).await,
            "read_command_output" => self.read_command_output(&action.arguments),
            _ => Err(format!("Unknown tool: {}", action.name)),
        }
    }

    fn read_command_output(&self, arguments: &str) -> Result<String, String> {
        let Some(config) = self.command_log.as_ref() else {
            return Err("Command output logging is not enabled".into());
        };
        let arguments: Value =
            serde_json::from_str(arguments).map_err(|error| error.to_string())?;
        let id = arguments
            .get("id")
            .and_then(Value::as_str)
            .ok_or("Missing string argument: id")?;
        let stream = arguments
            .get("stream")
            .and_then(Value::as_str)
            .ok_or("Missing string argument: stream")?;
        let offset = match arguments.get("offset_bytes") {
            None => 0,
            Some(value) => value
                .as_u64()
                .ok_or("offset_bytes must be a non-negative integer")?,
        };
        let path = output::resolve_log_file(config, id, stream)?;
        read_page_for(&path, offset, self.read_page_bytes, "read_command_output")
            .map_err(|error| error.to_string())
    }

    pub fn diff(&self, path: &str, new_content: &str) -> Result<String, String> {
        let path = self.resolve(path, true)?;
        let old = fs::read_to_string(&path).unwrap_or_default();
        Ok(truncate(
            &TextDiff::from_lines(&old, &new_content.to_string())
                .unified_diff()
                .to_string(),
            50_000,
        ))
    }

    pub fn edit_diff(&self, arguments: &str) -> Result<String, String> {
        let edit = self.prepare_edit(arguments)?;
        Ok(truncate(
            &TextDiff::from_lines(&edit.old_content, &edit.new_content)
                .unified_diff()
                .to_string(),
            50_000,
        ))
    }

    fn prepare_edit(&self, arguments: &str) -> Result<EditPlan, String> {
        let path_argument = action_path(arguments, "path", "")?;
        let old_text = action_string(arguments, "old_text")?;
        let new_text = action_string(arguments, "new_text")?;
        if old_text.is_empty() {
            return Err("edit_file old_text cannot be empty".into());
        }
        if old_text.len() > MAX_WRITE_BYTES {
            return Err("edit_file old_text exceeds 1 MB".into());
        }
        if new_text.len() > MAX_WRITE_BYTES {
            return Err("edit_file new_text exceeds 1 MB".into());
        }
        let path = self.resolve(&path_argument, true)?;
        let metadata = match fs::symlink_metadata(&path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Err("edit_file target must be an existing file".into());
            }
            Err(error) => return Err(error.to_string()),
        };
        if metadata.file_type().is_symlink() {
            return Err("Access through symbolic links is not allowed".into());
        }
        if !metadata.file_type().is_file() {
            return Err("edit_file target must be a regular file".into());
        }
        if metadata.len() > MAX_WRITE_BYTES as u64 {
            return Err("edit_file input file exceeds 1 MB".into());
        }
        let old_content = fs::read_to_string(&path).map_err(|error| error.to_string())?;
        if old_content.len() > MAX_WRITE_BYTES {
            return Err("edit_file input file exceeds 1 MB".into());
        }
        let (start, end) = unique_match_range(&old_content, &old_text)?;
        let new_len = old_content.len() - old_text.len() + new_text.len();
        if new_len > MAX_WRITE_BYTES {
            return Err("edit_file result exceeds 1 MB".into());
        }
        let mut new_content = String::with_capacity(new_len);
        new_content.push_str(&old_content[..start]);
        new_content.push_str(&new_text);
        new_content.push_str(&old_content[end..]);
        Ok(EditPlan {
            path,
            old_content,
            new_content,
        })
    }

    // Path validation for file tools, not an OS sandbox. Commands still run
    // with the permissions of the user running AIRcode.
    fn resolve(&self, value: &str, create: bool) -> Result<PathBuf, String> {
        let requested = Path::new(value);
        if requested
            .components()
            .any(|component| matches!(component, Component::ParentDir))
        {
            return Err("Path traversal is not allowed".into());
        }
        let candidate = if requested.is_absolute() {
            requested.to_path_buf()
        } else {
            self.root.join(requested)
        };
        let candidate = match candidate.strip_prefix(&self.root_alias) {
            Ok(relative) => self.root.join(relative),
            Err(_) => candidate,
        };
        #[cfg(windows)]
        let candidate = {
            let normal_root = windows_shell_path(&self.root)?;
            let normal_path = windows_shell_path(&candidate)?;
            match normal_path.strip_prefix(&normal_root) {
                Ok(relative) => self.root.join(relative),
                Err(_) => candidate,
            }
        };
        self.ensure_inside(&candidate)?;
        self.check_protected_relative(&candidate)?;
        let resolved = if create {
            self.resolve_for_create(&candidate)?
        } else {
            let resolved = candidate
                .canonicalize()
                .map_err(|error| error.to_string())?;
            self.ensure_inside(&resolved)?;
            self.check_protected_relative(&resolved)?;
            resolved
        };
        self.ensure_inside(&resolved)?;
        self.check_protected_relative(&resolved)?;
        Ok(resolved)
    }

    fn resolve_for_create(&self, candidate: &Path) -> Result<PathBuf, String> {
        let relative = candidate
            .strip_prefix(&self.root)
            .map_err(|_| "Path is outside the project sandbox")?;
        let mut current = self.root.clone();
        for component in relative.components() {
            let Component::Normal(part) = component else {
                continue;
            };
            current.push(part);
            match fs::symlink_metadata(&current) {
                Ok(metadata) if metadata.file_type().is_symlink() => {
                    return Err("Access through symbolic links is not allowed".into());
                }
                Ok(_) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => break,
                Err(error) => return Err(error.to_string()),
            }
        }
        let mut existing = candidate.to_path_buf();
        let mut missing = Vec::new();
        loop {
            match fs::symlink_metadata(&existing) {
                Ok(metadata) => {
                    if metadata.file_type().is_symlink() {
                        return Err("Access through symbolic links is not allowed".into());
                    }
                    if !missing.is_empty() && !metadata.is_dir() {
                        return Err("A path component is not a directory".into());
                    }
                    let canonical = existing.canonicalize().map_err(|error| error.to_string())?;
                    self.ensure_inside(&canonical)?;
                    self.check_protected_relative(&canonical)?;
                    let mut resolved = canonical;
                    for component in missing.iter().rev() {
                        resolved.push(component);
                    }
                    self.ensure_inside(&resolved)?;
                    self.check_protected_relative(&resolved)?;
                    return Ok(resolved);
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    let parent = existing.parent().ok_or("Invalid target path")?;
                    let name = existing.file_name().ok_or("Invalid file name")?;
                    missing.push(name.to_os_string());
                    existing = parent.to_path_buf();
                }
                Err(error) => return Err(error.to_string()),
            }
        }
    }

    fn ensure_inside(&self, path: &Path) -> Result<(), String> {
        if path.starts_with(&self.root) {
            Ok(())
        } else {
            Err("Path is outside the project sandbox".into())
        }
    }

    fn check_protected_relative(&self, path: &Path) -> Result<(), String> {
        let relative = path
            .strip_prefix(&self.root)
            .map_err(|_| "Path is outside the project sandbox")?;
        for component in relative.components() {
            let Component::Normal(part) = component else {
                continue;
            };
            let part = part.to_string_lossy();
            if protected(&part) {
                return Err(format!("Protected path is not accessible: {part}"));
            }
        }
        Ok(())
    }

    fn atomic_write(
        &self,
        path: &Path,
        content: &[u8],
        cancel: &tokio_util::sync::CancellationToken,
    ) -> Result<(), String> {
        if content.len() > MAX_WRITE_BYTES {
            return Err("write_file content exceeds 1 MB".into());
        }
        if cancel.is_cancelled() {
            return Err(CANCELLED_ACTION.into());
        }
        let parent = path.parent().ok_or("Invalid target path")?;
        let (mut file, temporary) = create_temporary_file(parent)?;
        let write_result = (|| -> io::Result<()> {
            file.write_all(content)?;
            file.flush()?;
            // Replacing a script should not lose its executable bit, or
            // make a private project file readable by other users.
            #[cfg(unix)]
            if let Ok(metadata) = path.symlink_metadata()
                && metadata.is_file()
            {
                use std::os::unix::fs::PermissionsExt;
                file.set_permissions(fs::Permissions::from_mode(
                    metadata.permissions().mode() & 0o777,
                ))?;
            }
            Ok(())
        })();
        drop(file);
        if let Err(error) = write_result {
            let _ = fs::remove_file(&temporary);
            return Err(error.to_string());
        }
        if cancel.is_cancelled() {
            let _ = fs::remove_file(&temporary);
            return Err(CANCELLED_ACTION.into());
        }
        if let Err(error) = self.recheck_replace_target(path) {
            let _ = fs::remove_file(&temporary);
            return Err(error);
        }
        if cancel.is_cancelled() {
            let _ = fs::remove_file(&temporary);
            return Err(CANCELLED_ACTION.into());
        }
        if let Err(error) = fs::rename(&temporary, path) {
            let _ = fs::remove_file(&temporary);
            return Err(error.to_string());
        }
        Ok(())
    }

    fn recheck_replace_target(&self, path: &Path) -> Result<(), String> {
        let parent = path.parent().ok_or("Invalid target path")?;
        let canonical_parent = parent.canonicalize().map_err(|error| error.to_string())?;
        self.ensure_inside(&canonical_parent)?;
        match fs::symlink_metadata(path) {
            Ok(metadata) => {
                if metadata.file_type().is_symlink() {
                    return Err("Refusing to replace a symbolic link".into());
                }
                let canonical = path.canonicalize().map_err(|error| error.to_string())?;
                self.ensure_inside(&canonical)?;
                self.check_protected_relative(&canonical)?;
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let resolved = canonical_parent.join(path.file_name().ok_or("Invalid file name")?);
                self.ensure_inside(&resolved)?;
                self.check_protected_relative(&resolved)?;
            }
            Err(error) => return Err(error.to_string()),
        }
        Ok(())
    }

    fn relative(&self, path: &Path) -> String {
        path.strip_prefix(&self.root)
            .unwrap_or(path)
            .display()
            .to_string()
    }

    fn list_files(&self, base: &Path) -> Result<String, String> {
        let mut paths = Vec::new();
        self.walk(base, &mut paths);
        let truncated = paths.len() > DISCOVERY_LIMIT;
        let mut output: Vec<_> = paths.iter().map(|path| self.relative(path)).collect();
        output.sort();
        output.truncate(DISCOVERY_LIMIT);
        if truncated {
            output.push(format!(
                "... [file list truncated after {DISCOVERY_LIMIT} entries; project inspection is incomplete]"
            ));
        }
        Ok(output.join("\n"))
    }

    fn walk(&self, base: &Path, output: &mut Vec<PathBuf>) {
        if output.len() > DISCOVERY_LIMIT {
            return;
        }
        if base.is_file() {
            output.push(base.to_path_buf());
            return;
        }
        let Ok(entries) = fs::read_dir(base) else {
            return;
        };
        for entry in entries.filter_map(Result::ok) {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if protected(&name) || kind.is_symlink() {
                continue;
            }
            output.push(path.clone());
            if output.len() > DISCOVERY_LIMIT {
                break;
            }
            if kind.is_dir() {
                self.walk(&path, output);
            }
        }
    }

    fn search(
        &self,
        base: &Path,
        query: &str,
        cancel: &tokio_util::sync::CancellationToken,
    ) -> Result<String, String> {
        if query.is_empty() {
            return Err("Search query cannot be empty".into());
        }
        let mut files = Vec::new();
        self.walk(base, &mut files);
        let files_truncated = files.len() > DISCOVERY_LIMIT;
        let mut matches = Vec::new();
        let mut skipped = 0;
        let mut text = String::new();
        for path in files.into_iter().take(DISCOVERY_LIMIT) {
            if cancel.is_cancelled() {
                return Err(CANCELLED_ACTION.into());
            }
            if !path.is_file() {
                continue;
            }
            text.clear();
            if fs::File::open(&path)
                .and_then(|file| file.take(SEARCH_FILE_BYTES + 1).read_to_string(&mut text))
                .is_err()
                || text.len() as u64 > SEARCH_FILE_BYTES
            {
                skipped += 1;
                continue;
            }
            for (index, line) in text.lines().enumerate() {
                if index % 1024 == 0 && cancel.is_cancelled() {
                    return Err(CANCELLED_ACTION.into());
                }
                if let Some(position) = line.find(query) {
                    let mut start = position.saturating_sub(256);
                    while !line.is_char_boundary(start) {
                        start += 1;
                    }
                    matches.push(format!(
                        "{}:{}: {}{}",
                        self.relative(&path),
                        index + 1,
                        if start == 0 { "" } else { "..." },
                        truncate(line[start..].trim(), 1024)
                    ));
                    if matches.len() >= SEARCH_MATCH_LIMIT {
                        matches.push(format!(
                            "... [search truncated after {SEARCH_MATCH_LIMIT} matches; project inspection is incomplete]"
                        ));
                        return Ok(matches.join("\n"));
                    }
                }
            }
        }
        if skipped > 0 {
            matches.push(format!("... [search skipped {skipped} unreadable, non-UTF-8 or over 2 MiB files; project inspection is incomplete. Use read_file for large text files.]"));
        }
        if files_truncated {
            matches.push(format!(
                "... [search covered only the first {DISCOVERY_LIMIT} discovered files; project inspection is incomplete]"
            ));
        }
        Ok(matches.join("\n"))
    }

    async fn run_command(
        &self,
        arguments: &str,
        cancel: &tokio_util::sync::CancellationToken,
    ) -> Result<String, String> {
        let command = action_string(arguments, "command")?;
        if command.trim().is_empty() {
            return Err("Command cannot be empty".into());
        }
        let timeout = command_timeout(arguments)?;
        let (mut process, cwd) = if self.project_checks {
            let process = project_checks::direct_command(&command)
                .ok_or("Command is not an allowed project check")?;
            (process, self.root.clone())
        } else {
            shell_command(&command, &self.root)?
        };
        process
            .current_dir(&cwd)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        #[cfg(windows)]
        configure_hidden(&mut process);
        #[cfg(unix)]
        configure_process_group(&mut process);
        let mut child = process.spawn().map_err(|error| error.to_string())?;
        let stdout = child
            .stdout
            .take()
            .ok_or("Could not capture command stdout")?;
        let stderr = child
            .stderr
            .take()
            .ok_or("Could not capture command stderr")?;
        if let Some(config) = &self.command_log {
            return run_logged_command(child, stdout, stderr, timeout, cancel, config).await;
        }
        let mut stdout_task = tokio::spawn(drain_output(stdout));
        let mut stderr_task = tokio::spawn(drain_output(stderr));

        let outcome = tokio::select! {
            () = cancel.cancelled() => CommandOutcome::Cancelled,
            _ = tokio::time::sleep(timeout) => CommandOutcome::TimedOut,
            status = child.wait() => CommandOutcome::Exited(status.map_err(|error| error.to_string())?),
        };
        if !matches!(outcome, CommandOutcome::Exited(_)) {
            terminate_process_tree(&mut child).await;
        }
        let stdout = finish_drain(&mut stdout_task).await;
        let stderr = finish_drain(&mut stderr_task).await;
        match outcome {
            CommandOutcome::Cancelled => Err("Command cancelled by user".into()),
            CommandOutcome::TimedOut => Err(format!(
                "Command timed out after {} seconds. The process tree was stopped.{}",
                timeout.as_secs(),
                partial_output(&stdout, &stderr)
            )),
            CommandOutcome::Exited(status) => Ok(truncate(
                &format!(
                    "{}\nstdout:\n{}\nstderr:\n{}{}",
                    output::status_first_line(status),
                    stdout.text(),
                    stderr.text(),
                    if stdout.truncated || stderr.truncated {
                        "\n[command output was truncated; the process continued running and its remaining output was drained]"
                    } else {
                        ""
                    }
                ),
                MAX_COMMAND_OUTPUT_BYTES,
            )),
        }
    }
}

async fn run_logged_command(
    mut child: Child,
    stdout: ChildStdout,
    stderr: ChildStderr,
    timeout: Duration,
    cancel: &tokio_util::sync::CancellationToken,
    config: &output::CommandLogConfig,
) -> Result<String, String> {
    let (stdout_sink, stdout_open_error) = match output::open_log_sink(config, "stdout") {
        Ok(sink) => (Some(sink), None),
        Err(error) => (None, Some(error)),
    };
    let (stderr_sink, stderr_open_error) = match output::open_log_sink(config, "stderr") {
        Ok(sink) => (Some(sink), None),
        Err(error) => (None, Some(error)),
    };
    let mut stdout_task = tokio::spawn(drain_logged_output(stdout, stdout_sink));
    let mut stderr_task = tokio::spawn(drain_logged_output(stderr, stderr_sink));

    let outcome = tokio::select! {
        () = cancel.cancelled() => CommandOutcome::Cancelled,
        _ = tokio::time::sleep(timeout) => CommandOutcome::TimedOut,
        status = child.wait() => CommandOutcome::Exited(status.map_err(|error| error.to_string())?),
    };
    if !matches!(outcome, CommandOutcome::Exited(_)) {
        terminate_process_tree(&mut child).await;
    }
    let stdout = finish_drain(&mut stdout_task).await;
    let stderr = finish_drain(&mut stderr_task).await;
    let mut capture_errors = Vec::new();
    if let Some(error) = stdout_open_error {
        capture_errors.push(error);
    }
    if let Some(error) = stderr_open_error {
        capture_errors.push(error);
    }
    if let Some(error) = stdout.capture_error {
        capture_errors.push(error);
    }
    if let Some(error) = stderr.capture_error {
        capture_errors.push(error);
    }
    match outcome {
        CommandOutcome::Cancelled => Err("Command cancelled by user".into()),
        CommandOutcome::TimedOut => {
            let first_line = format!(
                "Command timed out after {} seconds (exit status: none); command failed. The process tree was stopped.",
                timeout.as_secs()
            );
            Err(output::build_command_summary(
                &config.id,
                &first_line,
                &stdout.summary,
                &stderr.summary,
                &capture_errors,
            ))
        }
        CommandOutcome::Exited(status) => {
            let first_line = output::status_first_line(status);
            Ok(output::build_command_summary(
                &config.id,
                &first_line,
                &stdout.summary,
                &stderr.summary,
                &capture_errors,
            ))
        }
    }
}

#[derive(Default)]
struct DrainedLog {
    summary: output::StreamSummary,
    capture_error: Option<String>,
}

async fn drain_logged_output(
    mut reader: impl tokio::io::AsyncRead + Unpin,
    mut sink: Option<output::LogSink>,
) -> DrainedLog {
    let mut summary = output::StreamSummary::default();
    let mut capture_error = None;
    let mut buffer = [0u8; 8192];
    loop {
        match reader.read(&mut buffer).await {
            Ok(0) => break,
            Ok(count) => {
                let bytes = &buffer[..count];
                summary.push(bytes);
                if capture_error.is_none() {
                    let write_error = sink.as_mut().and_then(|log| log.write(bytes).err());
                    if let Some(error) = write_error {
                        capture_error = Some(error.to_string());
                        sink = None;
                    }
                }
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
    DrainedLog {
        summary,
        capture_error,
    }
}

struct EditPlan {
    path: PathBuf,
    old_content: String,
    new_content: String,
}

enum CommandOutcome {
    Exited(std::process::ExitStatus),
    Cancelled,
    TimedOut,
}

#[derive(Default)]
struct CapturedOutput {
    bytes: Vec<u8>,
    total: usize,
    truncated: bool,
}

impl CapturedOutput {
    fn push(&mut self, bytes: &[u8]) {
        self.total = self.total.saturating_add(bytes.len());
        let remaining = MAX_COMMAND_OUTPUT_BYTES.saturating_sub(self.bytes.len());
        if remaining > 0 {
            self.bytes
                .extend_from_slice(&bytes[..bytes.len().min(remaining)]);
        }
        if bytes.len() > remaining {
            self.truncated = true;
        }
    }

    fn text(&self) -> String {
        let mut text = String::from_utf8_lossy(&self.bytes).into_owned();
        if self.truncated {
            text.push_str(&format!(
                "\n...[output truncated: {} of {} bytes captured]",
                self.bytes.len(),
                self.total
            ));
        }
        text
    }
}

async fn drain_output(mut reader: impl tokio::io::AsyncRead + Unpin) -> CapturedOutput {
    let mut output = CapturedOutput::default();
    let mut buffer = [0u8; 8192];
    loop {
        match reader.read(&mut buffer).await {
            Ok(0) => break,
            Ok(count) => output.push(&buffer[..count]),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
    output
}

async fn finish_drain<T: Default>(task: &mut tokio::task::JoinHandle<T>) -> T {
    match tokio::time::timeout(OUTPUT_DRAIN_GRACE, &mut *task).await {
        Ok(Ok(output)) => output,
        _ => {
            task.abort();
            T::default()
        }
    }
}

fn partial_output(stdout: &CapturedOutput, stderr: &CapturedOutput) -> String {
    let combined = format!("stdout:\n{}\nstderr:\n{}", stdout.text(), stderr.text());
    if combined.trim().is_empty() {
        String::new()
    } else {
        format!("\nPartial output:\n{}", truncate(&combined, 8_000))
    }
}

fn command_timeout(arguments: &str) -> Result<Duration, String> {
    let value: Value = serde_json::from_str(arguments).map_err(|error| error.to_string())?;
    let seconds = value
        .get("timeout_seconds")
        .and_then(Value::as_u64)
        .unwrap_or(DEFAULT_COMMAND_TIMEOUT.as_secs())
        .clamp(1, MAX_COMMAND_TIMEOUT_SECS);
    Ok(Duration::from_secs(seconds))
}

#[cfg(windows)]
fn configure_hidden(command: &mut Command) {
    use std::os::windows::process::CommandExt;
    command.as_std_mut().creation_flags(CREATE_NO_WINDOW);
}

#[cfg(unix)]
fn configure_process_group(command: &mut Command) {
    use std::os::unix::process::CommandExt;

    unsafe extern "C" {
        fn setpgid(pid: i32, pgid: i32) -> i32;
    }
    // Put the shell and all descendants in one group so cancellation can stop
    // the entire command tree, not just the immediate shell process.
    unsafe {
        command.as_std_mut().pre_exec(|| {
            let _ = setpgid(0, 0);
            Ok(())
        });
    }
}

#[cfg(windows)]
fn shell_command(command: &str, root: &Path) -> Result<(Command, PathBuf), String> {
    use std::ffi::OsString;

    let cwd = windows_shell_path(root)?;
    if cwd.as_os_str().to_string_lossy().starts_with(r"\\") {
        // cmd.exe cannot use a UNC working directory. Start PowerShell from a
        // local directory, change to the UNC provider path, then invoke cmd.
        let path = cwd.to_str().ok_or("Project path is not valid Unicode")?;
        let cmd_command = format!("pushd \"{path}\" && {command}");
        let script = format!("& cmd.exe /D /S /C '{}'", cmd_command.replace('\'', "''"));
        let local = std::env::var_os("SystemRoot")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\"));
        let mut process = Command::new("powershell.exe");
        process
            .args(["-NoLogo", "-NoProfile", "-NonInteractive", "-Command"])
            .arg(script);
        return Ok((process, local));
    }
    let shell = std::env::var_os("COMSPEC")
        .filter(|shell| !shell.is_empty())
        .unwrap_or_else(|| OsString::from("cmd.exe"));
    let mut process = Command::new(shell);
    process.args(["/D", "/S", "/C", command]);
    Ok((process, cwd))
}

#[cfg(not(windows))]
fn shell_command(command: &str, root: &Path) -> Result<(Command, PathBuf), String> {
    let shell = std::env::var_os("SHELL")
        .filter(|shell| !shell.is_empty())
        .unwrap_or_else(|| "/bin/sh".into());
    let mut process = Command::new(shell);
    process.args(["-c", command]);
    Ok((process, root.to_path_buf()))
}

#[cfg(windows)]
fn windows_shell_path(path: &Path) -> Result<PathBuf, String> {
    use std::ffi::OsString;
    use std::os::windows::ffi::{OsStrExt, OsStringExt};

    let wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    let prefix: Vec<u16> = r"\\?\".encode_utf16().collect();
    if !wide.starts_with(&prefix) {
        return Ok(path.to_owned());
    }
    let suffix = &wide[prefix.len()..];
    let unc: Vec<u16> = "UNC\\".encode_utf16().collect();
    if suffix.starts_with(&unc) {
        let mut normal = vec![b'\\' as u16, b'\\' as u16];
        normal.extend_from_slice(&suffix[unc.len()..]);
        return Ok(PathBuf::from(OsString::from_wide(&normal)));
    }
    if suffix.len() >= 3 && suffix[1] == b':' as u16 && suffix[2] == b'\\' as u16 {
        return Ok(PathBuf::from(OsString::from_wide(suffix)));
    }
    Err("Unsupported Windows project path for command execution".into())
}

async fn terminate_process_tree(child: &mut Child) {
    #[cfg(windows)]
    if let Some(pid) = child.id() {
        let mut taskkill = Command::new("taskkill.exe");
        taskkill
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        configure_hidden(&mut taskkill);
        let _ = taskkill.status().await;
    }
    #[cfg(unix)]
    if let Some(pid) = child.id() {
        unsafe extern "C" {
            fn kill(pid: i32, signal: i32) -> i32;
        }
        const SIGKILL: i32 = 9;
        unsafe {
            kill(-(pid as i32), SIGKILL);
        }
    }
    let _ = child.start_kill();
    let _ = tokio::time::timeout(Duration::from_secs(1), child.wait()).await;
}

fn read_page(path: &Path, offset: u64, page_bytes: usize) -> io::Result<String> {
    read_page_for(path, offset, page_bytes, "read_file")
}

fn read_page_for(path: &Path, offset: u64, page_bytes: usize, tool: &str) -> io::Result<String> {
    if !path.is_file() {
        return Err(io::Error::other("Expected a regular file"));
    }
    let page_bytes = page_bytes.clamp(MIN_READ_PAGE_BYTES, READ_PAGE_BYTES);
    let mut file = fs::File::open(path)?;
    if offset > file.metadata()?.len() {
        return Err(io::Error::other(
            "offset_bytes is beyond the end of the file",
        ));
    }
    file.seek(SeekFrom::Start(offset))?;
    let mut page = Vec::with_capacity(page_bytes + 1);
    file.take(page_bytes as u64 + 1).read_to_end(&mut page)?;
    let more = page.len() > page_bytes;
    page.truncate(page_bytes);
    // Move a split UTF-8 character to the next page. Reject malformed input
    // and offsets in the middle of a character instead of silently losing data.
    if let Err(error) = std::str::from_utf8(&page) {
        if !more || error.error_len().is_some() {
            return Err(io::Error::new(io::ErrorKind::InvalidData, error));
        }
        page.truncate(error.valid_up_to());
    }
    let text =
        String::from_utf8(page).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    if !more {
        return Ok(text);
    }
    let next = offset + text.len() as u64;
    Ok(format!(
        "[Partial file. Continue with {tool} offset_bytes={next}]\n{text}"
    ))
}

fn unique_match_range(content: &str, needle: &str) -> Result<(usize, usize), String> {
    if needle.is_empty() {
        return Err("edit_file old_text cannot be empty".into());
    }
    let mut search_from = 0;
    let mut found = None;
    while search_from <= content.len() {
        let Some(relative) = content[search_from..].find(needle) else {
            break;
        };
        let start = search_from + relative;
        if found.is_some() {
            return Err("edit_file old_text is ambiguous: it must match exactly once".into());
        }
        found = Some((start, start + needle.len()));
        let Some(character) = content[start..].chars().next() else {
            break;
        };
        search_from = start + character.len_utf8();
    }
    found.ok_or_else(|| "edit_file old_text was not found".into())
}

fn action_string(arguments: &str, key: &str) -> Result<String, String> {
    let value: Value = serde_json::from_str(arguments).map_err(|error| error.to_string())?;
    value
        .get(key)
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| format!("Missing string argument: {key}"))
}

fn action_path(arguments: &str, key: &str, default: &str) -> Result<String, String> {
    let arguments: Value = serde_json::from_str(arguments).map_err(|error| error.to_string())?;
    let value = match arguments.get(key) {
        None => default.to_owned(),
        Some(Value::String(value)) => value.clone(),
        Some(_) => return Err(format!("Expected string argument: {key}")),
    };
    if value.is_empty() {
        Ok(default.into())
    } else {
        Ok(value)
    }
}

fn create_temporary_file(parent: &Path) -> Result<(fs::File, PathBuf), String> {
    let counter = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    for attempt in 0..100 {
        let temporary = parent.join(format!(
            ".aircode-write-{}-{counter}-{attempt}.tmp",
            std::process::id()
        ));
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        match options.open(&temporary) {
            Ok(file) => return Ok((file, temporary)),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error.to_string()),
        }
    }
    Err("Could not create a temporary file".into())
}

fn protected(name: &str) -> bool {
    let name = name.to_lowercase();
    matches!(
        name.as_str(),
        ".git"
            | ".env"
            | ".venv"
            | "target"
            | "node_modules"
            | "dist"
            | "build"
            | ".idea"
            | ".vscode"
    ) || name.starts_with(".env.")
        || name.ends_with(".env")
        || name.ends_with(".pem")
        || name.ends_with(".key")
        || name.contains("credential")
}

fn truncate(text: &str, max: usize) -> String {
    let mut end = text.len().min(max);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    if end < text.len() {
        format!("{}\n...[truncated]", &text[..end])
    } else {
        text.into()
    }
}

pub fn tool_definitions() -> Value {
    let mut definitions = json!([
        {"type":"function","function":{"name":"list_files","description":"List up to 500 project files; truncated results mean inspection is incomplete","parameters":{"type":"object","properties":{"path":{"type":"string"}},"required":[]}}},
        {"type":"function","function":{"name":"read_file","description":"Read a UTF-8 project file. For partial files use the returned offset_bytes to continue. Read all pages before rewriting a file.","parameters":{"type":"object","properties":{"path":{"type":"string"},"offset_bytes":{"type":"integer","minimum":0}},"required":["path"]}}},
        {"type":"function","function":{"name":"search_text","description":"Search a bounded set of project files and matches; truncated results mean inspection is incomplete","parameters":{"type":"object","properties":{"query":{"type":"string"},"path":{"type":"string"}},"required":["query"]}}},
        {"type":"function","function":{"name":"write_file","description":"Create or replace a project file","parameters":{"type":"object","properties":{"path":{"type":"string"},"content":{"type":"string"}},"required":["path","content"]}}},
        {"type":"function","function":{"name":"create_directory","description":"Create a project directory","parameters":{"type":"object","properties":{"path":{"type":"string"}},"required":["path"]}}},
        {"type":"function","function":{"name":"move_file","description":"Move or rename a project file","parameters":{"type":"object","properties":{"from":{"type":"string"},"to":{"type":"string"}},"required":["from","to"]}}},
        {"type":"function","function":{"name":"delete_file","description":"Delete one project file","parameters":{"type":"object","properties":{"path":{"type":"string"}},"required":["path"]}}},
        {"type":"function","function":{"name":"run_command","description":"Run a non-interactive command in the project root. Default timeout 120 seconds; timeout_seconds is clamped to 1-600 seconds. Output is bounded and drained. Killing on cancellation/timeout stops the process tree. This is not an OS sandbox; the command runs with the user's permissions.","parameters":{"type":"object","properties":{"command":{"type":"string"},"timeout_seconds":{"type":"integer","minimum":1,"maximum":600}},"required":["command"]}}},
        {"type":"function","function":{"name":"edit_file","description":"Edit an existing UTF-8 project file with one exact, unique replacement of old_text by new_text; old_text cannot be empty. To append, use a unique ending anchor in old_text and repeat it at the start of new_text followed by the added text.","parameters":{"type":"object","properties":{"path":{"type":"string"},"old_text":{"type":"string"},"new_text":{"type":"string"}},"required":["path","old_text","new_text"]}}}
    ]);
    let shell = if cfg!(windows) {
        "cmd.exe /D /S /C"
    } else {
        "the configured SHELL with -c"
    };
    let command = &mut definitions[7]["function"]["description"];
    *command = Value::String(format!(
        "{} Host OS: {}; shell: {shell}. Use shell syntax for this OS and project-relative paths.",
        command.as_str().unwrap_or_default(),
        std::env::consts::OS,
    ));
    definitions
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn optional_paths_match_the_tool_schema() {
        assert_eq!(action_path("{}", "path", ".").unwrap(), ".");
        assert_eq!(
            action_path(r#"{"query":"value"}"#, "path", ".").unwrap(),
            "."
        );
        assert!(action_path(r#"{"path":12}"#, "path", ".").is_err());
        let tools = tool_definitions();
        assert!(
            tools[7]["function"]["description"]
                .as_str()
                .unwrap()
                .contains(std::env::consts::OS)
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn an_explicitly_opened_root_alias_preserves_relative_protection() {
        let root = project("root-alias");
        let alias = root.with_extension("alias");
        std::os::unix::fs::symlink(&root, &alias).unwrap();
        let executor = AgentExecutor::new(&alias).unwrap();
        executor
            .execute(&AgentAction {
                name: "write_file".into(),
                arguments: json!({"path": alias.join("new/deep/file.rs"), "content": "safe"})
                    .to_string(),
            })
            .await
            .unwrap();
        assert_eq!(
            fs::read_to_string(root.join("new/deep/file.rs")).unwrap(),
            "safe"
        );
        assert!(
            executor
                .execute(&AgentAction {
                    name: "write_file".into(),
                    arguments: json!({"path": alias.join(".env"), "content": "blocked"})
                        .to_string(),
                })
                .await
                .is_err()
        );
        fs::remove_file(alias).unwrap();
        cleanup_path(&root);
    }

    #[tokio::test]
    async fn paged_utf8_reads_resume_without_gaps_and_reject_bad_offsets() {
        let root = project("paged-utf8");
        let prefix = "a".repeat(READ_PAGE_BYTES - 1);
        let suffix = "🦀\r\nПривет";
        fs::write(root.join("long.rs"), format!("{prefix}{suffix}")).unwrap();
        let executor = AgentExecutor::new(&root).unwrap();
        let read = |offset: i64| AgentAction {
            name: "read_file".into(),
            arguments: json!({"path":"long.rs", "offset_bytes":offset}).to_string(),
        };
        let first = executor.execute(&read(0)).await.unwrap();
        let (header, content) = first.split_once('\n').unwrap();
        assert!(header.contains(&format!("offset_bytes={}", prefix.len())));
        assert_eq!(content, prefix);
        assert_eq!(
            executor.execute(&read(prefix.len() as i64)).await.unwrap(),
            suffix
        );
        for offset in [-1, READ_PAGE_BYTES as i64, i64::MAX] {
            assert!(executor.execute(&read(offset)).await.is_err());
        }
        cleanup_path(&root);
    }

    #[tokio::test]
    async fn configured_smaller_read_pages_advance_by_utf8_byte_offset() {
        let root = project("small-pages");
        let content = format!(
            "{}🦀éПривет{}",
            "a".repeat(MIN_READ_PAGE_BYTES - 1),
            "界".repeat(200)
        );
        fs::write(root.join("long.txt"), &content).unwrap();
        let executor = AgentExecutor::new(&root).unwrap().with_read_page_bytes(1);
        assert_eq!(executor.read_page_bytes, MIN_READ_PAGE_BYTES);
        let default_executor = AgentExecutor::new(&root).unwrap();
        assert_eq!(default_executor.read_page_bytes, READ_PAGE_BYTES);
        let capped = AgentExecutor::new(&root)
            .unwrap()
            .with_read_page_bytes(usize::MAX);
        assert_eq!(capped.read_page_bytes, READ_PAGE_BYTES);

        let mut offset = 0usize;
        let mut assembled = String::new();
        let mut pages = 0;
        loop {
            let action = AgentAction {
                name: "read_file".into(),
                arguments: json!({"path":"long.txt", "offset_bytes":offset}).to_string(),
            };
            let output = executor.execute(&action).await.unwrap();
            pages += 1;
            if let Some((header, body)) = output.split_once('\n')
                && header.starts_with("[Partial file. Continue with read_file offset_bytes=")
            {
                let marker = format!("offset_bytes={}]", offset + body.len());
                assert!(header.ends_with(&marker), "{header}");
                assert!(!body.is_empty());
                assert!(body.len() <= MIN_READ_PAGE_BYTES);
                assembled.push_str(body);
                offset += body.len();
                continue;
            }
            assert!(output.len() <= MIN_READ_PAGE_BYTES);
            assembled.push_str(&output);
            break;
        }
        assert!(pages > 2);
        assert_eq!(assembled, content);
        cleanup_path(&root);
    }

    #[test]
    fn edit_file_tool_is_appended_after_run_command() {
        let tools = tool_definitions();
        let tools = tools.as_array().unwrap();
        assert_eq!(tools.len(), 9);
        assert_eq!(tools[7]["function"]["name"], "run_command");
        assert_eq!(tools[8]["function"]["name"], "edit_file");
        assert_eq!(
            tools[8]["function"]["parameters"]["required"],
            json!(["path", "old_text", "new_text"])
        );
        assert!(
            tools[8]["function"]["description"]
                .as_str()
                .unwrap()
                .contains("append")
        );
    }

    #[tokio::test]
    async fn edit_file_replaces_unique_utf8_text_appends_and_previews_diff() {
        let root = project("edit-unique");
        let target = root.join("src/main.rs");
        let original = "fn main() {\n    let greeting = \"Привет 🦀\";\n}\n";
        fs::write(&target, original).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&target, fs::Permissions::from_mode(0o750)).unwrap();
        }
        let executor = AgentExecutor::new(&root).unwrap();
        let arguments = json!({
            "path": "src/main.rs",
            "old_text": "\"Привет 🦀\"",
            "new_text": "\"Hello, мир 🦀\""
        })
        .to_string();
        let action = AgentAction {
            name: "edit_file".into(),
            arguments: arguments.clone(),
        };
        assert!(!action.is_read_only());
        assert!(PermissionMode::AskImportant.requires_approval(&action));

        let preview = executor.edit_diff(&arguments).unwrap();
        assert!(
            preview.contains("-    let greeting = \"Привет 🦀\";"),
            "{preview}"
        );
        assert!(
            preview.contains("+    let greeting = \"Hello, мир 🦀\";"),
            "{preview}"
        );
        assert_eq!(fs::read_to_string(&target).unwrap(), original);

        let output = executor.execute(&action).await.unwrap();
        assert!(output.contains("Edited"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&target).unwrap().permissions().mode() & 0o777,
                0o750
            );
        }
        assert!(
            !output.contains("Hello, мир 🦀"),
            "edit output must not return file contents"
        );
        let updated = original.replace("\"Привет 🦀\"", "\"Hello, мир 🦀\"");
        assert_eq!(fs::read_to_string(&target).unwrap(), updated);

        let append = AgentAction {
            name: "edit_file".into(),
            arguments: json!({
                "path": "src/main.rs",
                "old_text": "}\n",
                "new_text": "}\n\nfn helper() {}\n"
            })
            .to_string(),
        };
        executor.execute(&append).await.unwrap();
        assert_eq!(
            fs::read_to_string(&target).unwrap(),
            format!("{updated}\nfn helper() {{}}\n")
        );
        cleanup_path(&root);
    }

    #[tokio::test]
    async fn edit_file_rejects_invalid_changes_and_protected_paths() {
        let root = project("edit-failures");
        let target = root.join("src/main.rs");
        let executor = AgentExecutor::new(&root).unwrap();
        let edit = |path: &str, old_text: &str, new_text: &str| AgentAction {
            name: "edit_file".into(),
            arguments: json!({
                "path": path,
                "old_text": old_text,
                "new_text": new_text
            })
            .to_string(),
        };

        assert!(
            executor
                .execute(&edit("src/main.rs", "", "x"))
                .await
                .is_err()
        );
        assert!(
            executor
                .execute(&edit("src/main.rs", "missing", "x"))
                .await
                .is_err()
        );
        assert!(
            executor
                .execute(&edit("src/missing.rs", "a", "b"))
                .await
                .is_err()
        );
        assert!(!root.join("src/missing.rs").exists());
        assert!(executor.execute(&edit("src", "a", "b")).await.is_err());

        fs::write(&target, "same same\n").unwrap();
        let duplicate = edit("src/main.rs", "same", "changed");
        assert!(executor.execute(&duplicate).await.is_err());
        assert!(executor.edit_diff(&duplicate.arguments).is_err());
        assert_eq!(fs::read_to_string(&target).unwrap(), "same same\n");

        fs::write(&target, "aaaa\n").unwrap();
        assert!(
            executor
                .execute(&edit("src/main.rs", "aa", "bb"))
                .await
                .is_err()
        );
        assert_eq!(fs::read_to_string(&target).unwrap(), "aaaa\n");

        fs::write(root.join(".env"), "TOKEN=secret\n").unwrap();
        let protected = edit(".env", "secret", "changed");
        assert!(executor.execute(&protected).await.is_err());
        assert!(executor.edit_diff(&protected.arguments).is_err());
        assert_eq!(
            fs::read_to_string(root.join(".env")).unwrap(),
            "TOKEN=secret\n"
        );

        let huge = "x".repeat(MAX_WRITE_BYTES + 1);
        assert!(
            executor
                .execute(&edit("src/main.rs", &huge, "y"))
                .await
                .is_err()
        );
        assert!(
            executor
                .execute(&edit("src/main.rs", "aa", &huge))
                .await
                .is_err()
        );
        fs::write(&target, format!("{}b", "a".repeat(MAX_WRITE_BYTES - 1))).unwrap();
        assert!(
            executor
                .execute(&edit("src/main.rs", "b", "cc"))
                .await
                .is_err()
        );
        assert_eq!(fs::read_to_string(&target).unwrap().len(), MAX_WRITE_BYTES);
        fs::write(
            root.join("src/oversized.txt"),
            "x".repeat(MAX_WRITE_BYTES + 1),
        )
        .unwrap();
        assert!(
            executor
                .execute(&edit("src/oversized.txt", "x", "y"))
                .await
                .is_err()
        );
        fs::write(root.join("src/binary.dat"), [0xffu8, 0xfe]).unwrap();
        assert!(
            executor
                .execute(&edit("src/binary.dat", "a", "b"))
                .await
                .is_err()
        );

        fs::write(&target, "anchor\n").unwrap();
        let link = root.join("src/link.rs");
        if symlink_created(
            create_file_symlink(&target, &link),
            "an internal edit symlink",
        ) {
            assert!(
                executor
                    .execute(&edit("src/link.rs", "anchor", "changed"))
                    .await
                    .is_err()
            );
            assert_eq!(fs::read_to_string(&target).unwrap(), "anchor\n");
        }
        cleanup_path(&root);
    }

    #[tokio::test]
    async fn bounded_search_reports_skips_and_preserves_a_match_in_a_long_line() {
        let root = project("search-budget");
        fs::write(
            root.join("long.rs"),
            format!("{}needle{}", "界".repeat(4000), "x".repeat(5000)),
        )
        .unwrap();
        fs::File::create(root.join("oversize.rs"))
            .unwrap()
            .set_len(SEARCH_FILE_BYTES + 10)
            .unwrap();
        let executor = AgentExecutor::new(&root).unwrap();
        let action = AgentAction {
            name: "search_text".into(),
            arguments: json!({"query":"needle"}).to_string(),
        };
        let output = executor.execute(&action).await.unwrap();
        assert!(output.contains("needle"));
        assert!(output.contains("search skipped"));
        assert!(output.len() < 2048);
        cleanup_path(&root);
    }

    #[tokio::test]
    async fn discovery_reports_truncation_and_search_can_target_a_file() {
        let root = project("discovery-sentinel");
        for index in 0..=DISCOVERY_LIMIT {
            fs::write(root.join(format!("file-{index}.rs")), "needle").unwrap();
        }
        let executor = AgentExecutor::new(&root).unwrap();
        let listing = executor
            .execute(&AgentAction {
                name: "list_files".into(),
                arguments: "{}".into(),
            })
            .await
            .unwrap();
        assert!(listing.contains("file list truncated"));
        assert_eq!(listing.lines().count(), DISCOVERY_LIMIT + 1);
        let search = executor
            .execute(&AgentAction {
                name: "search_text".into(),
                arguments: r#"{"path":"file-0.rs","query":"needle"}"#.into(),
            })
            .await
            .unwrap();
        assert!(search.contains("needle"));
        cleanup_path(&root);
    }

    #[test]
    fn command_output_tool_schema_is_separate_from_default_tools() {
        let tool = command_output_tool();
        assert_eq!(tool["type"], "function");
        assert_eq!(tool["function"]["name"], "read_command_output");
        assert_eq!(
            tool["function"]["parameters"]["required"],
            json!(["id", "stream"])
        );
        assert_eq!(
            tool["function"]["parameters"]["properties"]["stream"]["enum"],
            json!(["stdout", "stderr"])
        );
        assert_eq!(
            tool["function"]["parameters"]["properties"]["offset_bytes"]["minimum"],
            json!(0)
        );
        let defaults = tool_definitions();
        assert!(
            defaults
                .as_array()
                .unwrap()
                .iter()
                .all(|tool| tool["function"]["name"] != "read_command_output")
        );
    }

    #[tokio::test]
    async fn command_log_streams_records_and_rereads_large_output() {
        let root = project("log-large");
        let logs = outside_path(&root, "log-large-dir");
        cleanup_path(&logs);
        let lines = 6000usize;
        let command = if cfg!(windows) {
            format!(
                "echo err-line 1>&2 & for /l %i in (0,1,{}) do @echo out-%i",
                lines - 1
            )
        } else {
            format!(
                "echo err-line >&2; i=0; while [ $i -lt {lines} ]; do echo out-$i; i=$((i+1)); done"
            )
        };
        let executor = AgentExecutor::new(&root)
            .unwrap()
            .with_read_page_bytes(1024)
            .with_command_log(logs.clone(), "step-7".into());
        let summary = executor.execute(&run_action(&command)).await.unwrap();
        let first_line = summary.lines().next().unwrap();
        assert!(first_line.contains("exit status:"), "{first_line}");
        assert!(first_line.contains("succeeded"), "{first_line}");
        assert!(summary.contains("log id: step-7"), "{summary}");
        assert!(summary.contains("out-0"), "{summary}");
        assert!(summary.contains(&format!("out-{}", lines - 1)), "{summary}");
        assert!(summary.contains("err-line"), "{summary}");
        assert!(summary.len() <= 1700, "summary too long: {}", summary.len());
        assert!(!summary.contains(&logs.to_string_lossy().to_string()));

        let stdout_log = logs.join("step-7.stdout.log");
        let stderr_log = logs.join("step-7.stderr.log");
        assert!(stdout_log.is_file());
        assert!(stderr_log.is_file());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&logs).unwrap().permissions().mode() & 0o777,
                0o700
            );
            assert_eq!(
                fs::metadata(&stdout_log).unwrap().permissions().mode() & 0o777,
                0o600
            );
            assert_eq!(
                fs::metadata(&stderr_log).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }

        let read = |stream: &str, offset: usize| AgentAction {
            name: "read_command_output".into(),
            arguments: json!({
                "id": "step-7",
                "stream": stream,
                "offset_bytes": offset
            })
            .to_string(),
        };
        let mut offset = 0usize;
        let mut assembled = String::new();
        loop {
            let page = executor.execute(&read("stdout", offset)).await.unwrap();
            if let Some((header, body)) = page.split_once('\n')
                && header
                    .starts_with("[Partial file. Continue with read_command_output offset_bytes=")
            {
                let marker = format!("offset_bytes={}]", offset + body.len());
                assert!(header.ends_with(&marker), "{header}");
                assert!(body.len() <= 1024);
                assembled.push_str(body);
                offset += body.len();
                continue;
            }
            assembled.push_str(&page);
            break;
        }
        let newline = if cfg!(windows) { "\r\n" } else { "\n" };
        let expected: String = (0..lines).map(|i| format!("out-{i}{newline}")).collect();
        assert_eq!(assembled, expected);
        assert_eq!(fs::read_to_string(&stdout_log).unwrap(), expected);

        let stderr_page = executor.execute(&read("stderr", 0)).await.unwrap();
        assert_eq!(stderr_page.trim(), "err-line");
        cleanup_path(&root);
        cleanup_path(&logs);
    }

    #[tokio::test]
    async fn command_output_tool_blocks_traversal_and_requires_configuration() {
        let root = project("log-traversal");
        let logs = outside_path(&root, "log-traversal-dir");
        let outside = outside_path(&root, "log-traversal-outside");
        let link_dir = outside_path(&root, "log-traversal-link");
        cleanup_path(&logs);
        cleanup_path(&outside);
        cleanup_path(&link_dir);
        fs::create_dir_all(&logs).unwrap();
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("secret.stdout.log"), "outside-secret").unwrap();

        let read = |id: &str, stream: &str| AgentAction {
            name: "read_command_output".into(),
            arguments: json!({"id": id, "stream": stream}).to_string(),
        };
        assert!(read("step-1", "stdout").is_read_only());
        let unconfigured = AgentExecutor::new(&root).unwrap();
        assert!(
            unconfigured
                .execute(&read("step-1", "stdout"))
                .await
                .is_err()
        );

        fs::write(logs.join("step-1.stdout.log"), "ok").unwrap();
        let executor = AgentExecutor::new(&root)
            .unwrap()
            .with_command_log(logs.clone(), "step-1".into());
        assert_eq!(
            executor.execute(&read("step-1", "stdout")).await.unwrap(),
            "ok"
        );
        let long_valid = "a".repeat(64);
        let long_invalid = "a".repeat(65);
        for id in [
            "../secret",
            "a/b",
            "a\\b",
            "..",
            ".",
            "step 1",
            "step.1",
            "",
            long_valid.as_str(),
            long_invalid.as_str(),
        ] {
            assert!(
                executor.execute(&read(id, "stdout")).await.is_err(),
                "allowed id {id}"
            );
        }
        assert!(executor.execute(&read("step-1", "both")).await.is_err());
        assert!(executor.execute(&read("missing", "stdout")).await.is_err());

        let file_link = logs.join("step-link.stdout.log");
        if symlink_created(
            create_file_symlink(&outside.join("secret.stdout.log"), &file_link),
            "a command log file symlink",
        ) {
            assert!(
                executor
                    .execute(&read("step-link", "stdout"))
                    .await
                    .is_err()
            );
            assert_eq!(
                fs::read_to_string(outside.join("secret.stdout.log")).unwrap(),
                "outside-secret"
            );
        }

        if symlink_created(
            create_dir_symlink(&logs, &link_dir),
            "a command log directory symlink",
        ) {
            let linked = AgentExecutor::new(&root)
                .unwrap()
                .with_command_log(link_dir.clone(), "step-1".into());
            assert!(linked.execute(&read("step-1", "stdout")).await.is_err());
            let summary = linked.execute(&run_action("echo hi")).await.unwrap();
            assert!(summary.contains("capture failed"), "{summary}");
            assert!(summary.len() <= 1700);
            let _ = fs::remove_dir(&link_dir);
            let _ = fs::remove_file(&link_dir);
        }

        let bad = AgentExecutor::new(&root)
            .unwrap()
            .with_command_log(logs.clone(), "../bad".into());
        let summary = bad.execute(&run_action("echo hi")).await.unwrap();
        assert!(summary.contains("capture failed"), "{summary}");
        assert!(summary.contains("invalid command log id"), "{summary}");
        assert!(!summary.contains(".."), "{summary}");
        assert!(summary.len() <= 1700);

        cleanup_path(&root);
        cleanup_path(&logs);
        cleanup_path(&outside);
        cleanup_path(&link_dir);
    }

    #[tokio::test]
    async fn command_log_summary_is_bounded_and_reports_status_and_failures() {
        let root = project("log-summary");
        let logs = outside_path(&root, "log-summary-dir");
        let dup_dir = outside_path(&root, "log-dup-dir");
        cleanup_path(&logs);
        cleanup_path(&dup_dir);
        let fail_command = if cfg!(windows) {
            "echo stdout-ok & echo stderr-boom 1>&2 & exit 3"
        } else {
            "echo stdout-ok; echo stderr-boom >&2; exit 3"
        };
        let executor = AgentExecutor::new(&root)
            .unwrap()
            .with_command_log(logs.clone(), "step-fail".into());
        let summary = executor.execute(&run_action(fail_command)).await.unwrap();
        let first_line = summary.lines().next().unwrap();
        assert!(first_line.contains("failed"), "{first_line}");
        assert!(first_line.contains("exit status: 3"), "{first_line}");
        assert!(summary.contains("log id: step-fail"), "{summary}");
        assert!(summary.contains("stdout-ok"), "{summary}");
        assert!(summary.contains("stderr-boom"), "{summary}");
        assert!(summary.len() <= 1700, "summary too long: {}", summary.len());
        assert!(!summary.contains(&logs.to_string_lossy().to_string()));

        let ok_executor = AgentExecutor::new(&root)
            .unwrap()
            .with_command_log(logs.clone(), "step-ok".into());
        let ok_summary = ok_executor.execute(&run_action("echo ok")).await.unwrap();
        let ok_first = ok_summary.lines().next().unwrap();
        assert!(ok_first.contains("succeeded"), "{ok_first}");
        assert!(ok_first.contains("exit status: 0"), "{ok_first}");

        let lines = 2000usize;
        let both = if cfg!(windows) {
            format!(
                "(for /l %i in (0,1,{last}) do @echo out-%i) & (for /l %i in (0,1,{last}) do @echo err-%i 1>&2)",
                last = lines - 1
            )
        } else {
            format!(
                "i=0; while [ $i -lt {lines} ]; do echo out-$i; i=$((i+1)); done; i=0; while [ $i -lt {lines} ]; do echo err-$i >&2; i=$((i+1)); done"
            )
        };
        let large_executor = AgentExecutor::new(&root)
            .unwrap()
            .with_command_log(logs.clone(), "step-large".into());
        let large = large_executor.execute(&run_action(&both)).await.unwrap();
        assert!(large.len() <= 1700, "summary too long: {}", large.len());
        assert!(large.contains("out-0"), "{large}");
        assert!(large.contains(&format!("out-{}", lines - 1)), "{large}");
        assert!(large.contains("err-0"), "{large}");
        assert!(large.contains(&format!("err-{}", lines - 1)), "{large}");
        let large_first = large.lines().next().unwrap();
        assert!(
            large_first.contains("succeeded") && large_first.contains("exit status: 0"),
            "{large_first}"
        );

        fs::create_dir_all(&dup_dir).unwrap();
        let dup_log = dup_dir.join("step-dup.stdout.log");
        fs::write(&dup_log, "keep-me").unwrap();
        let dup_executor = AgentExecutor::new(&root)
            .unwrap()
            .with_command_log(dup_dir.clone(), "step-dup".into());
        let dup_summary = dup_executor.execute(&run_action("echo hi")).await.unwrap();
        assert!(dup_summary.contains("capture failed"), "{dup_summary}");
        assert!(dup_summary.len() <= 1700);
        assert_eq!(fs::read_to_string(&dup_log).unwrap(), "keep-me");

        cleanup_path(&root);
        cleanup_path(&logs);
        cleanup_path(&dup_dir);
    }

    #[test]
    fn command_log_limit_marks_incomplete_and_summary_reports_it() {
        let root = project("log-limit");
        let logs = outside_path(&root, "log-limit-dir");
        cleanup_path(&logs);
        let config = output::CommandLogConfig {
            directory: logs.clone(),
            id: "step-limit".into(),
        };
        let mut sink = output::open_log_sink(&config, "stdout").unwrap();
        let chunk = vec![b'a'; 64 * 1024];
        let mut pushed = 0usize;
        while pushed <= output::COMMAND_LOG_LIMIT as usize + chunk.len() {
            sink.write(&chunk).unwrap();
            pushed += chunk.len();
        }
        drop(sink);
        let log_path = logs.join("step-limit.stdout.log");
        assert_eq!(
            fs::metadata(&log_path).unwrap().len(),
            output::COMMAND_LOG_LIMIT
        );
        let bytes = fs::read(&log_path).unwrap();
        assert!(bytes.ends_with(b"remaining output was drained]\n"));
        assert!(
            String::from_utf8_lossy(&bytes[bytes.len() - 128..]).contains("truncated at 16 MiB")
        );

        let mut summary = output::StreamSummary::default();
        while summary.total <= output::COMMAND_LOG_LIMIT {
            summary.push(&chunk);
        }
        let stderr = output::StreamSummary::default();
        let out = output::build_command_summary(
            "step-limit",
            "Command succeeded (exit status: 0).",
            &summary,
            &stderr,
            &[],
        );
        assert!(out.contains("stdout log incomplete"), "{out}");
        assert!(out.contains("incomplete"), "{out}");
        assert!(out.len() <= 1700);
        cleanup_path(&logs);
        cleanup_path(&root);
    }

    #[test]
    fn clear_command_logs_removes_only_controlled_files_and_refuses_symlinks() {
        let root = project("clear-logs");
        let logs = outside_path(&root, "clear-logs-dir");
        let link = outside_path(&root, "clear-logs-link");
        cleanup_path(&logs);
        cleanup_path(&link);
        fs::create_dir_all(logs.join("nested.stdout.log")).unwrap();
        fs::write(logs.join("step-1.stdout.log"), "a").unwrap();
        fs::write(logs.join("step-2.stderr.log"), "b").unwrap();
        fs::write(logs.join("keep.txt"), "keep").unwrap();
        fs::write(logs.join("other.log"), "keep").unwrap();
        fs::write(logs.join("step-3.stdout.log.tmp"), "keep").unwrap();
        fs::write(logs.join("bad.name.stdout.log"), "keep").unwrap();
        fs::write(
            logs.join("nested.stdout.log").join("step-4.stdout.log"),
            "nested",
        )
        .unwrap();

        clear_command_logs(&logs).unwrap();
        assert!(!logs.join("step-1.stdout.log").exists());
        assert!(!logs.join("step-2.stderr.log").exists());
        assert_eq!(fs::read_to_string(logs.join("keep.txt")).unwrap(), "keep");
        assert_eq!(fs::read_to_string(logs.join("other.log")).unwrap(), "keep");
        assert_eq!(
            fs::read_to_string(logs.join("step-3.stdout.log.tmp")).unwrap(),
            "keep"
        );
        assert_eq!(
            fs::read_to_string(logs.join("bad.name.stdout.log")).unwrap(),
            "keep"
        );
        assert_eq!(
            fs::read_to_string(logs.join("nested.stdout.log").join("step-4.stdout.log")).unwrap(),
            "nested"
        );
        assert!(logs.join("nested.stdout.log").is_dir());
        clear_command_logs(&outside_path(&root, "missing-logs")).unwrap();

        let file_link = logs.join("step-6.stdout.log");
        if symlink_created(
            create_file_symlink(&logs.join("keep.txt"), &file_link),
            "a controlled-name log symlink",
        ) {
            clear_command_logs(&logs).unwrap();
            assert_eq!(fs::read_to_string(logs.join("keep.txt")).unwrap(), "keep");
            let _ = fs::remove_file(&file_link);
        }

        if symlink_created(create_dir_symlink(&logs, &link), "a log directory symlink") {
            fs::write(logs.join("step-5.stdout.log"), "x").unwrap();
            assert!(clear_command_logs(&link).is_err());
            assert_eq!(
                fs::read_to_string(logs.join("step-5.stdout.log")).unwrap(),
                "x"
            );
            let _ = fs::remove_dir(&link);
            let _ = fs::remove_file(&link);
        }
        cleanup_path(&logs);
        cleanup_path(&root);
    }

    fn project(name: &str) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("aircode-agent-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("src")).unwrap();
        fs::write(root.join("src/main.rs"), "fn main() {}\n").unwrap();
        root
    }

    fn outside_path(root: &Path, name: &str) -> PathBuf {
        root.parent().unwrap().join(format!(
            "{}-{name}",
            root.file_name().unwrap().to_string_lossy()
        ))
    }

    fn cleanup_path(path: &Path) {
        let _ = fs::remove_dir_all(path);
        let _ = fs::remove_file(path);
    }

    fn read_action(path: &Path) -> AgentAction {
        AgentAction {
            name: "read_file".into(),
            arguments: serde_json::json!({"path": path.to_string_lossy()}).to_string(),
        }
    }

    fn write_action(path: &Path, content: &str) -> AgentAction {
        AgentAction {
            name: "write_file".into(),
            arguments: serde_json::json!({
                "path": path.to_string_lossy(),
                "content": content
            })
            .to_string(),
        }
    }

    fn run_action(command: &str) -> AgentAction {
        AgentAction {
            name: "run_command".into(),
            arguments: json!({"command": command}).to_string(),
        }
    }

    fn delete_action(path: &Path) -> AgentAction {
        AgentAction {
            name: "delete_file".into(),
            arguments: serde_json::json!({"path": path.to_string_lossy()}).to_string(),
        }
    }

    fn create_file_symlink(target: &Path, link: &Path) -> io::Result<()> {
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(target, link)
        }
        #[cfg(windows)]
        {
            std::os::windows::fs::symlink_file(target, link)
        }
        #[cfg(not(any(unix, windows)))]
        {
            Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "symbolic links are unsupported on this platform",
            ))
        }
    }

    fn create_dir_symlink(target: &Path, link: &Path) -> io::Result<()> {
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(target, link)
        }
        #[cfg(windows)]
        {
            std::os::windows::fs::symlink_dir(target, link)
        }
        #[cfg(not(any(unix, windows)))]
        {
            Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "symbolic links are unsupported on this platform",
            ))
        }
    }

    fn symlink_created(result: io::Result<()>, context: &str) -> bool {
        match result {
            Ok(()) => true,
            Err(error)
                if cfg!(windows)
                    && (error.kind() == io::ErrorKind::PermissionDenied
                        || error.raw_os_error() == Some(1314)) =>
            {
                eprintln!(
                    "Windows denied symlink creation for {context}: {error}; \
                     skipping only this symlink-specific assertion"
                );
                false
            }
            Err(error) => panic!("Could not create symlink for {context}: {error}"),
        }
    }

    #[test]
    fn permission_modes_match_the_matrix() {
        let read = AgentAction {
            name: "read_file".into(),
            arguments: "{}".into(),
        };
        let write = AgentAction {
            name: "write_file".into(),
            arguments: "{}".into(),
        };
        assert!(PermissionMode::AskEvery.requires_approval(&read));
        assert!(!PermissionMode::AskImportant.requires_approval(&read));
        assert!(PermissionMode::AskImportant.requires_approval(&write));
        assert!(!PermissionMode::FullAccess.requires_approval(&write));
    }

    #[tokio::test]
    async fn sandbox_allows_project_and_blocks_escape_and_secrets() {
        let root = project("sandbox");
        let executor = AgentExecutor::new(&root).unwrap();
        let read = AgentAction {
            name: "read_file".into(),
            arguments: "{\"path\":\"src/main.rs\"}".into(),
        };
        assert!(executor.execute(&read).await.unwrap().contains("fn main"));

        for path in [
            "../outside.txt",
            ".env",
            ".env.production",
            "src/.env.local",
            ".git/config",
            "src/private.pem",
        ] {
            let action = AgentAction {
                name: "read_file".into(),
                arguments: format!("{{\"path\":\"{path}\"}}"),
            };
            assert!(executor.execute(&action).await.is_err(), "allowed {path}");
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn protected_parent_directory_does_not_block_project() {
        let root = project("parent").join("target");
        fs::create_dir_all(root.join("src")).unwrap();
        fs::write(root.join("src/main.rs"), "fn main() {}\n").unwrap();
        let executor = AgentExecutor::new(&root).unwrap();
        let action = AgentAction {
            name: "write_file".into(),
            arguments: "{\"path\":\"src/main.rs\",\"content\":\"fn updated() {}\\n\"}".into(),
        };
        executor.execute(&action).await.unwrap();
        assert!(
            fs::read_to_string(root.join("src/main.rs"))
                .unwrap()
                .contains("updated")
        );
        fs::remove_dir_all(root.parent().unwrap()).unwrap();
    }

    #[tokio::test]
    async fn write_move_and_delete_stay_in_sandbox() {
        let root = project("write");
        let executor = AgentExecutor::new(&root).unwrap();
        let write = AgentAction {
            name: "write_file".into(),
            arguments: "{\"path\":\"src/new.rs\",\"content\":\"pub fn new() {}\\n\"}".into(),
        };
        executor.execute(&write).await.unwrap();
        let rename = AgentAction {
            name: "move_file".into(),
            arguments: "{\"from\":\"src/new.rs\",\"to\":\"src/renamed.rs\"}".into(),
        };
        executor.execute(&rename).await.unwrap();
        let delete = AgentAction {
            name: "delete_file".into(),
            arguments: "{\"path\":\"src/renamed.rs\"}".into(),
        };
        executor.execute(&delete).await.unwrap();
        assert!(!root.join("src/renamed.rs").exists());
        fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn search_resolves_paths_relative_to_project_root() {
        let root = project("search");
        let executor = AgentExecutor::new(&root).unwrap();
        let action = AgentAction {
            name: "search_text".into(),
            arguments: "{\"query\":\"main\",\"path\":\"src\"}".into(),
        };
        let result = executor.execute(&action).await.unwrap();
        let expected = format!("{}:1", Path::new("src").join("main.rs").display());
        assert!(result.contains(&expected), "{result}");
        fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn command_can_be_cancelled() {
        let root = project("cancel");
        let executor = AgentExecutor::new(&root).unwrap();
        let action = AgentAction {
            name: "run_command".into(),
            arguments: if cfg!(windows) {
                "{\"command\":\"for /l %i in (1,1,100000000) do @set x=%i\"}".into()
            } else {
                "{\"command\":\"sleep 10\"}".into()
            },
        };
        let cancel = tokio_util::sync::CancellationToken::new();
        let task = tokio::spawn({
            let cancel = cancel.clone();
            async move { executor.execute_with_cancel(&action, &cancel).await }
        });
        tokio::time::sleep(Duration::from_millis(100)).await;
        cancel.cancel();
        let result = tokio::time::timeout(Duration::from_secs(2), task)
            .await
            .expect("cancellation did not finish promptly")
            .unwrap();
        assert_eq!(result.unwrap_err(), "Command cancelled by user");
        for attempt in 0..40 {
            if fs::remove_dir_all(&root).is_ok() {
                return;
            }
            assert!(attempt < 39, "command still holds the project directory");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    #[tokio::test]
    async fn project_check_runs_in_project_root_with_no_shell() {
        let root = project("check-root");
        fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"aircode-check\"\nversion = \"0.0.1\"\nedition = \"2021\"\n",
        )
        .unwrap();
        let executor = AgentExecutor::new(&root).unwrap().with_project_checks();
        let result = executor.execute(&run_action("cargo check")).await.unwrap();
        assert!(result.starts_with("Command succeeded ("), "{result}");
        assert!(root.join("Cargo.lock").exists());
        cleanup_path(&root);
    }

    #[tokio::test]
    async fn project_checks_mode_refuses_unlisted_commands_without_shell() {
        let root = project("project-checks-refusal");
        assert!(!AgentExecutor::new(&root).unwrap().project_checks);
        let executor = AgentExecutor::new(&root).unwrap().with_project_checks();
        for command in [
            "echo should-not-run",
            "cargo test; echo shell",
            "git status --short && echo shell",
            "flutter.bat test",
        ] {
            let error = executor.execute(&run_action(command)).await.unwrap_err();
            assert_eq!(error, "Command is not an allowed project check");
        }
        cleanup_path(&root);
    }

    #[test]
    fn output_capture_is_bounded_and_reports_truncation() {
        let mut output = CapturedOutput::default();
        output.push(&vec![b'a'; MAX_COMMAND_OUTPUT_BYTES + 500]);
        assert_eq!(output.bytes.len(), MAX_COMMAND_OUTPUT_BYTES);
        assert!(output.truncated);
        assert_eq!(output.total, MAX_COMMAND_OUTPUT_BYTES + 500);
        let text = output.text();
        assert!(text.contains("output truncated"));
    }

    #[test]
    fn command_timeout_is_longer_than_the_old_fixed_limit_and_still_bounded() {
        assert_eq!(
            command_timeout("{\"command\":\"echo ok\"}").unwrap(),
            DEFAULT_COMMAND_TIMEOUT
        );
        assert_eq!(
            command_timeout("{\"command\":\"echo ok\",\"timeout_seconds\":300}").unwrap(),
            Duration::from_secs(300)
        );
        assert_eq!(
            command_timeout("{\"command\":\"echo ok\",\"timeout_seconds\":99999}").unwrap(),
            Duration::from_secs(MAX_COMMAND_TIMEOUT_SECS)
        );
    }

    #[tokio::test]
    async fn timed_out_command_is_stopped_and_releases_the_project() {
        let root = project("timeout");
        let executor = AgentExecutor::new(&root).unwrap();
        let action = AgentAction {
            name: "run_command".into(),
            arguments: if cfg!(windows) {
                "{\"command\":\"ping 127.0.0.1 -n 30 >NUL\",\"timeout_seconds\":1}".into()
            } else {
                "{\"command\":\"sleep 30\",\"timeout_seconds\":1}".into()
            },
        };
        let started = std::time::Instant::now();
        let error = executor.execute(&action).await.unwrap_err();
        assert!(error.contains("timed out"), "{error}");
        assert!(started.elapsed() < Duration::from_secs(8));
        for attempt in 0..40 {
            if fs::remove_dir_all(&root).is_ok() {
                return;
            }
            assert!(attempt < 39, "timed-out command still holds the project");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    #[tokio::test]
    async fn symlink_to_outside_cannot_be_read_written_diffed_or_deleted() {
        let root = project("symlink-target");
        let outside = outside_path(&root, "target.txt");
        cleanup_path(&outside);
        fs::write(&outside, "outside-original").unwrap();
        let link = root.join("link.txt");
        if !symlink_created(
            create_file_symlink(&outside, &link),
            "a file outside the project",
        ) {
            cleanup_path(&root);
            cleanup_path(&outside);
            return;
        }
        let executor = AgentExecutor::new(&root).unwrap();
        assert!(executor.execute(&read_action(&link)).await.is_err());
        assert!(executor.execute(&delete_action(&link)).await.is_err());
        assert!(executor.diff(&link.to_string_lossy(), "changed").is_err());
        assert!(
            executor
                .execute(&write_action(&link, "changed"))
                .await
                .is_err()
        );
        assert_eq!(fs::read_to_string(&outside).unwrap(), "outside-original");
        cleanup_path(&root);
        cleanup_path(&outside);
    }

    #[tokio::test]
    async fn dangling_symlink_is_blocked() {
        let root = project("dangling-symlink");
        let missing_target = root.join("missing-target.txt");
        let link = root.join("dangling.txt");
        if !symlink_created(
            create_file_symlink(&missing_target, &link),
            "a dangling file link",
        ) {
            cleanup_path(&root);
            return;
        }
        let executor = AgentExecutor::new(&root).unwrap();
        assert!(executor.execute(&read_action(&link)).await.is_err());
        assert!(
            executor
                .execute(&write_action(&link, "created"))
                .await
                .is_err()
        );
        assert!(executor.diff(&link.to_string_lossy(), "created").is_err());
        assert!(executor.execute(&delete_action(&link)).await.is_err());
        assert!(!missing_target.exists());
        cleanup_path(&root);
    }

    #[tokio::test]
    async fn symlinked_ancestor_outside_project_is_blocked() {
        let root = project("symlink-ancestor");
        let outside = outside_path(&root, "outside-dir");
        cleanup_path(&outside);
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("secret.txt"), "outside-secret").unwrap();
        let link = root.join("linked-dir");
        if !symlink_created(
            create_dir_symlink(&outside, &link),
            "a directory outside the project",
        ) {
            cleanup_path(&root);
            cleanup_path(&outside);
            return;
        }
        let executor = AgentExecutor::new(&root).unwrap();
        assert!(
            executor
                .execute(&read_action(&link.join("secret.txt")))
                .await
                .is_err()
        );
        assert!(
            executor
                .execute(&write_action(&link.join("new.txt"), "new"))
                .await
                .is_err()
        );
        assert_eq!(
            fs::read_to_string(outside.join("secret.txt")).unwrap(),
            "outside-secret"
        );
        assert!(!outside.join("new.txt").exists());
        cleanup_path(&root);
        cleanup_path(&outside);
    }

    #[tokio::test]
    async fn protected_env_target_is_blocked_through_alias() {
        let root = project("protected-alias");
        let env = root.join(".env");
        fs::write(&env, "TOKEN=secret\n").unwrap();
        let alias = root.join("alias.txt");
        if !symlink_created(create_file_symlink(&env, &alias), "a protected .env file") {
            cleanup_path(&root);
            return;
        }
        let executor = AgentExecutor::new(&root).unwrap();
        assert!(executor.execute(&read_action(&alias)).await.is_err());
        assert!(
            executor
                .execute(&write_action(&alias, "TOKEN=changed\n"))
                .await
                .is_err()
        );
        assert!(
            executor
                .diff(&alias.to_string_lossy(), "TOKEN=changed\n")
                .is_err()
        );
        assert_eq!(fs::read_to_string(&env).unwrap(), "TOKEN=secret\n");
        cleanup_path(&root);
    }

    #[tokio::test]
    async fn writing_a_hardlink_replaces_the_project_entry_only() {
        let root = project("hardlink");
        let outside = outside_path(&root, "hardlink-target.txt");
        cleanup_path(&outside);
        fs::write(&outside, "outside-original").unwrap();
        let linked = root.join("linked.txt");
        fs::hard_link(&outside, &linked).unwrap();
        let executor = AgentExecutor::new(&root).unwrap();
        executor
            .execute(&write_action(&linked, "project-replacement"))
            .await
            .unwrap();
        assert_eq!(fs::read_to_string(&linked).unwrap(), "project-replacement");
        assert_eq!(fs::read_to_string(&outside).unwrap(), "outside-original");
        cleanup_path(&root);
        cleanup_path(&outside);
    }

    #[tokio::test]
    async fn write_file_creates_nested_parent_directories_after_validation() {
        let root = project("nested-write");
        let executor = AgentExecutor::new(&root).unwrap();
        let target = root.join("src/generated/deep/foo.rs");
        executor
            .execute(&write_action(&target, "pub fn generated() {}\n"))
            .await
            .unwrap();
        assert_eq!(
            fs::read_to_string(&target).unwrap(),
            "pub fn generated() {}\n"
        );
        cleanup_path(&root);
    }

    #[tokio::test]
    async fn traversal_and_absolute_outside_paths_are_rejected() {
        let root = project("traversal");
        let executor = AgentExecutor::new(&root).unwrap();
        let traversal = Path::new("../escape.txt");
        assert!(
            executor
                .execute(&write_action(traversal, "escape"))
                .await
                .is_err()
        );
        let absolute = outside_path(&root, "absolute.txt");
        cleanup_path(&absolute);
        assert!(
            executor
                .execute(&write_action(&absolute, "escape"))
                .await
                .is_err()
        );
        assert!(executor.execute(&read_action(&absolute)).await.is_err());
        assert!(!absolute.exists());
        cleanup_path(&root);
    }

    #[tokio::test]
    async fn cancelled_write_does_not_modify_or_create_files() {
        let root = project("cancelled-write");
        let executor = AgentExecutor::new(&root).unwrap();
        let existing = root.join("src/main.rs");
        let original = fs::read_to_string(&existing).unwrap();
        let cancel = tokio_util::sync::CancellationToken::new();
        cancel.cancel();
        let error = executor
            .execute_with_cancel(&write_action(&existing, "changed"), &cancel)
            .await
            .unwrap_err();
        assert!(error.to_lowercase().contains("cancel"));
        assert_eq!(fs::read_to_string(&existing).unwrap(), original);
        let new_target = root.join("src/cancelled/new.txt");
        let error = executor
            .execute_with_cancel(&write_action(&new_target, "created"), &cancel)
            .await
            .unwrap_err();
        assert!(error.to_lowercase().contains("cancel"));
        assert!(!new_target.exists());
        assert!(!root.join("src/cancelled").exists());
        cleanup_path(&root);
    }

    #[tokio::test]
    async fn atomic_write_error_keeps_original_and_cleans_temporary_file() {
        let root = project("atomic-error");
        let executor = AgentExecutor::new(&root).unwrap();
        let original = fs::read_to_string(root.join("src/main.rs")).unwrap();
        let error = executor
            .execute(&write_action(&root.join("src"), "not a file"))
            .await
            .unwrap_err();
        assert!(!error.is_empty());
        assert_eq!(
            fs::read_to_string(root.join("src/main.rs")).unwrap(),
            original
        );
        let leftovers: Vec<_> = fs::read_dir(&root)
            .unwrap()
            .filter_map(Result::ok)
            .filter(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with(".aircode-write-")
            })
            .collect();
        assert!(
            leftovers.is_empty(),
            "temporary files remain: {leftovers:?}"
        );
        cleanup_path(&root);
    }

    #[cfg(windows)]
    #[test]
    fn windows_commands_use_hidden_normalised_cwd_and_unc_fallback() {
        assert_eq!(CREATE_NO_WINDOW, 0x0800_0000);
        assert_eq!(
            windows_shell_path(Path::new(r"\\?\D:\project")).unwrap(),
            PathBuf::from(r"D:\project")
        );
        assert_eq!(
            windows_shell_path(Path::new(r"\\?\UNC\server\share\project")).unwrap(),
            PathBuf::from(r"\\server\share\project")
        );
        let (drive, cwd) = shell_command("echo ok", Path::new(r"\\?\D:\project")).unwrap();
        assert_eq!(cwd, PathBuf::from(r"D:\project"));
        let program = drive
            .as_std()
            .get_program()
            .to_string_lossy()
            .to_lowercase();
        assert!(program.contains("cmd"));

        let (unc, local) =
            shell_command("echo ok", Path::new(r"\\?\UNC\server\share\project")).unwrap();
        assert!(!local.to_string_lossy().starts_with(r"\\"));
        assert_eq!(
            unc.as_std().get_program().to_string_lossy().to_lowercase(),
            "powershell.exe"
        );
    }
}
