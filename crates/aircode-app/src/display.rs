//! GPUI 0.2.2 unconditionally binds xdg_wm_base v2. Older compositors
//! (including some WSLg versions) only advertise v1 but also provide X11.
use std::{env, os::unix::process::CommandExt, process::Command};
use wayland_client::{
    Connection, Dispatch, QueueHandle,
    globals::{GlobalListContents, registry_queue_init},
    protocol::wl_registry::{Event, WlRegistry},
};

struct Probe;
impl Dispatch<WlRegistry, GlobalListContents> for Probe {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

fn compatible(has: impl Fn(&str, u32) -> bool) -> bool {
    has("xdg_wm_base", 2) && has("wl_compositor", 3) && has("wl_shm", 1) && has("wl_seat", 5)
}

fn wayland_ready() -> bool {
    let Ok(connection) = Connection::connect_to_env() else {
        return false;
    };
    let Ok((globals, _)) = registry_queue_init::<Probe>(&connection) else {
        return false;
    };
    globals.contents().with_list(|list| {
        compatible(|name, min| list.iter().any(|g| g.interface == name && g.version >= min))
    })
}

pub(super) fn prepare() -> std::io::Result<()> {
    let present = |name| env::var_os(name).is_some_and(|s| !s.is_empty());
    // An inherited WAYLAND_SOCKET is a one-shot connection owned by GPUI.
    if !present("WAYLAND_DISPLAY")
        || present("WAYLAND_SOCKET")
        || env::var_os("ZED_HEADLESS").is_some()
        || wayland_ready()
    {
        return Ok(());
    }
    if !present("DISPLAY") {
        return Err(std::io::Error::other(
            "Cannot connect to a compatible Wayland compositor (xdg_wm_base v2 required). No X11 display available.",
        ));
    }
    // Preserve argv, cwd and PID. Removing this variable only for the new
    // process makes GPUI choose X11 and prevents an exec loop.
    Err(Command::new(env::current_exe()?)
        .args(env::args_os().skip(1))
        .env_remove("WAYLAND_DISPLAY")
        .exec())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn old_shell_missing_seat_and_modern_wayland() {
        assert!(!compatible(
            |name, version| name != "xdg_wm_base" || version <= 1
        ));
        assert!(!compatible(|name, _| name != "wl_seat"));
        assert!(compatible(|name, version| match name {
            "xdg_wm_base" => version <= 2,
            "wl_compositor" => version <= 3,
            "wl_shm" => version <= 1,
            "wl_seat" => version <= 5,
            _ => false,
        }));
    }
}
