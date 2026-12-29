//! Global Ctrl + Win push-to-talk, using a low-level keyboard hook. `RegisterHotKey` can't be
//! used because it doesn't report key releases or allow modifier-only hotkeys.

use anyhow::{bail, Result};
use std::{cell::RefCell, ptr::null_mut, sync::mpsc, thread};
use talkspool_core::chord::{Chord, ChordEvent};
use windows_sys::Win32::{
    Foundation::{LPARAM, LRESULT, WPARAM},
    System::LibraryLoader::GetModuleHandleW,
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

/// Marks key presses that this app injects, so that the hook ignores them.
pub const INJECTED_BY_US: usize = 0x484F_4C44;

const CTRL: [u16; 2] = [VK_LCONTROL, VK_RCONTROL];
const WIN: [u16; 2] = [VK_LWIN, VK_RWIN];

struct Hook {
    chord: Chord,
    on_event: Box<dyn Fn(ChordEvent)>,
}

thread_local! {
    static HOOK: RefCell<Option<Hook>> = const { RefCell::new(None) };
}

/// Installs the hook on its own thread. `on_event` runs inside the hook, which delays all keyboard
/// input on the PC, so it must return at once.
pub fn listen(on_event: impl Fn(ChordEvent) + Send + 'static) -> Result<()> {
    let (installed, result) = mpsc::channel();
    thread::spawn(move || {
        HOOK.set(Some(Hook {
            chord: Chord::default(),
            on_event: Box::new(on_event),
        }));
        unsafe {
            let hook = SetWindowsHookExW(
                WH_KEYBOARD_LL,
                Some(hook_proc),
                GetModuleHandleW(null_mut()),
                0,
            );
            let _ = installed.send(!hook.is_null());
            if hook.is_null() {
                return;
            }
            // Windows delivers hook calls through this thread's message loop.
            let mut msg: MSG = std::mem::zeroed();
            while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {}
        }
    });
    if !result.recv().unwrap_or(false) {
        bail!("Windows refused the global hotkey");
    }
    Ok(())
}

unsafe extern "system" fn hook_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let key = unsafe { &*(lparam as *const KBDLLHOOKSTRUCT) };
        if key.dwExtraInfo != INJECTED_BY_US {
            on_key(
                key.vkCode as u16,
                matches!(wparam as u32, WM_KEYDOWN | WM_SYSKEYDOWN),
            );
        }
    }
    unsafe { CallNextHookEx(null_mut(), code, wparam, lparam) }
}

fn on_key(vk: u16, down: bool) {
    // Windows updates its key state after the hook, so use the event itself for this key. Asking
    // Windows about the others means a missed release (lock screen, UAC) can't leave us stuck.
    let held = |keys: [u16; 2]| {
        keys.iter()
            .any(|&k| if k == vk { down } else { is_down(k) })
    };
    let is_modifier = CTRL.contains(&vk) || WIN.contains(&vk);
    HOOK.with_borrow_mut(|hook| {
        let Some(hook) = hook else { return };
        if let Some(event) = hook
            .chord
            .update(held(CTRL), held(WIN), down && !is_modifier)
        {
            (hook.on_event)(event);
        }
    });
}

pub fn is_down(vk: u16) -> bool {
    unsafe { GetAsyncKeyState(vk as i32) < 0 }
}
