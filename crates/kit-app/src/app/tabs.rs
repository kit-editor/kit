//! Editor tabs, IntelliJ style: one read-only editor per open file (so scroll position,
//! cursor and folds survive switching), at most `MAX_TABS`, least recently used closes first.

use super::*;
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::Icon;

/// IntelliJ's default tab limit.
pub const MAX_TABS: usize = 10;
const TAB_BAR_H: Pixels = px(36.);

pub struct Tab {
    pub file: FileId,
    pub editor: Entity<EditorState>,
    /// What ⌘-click needs to resolve symbols in this file.
    pub shared: Rc<RefCell<Shared>>,
}

impl KitApp {
    pub(super) fn active_tab(&self) -> Option<&Tab> {
        self.tabs.get(self.active?)
    }

    pub(super) fn current(&self) -> Option<FileId> {
        self.active_tab().map(|t| t.file)
    }

    /// The tab for `file`, opening it (and closing the least recently used one past
    /// `MAX_TABS`) if needed. `None` if the file can't be read.
    pub(super) fn ensure_tab(&mut self, file: FileId, window: &mut Window, cx: &mut Context<Self>) -> Option<usize> {
        if let Some(ix) = self.tabs.iter().position(|t| t.file == file) {
            return Some(ix);
        }
        let index = self.index.clone()?;
        let path = index.abs_path(file);
        let src = match std::fs::read_to_string(&path) {
            Ok(s) => s,
            Err(e) => {
                self.flash(format!("kan {} niet lezen: {e}", path.display()), cx);
                return None;
            }
        };
        let shared = Rc::new(RefCell::new(Shared { index: Some(index.clone()), current: None }));
        let editor = self.new_editor(&shared, highlighter_for(&path), src.clone(), window, cx);
        shared.borrow_mut().current = index.ctx_from_source(file, src);
        // New tabs go right of the active one, like IntelliJ.
        let at = self.active.map_or(self.tabs.len(), |a| a + 1);
        self.tabs.insert(at, Tab { file, editor, shared });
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
        let age = |f: FileId| self.recent.iter().position(|&r| r == f).map_or(-1, |p| p as isize);
        (0..self.tabs.len()).filter(|&i| Some(i) != keep).min_by_key(|&i| age(self.tabs[i].file))
    }

    fn new_editor(&self, shared: &Rc<RefCell<Shared>>, lang: &'static str, src: String, window: &mut Window, cx: &mut Context<Self>) -> Entity<EditorState> {
        let owner = cx.weak_entity();
        let provider = Rc::new(KitDefinitions(shared.clone()));
        cx.new(|cx| {
            let mut st = EditorState::new(window, cx).language(lang).line_number(true).folding(true).soft_wrap(false).default_value(src);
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
        if let Some(index) = &self.index {
            let id: SharedString = index.files[file as usize].path.to_string_lossy().to_string().into();
            self.tree_state.update(cx, |t, cx| {
                t.reveal_item(&id, ScrollStrategy::Center, cx);
                if let Some(i) = t.index_of(&id) {
                    t.set_selected_index(Some(i), cx);
                }
            });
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
        if ix >= self.tabs.len() {
            return;
        }
        let was_active = self.active == Some(ix);
        self.tabs.remove(ix);
        self.active = match self.active {
            Some(a) if a > ix => Some(a - 1),
            Some(a) if a == ix => None,
            a => a,
        };
        if was_active {
            // Like IntelliJ's "activate most recently opened tab".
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

    pub(super) fn render_tab_bar(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let index = self.index.clone()?;
        if self.tabs.is_empty() {
            return None;
        }
        let names: Vec<String> = self
            .tabs
            .iter()
            .map(|t| index.files[t.file as usize].path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default())
            .collect();
        let mut bar = h_flex().id("tabs").size_full().overflow_x_scroll().track_scroll(&self.tab_scroll);
        for (ix, tab) in self.tabs.iter().enumerate() {
            let active = self.active == Some(ix);
            let path = index.files[tab.file as usize].path.to_string_lossy().to_string();
            // Same file name twice: add the parent folder, as IntelliJ does.
            let parent = (names.iter().filter(|n| **n == names[ix]).count() > 1)
                .then(|| path.rsplit('/').nth(1).map(str::to_string))
                .flatten();
            let icon = icons::icon(icons::file_icon(&index, tab.file), cx);
            let theme = cx.theme();
            let (muted, fg, accent, hover, border) = (theme.muted_foreground, theme.foreground, theme.primary, theme.list_hover, theme.border);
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
            bar = bar.child(
                h_flex()
                    .id(("tab", ix))
                    .group("tab")
                    .flex_none()
                    .h_full()
                    .pl_3()
                    .pr_1p5()
                    .gap_1p5()
                    .border_r_1()
                    .border_color(border)
                    .relative()
                    .when(active, |d| {
                        d.text_color(fg).child(div().absolute().bottom_0().left_0().right_0().h(px(2.)).bg(accent))
                    })
                    .when(!active, |d| d.text_color(muted).hover(|s| s.bg(hover)))
                    .text_sm()
                    .cursor_pointer()
                    .tooltip({
                        let path: SharedString = path.into();
                        move |window, cx| gpui_kit::component::tooltip::Tooltip::new(path.clone()).build(window, cx)
                    })
                    .on_click(cx.listener(move |this, _, window, cx| this.switch_to_tab(ix, window, cx)))
                    .on_mouse_down(MouseButton::Middle, cx.listener(move |this, _, window, cx| this.close_tab_at(ix, window, cx)))
                    .child(icon)
                    .child(div().max_w(px(220.)).truncate().child(names[ix].clone()))
                    .children(parent.map(|p| div().text_xs().text_color(muted).child(p)))
                    .child(close),
            );
        }
        let theme = cx.theme();
        Some(div().h(TAB_BAR_H).flex_none().border_b_1().border_color(theme.border).bg(theme.sidebar).child(bar))
    }
}
