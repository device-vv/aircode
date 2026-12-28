use super::*;
use std::time::{Duration, Instant};

pub(super) const AUTO_STEPS: usize = 512;
pub(super) const PROGRESS_SPEAKER: &str = "AIR (progress)";

/// Never persisted or transferred to another project.
#[derive(Default)]
pub(super) struct Autonomy {
    pub(super) enabled: bool,
    pub(super) unattended: bool,
    arming: bool,
    pub(super) review_pending: bool,
    progress: progress::Progress,
    wait_since: Option<Instant>,
    timer_running: bool,
    elapsed: u64,
    pub(super) unverified: std::collections::BTreeSet<PathBuf>,
    pub(super) failed_commands: std::collections::BTreeSet<[u8; 32]>,
    last_milestone: String,
    pub(super) reports_in_row: usize,
}

impl Autonomy {
    pub(super) fn begin(&mut self, review_pending: bool) {
        *self = Self {
            enabled: self.enabled,
            unattended: self.unattended && self.enabled,
            timer_running: self.timer_running,
            review_pending,
            ..Self::default()
        };
    }
}

impl Workspace {
    pub(super) fn auto_running(&self) -> bool {
        self.autonomy.enabled && self.has_active_task()
    }

    pub(super) fn unattended(&self) -> bool {
        self.auto_running() && self.autonomy.unattended && !self.autonomy.review_pending
    }

    // Count rejected calls against both the replay guard and the work budget.
    // They never reach the executor, so don't invent a failed command result.
    pub(super) fn skip_restricted(&mut self, call: &ToolCall, cx: &mut Context<Self>) {
        let error = "Unavailable in unattended mode. Use an allowed alternative or report BLOCKED if required.";
        if !self.claim_action(call, cx) {
            return;
        }
        if let Some(task) = self.task.as_mut() {
            task::after_tool(task, call, &format!("Tool error: {error}"));
        }
        if let Err(e) = self.persist_checkpoint() {
            self.fail_turn(format!("{}: {e}", self.tr("history_save_failed")), cx);
            return;
        }
        self.prepare_agent_activity(call, AgentActivityState::Failed);
        self.complete_local_tool_error(call, error.to_owned(), cx);
    }

    pub(super) fn current_window(&self) -> Option<usize> {
        self.context_usage
            .map(|(_, window)| window)
            .or_else(|| self.current_config.agent_window())
    }

    pub(super) fn current_limits(&self) -> aircode_ai::AgentLimits {
        self.current_window().map_or_else(
            || self.current_config.agent_limits(),
            |window| self.current_config.agent_limits_for_window(window),
        )
    }

    pub(super) fn step_limit(&self) -> usize {
        if self.autonomy.enabled && self.current_config.limits.max_steps == 0 {
            AUTO_STEPS
        } else {
            self.current_limits().max_steps
        }
    }

