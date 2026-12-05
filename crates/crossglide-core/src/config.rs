use serde::Deserialize;

use crate::crypto::Psk;
use crate::host::HostConfig;
use crate::keymap::{KeymapConfig, Rule, WinMods};
use crate::pointer::Side;

pub const DEFAULT_PORT: u16 = 47800;

#[derive(Debug, Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct RawConfig {
    key: Option<String>,
    port: Option<u16>,
    #[serde(default)]
    host: RawHost,
    #[serde(default)]
    agent: RawAgent,
    #[serde(default)]
    keymap: RawKeymap,
    #[serde(default)]
    clipboard: RawClipboard,
}

#[derive(Debug, Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct RawClipboard {
    enabled: Option<bool>,
}

#[derive(Debug, Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct RawHost {
    side: Option<String>,
    speed: Option<f64>,
    scroll_speed: Option<f64>,
    invert_scroll: Option<bool>,
    smooth_scroll: Option<bool>,
}

#[derive(Debug, Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct RawAgent {
    host: Option<String>,
}

#[derive(Debug, Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct RawKeymap {
    profile: Option<String>,
    cmd: Option<String>,
    ctrl: Option<String>,
    opt: Option<String>,
    #[serde(default)]
    rules: Vec<RawRule>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRule {
    from: String,
    to: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Config {
    pub key: Option<Psk>,
    pub port: u16,
    pub host: HostConfig,
    pub agent_host: Option<String>,
    pub clipboard: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            key: None,
            port: DEFAULT_PORT,
            host: HostConfig::default(),
            agent_host: None,
            clipboard: true,
        }
    }
}

fn positive(name: &str, value: Option<f64>, default: f64) -> Result<f64, String> {
    match value {
        None => Ok(default),
        Some(v) if v.is_finite() && v > 0.0 => Ok(v),
        Some(v) => Err(format!("{name} must be a positive number, got {v}")),
    }
}

fn target_modifier(name: &str, value: Option<String>, default: WinMods) -> Result<WinMods, String> {
    match value.as_deref().map(str::trim) {
        None => Ok(default),
        Some("ctrl") => Ok(WinMods::CTRL),
        Some("alt") => Ok(WinMods::ALT),
        Some("win") => Ok(WinMods::WIN),
        Some(other) => Err(format!(
            "keymap.{name} must be \"ctrl\", \"alt\" or \"win\", got \"{other}\""
        )),
    }
}

impl Config {
    pub fn parse(text: &str) -> Result<Self, String> {
        let raw: RawConfig = toml::from_str(text).map_err(|e| e.to_string())?;
        let key = match raw.key {
            None => None,
            Some(hex) => Some(Psk::from_hex(&hex).ok_or("key must be 64 hexadecimal characters")?),
        };
        let mut keymap = match raw.keymap.profile.as_deref() {
            None | Some("mac") => KeymapConfig::mac(),
            Some("literal") => KeymapConfig::literal(),
            Some(other) => {
                return Err(format!(
                    "keymap.profile must be \"mac\" or \"literal\", got \"{other}\""
                ));
            }
        };
        keymap.cmd = target_modifier("cmd", raw.keymap.cmd, keymap.cmd)?;
        keymap.ctrl = target_modifier("ctrl", raw.keymap.ctrl, keymap.ctrl)?;
        keymap.opt = target_modifier("opt", raw.keymap.opt, keymap.opt)?;
        let mut rules = raw
            .keymap
            .rules
            .iter()
            .map(|r| Rule::parse(&r.from, &r.to))
            .collect::<Result<Vec<_>, _>>()?;
        rules.append(&mut keymap.rules);
        keymap.rules = rules;
        let defaults = HostConfig::default();
        let side = match raw.host.side {
            None => defaults.side,
            Some(name) => Side::from_name(&name)
                .ok_or_else(|| format!("host.side must be left, right, top or bottom, got \"{name}\""))?,
        };
        Ok(Self {
            key,
            port: raw.port.unwrap_or(DEFAULT_PORT),
            host: HostConfig {
                side,
                speed: positive("host.speed", raw.host.speed, defaults.speed)?,
                scroll_speed: positive("host.scroll_speed", raw.host.scroll_speed, defaults.scroll_speed)?,
                invert_scroll: raw.host.invert_scroll.unwrap_or(defaults.invert_scroll),
                smooth_scroll: raw.host.smooth_scroll.unwrap_or(defaults.smooth_scroll),
                keymap,
            },
            agent_host: raw.agent.host.map(|h| h.trim().to_owned()).filter(|h| !h.is_empty()),
            clipboard: raw.clipboard.enabled.unwrap_or(true),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keymap::Mods;
    use crate::keys::Key;

    #[test]
    fn an_empty_file_is_the_default_configuration() {
        assert_eq!(Config::parse("").unwrap(), Config::default());
    }

    #[test]
    fn every_setting_is_read() {
        let key = Psk::generate().unwrap();
        let text = format!(
            r#"
            key = "{}"
            port = 5000
            [host]
            side = "left"
            speed = 1.5
            scroll_speed = 0.5
            invert_scroll = true
            smooth_scroll = false
            [agent]
            host = " 192.168.1.20 "
            [clipboard]
            enabled = false
            [keymap]
            cmd = "win"
            [[keymap.rules]]
            from = "cmd+m"
            to = "ctrl+m"
            "#,
            key.to_hex()
        );
        let config = Config::parse(&text).unwrap();
        assert_eq!(config.key, Some(key));
        assert_eq!(config.port, 5000);
        assert_eq!(config.host.side, Side::Left);
        assert_eq!(config.host.speed, 1.5);
        assert_eq!(config.host.scroll_speed, 0.5);
        assert!(config.host.invert_scroll);
        assert!(!config.host.smooth_scroll);
        assert_eq!(config.agent_host.as_deref(), Some("192.168.1.20"));
        assert!(!config.clipboard);
        assert_eq!(config.host.keymap.cmd, WinMods::WIN);
        let first = config.host.keymap.rules.first().unwrap();
        assert_eq!(
            (first.mods, first.key, first.to_mods, first.to_key),
            (Mods::CMD, Key::M, WinMods::CTRL, Key::M)
        );
        assert_eq!(config.host.keymap.rules.len(), KeymapConfig::mac().rules.len() + 1);
    }

    #[test]
    fn mistakes_are_rejected_with_a_reason() {
        for (text, needle) in [
            ("sped = 2", "sped"),
            ("[host]\nspeed = 0", "host.speed"),
            ("[host]\nside = \"north\"", "host.side"),
            ("key = \"abc\"", "64 hexadecimal"),
            ("[keymap]\nprofile = \"dvorak\"", "keymap.profile"),
            ("[keymap]\ncmd = \"hyper\"", "keymap.cmd"),
            ("[[keymap.rules]]\nfrom = \"cmd+nope\"\nto = \"a\"", "nope"),
        ] {
            let error = Config::parse(text).expect_err(text);
            assert!(
                error.contains(needle),
                "`{text}` -> `{error}` does not mention `{needle}`"
            );
        }
    }

    #[test]
    fn the_literal_profile_has_no_shortcut_rewrites() {
        let config = Config::parse("[keymap]\nprofile = \"literal\"").unwrap();
        assert_eq!(config.host.keymap, KeymapConfig::literal());
    }
}
