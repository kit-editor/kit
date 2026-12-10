//! Settings › Projecten: folders holding repos, and workspaces of repos indexed together.

use super::*;
use crate::project::{Project, repos_in};
use crate::settings::{RepoGroup, Workspace};
use gpui_kit::component::menu::DropdownMenu;
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::Icon;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputState};
use std::collections::BTreeSet;

/// A workspace being created or edited.
pub(super) struct Draft {
    /// Position in `settings.workspaces`, or `None` for a new one.
    editing: Option<usize>,
    name: Entity<InputState>,
    pub(super) layout: Workspace,
    groups: Vec<GroupDraft>,
    original: Option<Workspace>,
    conflict: bool,
    _name_changes: Subscription,
}

struct GroupDraft {
    name: Entity<InputState>,
    original_name: Option<String>,
    key: String,
    _changes: Subscription,
}

impl GroupDraft {
    fn new(name: &str, existing: Option<&RepoGroup>, window: &mut Window, cx: &mut Context<KitApp>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(t("Group name")).default_value(name.to_owned()));
        let changes = cx.subscribe(&input, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) { cx.notify(); }
        });
        Self {
            name: input,
            original_name: existing.map(|g| g.name.clone()),
            key: name.to_owned(),
            _changes: changes,
        }
    }
}

fn home_relative(p: &Path) -> String {
    if cfg!(windows) {
        return p.display().to_string();
    }
    match dirs::home_dir() {
        Some(home) if p.starts_with(&home) => format!("~/{}", p.strip_prefix(&home).unwrap_or(p).display()),
        _ => p.display().to_string(),
    }
}

fn repo_name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()
}

