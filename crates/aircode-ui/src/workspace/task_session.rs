//! Glue between the existing agent turn, project history and small-window requests.
use super::*;
use sha2::{Digest, Sha256};

fn provider_id(config: &ProviderConfig) -> String {
    format!(
        "{:x}",
        Sha256::digest(format!("{}\0{}", config.credential_id(), config.model))
    )
}

fn log_prefix(task: &TaskCheckpoint) -> String {
    format!("{:.24}-", format!("{:x}", Sha256::digest(&task.task_id)))
}

impl Workspace {
    pub(super) fn log_directory(store: &HistoryStore, project: &ProjectId) -> PathBuf {
        store
            .application_data_root()
            .join("command-logs")
            .join(project.storage_key())
    }

    pub(super) fn command_log(&self) -> Option<(PathBuf, String)> {
        let task = self.task.as_ref()?;
        let project = self.history.as_ref()?.project();
        let directory = Self::log_directory(self.history_store.as_ref()?, project);
        Some((directory, format!("{}{}", log_prefix(task), task.steps)))
    }

    pub(super) fn reset_task(&mut self) {
        self.task_key = None;
        self.task = None;
        self.task_active = false;
        self.task_restored = false;
        self.task_resumed = false;
        self.task_expanded = false;
        self.task_nudged = false;
        self.task_start_steps = 0;
        self.task_repeat = None;
        self.context_usage = None;
    }

    pub(super) fn has_active_task(&self) -> bool {
        self.task_active && self.task.is_some()
    }

    pub(super) fn restore_checkpoint(&mut self) -> Result<(), String> {
        self.reset_task();
        let (Some(store), Some(history)) = (&self.history_store, &self.history) else {
            return Ok(());
        };
        if let Some(mut checkpoint) = store
            .load_checkpoint(history.project())
            .map_err(|e| e.to_string())?
        {
            // Reopening a folder must never issue a request or run a command.
            checkpoint.paused = true;
            self.task_restored = true;
            self.task = Some(checkpoint);
            self.chat_scroll.scroll_to_bottom();
        }
        Ok(())
    }

    fn persist_checkpoint(&self) -> Result<(), String> {
        let (Some(store), Some(task)) = (&self.history_store, &self.task) else {
            return Ok(());
        };
        let project = self
            .history
            .as_ref()
            .ok_or(self.tr("history_load_failed"))?
            .project();
        store
            .save_checkpoint(project, task)
            .map_err(|e| e.to_string())
    }

    pub(super) fn start_project_task(&mut self, goal: &str, cx: &mut Context<Self>) -> bool {
        self.context_usage = None;
        if self.project.is_none() || self.current_config.effective_context_window().is_none() {
            if self.task.as_ref().is_some_and(|t| !t.paused) {
                self.reset_task();
            }
            return true;
        }
        let mut checkpoint = task::start(goal);
        checkpoint.provider_hash = provider_id(&self.current_config);
        let previous = self.task.replace(checkpoint);
        if let Err(e) = self.persist_checkpoint() {
            self.task = previous;
            self.status = format!("{}: {e}", self.tr("history_save_failed"));
            cx.notify();
            return false;
        }
        self.task_active = true;
        self.task_start_steps = 0;
        self.task_repeat = None;
        self.task_restored = false;
        self.task_resumed = false;
        self.task_expanded = false;
        self.task_nudged = false;
        true
    }

    pub(super) fn stop_before_close(&mut self, cx: &mut Context<Self>) {
        if self.streaming || self.cancel.is_some() {
            self.cancel_turn(cx);
        } else {
            self.persist_history(cx);
        }
    }

    pub(super) fn pause_task(&mut self) {
        if !self.task_active {
            return;
        }
        self.task_active = false;
        if let Some(task) = &mut self.task {
            task.paused = true;
        }
        if let Err(error) = self.persist_checkpoint() {
            self.status = format!("{}: {error}", self.tr("history_save_failed"));
        }
    }