    pub(super) fn window_label(&self, source: WindowSource) -> &'static str {
        self.tr(match source {
            WindowSource::Manual => "window_manual",
            WindowSource::Estimated => "window_estimate",
            WindowSource::Server => "window_server",
            WindowSource::Adjusted => "window_adjusted",
        })
    }

    pub(super) fn needs_approval(&self, action: &AgentAction, call: &ToolCall, cx: &App) -> bool {
        if !self.auto_running() {
            return (action.name != "report_progress" && self.permission.requires_approval(action))
                || self.task_needs_approval(action);
        }
        if action.is_read_only() || action.name == "report_progress" {
            return false;
        }
        if self.autonomy.review_pending {
            return true;
        }
        match action.name.as_str() {
            "run_command" => !serde_json::from_str::<serde_json::Value>(&action.arguments)
                .ok()
                .is_some_and(|args| {
                    args["command"]
                        .as_str()
                        .is_some_and(aircode_agent::is_project_check)
                }),
            "create_directory" | "write_file" | "edit_file" => {
                let Some(path) = tool_path(call).and_then(|path| self.absolute_tool_path(&path))
                else {
                    return true;
                };
                self.tabs.iter().any(|tab| {
                    let document = tab.read(cx).document();
                    document.is_modified()
                        && document.path().is_some_and(|open| {
                            std::fs::canonicalize(open).as_deref().unwrap_or(open) == path
                        })
                })
            }
            _ => true,
        }
    }

    pub(super) fn record_auto_action(&mut self, call: &ToolCall, result: &str, step: usize) {
        if !self.auto_running() {
            return;
        }
        let failed = result.starts_with("Tool error:");
        if call.name == "report_progress" {
            self.autonomy.reports_in_row += 1;
            if !failed && let Some(task) = &self.task {
                let next = task.next_step.trim();
                if !next.is_empty()
                    && !next.eq_ignore_ascii_case("DONE")
                    && !next.eq_ignore_ascii_case("BLOCKED")
                    && self.autonomy.last_milestone != next
                {
                    // This is the bounded, redacted checkpoint text, not the raw model call.
                    self.autonomy.last_milestone = next.to_owned();
                    self.add_progress(format!("{} · {next}", self.tr("task_next")));
                }
            }
            return;
        }
        self.autonomy.reports_in_row = 0;
        match call.name.as_str() {
            "write_file" | "edit_file" if !failed => {
                if let Some(path) = tool_path(call).and_then(|path| self.absolute_tool_path(&path))
                {
                    self.autonomy.unverified.insert(path);
                }
            }
            "read_file" | "delete_file"
                if !failed
                    && !self.autonomy.unverified.is_empty()
                    && !result.starts_with("[Partial file.") =>
            {
                if let Some(path) = tool_path(call).and_then(|path| self.absolute_tool_path(&path))
                {
                    self.autonomy.unverified.remove(&path);
                }
            }
            "move_file" if !failed => {
                if let Ok(args) = serde_json::from_str::<serde_json::Value>(&call.arguments)
                    && let Some(old) = args["from"]
                        .as_str()
                        .and_then(|path| self.absolute_tool_path(Path::new(path)))
                    && let Some(new) =
                        tool_path(call).and_then(|path| self.absolute_tool_path(&path))
                {
                    let moved: Vec<_> = self
                        .autonomy
                        .unverified
                        .iter()
                        .filter_map(|p| {
                            p.strip_prefix(&old)
                                .ok()
                                .map(|suffix| (p.clone(), new.join(suffix)))
                        })
                        .collect();
                    for (before, after) in moved {
                        self.autonomy.unverified.remove(&before);
                        self.autonomy.unverified.insert(after);
                    }
                }
            }
            "run_command" => {
                use sha2::{Digest, Sha256};
                let success = result.starts_with("Command succeeded (");
                let args =
                    serde_json::from_str::<serde_json::Value>(&call.arguments).unwrap_or_default();
                let command = args["command"].as_str().unwrap_or_default();
                let check =
                    aircode_agent::is_project_check(command) && !command.starts_with("git ");
                let hash: [u8; 32] = Sha256::digest(command).into();
                if !success {
                    self.autonomy.failed_commands.insert(hash);
                } else {
                    self.autonomy.failed_commands.remove(&hash);
                    if check {
                        self.autonomy.unverified.clear();
                    }
                }
            }
            _ => {}
        }
        if let Some(update) = self
            .autonomy
            .progress
            .record(call, result, step, self.language)
        {
            self.add_progress(update);
        }
    }

    pub(super) fn flush_progress(&mut self) {
        if let Some(task) = &self.task
            && let Some(update) = self.autonomy.progress.flush(task.steps, self.language)
        {
            self.add_progress(update);
        }
        self.autonomy.wait_since = None;
        self.autonomy.elapsed = 0;
    }

    fn add_progress(&mut self, text: String) {
        // Keep the live response last. UI-only entries are excluded from model history.
        let mut entry = new_chat_entry(MessageRole::Assistant, text, ChatEntryState::ToolsComplete);
        entry.speaker = PROGRESS_SPEAKER.into();
        self.chat.insert(self.chat.len().saturating_sub(1), entry);
    }

    // One low-frequency timer for the entire run. Never send heartbeat requests.
    pub(super) fn track_auto_wait(&mut self, cx: &mut Context<Self>) {
        if !self.auto_running() {
            return;
        }
        self.autonomy.wait_since = Some(Instant::now());
        self.autonomy.elapsed = 0;
        if self.autonomy.timer_running {
            return;
        }
        self.autonomy.timer_running = true;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(5)).await;
                if !this
                    .update(cx, |this, cx| {
                        if !this.auto_running() || !this.streaming {
                            this.autonomy.timer_running = false;
                            return false;
                        }
                        if let Some(start) = this.autonomy.wait_since {
                            let age = start.elapsed().as_secs();
                            if age >= this.autonomy.elapsed + 20 && this.pending_tool.is_none() {
                                this.autonomy.elapsed = age;
                                cx.notify();
                            }
                        }
                        true
                    })
                    .unwrap_or(false)
                {
                    break;
                }
            }
        })
        .detach();
    }

    pub(super) fn autonomy_controls(
        &self,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let enabled = self.autonomy.enabled;
        let arming = self.autonomy.arming && !self.streaming;
        div()
            .flex()
            .flex_col()
            .w_full()
            .min_w(px(0.))
            .gap_1()
            .when(arming, |panel| {
                panel.child(
                    div()
                        .text_xs()
                        .line_height(px(16.))
                        .whitespace_normal()
                        .text_color(theme.text)
                        .child(self.tr("auto_warning")),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_1()
                    .child(
                        action_button(
                            self.tr(if enabled && self.autonomy.unattended {
                                "unattended_active"
                            } else if enabled {
                                "auto_active"
                            } else if arming {
                                "auto_allow"
                            } else {
                                "auto_run"
                            }),
                            "auto-run",
                            enabled || arming,
                            theme,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            if this.autonomy.enabled {
                                if this.streaming {
                                    this.cancel_turn(cx);
                                }
                                this.autonomy.enabled = false;
                                this.autonomy.unattended = false;
                            } else if !this.streaming && this.project.is_some() {
                                this.autonomy.unattended = false;
                                this.autonomy.enabled = this.autonomy.arming;
                                this.autonomy.arming = !this.autonomy.arming;
                            }
                            cx.notify();
                        })),
                    )
                    .when(arming, |row| {
                        row.child(
                            action_button(self.tr("unattended"), "unattended", true, theme)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if this.autonomy.arming
                                        && !this.streaming
                                        && this.project.is_some()
                                    {
                                        this.autonomy.arming = false;
                                        this.autonomy.enabled = true;
                                        this.autonomy.unattended = true;
                                        cx.notify();
                                    }
                                })),
                        )
                        .child(
                            action_button(self.tr("close"), "auto-cancel", false, theme).on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.autonomy.arming = false;
                                    cx.notify();
                                }),
                            ),
                        )
                    })
                    .when(
                        self.auto_running()
                            && self.pending_tool.is_none()
                            && self.autonomy.elapsed > 0,
                        |row| {
                            let phase = if self.tool_running {
                                "auto_tool"
                            } else {
                                "auto_model"
                            };
                            row.child(
                                div().text_xs().text_color(theme.muted).child(
                                    self.tr(phase)
                                        .replace("{}", &self.autonomy.elapsed.to_string()),
                                ),
                            )
                        },
                    ),
            )
    }
}