impl KitApp {
    fn add_project_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: true, prompt: Some(t("Add").into()) });
        cx.spawn_in(window, async move |this, cx| {
            let result = picked.await.map_err(anyhow::Error::from).and_then(|r| r);
            _ = this.update_in(cx, |this, window, cx| {
                this.project_folder_error = None;
                let dirs = match result {
                    Ok(Some(dirs)) => dirs,
                    Ok(None) => return cx.notify(),
                    Err(error) => {
                        this.project_folder_error = Some(tf!("Could not choose a folder: {error}", error = error));
                        return cx.notify();
                    }
                };
                this.update_settings(window, cx, |s| {
                    for d in dirs {
                        let d = dunce::canonicalize(&d).unwrap_or(d);
                        if !s.project_folders.contains(&d) {
                            s.project_folders.push(d);
                        }
                    }
                })
            });
        })
        .detach();
    }

    pub(super) fn edit_workspace(&mut self, editing: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let original = editing.and_then(|i| self.settings.workspaces.get(i)).cloned();
        let mut existing = original.clone().unwrap_or_default();
        existing.prune_layout();
        let name = cx.new(|cx| InputState::new(window, cx).placeholder(t("Name, e.g. Marcando")).default_value(existing.name.clone()));
        let changes = cx.subscribe(&name, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) { cx.notify(); }
        });
        let groups = existing.groups.iter().map(|g| GroupDraft::new(&g.name, Some(g), window, cx)).collect();
        self.workspace_draft = Some(Draft { editing, conflict: false, original, name, layout: existing, groups, _name_changes: changes });
        cx.notify();
    }

    fn save_workspace(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(draft) = self.workspace_draft.take() else { return };
        let latest = Settings::load();
        let existing = draft.original.as_ref().and_then(|original| latest.workspaces.iter().position(|ws| ws.name == original.name && ws.repos == original.repos));
        if let Some(original) = &draft.original {
            let unchanged = existing.is_some_and(|i| {
                let saved = &latest.workspaces[i];
                original.root_order == saved.root_order && original.groups.iter().map(|g| (&g.name, &g.repos))
                    .eq(saved.groups.iter().map(|g| (&g.name, &g.repos)))
            });
            if !unchanged {
                self.workspace_draft = Some(Draft { conflict: true, ..draft });
                cx.notify();
                return;
            }
        }
        let mut ws = draft.layout;
        ws.name = draft.name.read(cx).value().trim().to_owned();
        if let Some(i) = existing { ws.ungrouped_sort = latest.workspaces[i].ungrouped_sort; }
        ws.open_on_startup = existing.is_some_and(|i| latest.workspaces[i].open_on_startup);
        ws.prune_layout();
        for row in &mut ws.root_order {
            if let WorkspaceRow::Group(key) = row && let Some(g) = draft.groups.iter().find(|g| &g.key == key) {
                *key = g.name.read(cx).value().trim().to_owned();
            }
        }
        for group in &mut ws.groups {
            let g = draft.groups.iter().find(|g| g.key == group.name).expect("group name input");
            group.name = g.name.read(cx).value().trim().to_owned();
            if let Some(saved) = existing.and_then(|i| latest.workspaces[i].groups.iter().find(|saved| Some(&saved.name) == g.original_name.as_ref())) {
                group.collapsed = saved.collapsed;
                group.sort = saved.sort;
            }
        }
        let was_active = draft.original.as_ref().and_then(Workspace::project).as_ref() == Some(&self.project);
        let next = ws.project();
        let mut settings = latest;
        match existing {
            Some(i) => settings.workspaces[i] = ws,
            None => settings.workspaces.push(ws),
        }
        settings.save();
        if was_active && let Some(project) = &next && self.project.same_files(project) && self.project.name != project.name {
            self.project = project.clone();
            window.set_window_title(&format!("Kit — {}", project.name));
            if let Some((p, _, _)) = cx.global_mut::<crate::Projects>().0.iter_mut().find(|(_, _, w)| w.window_id() == window.window_handle().window_id()) {
                *p = project.clone();
            }
            self.settings = settings.clone();
            self.rebuild_tree(cx);
        }
        self.replace_settings(settings.clone(), cx);
        // Settings can edit another workspace while its code window is already open.
        let others: Vec<_> = cx.global::<crate::Projects>().0.iter().filter(|(_, _, w)| w.window_id() != window.window_handle().window_id())
            .filter_map(|(_, app, _)| app.upgrade()).collect();
        for app in others {
            app.update(cx, |this, cx| this.replace_settings(settings.clone(), cx));
        }
        if was_active && let Some(next) = next && !self.project.same_files(&next) {
            crate::open_project(next, cx);
        }
    }

    fn render_group_editor(&self, draft: &Draft, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let mut panel = v_flex().gap_2().child(h_flex().justify_between().items_center()
            .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(t("Groups in the sidebar")))
            .child(Button::new("new-repo-group").ghost().small().icon(Icon::new(Lucide::Plus)).label(t("New group"))
                .on_click(cx.listener(|this, _, window, cx| {
                    let Some(d) = this.workspace_draft.as_mut() else { return };
                    let names: BTreeSet<_> = d.groups.iter().map(|g| g.name.read(cx).value().trim().to_owned()).collect();
                    let name = (1..).map(|n| tf!("Group {n}", n = n)).find(|name| !names.contains(name)).unwrap();
                    let mut group = GroupDraft::new(&name, None, window, cx);
                    while d.groups.iter().any(|g| g.key == group.key) { group.key.push('#'); }
                    d.layout.groups.push(RepoGroup { name: group.key.clone(), ..Default::default() });
                    d.groups.push(group);
                    cx.notify();
                }))));
        let owner = cx.entity().downgrade();
        let grip = || Icon::new(Lucide::GripVertical).small().text_color(cx.theme().muted_foreground);
        let mut rows = Vec::new();
        for row in draft.layout.ordered_roots() {
            rows.push((row.clone(), false));
            if let WorkspaceRow::Group(key) = row
                && let Some(group) = draft.layout.groups.iter().find(|g| g.name == key) {
                rows.extend(group.repos.iter().cloned().map(|p| (WorkspaceRow::Repo(p), true)));
            }
        }
        for (i, (row, nested)) in rows.into_iter().enumerate() {
            let el = h_flex().id(("order-row", i)).gap_2().items_center().min_h(px(26.)).when(nested, |el| el.pl_5());
            match &row {
                WorkspaceRow::Group(key) => {
                    let group = draft.groups.iter().find(|g| &g.key == key).expect("group input");
                    let drag = RowDrag::new(owner.clone(), Surface::Editor, row.clone(), group.name.read(cx).value());
                    let handle = drag.source(div().id(("group-grip", i)).cursor_grab().child(grip()));
                    let key = key.clone();
                    let el = el.child(handle).child(div().flex_1().child(Input::new(&group.name).small()))
                        .child(Button::new(("group-remove", i)).ghost().small().icon(IconName::Close).tooltip(t("Ungroup"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(d) = &mut this.workspace_draft {
                                    d.layout.groups.retain(|g| g.name != key);
                                    d.layout.root_order.retain(|r| r != &WorkspaceRow::Group(key.clone()));
                                    d.groups.retain(|g| g.key != key);
                                }
                                cx.notify();
                            })));
                    panel = panel.child(drag.target(el, false));
                }
                WorkspaceRow::Repo(repo) => {
                    let label = if draft.layout.repos.iter().filter(|r| r.file_name() == repo.file_name()).count() > 1 { home_relative(repo) } else { repo_name(repo) };
                    let drag = RowDrag::new(owner.clone(), Surface::Editor, row.clone(), label.clone().into());
                    let handle = drag.source(h_flex().id(("repo-grip", i)).gap_2().flex_1().cursor_grab().child(grip()).child(div().text_sm().truncate().child(label)));
                    let el = el.child(handle).when(!draft.groups.is_empty(), |el| {
                        el.child(self.repo_group_selector(draft, repo, i, cx))
                    });
                    let repo = repo.clone();
                    let el = el.child(Button::new(("repo-remove", i)).ghost().small().icon(IconName::Close)
                        .tooltip(t("Remove from workspace"))
                        .accessibility_label(t("Remove from workspace"))
                        .on_click(cx.listener(move |this, _, _, cx| this.toggle_repos(vec![repo.clone()], false, cx))));
                    panel = panel.child(drag.target(el, nested));
                }
            }
        }
        panel
    }

    fn repo_group_selector(&self, draft: &Draft, repo: &Path, i: usize, cx: &Context<Self>) -> impl IntoElement + use<> {
        let current = draft.layout.groups.iter().find(|g| g.repos.iter().any(|p| p == repo)).map(|g| &g.name);
        let mut choices = vec![(None, t("No group").to_owned())];
        choices.extend(draft.groups.iter().map(|g| (Some(g.key.clone()), g.name.read(cx).value().trim().to_owned())));
        let selected = choices.iter().position(|(key, _)| key.as_ref() == current).unwrap_or(0);
        let owner = cx.entity().downgrade();
        let repo = repo.to_owned();
        Button::new(("repo-group", i)).small().outline().label(choices[selected].1.clone()).icon(IconName::ChevronDown)
            .dropdown_menu(move |mut menu, _, _| {
                for (j, (key, label)) in choices.iter().enumerate() {
                    let (owner, key, repo) = (owner.clone(), key.clone(), repo.clone());
                    menu = menu.item(PopupMenuItem::new(label.clone()).checked(j == selected).on_click(move |_, _, cx| {
                        _ = owner.update(cx, |this, cx| {
                            if let Some(d) = &mut this.workspace_draft {
                                if let Some(key) = &key {
                                    d.layout.move_row(&WorkspaceRow::Repo(repo.clone()), &WorkspaceRow::Group(key.clone()), crate::workspace_order::Placement::Inside);
                                } else {
                                    d.layout.ungroup_repo(&repo);
                                }
                            }
                            cx.notify();
                        });
                    }));
                }
                menu
            })
    }

    fn toggle_repos(&mut self, repos: Vec<PathBuf>, on: bool, cx: &mut Context<Self>) {
        if let Some(d) = self.workspace_draft.as_mut() {
            for r in repos {
                d.layout.set_repo_selected(&r, on);
            }
            cx.notify();
        }
    }

    pub(super) fn render_projects(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let folders = self.render_project_folders(cx);
        let workspaces = self.render_workspaces(cx);
        v_flex()
            .child(Self::page_header(t("Projects"), t("Folders with repos, and workspaces that index repos together"), cx))
            .child(self.render_hidden_folders(cx))
            .child(folders)
            .child(workspaces)
    }

    pub(super) fn add_folder_rule(&mut self, rule: FolderRule, window: &mut Window, cx: &mut Context<Self>) {
        let project = self.project.clone();
        self.update_settings(window, cx, |s| s.add_folder_rule(&project, rule));
    }

    pub(super) fn add_folder_pattern(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pattern = self.folder_pattern_input.read(cx).value().trim().to_owned();
        if let Err(message) = crate::tree::folder_pattern(&pattern) {
            self.folder_pattern_error = Some(message);
            cx.notify();
            return;
        }
        self.add_folder_rule(FolderRule::Pattern(pattern), window, cx);
        self.folder_pattern_input.update(cx, |input, cx| input.set_value("", window, cx));
        self.folder_pattern_error = None;
    }

    fn render_hidden_folders(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let mut list = v_flex()
            .child(Self::section_note(t("Hidden folders"), t("Hide folders in the project tree. **/build hides every folder named build."), cx))
            .child(div().pb_2().text_sm().text_color(theme.muted_foreground).child(format!("Project: {}", self.project.name)));
        for (i, rule) in self.settings.folder_rules(&self.project).iter().cloned().enumerate() {
            let detail = match &rule { FolderRule::Folder(_) => t("Folder"), FolderRule::Pattern(_) => t("Pattern") };
            let title = rule.value().to_owned();
            let remove = Button::new(("hidden-remove", i)).ghost().small().icon(IconName::Close).tooltip(t("Remove rule"))
                .on_click(cx.listener(move |this, _, window, cx| {
                    let project = this.project.clone();
                    this.update_settings(window, cx, |s| s.remove_folder_rule(&project, &rule));
                }));
            list = list.child(self.item_row(Lucide::Folder, title, detail.into(), remove, cx));
        }
        list.child(h_flex().gap_2().items_center()
            .child(div().flex_1().min_w_0().child(Input::new(&self.folder_pattern_input).small()))
            .child(Button::new("hidden-add").small().outline().label(t("Add pattern"))
                .disabled(self.folder_pattern_input.read(cx).value().trim().is_empty())
                .on_click(cx.listener(|this, _, window, cx| this.add_folder_pattern(window, cx)))))
            .when_some(self.folder_pattern_error, |d, error| d.child(div().pt_1().text_sm().text_color(theme.danger).child(error)))
    }

    fn render_project_folders(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let mut list = v_flex().child(Self::section_note(t("Project folders"), t("Pick a repository or a folder of repositories"), cx));
        for (i, folder) in self.settings.project_folders.clone().into_iter().enumerate() {
            let repos = repos_in(&folder);
            let detail = format!("{} · {} repo{}", home_relative(&folder), repos.len(), if repos.len() == 1 { "" } else { "s" });
            let name = repo_name(&folder);
            let controls = h_flex()
                .gap_1()
                .child(
                    Button::new(("folder-open", i))
                        .ghost()
                        .small()
                        .label(t("Open all"))
                        .tooltip(t("All repos in this folder as one workspace"))
                        .disabled(repos.is_empty())
                        .on_click(cx.listener(move |_, _, _, cx| {
                            if let Some(p) = Project::workspace(&name, &repos) {
                                crate::open_project(p, cx);
                            }
                        })),
                )
                .child(
                    Button::new(("folder-remove", i))
                        .ghost()
                        .small()
                        .icon(IconName::Close)
                        .tooltip(t("Remove from the list (the folder itself stays)"))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.update_settings(window, cx, |s| _ = s.project_folders.remove(i));
                        })),
                );
            list = list.child(self.item_row(Lucide::Folder, repo_name(&folder), detail, controls, cx));
        }
        list.child(
            h_flex().py_3().border_t_1().border_color(cx.theme().border).child(
                Button::new("folder-add")
                    .outline()
                    .small()
                    .icon(Icon::new(Lucide::FolderPlus))
                    .label(t("Add folder…"))
                    .on_click(cx.listener(|this, _, window, cx| this.add_project_folder(window, cx))),
            ),
        ).when_some(self.project_folder_error.clone(), |d, error| {
            d.child(div().text_sm().text_color(cx.theme().danger).child(error))
        })
    }

    fn render_workspaces(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let mut list = v_flex().child(Self::section_note("Workspaces", t("Repos indexed together: navigation works across repos"), cx));
        let editing = self.workspace_draft.as_ref().map(|d| d.editing);
        for (i, ws) in self.settings.workspaces.clone().into_iter().enumerate() {
            if editing == Some(Some(i)) {
                list = list.child(self.render_draft(cx));
                continue;
            }
            let mut names: Vec<String> = ws.repos.iter().map(|r| repo_name(r)).collect();
            let more = names.len().saturating_sub(4);
            names.truncate(4);
            let detail = if more > 0 { format!("{} +{more}", names.join(", ")) } else { names.join(", ") };
            let project = ws.project();
            let title = ws.name.clone();
            let startup = Checkbox::new(("ws-startup", i))
                .label(t("Open on startup"))
                .checked(ws.open_on_startup)
                .on_click(cx.listener(move |this, on: &bool, window, cx| {
                    this.update_settings(window, cx, |s| s.set_workspace_startup(i, &ws, *on));
                }));
            let controls = h_flex()
                .gap_1()
                .child(startup)
                .child(
                    Button::new(("ws-open", i)).outline().small().label("Open").disabled(project.is_none()).on_click(cx.listener(move |_, _, _, cx| {
                        if let Some(p) = project.clone() {
                            crate::open_project(p, cx);
                        }
                    })),
                )
                .child(Button::new(("ws-edit", i)).ghost().small().label(t("Edit")).on_click(cx.listener(move |this, _, window, cx| this.edit_workspace(Some(i), window, cx))))
                .child(Button::new(("ws-remove", i)).ghost().small().icon(IconName::Close).tooltip(t("Remove workspace")).on_click(cx.listener(move |this, _, window, cx| {
                    this.workspace_draft = None;
                    this.update_settings(window, cx, |s| _ = s.workspaces.remove(i));
                })));
            list = list.child(self.item_row(Lucide::FolderGit2, title, detail, controls, cx));
        }
        if editing == Some(None) {
            list = list.child(self.render_draft(cx));
        }
        list.when(editing.is_none(), |d| {
            d.child(
                h_flex().py_3().border_t_1().border_color(cx.theme().border).child(
                    Button::new("ws-new")
                        .outline()
                        .small()
                        .icon(Icon::new(Lucide::Plus))
                        .label(t("New workspace"))
                        .on_click(cx.listener(|this, _, window, cx| this.edit_workspace(None, window, cx))),
                ),
            )
        })
    }

    /// Name field, then each project folder's repos as checkboxes.
    fn render_draft(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(draft) = &self.workspace_draft else { return div().into_any_element() };
        let ui = cx.theme();
        let (border, muted, danger) = (ui.border, ui.muted_foreground, ui.danger);
        let mut groups: Vec<(String, Vec<PathBuf>)> =
            self.settings.project_folders.iter().map(|f| (home_relative(f), repos_in(f))).filter(|(_, r)| !r.is_empty()).collect();
        // Chosen repos outside every project folder stay visible, so saving keeps them.
        let listed: BTreeSet<&PathBuf> = groups.iter().flat_map(|(_, r)| r).collect();
        let others: Vec<PathBuf> = draft.layout.repos.iter().filter(|r| !listed.contains(r)).cloned().collect();
        let other_group_index = groups.len();
        if !others.is_empty() {
            groups.push((t("Other folders").into(), others));
        }

        let mut body = v_flex().gap_4().child(Input::new(&draft.name).small()).child(self.render_group_editor(draft, cx));
        if groups.is_empty() {
            body = body.child(div().text_sm().text_color(muted).child(t("Add a project folder first; its repos then show up here.")));
        }
        for (g, (label, repos)) in groups.into_iter().enumerate() {
            let all_on = repos.iter().all(|r| draft.layout.repos.contains(r));
            let toggle_all = repos.clone();
            let mut grid = h_flex().flex_wrap().gap_y_1();
            for (j, repo) in repos.into_iter().enumerate() {
                let checked = draft.layout.repos.contains(&repo);
                let other = g == other_group_index;
                let label = if other { home_relative(&repo) } else { repo_name(&repo) };
                let this = cx.entity().downgrade();
                grid = grid.child(
                    div().w(relative(if other { 1. } else { 1. / 3. })).pr_2().child(Checkbox::new(("repo", g * 10_000 + j)).label(label).checked(checked).on_click(
                        move |on, _, cx| {
                            let repo = repo.clone();
                            _ = this.update(cx, |this, cx| this.toggle_repos(vec![repo], *on, cx));
                        },
                    )),
                );
            }
            body = body.child(
                v_flex()
                    .gap_2()
                    .child(
                        h_flex()
                            .gap_3()
                            .child(div().text_sm().text_color(muted).child(label))
                            .child(Self::link_el(("group-all", g), if all_on { t("None") } else { t("All") }, cx).on_click(cx.listener(move |this, _, _, cx| {
                                this.toggle_repos(toggle_all.clone(), !all_on, cx)
                            }))),
                    )
                    .child(grid),
            );
        }
        let mut names = BTreeSet::new();
        let valid_names = draft.groups.iter().all(|g| {
            let name = g.name.read(cx).value().trim().to_owned();
            !name.is_empty() && names.insert(name)
        });
        if !valid_names {
            body = body.child(div().text_sm().text_color(danger).child(t("Give each group its own name.")));
        }
        if draft.conflict {
            body = body.child(div().text_sm().text_color(danger).child(t("The workspace was changed elsewhere. Cancel and open the editor again.")));
        }
        let can_save = !draft.conflict && valid_names && !draft.layout.repos.is_empty() && !draft.name.read(cx).value().trim().is_empty();
        let count = draft.layout.repos.len();
        body = body.child(
            h_flex()
                .gap_2()
                .justify_end()
                .child(div().flex_1().text_sm().text_color(muted).child(if count == 1 { tf!("{count} repo chosen", count = count) } else { tf!("{count} repos chosen", count = count) }))
                .child(Button::new("ws-cancel").ghost().small().label(t("Cancel")).on_click(cx.listener(|this, _, _, cx| {
                    this.workspace_draft = None;
                    cx.notify();
                })))
                .child(Button::new("ws-save").primary().small().label(t("Save")).disabled(!can_save).on_click(cx.listener(|this, _, window, cx| this.save_workspace(window, cx)))),
        );
        v_flex().py_4().border_t_1().border_color(border).child(body).into_any_element()
    }

    fn item_row(&self, icon: Lucide, title: String, detail: String, controls: impl IntoElement, cx: &App) -> impl IntoElement {
        let ui = cx.theme();
        h_flex()
            .py_2p5()
            .gap_3()
            .items_center()
            .border_t_1()
            .border_color(ui.border)
            .child(Icon::new(icon).small().text_color(ui.muted_foreground))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(title))
                    .child(div().text_sm().truncate().text_color(ui.muted_foreground).child(detail)),
            )
            .child(controls)
    }

    fn section_note(title: &'static str, note: &'static str, cx: &App) -> impl IntoElement {
        v_flex()
            .pt_6()
            .pb_3()
            .gap_0p5()
            .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(title))
            .child(div().text_sm().text_color(cx.theme().muted_foreground).child(note))
    }

    fn link_el(id: impl Into<ElementId>, label: &'static str, cx: &App) -> Stateful<Div> {
        let ui = cx.theme();
        let fg = ui.foreground;
        div().id(id.into()).text_sm().text_color(ui.muted_foreground).cursor_pointer().hover(move |s| s.text_color(fg)).child(label)
    }
}
