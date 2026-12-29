//! The small recording pill at the bottom of the screen. It must never take focus, because the
//! words get pasted into whichever app has it.

use std::{thread, time::Duration};
use tauri::{App, AppHandle, Emitter, Manager, PhysicalPosition, WebviewWindow};
use windows_sys::Win32::UI::WindowsAndMessaging::{ShowWindow, SW_HIDE, SW_SHOWNOACTIVATE};

use crate::status::{Phase, Status};

/// Gap between the pill and the taskbar, in logical pixels.
const MARGIN: f64 = 24.0;
const NOTICE: Duration = Duration::from_millis(3000);

pub fn init(app: &App) -> tauri::Result<()> {
    window(app.handle()).map_or(Ok(()), |w| w.set_ignore_cursor_events(true))
}

/// Shows the pill on the screen the mouse is on.
pub fn show(app: &AppHandle) {
    let Some(window) = window(app) else { return };
    let _ = place(app, &window);
    set_visible(&window, true);
}

pub fn hide(app: &AppHandle) {
    if let Some(window) = window(app) {
        set_visible(&window, false);
    }
}

/// Shows a message in the pill for a few seconds, for problems the user would otherwise miss.
pub fn notify(app: &AppHandle, message: &str) {
    let _ = app.emit("notice", message);
    show(app);
    let app = app.clone();
    thread::spawn(move || {
        thread::sleep(NOTICE);
        if !matches!(
            app.state::<Status>().snapshot().phase,
            Phase::Recording | Phase::Transcribing
        ) {
            hide(&app);
        }
    });
}

fn window(app: &AppHandle) -> Option<WebviewWindow> {
    app.get_webview_window("hud")
}

fn place(app: &AppHandle, window: &WebviewWindow) -> tauri::Result<()> {
    let mouse = app.cursor_position()?;
    let monitor = match app.monitor_from_point(mouse.x, mouse.y)? {
        Some(monitor) => monitor,
        None => match app.primary_monitor()? {
            Some(monitor) => monitor,
            None => return Ok(()),
        },
    };
    let area = monitor.work_area();
    // Moving first lets Windows resize the pill if this screen has a different scale.
    window.set_position(area.position)?;
    let size = window.outer_size()?;
    window.set_position(PhysicalPosition::new(
        area.position.x + (area.size.width as i32 - size.width as i32) / 2,
        area.position.y + area.size.height as i32
            - size.height as i32
            - (MARGIN * monitor.scale_factor()) as i32,
    ))
}

/// Tauri's own `show` can activate the window, so this calls Windows directly.
fn set_visible(window: &WebviewWindow, visible: bool) {
    if let Ok(hwnd) = window.hwnd() {
        unsafe {
            ShowWindow(
                hwnd.0 as _,
                if visible { SW_SHOWNOACTIVATE } else { SW_HIDE },
            )
        };
    }
}
