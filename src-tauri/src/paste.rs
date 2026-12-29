//! Puts text into the focused app through the clipboard, then restores what was there.

use crate::hotkey::{is_down, INJECTED_BY_US};
use anyhow::{bail, Context, Result};
use arboard::{Clipboard, ImageData, SetExtWindows};
use std::{
    path::PathBuf,
    thread::sleep,
    time::{Duration, Instant},
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;

/// How long the target app gets to read the clipboard before it is restored.
const RESTORE_DELAY: Duration = Duration::from_millis(400);
const RELEASE_TIMEOUT: Duration = Duration::from_secs(300);
/// A key code that no keyboard or app uses.
const VK_UNASSIGNED: u16 = 0xE8;

pub fn paste(text: &str) -> Result<()> {
    // A held modifier would turn Ctrl+V into something else (Win+V, Ctrl+Shift+V...).
    wait_for_modifiers()?;

    let mut clipboard = Clipboard::new().context("Could not open the clipboard")?;
    let saved = Saved::take(&mut clipboard);
    clipboard
        .set()
        .exclude_from_history()
        .exclude_from_cloud()
        .text(text)
        .context("Could not write to the clipboard")?;

    let sent = send_keys(&[
        (VK_CONTROL, true),
        (VK_V, true),
        (VK_V, false),
        (VK_CONTROL, false),
    ]);
    if sent.is_ok() {
        sleep(RESTORE_DELAY);
    }
    // Don't undo a copy the user made in the meantime.
    if clipboard.get_text().is_ok_and(|now| now == text) {
        let _ = saved.restore(&mut clipboard);
    }
    sent
}

/// Windows opens the Start menu when Win is released with no other key pressed. Pressing a key
/// that does nothing prevents that.
pub fn suppress_start_menu() {
    let _ = send_keys(&[(VK_UNASSIGNED, true), (VK_UNASSIGNED, false)]);
}

fn wait_for_modifiers() -> Result<()> {
    let start = Instant::now();
    while [VK_CONTROL, VK_SHIFT, VK_MENU, VK_LWIN, VK_RWIN]
        .into_iter()
        .any(is_down)
    {
        if start.elapsed() > RELEASE_TIMEOUT {
            bail!("Could not paste because a modifier key was held down");
        }
        sleep(Duration::from_millis(10));
    }
    Ok(())
}

fn send_keys(keys: &[(u16, bool)]) -> Result<()> {
    let inputs: Vec<INPUT> = keys
        .iter()
        .map(|&(vk, down)| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: 0,
                    dwFlags: if down { 0 } else { KEYEVENTF_KEYUP },
                    time: 0,
                    dwExtraInfo: INJECTED_BY_US,
                },
            },
        })
        .collect();
    let sent = unsafe {
        SendInput(
            inputs.len() as u32,
            inputs.as_ptr(),
            std::mem::size_of::<INPUT>() as i32,
        )
    };
    if sent as usize != inputs.len() {
        bail!("Windows blocked the paste");
    }
    Ok(())
}

enum Saved {
    Files(Vec<PathBuf>),
    Html {
        html: String,
        text: Option<String>,
    },
    Text(String),
    Image(ImageData<'static>),
    /// Empty, or a format we can't put back.
    Nothing,
}

impl Saved {
    fn take(clipboard: &mut Clipboard) -> Self {
        if let Ok(files) = clipboard.get().file_list() {
            return Self::Files(files);
        }
        let text = clipboard.get_text().ok();
        if let Ok(html) = clipboard.get().html() {
            return Self::Html { html, text };
        }
        if let Some(text) = text {
            return Self::Text(text);
        }
        clipboard.get_image().map_or(Self::Nothing, Self::Image)
    }

    fn restore(self, clipboard: &mut Clipboard) -> Result<(), arboard::Error> {
        // Already in the clipboard history from when the user copied it.
        let set = clipboard.set().exclude_from_history();
        match self {
            Self::Files(files) => set.file_list(&files),
            Self::Html { html, text } => set.html(html, text),
            Self::Text(text) => set.text(text),
            Self::Image(image) => set.image(image),
            Self::Nothing => clipboard.clear(),
        }
    }
}
