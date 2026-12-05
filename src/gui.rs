//! The GPUI window behind `--gui`: Skykeep's iCloud Drive shell (`.dx`) layout in gpui.
//! Mirrors `Skykeep/src/screens/DriveView.tsx`; tokens in `theme`, navigation in `nav`.

mod nav;
mod theme;
mod ui;

use std::process::ExitCode;

/// Headless: no display, no window — `docs/PROOF.md`'s message, exit 1, no panic.
pub fn run() -> ExitCode {
    let has_display = ["DISPLAY", "WAYLAND_DISPLAY"].iter().any(|k| {
        std::env::var_os(k).is_some_and(|v| !v.is_empty())
    });
    if !has_display {
        eprintln!("osdrive: could not open a window: neither DISPLAY nor WAYLAND_DISPLAY is set. You can run in headless mode");
        eprintln!("osdrive: a Wayland/X11 session with a Vulkan driver is required for the GUI.");
        return ExitCode::FAILURE;
    }
    ui::open()
}
