//! Workspace section headers live outside the repository trees. All sections scroll together.
use super::*;
use gpui_kit::component::Icon;
use gpui_kit::component::menu::DropdownMenu;
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::scroll::ScrollableElement;

pub(super) const ROW_HEIGHT: Pixels = px(30.);
const HEADER_HEIGHT: Pixels = px(34.);

pub(super) fn file_list_style(sectioned: bool) -> StyleRefinement {
    let style = StyleRefinement::default().flex_grow_1().size_full();
    if sectioned { style.overflow_hidden() } else { style }
}

/// Only an actual primary selection change should clear other sections' primary row.
fn newly_selected_row(state: &TreeState, previous: &mut Option<(usize, SharedString)>) -> Option<usize> {
    let selection = state.selected_index().zip(state.selected_item().map(|item| item.id.clone()));
    if *previous == selection { return None; }
    *previous = selection.clone();
    selection.map(|(ix, _)| ix)
}

fn workspace_scroll_view(list: impl IntoElement, scroll: &ScrollHandle) -> Div {
    div().relative().size_full()
        .child(gpui_kit::base::ScrollBounce::new("workspace-scroll-bounce", scroll, list))
        .vertical_scrollbar(scroll)
}

pub(super) struct Section {
    name: Option<String>,
    collapsed: bool,
    sort: RepoSort,
    roots: Vec<PathBuf>,
    pub(super) tree: Entity<TreeState>,
    _changes: Subscription,
}

impl Section {
    pub fn new(section: crate::tree::RepositorySection, cx: &mut Context<KitApp>) -> Self {
        let roots = section.repositories.iter().filter_map(|r| r.id.strip_prefix("dir:").map(PathBuf::from)).collect();
        let tree = cx.new(|cx| TreeState::new(cx).items(section.repositories));
        let mut previous_selection = None;
        let changes = cx.observe(&tree, move |this, state, cx| {
            // A tree also notifies on scroll, hover and expansion. Selection
            // bookkeeping is independent of scrolling the shared viewport.
            if newly_selected_row(state.read(cx), &mut previous_selection).is_some() {
                for other in &this.sections {
                    if other.tree != state && other.tree.read(cx).selected_index().is_some() {
                        other.tree.update(cx, |tree, cx| tree.set_selected_index(None, cx));
                    }
                }
            }
            cx.notify();
        });
        Self { name: section.name, collapsed: section.collapsed, sort: section.sort, roots, tree, _changes: changes }
    }

    pub(super) fn collapsed(&self) -> bool { self.collapsed }

    fn tree_height(&self, cx: &App) -> Pixels {
        if self.collapsed { return px(0.); }
        let tree = self.tree.read(cx);
        ROW_HEIGHT * (0..).take_while(|i| tree.entry(*i).is_some()).count() as f32
    }


}

impl KitApp {
    pub(super) fn selected_file_tree(&self, cx: &App) -> Option<&Entity<TreeState>> {
        if self.sections.is_empty() {
            return self.tree_state.read(cx).selected_entry().map(|_| &self.tree_state);
        }
        self.sections.iter().filter(|section| !section.collapsed).map(|section| &section.tree)
            .find(|tree| tree.read(cx).selected_entry().is_some())
    }

