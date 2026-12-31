//! The floating bar at the bottom of the screen: a small button at rest, a waveform while
//! recording. It must never take focus, because the words get pasted into whichever app has it.

use crate::{
    status::{Phase, Status},
    store::Store,
};
use serde::Serialize;
use std::{
    sync::{
        atomic::{AtomicIsize, Ordering},
        mpsc::{channel, Receiver, RecvTimeoutError, Sender},
        Mutex,
    },
    thread,
    time::{Duration, Instant},
};
use tauri::{AppHandle, Emitter, LogicalSize, Manager, PhysicalPosition, WebviewWindow};
use windows_sys::Win32::{
    Foundation::HWND,
    UI::{
        Shell::{
            SHQueryUserNotificationState, QUNS_BUSY, QUNS_PRESENTATION_MODE,
            QUNS_RUNNING_D3D_FULL_SCREEN,
        },
        WindowsAndMessaging::{
            GetForegroundWindow, SetForegroundWindow, SetWindowPos, ShowWindow, HWND_TOPMOST,
            SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SW_HIDE, SW_SHOWNOACTIVATE,
        },
    },
};

/// Gap between the bar and the taskbar, in logical pixels.
const MARGIN: f64 = 10.0;
const NOTICE: Duration = Duration::from_secs(3);
/// How often to check whether the bar should move to another screen or make way for a full-screen
/// app.
const TICK: Duration = Duration::from_millis(500);

#[derive(Clone, PartialEq, Serialize)]
#[serde(tag = "view", rename_all = "snake_case")]
pub enum View {
    Hidden,
    Idle,
    /// `hands_free` means it was started by a click, so it needs buttons to end it.
    Recording {
        hands_free: bool,
    },
    Transcribing,
    Notice {
        message: String,
    },
}

impl View {
    /// Window size in logical pixels. The window blocks clicks on what is behind it, so it is no
    /// larger than what it shows.
    fn size(&self) -> (f64, f64) {
        match self {
            Self::Hidden | Self::Idle => (84.0, 30.0),
            _ => (300.0, 52.0),
        }
    }
}

enum Message {
    Refresh,
    Notice(String),
}

pub struct Hud {
    messages: Mutex<Sender<Message>>,
    view: Mutex<View>,
    /// The window that had focus when the mouse reached the bar.
    target: AtomicIsize,
}

impl Hud {
    /// Everything that touches the window happens on one thread, in order.
    pub fn start(app: AppHandle) -> Self {
        let (messages, queue) = channel();
        thread::spawn(move || run(&app, queue));
        Self {
            messages: Mutex::new(messages),
            view: Mutex::new(View::Hidden),
            target: AtomicIsize::new(0),
        }
    }

    pub fn view(&self) -> View {
        self.view.lock().unwrap().clone()
    }

    /// Call after anything that affects what the bar shows.
    pub fn refresh(&self) {
        let _ = self.messages.lock().unwrap().send(Message::Refresh);
    }

    /// Shows a message for a few seconds, for things the user would otherwise miss.
    pub fn notify(&self, message: impl Into<String>) {
        let message = Message::Notice(message.into());
        let _ = self.messages.lock().unwrap().send(message);
    }

    /// Remembers which app is in use, just before the bar is clicked.
    pub fn remember_target(&self) {
        let window = unsafe { GetForegroundWindow() };
        if !window.is_null() {
            self.target.store(window as isize, Ordering::Relaxed);
        }
    }

    /// The bar is set up not to take focus. If a click gave it focus anyway, give it back.
    pub fn restore_target(&self, app: &AppHandle) {
        let target = self.target.load(Ordering::Relaxed);
        let bar = window(app).and_then(|w| w.hwnd().ok()).map(|h| h.0);
        unsafe {
            if target != 0 && bar == Some(GetForegroundWindow()) {
                SetForegroundWindow(target as HWND);
            }
        }
    }
}

fn window(app: &AppHandle) -> Option<WebviewWindow> {
    app.get_webview_window("hud")
}

fn run(app: &AppHandle, messages: Receiver<Message>) {
    let mut notice: Option<(String, Instant)> = None;
    let mut shown = View::Hidden;
    let mut position = None;
    loop {
        match messages.recv_timeout(TICK) {
            Ok(Message::Notice(message)) => notice = Some((message, Instant::now())),
            Ok(Message::Refresh) | Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        notice = notice.filter(|(_, since)| since.elapsed() < NOTICE);
        let view = choose(app, notice.as_ref().map(|(message, _)| message));
        let Some(window) = window(app) else { continue };

        let changed = view != shown;
        if changed {
            *app.state::<Hud>().view.lock().unwrap() = view.clone();
            let _ = app.emit("hud", &view);
            if view.size() != shown.size() {
                let (width, height) = view.size();
                let _ = window.set_size(LogicalSize::new(width, height));
                position = None;
            }
        }
        if view != View::Hidden {
            // Follows the mouse between screens at rest, but stays put while in use.
            if changed || view == View::Idle {
                let _ = place(app, &window, &view, &mut position);
            }
        }
        if changed {
            set_visible(&window, view != View::Hidden);
        }
        shown = view;
    }
}

fn choose(app: &AppHandle, notice: Option<&String>) -> View {
    match app.state::<Status>().snapshot().phase {
        Phase::Recording { hands_free } => View::Recording { hands_free },
        Phase::Transcribing => View::Transcribing,
        phase => match notice {
            Some(message) => View::Notice {
                message: message.clone(),
            },
            None if phase == Phase::Ready
                && app.state::<Store>().read(|l| l.show_bar)
                && !full_screen_app() =>
            {
                View::Idle
            }
            None => View::Hidden,
        },
    }
}

/// Whether a full-screen video, game or presentation is showing.
fn full_screen_app() -> bool {
    let mut state = 0;
    let known = unsafe { SHQueryUserNotificationState(&mut state) } == 0;
    known
        && matches!(
            state,
            QUNS_BUSY | QUNS_RUNNING_D3D_FULL_SCREEN | QUNS_PRESENTATION_MODE
        )
}

/// Puts the bar at the bottom of the screen the mouse is on, unless it is there already.
fn place(
    app: &AppHandle,
    window: &WebviewWindow,
    view: &View,
    position: &mut Option<PhysicalPosition<i32>>,
) -> tauri::Result<()> {
    let mouse = app.cursor_position()?;
    let monitor = match app.monitor_from_point(mouse.x, mouse.y)? {
        Some(monitor) => monitor,
        None => match app.primary_monitor()? {
            Some(monitor) => monitor,
            None => return Ok(()),
        },
    };
    let area = monitor.work_area();
    let scale = monitor.scale_factor();
    let (width, height) = view.size();
    let target = PhysicalPosition::new(
        area.position.x + (area.size.width as i32 - (width * scale) as i32) / 2,
        area.position.y + area.size.height as i32 - ((height + MARGIN) * scale) as i32,
    );
    if *position != Some(target) {
        window.set_position(target)?;
        // Windows may have rescaled it on the way to a screen with another scale.
        window.set_size(LogicalSize::new(width, height))?;
        *position = Some(target);
    }
    Ok(())
}

/// Tauri's own `show` can activate the window, so this calls Windows directly.
fn set_visible(window: &WebviewWindow, visible: bool) {
    let Ok(hwnd) = window.hwnd() else { return };
    let hwnd = hwnd.0 as HWND;
    unsafe {
        ShowWindow(hwnd, if visible { SW_SHOWNOACTIVATE } else { SW_HIDE });
        if visible {
            // Another app may have gone on top since.
            let keep = SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE;
            SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, keep);
        }
    }
}
