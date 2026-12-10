//! Go to Class / File / Symbol: fuzzy search over the index.

use crate::icons;
use gpui_kit::component::{ActiveTheme, h_flex};
use gpui_kit::*;
use kit_index::{Index, Scope};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Class,
    File,
    Symbol,
    Recent,
}

impl Mode {
    pub fn placeholder(self) -> String {
        use crate::shortcuts::*;
        let shortcut = match self {
            Mode::Class => CLASS,
            Mode::File => FILE,
            Mode::Symbol => SYMBOL,
            Mode::Recent => RECENT,
        };
        format!("{}…   ({})", crate::t(shortcut.name), shortcut.primary_label())
    }
}

#[derive(Clone)]
pub struct Entry {
    pub icon: &'static str,
    pub name: SharedString,
    pub detail: SharedString,
    pub file: u32,
    pub line: u32,
    pub col: u32,
}

const LIMIT: usize = 60;

pub fn search(index: &Index, mode: Mode, query: &str, recent: &[u32], current: Option<u32>) -> Vec<Entry> {
    let query = query.trim();
    if mode == Mode::Recent {
        // Newest first, the open file left out so ⌘E ⏎ toggles back to the previous one.
        let q = query.to_lowercase();
        return recent
            .iter()
            .rev()
            .filter(|&&file| Some(file) != current)
            .map(|&f| file_entry(index, f))
            .filter(|e| q.is_empty() || subsequence(&e.name.to_lowercase(), &q))
            .take(LIMIT)
            .collect();
    }
    if query.is_empty() {
        // Recently opened files, newest first.
        return recent.iter().rev().take(LIMIT).map(|&f| file_entry(index, f)).collect();
    }
    match mode {
        Mode::Recent => unreachable!(),
        Mode::File => kit_index::fuzzy_files(index, query, LIMIT).into_iter().map(|(f, _)| file_entry(index, f)).collect(),
        Mode::Class | Mode::Symbol => {
            let scope = if mode == Mode::Class { Scope::Types } else { Scope::Symbols };
            kit_index::fuzzy(index, query, scope, LIMIT)
                .into_iter()
                .map(|(id, _)| {
                    let d = index.decl(id);
                    let icon = icons::decl_icon(d.kind, index.files[d.file as usize].lang);
                    let path = index.files[d.file as usize].path.to_string_lossy();
                    let container = d.container.map(|c| format!("{}  ·  ", index.decl(c).name)).unwrap_or_default();
                    Entry {
                        icon,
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
    Entry { icon: icons::file_icon(index, f), name: name.into(), detail: short_path(&path).into(), file: f, line: 0, col: 0 }
}

/// Drop the noisy `src/main/kotlin` middle of JVM paths.
pub fn short_path(p: &str) -> String {
    p.replace(std::path::MAIN_SEPARATOR, "/").replace("/src/main/kotlin/", "/…/").replace("/src/main/java/", "/…/").replace("/src/test/kotlin/", "/test/…/")
}

pub fn render_row(e: &Entry, cx: &App) -> impl IntoElement + use<> {
    let muted = cx.theme().muted_foreground;
    h_flex()
        .w_full()
        .gap_2()
        .overflow_hidden()
        .child(icons::icon(e.icon, cx))
        .child(div().flex_none().font_weight(FontWeight::MEDIUM).child(e.name.clone()))
        .child(div().flex_1().min_w_0().truncate().text_sm().text_color(muted).child(e.detail.clone()))
}

fn subsequence(hay: &str, needle: &str) -> bool {
    let mut it = hay.chars();
    needle.chars().all(|c| it.any(|h| h == c))
}
