//! Global hotkeys: they also work while a game has the focus.

use std::{
    collections::BTreeSet,
    sync::{atomic::Ordering::Relaxed, Arc},
    time::Duration,
};

use eframe::egui;
use serde::{Deserialize, Serialize};
use voxden_remote::Action;

use crate::{
    actions,
    controller::Shared,
    keys::{name, Keyboard, ALT, CTRL, ESCAPE, LEFT_CTRL, RIGHT_ALT, SHIFT},
};

/// Mouse button 4: not used for typing.
pub const DEFAULT_TALK_KEY: u16 = 0x05;

const POLL_INTERVAL: Duration = Duration::from_millis(10);
/// Keys that have to be held together, see [`crate::keys`] for the codes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hotkey {
    pub action: Action,
    /// Empty = not chosen yet.
    pub keys: BTreeSet<u16>,
}

/// Watches the keys until the program ends.
pub fn spawn(shared: Arc<Shared>, ctx: egui::Context) -> std::io::Result<()> {
    let Some(mut keyboard) = Keyboard::open() else {
        return Ok(());
    };
    std::thread::Builder::new()
        .name("hotkeys".into())
        .spawn(move || {
            let mut held = Vec::new();
            loop {
                std::thread::sleep(POLL_INTERVAL);
                let hotkeys = shared.settings.lock().unwrap().hotkeys.clone();
                keyboard.refresh();
                let pressed = update(&mut held, &hotkeys, |k| keyboard.is_down(k));
                let recording = shared.recording.load(Relaxed);
                let talk = held.iter().any(|h| h.action == Action::Talk);
                shared.talk_key.store(talk && !recording, Relaxed);
                if recording || shared.typing.load(Relaxed) {
                    continue;
                }
                for action in pressed {
                    actions::perform(&action, &shared);
                    ctx.request_repaint();
                }
            }
        })?;
    Ok(())
}

/// Brings `held` up to date and returns the actions whose last key just went down.
fn update(held: &mut Vec<Hotkey>, all: &[Hotkey], is_down: impl Fn(u16) -> bool) -> Vec<Action> {
    let now: Vec<Hotkey> = all
        .iter()
        .filter(|h| !h.keys.is_empty() && h.keys.iter().all(|k| is_down(*k)))
        .cloned()
        .collect();
    let pressed = now
        .iter()
        .filter(|h| !held.contains(h))
        // Ctrl + M must not also trigger a hotkey that is just M.
        .filter(|h| {
            let longer = |o: &Hotkey| o.keys.len() > h.keys.len() && o.keys.is_superset(&h.keys);
            !now.iter().any(longer)
        })
        .map(|h| h.action.clone())
        .collect();
    *held = now;
    pressed
}

#[derive(Debug, PartialEq, Eq)]
pub enum Recorded {
    Waiting,
    Cancelled,
    Keys(BTreeSet<u16>),
}

/// Collects the keys the user presses together, until the first one is released.
#[derive(Default)]
pub struct Recorder {
    keys: BTreeSet<u16>,
}

impl Recorder {
    pub fn poll(&mut self, keyboard: &mut Keyboard) -> Recorded {
        keyboard.refresh();
        self.push(keyboard.down())
    }

    fn push(&mut self, down: BTreeSet<u16>) -> Recorded {
        if down.contains(&ESCAPE) {
            return Recorded::Cancelled;
        }
        if self.keys.is_subset(&down) {
            self.keys = down;
            return Recorded::Waiting;
        }
        Recorded::Keys(simplify(std::mem::take(&mut self.keys)))
    }
}

/// In a combination it does not matter which of the two Shift, Ctrl or Alt keys is used.
pub fn simplify(mut keys: BTreeSet<u16>) -> BTreeSet<u16> {
    // Windows reports AltGr as left Ctrl and right Alt.
    if keys.contains(&RIGHT_ALT) {
        keys.remove(&LEFT_CTRL);
    }
    if keys.len() < 2 {
        return keys;
    }
    keys.into_iter()
        .map(|k| match k {
            0xA0 | 0xA1 => SHIFT,
            0xA2 | 0xA3 => CTRL,
            // AltGr stays itself: with "any Alt" the left one would trigger it too.
            0xA4 => ALT,
            _ => k,
        })
        .collect()
}

/// For example "Ctrl + Shift + M".
pub fn names(keys: &BTreeSet<u16>) -> String {
    let modifier = |k: &&u16| matches!(**k, SHIFT..=ALT | 0x5B | 0x5C | 0xA0..=0xA5);
    let (mut sorted, rest): (Vec<&u16>, Vec<&u16>) = keys.iter().partition(modifier);
    sorted.sort_by_key(|k| (**k != CTRL, **k));
    sorted.extend(rest);
    let names: Vec<String> = sorted.into_iter().map(|k| name(*k)).collect();
    names.join(" + ")
}

#[cfg(test)]
mod tests {
    use super::*;

    const M: u16 = 0x4D;

    fn hotkey(action: Action, keys: &[u16]) -> Hotkey {
        Hotkey {
            action,
            keys: keys.iter().copied().collect(),
        }
    }

    #[test]
    fn fires_once_per_press() {
        let all = [hotkey(Action::ToggleMicrophone, &[CTRL, M])];
        let mut held = Vec::new();
        let mut step = |down: &[u16]| update(&mut held, &all, |k| down.contains(&k)).len();
        assert_eq!(step(&[CTRL]), 0);
        assert_eq!(step(&[CTRL, M]), 1);
        assert_eq!(step(&[CTRL, M]), 0);
        assert_eq!(step(&[CTRL]), 0);
        // Other held keys, such as Shift in a game, do not matter.
        assert_eq!(step(&[CTRL, M, SHIFT]), 1);
    }

    #[test]
    fn longer_combination_wins() {
        let all = [
            hotkey(Action::ToggleSpeakers, &[M]),
            hotkey(Action::ToggleMicrophone, &[CTRL, M]),
            hotkey(Action::NextChannel, &[]),
        ];
        let press = |down: &[u16]| update(&mut Vec::new(), &all, |k| down.contains(&k));
        assert_eq!(press(&[M]), [Action::ToggleSpeakers]);
        assert_eq!(press(&[CTRL, M]), [Action::ToggleMicrophone]);
        assert_eq!(press(&[]), []);
    }

    #[test]
    fn records_until_a_key_is_released() {
        let mut recorder = Recorder::default();
        let keys = |k: &[u16]| k.iter().copied().collect::<BTreeSet<u16>>();
        assert_eq!(recorder.push(keys(&[])), Recorded::Waiting);
        assert_eq!(recorder.push(keys(&[LEFT_CTRL])), Recorded::Waiting);
        assert_eq!(recorder.push(keys(&[LEFT_CTRL, M])), Recorded::Waiting);
        let done = recorder.push(keys(&[LEFT_CTRL]));
        assert_eq!(done, Recorded::Keys(keys(&[CTRL, M])));
        assert_eq!(recorder.push(keys(&[ESCAPE])), Recorded::Cancelled);
    }

    #[test]
    fn modifiers() {
        let simple = |k: &[u16]| names(&simplify(k.iter().copied().collect()));
        assert_eq!(simple(&[0xA3]), "Right Ctrl");
        assert_eq!(simple(&[M, 0xA0, 0xA3]), "Ctrl + Shift + M");
        assert_eq!(simple(&[LEFT_CTRL, RIGHT_ALT]), "AltGr");
        assert_eq!(simple(&[LEFT_CTRL, RIGHT_ALT, M]), "AltGr + M");
    }
}