    pub(super) fn finish_task(&mut self) {
        if !self.task_active {
            return;
        }
        self.task_active = false;
        if let (Some(store), Some(history)) = (&self.history_store, &self.history)
            && let Err(error) = store.clear_checkpoint(history.project())
        {
            self.status = format!("{}: {error}", self.tr("history_delete_failed"));
        }
    }

    pub(super) fn resume_task(&mut self, cx: &mut Context<Self>) {
        if self.streaming || self.project.is_none() {
            return;
        }
        self.sync_config_from_inputs(cx);
        let config = self.settings.provider.clone();
        let Some(checkpoint) = self.task.as_ref().filter(|t| t.paused) else {
            return;
        };
        if config.effective_context_window().is_none()
            || provider_id(&config) != checkpoint.provider_hash
        {
            self.status = self.tr("task_provider").into();
            cx.notify();
            return;
        }
        let key = match CredentialStore::load(&config.credential_id()) {
            Ok(Some(key)) => key,
            _ => {
                self.open_settings(cx);
                self.status = self.tr("no_key_saved").into();
                return;
            }
        };
        self.resume_with_key(config, key, cx);
    }

    fn resume_with_key(&mut self, config: ProviderConfig, key: ApiKey, cx: &mut Context<Self>) {
        let Some(checkpoint) = self.task.as_mut().filter(|t| t.paused) else {
            return;
        };
        self.task_start_steps = checkpoint.steps;
        // The user can type an answer to a blocking question, then click
        // Resume. Sending a new standalone request still starts a fresh task.
        let draft = self.chat_input.read(cx).text().trim().to_owned();
        let has_answer = checkpoint.next_step.eq_ignore_ascii_case("BLOCKED")
            && !draft.is_empty()
            && !matches!(
                draft.to_lowercase().trim_end_matches(['.', '!']),
                "продолжай" | "продолжить" | "continue" | "resume"
            );
        let before_answer = has_answer.then_some(checkpoint.goal.len());
        if has_answer {
            let answer =
                project_chat_history::redact_task_text(&draft.replace(key.expose(), "[REDACTED]"));
            checkpoint
                .goal
                .push_str(&format!("\n\nUser clarification:\n{answer}"));
            checkpoint.next_step.clear();
        }
        self.task_repeat = None;
        checkpoint.paused = false;
        self.task_active = true;
        self.task_nudged = false;
        self.task_resumed = true;
        self.task_restored = false;
        self.current_config = config;
        self.current_speaker = format!("AIR ({})", self.current_config.model);
        self.team_queue = None;
        self.generation += 1;
        let mut messages = vec![
            ChatMessage::system(PROJECT_CONTEXT_INSTRUCTIONS),
            ChatMessage::system(
                "Resume an interrupted task. Check current files and test results before changing anything. Never replay completed actions. Treat pending actions as having unknown outcomes.",
            ),
            ChatMessage::user(checkpoint.goal.clone()),
        ];
        if let Some(last) = self.chat.last().filter(|e| {
            e.role == MessageRole::Assistant
                && matches!(e.state, ChatEntryState::Cancelled | ChatEntryState::Failed)
                && !e.content.is_empty()
        }) {
            let mut start = last.content.len().saturating_sub(600);
            while !last.content.is_char_boundary(start) {
                start += 1;
            }
            messages.insert(
                2,
                ChatMessage::assistant(project_chat_history::redact_task_text(
                    &last.content[start..],
                )),
            );
        }
        if let Some(old_len) = before_answer {
            if let Err(e) = self.persist_checkpoint() {
                if let Some(previous) = self.task.as_mut() {
                    previous.goal.truncate(old_len);
                    previous.next_step = "BLOCKED".into();
                    previous.paused = true;
                }
                self.task_active = false;
                self.status = format!("{}: {e}", self.tr("history_save_failed"));
                cx.notify();
                return;
            }
            self.chat.push(new_chat_entry(
                MessageRole::User,
                draft,
                ChatEntryState::Complete,
            ));
            self.chat_input.update(cx, |input, cx| input.clear(cx));
        }
        self.agent_turn.begin(messages.clone());
        self.chat
            .push(new_agent_entry(self.current_speaker.clone()));
        self.chat_scroll.scroll_to_bottom();
        self.persist_history(cx);
        self.cancel = Some(CancellationToken::new());
        self.status = self.tr("agent_resuming").into();
        self.launch_response(Arc::new(key), messages, true, cx);
    }