    pub(super) fn render_tree(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.sections.is_empty() {
            return self.render_file_tree(&self.tree_state, false, RepoSort::Manual, cx).into_any_element();
        }
        let mut list = v_flex().id("workspace-sections").size_full().overflow_y_scroll().track_scroll(&self.section_scroll);
        for (i, section) in self.sections.iter().enumerate() {
            let title = if let Some(name) = &section.name {
                let name = name.clone();
                let expanded = !section.collapsed;
                let chevron = if expanded { IconName::ChevronDown } else { IconName::ChevronRight };
                let drag = RowDrag::new(cx.entity().downgrade(), Surface::Sidebar, WorkspaceRow::Group(name.clone()), name.clone().into());
                let header = h_flex().id(("section-heading", i)).role(Role::Button).aria_label(name.clone()).aria_expanded(expanded)
                    .tab_index(0).focus_visible(|s| s.bg(cx.theme().list_hover)).flex_1().min_w_0().h_full().items_center().pl_3().gap_1()
                    .text_sm().text_color(cx.theme().muted_foreground).cursor_pointer()
                    .hover(|s| s.text_color(cx.theme().sidebar_foreground))
                    .child(div().truncate().child(name.clone())).child(Icon::new(chevron).xsmall())
                    .on_key_down(cx.listener({
                        let name = name.clone();
                        move |this, event: &KeyDownEvent, _, cx| {
                            let collapsed = match event.keystroke.key.as_str() {
                                "space" | "enter" => expanded, "left" => true, "right" => false, _ => return,
                            };
                            this.set_section_collapsed(&name, collapsed, cx);
                            cx.stop_propagation();
                        }
                    }))
                    .on_click(cx.listener(move |this, _, _, cx| this.set_section_collapsed(&name, expanded, cx)));
                if self.file_view == file_views::FileView::Project {
                    let header = drag.source(header);
                    drag.target(header, false).into_any_element()
                } else { header.into_any_element() }
            } else {
                let label = if self.sections.len() == 1 { "Repositories" } else { t("Ungrouped") };
                h_flex().flex_1().h_full().items_center().pl_3().text_sm()
                    .text_color(cx.theme().muted_foreground).child(label).into_any_element()
            };
            let header_group: SharedString = format!("section-hover-{i}").into();
            let options = self.section_options(i, section, header_group.clone(), cx);
            list = list.child(h_flex().group(header_group).w_full().flex_none().h(HEADER_HEIGHT).pr_2().items_center()
                .child(title).child(options));
            let height = section.tree_height(cx);
            if height > px(0.) {
                list = list.child(div().flex_none().w_full().h(height).child(self.render_file_tree(&section.tree, section.name.is_some(), section.sort, cx)));
            }
        }
        workspace_scroll_view(list, &self.section_scroll).into_any_element()
    }

    fn section_options(&self, i: usize, section: &Section, hover: SharedString, cx: &Context<Self>) -> impl IntoElement + use<> {
        let owner = cx.entity().downgrade();
        let name = section.name.clone();
        let current = section.sort;
        Button::new(("section-options", i)).ghost().small().icon(Icon::new(Lucide::SlidersHorizontal))
            .tooltip(t("Section options")).accessibility_label(t("Section options")).opacity(0.)
            .group_hover(hover, |s| s.opacity(1.)).focus_visible(|s| s.opacity(1.))
            .dropdown_menu(move |menu, window, cx| {
                let edit_owner = owner.clone();
                let sort_owner = owner.clone();
                let section = name.clone();
                menu.item(PopupMenuItem::new(t("Organize sidebar…")).on_click(move |_, window, cx| {
                    _ = edit_owner.update(cx, |this, cx| {
                        this.open_settings(&OpenSettings, window, cx);
                        this.settings_page = SettingsPage::Projects;
                        if let Some(i) = this.settings.workspace_index(&this.project) {
                            this.edit_workspace(Some(i), window, cx);
                        }
                    });
                })).submenu(t("Sort repositories by"), window, cx, move |mut menu, _, _| {
                    for (mode, label) in [
                        (RepoSort::Manual, t("Manual order")),
                        (RepoSort::Alphabetical, t("Alphabetical")),
                        (RepoSort::LastUpdated, t("Last updated")),
                    ] {
                        let owner = sort_owner.clone();
                        let name = section.clone();
                        menu = menu.item(PopupMenuItem::new(label).checked(mode == current).on_click(move |_, _, cx| {
                            _ = owner.update(cx, |this, cx| this.set_section_sort(name.as_deref(), mode, cx));
                        }));
                    }
                    menu
                })
            })
    }

    fn set_section_sort(&mut self, section: Option<&str>, sort: RepoSort, cx: &mut Context<Self>) {
        let mut settings = Settings::load();
        let Some(i) = settings.workspace_index(&self.project) else { return };
        let ws = &mut settings.workspaces[i];
        if let Some(name) = section {
            let Some(group) = ws.groups.iter_mut().find(|g| g.name == name) else { return };
            group.sort = sort;
        } else {
            ws.ungrouped_sort = sort;
        }
        settings.save();
        self.replace_settings(settings, cx);
        if sort == RepoSort::LastUpdated { self.refresh_commit_dates(cx); }
    }

