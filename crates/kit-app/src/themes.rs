//! Theme catalog: the stock GPUI Kit themes, the themes bundled with the app, and the
//! user's themes folder. A file is a GPUI Kit theme set or a Zed theme family (converted
//! on load). Kit's own themes are the defaults: Kit Day Drive (light) and Kit Night Drive
//! (dark).

use gpui_kit::component::{ThemeConfig, ThemeMode, ThemeRegistry, ThemeSet};
use gpui_kit::{App, Global, Hsla, Rgba, SharedString};
use std::collections::HashMap;
use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// What a mode shows until the user picks another theme.
pub const DEFAULT_LIGHT: &str = "Kit Day Drive";
pub const DEFAULT_DARK: &str = "Kit Night Drive";

const BUNDLED: &[&str] = &[
    include_str!("../themes/kit/night-drive.json"),
    include_str!("../themes/gpui/adventure.json"),
    include_str!("../themes/gpui/alduin.json"),
    include_str!("../themes/gpui/asciinema.json"),
    include_str!("../themes/gpui/aurora.json"),
    include_str!("../themes/gpui/ayu.json"),
    include_str!("../themes/gpui/catppuccin.json"),
    include_str!("../themes/gpui/everforest.json"),
    include_str!("../themes/gpui/fahrenheit.json"),
    include_str!("../themes/gpui/flexoki.json"),
    include_str!("../themes/gpui/gruvbox.json"),
    include_str!("../themes/gpui/harper.json"),
    include_str!("../themes/gpui/hybrid.json"),
    include_str!("../themes/gpui/jellybeans.json"),
    include_str!("../themes/gpui/kibble.json"),
    include_str!("../themes/gpui/macos-classic.json"),
    include_str!("../themes/gpui/mellifluous.json"),
    include_str!("../themes/gpui/molokai.json"),
    include_str!("../themes/gpui/solarized.json"),
    include_str!("../themes/gpui/spaceduck.json"),
    include_str!("../themes/gpui/tokyonight.json"),
    include_str!("../themes/gpui/twilight.json"),
    include_str!("../themes/zed/dracula.json"),
    include_str!("../themes/zed/one.json"),
    include_str!("../themes/zed/rose-pine.json"),
    include_str!("../themes/zed/rose-pine-dawn.json"),
    include_str!("../themes/zed/rose-pine-moon.json"),
];

pub struct Catalog {
    /// Light themes first, then dark; by name within each.
    themes: Vec<Rc<ThemeConfig>>,
    defaults: [Rc<ThemeConfig>; 2],
    previews: HashMap<SharedString, Preview>,
    /// Files in the user's themes folder that did not load, with why.
    pub errors: Vec<(PathBuf, String)>,
}

impl Global for Catalog {}

pub fn user_dir() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    Some(PathBuf::from(home).join("Library/Application Support/Kit/themes"))
}

impl Catalog {
    pub fn global(cx: &App) -> &Self {
        cx.global::<Self>()
    }

    /// (Re)read every theme source; user themes replace bundled ones of the same name.
    pub fn reload(cx: &mut App) {
        let registry = ThemeRegistry::global(cx);
        let stock = [registry.default_light_theme().clone(), registry.default_dark_theme().clone()];
        let mut themes: Vec<Rc<ThemeConfig>> = stock.to_vec();
        let mut add = |list: Vec<ThemeConfig>| {
            for t in list {
                themes.retain(|o| o.name != t.name);
                themes.push(Rc::new(t));
            }
        };
        for text in BUNDLED {
            add(parse(text).expect("bundled theme parses"));
        }
        let mut errors = Vec::new();
        if let Some(dir) = user_dir()
            && let Ok(entries) = std::fs::read_dir(&dir)
        {
            let mut files: Vec<PathBuf> = entries.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "json")).collect();
            files.sort();
            for path in files {
                match std::fs::read_to_string(&path).map_err(|e| e.to_string()).and_then(|t| parse(&t)) {
                    Ok(list) => add(list),
                    Err(e) => errors.push((path, e)),
                }
            }
        }
        themes.sort_by(|a, b| a.mode.cmp(&b.mode).then(a.name.to_lowercase().cmp(&b.name.to_lowercase())));
        let default = |name: &str, stock: &Rc<ThemeConfig>| themes.iter().find(|t| t.name == name && t.mode == stock.mode).unwrap_or(stock).clone();
        let defaults = [default(DEFAULT_LIGHT, &stock[0]), default(DEFAULT_DARK, &stock[1])];
        let previews = themes.iter().map(|t| (t.name.clone(), Preview::of(t))).collect();
        cx.set_global(Catalog { themes, defaults, previews, errors });
    }

    pub fn themes(&self, mode: ThemeMode) -> impl Iterator<Item = &Rc<ThemeConfig>> {
        self.themes.iter().filter(move |t| t.mode == mode)
    }

    pub fn preview(&self, name: &str) -> Option<&Preview> {
        self.previews.get(name)
    }

    /// The theme called `name` if it exists in `mode`, else that mode's stock theme.
    pub fn get(&self, name: Option<&str>, mode: ThemeMode) -> &Rc<ThemeConfig> {
        name.and_then(|n| self.themes.iter().find(|t| t.name == n && t.mode == mode))
            .unwrap_or(&self.defaults[mode.is_dark() as usize])
    }
}

