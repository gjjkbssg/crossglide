#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Key(pub u16);

impl Key {
    pub const A: Self = Self(0x04);
    pub const C: Self = Self(0x06);
    pub const F: Self = Self(0x09);
    pub const M: Self = Self(0x10);
    pub const Q: Self = Self(0x14);
    pub const S: Self = Self(0x16);
    pub const V: Self = Self(0x19);
    pub const Y: Self = Self(0x1C);
    pub const Z: Self = Self(0x1D);
    pub const DIGIT_3: Self = Self(0x20);
    pub const DIGIT_4: Self = Self(0x21);
    pub const DIGIT_5: Self = Self(0x22);
    pub const ENTER: Self = Self(0x28);
    pub const ESCAPE: Self = Self(0x29);
    pub const BACKSPACE: Self = Self(0x2A);
    pub const TAB: Self = Self(0x2B);
    pub const SPACE: Self = Self(0x2C);
    pub const LEFT_BRACKET: Self = Self(0x2F);
    pub const RIGHT_BRACKET: Self = Self(0x30);
    pub const PERIOD: Self = Self(0x37);
    pub const F4: Self = Self(0x3D);
    pub const F11: Self = Self(0x44);
    pub const PRINT_SCREEN: Self = Self(0x46);
    pub const HOME: Self = Self(0x4A);
    pub const DELETE: Self = Self(0x4C);
    pub const END: Self = Self(0x4D);
    pub const RIGHT: Self = Self(0x4F);
    pub const LEFT: Self = Self(0x50);
    pub const DOWN: Self = Self(0x51);
    pub const UP: Self = Self(0x52);
    pub const LEFT_CTRL: Self = Self(0xE0);
    pub const LEFT_SHIFT: Self = Self(0xE1);
    pub const LEFT_ALT: Self = Self(0xE2);
    pub const LEFT_GUI: Self = Self(0xE3);
    pub const RIGHT_CTRL: Self = Self(0xE4);
    pub const RIGHT_SHIFT: Self = Self(0xE5);
    pub const RIGHT_ALT: Self = Self(0xE6);
    pub const RIGHT_GUI: Self = Self(0xE7);

