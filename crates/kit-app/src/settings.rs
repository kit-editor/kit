//! User settings and per-user application data.

use crate::themes::{self, Catalog};
use gpui_kit::component::{Theme, ThemeConfig, ThemeMode};
use gpui_kit::*;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::rc::Rc;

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
    pub sidebar_shortcut: String,
    /// Code font size in points.
    pub code_font_size: f32,
    /// Interface text size in points: the base every other size and most spacing scale from.
    pub ui_font_size: f32,
    /// Font families; unset or not installed means the default.
    pub ui_font: Option<String>,
    pub code_font: Option<String>,
    /// Theme names; unset or unknown means the stock theme for that mode.
    pub light_theme: Option<String>,
    pub dark_theme: Option<String>,
    /// What the user changed on top of each theme, by theme name.
    pub tweaks: BTreeMap<String, Tweaks>,
    /// Folders holding repos (e.g. ~/projects/work): where workspaces pick their repos.
    pub project_folders: Vec<PathBuf>,
    pub workspaces: Vec<Workspace>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub hidden_tree_folders: Vec<ProjectFolderRules>,
    /// Diffs side by side rather than unified.
    pub diff_split: bool,
    /// How the version-control view sorts changed files.
    pub git: crate::change_groups::GitSettings,
    /// Last selected grouping of the workspace process inspector.
    pub process_grouping: crate::processes::GroupMode,
    pub language: crate::i18n::Language,
}

/// A plain folder or set of workspace members shares its rules across sessions.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProjectFolderRules {
    root: PathBuf,
    members: Vec<PathBuf>,
    rules: Vec<FolderRule>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FolderRule {
    Folder(String),
    Pattern(String),
}

impl FolderRule {
    pub fn value(&self) -> &str {
        match self { Self::Folder(path) | Self::Pattern(path) => path }
    }
}

impl ProjectFolderRules {
    fn applies_to(&self, project: &crate::project::Project) -> bool {
        self.root == project.root && self.members == project.members
    }
}

/// Repos indexed together in one window, so navigation crosses between them.
#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Workspace {
    pub name: String,
    pub repos: Vec<PathBuf>,
    pub open_on_startup: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<RepoGroup>,
    pub ungrouped_sort: RepoSort,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub root_order: Vec<crate::workspace_order::WorkspaceRow>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RepoGroup {
    pub name: String,
    pub repos: Vec<PathBuf>,
    pub collapsed: bool,
    pub sort: RepoSort,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RepoSort {
    #[default]
    Manual,
    Alphabetical,
    LastUpdated,
}

impl Workspace {
    pub fn project(&self) -> Option<crate::project::Project> {
        crate::project::Project::workspace(&self.name, &self.repos)
    }
}

#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Tweaks {
    /// Deep-merged into the theme: `{"colors": {…}, "highlight": {"editor.background": …, "syntax": {…}}}`.
    pub overrides: Map<String, Value>,
    pub backdrop: Option<Backdrop>,
    /// The picture the theme comes with was removed.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub no_backdrop: bool,
}

/// A picture behind the window, seen through the code view and (blurred) the side panels.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Backdrop {
    pub image: PathBuf,
    /// How much of the picture shows behind the code, 0–1.
    pub code: f32,
    /// How much of the blurred picture shows behind the side panels, 0–1.
    pub panels: f32,
}

impl Default for Backdrop {
    fn default() -> Self {
        Self { image: PathBuf::new(), code: 0.25, panels: 0.5 }
    }
}

/// The settings a colour picker edits: a path into a theme's JSON.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ColorRole {
    EditorBackground,
    Accent,
}

impl ColorRole {
    /// The theme keys the role sets, as (section, key).
    fn keys(self) -> &'static [(&'static str, &'static str)] {
        match self {
            ColorRole::EditorBackground => &[("highlight", "editor.background")],
            ColorRole::Accent => &[
                ("colors", "primary.background"),
                ("colors", "primary.hover.background"),
                ("colors", "primary.active.background"),
                ("colors", "ring"),
                ("colors", "link"),
                ("colors", "caret"),
            ],
        }
    }
}

impl Tweaks {
    pub fn color(&self, role: ColorRole) -> Option<&str> {
        let (section, key) = role.keys()[0];
        self.overrides.get(section)?.get(key)?.as_str()
    }

