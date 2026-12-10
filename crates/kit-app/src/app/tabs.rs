//! Editor tabs, IntelliJ style: one read-only editor per open file (so scroll position,
//! cursor and folds survive switching). Code and change tabs share one strip; the
//! least recently used tab of a kind closes past its existing limit.

use super::*;
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::Icon;
use gpui_kit::component::input::FoldRange;
use super::git_view::DiffTab;

/// Existing per-kind tab limit.
pub const MAX_TABS: usize = 10;

pub struct Tab {
    pub file: FileRef,
    pub editor: Entity<EditorState>,
    /// What ⌘-click needs to resolve symbols in this file.
    pub shared: Rc<RefCell<Shared>>,
    /// Review notes in the gutter and the text.
    pub notes: super::annotations::NoteDecorations,
    pub(super) blame: super::blame::Blame,
    /// Keeps the import block folded until the user opens it.
    _imports: Option<Subscription>,
}

/// One strip and one active position, regardless of which sidebar opened a tab.
pub(super) enum TabKind {
    Code(Tab),
    Change(DiffTab),
}

pub(super) struct OpenTab {
    kind: TabKind,
    used: u64,
}

impl OpenTab {
    pub(super) fn code(&self) -> Option<&Tab> {
        if let TabKind::Code(tab) = &self.kind { Some(tab) } else { None }
    }

    pub(super) fn code_mut(&mut self) -> Option<&mut Tab> {
        if let TabKind::Code(tab) = &mut self.kind { Some(tab) } else { None }
    }

    pub(super) fn diff(&self) -> Option<&DiffTab> {
        if let TabKind::Change(tab) = &self.kind { Some(tab) } else { None }
    }

    pub(super) fn diff_mut(&mut self) -> Option<&mut DiffTab> {
        if let TabKind::Change(tab) = &mut self.kind { Some(tab) } else { None }
    }
}


impl KitApp {
    /// Active ordinary-file editor; a change tab has its own DiffState instead.
    pub(super) fn active_tab(&self) -> Option<&Tab> {
        self.tabs.get(self.active?)?.code()
    }