/// The colours of a theme's thumbnail.
pub struct Preview {
    pub editor: Hsla,
    pub panel: Hsla,
    pub text: Hsla,
    /// keyword, string, function, type
    pub ink: [Hsla; 4],
}

impl Preview {
    fn of(theme: &ThemeConfig) -> Self {
        let v = serde_json::to_value(theme).unwrap_or_default();
        let color = |v: &Value| v.as_str().and_then(|s| Rgba::try_from(s).ok()).map(Hsla::from);
        let dark = theme.mode.is_dark();
        let fallback_bg = if dark { gpui_kit::hsla(0., 0., 0.12, 1.) } else { gpui_kit::hsla(0., 0., 1., 1.) };
        let editor = color(&v["highlight"]["editor.background"]).or(color(&v["colors"]["background"])).unwrap_or(fallback_bg);
        let panel = color(&v["colors"]["sidebar.background"]).unwrap_or(editor);
        let text = color(&v["highlight"]["editor.foreground"])
            .or(color(&v["colors"]["foreground"]))
            .unwrap_or(gpui_kit::hsla(0., 0., if dark { 0.85 } else { 0.2 }, 1.));
        let syntax = |k: &str| color(&v["highlight"]["syntax"][k]["color"]).unwrap_or(text);
        Self { editor, panel, text, ink: [syntax("keyword"), syntax("string"), syntax("function"), syntax("type")] }
    }
}

/// Copy a theme file into the user's folder after checking that it loads.
/// Returns the names of the themes it holds.
pub fn import(src: &Path) -> Result<Vec<String>, String> {
    let text = std::fs::read_to_string(src).map_err(|e| e.to_string())?;
    let names = parse(&text)?.into_iter().map(|t| t.name.to_string()).collect();
    let dir = user_dir().ok_or(crate::t("no home folder"))?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let name = src.file_name().ok_or(crate::t("no file name"))?;
    std::fs::write(dir.join(name), text).map_err(|e| e.to_string())?;
    Ok(names)
}

/// A theme file: a GPUI Kit theme set, or a Zed theme family.
pub fn parse(text: &str) -> Result<Vec<ThemeConfig>, String> {
    let value: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let is_zed = value["themes"].as_array().is_some_and(|ts| ts.iter().any(|t| t.get("style").is_some()));
    let set = if is_zed { from_zed(&value) } else { value };
    let set: ThemeSet = serde_json::from_value(set).map_err(|e| e.to_string())?;
    if set.themes.is_empty() {
        return Err(crate::t("contains no themes").into());
    }
    Ok(set.themes)
}

/// `base` with `overrides` (an object shaped like a theme: `colors`, `highlight`) deep-merged in.
pub fn with_overrides(base: &ThemeConfig, overrides: &Map<String, Value>) -> ThemeConfig {
    if overrides.is_empty() {
        return base.clone();
    }
    let mut value = serde_json::to_value(base).expect("theme serializes");
    merge(&mut value, &Value::Object(overrides.clone()));
    serde_json::from_value(value).unwrap_or_else(|_| base.clone())
}

fn merge(into: &mut Value, from: &Value) {
    match (into, from) {
        (Value::Object(a), Value::Object(b)) => {
            for (k, v) in b {
                merge(a.entry(k.clone()).or_insert(Value::Null), v);
            }
        }
        (slot, v) => *slot = v.clone(),
    }
}