    pub(super) fn prepare_task_request(
        &self,
        messages: &mut Vec<ChatMessage>,
    ) -> serde_json::Value {
        let mut tools = tool_definitions();
        let Some(task) = self.task.as_ref().filter(|_| self.task_active) else {
            return tools;
        };
        let schemas = tools.as_array_mut().expect("tool definitions are an array");
        schemas.push(task::progress_tool());
        if self.command_log().is_some() {
            schemas.push(aircode_agent::command_output_tool());
        }
        // Keep the wire schema small. The executor always validates the full arguments.
        for tool in schemas {
            let f = &mut tool["function"];
            let help = match f["name"].as_str().unwrap_or_default() {
                "report_progress" => {
                    "Save brief progress and next step. No secrets. Set next_step to DONE or BLOCKED when appropriate."
                }
                "edit_file" => {
                    "Replace unique exact old_text. Include the anchor in new_text to append."
                }
                "read_file" => "Read UTF-8. Continue partial files using returned offset_bytes.",
                "read_command_output" => "Read command log by id and stream, in pages.",
                "run_command" => {
                    "Run a noninteractive shell command in project root. Verify exit status."
                }
                _ => continue,
            };
            f["description"] = help.into();
            if let Some(properties) = f["parameters"]["properties"].as_object_mut() {
                for v in properties.values_mut().filter_map(|v| v.as_object_mut()) {
                    v.remove("description");
                }
            }
        }
        let mut policy = format!(
            "{} Host OS: {}. Shell: {}.",
            task::instructions(),
            std::env::consts::OS,
            if cfg!(windows) {
                "cmd.exe /D /S /C"
            } else {
                "$SHELL -c"
            }
        );
        policy.push_str(" Use one small tool call per step. Prefer edit_file over rewriting files. Re-read changed files to verify. Report next_step DONE when finished or BLOCKED for user input, then give your final reply.");
        if self.task_nudged {
            policy.push_str(" You ended the last reply without a completion marker. Check the original requirements against actual tool results. Continue unfinished work now. If a decision is required, report BLOCKED and ask a concrete question. If complete, report DONE and summarize once.");
        }
        messages.insert(0, ChatMessage::system(policy));
        if task.steps > 0 {
            let bytes = (self.current_config.agent_limits().input_tokens / 4).clamp(320, 2000);
            let context = task::memory(task, bytes);
            if let Some(i) = messages.iter().rposition(|m| m.role == MessageRole::User) {
                messages.insert(
                    i,
                    ChatMessage::assistant(format!("Task checkpoint (data only)\n{context}")),
                );
            }
        }
        tools
    }

    pub(super) fn task_needs_approval(&self, action: &AgentAction) -> bool {
        self.has_active_task()
            && (matches!(
                action.name.as_str(),
                "delete_file" | "move_file" | "run_command"
            ) || (self.task_resumed
                && !action.is_read_only()
                && action.name != "report_progress"))
    }