    pub(super) fn active_diff(&self) -> Option<&DiffTab> {
        self.tabs.get(self.active?)?.diff()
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
        if let Some(ix) = self.tabs.iter().position(|t| t.code().is_some_and(|tab| tab.file == file)) {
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
        let at = self.insert_tab(TabKind::Code(Tab { file, editor, shared, notes, blame: Default::default(), _imports: imports }));
        self.sync_note_marks(cx);
        Some(at)
    }

    /// New tabs go right of the active one. Preserve the previous allowance of ten
    /// ordinary files and ten changes without having separate strips.
    pub(super) fn insert_tab(&mut self, kind: TabKind) -> usize {
        let is_diff = matches!(&kind, TabKind::Change(_));
        let mut at = self.active.map_or(self.tabs.len(), |a| a + 1);
        self.tabs.insert(at, OpenTab { kind, used: 0 });
        let same_kind = |tab: &OpenTab| tab.diff().is_some() == is_diff;
        while self.tabs.iter().filter(|t| same_kind(t)).count() > MAX_TABS {
            let victim = (0..self.tabs.len()).filter(|&i| i != at && same_kind(&self.tabs[i]))
                .min_by_key(|&i| self.tabs[i].used).unwrap();
            self.tabs.remove(victim);
            if victim < at { at -= 1; }
            self.active = self.active.and_then(|a| match a.cmp(&victim) {
                std::cmp::Ordering::Less => Some(a),
                std::cmp::Ordering::Equal => None,
                std::cmp::Ordering::Greater => Some(a - 1),
            });
        }
        at
    }

    /// Activation without a window is also used by the development startup path.
    pub(super) fn mark_tab_active(&mut self, ix: usize) {
        if ix >= self.tabs.len() { return; }
        if self.active != Some(ix) {
            self.git.pointer = Default::default();
            self.git.link = None;
            self.selection_button = Default::default();
        }
        self.active = Some(ix);
        self.tab_clock += 1;
        self.tabs[ix].used = self.tab_clock;
        self.tab_scroll.scroll_to_item(ix);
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

    /// Show any tab without changing the sidebar or recording a navigation jump.
    pub(super) fn activate_tab(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(ix) else { return };
        let (focus, file) = match &tab.kind {
            TabKind::Code(tab) => (tab.editor.focus_handle(cx), Some(tab.file)),
            TabKind::Change(tab) => (tab.state.read(cx).focus_handle(cx), None),
        };
        self.mark_tab_active(ix);
        self.settings_open = false;
        if let Some(file) = file {
            self.recent.retain(|&f| f != file);
            self.recent.push(file);
            if let Some(index) = self.indexes.get(file.ix) {
                crate::recent_files::remember(&index.abs_path(file.id));
            }
        }
        focus.focus(window, cx);
        cx.notify();
    }

    /// Switching to a code tab still records its cursor location in navigation history.
    pub(super) fn switch_to_tab(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(ix) else { return };
        if let Some(tab) = tab.code() {
            let st = tab.editor.read(cx);
            let p = st.text().offset_to_point(st.cursor());
            let loc = Loc { file: tab.file, line: p.row as u32, col: p.column as u32 };
            self.jump(loc, window, cx);
        } else {
            self.activate_tab(ix, window, cx);
        }
    }

    pub(super) fn close_tab_at(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.close_tabs(|i| i == ix, window, cx);
    }

    /// Context menu and keyboard close operations use the same mixed strip.
    pub(super) fn close_tabs(&mut self, close: impl Fn(usize) -> bool, window: &mut Window, cx: &mut Context<Self>) {
        let active = self.active.filter(|&a| !close(a)).map(|a| a - (0..a).filter(|&i| close(i)).count());
        let mut i = 0;
        self.tabs.retain(|_| { i += 1; !close(i - 1) });
        self.active = active;
        if self.active.is_none() {
            match (0..self.tabs.len()).max_by_key(|&i| self.tabs[i].used) {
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
        } else if let Some(a) = self.active {
            self.close_tab_at(a, window, cx);
        }
    }

    pub(super) fn next_tab(&mut self, _: &NextTab, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(a) = self.active {
            self.switch_to_tab((a + 1) % self.tabs.len(), window, cx);
        }
    }

    pub(super) fn prev_tab(&mut self, _: &PrevTab, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(a) = self.active {
            self.switch_to_tab((a + self.tabs.len() - 1) % self.tabs.len(), window, cx);
        }
    }

    /// The tabs, in the toolbar: rounded, the active one filled (like Zed / Safari). Empty
    /// space around them still drags the window.
    pub(super) fn render_tabs(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        if self.tabs.is_empty() {
            return None;
        }
        let paths: Vec<PathBuf> = self.tabs.iter().map(|tab| match &tab.kind {
            TabKind::Code(tab) => self.indexes.get(tab.file.ix).map(|i| i.files[tab.file.id as usize].path.clone()).unwrap_or_default(),
            TabKind::Change(tab) => PathBuf::from(&tab.change.path),
        }).collect();
        let names: Vec<String> = paths.iter().map(|p| p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()).collect();
        let mut bar = h_flex().id("tabs").flex_1().min_w_0().h_full().gap_1().overflow_x_scroll().track_scroll(&self.tab_scroll);
        for (ix, tab) in self.tabs.iter().enumerate() {
            let active = self.active == Some(ix);
            let path = paths[ix].to_string_lossy().to_string();
            let change = tab.diff();
            let is_diff = change.is_some();
            let title = if is_diff { tf!("Change: {name}", name = names[ix]) } else { names[ix].clone() };
            let branch = tab.code().and_then(|tab| self.indexes.label(tab.file.ix).cloned());
            // Same names within the same kind: add the parent folder.
            let parent = (names.iter().enumerate().filter(|(i, n)| **n == names[ix] && self.tabs[*i].diff().is_some() == is_diff).count() > 1)
                .then(|| path.rsplit(std::path::is_separator).nth(1).map(str::to_string)).flatten();
            let (icon, color, tip): (AnyElement, Option<Hsla>, SharedString) = match &tab.kind {
                TabKind::Code(tab) => (
                    icons::icon(self.indexes.get(tab.file.ix).map_or("file", |index| icons::file_icon(index, tab.file.id)), cx), None,
                    match &branch { Some(branch) => format!("{path} @ {branch}").into(), None => path.clone().into() }),
                TabKind::Change(tab) => {
                    let color = git_view::status_color(tab.change.status, cx);
                    let since = tab.against.as_ref().and_then(|a| a.branch.as_ref()).map(|b| format!("\n{}", tf!("Since {branch}", branch = b))).unwrap_or_default();
                    (Icon::new(Lucide::GitCompare).small().text_color(color).into_any_element(), Some(color),
                        format!("{}: {}\n{} — {}{since}", tab.change.status.describe(), tab.change.path, tab.worktree_label, tab.worktree.display()).into())
                }
            };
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
                .role(Role::Tab)
                .aria_label(title.clone())
                .aria_selected(active)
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
                .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx))
                .on_click(cx.listener(move |this, _, window, cx| this.switch_to_tab(ix, window, cx)))
                .on_mouse_down(MouseButton::Middle, cx.listener(move |this, _, window, cx| this.close_tab_at(ix, window, cx)))
                .child(icon)
                .child(div().max_w(px(220.)).truncate().when_some(color, |d, color| d.text_color(color)).child(title.clone()))
                .children(parent.map(|p| div().text_xs().text_color(muted).child(p)))
                .children(branch.map(|b| div().max_w(px(120.)).truncate().text_xs().text_color(muted).child(b)))
                .child(close);
            let tab = self.tab_behaviour(tab, ix, self.tabs.len(), title.into(), cx);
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

#[cfg(test)]
mod mixed_tab_tests {
    use crate::{app::{KitApp, indexes::FileRef}, git::{Change, Status, Worktree}, project::Project};
    use gpui_kit::{AppContext, TestAppContext, WindowBounds, WindowOptions, px, size};
    use gpui_kit::test::TestWindowExt;
    use std::path::Path;

    #[gpui_kit::test]
    fn file_and_change_tabs_stay_in_one_pane_when_switching_sidebars(cx: &mut TestAppContext) {
        let directory = std::env::temp_dir().join(format!("kit-mixed-tabs-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let directory = directory.canonicalize().unwrap();
        std::fs::write(directory.join("App.kt"), "class App\n").unwrap();
        let project = Project::folder(directory.clone());
        let (window, view) = cx.update(|cx| {
            gpui_kit::init(cx);
            crate::themes::Catalog::reload(cx);
            crate::bind_keys(cx);
            cx.set_global(crate::Projects::default());
            gpui_kit::open_window(WindowOptions { window_bounds: Some(WindowBounds::centered(None, size(px(1200.), px(800.)), cx)), ..Default::default() }, cx,
                |window, cx| cx.new(|cx| KitApp::new(project, window, cx))).unwrap()
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            let editor = view.update(cx, |app, cx| {
                let file = FileRef::workspace(app.index().unwrap().file_by_path(Path::new("App.kt")).unwrap());
                let at = app.ensure_tab(file, window, cx).unwrap();
                // No persistent recent-file writes in this test.
                app.mark_tab_active(at);
                app.active_tab().unwrap().editor.clone()
            });
            window.render_frame(cx);
            window.click("sidebar-git", cx);
            assert!(view.read(cx).git_sidebar);
            assert_eq!(view.read(cx).active_tab().unwrap().editor, editor);
            assert_eq!(window.find(("tab", 0usize)).label(), Some("App.kt"));
            let diff = view.update(cx, |app, cx| {
                let worktree = Worktree { path: directory.clone(), branch: Some("main".into()), head: String::new(), main: true };
                let change = Change { path: "App.kt".into(), old_path: None, status: Status::Modified, added: Some(1), removed: Some(1) };
                let at = app.add_diff_in(worktree.clone(), change.clone(), cx);
                assert_eq!(app.add_diff_in(worktree, change, cx), at, "same diff is reused");
                app.activate_tab(at, window, cx);
                app.active_diff().unwrap().state.clone()
            });
            window.render_frame(cx);
            assert_eq!(view.read(cx).tabs.len(), 2);
            assert_eq!(window.find(("tab", 0usize)).selected(), Some(false));
            let change_label = window.find(("tab", 1usize));
            assert!(matches!(change_label.label(), Some("Change: App.kt" | "Wijziging: App.kt")));
            assert_eq!(change_label.selected(), Some(true));
            window.click("sidebar-code", cx);
            assert!(!view.read(cx).git_sidebar);
            assert_eq!(view.read(cx).active_diff().unwrap().state, diff);
            view.update(cx, |app, cx| {
                app.mark_tab_active(0);
                cx.notify();
            });
            window.render_frame(cx);
            assert_eq!(view.read(cx).active_tab().unwrap().editor, editor);
            window.click(("tab", 1usize), cx);
            assert_eq!(view.read(cx).active_diff().unwrap().state, diff);
            assert!(!view.read(cx).git_sidebar);
            view.update(cx, |app, cx| {
                // Reordering and closing operate on both kinds in the same strip.
                super::super::tab_strip::move_item(&mut app.tabs, &mut app.active, 1, 0);
                assert_eq!(app.active_diff().unwrap().state, diff);
                app.close_tab_at(1, window, cx);
                assert_eq!(app.tabs.len(), 1);
                assert_eq!(app.active_diff().unwrap().state, diff);
            });
        }).unwrap();
        let _ = std::fs::remove_dir_all(&directory);
    }
}
