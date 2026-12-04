//! Go to Class / File / Symbol: fuzzy search over the index.

use gpui_kit::component::{ActiveTheme, h_flex};
use gpui_kit::*;
use kit_index::{DeclKind, Index, Scope};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Class,
    File,
    Symbol,
}

impl Mode {
    pub fn placeholder(self) -> &'static str {
        match self {
            Mode::Class => "Ga naar class…   (⌘O)",
            Mode::File => "Ga naar bestand…   (⌘⇧O)",
            Mode::Symbol => "Ga naar symbool…   (⌥⌘O)",
        }
    }
}

#[derive(Clone)]
pub struct Entry {
    pub badge: &'static str,
    pub badge_color: Hsla,
    pub name: SharedString,
    pub detail: SharedString,
    pub file: u32,
    pub line: u32,
    pub col: u32,
}

const LIMIT: usize = 60;

pub fn badge(kind: DeclKind) -> (&'static str, Hsla) {
    // Kotlin-ish palette: purple types, orange functions, magenta objects.
    match kind {
        DeclKind::Class => ("C", rgb(0x7F52FF).into()),
        DeclKind::Interface => ("I", rgb(0x3FB68B).into()),
        DeclKind::Object => ("O", rgb(0xC711E1).into()),
        DeclKind::Enum => ("E", rgb(0xE8A33D).into()),
        DeclKind::EnumEntry => ("e", rgb(0xE8A33D).into()),
        DeclKind::Annotation => ("@", rgb(0x8A8F98).into()),
        DeclKind::TypeAlias => ("T", rgb(0x5A9BD5).into()),
        DeclKind::Component => ("V", rgb(0x42B883).into()),
        DeclKind::Function => ("ƒ", rgb(0xF8862E).into()),
        DeclKind::Property => ("p", rgb(0xD9A0FF).into()),
    }
}

pub fn search(index: &Index, mode: Mode, query: &str, recent: &[u32]) -> Vec<Entry> {
    let query = query.trim();
    if query.is_empty() {
        // Recently opened files, newest first.
        return recent.iter().rev().take(LIMIT).map(|&f| file_entry(index, f)).collect();
    }
    match mode {
        Mode::File => kit_index::fuzzy_files(index, query, LIMIT).into_iter().map(|(f, _)| file_entry(index, f)).collect(),
        Mode::Class | Mode::Symbol => {
            let scope = if mode == Mode::Class { Scope::Types } else { Scope::Symbols };
            kit_index::fuzzy(index, query, scope, LIMIT)
                .into_iter()
                .map(|(id, _)| {
                    let d = index.decl(id);
                    let (badge, badge_color) = badge(d.kind);
                    let path = index.files[d.file as usize].path.to_string_lossy();
                    let container = d.container.map(|c| format!("{}  ·  ", index.decl(c).name)).unwrap_or_default();
                    Entry {
                        badge,
                        badge_color,
                        name: d.name.to_string().into(),
                        detail: format!("{container}{}", short_path(&path)).into(),
                        file: d.file,
                        line: d.line,
                        col: d.col,
                    }
                })
                .collect()
        }
    }
}

fn file_entry(index: &Index, f: u32) -> Entry {
    let info = &index.files[f as usize];
    let path = info.path.to_string_lossy();
    let name = info.path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let (badge, badge_color) = match info.lang {
        kit_index::Lang::Kotlin => ("K", rgb(0x7F52FF).into()),
        kit_index::Lang::Java => ("J", rgb(0xE76F00).into()),
        kit_index::Lang::Vue => ("V", rgb(0x42B883).into()),
        _ => ("TS", rgb(0x3178C6).into()),
    };
    Entry { badge, badge_color, name: name.into(), detail: short_path(&path).into(), file: f, line: 0, col: 0 }
}

/// Drop the noisy `src/main/kotlin` middle of JVM paths.
pub fn short_path(p: &str) -> String {
    p.replace("/src/main/kotlin/", "/…/").replace("/src/main/java/", "/…/").replace("/src/test/kotlin/", "/test/…/")
}

pub fn render_row(e: &Entry, cx: &App) -> impl IntoElement + use<> {
    let muted = cx.theme().muted_foreground;
    h_flex()
        .w_full()
        .gap_2()
        .overflow_hidden()
        .child(
            div()
                .flex_none()
                .w(px(22.))
                .text_xs()
                .font_weight(FontWeight::BOLD)
                .text_color(e.badge_color)
                .child(e.badge),
        )
        .child(div().flex_none().font_weight(FontWeight::MEDIUM).child(e.name.clone()))
        .child(div().flex_1().min_w_0().truncate().text_sm().text_color(muted).child(e.detail.clone()))
}
