use super::*;
use std::ops::Range;

pub(super) fn register(workspace: &Entity<Workspace>, cx: &mut App) {
    let view = workspace.clone();
    cx.on_action(move |_: &FindText, cx| {
        view.update(cx, |this, cx| {
            if !this.overlay_open() {
                this.open_search(Mode::Find, cx);
            }
        })
    });
    let view = workspace.clone();
    cx.on_action(move |_: &ReplaceText, cx| {
        view.update(cx, |this, cx| {
            if !this.overlay_open() {
                this.open_search(Mode::Replace, cx);
            }
        })
    });
    let view = workspace.clone();
    cx.on_action(move |_: &GoToLine, cx| {
        view.update(cx, |this, cx| {
            if !this.overlay_open() {
                this.open_search(Mode::Line, cx);
            }
        })
    });
    let view = workspace.clone();
    cx.on_action(move |_: &NewSourceFile, cx| {
        view.update(cx, |this, cx| {
            if !this.overlay_open() {
                this.new_file_dialog(cx);
            }
        })
    });
    let view = workspace.clone();
    cx.on_action(move |_: &CloseFileTab, cx| {
        view.update(cx, |this, cx| {
            if !this.overlay_open() {
                this.close_tab(this.document.clone(), cx);
            }
        })
    });
    let view = workspace.clone();
    cx.on_action(move |_: &NextFileTab, cx| {
        view.update(cx, |this, cx| {
            if !this.overlay_open() {
                this.cycle_tab(1, cx);
            }
        })
    });
    let view = workspace.clone();
    cx.on_action(move |_: &PrevFileTab, cx| {
        view.update(cx, |this, cx| {
            if !this.overlay_open() {
                this.cycle_tab(-1, cx);
            }
        })
    });
    let view = workspace.clone();
    cx.on_action(move |_: &NextSyntaxError, cx| {
        view.update(cx, |this, cx| {
            if !this.overlay_open() {
                this.jump_symbol(true, cx);
            }
        })
    });
    let view = workspace.clone();
    cx.on_action(move |_: &FindDefinition, cx| {
        view.update(cx, |this, cx| {
            if !this.overlay_open() {
                this.jump_symbol(false, cx);
            }
        })
    });
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Mode {
    Find,
    Replace,
    Line,
}

pub(super) struct FileIndex {
    pub(super) partial: bool,
    entries: Vec<(String, PathBuf)>,
}

pub(super) struct Search {
    pub(super) mode: Option<Mode>,
    pub(super) query: Entity<TextInput>,
    replacement: Entity<TextInput>,
}
impl Search {
    pub(super) fn new(language: Language, cx: &mut Context<Workspace>) -> Self {
        let mut state = Self {
            mode: None,
            query: cx.new(|cx| TextInput::new("", cx)),
            replacement: cx.new(|cx| TextInput::new("", cx)),
        };
        state.set_language(language, cx);
        state
    }

    pub(super) fn set_language(&mut self, language: Language, cx: &mut Context<Workspace>) {
        for (input, key) in [
            (
                &self.query,
                if self.mode == Some(Mode::Line) {
                    "line_hint"
                } else {
                    "find"
                },
            ),
            (&self.replacement, "replace"),
        ] {
            input.update(cx, |input, _| {
                input.set_placeholder(tr(language, key));
                input.set_language(language);
            });
        }
    }
}

fn text_match(
    text: &str,
    needle: &str,
    selection: Range<usize>,
    backward: bool,
) -> Option<Range<usize>> {
    if needle.is_empty() {
        return None;
    }
    let start = if backward {
        text[..selection.start]
            .rfind(needle)
            .or_else(|| text.rfind(needle))?
    } else {
        text[selection.end..]
            .find(needle)
            .map(|p| selection.end + p)
            .or_else(|| text.find(needle))?
    };
    Some(start..start + needle.len())
}

fn position(doc: &Document, query: &str) -> Option<Range<usize>> {
    let (line, col) = query.trim().split_once(':').unwrap_or((query.trim(), "1"));
    let line = line.trim().parse::<usize>().ok()?.checked_sub(1)?;
    let col = col.trim().parse::<usize>().ok()?.checked_sub(1)?;
    if line >= doc.line_count() {
        return None;
    }
    let offset = doc.offset_for_line_col(line, col);
    Some(offset..offset)
}

impl Workspace {
    pub(super) fn index_project_files(&mut self, cx: &mut Context<Self>) {
        if self.quick_files.is_some() {
            return;
        }
        let Some(root) = self.project.as_ref().map(|p| p.root().to_owned()) else {
            return;
        };
        let scan = cx.background_executor().spawn(async move {
            let (files, partial) = aircode_project::file_index(&root);
            let entries = files
                .into_iter()
                .map(|file| {
                    let key = file.to_string_lossy().to_lowercase().replace('\\', "/");
                    (key, file)
                })
                .collect();
            (root, FileIndex { partial, entries })
        });
        cx.spawn(async move |ws, cx| {
            let (root, index) = scan.await;
            let _ = ws.update(cx, |ws, cx| {
                if ws.project.as_ref().map(Project::root) == Some(&root) {
                    ws.quick_files = Some(index);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn matching_files(&self, cx: &App) -> Vec<&Path> {
        let Some(index) = &self.quick_files else {
            return Vec::new();
        };
        let query = self
            .palette_input
            .read(cx)
            .text()
            .trim()
            .to_lowercase()
            .replace('\\', "/");
        if query.is_empty() {
            return Vec::new();
        }
        index
            .entries
            .iter()
            .filter(|(key, _)| key.contains(&query))
            .take(60)
            .map(|(_, path)| path.as_path())
            .collect()
    }

    pub(super) fn quick_open(&mut self, relative: PathBuf, cx: &mut Context<Self>) {
        let Some(project) = &mut self.project else {
            return;
        };
        let path = project.root().join(relative);
        project.reveal(&path);
        self.state.close_palette();
        self.open_document_path(path, cx);
        cx.notify();
    }

    fn cycle_tab(&mut self, delta: isize, cx: &mut Context<Self>) {
        let Some(current) = self.tabs.iter().position(|tab| tab == &self.document) else {
            return;
        };
        let index = (current as isize + delta).rem_euclid(self.tabs.len() as isize) as usize;
        self.document = self.tabs[index].clone();
        self.tab_scroll.scroll_to_item(index);
        self.pending_focus = Some(FocusTarget::Document);
        cx.notify();
    }

    pub(super) fn open_search(&mut self, mode: Mode, cx: &mut Context<Self>) {
        let selected = self.document.read(cx).document().selected_text();
        let initial = if mode == Mode::Line || self.search.mode == Some(Mode::Line) {
            Some(String::new())
        } else if !selected.is_empty() && selected.len() <= 1024 && !selected.contains(['\n', '\r'])
        {
            Some(selected.to_owned())
        } else {
            None
        };
        self.search.mode = Some(mode);
        self.search.set_language(self.language, cx);
        self.search.query.update(cx, |input, cx| {
            if let Some(text) = initial {
                input.set_text(text, cx)
            }
        });
        self.pending_focus = Some(FocusTarget::Find);
        if self.overlay_was_open {
            self.overlay_return_focus = Some(self.search.query.read(cx).focus_handle(cx));
        }
        cx.notify();
    }

    pub(super) fn close_search(&mut self, cx: &mut Context<Self>) {
        if self.search.mode.take() == Some(Mode::Line) {
            self.search.query.update(cx, |input, cx| input.clear(cx));
        }
        self.pending_focus = Some(FocusTarget::Document);
        cx.notify();
    }

    pub(super) fn jump_symbol(&mut self, error: bool, cx: &mut Context<Self>) {
        let view = self.document.read(cx);
        if let Some(range) = view.navigation_target(error) {
            let (line, col) = view.document().line_col_at(range.start);
            self.status = format!(
                "{} · {}:{}",
                self.tr(if error {
                    "next_error"
                } else {
                    "find_definition"
                }),
                line + 1,
                col + 1
            );
            self.document.update(cx, |view, cx| view.reveal(range, cx));
            self.pending_focus = Some(FocusTarget::Document);
            if self.overlay_was_open {
                self.overlay_return_focus = Some(self.document.read(cx).focus_handle(cx));
            }
        } else {
            self.status = self
                .tr(if !view.syntax_highlighting_ready() {
                    "syntax_unavailable"
                } else if error {
                    "no_syntax_error"
                } else {
                    "no_definition"
                })
                .into();
        }
        cx.notify();
    }

    fn find_next(&mut self, backward: bool, cx: &mut Context<Self>) {
        let line = self.search.mode == Some(Mode::Line);
        let doc = self.document.read(cx).document();
        let query = self.search.query.read(cx).text();
        let target = if line {
            position(doc, query)
        } else {
            text_match(doc.text(), query, doc.selection(), backward)
        };
        if let Some(range) = target {
            self.document.update(cx, |view, cx| view.reveal(range, cx));
            self.status = self.tr("ready").into();
            if line {
                self.close_search(cx)
            }
        } else {
            self.status = self
                .tr(if line { "line_hint" } else { "no_matches" })
                .into();
        }
        cx.notify();
    }

    fn replace_found(&mut self, all: bool, cx: &mut Context<Self>) {
        let doc = self.document.read(cx).document();
        let needle = self.search.query.read(cx).text();
        let value = self.search.replacement.read(cx).text();
        if needle.is_empty() {
            return;
        }
        let (range, replacement, count) = if all {
            let count = doc.text().matches(needle).count();
            if count == 0 {
                self.find_next(false, cx);
                return;
            }
            if (doc.text().len() - needle.len() * count)
                .saturating_add(count.saturating_mul(value.len()))
                > 16 * 1024 * 1024
            {
                self.status = self.tr("too_large").into();
                cx.notify();
                return;
            }
            (
                0..doc.text().len(),
                doc.text().replace(needle, value),
                count,
            )
        } else if doc.selected_text() == needle {
            (doc.selection(), value.to_owned(), 1)
        } else {
            self.find_next(false, cx);
            return;
        };
        self.document
            .update(cx, |view, cx| view.replace_match(range, &replacement, cx));
        if !all {
            self.find_next(false, cx);
        }
        self.status = format!("{} · {count}", self.tr("replace"));
        cx.notify();
    }

    pub(super) fn search_bar(
        &self,
        mode: Mode,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .id("find-strip")
            .flex()
            .flex_none()
            .flex_col()
            .p_1()
            .gap_1()
            .bg(theme.surface)
            .border_b_1()
            .border_color(theme.border)
            .on_key_down(cx.listener(|ws, event: &gpui::KeyDownEvent, window, cx| {
                if event.keystroke.key == "enter" {
                    if ws
                        .search
                        .replacement
                        .read(cx)
                        .focus_handle(cx)
                        .is_focused(window)
                    {
                        ws.replace_found(false, cx)
                    } else {
                        ws.find_next(event.keystroke.modifiers.shift, cx)
                    }
                    cx.stop_propagation();
                }
            }))
            .child(
                div()
                    .flex()
                    .gap_1()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .px_1()
                            .rounded_md()
                            .bg(theme.raised)
                            .child(self.search.query.clone()),
                    )
                    .when(mode != Mode::Line, |row| {
                        row.child(
                            action_button("↑", "find-prev", false, theme)
                                .on_click(cx.listener(|ws, _, _, cx| ws.find_next(true, cx))),
                        )
                    })
                    .child(
                        action_button(
                            if mode == Mode::Line { "↵" } else { "↓" },
                            "find-next",
                            true,
                            theme,
                        )
                        .on_click(cx.listener(|ws, _, _, cx| ws.find_next(false, cx))),
                    )
                    .child(
                        action_button("×", "close-find", false, theme)
                            .on_click(cx.listener(|ws, _, _, cx| ws.close_search(cx))),
                    ),
            )
            .when(mode == Mode::Replace, |panel| {
                panel.child(
                    div()
                        .flex()
                        .gap_1()
                        .items_center()
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .px_1()
                                .rounded_md()
                                .bg(theme.raised)
                                .child(self.search.replacement.clone()),
                        )
                        .child(
                            action_button(self.tr("replace"), "replace-one", false, theme)
                                .on_click(cx.listener(|ws, _, _, cx| ws.replace_found(false, cx))),
                        )
                        .child(
                            action_button(self.tr("replace_all"), "replace-all", true, theme)
                                .on_click(cx.listener(|ws, _, _, cx| ws.replace_found(true, cx))),
                        ),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn search_wraps_around_and_handles_multibyte_columns() {
        let text = "яа\r\nяа";
        let doc = Document::from_text(text);
        assert_eq!(text_match(text, "я", 0..2, false), Some(6..8));
        assert_eq!(text_match(text, "я", 0..2, true), Some(6..8));
        assert_eq!(text_match(text, "я", 6..8, false), Some(0..2));
        assert_eq!(position(&doc, "2:2"), Some(8..8));
        assert_eq!(position(&doc, "0"), None);
        assert_eq!(position(&doc, "3"), None);
    }
    #[gpui::test]
    fn palette_opens_project_files_by_relative_path(cx: &mut gpui::TestAppContext) {
        let root = std::env::temp_dir().join(task::start("quick-open").task_id);
        std::fs::create_dir_all(root.join("src")).unwrap();
        let file = root.join("src/Example.ts");
        std::fs::write(&file, "const answer = 42;").unwrap();
        let (view, cx) = cx.add_window_view(|_, cx| Workspace::new_for_testing(cx));
        view.update(cx, |ws, cx| {
            ws.project = Some(Project::open(&root).unwrap());
            ws.toggle_palette(cx);
            ws.palette_input
                .update(cx, |input, cx| input.set_text("src/exam", cx));
        });
        cx.run_until_parked();
        view.update(cx, |ws, cx| {
            assert_eq!(ws.matching_files(cx), vec![Path::new("src/Example.ts")]);
            ws.confirm_palette(cx);
        });
        cx.run_until_parked();
        view.update(cx, |ws, cx| {
            assert!(!ws.state.palette_open);
            assert_eq!(
                ws.document.read(cx).document().path(),
                Some(file.canonicalize().unwrap().as_path())
            );
        });
        std::fs::remove_dir_all(root).unwrap();
    }

    #[gpui::test]
    fn replace_all_is_a_single_undoable_change(cx: &mut gpui::TestAppContext) {
        let (view, cx) = cx.add_window_view(|_, cx| Workspace::new_for_testing(cx));
        view.update(cx, |ws, cx| {
            ws.document.update(cx, |view, cx| {
                view.set_document(Document::from_text("word word"), cx)
            });
            ws.open_search(Mode::Replace, cx);
            ws.search.query.update(cx, |i, cx| i.set_text("word", cx));
            ws.search
                .replacement
                .update(cx, |i, cx| i.set_text("слово", cx));
            ws.replace_found(true, cx);
            ws.document.update(cx, |view, _| {
                assert_eq!(view.document().text(), "слово слово");
                view.document_mut().undo();
                assert_eq!(view.document().text(), "word word");
            });
        });
    }
}