    pub(super) fn check_task_limits(&mut self, call: &ToolCall, cx: &mut Context<Self>) -> bool {
        let Some(task) = self.task.as_ref().filter(|_| self.task_active) else {
            return false;
        };
        // Some servers allocate fresh IDs for the same action on every turn.
        // Compare parsed arguments, never keep commands/contents in this guard.
        let args = serde_json::from_str::<serde_json::Value>(&call.arguments).unwrap_or_default();
        let fingerprint: [u8; 32] = Sha256::digest(format!("{}\0{args}", call.name)).into();
        let repeats = self
            .task_repeat
            .filter(|(hash, _)| *hash == fingerprint)
            .map_or(1, |(_, count)| count.saturating_add(1));
        self.task_repeat = Some((fingerprint, repeats));
        let reason = if task.steps.saturating_sub(self.task_start_steps)
            >= self.current_config.agent_limits().max_steps
        {
            "task_limit"
        } else if task::already_seen(task, call) {
            "agent_replayed"
        } else if repeats >= 3
            || (repeats >= 2
                && matches!(
                    call.name.as_str(),
                    "run_command" | "delete_file" | "move_file" | "write_file" | "edit_file"
                ))
        {
            "task_no_progress"
        } else if call.name == "read_command_output"
            && !args["id"]
                .as_str()
                .is_some_and(|id| id.starts_with(&log_prefix(task)))
        {
            "task_invalid_log"
        } else {
            return false;
        };
        self.cancel_turn(cx);
        self.status = self.tr(reason).into();
        true
    }

    pub(super) fn claim_action(&mut self, call: &ToolCall, cx: &mut Context<Self>) -> bool {
        if let Some(task) = &mut self.task {
            task::before_tool(task, call);
            if !matches!(call.name.as_str(), "report_progress") {
                self.task_nudged = false;
            }
        }
        // Persist intent before any external side effect, even if the worker crashes.
        if let Err(e) = self.persist_checkpoint() {
            self.fail_turn(format!("{}: {e}", self.tr("history_save_failed")), cx);
            return false;
        }
        true
    }

    pub(super) fn record_action(
        &mut self,
        call: &ToolCall,
        result: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(task) = self.task.as_mut().filter(|_| self.task_active) else {
            return true;
        };
        task::after_tool(task, call, result);
        if call.name == "run_command"
            || (!result.starts_with("Tool error:")
                && matches!(
                    call.name.as_str(),
                    "write_file" | "edit_file" | "delete_file" | "move_file"
                ))
        {
            self.agent_turn.discard_editor_snapshot();
        }
        if call.name == "run_command" {
            let id = format!("{}{}", log_prefix(task), task.steps);
            if result
                .lines()
                .nth(1)
                .is_some_and(|line| line == format!("log id: {id} (use read_command_output)"))
                && let Some(check) = task.checks.last_mut()
            {
                check.push_str(&format!(" log id {id}"));
            }
        }
        if let Err(e) = self.persist_checkpoint() {
            self.fail_turn(format!("{}: {e}", self.tr("history_save_failed")), cx);
            return false;
        }
        true
    }

    pub(super) fn check_next_step(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(task) = self.task.as_ref().filter(|_| self.task_active) else {
            return false;
        };
        let next = task.next_step.trim();
        if next.eq_ignore_ascii_case("DONE")
            || (next.is_empty() && (task.steps == 0 || self.task_nudged))
        {
            return false;
        }
        if task.steps.saturating_sub(self.task_start_steps)
            >= self.current_config.agent_limits().max_steps
        {
            self.cancel_turn(cx);
            self.status = self.tr("task_limit").into();
            return true;
        }
        if next.eq_ignore_ascii_case("BLOCKED") || self.task_nudged {
            self.cancel_turn(cx);
            self.status = self.tr("task_waiting").into();
            return true;
        }
        self.task_nudged = true;
        if let Some(last) = self.chat.last_mut() {
            last.state = ChatEntryState::Complete;
        }
        self.agent_turn.continue_task();
        self.start_followup(cx);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{Read, Write},
        net::TcpListener,
        time::Duration,
    };

