use aircode_agent::{agent_turn, task};
mod document;
mod markdown;
mod team;
mod terminal_view;
mod text_input;
mod theme;
mod window_frame;
mod workspace;

use std::path::PathBuf;

use gpui::{
    App, AppContext, Application, Bounds, TitlebarOptions, WindowBackgroundAppearance,
    WindowBounds, WindowDecorations, WindowOptions, px, size,
};
use workspace::Workspace;

pub fn run() {
    Application::new().run(|cx: &mut App| {
        document::register_actions(cx);
        text_input::register_actions(cx);
        workspace::register_actions(cx);
        let mut args = std::env::args_os().skip(1);
        let mut project_path = None;
        let mut files = Vec::new();
        while let Some(argument) = args.next() {
            if argument == "--project" {
                project_path = args.next().map(PathBuf::from);
            } else if !argument.to_string_lossy().starts_with('-') {
                let path = PathBuf::from(argument);
                if path.is_dir() {
                    project_path = Some(path)
                } else if path.is_file() {
                    files.push(path)
                }
            }
        }
        let initial_size = cx
            .primary_display()
            .map(|display| window_frame::initial_size(display.bounds().size))
            .unwrap_or(size(px(1440.0), px(900.0)));
        let bounds = Bounds::centered(None, initial_size, cx);
        let window = cx
            .open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    window_min_size: Some(size(px(960.0), px(640.0)).min(&initial_size)),
                    window_background: WindowBackgroundAppearance::Opaque,
                    window_decorations: Some(if cfg!(target_os = "linux") {
                        WindowDecorations::Client
                    } else {
                        WindowDecorations::Server
                    }),
                    titlebar: Some(TitlebarOptions {
                        title: Some("AIRcode".into()),
                        appears_transparent: cfg!(target_os = "linux"),
                        traffic_light_position: None,
                    }),
                    app_id: Some("dev.aircode.desktop".into()),
                    ..Default::default()
                },
                |window, cx| {
                    #[cfg(windows)]
                    window_frame::windows::install(window);
                    let workspace = cx.new(Workspace::new);
                    if let Some(path) = project_path.clone() {
                        workspace.update(cx, |this, cx| this.open_project_path(path, cx));
                    }
                    for file in files.iter().cloned() {
                        workspace.update(cx, |ws, cx| ws.open_document_path(file, cx));
                    }
                    workspace.update(cx, |this, cx| this.focus_document(window, cx));
                    workspace
                },
            )
            .expect("failed to open AIRcode window");
        let workspace = window
            .update(cx, |_, _, cx| cx.entity())
            .expect("failed to access AIRcode workspace");
        workspace::register_global_actions(workspace.clone(), cx);
        window
            .update(cx, |_, window, cx| {
                window.on_window_should_close(cx, move |_, cx| {
                    workspace.update(cx, |workspace, cx| workspace.should_close(cx))
                });
            })
            .expect("failed to configure close confirmation");
        cx.activate(true);
    });
}
