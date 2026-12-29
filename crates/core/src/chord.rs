//! Push-to-talk logic for a two-modifier hotkey (Ctrl + Win).

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChordEvent {
    /// Both keys went down: start recording.
    Start,
    /// One of the keys was released: stop and transcribe.
    Stop,
    /// Another key joined in, so this was a shortcut such as Ctrl+Win+Left: discard.
    Cancel,
}

#[derive(Default)]
enum State {
    #[default]
    Idle,
    Active,
    /// Cancelled; wait for the chord to be released before it can start again.
    Blocked,
}

#[derive(Default)]
pub struct Chord(State);

impl Chord {
    /// Call for every key event with the current state of the two modifiers.
    /// `other_key_down` is true if the event is a press of any other key.
    pub fn update(&mut self, ctrl: bool, win: bool, other_key_down: bool) -> Option<ChordEvent> {
        let held = ctrl && win;
        match self.0 {
            State::Idle if held && !other_key_down => {
                self.0 = State::Active;
                Some(ChordEvent::Start)
            }
            State::Active if other_key_down => {
                self.0 = State::Blocked;
                Some(ChordEvent::Cancel)
            }
            State::Active if !held => {
                self.0 = State::Idle;
                Some(ChordEvent::Stop)
            }
            State::Blocked if !held => {
                self.0 = State::Idle;
                None
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Chord, ChordEvent::*};

    #[test]
    fn hold_and_release() {
        let mut c = Chord::default();
        assert_eq!(c.update(true, false, false), None);
        assert_eq!(c.update(true, true, false), Some(Start));
        // Windows repeats key-down while a key is held.
        assert_eq!(c.update(true, true, false), None);
        assert_eq!(c.update(true, false, false), Some(Stop));
        assert_eq!(c.update(false, false, false), None);
    }

    #[test]
    fn system_shortcut_cancels_until_released() {
        let mut c = Chord::default();
        assert_eq!(c.update(true, true, false), Some(Start));
        assert_eq!(c.update(true, true, true), Some(Cancel));
        assert_eq!(c.update(true, true, false), None);
        assert_eq!(c.update(false, true, false), None);
        assert_eq!(c.update(true, true, false), Some(Start));
    }

    #[test]
    fn ordinary_typing_does_nothing() {
        let mut c = Chord::default();
        assert_eq!(c.update(false, false, true), None);
        assert_eq!(c.update(true, false, true), None);
        assert_eq!(c.update(false, true, true), None);
    }
}
