use super::*;

fn task_label(label: &'static str, theme: Theme) -> impl IntoElement {
    div()
        .w_full()
        .min_w(px(0.0))
        .truncate()
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(theme.muted)
        .child(label)
}

fn task_wrapped_text(label: &'static str, value: &str, theme: Theme) -> impl IntoElement {
    let value = value.trim();
    div()
        .flex()
        .flex_col()
        .gap(px(2.0))
        .w_full()
        .min_w(px(0.0))
        .child(task_label(label, theme))
        .child(
            div()
                .w_full()
                .min_w(px(0.0))
                .whitespace_normal()
                .overflow_hidden()
                .text_xs()
                .line_height(px(16.0))
                .text_color(if value.is_empty() {
                    theme.faint
                } else {
                    theme.text
                })
                .child(if value.is_empty() {
                    "—".to_owned()
                } else {
                    value.to_owned()
                }),
        )
}

fn task_list(
    label: &'static str,
    items: &[String],
    numbered: bool,
    theme: Theme,
) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap(px(2.0))
        .w_full()
        .min_w(px(0.0))
        .child(task_label(label, theme))
        .when(items.is_empty(), |this| {
            this.child(
                div()
                    .w_full()
                    .min_w(px(0.0))
                    .text_xs()
                    .line_height(px(16.0))
                    .text_color(theme.faint)
                    .child("—"),
            )
        })
        .children(items.iter().enumerate().map(|(index, item)| {
            let line = if numbered {
                format!("{}. {}", index.saturating_add(1), item)
            } else {
                format!("• {item}")
            };
            div()
                .w_full()
                .min_w(px(0.0))
                .whitespace_normal()
                .overflow_hidden()
                .text_xs()
                .line_height(px(16.0))
                .text_color(theme.text)
                .child(line)
        }))
}

impl Workspace {
    pub(super) fn task_panel(&self, theme: Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let max_steps = self.step_limit();
        let context_usage = self.context_usage;
        let task_expanded = self.task_expanded;
        let resume_label = if self
            .task
            .as_ref()
            .is_some_and(|t| t.next_step.eq_ignore_ascii_case("BLOCKED"))
            && !self.chat_input.read(cx).text().trim().is_empty()
        {
            self.tr("task_answer")
        } else if self.task_restored {
            self.tr("task_resume")
        } else {
            self.tr("task_continue")
        };
        let streaming = self.streaming;
        let task_start_steps = self.task_start_steps;

        div()
            .debug_selector(|| "qa-task_panel".to_string())
            .flex_none()
            .w_full()
            .min_w(px(0.0))
            .when_some(self.task.as_ref(), |this, task| {
                let active_steps = task.steps.saturating_sub(task_start_steps);
                let goal = task.goal.trim();
                let plan = task.plan.trim();
                let memory = task.memory.trim();
                let next_step = task.next_step.trim();
                let pending = task.pending.as_deref().map(str::trim);

                this.child(
                    div()
                        .debug_selector(|| "qa-task_card".to_string())
                        .flex()
                        .flex_col()
                        .gap_2()
                        .w_full()
                        .min_w(px(0.0))
                        .p_2()
                        .rounded_md()
                        .border_1()
                        .border_color(theme.border)
                        .bg(theme.raised)
                        .overflow_hidden()
                        .child(
                            div()
                                .id("toggle-task-steps")
                                .debug_selector(|| "toggle-task-steps".to_string())
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .w_full()
                                .min_w(px(0.0))
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.task_expanded = !this.task_expanded;
                                    cx.notify();
                                }))
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.muted)
                                .child(div().flex_1().min_w(px(0.0)).truncate().child(format!(
                                    "{}   {active_steps}/{max_steps}",
                                    self.tr("task_steps")
                                )))
                                .child(
                                    div()
                                        .flex_none()
                                        .text_color(theme.faint)
                                        .child(if task_expanded { "▾" } else { "▸" }),
                                ),
                        )
                        .when_some(context_usage, |this, (used, limit)| {
                            let ratio = if limit > 0 {
                                (used as f32 / limit as f32).clamp(0.0, 1.0)
                            } else {
                                0.0
                            };
                            this.child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.0))
                                    .w_full()
                                    .min_w(px(0.0))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .gap_2()
                                            .w_full()
                                            .min_w(px(0.0))
                                            .text_xs()
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w(px(0.0))
                                                    .whitespace_normal()
                                                    .text_color(theme.faint)
                                                    .child(self.window_source.map_or_else(
                                                        || self.tr("task_context").to_owned(),
                                                        |source| {
                                                            format!(
                                                                "{} · {}",
                                                                self.tr("task_context"),
                                                                self.window_label(source)
                                                            )
                                                        },
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .min_w(px(0.0))
                                                    .truncate()
                                                    .text_color(theme.muted)
                                                    .child(format!("{used}/{limit}")),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .h(px(4.0))
                                            .rounded_full()
                                            .bg(theme.border)
                                            .overflow_hidden()
                                            .child(
                                                div()
                                                    .h_full()
                                                    .w(gpui::relative(ratio))
                                                    .rounded_full()
                                                    .bg(if ratio >= 0.85 {
                                                        theme.yellow
                                                    } else {
                                                        theme.accent
                                                    }),
                                            ),
                                    ),
                            )
                        })
                        .when(task_expanded, |this| {
                            this.child(
                                div()
                                    .id("task-details-scroll")
                                    .debug_selector(|| "task-details-scroll".to_string())
                                    .flex()
                                    .flex_col()
                                    .gap_2()
                                    .w_full()
                                    .min_w(px(0.0))
                                    .max_h(px(240.0))
                                    .overflow_y_scroll()
                                    .when(!goal.is_empty(), |this| {
                                        this.child(task_wrapped_text(
                                            self.tr("task_goal"),
                                            goal,
                                            theme,
                                        ))
                                    })
                                    .child(task_list(
                                        self.tr("task_steps"),
                                        &task.stages,
                                        true,
                                        theme,
                                    ))
                                    .child(task_wrapped_text(self.tr("task_plan"), plan, theme))
                                    .when(!memory.is_empty(), |this| {
                                        this.child(task_wrapped_text(
                                            self.tr("task_memory"),
                                            memory,
                                            theme,
                                        ))
                                    })
                                    .child(task_list(
                                        self.tr("task_files"),
                                        &task.files,
                                        false,
                                        theme,
                                    ))
                                    .child(task_list(
                                        self.tr("task_checks"),
                                        &task.checks,
                                        false,
                                        theme,
                                    ))
                                    .child(task_wrapped_text(
                                        self.tr("task_next"),
                                        next_step,
                                        theme,
                                    ))
                                    .when_some(pending, |this, pending| {
                                        this.child(task_wrapped_text(
                                            self.tr("task_pending"),
                                            pending,
                                            theme,
                                        ))
                                    }),
                            )
                        })
                        .when(task.paused && !streaming, |this| {
                            this.child(
                                div()
                                    .flex()
                                    .justify_end()
                                    .w_full()
                                    .min_w(px(0.0))
                                    .pt_1()
                                    .child(
                                        action_button(
                                            resume_label,
                                            "resume-agent-task",
                                            true,
                                            theme,
                                        )
                                        .on_click(
                                            cx.listener(|this, _, _, cx| {
                                                this.resume_task(cx);
                                            }),
                                        ),
                                    ),
                            )
                        }),
                )
            })
    }
}