/// Zed theme family → GPUI Kit theme set. The editor part (`highlight`) is Zed's `style`
/// as-is; the UI roles are mapped from Zed's surface and element colours.
fn from_zed(family: &Value) -> Value {
    let themes: Vec<Value> = family["themes"].as_array().into_iter().flatten().filter_map(zed_theme).collect();
    json!({ "name": family["name"], "author": family["author"], "themes": themes })
}

fn zed_theme(theme: &Value) -> Option<Value> {
    let style = theme.get("style")?.as_object()?;
    let dark = theme["appearance"].as_str() != Some("light");
    let canvas = if dark { Rgba { r: 0., g: 0., b: 0., a: 1. } } else { Rgba { r: 1., g: 1., b: 1., a: 1. } };
    let raw = |key: &str| style.get(key).and_then(Value::as_str).and_then(|s| Rgba::try_from(s).ok());
    let editor_bg = flatten(raw("editor.background").or(raw("background")).unwrap_or(canvas), canvas);
    // Zed themes may use translucent surfaces (Dracula is meant for a blurred window):
    // flatten each onto the editor background so it reads the same on an opaque one.
    let solid = |key: &str| raw(key).map(|c| hex(flatten(c, editor_bg)));
    let translucent = |key: &str| raw(key).map(hex);
    let player = |field: &str| style.get("players")?.get(0)?.get(field)?.as_str().map(str::to_string);
    let text = solid("text").or(solid("editor.foreground"));
    let accent = solid("text.accent").or(player("cursor"));
    let editor = hex(editor_bg);

    let mut colors = Map::new();
    let mut put = |key: &str, v: Option<String>| {
        if let Some(v) = v {
            colors.insert(key.into(), Value::String(v));
        }
    };
    put("background", Some(editor.clone()));
    put("foreground", text.clone());
    put("border", solid("border"));
    put("input.border", solid("border"));
    put("muted.background", solid("element.background"));
    put("muted.foreground", solid("text.muted"));
    put("accent.background", solid("ghost_element.hover").or(solid("element.hover")));
    put("accent.foreground", text.clone());
    put("sidebar.background", solid("panel.background").or(Some(editor.clone())));
    put("sidebar.foreground", text.clone());
    put("sidebar.border", solid("border"));
    put("list.hover.background", translucent("ghost_element.hover"));
    put("list.active.background", translucent("ghost_element.selected").or(translucent("element.selected")));
    put("list.active.border", Some("#00000000".into()));
    put("popover.background", solid("elevated_surface.background").or(Some(editor.clone())));
    put("popover.foreground", text.clone());
    put("primary.background", accent.clone());
    put("primary.hover.background", accent.clone());
    put("primary.active.background", accent.clone());
    put("primary.foreground", Some(editor.clone()));
    put("ring", solid("border.focused").or(accent.clone()));
    put("link", accent.clone());
    put("secondary.background", solid("element.background"));
    put("secondary.hover.background", solid("element.hover"));
    put("secondary.active.background", solid("element.active").or(solid("element.selected")));
    put("secondary.foreground", text.clone());
    put("selection.background", player("selection"));
    put("caret", player("cursor"));
    put("scrollbar.background", Some("#00000000".into()));
    put("scrollbar.thumb.background", translucent("scrollbar.thumb.background"));
    put("tab_bar.background", solid("tab_bar.background"));
    put("tab.background", solid("tab.inactive_background"));
    put("tab.active.background", solid("tab.active_background"));
    put("tab.foreground", solid("text.muted"));
    put("tab.active.foreground", text.clone());
    put("title_bar.background", solid("title_bar.background"));
    put("title_bar.border", solid("border"));
    put("danger.background", solid("error"));
    put("warning.background", solid("warning"));
    put("success.background", solid("success"));
    put("info.background", solid("info"));
    for c in ["red", "green", "yellow", "blue", "magenta", "cyan"] {
        put(&format!("base.{c}"), solid(&format!("terminal.ansi.{c}")));
        put(&format!("base.{c}.light"), solid(&format!("terminal.ansi.bright_{c}")));
    }

    let mut highlight = style.clone();
    for (key, v) in highlight.iter_mut() {
        if key != "background.appearance" {
            repair_colors(v);
        }
    }
    highlight.insert("editor.background".into(), Value::String(editor));
    for key in ["editor.gutter.background", "editor.active_line.background"] {
        if let Some(v) = solid(key) {
            highlight.insert(key.into(), Value::String(v));
        }
    }
    Some(json!({
        "name": theme["name"],
        "mode": if dark { "dark" } else { "light" },
        "colors": colors,
        "highlight": highlight,
    }))
}

