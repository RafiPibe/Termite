//! Persistent user preferences (`<config_dir>/config.json`).

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::pane::PaneViewMode;

const DEFAULT_FONT_SIZE: f32 = 13.5;
const MIN_FONT_SIZE: f32 = 10.0;
const MAX_FONT_SIZE: f32 = 24.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemePreset {
    Dark,
    Light,
    #[serde(alias = "high-contrast", alias = "hc")]
    HighContrast,
}

impl ThemePreset {
    #[cfg(test)]
    pub const fn all() -> [Self; 3] {
        [Self::Dark, Self::Light, Self::HighContrast]
    }

    #[cfg(test)]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Dark => "Dark",
            Self::Light => "Light",
            Self::HighContrast => "High Contrast",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DefaultViewMode {
    Blocks,
    Classic,
}

impl DefaultViewMode {
    pub const fn to_pane_mode(self) -> PaneViewMode {
        match self {
            Self::Blocks => PaneViewMode::Blocks,
            Self::Classic => PaneViewMode::Classic,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Osc52Policy {
    Off,
    #[serde(alias = "write-only", alias = "allow", alias = "write")]
    WriteOnly,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub theme: ThemePreset,
    pub font_size: f32,
    pub font_family: Option<String>,
    pub shell: Option<String>,
    pub default_mode: DefaultViewMode,
    pub show_hidden_files: bool,
    pub osc52_clipboard: Osc52Policy,
    pub confirm_on_close: bool,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            theme: ThemePreset::Dark,
            font_size: DEFAULT_FONT_SIZE,
            font_family: None,
            shell: None,
            default_mode: DefaultViewMode::Blocks,
            show_hidden_files: false,
            osc52_clipboard: Osc52Policy::Off,
            confirm_on_close: true,
        }
    }
}

impl AppConfig {
    pub fn load() -> Self {
        let Some(path) = default_config_path() else {
            return Self::default();
        };
        let Ok(raw) = std::fs::read_to_string(path) else {
            return Self::default();
        };
        Self::from_json_str(&raw).unwrap_or_default()
    }

    pub fn save(&self) {
        let Some(path) = default_config_path() else {
            return;
        };
        let _ = crate::platform::atomic_write(&path, self.to_json_string().as_bytes());
    }

    pub fn to_json_string(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }

    pub fn from_json_str(raw: &str) -> Option<Self> {
        let mut cfg: Self = serde_json::from_str(raw).ok()?;
        cfg.font_size = cfg.font_size.clamp(MIN_FONT_SIZE, MAX_FONT_SIZE);
        cfg.font_family = cfg
            .font_family
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        cfg.shell = cfg
            .shell
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        Some(cfg)
    }
}

fn default_config_path() -> Option<PathBuf> {
    Some(crate::platform::config_dir()?.join("config.json"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_config_json_and_defaults_missing_fields() {
        let cfg = AppConfig {
            theme: ThemePreset::HighContrast,
            font_size: 15.0,
            font_family: Some("JetBrains Mono".to_string()),
            shell: Some("/bin/zsh".to_string()),
            default_mode: DefaultViewMode::Classic,
            show_hidden_files: true,
            osc52_clipboard: Osc52Policy::WriteOnly,
            confirm_on_close: false,
        };
        let raw = cfg.to_json_string();
        let parsed = AppConfig::from_json_str(&raw).expect("parse config json");
        assert_eq!(parsed, cfg);

        let partial = AppConfig::from_json_str(
            r#"{"theme":"light","font_size":99,"font_family":"  "}"#,
        )
        .expect("parse partial config");
        assert_eq!(partial.theme, ThemePreset::Light);
        assert_eq!(partial.font_size, MAX_FONT_SIZE);
        assert_eq!(partial.font_family, None);
        assert_eq!(partial.default_mode, DefaultViewMode::Blocks);
        assert!(!partial.show_hidden_files);
        assert_eq!(partial.osc52_clipboard, Osc52Policy::Off);
        assert!(partial.confirm_on_close);
    }
}
