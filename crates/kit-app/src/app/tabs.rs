//! Editor tabs, IntelliJ style: one read-only editor per open file (so scroll position,
//! cursor and folds survive switching), at most `MAX_TABS`, least recently used closes first.

use super::*;
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::Icon;
use gpui_kit::component::input::FoldRange;

/// IntelliJ's default tab limit.
pub const MAX_TABS: usize = 10;

pub struct Tab {
    pub file: FileRef,
    pub editor: Entity<EditorState>,
    /// What ⌘-click needs to resolve symbols in this file.
    pub shared: Rc<RefCell<Shared>>,
    /// Review notes in the gutter and the text.
    pub notes: super::annotations::NoteDecorations,
    /// Keeps the import block folded until the user opens it.
    _imports: Option<Subscription>,
}

impl KitApp {
    pub(super) fn active_tab(&self) -> Option<&Tab> {
        self.tabs.get(self.active?)
    }

    pub(super) fn current(&self) -> Option<FileRef> {
        self.active_tab().map(|t| t.file)
    }

    /// The open file, when it is one of the workspace's.
    pub(super) fn workspace_current(&self) -> Option<FileId> {
        self.current().filter(|f| f.ix == WORKSPACE).map(|f| f.id)
    }

    pub(super) fn workspace_recent(&self) -> Vec<FileId> {
        self.recent.iter().filter(|f| f.ix == WORKSPACE).map(|f| f.id).collect()
    }

    /// Where `file` is on disk.
    pub(super) fn file_path(&self, file: FileRef) -> Option<PathBuf> {
        Some(self.indexes.get(file.ix)?.abs_path(file.id))
    }

    /// The tab for `file`, opening it (and closing the least recently used one past
    /// `MAX_TABS`) if needed. `None` if the file can't be read.
    pub(super) fn ensure_tab(&mut self, file: FileRef, window: &mut Window, cx: &mut Context<Self>) -> Option<usize> {
        if let Some(ix) = self.tabs.iter().position(|t| t.file == file) {
            return Some(ix);
        }
        let index = self.indexes.get(file.ix).cloned()?;
        let path = index.abs_path(file.id);
        let src = match std::fs::read_to_string(&path) {
            Ok(s) => s,
            Err(e) => {
                self.flash(tf!("cannot read {path}: {e}", path = path.display(), e = e), cx);
                return None;
            }
        };
        let shared = Rc::new(RefCell::new(Shared { index: Some(index.clone()), current: None }));
        let editor = self.new_editor(&shared, highlighter_for(&path), src.clone(), window, cx);
        let imports = import_block(&src).map(|block| fold_imports(&editor, block, cx));
        shared.borrow_mut().current = index.ctx_from_source(file.id, src);
        let notes = Self::new_note_decorations(&editor, window, cx);
        // New tabs go right of the active one, like IntelliJ.
        let at = self.active.map_or(self.tabs.len(), |a| a + 1);
        self.tabs.insert(at, Tab { file, editor, shared, notes, _imports: imports });
        self.sync_note_marks(cx);
        if let Some(a) = self.active.as_mut()
            && *a >= at
        {
            *a += 1;
        }
        let mut at = at;
        while self.tabs.len() > MAX_TABS {
            let Some(victim) = self.lru_tab(Some(at)) else { break };
            self.tabs.remove(victim);
            if victim < at {
                at -= 1;
            }
            self.active = self.active.and_then(|a| match a.cmp(&victim) {
                std::cmp::Ordering::Less => Some(a),
                std::cmp::Ordering::Equal => None,
                std::cmp::Ordering::Greater => Some(a - 1),
            });
        }
        Some(at)
    }

    /// The least recently shown tab, never `keep`.
    fn lru_tab(&self, keep: Option<usize>) -> Option<usize> {
        let age = |f: FileRef| self.recent.iter().position(|&r| r == f).map_or(-1, |p| p as isize);
        (0..self.tabs.len()).filter(|&i| Some(i) != keep).min_by_key(|&i| age(self.tabs[i].file))
    }

    fn new_editor(&self, shared: &Rc<RefCell<Shared>>, lang: &'static str, src: String, window: &mut Window, cx: &mut Context<Self>) -> Entity<EditorState> {
        let owner = cx.weak_entity();
        let provider = Rc::new(KitDefinitions(shared.clone()));
        cx.new(|cx| {
            let mut st = EditorState::new(window, cx).language(lang).line_number(true).folding(true).soft_wrap(false).default_value(src);
            // IntelliJ's "…" pill after a folded line (neutral greys: fine in light and dark).
            st.set_fold_placeholder_renderer(
                Some(Rc::new(|_| {
                    div()
                        .ml_1()
                        .px_1()
                        .rounded(px(3.))
                        .bg(hsla(0., 0., 0.5, 0.18))
                        .text_color(hsla(0., 0., 0.5, 1.))
                        .child("…")
                        .into_any_element()
                })),
                cx,
            );
            st.lsp_mut().definition_provider = Some(provider);
            st.lsp_mut().show_document = Some(Rc::new(move |params, window, cx| {
                let Some((row, col)) = parse_origin(&params.uri) else {
                    return false;
                };
                // Runs inside the editor's update: navigate once it has released its lease.
                let owner = owner.clone();
                window.defer(cx, move |window, cx| {
                    _ = owner.update(cx, |this, cx| this.navigate_from(row, col, window, cx));
                });
                true
            }));
            st
        })
    }