    pub fn set_color(&mut self, role: ColorRole, hex: Option<String>) {
        for (section, key) in role.keys() {
            let entry = self.overrides.entry(*section).or_insert_with(|| Value::Object(Map::new()));
            let Some(map) = entry.as_object_mut() else { continue };
            match &hex {
                Some(h) => _ = map.insert((*key).into(), Value::String(h.clone())),
                None => _ = map.remove(*key),
            }
            if map.is_empty() {
                self.overrides.remove(*section);
            }
        }
    }

    fn is_empty(&self) -> bool {
        self.overrides.is_empty() && self.backdrop.is_none() && !self.no_backdrop
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            color_mode: ColorMode::System,
            sidebar_shortcut: crate::shortcuts::DEFAULT_SIDEBAR.into(),
            code_font_size: 13.0,
            ui_font_size: 16.0,
            ui_font: None,
            code_font: None,
            light_theme: None,
            dark_theme: None,
            tweaks: BTreeMap::new(),
            project_folders: Vec::new(),
            workspaces: Vec::new(),
            hidden_tree_folders: Vec::new(),
            diff_split: false,
            git: Default::default(),
            process_grouping: Default::default(),
            language: Default::default(),
        }
    }
}

pub const FONT_SIZES: std::ops::RangeInclusive<i32> = 10..=22;
/// Interface sizes; the UI has fixed-width parts that larger sizes would crowd.
pub const UI_FONT_SIZES: std::ops::RangeInclusive<i32> = 12..=16;

/// Font families installed on this machine, without hidden system ones. Listing them takes
/// about a tenth of a second, so it happens once, and only when a font is chosen or listed.
pub fn installed_fonts(cx: &App) -> &'static [String] {
    static NAMES: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
    NAMES.get_or_init(|| cx.text_system().all_font_names().into_iter().filter(|n| !n.starts_with('.')).collect())
}

/// A chosen family, when this machine has it (settings may come from another machine).
fn chosen_font(name: Option<&str>, cx: &App) -> Option<SharedString> {
    let name = name.filter(|n| !n.is_empty())?;
    installed_fonts(cx).iter().any(|n| n == name).then(|| SharedString::from(name.to_string()))
}

/// The interface and code fonts GPUI Kit starts with.
fn stock_fonts() -> (SharedString, SharedString) {
    static STOCK: std::sync::OnceLock<(SharedString, SharedString)> = std::sync::OnceLock::new();
    STOCK.get_or_init(|| { let t = Theme::default(); (t.font_family, t.mono_font_family) }).clone()
}

pub fn support_dir() -> Option<PathBuf> {
    Some(dirs::data_dir()?.join(crate::launch::app_name()))
}

pub fn path() -> Option<PathBuf> {
    // Development aid: KIT_SETTINGS=<file> uses another settings file.
    if let Some(p) = std::env::var_os("KIT_SETTINGS") {
        return Some(PathBuf::from(p));
    }
    Some(support_dir()?.join("settings.json"))
}

impl Settings {
    pub fn workspace_index(&self, project: &crate::project::Project) -> Option<usize> {
        if project.members.is_empty() { return None; }
        self.workspaces.iter().position(|ws| ws.name == project.name && ws.project().as_ref() == Some(project))
    }

    pub fn folder_rules(&self, project: &crate::project::Project) -> &[FolderRule] {
        self.hidden_tree_folders.iter().find(|entry| entry.applies_to(project)).map_or(&[], |entry| &entry.rules)
    }

    pub fn add_folder_rule(&mut self, project: &crate::project::Project, rule: FolderRule) {
        if let Some(entry) = self.hidden_tree_folders.iter_mut().find(|entry| entry.applies_to(project)) {
            if !entry.rules.contains(&rule) {
                entry.rules.push(rule);
            }
        } else {
            self.hidden_tree_folders.push(ProjectFolderRules { root: project.root.clone(), members: project.members.clone(), rules: vec![rule] });
        }
    }

    pub fn remove_folder_rule(&mut self, project: &crate::project::Project, rule: &FolderRule) {
        self.hidden_tree_folders.retain_mut(|entry| {
            if entry.applies_to(project) {
                entry.rules.retain(|r| r != rule);
            }
            !entry.rules.is_empty()
        });
    }

    pub fn startup_project(&self) -> Option<crate::project::Project> {
        self.workspaces.iter()
            .find(|w| w.open_on_startup && w.repos.iter().any(|repo| repo.is_dir()))?
            .project()
    }

