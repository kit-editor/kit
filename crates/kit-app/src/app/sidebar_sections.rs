//! Workspace section headers live outside the repository trees. All sections scroll together.
use super::*;
use gpui_kit::component::Icon;
use gpui_kit::component::menu::DropdownMenu;
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::scroll::ScrollableElement;

pub(super) const ROW_HEIGHT: Pixels = px(30.);
const HEADER_HEIGHT: Pixels = px(34.);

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
        let changes = cx.observe(&tree, |this, state, cx| {
            if let Some(ix) = state.read(cx).selected_index() {
                for other in &this.sections {
                    if other.tree != state && other.tree.read(cx).selected_index().is_some() {
                        other.tree.update(cx, |tree, cx| tree.set_selected_index(None, cx));
                    }
                }
                this.scroll_section_row(&state, ix, ScrollStrategy::Nearest, cx);
            }
            cx.notify();
        });
        Self { name: section.name, collapsed: section.collapsed, sort: section.sort, roots, tree, _changes: changes }
    }

    fn tree_height(&self, cx: &App) -> Pixels {
        if self.collapsed { return px(0.); }
        let tree = self.tree.read(cx);
        ROW_HEIGHT * (0..).take_while(|i| tree.entry(*i).is_some()).count() as f32
    }


}

impl KitApp {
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
                let header = drag.source(header);
                drag.target(header, false).into_any_element()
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
        div().relative().size_full().child(list).vertical_scrollbar(&self.section_scroll).into_any_element()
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

    pub(super) fn reveal_sidebar_item(&mut self, id: &SharedString, strategy: ScrollStrategy, cx: &mut Context<Self>) {
        let path = Path::new(id.strip_prefix("dir:").unwrap_or(id));
        let section = self.sections.iter().flat_map(|s| s.roots.iter().map(move |root| (s, root)))
            .filter(|(_, root)| path.starts_with(root)).max_by_key(|(_, root)| root.components().count()).map(|(s, _)| s);
        let state = section.map_or_else(|| self.tree_state.clone(), |s| s.tree.clone());
        if let Some(name) = section.filter(|s| s.collapsed).and_then(|s| s.name.clone()) {
            self.set_section_collapsed(&name, false, cx);
        }
        let ix = state.update(cx, |t, cx| {
            t.reveal_item(id, strategy, cx);
            let ix = t.index_of(id)?;
            t.set_selected_index(Some(ix), cx);
            Some(ix)
        });
        if let Some(ix) = ix { self.scroll_section_row(&state, ix, strategy, cx); }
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
