//! Extend the invisible Win32 sizing border a few logical pixels into the
//! visible surface. Windows owns the move/resize loop, including DPI changes.

use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
    Graphics::Gdi::ScreenToClient,
    UI::{
        HiDpi::GetDpiForWindow,
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::{
            DefWindowProcW, GWL_STYLE, GetClientRect, GetWindowLongW, HTBOTTOM, HTBOTTOMLEFT,
            HTBOTTOMRIGHT, HTCLIENT, HTLEFT, HTRIGHT, IsZoomed, WM_NCDESTROY, WM_NCHITTEST,
            WM_NCLBUTTONDOWN, WS_THICKFRAME,
        },
    },
};

pub fn install(window: &gpui::Window) {
    if let Ok(handle) = HasWindowHandle::window_handle(window)
        && let RawWindowHandle::Win32(handle) = handle.as_raw()
    {
        // Same UI thread as the HWND. No Rust pointers are retained.
        unsafe { SetWindowSubclass(handle.hwnd.get() as HWND, Some(border), 1, 0) };
    }
}

unsafe extern "system" fn border(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    id: usize,
    _: usize,
) -> LRESULT {
    // Leave the native caption, its buttons, and the outer borders intact.
    unsafe {
        if message == WM_NCDESTROY {
            RemoveWindowSubclass(hwnd, Some(border), id);
        }
        // GPUI forwards non-client clicks to editor widgets, which can consume
        // them before Windows starts sizing. Only bypass widgets on resize hits.
        if message == WM_NCLBUTTONDOWN && (HTLEFT..=HTBOTTOMRIGHT).contains(&(wparam as u32)) {
            return DefWindowProcW(hwnd, message, wparam, lparam);
        }
        let native = DefSubclassProc(hwnd, message, wparam, lparam);
        if message != WM_NCHITTEST
            || native != HTCLIENT as LRESULT
            || IsZoomed(hwnd) != 0
            || GetWindowLongW(hwnd, GWL_STYLE) as u32 & WS_THICKFRAME == 0
        {
            return native;
        }
        let mut point = POINT {
            x: lparam as i16 as i32,
            y: (lparam >> 16) as i16 as i32,
        };
        let mut rect = RECT::default();
        if ScreenToClient(hwnd, &mut point) == 0 || GetClientRect(hwnd, &mut rect) == 0 {
            return native;
        }
        hit_test(point, rect, GetDpiForWindow(hwnd)) as LRESULT
    }
}

fn hit_test(point: POINT, rect: RECT, dpi: u32) -> u32 {
    let grip = (dpi.clamp(48, 960) * 5 / 96) as i32;
    let bottom = rect.bottom - point.y;
    let right = rect.right - point.x;
    if bottom <= grip * 2 && point.x < grip * 2 {
        HTBOTTOMLEFT
    } else if bottom <= grip * 2 && right <= grip * 2 {
        HTBOTTOMRIGHT
    } else if bottom <= grip {
        HTBOTTOM
    } else if point.x < grip {
        HTLEFT
    } else if right <= grip {
        HTRIGHT
    } else {
        HTCLIENT
    }
}

#[test]
fn border_uses_client_coordinates_and_monitor_dpi() {
    let rect = RECT {
        right: 1000,
        bottom: 700,
        ..Default::default()
    };
    for (x, y, dpi, expected) in [
        (4, 200, 96, HTLEFT),
        (995, 160, 96, HTRIGHT),
        (992, 160, 96, HTCLIENT),
        (992, 160, 192, HTRIGHT),
        (8, 692, 96, HTBOTTOMLEFT),
        (996, 698, 96, HTBOTTOMRIGHT),
        (400, 696, 96, HTBOTTOM),
        (500, 0, 96, HTCLIENT),
    ] {
        assert_eq!(hit_test(POINT { x, y }, rect, dpi), expected);
    }
}
