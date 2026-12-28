use super::*;

const CLIENTS: &[(&str, &[&str])] = &[
    ("Claude Code", &["claude"]),
    ("Codex", &["codex"]),
    ("Antigravity CLI", &["agy"]),
    ("Gemini CLI", &["gemini"]),
    ("OpenCode", &["opencode"]),
    ("GitHub Copilot", &["copilot"]),
    ("Cursor Agent", &["cursor-agent"]),
    ("Grok Build", &["grok"]),
    ("Aider", &["aider"]),
    ("Kimi Code", &["kimi"]),
    ("Qwen Code", &["qwen"]),
    ("Goose", &["goose"]),
    ("Mistral Vibe", &["vibe"]),
    ("Cline", &["cline"]),
    ("Amp", &["amp"]),
    ("Pi", &["pi"]),
];

pub(super) struct Session {
    label: String,
    pub(super) path: PathBuf,
    view: Entity<TerminalView>,
}

#[derive(Default)]
pub(super) struct Sessions {
    tabs: Vec<Session>,
    pub(super) active: Option<usize>,
    scroll: ScrollHandle,
}

impl Sessions {
    pub(super) fn current(&self) -> Option<&Session> {
        self.tabs.get(self.active?)
    }
}

pub(super) struct Launcher {
    ticket: Arc<()>,
    clients: Option<Vec<(&'static str, &'static str, Option<PathBuf>)>>,
    selected: usize,
    scroll: ScrollHandle,
}

pub(super) fn executable(path: &Path, root: &Path) -> Option<PathBuf> {
    if !path.is_absolute() || !path.is_file() {
        return None;
    }
    let real = path.canonicalize().ok()?;
    if real.starts_with(root) || path.parent()?.canonicalize().ok()?.starts_with(root) {
        return None;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if real.metadata().ok()?.permissions().mode() & 0o111 == 0 {
            return None;
        }
    }
    #[cfg(windows)]
    {
        let ext = real.extension()?.to_string_lossy().to_ascii_lowercase();
        if !matches!(ext.as_str(), "exe" | "cmd" | "bat" | "ps1" | "com") {
            return None;
        }
    }
    // Preserve the name of a symlink (some launchers dispatch on argv[0]).
    Some(path.to_owned())
}

fn search_paths() -> Vec<PathBuf> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let mut dirs = std::env::split_paths(&path)
        .filter(|dir| dir.is_absolute())
        .collect::<Vec<_>>();
    if let Some(home) = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }) {
        let home = PathBuf::from(home);
        for suffix in [
            ".local/bin",
            ".cargo/bin",
            ".npm-global/bin",
            ".opencode/bin",
            ".antigravity/antigravity/bin",
            ".bun/bin",
        ] {
            dirs.push(home.join(suffix));
        }
    }
    #[cfg(windows)]
    if let Some(appdata) = std::env::var_os("APPDATA") {
        dirs.push(PathBuf::from(appdata).join("npm"));
    }
    #[cfg(unix)]
    dirs.extend(["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin"].map(PathBuf::from));
    dirs
}

fn find_client(dirs: &[PathBuf], names: &[&str], root: &Path) -> Option<PathBuf> {
    #[cfg(windows)]
    let suffixes = [".exe", ".cmd", ".bat", ".ps1", ".com"];
    #[cfg(not(windows))]
    let suffixes = [""];
    for dir in dirs {
        if !dir.is_absolute() || dir.starts_with(root) {
            continue;
        }
        for name in names {
            for suffix in suffixes {
                if let Some(file) = executable(&dir.join(format!("{name}{suffix}")), root) {
                    return Some(file);
                }
            }
        }
    }
    None
}

impl Workspace {
    pub(super) fn visible_terminal(&self) -> Entity<TerminalView> {
        self.agents
            .current()
            .map(|session| &session.view)
            .unwrap_or(&self.terminal)
            .clone()
    }