    /// Keep Git I/O off the UI thread. Refresh when choosing this mode or returning to Kit.
    pub(super) fn refresh_commit_dates(&mut self, cx: &mut Context<Self>) {
        if !self.sections.iter().any(|s| s.sort == RepoSort::LastUpdated) { return; }
        let Some(i) = self.settings.workspace_index(&self.project) else { return };
        let repos = self.settings.workspaces[i].repos.clone();
        self._commit_dates_task = cx.spawn(async move |owner, cx| {
            let dates = cx.background_spawn(async move {
                repos.into_iter().filter_map(|path| {
                    let output = std::process::Command::new("git").arg("-C").arg(&path)
                        .args(["log", "-1", "--format=%ct", "HEAD", "--"]).output().ok()?;
                    if !output.status.success() { return None; }
                    let date = std::str::from_utf8(&output.stdout).ok()?.trim().parse::<i64>().ok()?;
                    Some((path, date))
                }).collect()
            }).await;
            _ = owner.update(cx, |this, cx| {
                if this.commit_dates != dates {
                    this.commit_dates = dates;
                    this.refresh_visible_tree(cx);
                    cx.notify();
                }
            });
        });
    }

    fn set_section_collapsed(&mut self, name: &str, collapsed: bool, cx: &mut Context<Self>) {
        let Some(section) = self.sections.iter_mut().find(|s| s.name.as_deref() == Some(name)) else { return };
        if section.collapsed == collapsed { return; }
        section.collapsed = collapsed;
        if collapsed {
            if section.tree.read(cx).selected_index().is_some() {
                section.tree.update(cx, |tree, cx| tree.set_selected_index(None, cx));
            }
            self.reconcile_file_selection(cx);
        }
        let mut latest = Settings::load();
        for settings in [&mut self.settings, &mut latest] {
            if let Some(i) = settings.workspace_index(&self.project)
                && let Some(group) = settings.workspaces[i].groups.iter_mut().find(|g| g.name == name) {
                group.collapsed = collapsed;
            }
        }
        latest.save();
        cx.notify();
    }

    pub(super) fn reveal_sidebar_item(&mut self, id: &SharedString, strategy: ScrollStrategy, cx: &mut Context<Self>) -> bool {
        let path = Path::new(id.strip_prefix("dir:").unwrap_or(id));
        let section = self.sections.iter().flat_map(|s| s.roots.iter().map(move |root| (s, root)))
            .filter(|(_, root)| path.starts_with(root)).max_by_key(|(_, root)| root.components().count()).map(|(s, _)| s);
        let state = section.map_or_else(|| self.tree_state.clone(), |s| s.tree.clone());
        let collapsed = section.filter(|s| s.collapsed).and_then(|s| s.name.clone());
        let ix = state.update(cx, |t, cx| {
            t.reveal_item(id, strategy, cx);
            let ix = t.index_of(id)?;
            t.set_selected_index(Some(ix), cx);
            Some(ix)
        });
        if let Some(ix) = ix {
            self.clear_file_selection(cx);
            if let Some(name) = collapsed { self.set_section_collapsed(&name, false, cx); }
            self.scroll_section_row(&state, ix, strategy, cx);
            true
        } else { false }
    }

