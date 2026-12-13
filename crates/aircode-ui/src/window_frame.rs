use gpui::{
    CursorStyle, Decorations, Div, MouseButton, Pixels, ResizeEdge, Size, Tiling, Window, div,
    prelude::*, px, size,
};

pub const TITLE_HEIGHT: f32 = 34.0;

pub fn initial_size(display: Size<Pixels>) -> Size<Pixels> {
    // Work in logical pixels, leaving room for system panels on smaller displays.
    size(
        (display.width - px(64.0)).clamp(px(960.0), px(1440.0)),
        (display.height - px(96.0)).clamp(px(640.0), px(900.0)),
    )
    .min(&display)
}

pub fn custom_title(window: &Window) -> bool {
    !window.is_fullscreen() && matches!(window.window_decorations(), Decorations::Client { .. })
}

#[cfg(windows)]
pub mod windows;

fn resize_edges(tiling: Tiling) -> impl Iterator<Item = ResizeEdge> {
    use ResizeEdge::*;
    // Corners come last so their hitboxes take precedence over adjacent strips.
    [
        (Left, tiling.left),
        (Right, tiling.right),
        (Top, tiling.top),
        (Bottom, tiling.bottom),
        (TopLeft, tiling.top || tiling.left),
        (TopRight, tiling.top || tiling.right),
        (BottomLeft, tiling.bottom || tiling.left),
        (BottomRight, tiling.bottom || tiling.right),
    ]
    .into_iter()
    .filter_map(|(edge, tiled)| (!tiled).then_some(edge))
}

fn handle(edge: ResizeEdge) -> Div {
    use ResizeEdge::*;
    let strip = px(6.0);
    let corner = px(10.0);
    let area = div()
        .absolute()
        .occlude()
        .debug_selector(move || format!("qa-resize-{edge:?}"));
    let area = match edge {
        Left => area.left_0().top_0().h_full().w(strip),
        Right => area.right_0().top_0().h_full().w(strip),
        Top => area.top_0().left_0().w_full().h(strip),
        Bottom => area.bottom_0().left_0().w_full().h(strip),
        TopLeft => area.top_0().left_0().size(corner),
        TopRight => area.top_0().right_0().size(corner),
        BottomLeft => area.bottom_0().left_0().size(corner),
        BottomRight => area.bottom_0().right_0().size(corner),
    };
    area.cursor(match edge {
        Left | Right => CursorStyle::ResizeLeftRight,
        Top | Bottom => CursorStyle::ResizeUpDown,
        TopLeft | BottomRight => CursorStyle::ResizeUpLeftDownRight,
        TopRight | BottomLeft => CursorStyle::ResizeUpRightDownLeft,
    })
    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
        cx.stop_propagation();
        window.start_window_resize(edge);
    })
}

pub fn with_resize_handles(root: Div, window: &Window) -> Div {
    if window.is_fullscreen() || window.is_maximized() {
        return root;
    }
    match window.window_decorations() {
        Decorations::Client { tiling } => root.children(resize_edges(tiling).map(handle)),
        Decorations::Server => root,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initial_window_fits_logical_screen() {
        assert_eq!(
            initial_size(size(px(1920.), px(1080.))),
            size(px(1440.), px(900.))
        );
        assert_eq!(
            initial_size(size(px(1280.), px(768.))),
            size(px(1216.), px(672.))
        );
        assert_eq!(
            initial_size(size(px(900.), px(600.))),
            size(px(900.), px(600.))
        );
    }

    #[test]
    fn resize_handles_respect_compositor_tiling() {
        use ResizeEdge::*;
        assert_eq!(resize_edges(Tiling::default()).count(), 8);
        assert_eq!(resize_edges(Tiling::tiled()).count(), 0);
        let left_half = Tiling {
            right: false,
            ..Tiling::tiled()
        };
        assert_eq!(resize_edges(left_half).collect::<Vec<_>>(), [Right]);
        let top = Tiling {
            top: true,
            ..Tiling::default()
        };
        assert_eq!(
            resize_edges(top).collect::<Vec<_>>(),
            [Left, Right, Bottom, BottomLeft, BottomRight]
        );
    }
}