    pub(super) fn open_launcher(&mut self, cx: &mut Context<Self>) {
        if self.overlay_open() || self.dialog_open {
            return;
        }
        let Some(root) = self.project.as_ref().map(|p| p.root().to_owned()) else {
            self.status = self.tr("terminal_project_required").to_owned();
            self.launch_after_open = true;
            self.open_project_dialog(cx);
            return;
        };
        let ticket = Arc::new(());
        self.launcher = Some(Launcher {
            ticket: ticket.clone(),
            clients: None,
            selected: 0,
            scroll: ScrollHandle::new(),
        });
        self.pending_focus = Some(FocusTarget::Menu);
        cx.notify();
        let scan = cx.background_executor().spawn(async move {
            let dirs = search_paths();
            let mut rows = CLIENTS
                .iter()
                .map(|&(label, names)| (label, names[0], find_client(&dirs, names, &root)))
                .collect::<Vec<_>>();
            rows.sort_by_key(|row| row.2.is_none());
            rows
        });
        cx.spawn(async move |ws, cx| {
            let rows = scan.await;
            let _ = ws.update(cx, |ws, cx| {
                if let Some(picker) = ws.launcher.as_mut()
                    && Arc::ptr_eq(&picker.ticket, &ticket)
                {
                    picker.clients = Some(rows);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn move_client(&mut self, delta: isize, cx: &mut Context<Self>) {
        let Some(picker) = self.launcher.as_mut() else {
            return;
        };
        let Some(clients) = picker.clients.as_ref() else {
            return;
        };
        let count = clients.iter().take_while(|row| row.2.is_some()).count();
        if count > 0 {
            picker.selected =
                (picker.selected as isize + delta).rem_euclid(count as isize) as usize;
            picker.scroll.scroll_to_item(picker.selected);
            cx.notify();
        }
    }

    fn confirm_client(&mut self, cx: &mut Context<Self>) {
        let Some(picker) = self.launcher.as_ref() else {
            return;
        };
        let Some(clients) = picker.clients.as_ref() else {
            return;
        };
        if let Some((name, _, Some(path))) = clients.get(picker.selected) {
            self.start_agent((*name).into(), path.clone(), cx);
        } else {
            self.choose_client(cx)
        }
    }

    fn choose_client(&mut self, cx: &mut Context<Self>) {
        if self.dialog_open {
            return;
        }
        let Some(ticket) = self.launcher.as_ref().map(|picker| picker.ticket.clone()) else {
            return;
        };
        self.dialog_open = true;
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(self.tr("open").into()),
        });
        cx.spawn(async move |ws, cx| {
            let result = receiver.await;
            let _ = ws.update(cx, |ws, cx| {
                ws.dialog_open = false;
                if !ws
                    .launcher
                    .as_ref()
                    .is_some_and(|p| Arc::ptr_eq(&ticket, &p.ticket))
                {
                    return;
                }
                match result {
                    Ok(Ok(Some(paths))) => {
                        if let Some(path) = paths.into_iter().next() {
                            let label = path
                                .file_stem()
                                .unwrap_or_default()
                                .to_string_lossy()
                                .chars()
                                .take(24)
                                .collect();
                            ws.start_agent(label, path, cx)
                        }
                    }
                    Ok(Err(err)) => ws.status = err.to_string(),
                    _ => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn start_agent(&mut self, label: String, path: PathBuf, cx: &mut Context<Self>) {
        self.launcher = None;
        cx.notify();
        let Some(root) = self.project.as_ref().map(|p| p.root().to_owned()) else {
            return;
        };
        let Some(path) = executable(&path, &root) else {
            self.status = self.tr("agent_invalid").into();
            return;
        };
        let view = cx.new(|cx| TerminalView::new(self.language, cx));
        let mut last = false;
        cx.observe(&view, move |_, view, cx| {
            let restart = view.read(cx).can_restart();
            if restart != last {
                last = restart;
                cx.notify()
            }
        })
        .detach();
        view.update(cx, |view, cx| {
            view.start_program(Some(root), Some(&path), cx)
        });
        self.agents.tabs.push(Session { view, label, path });
        self.select_session(Some(self.agents.tabs.len() - 1), cx);
    }

    fn select_session(&mut self, index: Option<usize>, cx: &mut Context<Self>) {
        self.agents.active = index.filter(|i| *i < self.agents.tabs.len());
        self.agents
            .scroll
            .scroll_to_item(self.agents.active.map_or(0, |i| i + 1));
        self.terminal_visible = true;
        self.pending_focus = Some(FocusTarget::Terminal);
        if self.overlay_was_open {
            self.overlay_return_focus = Some(self.visible_terminal().read(cx).focus_handle(cx));
        }
        cx.notify();
    }

    pub(super) fn close_agent(&mut self, cx: &mut Context<Self>) {
        if let Some(index) = self.agents.active.take() {
            self.agents.tabs.remove(index);
            self.select_session(None, cx);
        }
    }

    pub(super) fn session_tabs(&self, theme: Theme, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("session-tabs")
            .track_scroll(&self.agents.scroll)
            .flex()
            .flex_1()
            .min_w(px(0.))
            .items_center()
            .overflow_x_scroll()
            .gap_1()
            .child(
                action_button(
                    self.tr("terminal"),
                    "session-shell",
                    self.agents.active.is_none(),
                    theme,
                )
                .on_click(cx.listener(|ws, _, _, cx| ws.select_session(None, cx))),
            )
            .children(self.agents.tabs.iter().enumerate().map(|(index, session)| {
                let name = format!("{} · {}", session.label, index + 1);
                action_button(
                    name,
                    format!("session-{index}"),
                    self.agents.active == Some(index),
                    theme,
                )
                .on_click(cx.listener(move |ws, _, _, cx| ws.select_session(Some(index), cx)))
            }))
    }

    pub(super) fn agent_picker(
        &self,
        picker: &Launcher,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .id("agent-picker")
            .absolute()
            .inset_0()
            .flex()
            .justify_center()
            .items_center()
            .child(
                div()
                    .occlude()
                    .track_focus(&self.menu_focus)
                    .key_context("Menu")
                    .on_action(cx.listener(|ws, _: &MenuUp, _, cx| ws.move_client(-1, cx)))
                    .on_action(cx.listener(|ws, _: &MenuDown, _, cx| ws.move_client(1, cx)))
                    .on_action(cx.listener(|ws, _: &MenuConfirm, _, cx| ws.confirm_client(cx)))
                    .flex()
                    .flex_col()
                    .gap_2()
                    .rounded_lg()
                    .shadow_lg()
                    .w(px(525.))
                    .max_w_full()
                    .max_h(gpui::relative(0.85))
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.surface)
                    .p_3()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .flex_none()
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(self.tr("external_agents")),
                            )
                            .child(
                                action_button(self.tr("close"), "close-picker", false, theme)
                                    .on_click(cx.listener(|ws, _, _, cx| ws.close_overlays(cx))),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted)
                            .whitespace_normal()
                            .flex_none()
                            .child(self.tr("agent_info")),
                    )
                    .when(picker.clients.is_none(), |this| {
                        this.child(self.tr("agent_scan"))
                    })
                    .when_some(picker.clients.as_ref(), |this, clients| {
                        this.child(
                            div()
                                .id("client-list")
                                .track_scroll(&picker.scroll)
                                .min_h(px(0.))
                                .overflow_y_scroll()
                                .children(clients.iter().enumerate().map(
                                    |(index, (label, name, path))| {
                                        let installed = path.is_some();
                                        let detail = match path {
                                            Some(path) => path.display().to_string(),
                                            None => {
                                                format!("{} · {}", self.tr("agent_missing"), name)
                                            }
                                        };
                                        let label = *label;
                                        div()
                                            .id(gpui::SharedString::from(format!("client-{name}")))
                                            .when(installed && picker.selected == index, |row| {
                                                row.bg(theme.accent_soft)
                                            })
                                            .flex()
                                            .flex_col()
                                            .rounded_md()
                                            .py_1()
                                            .px_2()
                                            .text_sm()
                                            .text_color(if installed {
                                                theme.accent
                                            } else {
                                                theme.muted
                                            })
                                            .child(label)
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(theme.muted)
                                                    .truncate()
                                                    .child(detail),
                                            )
                                            .when_some(path.clone(), |row, path| {
                                                row.cursor_pointer()
                                                    .hover(|s| s.bg(theme.hover))
                                                    .on_click(cx.listener(move |ws, _, _, cx| {
                                                        ws.start_agent(
                                                            label.into(),
                                                            path.clone(),
                                                            cx,
                                                        )
                                                    }))
                                            })
                                    },
                                )),
                        )
                    })
                    .child(
                        action_button(self.tr("choose_agent"), "choose-client", true, theme)
                            .on_click(cx.listener(|ws, _, _, cx| ws.choose_client(cx))),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[gpui::test]
    fn picker_and_sessions_fit_at_minimum_size_and_restore_focus(cx: &mut gpui::TestAppContext) {
        use gpui::{AvailableSpace, size};
        let root = std::env::temp_dir().join(task::start("picker").task_id);
        std::fs::create_dir_all(&root).unwrap();
        let (view, cx) = cx.add_window_view(|_, cx| Workspace::new_for_testing(cx));
        cx.simulate_resize(size(px(960.), px(640.)));
        let draw = |cx: &mut gpui::VisualTestContext| {
            cx.draw(
                point(px(0.), px(0.)),
                size(
                    AvailableSpace::Definite(px(960.)),
                    AvailableSpace::Definite(px(640.)),
                ),
                |_, _| view.clone().into_any_element(),
            )
        };
        for language in [Language::Russian, Language::English] {
            view.update(cx, |ws, cx| {
                ws.project = Some(Project::open(&root).unwrap());
                ws.set_language(language, cx);
                ws.terminal_visible = true;
                ws.open_launcher(cx);
                let picker = ws.launcher.as_mut().unwrap();
                picker.clients = Some(
                    CLIENTS
                        .iter()
                        .map(|(name, cmd)| (*name, cmd[0], None))
                        .collect(),
                );
            });
            draw(cx);
            for id in ["choose-client", "close-picker", "launch-agent"] {
                let bounds = cx.debug_bounds(id).unwrap();
                assert!(
                    bounds.top() >= px(0.)
                        && bounds.bottom() <= px(640.)
                        && bounds.left() >= px(0.)
                        && bounds.right() <= px(960.),
                    "{id} {bounds:?}"
                );
            }
            view.update(cx, |ws, cx| {
                ws.launcher = None;
                let cli = cx.new(|cx| TerminalView::new(language, cx));
                ws.agents.tabs.push(Session {
                    view: cli.clone(),
                    label: "Claude Code".into(),
                    path: PathBuf::new(),
                });
                ws.select_session(Some(0), cx);
                assert_ne!(ws.visible_terminal(), ws.terminal);
            });
            draw(cx);
            cx.update(|window, app| {
                let ws = view.read(app);
                assert!(
                    ws.visible_terminal()
                        .read(app)
                        .focus_handle(app)
                        .is_focused(window)
                );
            });
            let button = cx.debug_bounds("close-agent").unwrap().center();
            cx.simulate_click(button, gpui::Modifiers::default());
            draw(cx);
            view.update(cx, |ws, _| assert_eq!(ws.visible_terminal(), ws.terminal));
        }
        std::fs::remove_dir(&root).unwrap();
    }

    #[test]
    fn search_ignores_relative_entries_and_project_executables() {
        let exe = std::env::current_exe().unwrap();
        let dir = exe.parent().unwrap().to_owned();
        #[cfg(windows)]
        let name = exe.file_stem().unwrap().to_str().unwrap();
        #[cfg(not(windows))]
        let name = exe.file_name().unwrap().to_str().unwrap();
        let dirs = [PathBuf::new(), PathBuf::from("."), dir.clone()];
        assert!(find_client(&dirs, &[name], &dir.canonicalize().unwrap()).is_none());
        assert_eq!(find_client(&dirs, &[name], &dir.join("project")), Some(exe));
    }
    #[test]
    #[ignore = "requires a local Codex installation"]
    fn codex_pty_smoke() {
        use terminal_lab::{Terminal, TerminalConfig};
        let root = std::env::temp_dir().canonicalize().unwrap();
        let path = find_client(&search_paths(), &["codex"], &root).expect("Codex CLI");
        let command = crate::terminal_view::agent_command(&root, &path)
            .unwrap()
            .arg("--version");
        let (terminal, _rx) = Terminal::spawn(TerminalConfig::new(command)).unwrap();
        for _ in 0..200 {
            let screen = terminal.snapshot();
            let output = (0..screen.size.rows())
                .filter_map(|row| screen.row_text(row))
                .collect::<String>();
            if output.to_lowercase().contains("codex-cli") {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        panic!("No version printed by Codex CLI in PTY")
    }
}
