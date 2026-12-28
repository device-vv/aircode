use super::*;
use aircode_editor::{DiskChange, DocumentError};

pub(super) struct SaveConflict {
    target: Entity<DocumentView>,
    change: DiskChange,
}

impl Workspace {
    pub(super) fn finish_save(
        &mut self,
        target: &Entity<DocumentView>,
        path: &Path,
        result: Result<(), DocumentError>,
        cx: &mut Context<Self>,
    ) {
        self.status = match result {
            Ok(()) => {
                if let Some(project) = &mut self.project {
                    project.refresh();
                    if path.starts_with(project.root()) {
                        project.reveal(path);
                    }
                }
                format!("{} · {}", self.tr("file_saved"), path.display())
            }
            Err(DocumentError::ChangedOnDisk(change))
                if target.read(cx).document().path() == Some(change.path()) =>
            {
                let key = if change.deleted() {
                    "disk_missing"
                } else {
                    "disk_changed"
                };
                self.save_conflict = Some(SaveConflict {
                    target: target.clone(),
                    change,
                });
                self.tr(key).to_owned()
            }
            Err(error) => error.to_string(),
        };
        cx.notify();
    }

    fn keep_document(&mut self, copy: bool, cx: &mut Context<Self>) {
        let Some(SaveConflict { target, change }) = self.save_conflict.take() else {
            return;
        };
        if !self.tabs.contains(&target) {
            return;
        }
        if copy {
            self.document = target;
            self.overlay_return_focus = Some(self.document.read(cx).focus_handle(cx));
            self.save_document(true, cx);
        } else {
            let result = target.update(cx, |view, _| view.document_mut().resolve_save(&change));
            self.finish_save(&target, change.path(), result, cx);
        }
        cx.notify();
    }

