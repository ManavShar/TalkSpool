// No console window in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(not(windows))]
compile_error!("TalkSpool is Windows-only. Use `cargo test` for the portable core crate.");

mod dictation;
mod hotkey;
mod hud;
mod paste;
mod recorder;
mod status;
mod store;

use dictation::Dictation;
use status::{Phase, Snapshot, Status};
use store::Store;
use talkspool_core::library::Library;
use tauri::{
    menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Manager, State, WindowEvent,
};

#[tauri::command]
fn get_status(status: State<Status>) -> Snapshot {
    status.snapshot()
}

/// Downloads the model if needed, then loads it. Also serves as "try again" after a failure.
#[tauri::command]
fn install_model(app: AppHandle) {
    dictation::prepare_engine(app, true);
}

#[tauri::command]
fn press_record(dictation: State<Dictation>) {
    dictation.press_button();
}

#[tauri::command]
fn get_library(store: State<Store>) -> Library {
    store.read(Library::clone)
}

/// Saves a change made in the window. Errors reach the UI as text.
fn edit(store: &Store, change: impl FnOnce(&mut Library)) -> Result<(), String> {
    store.update(change).map_err(|error| format!("{error:#}"))
}

#[tauri::command]
fn delete_entry(store: State<Store>, id: u64) -> Result<(), String> {
    edit(&store, |l| l.history.retain(|e| e.id != id))
}

#[tauri::command]
fn clear_history(store: State<Store>) -> Result<(), String> {
    edit(&store, |l| l.history.clear())
}

#[tauri::command]
fn save_term(store: State<Store>, word: String, heard_as: Vec<String>) -> Result<(), String> {
    edit(&store, |l| l.save_term(&word, &heard_as))
}

#[tauri::command]
fn delete_term(store: State<Store>, word: String) -> Result<(), String> {
    edit(&store, |l| l.dictionary.retain(|t| t.word != word))
}

#[tauri::command]
fn set_remove_fillers(store: State<Store>, on: bool) -> Result<(), String> {
    edit(&store, |l| l.remove_fillers = on)
}

fn show_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

fn main() {
    tauri::Builder::default()
        // Two copies would both paste. A second launch shows the first one's window instead.
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            show_window(app)
        }))
        .invoke_handler(tauri::generate_handler![
            get_status,
            install_model,
            press_record,
            get_library,
            delete_entry,
            clear_history,
            save_term,
            delete_term,
            set_remove_fillers
        ])
        .setup(|app| {
            let open = MenuItem::with_id(app, "open", "Open", true, None::<&str>)?;
            let quit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
            TrayIconBuilder::new()
                .icon(app.default_window_icon().expect("bundled icon").clone())
                .tooltip(&app.package_info().name)
                .menu(&Menu::with_items(app, &[&open, &quit])?)
                .show_menu_on_left_click(false)
                .on_menu_event(|app, event| match event.id().as_ref() {
                    "open" => show_window(app),
                    "quit" => app.exit(0),
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        show_window(tray.app_handle());
                    }
                })
                .build(app)?;

            hud::init(app)?;
            let handle = app.handle().clone();
            let library = app.path().app_local_data_dir()?.join("library.json");
            app.manage(Store::open(handle.clone(), library));
            app.manage(Status::new(handle.clone(), Phase::Loading));
            app.manage(dictation::start(handle.clone()));
            dictation::prepare_engine(handle, false);
            Ok(())
        })
        // Closing the window keeps dictation running in the tray.
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = window.hide();
            }
        })
        .run(tauri::generate_context!())
        .expect("failed to start the app");
}