    pub fn set_workspace_startup(&mut self, index: usize, expected: &Workspace, enabled: bool) {
        // Settings may have been edited in another window since this row was drawn.
        if self.workspaces.get(index) != Some(expected) {
            return;
        }
        if enabled {
            for w in &mut self.workspaces {
                w.open_on_startup = false;
            }
        }
        self.workspaces[index].open_on_startup = enabled;
    }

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

    pub fn theme_name(&self, mode: ThemeMode) -> Option<&str> {
        if mode.is_dark() { self.dark_theme.as_deref() } else { self.light_theme.as_deref() }
    }

    pub fn tweaks(&self, theme: &str) -> Option<&Tweaks> {
        self.tweaks.get(theme)
    }

    /// The picture behind `theme`: the user's, else the one it comes with unless removed.
    pub fn backdrop(&self, theme: &str) -> Option<Backdrop> {
        match self.tweaks(theme) {
            Some(t) if t.backdrop.is_some() => t.backdrop.clone(),
            Some(t) if t.no_backdrop => None,
            _ => crate::backdrop::shipped(theme),
        }
    }

    /// Edit the tweaks of `theme`, dropping the entry once nothing is left in it.
    pub fn edit_tweaks(&mut self, theme: &str, f: impl FnOnce(&mut Tweaks)) {
        let tweaks = self.tweaks.entry(theme.to_string()).or_default();
        f(tweaks);
        if tweaks.is_empty() {
            self.tweaks.remove(theme);
        }
    }

    fn resolve(&self, mode: ThemeMode, cx: &App) -> Rc<ThemeConfig> {
        let base = Catalog::global(cx).get(self.theme_name(mode), mode);
        match self.tweaks(&base.name) {
            Some(t) if !t.overrides.is_empty() => Rc::new(themes::with_overrides(base, &t.overrides)),
            _ => base.clone(),
        }
    }