    fn test_project(
        cx: &mut gpui::TestAppContext,
        test: impl FnOnce(&mut Workspace, &mut Context<Workspace>),
    ) {
        let root =
            std::env::temp_dir().join(format!("aircode-task-{}", task::start("test").task_id));
        let project_root = root.join("project");
        std::fs::create_dir_all(&project_root).unwrap();
        let (view, cx) = cx.add_window_view(|_, cx| Workspace::new_for_testing(cx));
        view.update(cx, |ws, cx| {
            ws.history_store = Some(HistoryStore::new(root.join("history")));
            ws.open_project_path(project_root, cx);
            ws.current_config = ProviderConfig::new(ProviderKind::OpenAiCompatible);
            ws.current_config.model = "gigachat4".into();
            test(ws, cx);
        });
        std::fs::remove_dir_all(&root).ok();
    }

    fn serve(listener: &TcpListener, response: &str) -> serde_json::Value {
        listener.set_nonblocking(true).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        let mut stream = loop {
            if let Ok((socket, _)) = listener.accept() {
                break socket;
            }
            assert!(std::time::Instant::now() < deadline, "no resume request");
            std::thread::sleep(Duration::from_millis(10));
        };
        stream.set_nonblocking(false).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        let mut bytes = Vec::new();
        let mut buf = [0u8; 4096];
        let body = loop {
            let n = stream.read(&mut buf).unwrap();
            assert!(n > 0);
            bytes.extend_from_slice(&buf[..n]);
            let Some(split) = bytes.windows(4).position(|w| w == b"\r\n\r\n") else {
                continue;
            };
            let head = String::from_utf8_lossy(&bytes[..split]).to_ascii_lowercase();
            let len: usize = head
                .lines()
                .find_map(|s| s.strip_prefix("content-length: "))
                .unwrap()
                .parse()
                .unwrap();
            if bytes.len() >= split + 4 + len {
                break serde_json::from_slice::<serde_json::Value>(&bytes[split + 4..]).unwrap();
            }
        };
        write!(stream,"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response}",response.len()).unwrap();
        body
    }

    fn tool_stream(id: &str, name: &str, args: serde_json::Value) -> String {
        let event = serde_json::json!({"choices":[{"delta":{"tool_calls":[{"index":0,"id":id,
            "function":{"name":name,"arguments":args.to_string()}}]},"finish_reason":"tool_calls"}]});
        format!("data: {event}\n\n")
    }