    pub fn from_name(name: &str) -> Option<Self> {
        let name = name.trim().to_ascii_lowercase();
        if let [c] = name.as_bytes() {
            match c {
                b'a'..=b'z' => return Some(Self(0x04 + u16::from(c - b'a'))),
                b'1'..=b'9' => return Some(Self(0x1E + u16::from(c - b'1'))),
                b'0' => return Some(Self(0x27)),
                _ => {}
            }
        }
        if let Some(n) = name.strip_prefix('f').and_then(|n| n.parse::<u16>().ok()) {
            return match n {
                1..=12 => Some(Self(0x3A + n - 1)),
                13..=24 => Some(Self(0x68 + n - 13)),
                _ => None,
            };
        }
        NAMED_KEYS
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, usage)| Self(*usage))
    }

    pub fn is_modifier(self) -> bool {
        (Self::LEFT_CTRL.0..=Self::RIGHT_GUI.0).contains(&self.0)
    }

    pub fn windows_scancode(self) -> Option<u16> {
        WINDOWS_SCANCODES
            .iter()
            .find(|(usage, _)| *usage == self.0)
            .map(|(_, scan)| *scan)
    }

    pub fn windows_scan(self) -> Option<(u16, bool)> {
        self.windows_scancode()
            .map(|scan| (scan & 0x00FF, scan & 0xFF00 == 0xE000))
    }

    pub fn from_mac_keycode(keycode: u16) -> Option<Self> {
        MAC_KEYCODES
            .iter()
            .find(|(vk, _)| *vk == keycode)
            .map(|(_, usage)| Self(*usage))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Button {
    Left = 1,
    Right = 2,
    Middle = 3,
    Back = 4,
    Forward = 5,
}

impl Button {
    pub fn from_u8(v: u8) -> Option<Self> {
        [Self::Left, Self::Right, Self::Middle, Self::Back, Self::Forward]
            .into_iter()
            .find(|b| *b as u8 == v)
    }

    pub fn mask(self) -> u8 {
        1 << (self as u8)
    }
}

const MAC_DEVICE_MODIFIER_BITS: u64 = 0x207F;
const MAC_GENERIC_MODIFIER_BITS: u64 = 0x001E_0000;

pub fn mac_modifier_is_down(keycode: u16, flags: u64) -> Option<bool> {
    let (device, generic) = match keycode {
        0x3B => (0x0001, 0x0004_0000),
        0x38 => (0x0002, 0x0002_0000),
        0x3C => (0x0004, 0x0002_0000),
        0x37 => (0x0008, 0x0010_0000),
        0x36 => (0x0010, 0x0010_0000),
        0x3A => (0x0020, 0x0008_0000),
        0x3D => (0x0040, 0x0008_0000),
        0x3E => (0x2000, 0x0004_0000),
        _ => return None,
    };
    let has_device_bits = flags & MAC_DEVICE_MODIFIER_BITS != 0 || flags & MAC_GENERIC_MODIFIER_BITS == 0;
    Some(flags & if has_device_bits { device } else { generic } != 0)
}

pub fn windows_absolute(value: i32, origin: i32, extent: i32) -> i32 {
    let span = f64::from(extent.saturating_sub(1).max(1));
    (f64::from(value.saturating_sub(origin)) * 65535.0 / span)
        .round()
        .clamp(0.0, 65535.0) as i32
}

const NAMED_KEYS: &[(&str, u16)] = &[
    ("enter", 0x28),
    ("return", 0x28),
    ("esc", 0x29),
    ("escape", 0x29),
    ("backspace", 0x2A),
    ("tab", 0x2B),
    ("space", 0x2C),
    ("minus", 0x2D),
    ("equal", 0x2E),
    ("lbracket", 0x2F),
    ("rbracket", 0x30),
    ("backslash", 0x31),
    ("semicolon", 0x33),
    ("quote", 0x34),
    ("grave", 0x35),
    ("comma", 0x36),
    ("period", 0x37),
    ("slash", 0x38),
    ("capslock", 0x39),
    ("printscreen", 0x46),
    ("insert", 0x49),
    ("home", 0x4A),
    ("pageup", 0x4B),
    ("delete", 0x4C),
    ("end", 0x4D),
    ("pagedown", 0x4E),
    ("right", 0x4F),
    ("left", 0x50),
    ("down", 0x51),
    ("up", 0x52),
    ("menu", 0x65),
    ("mute", 0x7F),
    ("volumeup", 0x80),
    ("volumedown", 0x81),
    ("win", 0xE3),
];

const MAC_KEYCODES: &[(u16, u16)] = &[
    (0x00, 0x04),
    (0x01, 0x16),
    (0x02, 0x07),
    (0x03, 0x09),
    (0x04, 0x0B),
    (0x05, 0x0A),
    (0x06, 0x1D),
    (0x07, 0x1B),
    (0x08, 0x06),
    (0x09, 0x19),
    (0x0A, 0x64),
    (0x0B, 0x05),
    (0x0C, 0x14),
    (0x0D, 0x1A),
    (0x0E, 0x08),
    (0x0F, 0x15),
    (0x10, 0x1C),
    (0x11, 0x17),
    (0x12, 0x1E),
    (0x13, 0x1F),
    (0x14, 0x20),
    (0x15, 0x21),
    (0x16, 0x23),
    (0x17, 0x22),
    (0x18, 0x2E),
    (0x19, 0x26),
    (0x1A, 0x24),
    (0x1B, 0x2D),
    (0x1C, 0x25),
    (0x1D, 0x27),
    (0x1E, 0x30),
    (0x1F, 0x12),
    (0x20, 0x18),
    (0x21, 0x2F),
    (0x22, 0x0C),
    (0x23, 0x13),
    (0x24, 0x28),
    (0x25, 0x0F),
    (0x26, 0x0D),
    (0x27, 0x34),
    (0x28, 0x0E),
    (0x29, 0x33),
    (0x2A, 0x31),
    (0x2B, 0x36),
    (0x2C, 0x38),
    (0x2D, 0x11),
    (0x2E, 0x10),
    (0x2F, 0x37),
    (0x30, 0x2B),
    (0x31, 0x2C),
    (0x32, 0x35),
    (0x33, 0x2A),
    (0x35, 0x29),
    (0x36, 0xE7),
    (0x37, 0xE3),
    (0x38, 0xE1),
    (0x39, 0x39),
    (0x3A, 0xE2),
    (0x3B, 0xE0),
    (0x3C, 0xE5),
    (0x3D, 0xE6),
    (0x3E, 0xE4),
    (0x40, 0x6C),
    (0x41, 0x63),
    (0x43, 0x55),
    (0x45, 0x57),
    (0x47, 0x53),
    (0x48, 0x80),
    (0x49, 0x81),
    (0x4A, 0x7F),
    (0x4B, 0x54),
    (0x4C, 0x58),
    (0x4E, 0x56),
    (0x4F, 0x6D),
    (0x50, 0x6E),
    (0x51, 0x67),
    (0x52, 0x62),
    (0x53, 0x59),
    (0x54, 0x5A),
    (0x55, 0x5B),
    (0x56, 0x5C),
    (0x57, 0x5D),
    (0x58, 0x5E),
    (0x59, 0x5F),
    (0x5A, 0x6F),
    (0x5B, 0x60),
    (0x5C, 0x61),
    (0x5D, 0x89),
    (0x5E, 0x87),
    (0x60, 0x3E),
    (0x61, 0x3F),
    (0x62, 0x40),
    (0x63, 0x3C),
    (0x64, 0x41),
    (0x65, 0x42),
    (0x67, 0x44),
    (0x69, 0x68),
    (0x6A, 0x6B),
    (0x6B, 0x69),
    (0x6D, 0x43),
    (0x6E, 0x65),
    (0x6F, 0x45),
    (0x71, 0x6A),
    (0x72, 0x49),
    (0x73, 0x4A),
    (0x74, 0x4B),
    (0x75, 0x4C),
    (0x76, 0x3D),
    (0x77, 0x4D),
    (0x78, 0x3B),
    (0x79, 0x4E),
    (0x7A, 0x3A),
    (0x7B, 0x50),
    (0x7C, 0x4F),
    (0x7D, 0x51),
    (0x7E, 0x52),
];

const WINDOWS_SCANCODES: &[(u16, u16)] = &[
    (0x04, 0x1E),
    (0x05, 0x30),
    (0x06, 0x2E),
    (0x07, 0x20),
    (0x08, 0x12),
    (0x09, 0x21),
    (0x0A, 0x22),
    (0x0B, 0x23),
    (0x0C, 0x17),
    (0x0D, 0x24),
    (0x0E, 0x25),
    (0x0F, 0x26),
    (0x10, 0x32),
    (0x11, 0x31),
    (0x12, 0x18),
    (0x13, 0x19),
    (0x14, 0x10),
    (0x15, 0x13),
    (0x16, 0x1F),
    (0x17, 0x14),
    (0x18, 0x16),
    (0x19, 0x2F),
    (0x1A, 0x11),
    (0x1B, 0x2D),
    (0x1C, 0x15),
    (0x1D, 0x2C),
    (0x1E, 0x02),
    (0x1F, 0x03),
    (0x20, 0x04),
    (0x21, 0x05),
    (0x22, 0x06),
    (0x23, 0x07),
    (0x24, 0x08),
    (0x25, 0x09),
    (0x26, 0x0A),
    (0x27, 0x0B),
    (0x28, 0x1C),
    (0x29, 0x01),
    (0x2A, 0x0E),
    (0x2B, 0x0F),
    (0x2C, 0x39),
    (0x2D, 0x0C),
    (0x2E, 0x0D),
    (0x2F, 0x1A),
    (0x30, 0x1B),
    (0x31, 0x2B),
    (0x33, 0x27),
    (0x34, 0x28),
    (0x35, 0x29),
    (0x36, 0x33),
    (0x37, 0x34),
    (0x38, 0x35),
    (0x39, 0x3A),
    (0x3A, 0x3B),
    (0x3B, 0x3C),
    (0x3C, 0x3D),
    (0x3D, 0x3E),
    (0x3E, 0x3F),
    (0x3F, 0x40),
    (0x40, 0x41),
    (0x41, 0x42),
    (0x42, 0x43),
    (0x43, 0x44),
    (0x44, 0x57),
    (0x45, 0x58),
    (0x46, 0xE037),
    (0x47, 0x46),
    (0x49, 0xE052),
    (0x4A, 0xE047),
    (0x4B, 0xE049),
    (0x4C, 0xE053),
    (0x4D, 0xE04F),
    (0x4E, 0xE051),
    (0x4F, 0xE04D),
    (0x50, 0xE04B),
    (0x51, 0xE050),
    (0x52, 0xE048),
    (0x53, 0x45),
    (0x54, 0xE035),
    (0x55, 0x37),
    (0x56, 0x4A),
    (0x57, 0x4E),
    (0x58, 0xE01C),
    (0x59, 0x4F),
    (0x5A, 0x50),
    (0x5B, 0x51),
    (0x5C, 0x4B),
    (0x5D, 0x4C),
    (0x5E, 0x4D),
    (0x5F, 0x47),
    (0x60, 0x48),
    (0x61, 0x49),
    (0x62, 0x52),
    (0x63, 0x53),
    (0x64, 0x56),
    (0x65, 0xE05D),
    (0x67, 0x59),
    (0x68, 0x64),
    (0x69, 0x65),
    (0x6A, 0x66),
    (0x6B, 0x67),
    (0x6C, 0x68),
    (0x6D, 0x69),
    (0x6E, 0x6A),
    (0x6F, 0x6B),
    (0x70, 0x6C),
    (0x71, 0x6D),
    (0x72, 0x6E),
    (0x73, 0x76),
    (0x7F, 0xE020),
    (0x80, 0xE030),
    (0x81, 0xE02E),
    (0x87, 0x73),
    (0x89, 0x7D),
    (0xE0, 0x1D),
    (0xE1, 0x2A),
    (0xE2, 0x38),
    (0xE3, 0xE05B),
    (0xE4, 0xE01D),
    (0xE5, 0x36),
    (0xE6, 0xE038),
    (0xE7, 0xE05C),
];

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn every_mac_key_reaches_a_windows_scancode() {
        for (vk, usage) in MAC_KEYCODES {
            assert!(
                Key(*usage).windows_scancode().is_some(),
                "mac keycode {vk:#x} (usage {usage:#x}) has no scancode"
            );
        }
    }

    #[test]
    fn tables_have_no_duplicate_or_colliding_entries() {
        let vks: HashSet<_> = MAC_KEYCODES.iter().map(|(vk, _)| vk).collect();
        assert_eq!(vks.len(), MAC_KEYCODES.len());
        let mac_usages: HashSet<_> = MAC_KEYCODES.iter().map(|(_, u)| u).collect();
        assert_eq!(mac_usages.len(), MAC_KEYCODES.len());
        let usages: HashSet<_> = WINDOWS_SCANCODES.iter().map(|(u, _)| u).collect();
        assert_eq!(usages.len(), WINDOWS_SCANCODES.len());
        let scans: HashSet<_> = WINDOWS_SCANCODES.iter().map(|(_, s)| s).collect();
        assert_eq!(scans.len(), WINDOWS_SCANCODES.len());
    }

    #[test]
    fn well_known_keys_map_to_their_documented_codes() {
        assert_eq!(Key::from_mac_keycode(0x00), Some(Key::A));
        assert_eq!(Key::from_mac_keycode(0x37), Some(Key::LEFT_GUI));
        assert_eq!(Key::from_mac_keycode(0x7B), Some(Key::LEFT));
        assert_eq!(Key::from_mac_keycode(0x34), None);
        assert_eq!(Key::A.windows_scancode(), Some(0x1E));
        assert_eq!(Key::LEFT.windows_scancode(), Some(0xE04B));
        assert_eq!(Key::LEFT_GUI.windows_scancode(), Some(0xE05B));
        assert_eq!(Key::ENTER.windows_scancode(), Some(0x1C));
    }

    #[test]
    fn names_parse_to_keys() {
        assert_eq!(Key::from_name("a"), Some(Key::A));
        assert_eq!(Key::from_name("Z"), Some(Key::Z));
        assert_eq!(Key::from_name("3"), Some(Key::DIGIT_3));
        assert_eq!(Key::from_name("0"), Some(Key(0x27)));
        assert_eq!(Key::from_name("f4"), Some(Key::F4));
        assert_eq!(Key::from_name("f13"), Some(Key(0x68)));
        assert_eq!(Key::from_name("Left"), Some(Key::LEFT));
        assert_eq!(Key::from_name("win"), Some(Key::LEFT_GUI));
        assert_eq!(Key::from_name("f25"), None);
        assert_eq!(Key::from_name("nope"), None);
        for (name, usage) in NAMED_KEYS {
            assert!(Key(*usage).windows_scancode().is_some(), "{name} has no scancode");
        }
    }

    #[test]
    fn extended_scancodes_are_split_from_their_prefix() {
        assert_eq!(Key::A.windows_scan(), Some((0x1E, false)));
        assert_eq!(Key::LEFT.windows_scan(), Some((0x4B, true)));
        assert_eq!(Key::RIGHT_CTRL.windows_scan(), Some((0x1D, true)));
        assert_eq!(Key::LEFT_CTRL.windows_scan(), Some((0x1D, false)));
        assert_eq!(Key(0xFFFF).windows_scan(), None);
    }

    #[test]
    fn mac_modifier_state_prefers_per_key_bits_over_shared_flags() {
        const SHIFT: u64 = 0x0002_0000;
        const COMMAND: u64 = 0x0010_0000;
        assert_eq!(mac_modifier_is_down(0x38, SHIFT | 0x0002), Some(true));
        assert_eq!(mac_modifier_is_down(0x3C, SHIFT | 0x0002), Some(false));
        assert_eq!(mac_modifier_is_down(0x38, SHIFT | 0x0004), Some(false));
        assert_eq!(mac_modifier_is_down(0x37, COMMAND), Some(true));
        assert_eq!(mac_modifier_is_down(0x37, SHIFT), Some(false));
        assert_eq!(mac_modifier_is_down(0x37, 0x100), Some(false));
        assert_eq!(mac_modifier_is_down(0x3E, 0x0004_0000 | 0x2000), Some(true));
        assert_eq!(mac_modifier_is_down(0x00, COMMAND), None);
        for (keycode, _) in MAC_KEYCODES.iter().filter(|(_, usage)| Key(*usage).is_modifier()) {
            assert!(
                mac_modifier_is_down(*keycode, 0).is_some(),
                "modifier keycode {keycode:#x} is not classified"
            );
        }
    }

    #[test]
    fn absolute_coordinates_span_the_whole_virtual_desktop() {
        assert_eq!(windows_absolute(0, 0, 1920), 0);
        assert_eq!(windows_absolute(1919, 0, 1920), 65535);
        assert_eq!(windows_absolute(960, 0, 1921), 32768);
        assert_eq!(windows_absolute(-1920, -1920, 3840), 0);
        assert_eq!(windows_absolute(1919, -1920, 3840), 65535);
        assert_eq!(windows_absolute(5000, 0, 1920), 65535);
        assert_eq!(windows_absolute(-5, 0, 1920), 0);
        assert_eq!(windows_absolute(0, 0, 0), 0);
    }

    #[test]
    fn buttons_round_trip() {
        for b in [
            Button::Left,
            Button::Right,
            Button::Middle,
            Button::Back,
            Button::Forward,
        ] {
            assert_eq!(Button::from_u8(b as u8), Some(b));
        }
        assert_eq!(Button::from_u8(0), None);
        assert_eq!(Button::from_u8(6), None);
    }
}
