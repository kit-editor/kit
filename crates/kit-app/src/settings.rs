//! User settings, persisted as JSON in ~/Library/Application Support/Kit/settings.json.

use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::*;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ColorMode {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub color_mode: ColorMode,
    /// Code font size in points.
    pub code_font_size: f32,
}

impl Default for Settings {
    fn default() -> Self {
        Self { color_mode: ColorMode::System, code_font_size: 13.0 }
    }
}

pub const FONT_SIZES: std::ops::RangeInclusive<i32> = 10..=22;

fn path() -> Option<PathBuf> {
    // Development aid: KIT_SETTINGS=<file> uses another settings file.
    if let Some(p) = std::env::var_os("KIT_SETTINGS") {
        return Some(PathBuf::from(p));
    }
    let home = std::env::var_os("HOME")?;
    Some(PathBuf::from(home).join("Library/Application Support/Kit/settings.json"))
}

impl Settings {
    pub fn load() -> Self {
        path()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) {
        let Some(p) = path() else { return };
        if let Some(dir) = p.parent() {
            _ = std::fs::create_dir_all(dir);
        }
        if let Ok(json) = serde_json::to_string_pretty(self) {
            _ = std::fs::write(p, json);
        }
    }

    /// Push these settings into the GPUI Kit theme (refreshes every window).
    pub fn apply(&self, window: &mut Window, cx: &mut App) {
        match self.color_mode {
            ColorMode::System => Theme::sync_system_appearance(Some(window), cx),
            ColorMode::Light => Theme::change(ThemeMode::Light, Some(window), cx),
            ColorMode::Dark => Theme::change(ThemeMode::Dark, Some(window), cx),
        }
        // A mode change reloads the theme, so the font size goes on afterwards.
        Theme::global_mut(cx).mono_font_size = px(self.code_font_size);
        cx.refresh_windows();
    }
}