    /// Show tab `ix` (no history entry; `jump` records that).
    pub(super) fn activate_tab(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(ix) else { return };
        let file = tab.file;
        let focus = tab.editor.focus_handle(cx);
        self.active = Some(ix);
        self.settings_open = false;
        self.recent.retain(|&f| f != file);
        self.recent.push(file);
        self.tab_scroll.scroll_to_item(ix);
        if let Some(index) = self.indexes.get(file.ix).cloned() {
            crate::recent_files::remember(&index.abs_path(file.id));
            if file.ix == WORKSPACE {
                let id: SharedString = index.files[file.id as usize].path.to_string_lossy().to_string().into();
                self.reveal_sidebar_item(&id, ScrollStrategy::Center, cx);
            }
        }
        focus.focus(window, cx);
        cx.notify();
    }

    /// Switch tabs as the user does (click, ⌘⇧]): recorded in back / forward history,
    /// so the mouse back button returns to the previous file, as in IntelliJ.
    pub(super) fn switch_to_tab(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(ix) else { return };
        let st = tab.editor.read(cx);
        let p = st.text().offset_to_point(st.cursor());
        let loc = Loc { file: tab.file, line: p.row as u32, col: p.column as u32 };
        self.jump(loc, window, cx);
    }

    pub(super) fn close_tab_at(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.close_code_tabs(|i| i == ix, window, cx);
    }

    /// Close every tab `close` picks; if the active one goes, the most recently used of
    /// the rest takes over, like IntelliJ's "activate most recently opened tab".
    pub(super) fn close_code_tabs(&mut self, close: impl Fn(usize) -> bool, window: &mut Window, cx: &mut Context<Self>) {
        let active = self.active.and_then(|a| self.tabs.get(a)).map(|t| t.file);
        let mut i = 0;
        self.tabs.retain(|_| {
            i += 1;
            !close(i - 1)
        });
        self.active = active.and_then(|f| self.tabs.iter().position(|t| t.file == f));
        if self.active.is_none() {
            let next = (0..self.tabs.len()).max_by_key(|&i| {
                let f = self.tabs[i].file;
                self.recent.iter().position(|&r| r == f).map_or(-1, |p| p as isize)
            });
            match next {
                Some(n) => self.activate_tab(n, window, cx),
                None => self.focus_handle.focus(window, cx),
            }
        }
        cx.notify();
    }

    pub(super) fn close_tab(&mut self, _: &CloseTab, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_open {
            self.settings_open = false;
            cx.notify();
        } else if self.version_control {
            self.close_active_diff(window, cx);
        } else if let Some(a) = self.active {
            self.close_tab_at(a, window, cx);
        }
    }

    pub(super) fn next_tab(&mut self, _: &NextTab, window: &mut Window, cx: &mut Context<Self>) {
        if self.version_control {
            self.cycle_diff(1, window, cx);
        } else if let Some(a) = self.active {
            self.switch_to_tab((a + 1) % self.tabs.len(), window, cx);
        }
    }

    pub(super) fn prev_tab(&mut self, _: &PrevTab, window: &mut Window, cx: &mut Context<Self>) {
        if self.version_control {
            self.cycle_diff(-1, window, cx);
        } else if let Some(a) = self.active {
            self.switch_to_tab((a + self.tabs.len() - 1) % self.tabs.len(), window, cx);
        }
    }