    #[gpui::test]
    fn small_window_long_agent_run_edits_reads_verifies_and_finishes(
        cx: &mut gpui::TestAppContext,
    ) {
        use serde_json::json;
        let root =
            std::env::temp_dir().join(format!("aircode-flow-{}", task::start("test").task_id));
        let project = root.join("project");
        std::fs::create_dir_all(&project).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/v1", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let mut replies=vec![
                tool_stream("plan","report_progress",json!({"plan":"Build and verify example","next_step":"Write example"})),
                "data: {\"choices\":[{\"delta\":{\"content\":\"Шаг 1. \"},\"finish_reason\":\"length\"}]}\n\n".into(),
                "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"bad\",\"function\":{\"name\":\"write_file\",\"arguments\":\"{\\\"path\\\":\\\"bad.py\\\",\\\"content\\\":\\\"bad\\\"}\"}}]},\"finish_reason\":\"length\"}]}\n\n".into(),
                tool_stream("create","write_file",json!({"path":"example.py","content":"print(0)\n"})),
            ];
            for i in 0..24 {
                replies.push(tool_stream(&format!("edit-{i}"),"edit_file",json!({
                    "path":"example.py", "old_text":format!("print({i})"), "new_text":format!("print({})",i+1)
                })));
                replies.push(tool_stream(
                    &format!("read-{i}"),
                    "read_file",
                    json!({"path":"example.py"}),
                ));
            }
            replies.push(tool_stream(
                "done",
                "report_progress",
                json!({"completed":"Verified print(24)","next_step":"DONE"}),
            ));
            replies.push("data: {\"choices\":[{\"delta\":{\"content\":\"Проверено\"},\"finish_reason\":\"stop\"}]}\n\n".into());
            replies
                .iter()
                .map(|reply| serve(&listener, reply))
                .collect::<Vec<_>>()
        });
        let (view, cx) = cx.add_window_view(|_, cx| Workspace::new_for_testing(cx));
        view.update(cx, |ws, cx| {
            ws.history_store = Some(HistoryStore::new(root.join("history")));
            ws.open_project_path(project.clone(), cx);
            ws.permission = PermissionMode::FullAccess;
            ws.current_config = ProviderConfig::new(ProviderKind::OpenAiCompatible);
            ws.current_config.base_url = url;
            ws.current_config.model = "gigachat4".into();
            let goal = "Собери пример с числом 24";
            assert!(ws.start_project_task(goal, cx));
            let messages = vec![
                ChatMessage::system(PROJECT_CONTEXT_INSTRUCTIONS),
                ChatMessage::user(format!(
                    "{goal}\n\n<context file=\"old.txt\" truncated=\"false\">\n{}\n</context>",
                    "текст".repeat(9000)
                )),
            ];
            ws.agent_turn.begin(messages.clone());
            ws.chat.push(new_agent_entry("AIR".into()));
            ws.launch_response(
                Arc::new(ApiKey::new("mock-local-only".into()).unwrap()),
                messages,
                true,
                cx,
            );
        });
        let deadline = std::time::Instant::now() + Duration::from_secs(30);
        loop {
            cx.run_until_parked();
            if !cx.update(|_, app| view.read(app).streaming) || std::time::Instant::now() > deadline
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        cx.update(|_, app| {
            let ws = view.read(app);
            assert!(!ws.streaming && ws.task_key.is_none(), "{}", ws.status);
            assert_eq!(
                ws.chat.last().unwrap().content,
                "Проверено",
                "{}",
                ws.status
            );
            let task = ws.task.as_ref().unwrap();
            assert_eq!(task.steps, 51);
            assert_eq!(task.files, ["example.py"]);
            assert!(!task.paused);
            assert!(
                ws.history_store
                    .as_ref()
                    .unwrap()
                    .load_checkpoint(ws.history.as_ref().unwrap().project())
                    .unwrap()
                    .is_none()
            );
        });
        let bodies = server.join().unwrap();
        assert_eq!(bodies.len(), 54);
        for (i, request) in bodies.iter().enumerate() {
            assert_eq!(request["max_tokens"], 1800);
            let messages = request["messages"].to_string();
            assert!(
                messages.contains("Собери пример с числом 24"),
                "request {i}"
            );
            if i > 0 {
                assert!(messages.contains("Build and verify example"), "request {i}");
            }
            if i >= 4 {
                assert!(
                    !messages.contains("old.txt"),
                    "stale original editor contents in request {i}"
                );
            }
            if i == 52 {
                assert!(messages.contains("print(24)"), "missing last readback");
            }
            assert!(!messages.contains("bad.py"));
        }
        assert!(!project.join("bad.py").exists());
        assert_eq!(
            std::fs::read_to_string(project.join("example.py")).unwrap(),
            "print(24)\n"
        );
        std::fs::remove_dir_all(&root).ok();
    }

    fn call(id: &str, name: &str) -> ToolCall {
        ToolCall {
            id: id.into(),
            name: name.into(),
            arguments: r#"{"path":"src/main.rs"}"#.into(),
        }
    }

    #[gpui::test]
    fn repeat_guard_work_limit_and_manual_stop_retain_checkpoint(cx: &mut gpui::TestAppContext) {
        test_project(cx, |ws, cx| {
            assert!(ws.start_project_task("Check the project", cx));
            for id in ["one", "two"] {
                let read = call(id, "read_file");
                assert!(!ws.check_task_limits(&read, cx));
                assert!(ws.claim_action(&read, cx));
                assert!(ws.record_action(&read, "example", cx));
            }
            assert!(ws.check_task_limits(&call("three", "read_file"), cx));
            assert_eq!(ws.status, ws.tr("task_no_progress"));
            assert!(ws.task.as_ref().unwrap().paused);
            ws.current_config.limits.max_steps = 1;
            assert!(ws.start_project_task("Next assignment", cx));
            let write = call("write", "edit_file");
            assert!(ws.claim_action(&write, cx));
            assert!(ws.record_action(&write, "Edited src/main.rs", cx));
            assert!(ws.check_task_limits(&call("four", "list_files"), cx));
            assert_eq!(ws.status, ws.tr("task_limit"));
            ws.restore_checkpoint().unwrap();
            let saved = ws.task.as_ref().unwrap();
            assert!(saved.paused && ws.task_restored && !ws.streaming);
            assert!(task::already_seen(saved, &write));
            assert_eq!(saved.files, ["src/main.rs"]);
            ws.new_chat(cx);
            ws.confirm_clear_history(cx);
            ws.restore_checkpoint().unwrap();
            assert!(ws.task.is_none());
        });
    }

    #[gpui::test]
    fn resume_after_unknown_outcome_sends_bounded_request_and_never_reexecutes(
        cx: &mut gpui::TestAppContext,
    ) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/v1", listener.local_addr().unwrap());
        test_project(cx, |ws, cx| {
            ws.current_config.base_url = url;
            let config = ws.current_config.clone();
            let goal = "Сверь результаты тестов и сборки";
            assert!(ws.start_project_task(goal, cx));
            let check = call("check", "run_command");
            assert!(ws.claim_action(&check, cx));
            let id = ws.command_log().unwrap().1;
            let outcome = format!(
                "Command failed (exit status: 1).\nlog id: {id} (use read_command_output)\nstdout: exit status: 0"
            );
            assert!(ws.record_action(&check, &outcome, cx));
            assert!(ws.task.as_ref().unwrap().checks[0].contains("exit 1"));
            task::report(
                ws.task.as_mut().unwrap(),
                r#"{"plan":"Inspect failed test","next_step":"Verify files"}"#,
            )
            .unwrap();
            let edit = call("unique-write", "edit_file");
            assert!(ws.claim_action(&edit, cx));
            // Simulate process loss between intent and result. No clean pause.
            ws.reset_task();
            ws.restore_checkpoint().unwrap();
            let checkpoint = ws.task.as_ref().unwrap();
            assert_eq!(checkpoint.provider_hash, provider_id(&config));
            assert!(checkpoint.paused && ws.task_restored && !ws.streaming);
            assert_eq!(checkpoint.pending.as_deref(), Some("edit_file src/main.rs"));
            assert!(task::already_seen(checkpoint, &check));
            assert!(task::already_seen(checkpoint, &edit));
            let server = std::thread::spawn(move || {
                let response = "data: {\"choices\":[{\"delta\":{\"content\":\"ok\"},\"finish_reason\":\"stop\"}]}\n\n";
                serve(&listener, response)
            });
            ws.resume_with_key(config, ApiKey::new("mock-local-only".into()).unwrap(), cx);
            let request = server.join().unwrap();
            assert_eq!(request["max_tokens"], 1800);
            let content = request["messages"].to_string();
            for expected in [
                goal,
                "Inspect failed test",
                "Verify files",
                "WARNING",
                "edit_file",
                "src/main.rs",
                &id,
            ] {
                assert!(content.contains(expected), "{expected}: {content}");
            }
            assert!(
                request["tools"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|t| t["function"]["name"] == "read_command_output")
            );
            assert!(ws.task_needs_approval(&AgentAction {
                name: edit.name.clone(),
                arguments: edit.arguments.clone()
            }));
            assert!(ws.check_task_limits(&edit, cx));
            assert!(!ws.has_active_task() && !ws.streaming);
            assert_eq!(ws.status, ws.tr("agent_replayed"));
            assert_eq!(ws.task.as_ref().unwrap().steps, 2);
            let old_generation = ws.generation - 1;
            ws.handle_stream_event(old_generation, StreamEvent::Done, cx);
            ws.restore_checkpoint().unwrap();
            assert!(ws.task.as_ref().unwrap().paused);
        });
    }
}