    pub(super) fn prepare_file_tree_keyboard_navigation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.clear_file_selection(cx);
        if self.sections.is_empty() { return; }
        // The native Tree handles the arrow key after our capture handler. Reveal
        // its new primary row once, not on every later TreeState notification.
        let owner = cx.entity().downgrade();
        window.defer(cx, move |_, cx| {
            _ = owner.update(cx, |this, cx| {
                if let Some(tree) = this.selected_file_tree(cx)
                    && let Some(ix) = tree.read(cx).selected_index() {
                    this.scroll_section_row(tree, ix, ScrollStrategy::Nearest, cx);
                    cx.notify();
                }
            });
        });
    }

    fn scroll_section_row(&self, tree: &Entity<TreeState>, ix: usize, strategy: ScrollStrategy, cx: &App) {
        let mut top = px(0.);
        for section in &self.sections {
            top += HEADER_HEIGHT;
            if &section.tree == tree {
                if section.collapsed { return; }
                top += ROW_HEIGHT * ix as f32;
                let viewport = self.section_scroll.bounds().size.height;
                let start = -self.section_scroll.offset().y;
                if top >= start && top + ROW_HEIGHT <= start + viewport { return; }
                let offset = match strategy {
                    ScrollStrategy::Center => top - (viewport - ROW_HEIGHT) * 0.5,
                    ScrollStrategy::Nearest if top > start => top + ROW_HEIGHT - viewport,
                    _ => top,
                };
                self.section_scroll.set_offset(point(px(0.), -offset.max(px(0.))));
                return;
            }
            top += section.tree_height(cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{HEADER_HEIGHT, ROW_HEIGHT, file_list_style, newly_selected_row, workspace_scroll_view};
    use gpui_kit::{AppContext, Context, Entity, InteractiveElement, IntoElement, ParentElement, Render, ScrollDelta, ScrollEvent, ScrollHandle, StatefulInteractiveElement, Styled, Subscription, TestAppContext, Window, div, point, px};
    use gpui_kit::component::{v_flex, tree::{TreeItem, TreeState}};

    struct ScrollFixture {
        scroll: ScrollHandle,
        trees: Vec<Entity<TreeState>>,
        _tree_changes: Subscription,
    }

    impl Render for ScrollFixture {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let mut list = v_flex().id("fixture-sections").size_full().overflow_y_scroll().track_scroll(&self.scroll);
            for tree in &self.trees {
                list = list.child(div().h(HEADER_HEIGHT).flex_none()).child(
                    div().w_full().h(ROW_HEIGHT * 20.).flex_none().child(
                        gpui_kit::base::Tree::new(tree)
                            .item(|_, entry, _, _, _| div().h(ROW_HEIGHT).child(entry.item().label.clone()).into_any_element())
                            .list_style(file_list_style(true)).relative().size_full()
                    )
                );
            }
            div().w(px(250.)).h(px(200.)).child(workspace_scroll_view(list, &self.scroll))
        }
    }

    #[gpui_kit::test]
    fn scrolling_over_repo_rows_reaches_last_workspace_section(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (view, cx) = cx.add_window_view(|_, cx| {
            let trees = (0..2).map(|section| {
                let tree = cx.new(|cx| TreeState::new(cx).items((0..20).map(|row| {
                    TreeItem::new(format!("{section}-{row}"), format!("Row {row}"))
                }).collect::<Vec<_>>()));
                tree
            }).collect::<Vec<_>>();
            let mut previous = None;
            let tree_changes = cx.observe(&trees[0], move |fixture: &mut ScrollFixture, tree, cx| {
                if newly_selected_row(tree.read(cx), &mut previous).is_some() {
                    fixture.scroll.set_offset(Default::default());
                }
            });
            trees[0].update(cx, |state, cx| state.set_selected_index(Some(0), cx));
            ScrollFixture { scroll: ScrollHandle::new(), trees, _tree_changes: tree_changes }
        });
        cx.update(|window, cx| { window.draw(cx).clear(cx); });
        for _ in 0..10 {
            cx.simulate_event(ScrollEvent {
                position: point(px(30.), px(90.)),
                delta: ScrollDelta::Lines(point(0., -12.)),
                ..Default::default()
            });
            cx.update(|window, cx| { window.draw(cx).clear(cx); });
        }
        // An unrelated tree notification (for example from scrolling/hovering) must
        // not snap the viewport back to the selected row in the first section.
        cx.update(|_, cx| {
            let tree = view.read(cx).trees[0].clone();
            tree.update(cx, |_, cx| cx.notify());
        });
        cx.update(|window, cx| { window.draw(cx).clear(cx); });
        cx.update(|_, cx| {
            let fixture = view.read(cx);
            let max = fixture.scroll.max_offset().y;
            assert!(max > px(1000.), "workspace content must extend beyond the viewport");
            assert_eq!(fixture.scroll.offset().y, -max, "wheel scrolling reaches the final row");
            for (i, tree) in fixture.trees.iter().enumerate() {
                let state = tree.read(cx);
                assert_eq!(state.scroll_handle().0.borrow().base_handle.offset().y, px(0.), "embedded trees must not scroll independently");
                assert_eq!(state.selected_index(), (i == 0).then_some(0));
            }
        });
    }
}
