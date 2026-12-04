//! Settings › Projecten: folders holding repos, and workspaces of repos indexed together.

use super::*;
use crate::project::{Project, repos_in};
use crate::settings::Workspace;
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
    repos: BTreeSet<PathBuf>,
}

fn home_relative(p: &Path) -> String {
    match std::env::var_os("HOME").map(PathBuf::from) {
        Some(home) if p.starts_with(&home) => format!("~/{}", p.strip_prefix(&home).unwrap_or(p).display()),
        _ => p.display().to_string(),
    }
}

fn repo_name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()
}

impl KitApp {
    fn add_project_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: true, prompt: Some("Voeg toe".into()) });
        cx.spawn_in(window, async move |this, cx| {
            let Some(dirs) = picked.await.ok().and_then(|r| r.ok()).flatten() else { return };
            _ = this.update_in(cx, |this, window, cx| {
                this.update_settings(window, cx, |s| {
                    for d in dirs {
                        let d = d.canonicalize().unwrap_or(d);
                        if !s.project_folders.contains(&d) {
                            s.project_folders.push(d);
                        }
                    }
                })
            });
        })
        .detach();
    }

    fn edit_workspace(&mut self, editing: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let existing = editing.and_then(|i| self.settings.workspaces.get(i)).cloned().unwrap_or_default();
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("Naam, bv. Marcando").default_value(existing.name));
        self.workspace_draft = Some(Draft { editing, name, repos: existing.repos.into_iter().collect() });
        cx.notify();
    }

    fn save_workspace(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(draft) = self.workspace_draft.take() else { return };
        let name = draft.name.read(cx).value().trim().to_string();
        let ws = Workspace { name, repos: draft.repos.into_iter().collect() };
        self.update_settings(window, cx, |s| match draft.editing.filter(|&i| i < s.workspaces.len()) {
            Some(i) => s.workspaces[i] = ws,
            None => s.workspaces.push(ws),
        });
    }

    fn toggle_repos(&mut self, repos: Vec<PathBuf>, on: bool, cx: &mut Context<Self>) {
        if let Some(d) = self.workspace_draft.as_mut() {
            for r in repos {
                if on {
                    d.repos.insert(r);
                } else {
                    d.repos.remove(&r);
                }
            }
            cx.notify();
        }
    }

    pub(super) fn render_projects(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let folders = self.render_project_folders(cx);
        let workspaces = self.render_workspaces(cx);
        v_flex()
            .child(Self::page_header("Projecten", "Mappen met repos, en workspaces die repos samen indexeren", cx))
            .child(folders)
            .child(workspaces)
    }

    fn render_project_folders(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let mut list = v_flex().child(Self::section_note("Projectmappen", "Mappen waarin je repos staan, zoals ~/projects/work", cx));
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
                        .label("Open alles")
                        .tooltip("Alle repos in deze map als één workspace")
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
                        .tooltip("Verwijder uit de lijst (de map zelf blijft)")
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
                    .label("Map toevoegen…")
                    .on_click(cx.listener(|this, _, window, cx| this.add_project_folder(window, cx))),
            ),
        )
    }

    fn render_workspaces(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let mut list = v_flex().child(Self::section_note("Workspaces", "Repos die samen geïndexeerd worden: navigatie werkt over repos heen", cx));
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
            let controls = h_flex()
                .gap_1()
                .child(
                    Button::new(("ws-open", i)).outline().small().label("Open").disabled(project.is_none()).on_click(cx.listener(move |_, _, _, cx| {
                        if let Some(p) = project.clone() {
                            crate::open_project(p, cx);
                        }
                    })),
                )
                .child(Button::new(("ws-edit", i)).ghost().small().label("Bewerk").on_click(cx.listener(move |this, _, window, cx| this.edit_workspace(Some(i), window, cx))))
                .child(Button::new(("ws-remove", i)).ghost().small().icon(IconName::Close).tooltip("Verwijder workspace").on_click(cx.listener(move |this, _, window, cx| {
                    this.workspace_draft = None;
                    this.update_settings(window, cx, |s| _ = s.workspaces.remove(i));
                })));
            list = list.child(self.item_row(Lucide::FolderGit2, ws.name.clone(), detail, controls, cx));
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
                        .label("Nieuwe workspace")
                        .on_click(cx.listener(|this, _, window, cx| this.edit_workspace(None, window, cx))),
                ),
            )
        })
    }

    /// Name field, then each project folder's repos as checkboxes.
    fn render_draft(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(draft) = &self.workspace_draft else { return div().into_any_element() };
        let ui = cx.theme();
        let (border, muted) = (ui.border, ui.muted_foreground);
        let mut groups: Vec<(String, Vec<PathBuf>)> =
            self.settings.project_folders.iter().map(|f| (home_relative(f), repos_in(f))).filter(|(_, r)| !r.is_empty()).collect();
        // Chosen repos outside every project folder stay visible, so saving keeps them.
        let listed: BTreeSet<&PathBuf> = groups.iter().flat_map(|(_, r)| r).collect();
        let others: Vec<PathBuf> = draft.repos.iter().filter(|r| !listed.contains(r)).cloned().collect();
        if !others.is_empty() {
            groups.push(("Andere".into(), others));
        }

        let mut body = v_flex().gap_4().child(Input::new(&draft.name).small());
        if groups.is_empty() {
            body = body.child(div().text_sm().text_color(muted).child("Voeg eerst een projectmap toe; hier verschijnen dan de repos erin."));
        }
        for (g, (label, repos)) in groups.into_iter().enumerate() {
            let all_on = repos.iter().all(|r| draft.repos.contains(r));
            let toggle_all = repos.clone();
            let mut grid = h_flex().flex_wrap().gap_y_1();
            for (j, repo) in repos.into_iter().enumerate() {
                let checked = draft.repos.contains(&repo);
                let this = cx.entity().downgrade();
                grid = grid.child(
                    div().w(relative(1. / 3.)).pr_2().child(Checkbox::new(("repo", g * 10_000 + j)).label(repo_name(&repo)).checked(checked).on_click(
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
                            .child(Self::link_el(("group-all", g), if all_on { "Geen" } else { "Alles" }, cx).on_click(cx.listener(move |this, _, _, cx| {
                                this.toggle_repos(toggle_all.clone(), !all_on, cx)
                            }))),
                    )
                    .child(grid),
            );
        }
        let can_save = !draft.repos.is_empty() && !draft.name.read(cx).value().trim().is_empty();
        let count = draft.repos.len();
        body = body.child(
            h_flex()
                .gap_2()
                .justify_end()
                .child(div().flex_1().text_sm().text_color(muted).child(format!("{count} repo{} gekozen", if count == 1 { "" } else { "s" })))
                .child(Button::new("ws-cancel").ghost().small().label("Annuleer").on_click(cx.listener(|this, _, _, cx| {
                    this.workspace_draft = None;
                    cx.notify();
                })))
                .child(Button::new("ws-save").primary().small().label("Bewaar").disabled(!can_save).on_click(cx.listener(|this, _, window, cx| this.save_workspace(window, cx)))),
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
