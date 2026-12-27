//! 매크로가 보낼 수 있는 키 목록. 여기 없는 키는 보낼 방법이 없다.

use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY,
    KEYEVENTF_KEYUP, KEYEVENTF_SCANCODE, SendInput, VIRTUAL_KEY,
};

macro_rules! keys {
    ($($variant:ident $name:literal $scan:literal $ext:literal),* $(,)?) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum Key { $($variant),* }

        impl Key {
            pub const ALL: &'static [Key] = &[$(Key::$variant),*];

            pub fn name(self) -> &'static str {
                match self { $(Key::$variant => $name),* }
            }

            /// (스캔 코드, 확장 키 여부). 로블록스는 가상 키보다 스캔 코드를 안정적으로 받는다.
            fn scan(self) -> (u16, bool) {
                match self { $(Key::$variant => ($scan, $ext)),* }
            }
        }
    };
}

keys! {
    W "w" 0x11 false, A "a" 0x1E false, S "s" 0x1F false, D "d" 0x20 false,
    Space "space" 0x39 false, E "e" 0x12 false, R "r" 0x13 false,
    Shift "shift" 0x2A false, Enter "enter" 0x1C false, Esc "esc" 0x01 false,
    Comma "comma" 0x33 false, Period "period" 0x34 false,
    PageUp "pageup" 0x49 true, PageDown "pagedown" 0x51 true,
    I "i" 0x17 false, O "o" 0x18 false,
    N1 "1" 0x02 false, N2 "2" 0x03 false, N3 "3" 0x04 false, N4 "4" 0x05 false,
    N5 "5" 0x06 false, N6 "6" 0x07 false, N7 "7" 0x08 false,
}

impl Key {
    pub fn parse(s: &str) -> Option<Key> {
        Key::ALL.iter().copied().find(|k| k.name() == s)
    }
}

/// 키를 실제로 누르고 떼는 곳. 시험에서는 가짜로 바꿔 끼운다.
pub trait KeySink {
    /// 성공하면 true.
    fn send(&mut self, key: Key, down: bool) -> bool;
}

pub struct SystemKeys;

impl KeySink for SystemKeys {
    fn send(&mut self, key: Key, down: bool) -> bool {
        let (scan, extended) = key.scan();
        let mut flags: KEYBD_EVENT_FLAGS = KEYEVENTF_SCANCODE;
        if extended {
            flags |= KEYEVENTF_EXTENDEDKEY;
        }
        if !down {
            flags |= KEYEVENTF_KEYUP;
        }
        let input = INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VIRTUAL_KEY(0),
                    wScan: scan,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        };
        // SAFETY: 올바르게 채운 INPUT 하나를 넘긴다.
        unsafe { SendInput(&[input], size_of::<INPUT>() as i32) == 1 }
    }
}

/// 어떤 키가 눌려 있는지 모를 때 쓰는 마지막 수단. 안 눌린 키를 떼는 것은 해가 없다.
pub fn release_every_key() {
    for &key in Key::ALL {
        SystemKeys.send(key, false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 이름으로_키를_되찾는다() {
        for &key in Key::ALL {
            assert_eq!(Key::parse(key.name()), Some(key));
        }
        assert_eq!(Key::parse("f4"), None);
    }

    #[test]
    fn 스캔_코드가_겹치지_않는다() {
        for (i, a) in Key::ALL.iter().enumerate() {
            for b in &Key::ALL[i + 1..] {
                assert_ne!(a.scan(), b.scan(), "{a:?} {b:?}");
            }
        }
    }
}