/// Zed reads a bad colour as unset; do the same (and accept a missing `#`), so one typo
/// does not reject the whole file.
fn repair_colors(v: &mut Value) {
    match v {
        Value::String(s) if Rgba::try_from(s.as_str()).is_err() => {
            let fixed = format!("#{s}");
            *v = if Rgba::try_from(fixed.as_str()).is_ok() { Value::String(fixed) } else { Value::Null };
        }
        Value::Object(map) => {
            for (key, v) in map.iter_mut() {
                if key != "font_style" && key != "font_weight" {
                    repair_colors(v);
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(repair_colors),
        _ => {}
    }
}

/// `top` composited onto the opaque `under`.
fn flatten(top: Rgba, under: Rgba) -> Rgba {
    let a = top.a;
    Rgba { r: top.r * a + under.r * (1. - a), g: top.g * a + under.g * (1. - a), b: top.b * a + under.b * (1. - a), a: 1. }
}

pub fn hex(c: impl Into<Rgba>) -> String {
    let c: Rgba = c.into();
    let b = |v: f32| (v.clamp(0., 1.) * 255.).round() as u8;
    if b(c.a) == 255 {
        format!("#{:02x}{:02x}{:02x}", b(c.r), b(c.g), b(c.b))
    } else {
        format!("#{:02x}{:02x}{:02x}{:02x}", b(c.r), b(c.g), b(c.b), b(c.a))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_bundled_file_loads() {
        let names: Vec<String> = BUNDLED.iter().flat_map(|t| parse(t).unwrap()).map(|t| t.name.to_string()).collect();
        for expected in ["Kit Night Drive", "Kit Day Drive", "Catppuccin Mocha", "Catppuccin Latte", "Dracula", "Rosé Pine", "Rosé Pine Dawn", "One Dark", "One Light", "Tokyo Night"] {
            assert!(names.iter().any(|n| n == expected), "{expected} missing from {names:?}");
        }
    }

    #[test]
    fn the_default_themes_are_bundled_in_their_mode() {
        let all: Vec<ThemeConfig> = BUNDLED.iter().flat_map(|t| parse(t).unwrap()).collect();
        let mode = |name: &str| all.iter().find(|t| t.name == name).map(|t| t.mode.is_dark());
        assert_eq!((mode(DEFAULT_LIGHT), mode(DEFAULT_DARK)), (Some(false), Some(true)));
    }

    #[test]
    fn zed_theme_keeps_its_syntax_colours_and_gets_an_opaque_editor() {
        let dracula = parse(include_str!("../themes/zed/dracula.json")).unwrap().remove(0);
        assert!(dracula.mode.is_dark());
        let style = dracula.highlight.as_ref().unwrap();
        assert_eq!(style.editor_background.map(|c| c.a), Some(1.));
        let syntax = serde_json::to_value(&style.syntax).unwrap();
        assert_eq!(syntax["keyword"]["color"].as_str().map(str::to_lowercase).as_deref(), Some("#ff79c6ff"));
        assert_eq!(dracula.colors.background.as_deref(), Some(hex(style.editor_background.unwrap()).as_str()));
    }

    #[test]
    fn overrides_replace_only_what_they_name() {
        let base = parse(include_str!("../themes/gpui/catppuccin.json")).unwrap().remove(0);
        let mut o = Map::new();
        o.insert("highlight".into(), json!({ "editor.background": "#eeeeee" }));
        let t = with_overrides(&base, &o);
        let style = t.highlight.as_ref().unwrap();
        assert_eq!(hex(style.editor_background.unwrap()), "#eeeeee");
        assert_eq!(style.syntax, base.highlight.as_ref().unwrap().syntax);
        assert_eq!(t.colors.background, base.colors.background);
    }

    #[test]
    fn a_file_without_themes_is_an_error() {
        assert!(parse(r#"{"name": "x", "themes": []}"#).is_err());
        assert!(parse("{ nope").is_err());
    }
}
