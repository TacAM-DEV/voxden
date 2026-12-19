//! Global push-to-talk key. Windows only: it asks for the key state, so it also
//! works while a game has the focus and it never swallows the key.

/// Mouse button 4: not used for typing.
pub const DEFAULT_KEY: u16 = 0x05;
pub const SUPPORTED: bool = cfg!(windows);

const ESCAPE: u16 = 0x1B;

#[cfg(windows)]
pub fn is_down(key: u16) -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    // SAFETY: no pointers involved; unknown codes return 0. The top bit means "down now".
    unsafe { GetAsyncKeyState(key as i32) < 0 }
}

#[cfg(not(windows))]
pub fn is_down(_key: u16) -> bool {
    false
}

pub enum Binding {
    Waiting,
    Cancelled,
    Key(u16),
}

/// Looks for a pressed key while the user chooses a new one.
pub fn poll_binding() -> Binding {
    if is_down(ESCAPE) {
        return Binding::Cancelled;
    }
    // Left and right mouse button are needed for the window. 0x10-0x12 are the generic
    // Shift/Ctrl/Alt codes, the codes for the left and right key follow at 0xA0.
    (0x04..=0xFE)
        .filter(|k| !(0x10..=0x12).contains(k))
        .find(|k| is_down(*k))
        .map_or(Binding::Waiting, Binding::Key)
}

pub fn name(key: u16) -> String {
    let fixed = match key {
        0x04 => "Middle mouse button",
        0x05 => "Mouse 4",
        0x06 => "Mouse 5",
        0x08 => "Backspace",
        0x09 => "Tab",
        0x0D => "Enter",
        0x13 => "Pause",
        0x14 => "Caps Lock",
        0x20 => "Space",
        0x21 => "Page Up",
        0x22 => "Page Down",
        0x23 => "End",
        0x24 => "Home",
        0x25 => "Left",
        0x26 => "Up",
        0x27 => "Right",
        0x28 => "Down",
        0x2D => "Insert",
        0x2E => "Delete",
        0x5B => "Left Win",
        0x5C => "Right Win",
        0x90 => "Num Lock",
        0x91 => "Scroll Lock",
        0xA0 => "Left Shift",
        0xA1 => "Right Shift",
        0xA2 => "Left Ctrl",
        0xA3 => "Right Ctrl",
        0xA4 => "Left Alt",
        0xA5 => "Right Alt",
        _ => "",
    };
    match key {
        _ if !fixed.is_empty() => fixed.into(),
        0x30..=0x39 | 0x41..=0x5A => char::from(key as u8).to_string(),
        0x60..=0x69 => format!("Numpad {}", key - 0x60),
        0x70..=0x87 => format!("F{}", key - 0x6F),
        _ => format!("Key 0x{key:02X}"),
    }
}
