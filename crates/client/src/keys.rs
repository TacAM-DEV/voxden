//! Which keys are down right now, asked from the system. Nothing is intercepted, so every
//! program still sees its keys.
//!
//! Keys have the codes of Windows' virtual keys on every system, mouse buttons included.

use std::collections::BTreeSet;

use crate::lang;

pub use platform::Keyboard;

pub const ESCAPE: u16 = 0x1B;
/// Any of the two keys.
pub const SHIFT: u16 = 0x10;
pub const CTRL: u16 = 0x11;
pub const ALT: u16 = 0x12;
pub const LEFT_CTRL: u16 = 0xA2;
pub const RIGHT_ALT: u16 = 0xA5;

#[cfg(windows)]
mod platform {
    use super::*;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, MapVirtualKeyW, MAPVK_VK_TO_CHAR,
    };

    pub struct Keyboard;

    impl Keyboard {
        pub fn open() -> Option<Self> {
            Some(Self)
        }

        pub fn refresh(&mut self) {}

        pub fn is_down(&self, key: u16) -> bool {
            // SAFETY: no pointers involved; unknown codes return 0. The top bit means
            // "down now".
            unsafe { GetAsyncKeyState(key as i32) < 0 }
        }

        /// Without the left and right mouse button, which the window needs, and without
        /// the codes for "any Shift, Ctrl or Alt".
        pub fn down(&self) -> BTreeSet<u16> {
            (0x04..=0xFE)
                .filter(|k| !(SHIFT..=ALT).contains(k) && self.is_down(*k))
                .collect()
        }
    }

    /// The character on a key whose meaning depends on the keyboard layout.
    pub fn layout_char(key: u16) -> Option<char> {
        // SAFETY: no pointers involved. The top bit marks dead keys.
        let code = unsafe { MapVirtualKeyW(key as u32, MAPVK_VK_TO_CHAR) } & 0x7FFF_FFFF;
        char::from_u32(code).filter(|c| !c.is_control() && !c.is_whitespace())
    }
}

/// X11. Under Wayland this sees keys only while an X11 program has the focus.
#[cfg(not(windows))]
mod platform {
    use super::*;
    use x11rb::{
        connection::Connection,
        protocol::{xinput::ConnectionExt as _, xproto::ConnectionExt as _},
        rust_connection::RustConnection,
    };

    /// Keys without a Windows code: this plus the Latin-1 character on the key ...
    const CHARACTER: u16 = 0x100;
    /// ... or this plus the X11 keycode.
    const KEYCODE: u16 = 0x1000;
    /// The X server's first pointer, which all mice move.
    const MASTER_POINTER: u16 = 2;

    pub struct Keyboard {
        connection: RustConnection,
        root: u32,
        /// X11 keycode to our code.
        codes: Vec<u16>,
        down: BTreeSet<u16>,
    }

    impl Keyboard {
        pub fn open() -> Option<Self> {
            let (connection, screen) = x11rb::connect(None).ok()?;
            let setup = connection.setup();
            let root = setup.roots.get(screen)?.root;
            let (min, max) = (setup.min_keycode, setup.max_keycode);
            let map = connection
                .get_keyboard_mapping(min, max - min + 1)
                .ok()?
                .reply()
                .ok()?;
            let mut codes: Vec<u16> = (0..256).map(|k| KEYCODE + k).collect();
            let per_key = map.keysyms_per_keycode.max(1) as usize;
            for (i, symbols) in map.keysyms.chunks(per_key).enumerate() {
                if let Some(code) = from_keysym(symbols[0]) {
                    codes[min as usize + i] = code;
                }
            }
            connection
                .xinput_xi_query_version(2, 0)
                .ok()?
                .reply()
                .ok()?;
            Some(Self {
                connection,
                root,
                codes,
                down: BTreeSet::new(),
            })
        }

        pub fn refresh(&mut self) {
            // Without an answer, nothing may look as if it were held forever.
            self.down = self.query().unwrap_or_default();
        }

        fn query(&self) -> Option<BTreeSet<u16>> {
            let keys = self.connection.query_keymap().ok()?;
            let pointer = self
                .connection
                .xinput_xi_query_pointer(self.root, MASTER_POINTER)
                .ok()?;
            let keys = keys.reply().ok()?.keys;
            let buttons = pointer.reply().ok()?.buttons;
            let mut down: BTreeSet<u16> = (0..256)
                .filter(|k| keys[k / 8] & (1 << (k % 8)) != 0)
                .map(|k| self.codes[k])
                .collect();
            // 4 to 7 are the wheel.
            for (button, code) in [(2, 0x04), (8, 0x05), (9, 0x06)] {
                if buttons.first().is_some_and(|b| b & (1 << button) != 0) {
                    down.insert(code);
                }
            }
            Some(down)
        }

