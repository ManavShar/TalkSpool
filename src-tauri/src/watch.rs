//! Notices when the user corrects pasted text, through UI Automation (what screen readers use).
//! Only text fields TalkSpool has just pasted into are read, and only for a few minutes.

use std::{
    sync::atomic::{AtomicU64, Ordering},
    thread,
    time::{Duration, Instant},
};
use talkspool_core::learn::{edits, Edit};
use windows::{
    core::Interface,
    Win32::{
        System::Com::{
            CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
        },
        UI::Accessibility::{
            CUIAutomation8, IUIAutomation2, IUIAutomationElement, IUIAutomationTextPattern,
            IUIAutomationValuePattern, UIA_TextPatternId, UIA_ValuePatternId,
        },
    },
};

const INTERVAL: Duration = Duration::from_millis(500);
/// Stop once nothing has changed for this long.
const IDLE: Duration = Duration::from_secs(60);
const LONGEST: Duration = Duration::from_secs(300);
/// Longer documents are skipped, as reading them over and over would slow the other app down.
const MAX_TEXT: i32 = 50_000;

/// Counts dictations, so that a new one ends the watch on the one before.
static CURRENT: AtomicU64 = AtomicU64::new(0);

/// Watches the focused text field, into which `pasted` has just gone. Calls `on_edits` at the end
/// if there were corrections.
pub fn start(pasted: String, on_edits: impl FnOnce(Vec<Edit>) + Send + 'static) {
    let turn = CURRENT.fetch_add(1, Ordering::SeqCst) + 1;
    thread::spawn(move || {
        // Fields that can't be read (or are password fields) are simply not learned from.
        if let Ok(Some(found)) = watch(&pasted, IDLE, || CURRENT.load(Ordering::SeqCst) == turn) {
            if !found.is_empty() {
                on_edits(found);
            }
        }
    });
}

fn watch(
    pasted: &str,
    idle: Duration,
    current: impl Fn() -> bool,
) -> windows::core::Result<Option<Vec<Edit>>> {
    let field = Field::focused()?;
    // Some apps only start describing their text when first asked, so allow a few tries.
    let mut before = None;
    for _ in 0..6 {
        before = field.text().filter(|t| edits(t, t, pasted).is_some());
        if before.is_some() {
            break;
        }
        thread::sleep(INTERVAL);
    }
    let Some(before) = before else {
        return Ok(None);
    };

    let started = Instant::now();
    let mut changed = Instant::now();
    let mut last = before.clone();
    let mut found = None;
    while current() && changed.elapsed() < idle && started.elapsed() < LONGEST {
        thread::sleep(INTERVAL);
        let Some(now) = field.text() else { break };
        if now != last {
            changed = Instant::now();
            last = now;
        } else if let Some(edits) = edits(&before, &now, pasted) {
            // Unchanged since the last look, so this isn't a half-typed word. Once a message is
            // sent its text is gone, and the corrections seen before that are kept.
            found = Some(edits);
        }
    }
    Ok(found)
}

struct Field(IUIAutomationElement);

impl Field {
    fn focused() -> windows::core::Result<Self> {
        unsafe {
            // Harmless if this thread is already set up.
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let automation: IUIAutomation2 =
                CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)?;
            // Don't wait long for apps that have stopped responding.
            automation.SetConnectionTimeout(2000)?;
            automation.SetTransactionTimeout(2000)?;
            Ok(Self(automation.GetFocusedElement()?))
        }
    }

    fn text(&self) -> Option<String> {
        unsafe {
            if self.0.CurrentIsPassword().ok()?.as_bool() {
                return None;
            }
            let from_text = || {
                let pattern = self.0.GetCurrentPattern(UIA_TextPatternId).ok()?;
                let pattern: IUIAutomationTextPattern = pattern.cast().ok()?;
                let text = pattern.DocumentRange().ok()?.GetText(MAX_TEXT + 1).ok()?;
                (text.len() <= MAX_TEXT as usize).then(|| text.to_string())
            };
            let from_value = || {
                let pattern = self.0.GetCurrentPattern(UIA_ValuePatternId).ok()?;
                let pattern: IUIAutomationValuePattern = pattern.cast().ok()?;
                let text = pattern.CurrentValue().ok()?;
                (text.len() <= MAX_TEXT as usize).then(|| text.to_string())
            };
            from_text().or_else(from_value)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use windows_sys::Win32::UI::WindowsAndMessaging::*;

    /// A real text box on the real desktop: paste into it, correct a word, and see it noticed.
    #[test]
    fn notices_a_correction_in_another_text_field() {
        let (sender, receiver) = mpsc::channel();
        thread::spawn(move || unsafe {
            let class: Vec<u16> = "EDIT\0".encode_utf16().collect();
            let style = WS_OVERLAPPEDWINDOW | WS_VISIBLE | ES_MULTILINE as u32;
            let edit = CreateWindowExW(
                WS_EX_TOPMOST,
                class.as_ptr(),
                class.as_ptr(),
                style,
                100,
                100,
                600,
                300,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
            );
            SetForegroundWindow(edit);
            sender.send(edit as usize).unwrap();
            let mut msg: MSG = std::mem::zeroed();
            while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        });
        let edit = receiver.recv().unwrap();
        thread::sleep(Duration::from_secs(1));

        arboard::Clipboard::new().unwrap().set_text("mine").unwrap();
        crate::paste::paste("Deploy it to cooper netties today. ").unwrap();
        assert_eq!(
            arboard::Clipboard::new().unwrap().get_text().unwrap(),
            "mine"
        );

        thread::spawn(move || {
            thread::sleep(Duration::from_secs(2));
            let fixed: Vec<u16> = "Deploy it to Kubernetes today. Thanks\0"
                .encode_utf16()
                .collect();
            unsafe { SendMessageW(edit as _, WM_SETTEXT, 0, fixed.as_ptr() as isize) };
        });
        let found = watch(
            "Deploy it to cooper netties today. ",
            Duration::from_secs(4),
            || true,
        );
        let expected = Edit {
            heard: "cooper netties".into(),
            word: "Kubernetes".into(),
        };
        assert_eq!(found.unwrap(), Some(vec![expected]));
    }
}
