//! What the app is doing right now. Every change is pushed to the windows.

use serde::Serialize;
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, Manager};

use crate::hud::Hud;

#[derive(Clone, Serialize, PartialEq)]
#[serde(tag = "phase", rename_all = "snake_case")]
pub enum Phase {
    NeedsModel,
    Downloading {
        percent: u8,
    },
    Loading,
    /// The engine could not be downloaded or loaded; dictation is unavailable.
    Failed,
    Ready,
    /// `hands_free` means it was started by a click rather than by holding the hotkey.
    Recording {
        hands_free: bool,
    },
    Transcribing,
}

#[derive(Clone, Serialize)]
pub struct Snapshot {
    #[serde(flatten)]
    pub phase: Phase,
    pub error: Option<String>,
}

pub struct Status {
    app: AppHandle,
    current: Mutex<Snapshot>,
}

impl Status {
    pub fn new(app: AppHandle, phase: Phase) -> Self {
        Self {
            app,
            current: Mutex::new(Snapshot { phase, error: None }),
        }
    }

    pub fn snapshot(&self) -> Snapshot {
        self.current.lock().unwrap().clone()
    }

    pub fn set_phase(&self, phase: Phase) {
        self.update(|s| s.phase = phase);
    }

    pub fn update(&self, change: impl FnOnce(&mut Snapshot)) {
        {
            let mut current = self.current.lock().unwrap();
            change(&mut current);
            // Emitted under the lock so the windows receive changes in order.
            let _ = self.app.emit("status", current.clone());
        }
        self.app.state::<Hud>().refresh();
    }
}