        pub fn is_down(&self, key: u16) -> bool {
            let any = |keys: &[u16]| keys.iter().any(|k| self.down.contains(k));
            match key {
                SHIFT => any(&[0xA0, 0xA1]),
                CTRL => any(&[0xA2, 0xA3]),
                ALT => any(&[0xA4, 0xA5]),
                _ => any(&[key]),
            }
        }

        /// Without the left and right mouse button, which the window needs.
        pub fn down(&self) -> BTreeSet<u16> {
            self.down.clone()
        }
    }

    /// Our code for the symbol a key gives without Shift.
    fn from_keysym(symbol: u32) -> Option<u16> {
        // The number pad without Num Lock: Home, Left, Up, Right, Down, Page Up,
        // Page Down, End, Begin, Insert.
        const PAD: [u16; 10] = [7, 4, 8, 6, 2, 9, 3, 1, 5, 0];
        Some(match symbol {
            0x20 => 0x20,
            0x30..=0x39 => symbol as u16,
            0x61..=0x7A => symbol as u16 - 0x20,
            0x21..=0xFF => CHARACTER + symbol as u16,
            0xFFBE..=0xFFD5 => (symbol - 0xFFBE) as u16 + 0x70,
            0xFF95..=0xFF9E => 0x60 + PAD[(symbol - 0xFF95) as usize],
            0xFFB0..=0xFFB9 => (symbol - 0xFFB0) as u16 + 0x60,
            0xFF9F | 0xFFAC | 0xFFAE => 0x6E,
            0xFFAA => 0x6A,
            0xFFAB => 0x6B,
            0xFFAD => 0x6D,
            0xFFAF => 0x6F,
            0xFF08 => 0x08,
            0xFF09 => 0x09,
            0xFF0D | 0xFF8D => 0x0D,
            0xFF13 => 0x13,
            0xFF14 => 0x91,
            0xFF1B => ESCAPE,
            0xFF50 => 0x24,
            0xFF51 => 0x25,
            0xFF52 => 0x26,
            0xFF53 => 0x27,
            0xFF54 => 0x28,
            0xFF55 => 0x21,
            0xFF56 => 0x22,
            0xFF57 => 0x23,
            0xFF63 => 0x2D,
            0xFF7F => 0x90,
            0xFFFF => 0x2E,
            0xFFE1 => 0xA0,
            0xFFE2 => 0xA1,
            0xFFE3 => LEFT_CTRL,
            0xFFE4 => 0xA3,
            0xFFE5 => 0x14,
            0xFFE9 => 0xA4,
            0xFFEA | 0xFE03 => RIGHT_ALT,
            0xFFEB => 0x5B,
            0xFFEC => 0x5C,
            _ => return None,
        })
    }

    /// The character on a key whose meaning depends on the keyboard layout.
    pub fn layout_char(key: u16) -> Option<char> {
        let c = char::from(u8::try_from(key.checked_sub(CHARACTER)?).ok()?);
        Some(c.to_uppercase().next().unwrap_or(c))
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn names_of_x11_keys() {
            let name_of = |symbol| name(from_keysym(symbol).unwrap());
            assert_eq!(name_of(0x6D), "M");
            assert_eq!(name_of(0xF6), "Ö");
            assert_eq!(name_of(0xFFC6), "F9");
            assert_eq!(name_of(0xFF9C), "Numpad 1");
            assert_eq!(name_of(0xFFE3), "Left Ctrl");
        }
    }
}

pub fn name(key: u16) -> String {
    let fixed = match key {
        0x04 => "Middle mouse button",
        0x05 => "Mouse 4",
        0x06 => "Mouse 5",
        0x08 => "Backspace",
        0x09 => "Tab",
        0x0D => "Enter",
        SHIFT => "Shift",
        CTRL => "Ctrl",
        ALT => "Alt",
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
        0x6A => "Numpad *",
        0x6B => "Numpad +",
        0x6D => "Numpad -",
        0x6E => "Numpad decimal",
        0x6F => "Numpad /",
        0x90 => "Num Lock",
        0x91 => "Scroll Lock",
        0xA0 => "Left Shift",
        0xA1 => "Right Shift",
        0xA2 => "Left Ctrl",
        0xA3 => "Right Ctrl",
        0xA4 => "Left Alt",
        0xA5 => "AltGr",
        _ => "",
    };
    match key {
        _ if !fixed.is_empty() => lang::key(fixed).into(),
        0x30..=0x39 | 0x41..=0x5A => char::from(key as u8).to_string(),
        0x60..=0x69 => lang::key_f("Numpad {}", &[&(key - 0x60)]),
        0x70..=0x87 => format!("F{}", key - 0x6F),
        _ => platform::layout_char(key)
            .map_or_else(|| lang::key_f("Key {key}", &[&key]), String::from),
    }
}
