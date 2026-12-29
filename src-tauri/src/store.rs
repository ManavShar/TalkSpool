//! The saved library, shared between the UI commands and the dictation threads.

use std::{path::PathBuf, sync::Mutex};
use talkspool_core::library::Library;
use tauri::{AppHandle, Emitter};

pub struct Store {
    app: AppHandle,
    path: PathBuf,
    library: Mutex<Library>,
}

impl Store {
    pub fn open(app: AppHandle, path: PathBuf) -> Self {
        let library = Mutex::new(Library::load(&path));
        Self { app, path, library }
    }

    pub fn read<T>(&self, get: impl FnOnce(&Library) -> T) -> T {
        get(&self.library.lock().unwrap())
    }

    /// Applies a change, tells the window, and saves it.
    pub fn update(&self, change: impl FnOnce(&mut Library)) -> anyhow::Result<()> {
        let mut library = self.library.lock().unwrap();
        change(&mut library);
        let _ = self.app.emit("library", &*library);
        library.save(&self.path)
    }
}
