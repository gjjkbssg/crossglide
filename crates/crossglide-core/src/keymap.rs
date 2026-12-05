use crate::keys::Key;

macro_rules! modifier_set {
    ($name:ident { $($flag:ident = $bit:expr),+ $(,)? }) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
        pub struct $name(u8);

        impl $name {
            pub const NONE: Self = Self(0);
            $(pub const $flag: Self = Self($bit);)+

            pub const fn with(self, other: Self) -> Self {
                Self(self.0 | other.0)
            }

            pub const fn without(self, other: Self) -> Self {
                Self(self.0 & !other.0)
            }

            pub const fn contains(self, other: Self) -> bool {
                self.0 & other.0 == other.0
            }

            pub const fn is_empty(self) -> bool {
                self.0 == 0
            }
        }
    };
}

modifier_set!(Mods { CMD = 1, CTRL = 2, OPT = 4, SHIFT = 8 });
modifier_set!(WinMods { CTRL = 1, ALT = 2, SHIFT = 4, WIN = 8 });

const PRESS_ORDER: [(WinMods, Key); 4] = [
    (WinMods::CTRL, Key::LEFT_CTRL),
    (WinMods::ALT, Key::LEFT_ALT),
    (WinMods::SHIFT, Key::LEFT_SHIFT),
    (WinMods::WIN, Key::LEFT_GUI),
];

fn physical_modifier_bit(key: Key) -> Option<u8> {
    (Key::LEFT_CTRL.0..=Key::RIGHT_GUI.0)
        .contains(&key.0)
        .then(|| 1 << (key.0 - Key::LEFT_CTRL.0))
}