    /// Push these settings into the GPUI Kit theme (refreshes every window).
    pub fn apply(&self, window: &mut Window, cx: &mut App) {
        crate::i18n::set(self.language);
        let (light, dark) = (self.resolve(ThemeMode::Light, cx), self.resolve(ThemeMode::Dark, cx));
        let theme = Theme::global_mut(cx);
        theme.light_theme = light;
        theme.dark_theme = dark;
        match self.color_mode {
            ColorMode::System => Theme::sync_system_appearance(Some(window), cx),
            ColorMode::Light => Theme::change(ThemeMode::Light, Some(window), cx),
            ColorMode::Dark => Theme::change(ThemeMode::Dark, Some(window), cx),
        }
        let active = Theme::global(cx).theme_name().to_string();
        let backdrop = self.backdrop(&active);
        // A mode change reloads the theme, so these go on afterwards.
        let config = { let t = Theme::global(cx); if t.mode.is_dark() { t.dark_theme.clone() } else { t.light_theme.clone() } };
        let (stock_ui, stock_code) = stock_fonts();
        let ui = chosen_font(self.ui_font.as_deref(), cx).or(config.font_family.clone()).unwrap_or(stock_ui);
        let code = chosen_font(self.code_font.as_deref(), cx).or(config.mono_font_family.clone()).unwrap_or(stock_code);
        Theme::update(cx, |theme| {
            theme.mono_font_size = px(self.code_font_size);
            theme.font_size = px((self.ui_font_size as i32).clamp(*UI_FONT_SIZES.start(), *UI_FONT_SIZES.end()) as f32);
            theme.font_family = ui;
            theme.mono_font_family = code;
        });
        crate::backdrop::install(backdrop, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn a_colour_tweak_is_saved_and_reset_without_leaving_traces() {
        let mut s = Settings::default();
        s.edit_tweaks("Ayu Light", |t| t.set_color(ColorRole::EditorBackground, Some("#ececec".into())));
        assert_eq!(s.tweaks("Ayu Light").and_then(|t| t.color(ColorRole::EditorBackground)), Some("#ececec"));

        let reloaded: Settings = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(reloaded, s);

        s.edit_tweaks("Ayu Light", |t| t.set_color(ColorRole::EditorBackground, None));
        assert!(s.tweaks.is_empty());
    }

    #[::core::prelude::v1::test]
    fn the_accent_sets_every_accent_role_and_clears_them_together() {
        let mut t = Tweaks::default();
        t.set_color(ColorRole::Accent, Some("#a6e3a1".into()));
        let colors = t.overrides["colors"].as_object().unwrap();
        assert_eq!(colors.len(), ColorRole::Accent.keys().len());
        t.set_color(ColorRole::Accent, None);
        assert!(t.overrides.is_empty());
    }

    #[::core::prelude::v1::test]
    fn removing_the_picture_keeps_the_colours() {
        let mut s = Settings::default();
        s.edit_tweaks("Dracula", |t| {
            t.set_color(ColorRole::Accent, Some("#ff79c6".into()));
            t.backdrop = Some(Backdrop { image: "/x.png".into(), ..Default::default() });
        });
        s.edit_tweaks("Dracula", |t| t.backdrop = None);
        assert_eq!(s.tweaks("Dracula").and_then(|t| t.color(ColorRole::Accent)), Some("#ff79c6"));
    }

    #[::core::prelude::v1::test]
    fn the_kit_themes_come_with_their_picture_until_it_is_removed_or_replaced() {
        let mut s = Settings::default();
        let shipped = s.backdrop("Kit Night Drive").expect("Night Drive has a picture");
        assert!(shipped.image.ends_with("kit-night-drive-crt.png"));
        assert!(s.backdrop("Kit Day Drive").is_some_and(|b| b.image.ends_with("kit-day-drive-crt.png")));
        assert_eq!(s.backdrop("Dracula"), None);

        s.edit_tweaks("Kit Night Drive", |t| t.no_backdrop = true);
        assert_eq!(s.backdrop("Kit Night Drive"), None);
        let reloaded: Settings = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(reloaded.backdrop("Kit Night Drive"), None);

        let mine = Backdrop { image: "/mine.png".into(), ..Default::default() };
        s.edit_tweaks("Kit Night Drive", |t| {
            t.backdrop = Some(mine.clone());
            t.no_backdrop = false;
        });
        assert_eq!(s.backdrop("Kit Night Drive"), Some(mine));
        s.edit_tweaks("Kit Night Drive", |t| t.backdrop = None);
        assert_eq!(s.backdrop("Kit Night Drive"), Some(shipped));
        assert!(s.tweaks.is_empty());
    }

    #[::core::prelude::v1::test]
    fn old_settings_files_still_load() {
        let s: Settings = serde_json::from_str(r#"{"color_mode":"dark","code_font_size":14.0}"#).unwrap();
        assert_eq!((s.color_mode, s.code_font_size, s.dark_theme), (ColorMode::Dark, 14.0, None));
    }

    #[::core::prelude::v1::test]
    fn process_grouping_defaults_to_repository_and_survives_reload() {
        use crate::processes::GroupMode;
        let mut s: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(s.process_grouping, GroupMode::Repository);
        s.process_grouping = GroupMode::Thread;
        let reloaded: Settings = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(reloaded.process_grouping, GroupMode::Thread);
    }

    #[::core::prelude::v1::test]
    fn folder_rules_survive_reload_and_stay_scoped_to_the_open_project() {
        use crate::project::Project;
        let folder = Project::folder("/repos".into());
        let workspace = Project::workspace("App", &["/repos/api".into(), "/repos/web".into()]).unwrap();
        let rule = FolderRule::Pattern("**/build".into());
        let mut settings = Settings::default();
        settings.add_folder_rule(&workspace, rule.clone());
        settings.add_folder_rule(&workspace, rule.clone());
        let mut saved: Settings = serde_json::from_str(&serde_json::to_string(&settings).unwrap()).unwrap();
        assert_eq!(saved.folder_rules(&workspace), std::slice::from_ref(&rule));
        assert!(saved.folder_rules(&folder).is_empty());
        saved.remove_folder_rule(&workspace, &rule);
        assert_eq!(saved, Settings::default());
    }

    #[::core::prelude::v1::test]
    fn startup_workspace_is_opt_in_and_survives_reload() {
        let mut s: Settings = serde_json::from_value(serde_json::json!({
            "workspaces": [{"name": "Example", "repos": [std::env::temp_dir()]}]
        })).unwrap();
        assert!(s.startup_project().is_none());
        let first = s.workspaces[0].clone();
        s.set_workspace_startup(0, &first, true);
        let saved: Settings = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(saved.startup_project(), saved.workspaces[0].project());
        let second = Workspace { name: "Second".into(), ..first };
        s.workspaces.push(second.clone());
        s.set_workspace_startup(1, &second, true);
        assert_eq!(s.startup_project(), second.project());
        let selected = s.workspaces[1].clone();
        s.set_workspace_startup(1, &selected, false);
        assert!(s.startup_project().is_none());
    }
}