    /// The tabs, in the toolbar: rounded, the active one filled (like Zed / Safari). Empty
    /// space around them still drags the window.
    pub(super) fn render_tabs(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        if self.tabs.is_empty() {
            return None;
        }
        let paths: Vec<PathBuf> = self.tabs.iter().map(|t| self.indexes.get(t.file.ix).map(|i| i.files[t.file.id as usize].path.clone()).unwrap_or_default()).collect();
        let names: Vec<String> = paths.iter().map(|p| p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()).collect();
        let mut bar = h_flex().id("tabs").flex_1().min_w_0().h_full().gap_1().overflow_x_scroll().track_scroll(&self.tab_scroll);
        for (ix, tab) in self.tabs.iter().enumerate() {
            let active = self.active == Some(ix);
            let path = paths[ix].to_string_lossy().to_string();
            let branch = self.indexes.label(tab.file.ix).cloned();
            // Same file name twice: add the parent folder, as IntelliJ does.
            let parent = (names.iter().filter(|n| **n == names[ix]).count() > 1)
                .then(|| path.rsplit('/').nth(1).map(str::to_string))
                .flatten();
            let icon = icons::icon(self.indexes.get(tab.file.ix).map_or("file", |index| icons::file_icon(index, tab.file.id)), cx);
            let theme = cx.theme();
            let (muted, fg, active_bg, hover) = (theme.muted_foreground, theme.foreground, theme.secondary_active, theme.list_hover);
            let close = div()
                .id(("tab-close", ix))
                .flex_none()
                .size(px(16.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(4.))
                .text_color(muted)
                .when(!active, |d| d.invisible().group_hover("tab", |s| s.visible()))
                .hover(|s| s.bg(hover).text_color(fg))
                .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.close_tab_at(ix, window, cx);
                }))
                .child(Icon::new(Lucide::X).size(px(12.)));
            let tab = h_flex()
                .id(("tab", ix))
                .group("tab")
                .flex_none()
                .h(px(30.))
                .pl_2p5()
                .pr_1()
                .gap_1p5()
                .rounded(px(7.))
                .when(active, |d| d.bg(active_bg).text_color(fg))
                .when(!active, |d| d.text_color(muted).hover(|s| s.bg(hover)))
                // Clicking a tab is not a window drag.
                .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                .text_sm()
                .cursor_pointer()
                .tooltip({
                    let path: SharedString = match &branch {
                        Some(branch) => format!("{path} @ {branch}").into(),
                        None => path.into(),
                    };
                    move |window, cx| gpui_kit::component::tooltip::Tooltip::new(path.clone()).build(window, cx)
                })
                .on_click(cx.listener(move |this, _, window, cx| this.switch_to_tab(ix, window, cx)))
                .on_mouse_down(MouseButton::Middle, cx.listener(move |this, _, window, cx| this.close_tab_at(ix, window, cx)))
                .child(icon)
                .child(div().max_w(px(220.)).truncate().child(names[ix].clone()))
                .children(parent.map(|p| div().text_xs().text_color(muted).child(p)))
                .children(branch.map(|b| div().max_w(px(120.)).truncate().text_xs().text_color(muted).child(b)))
                .child(close);
            let tab = self.tab_behaviour(tab, super::tab_strip::Strip::Code, ix, self.tabs.len(), names[ix].clone().into(), cx);
            bar = bar.child(tab);
        }
        Some(bar)
    }
}

/// The import block as a fold `(first import row, row after the last import)`: the fold
/// keeps its first row visible, so `import …` stays as the summary, as in IntelliJ.
/// Works on the text, so Kotlin, Java, TS and a Vue `<script>` alike.
fn import_block(src: &str) -> Option<FoldRange> {
    let (mut first, mut last, mut open) = (None, 0, false);
    for (row, line) in src.lines().enumerate() {
        let t = line.trim();
        if open {
            // A multi-line TS import: `import {` … `} from "x"`.
            last = row;
            open = !(t.contains(" from ") || t.starts_with("} from") || t.ends_with(';'));
        } else if t.starts_with("import ") || t.starts_with("import{") {
            first.get_or_insert(row);
            last = row;
            open = t.ends_with('{') || (t.contains('{') && !t.contains('}'));
        } else if first.is_some() && !(t.is_empty() || t.starts_with("//")) {
            break;
        }
    }
    let first = first?;
    let rows = src.lines().count();
    (last > first).then(|| FoldRange::new(first, (last + 1).min(rows.saturating_sub(1)).max(last)))
}

/// Fold the imports now, and again whenever the highlighter's own fold candidates (which
/// replace ours, and have no import block for Java / TS) drop it. Opened by the user (or by
/// a jump into the imports): stays open.
fn fold_imports(editor: &Entity<EditorState>, block: FoldRange, cx: &mut Context<KitApp>) -> Subscription {
    let want = Rc::new(Cell::new(true));
    sync_import_fold(editor, block, &want, cx);
    cx.observe(editor, move |_, editor, cx| sync_import_fold(&editor, block, &want, cx))
}

fn sync_import_fold(editor: &Entity<EditorState>, block: FoldRange, want: &Cell<bool>, cx: &mut App) {
    let (candidate, folded) = {
        let map = editor.read(cx).display_map();
        (map.is_fold_candidate(block.start_line), map.is_folded_at(block.start_line))
    };
    if !candidate {
        editor.update(cx, |st, cx| {
            let mut all = st.fold_candidates().to_vec();
            all.push(block);
            st.apply_highlighter_fold_candidates(all, cx);
            if want.get() {
                st.set_folded(block.start_line, true, cx);
            }
        });
    } else if want.get() && !folded {
        want.set(false);
    }
}

#[cfg(test)]
mod tests {
    use super::import_block;

    #[test]
    fn kotlin_imports() {
        let src = "package a\n\nimport a.B\nimport a.C\n\nimport d.E\n\nclass X\n";
        let b = import_block(src).unwrap();
        assert_eq!((b.start_line, b.end_line), (2, 6));
    }

    #[test]
    fn ts_multiline_import() {
        let src = "<script setup lang=\"ts\">\nimport {\n  a,\n  b,\n} from \"x\"\nimport y from \"y\"\nconst z = 1\n";
        let b = import_block(src).unwrap();
        assert_eq!((b.start_line, b.end_line), (1, 6));
    }

    #[test]
    fn single_import_is_not_folded() {
        assert!(import_block("import a.B\n\nclass X\n").is_none());
    }
}