fn physical_mods(held: u8) -> Mods {
    let class = |left: Key, right: Key, m: Mods| {
        let mask = physical_modifier_bit(left).unwrap_or(0) | physical_modifier_bit(right).unwrap_or(0);
        if held & mask != 0 { m } else { Mods::NONE }
    };
    class(Key::LEFT_GUI, Key::RIGHT_GUI, Mods::CMD)
        .with(class(Key::LEFT_CTRL, Key::RIGHT_CTRL, Mods::CTRL))
        .with(class(Key::LEFT_ALT, Key::RIGHT_ALT, Mods::OPT))
        .with(class(Key::LEFT_SHIFT, Key::RIGHT_SHIFT, Mods::SHIFT))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rule {
    pub mods: Mods,
    pub shift: bool,
    pub key: Key,
    pub to_mods: WinMods,
    pub to_key: Key,
}

impl Rule {
    pub fn parse(from: &str, to: &str) -> Result<Self, String> {
        let (from_mods, key) = parse_chord(from, |name| match name {
            "cmd" | "command" => Some(Mods::CMD),
            "ctrl" | "control" => Some(Mods::CTRL),
            "opt" | "option" | "alt" => Some(Mods::OPT),
            "shift" => Some(Mods::SHIFT),
            _ => None,
        })?;
        let (to_mods, to_key) = parse_chord(to, |name| match name {
            "ctrl" | "control" => Some(WinMods::CTRL),
            "alt" => Some(WinMods::ALT),
            "shift" => Some(WinMods::SHIFT),
            "win" => Some(WinMods::WIN),
            _ => None,
        })?;
        let mods = from_mods.iter().fold(Mods::NONE, |acc, m| acc.with(*m));
        Ok(Self {
            mods: mods.without(Mods::SHIFT),
            shift: mods.contains(Mods::SHIFT),
            key,
            to_mods: to_mods.iter().fold(WinMods::NONE, |acc, m| acc.with(*m)),
            to_key,
        })
    }
}

fn parse_chord<M>(chord: &str, modifier: impl Fn(&str) -> Option<M>) -> Result<(Vec<M>, Key), String> {
    let lower = chord.to_ascii_lowercase();
    let mut parts: Vec<&str> = lower.split('+').map(str::trim).collect();
    let key_name = parts
        .pop()
        .filter(|k| !k.is_empty())
        .ok_or_else(|| format!("`{chord}`: missing key"))?;
    let key = Key::from_name(key_name).ok_or_else(|| format!("`{chord}`: unknown key `{key_name}`"))?;
    let mods = parts
        .into_iter()
        .map(|name| modifier(name).ok_or_else(|| format!("`{chord}`: unknown modifier `{name}`")))
        .collect::<Result<_, _>>()?;
    Ok((mods, key))
}

pub const DEFAULT_RULES: &[(&str, &str)] = &[
    ("cmd+tab", "alt+tab"),
    ("cmd+space", "win"),
    ("cmd+q", "alt+f4"),
    ("cmd+m", "win+down"),
    ("cmd+left", "home"),
    ("cmd+right", "end"),
    ("cmd+up", "ctrl+home"),
    ("cmd+down", "ctrl+end"),
    ("opt+left", "ctrl+left"),
    ("opt+right", "ctrl+right"),
    ("opt+backspace", "ctrl+backspace"),
    ("opt+delete", "ctrl+delete"),
    ("cmd+shift+z", "ctrl+y"),
    ("cmd+lbracket", "alt+left"),
    ("cmd+rbracket", "alt+right"),
    ("cmd+shift+lbracket", "ctrl+shift+tab"),
    ("cmd+shift+rbracket", "ctrl+tab"),
    ("cmd+opt+left", "ctrl+shift+tab"),
    ("cmd+opt+right", "ctrl+tab"),
    ("cmd+shift+3", "win+printscreen"),
    ("cmd+shift+4", "win+shift+s"),
    ("cmd+shift+5", "win+shift+s"),
    ("ctrl+left", "win+ctrl+left"),
    ("ctrl+right", "win+ctrl+right"),
    ("ctrl+up", "win+tab"),
    ("ctrl+cmd+f", "f11"),
    ("ctrl+cmd+space", "win+period"),
    ("cmd+opt+esc", "ctrl+shift+esc"),
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeymapConfig {
    pub cmd: WinMods,
    pub ctrl: WinMods,
    pub opt: WinMods,
    pub rules: Vec<Rule>,
}

impl KeymapConfig {
    pub fn mac() -> Self {
        Self {
            cmd: WinMods::CTRL,
            ctrl: WinMods::CTRL,
            opt: WinMods::ALT,
            rules: DEFAULT_RULES
                .iter()
                .filter_map(|(from, to)| Rule::parse(from, to).ok())
                .collect(),
        }
    }

    pub fn literal() -> Self {
        Self {
            cmd: WinMods::WIN,
            ctrl: WinMods::CTRL,
            opt: WinMods::ALT,
            rules: Vec::new(),
        }
    }

    fn translate(&self, phys: Mods) -> WinMods {
        let pick = |m: Mods, to: WinMods| if phys.contains(m) { to } else { WinMods::NONE };
        pick(Mods::CMD, self.cmd)
            .with(pick(Mods::CTRL, self.ctrl))
            .with(pick(Mods::OPT, self.opt))
            .with(pick(Mods::SHIFT, WinMods::SHIFT))
    }

    fn find_rule(&self, phys: Mods, key: Key) -> Option<Rule> {
        let shifted = phys.contains(Mods::SHIFT);
        let matches = |r: &&Rule| r.key == key && r.mods == phys.without(Mods::SHIFT);
        self.rules
            .iter()
            .filter(matches)
            .find(|r| r.shift && shifted)
            .or_else(|| self.rules.iter().filter(matches).find(|r| !r.shift))
            .copied()
    }
}

impl Default for KeymapConfig {
    fn default() -> Self {
        Self::mac()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyOut {
    pub key: Key,
    pub down: bool,
}

#[derive(Debug, Clone, Copy)]
struct Latch {
    anchors: Mods,
    target: WinMods,
    transparent_shift: bool,
}

#[derive(Debug)]
pub struct KeyMapper {
    config: KeymapConfig,
    held: u8,
    remote: WinMods,
    alt_clean: bool,
    latch: Option<Latch>,
    down: Vec<(Key, Key)>,
    holds: Vec<(Key, u8)>,
}

impl KeyMapper {
    pub fn new(config: KeymapConfig) -> Self {
        Self {
            config,
            held: 0,
            remote: WinMods::NONE,
            alt_clean: false,
            latch: None,
            down: Vec::new(),
            holds: Vec::new(),
        }
    }

    pub fn enter(&mut self, held_modifiers: &[Key], out: &mut Vec<KeyOut>) {
        self.held = held_modifiers
            .iter()
            .filter_map(|k| physical_modifier_bit(*k))
            .fold(0, |acc, bit| acc | bit);
        self.latch = None;
        self.set_remote(self.config.translate(physical_mods(self.held)), out);
    }

    pub fn leave(&mut self, out: &mut Vec<KeyOut>) {
        while let Some((_, remote_key)) = self.down.pop() {
            self.unhold(remote_key, out);
        }
        self.set_remote(WinMods::NONE, out);
        self.latch = None;
        self.held = 0;
    }

    pub fn on_key(&mut self, key: Key, down: bool, out: &mut Vec<KeyOut>) {
        match physical_modifier_bit(key) {
            Some(bit) => self.on_modifier(bit, down, out),
            None if down => self.on_key_down(key, out),
            None => self.on_key_up(key, out),
        }
    }

    fn on_modifier(&mut self, bit: u8, down: bool, out: &mut Vec<KeyOut>) {
        let before = physical_mods(self.held);
        self.held = if down { self.held | bit } else { self.held & !bit };
        let after = physical_mods(self.held);
        if before == after {
            return;
        }
        let shift_only = before.without(Mods::SHIFT) == after.without(Mods::SHIFT);
        match self.latch {
            Some(latch) if after.contains(latch.anchors) && shift_only && latch.transparent_shift => {
                let shift = if after.contains(Mods::SHIFT) {
                    WinMods::SHIFT
                } else {
                    WinMods::NONE
                };
                self.set_remote(latch.target.with(shift), out);
            }
            _ => {
                self.latch = None;
                self.set_remote(self.config.translate(after), out);
            }
        }
    }

    fn on_key_down(&mut self, key: Key, out: &mut Vec<KeyOut>) {
        if let Some((_, remote_key)) = self.down.iter().find(|(physical, _)| *physical == key).copied() {
            if physical_modifier_bit(remote_key).is_none() {
                out.push(KeyOut {
                    key: remote_key,
                    down: true,
                });
            }
            return;
        }
        let phys = physical_mods(self.held);
        match self.config.find_rule(phys, key) {
            Some(rule) => {
                let transparent_shift = !rule.shift;
                let shift = if transparent_shift && phys.contains(Mods::SHIFT) {
                    WinMods::SHIFT
                } else {
                    WinMods::NONE
                };
                self.set_remote(rule.to_mods.with(shift), out);
                self.latch = Some(Latch {
                    anchors: rule.mods,
                    target: rule.to_mods,
                    transparent_shift,
                });
                self.press(key, rule.to_key, out);
            }
            None => {
                self.latch = None;
                self.set_remote(self.config.translate(phys), out);
                self.press(key, key, out);
            }
        }
    }

    fn on_key_up(&mut self, key: Key, out: &mut Vec<KeyOut>) {
        let Some(index) = self.down.iter().position(|(physical, _)| *physical == key) else {
            return;
        };
        let (_, remote_key) = self.down.remove(index);
        self.unhold(remote_key, out);
        if self.latch.is_some_and(|latch| latch.anchors.is_empty()) {
            self.latch = None;
            self.set_remote(self.config.translate(physical_mods(self.held)), out);
        }
    }

    fn press(&mut self, physical: Key, remote_key: Key, out: &mut Vec<KeyOut>) {
        self.hold(remote_key, out);
        self.down.push((physical, remote_key));
    }

    fn set_remote(&mut self, target: WinMods, out: &mut Vec<KeyOut>) {
        let release = self.remote.without(target);
        let press = target.without(self.remote);
        self.remote = target;
        let lone_alt = release.contains(WinMods::ALT) && self.alt_clean && self.hold_count(Key::LEFT_CTRL) == 0;
        if lone_alt {
            self.hold(Key::LEFT_CTRL, out);
        }
        for (class, key) in PRESS_ORDER.iter().rev() {
            if release.contains(*class) {
                self.unhold(*key, out);
            }
        }
        for (class, key) in PRESS_ORDER {
            if press.contains(class) {
                self.hold(key, out);
            }
        }
        if lone_alt {
            self.unhold(Key::LEFT_CTRL, out);
        }
    }

    fn hold_count(&self, key: Key) -> u8 {
        self.holds
            .iter()
            .find(|(k, _)| *k == key)
            .map_or(0, |(_, count)| *count)
    }

    fn hold(&mut self, key: Key, out: &mut Vec<KeyOut>) {
        let already_down = match self.holds.iter_mut().find(|(k, _)| *k == key) {
            Some((_, count)) => {
                *count = count.saturating_add(1);
                true
            }
            None => {
                self.holds.push((key, 1));
                false
            }
        };
        if !already_down || physical_modifier_bit(key).is_none() {
            self.alt_clean = key == Key::LEFT_ALT;
            out.push(KeyOut { key, down: true });
        }
    }

    fn unhold(&mut self, key: Key, out: &mut Vec<KeyOut>) {
        let Some(index) = self.holds.iter().position(|(k, _)| *k == key) else {
            return;
        };
        let remaining = self.holds.get_mut(index).map_or(0, |(_, count)| {
            *count = count.saturating_sub(1);
            *count
        });
        if remaining == 0 {
            self.holds.swap_remove(index);
            out.push(KeyOut { key, down: false });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    const CMD: Key = Key::LEFT_GUI;
    const CTRL: Key = Key::LEFT_CTRL;
    const OPT: Key = Key::LEFT_ALT;
    const SHIFT: Key = Key::LEFT_SHIFT;
    const E: Key = Key(0x08);

    fn name(key: Key) -> String {
        match key {
            Key::LEFT_CTRL => "ctrl".into(),
            Key::LEFT_ALT => "alt".into(),
            Key::LEFT_SHIFT => "shift".into(),
            Key::LEFT_GUI => "win".into(),
            Key::TAB => "tab".into(),
            Key::SPACE => "space".into(),
            Key::HOME => "home".into(),
            Key::LEFT => "left".into(),
            Key::C => "c".into(),
            Key::Y => "y".into(),
            Key::S => "s".into(),
            E => "e".into(),
            other => format!("{:#x}", other.0),
        }
    }

    fn trace(out: &[KeyOut]) -> String {
        out.iter()
            .map(|o| format!("{}{}", if o.down { '+' } else { '-' }, name(o.key)))
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn run(script: &[(Key, bool)]) -> String {
        let mut mapper = KeyMapper::new(KeymapConfig::mac());
        let mut out = Vec::new();
        for (key, down) in script {
            mapper.on_key(*key, *down, &mut out);
        }
        trace(&out)
    }

    #[test]
    fn command_shortcuts_become_control_shortcuts() {
        assert_eq!(
            run(&[(CMD, true), (Key::C, true), (Key::C, false), (CMD, false)]),
            "+ctrl +c -c -ctrl"
        );
    }

    #[test]
    fn control_stays_control() {
        assert_eq!(
            run(&[(CTRL, true), (Key::C, true), (Key::C, false), (CTRL, false)]),
            "+ctrl +c -c -ctrl"
        );
    }

    #[test]
    fn command_tab_holds_alt_across_repeated_tabs() {
        let script = [
            (CMD, true),
            (Key::TAB, true),
            (Key::TAB, false),
            (Key::TAB, true),
            (Key::TAB, false),
            (CMD, false),
        ];
        assert_eq!(run(&script), "+ctrl -ctrl +alt +tab -tab +tab -tab -alt");
    }

    #[test]
    fn shift_passes_through_a_latched_chord() {
        let script = [
            (CMD, true),
            (Key::TAB, true),
            (Key::TAB, false),
            (SHIFT, true),
            (Key::TAB, true),
            (Key::TAB, false),
            (SHIFT, false),
            (CMD, false),
        ];
        assert_eq!(run(&script), "+ctrl -ctrl +alt +tab -tab +shift +tab -tab -shift -alt");
    }

    #[test]
    fn option_arrow_jumps_by_word_without_a_lone_alt_tap() {
        let script = [(OPT, true), (Key::LEFT, true), (Key::LEFT, false), (OPT, false)];
        assert_eq!(run(&script), "+alt +ctrl -alt +left -left -ctrl");
    }

    #[test]
    fn lone_option_tap_never_reaches_windows_as_a_lone_alt_tap() {
        assert_eq!(run(&[(OPT, true), (OPT, false)]), "+alt +ctrl -alt -ctrl");
    }

    #[test]
    fn option_with_an_unmapped_key_is_plain_alt() {
        assert_eq!(
            run(&[(OPT, true), (E, true), (E, false), (OPT, false)]),
            "+alt +e -e -alt"
        );
    }

    #[test]
    fn command_space_taps_the_windows_key() {
        let script = [(CMD, true), (Key::SPACE, true), (Key::SPACE, false), (CMD, false)];
        assert_eq!(run(&script), "+ctrl -ctrl +win -win");
    }

    #[test]
    fn explicit_shift_rules_drop_shift_from_the_target() {
        let script = [
            (CMD, true),
            (SHIFT, true),
            (Key::Z, true),
            (Key::Z, false),
            (SHIFT, false),
            (CMD, false),
        ];
        assert_eq!(run(&script), "+ctrl +shift -shift +y -y -ctrl");
    }

    #[test]
    fn unmapped_key_after_a_latched_chord_restores_plain_translation() {
        let script = [
            (CMD, true),
            (Key::TAB, true),
            (Key::TAB, false),
            (Key::C, true),
            (Key::C, false),
            (CMD, false),
        ];
        assert_eq!(run(&script), "+ctrl -ctrl +alt +tab -tab -alt +ctrl +c -c -ctrl");
    }

    #[test]
    fn key_up_releases_the_key_that_was_actually_pressed() {
        let script = [(CMD, true), (Key::LEFT, true), (CMD, false), (Key::LEFT, false)];
        assert_eq!(run(&script), "+ctrl -ctrl +home -home");
    }

    #[test]
    fn auto_repeat_repeats_the_mapped_key() {
        let script = [
            (CMD, true),
            (Key::LEFT, true),
            (Key::LEFT, true),
            (Key::LEFT, false),
            (CMD, false),
        ];
        assert_eq!(run(&script), "+ctrl -ctrl +home +home -home");
    }

    #[test]
    fn leave_releases_everything_and_enter_adopts_held_modifiers() {
        let mut mapper = KeyMapper::new(KeymapConfig::mac());
        let mut out = Vec::new();
        mapper.enter(&[CMD], &mut out);
        mapper.on_key(Key::C, true, &mut out);
        mapper.leave(&mut out);
        mapper.on_key(Key::C, false, &mut out);
        assert_eq!(trace(&out), "+ctrl +c -c -ctrl");
    }

    #[test]
    fn literal_profile_sends_command_as_the_windows_key() {
        let mut mapper = KeyMapper::new(KeymapConfig::literal());
        let mut out = Vec::new();
        for (key, down) in [(CMD, true), (Key::TAB, true), (Key::TAB, false), (CMD, false)] {
            mapper.on_key(key, down, &mut out);
        }
        assert_eq!(trace(&out), "+win +tab -tab -win");
    }

    #[test]
    fn every_default_rule_parses() {
        for (from, to) in DEFAULT_RULES {
            Rule::parse(from, to).unwrap_or_else(|e| panic!("{from} -> {to}: {e}"));
        }
        assert_eq!(KeymapConfig::mac().rules.len(), DEFAULT_RULES.len());
    }

    #[test]
    fn bad_rules_are_reported() {
        assert!(Rule::parse("hyper+a", "ctrl+a").is_err());
        assert!(Rule::parse("cmd+a", "ctrl+nosuchkey").is_err());
        assert!(Rule::parse("cmd+", "ctrl+a").is_err());
        assert!(Rule::parse("cmd+a", "cmd+a").is_err());
    }

    #[test]
    fn no_remote_key_stays_down_once_every_physical_key_is_released() {
        let keys = [
            CMD,
            Key::RIGHT_GUI,
            CTRL,
            OPT,
            SHIFT,
            Key::RIGHT_SHIFT,
            Key::TAB,
            Key::SPACE,
            Key::LEFT,
            Key::C,
            Key::Z,
            Key::Q,
            Key::DIGIT_4,
            Key::BACKSPACE,
        ];
        let mut seed = 0x2545_F491_4F6C_DD1Du64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for round in 0..2000 {
            let mut mapper = KeyMapper::new(KeymapConfig::mac());
            let mut out = Vec::new();
            let mut physical: HashSet<Key> = HashSet::new();
            for _ in 0..(next() % 40) {
                let key = keys[(next() % keys.len() as u64) as usize];
                let down = !physical.contains(&key) || next() % 4 == 0;
                if down {
                    physical.insert(key);
                } else {
                    physical.remove(&key);
                }
                mapper.on_key(key, down, &mut out);
            }
            if round % 2 == 0 {
                for key in physical.drain() {
                    mapper.on_key(key, false, &mut out);
                }
            } else {
                mapper.leave(&mut out);
            }
            let mut remote: HashSet<Key> = HashSet::new();
            for o in &out {
                if o.down {
                    remote.insert(o.key);
                } else {
                    assert!(
                        remote.remove(&o.key),
                        "round {round}: released {} which was not down",
                        name(o.key)
                    );
                }
            }
            assert!(
                remote.is_empty(),
                "round {round}: stuck keys {:?} after {}",
                remote,
                trace(&out)
            );
        }
    }
}