    pub(super) fn save_conflict_panel(
        &self,
        conflict: &SaveConflict,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (title, replace) = if conflict.change.deleted() {
            ("disk_missing", "disk_restore")
        } else {
            ("disk_changed", "disk_replace")
        };
        div()
            .id("save-conflict")
            .absolute()
            .inset_0()
            .occlude()
            .bg(gpui::rgba(0x00000080))
            .flex()
            .items_center()
            .justify_center()
            .p_3()
            .child(
                div()
                    .w_full()
                    .max_w(px(540.))
                    .p_4()
                    .rounded_lg()
                    .border_1()
                    .border_color(theme.border)
                    .shadow_lg()
                    .bg(theme.surface)
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(self.tr(title)),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(theme.yellow)
                            .truncate()
                            .child(conflict.target.read(cx).document().file_name().to_owned()),
                    )
                    .child(
                        div()
                            .text_sm()
                            .whitespace_normal()
                            .child(self.tr("disk_help")),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .justify_end()
                            .gap_2()
                            .child(
                                action_button(
                                    self.tr("keep_editing"),
                                    "conflict-edit",
                                    false,
                                    theme,
                                )
                                .on_click(cx.listener(
                                    |ws, _, _, cx| {
                                        ws.save_conflict = None;
                                        cx.notify();
                                    },
                                )),
                            )
                            .child(
                                action_button(self.tr(replace), "conflict-overwrite", false, theme)
                                    .on_click(
                                        cx.listener(|ws, _, _, cx| ws.keep_document(false, cx)),
                                    ),
                            )
                            .child(
                                action_button(self.tr("disk_copy"), "conflict-copy", true, theme)
                                    .on_click(
                                        cx.listener(|ws, _, _, cx| ws.keep_document(true, cx)),
                                    ),
                            ),
                    ),
            )
    }

    // Reading changed files can block on network drives. Only apply a result
    // to the same clean revision in the same project.
    pub(super) fn sync_project_tabs(
        &mut self,
        changes: Option<aircode_project::Changes>,
        cx: &mut Context<Self>,
    ) {
        let Some(root) = self.project.as_ref().map(|p| p.root().to_path_buf()) else {
            return;
        };
        let files = self
            .tabs
            .iter()
            .filter_map(|tab| {
                let view = tab.read(cx);
                let doc = view.document();
                let path = doc.path()?;
                if changes
                    .as_ref()
                    .is_some_and(|changes| !changes.touches(path))
                {
                    return None;
                }
                if doc.is_modified() || !path.starts_with(&root) {
                    return None;
                }
                let path = path.to_owned();
                let ticket = tab.update(cx, |view, _| view.begin_disk_read());
                Some((tab.clone(), ticket, path))
            })
            .collect::<Vec<_>>();
        if files.is_empty() {
            return;
        }
        let load = cx.background_executor().spawn(async move {
            files
                .into_iter()
                .filter_map(|(tab, revision, path)| {
                    if path.canonicalize().ok()? != path {
                        return None;
                    }
                    let doc = Document::open(&path).ok()?;
                    Some((tab, revision, doc))
                })
                .collect::<Vec<_>>()
        });
        cx.spawn(async move |ws, cx| {
            let changes = load.await;
            let _ = ws.update(cx, |ws, cx| {
                if ws.project.as_ref().map(Project::root) != Some(&root) {
                    return;
                }
                for (tab, rev, doc) in changes {
                    if !ws.tabs.contains(&tab) {
                        continue;
                    }
                    let view = tab.read(cx);
                    let current = view.document();
                    if !view.disk_read_current(rev)
                        || current.path() != doc.path()
                        || current.is_modified()
                        || current.text() == doc.text()
                    {
                        continue;
                    }
                    if ws.document == tab {
                        ws.status = format!("{} · {}", ws.tr("file_updated"), doc.file_name());
                    }
                    tab.update(cx, |v, cx| v.apply_external(doc, cx));
                }
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[gpui::test]
    fn editor_sync_does_not_replace_dirty_buffers_or_share_another_project(
        cx: &mut gpui::TestAppContext,
    ) {
        let root = std::env::temp_dir().join(task::start("sync").task_id);
        let other = root.join("other");
        std::fs::create_dir_all(&other).unwrap();
        let path = root.join("example.py");
        std::fs::write(&path, "a = 1").unwrap();
        let (view, cx) = cx.add_window_view(|_, cx| Workspace::new_for_testing(cx));
        view.update(cx, |ws, cx| {
            ws.project = Some(Project::open(&root).unwrap());
            ws.open_document_path(path.clone(), cx);
        });
        cx.run_until_parked();
        std::fs::write(&path, "a = 2").unwrap();
        view.update(cx, |ws, cx| {
            ws.sync_project_tabs(None, cx);
            ws.document.update(cx, |v, cx| v.reveal(2..2, cx));
        });
        cx.run_until_parked();
        view.update(cx, |ws, cx| {
            assert_eq!(ws.document.read(cx).document().text(), "a = 2");
            assert_eq!(ws.document.read(cx).document().selection(), 2..2);
            assert!(ws.editor_context_allowed(cx));
            ws.document.update(cx, |v, _| {
                v.document_mut().replace_range(4..5, "3").unwrap()
            });
            std::fs::write(&path, "a = 4").unwrap();
            ws.sync_project_tabs(None, cx);
            ws.save_document(false, cx);
            assert!(ws.save_conflict.is_some());
            ws.close_overlays(cx);
            assert_eq!(std::fs::read_to_string(&path).unwrap(), "a = 4");
            assert_eq!(ws.document.read(cx).document().text(), "a = 3");
            ws.save_document(false, cx);
            ws.keep_document(false, cx);
            assert_eq!(std::fs::read_to_string(&path).unwrap(), "a = 3");
            ws.project = Some(Project::open(&other).unwrap());
            assert!(!ws.editor_context_allowed(cx));
        });
        std::fs::remove_dir_all(root).unwrap();
    }
}
