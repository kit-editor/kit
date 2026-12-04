//! Version control, as IntelliJ's Commit window: pick a repository and one of its
//! worktrees; the sidebar lists what is not committed there ("Wijzigingen", staged or
//! not, and the unversioned files apart, collapsed), the file name coloured by status.
//! Each file opens as a diff tab against `HEAD`, split or unified. The view has its own
//! tabs; the code tabs stay as they were.

use super::*;
use crate::git::{self, Change, Changes, Status, Worktree};
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::Icon;
use gpui_kit::component::diff::{Diff, DiffChangeIndicator, DiffFile, DiffHoverHighlight, DiffMode, DiffSide, DiffState};
use gpui_kit::component::menu::DropdownMenu as _;

const MAX_DIFF_TABS: usize = 10;
/// Rows a group shows; more is not something to read file by file.
const MAX_LISTED: usize = 1000;

/// One repository and what is not committed in each of its worktrees.
pub struct RepoSummary {
    pub path: PathBuf,
    pub name: String,
    pub worktrees: Vec<(Worktree, Result<Changes, String>)>,
    pub error: Option<String>,
}

/// Changed (tracked) files: what the pickers count, as IntelliJ counts "Changes".
fn changed(c: &Result<Changes, String>) -> usize {
    c.as_ref().map_or(0, |c| c.files.len())
}

impl RepoSummary {
    fn count(&self) -> usize {
        self.worktrees.iter().map(|(_, c)| changed(c)).sum()
    }
}

pub struct DiffTab {
    pub worktree: Worktree,
    pub change: Change,
    state: Entity<DiffState>,
    patch: Option<String>,
    message: Option<SharedString>,
    _load: Task<()>,
}

impl DiffTab {
    fn abs_path(&self) -> PathBuf {
        self.worktree.path.join(&self.change.path)
    }

    fn same(&self, wt: &Path, path: &str) -> bool {
        self.worktree.path == wt && self.change.path == path
    }
}

pub struct GitView {
    repos: Vec<RepoSummary>,
    loading: bool,
    loaded: bool,
    repo: Option<PathBuf>,
    worktree: Option<PathBuf>,
    changes_open: bool,
    unversioned_open: bool,
    tabs: Vec<DiffTab>,
    active: Option<usize>,
    tab_scroll: ScrollHandle,
    _refresh: Option<Task<()>>,
    pub(super) _activation: Option<Subscription>,
}

impl Default for GitView {
    fn default() -> Self {
        Self {
            repos: Vec::new(),
            loading: false,
            loaded: false,
            repo: None,
            worktree: None,
            changes_open: true,
            // IntelliJ keeps "Unversioned Files" folded: build output and the like.
            unversioned_open: false,
            tabs: Vec::new(),
            active: None,
            tab_scroll: ScrollHandle::new(),
            _refresh: None,
            _activation: None,
        }
    }
}

impl KitApp {
    /// The repositories of this project: a workspace's members, else the repos in (or
    /// holding) the folder.
    fn git_repos(&self) -> Vec<PathBuf> {
        if !self.project.members.is_empty() {
            return self.project.members.clone();
        }
        let repos = crate::project::repos_in(&self.project.root);
        if !repos.is_empty() {
            return repos;
        }
        self.project.root.ancestors().find(|d| d.join(".git").exists()).map(|d| vec![d.to_path_buf()]).unwrap_or_default()
    }

    fn selected_repo(&self) -> Option<&RepoSummary> {
        let path = self.git.repo.as_ref()?;
        self.git.repos.iter().find(|r| &r.path == path)
    }

    fn selected(&self) -> Option<&(Worktree, Result<Changes, String>)> {
        let path = self.git.worktree.as_ref()?;
        self.selected_repo()?.worktrees.iter().find(|(w, _)| &w.path == path)
    }

    fn selected_worktree(&self) -> Option<&Worktree> {
        self.selected().map(|(w, _)| w)
    }

    /// Re-read every repository (worktrees and their changes), then the open diffs. Runs
    /// when the view opens, the window comes back, or on request.
    pub(super) fn git_refresh(&mut self, cx: &mut Context<Self>) {
        let repos = self.git_repos();
        self.git.loading = true;
        cx.notify();
        self.git._refresh = Some(cx.spawn(async move |this, cx| {
            let summaries = cx.background_spawn(async move { summarize(repos) }).await;
            _ = this.update(cx, |this, cx| {
                this.git.repos = summaries;
                this.git.loading = false;
                if !this.git.loaded {
                    this.git.loaded = true;
                    this.git_pick_initial();
                    // Development aid: KIT_PAGE=git also opens the first changed file.
                    if std::env::var("KIT_PAGE").as_deref() == Ok("git")
                        && let Some(first) = this.selected().and_then(|(_, c)| c.as_ref().ok()?.files.first().cloned())
                    {
                        this.add_diff(first, cx);
                    }
                }
                if this.selected_repo().is_none() {
                    this.git.repo = this.git.repos.first().map(|r| r.path.clone());
                }
                if this.selected_worktree().is_none() {
                    this.git.worktree = this.selected_repo().and_then(|r| r.worktrees.first()).map(|(w, _)| w.path.clone());
                }
                this.git_reload_tabs(cx);
                cx.notify();
            });
        }));
    }

    /// First time: the repo of the file being read, else the first with changes; in it,
    /// the main checkout if it has changes, else the first worktree that does.
    fn git_pick_initial(&mut self) {
        let file = self.active_tab().and_then(|t| self.index.as_ref().map(|i| i.abs_path(t.file)));
        let repos = &self.git.repos;
        let repo = file
            .as_ref()
            .and_then(|f| repos.iter().filter(|r| f.starts_with(&r.path)).max_by_key(|r| r.path.components().count()))
            .or_else(|| repos.iter().find(|r| r.count() > 0))
            .or(repos.first());
        let Some(repo) = repo else { return };
        let wt = repo
            .worktrees
            .first()
            .filter(|(_, c)| changed(c) > 0)
            .or_else(|| repo.worktrees.iter().find(|(_, c)| changed(c) > 0))
            .or(repo.worktrees.first());
        self.git.repo = Some(repo.path.clone());
        self.git.worktree = wt.map(|(w, _)| w.path.clone());
    }

    fn git_select_repo(&mut self, repo: PathBuf, cx: &mut Context<Self>) {
        self.git.repo = Some(repo);
        let wt = self.selected_repo().and_then(|r| r.worktrees.iter().find(|(_, c)| changed(c) > 0).or(r.worktrees.first()));
        self.git.worktree = wt.map(|(w, _)| w.path.clone());
        cx.notify();
    }

    fn git_select_worktree(&mut self, wt: PathBuf, cx: &mut Context<Self>) {
        self.git.worktree = Some(wt);
        cx.notify();
    }

    // ── diff tabs ──────────────────────────────────────────────────────────────

    pub(super) fn diff_mode(&self) -> DiffMode {
        if self.settings.diff_split { DiffMode::Split } else { DiffMode::Unified }
    }

    fn open_diff(&mut self, change: Change, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ix) = self.add_diff(change, cx) {
            self.activate_diff(ix, window, cx);
        }
    }

    /// The tab for `change` in the selected worktree, opened if needed, and made the
    /// active one.
    fn add_diff(&mut self, change: Change, cx: &mut Context<Self>) -> Option<usize> {
        let wt = self.selected_worktree().cloned()?;
        if let Some(ix) = self.git.tabs.iter().position(|t| t.same(&wt.path, &change.path)) {
            self.git.active = Some(ix);
            return Some(ix);
        }
        let mode = self.diff_mode();
        let state = cx.new(|cx| DiffState::new(Vec::new(), cx).with_mode(mode).with_context_lines(Some(3)));
        let at = self.git.active.map_or(self.git.tabs.len(), |a| a + 1);
        self.git.tabs.insert(at, DiffTab { worktree: wt, change, state, patch: None, message: None, _load: Task::ready(()) });
        let mut at = at;
        while self.git.tabs.len() > MAX_DIFF_TABS {
            // The tab furthest from the new one goes.
            let victim = if at > MAX_DIFF_TABS / 2 { 0 } else { self.git.tabs.len() - 1 };
            self.git.tabs.remove(victim);
            if victim < at {
                at -= 1;
            }
        }
        self.load_diff(at, cx);
        self.git.active = Some(at);
        cx.notify();
        Some(at)
    }

    fn load_diff(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(tab) = self.git.tabs.get_mut(ix) else { return };
        let (dir, change) = (tab.worktree.path.clone(), tab.change.clone());
        let state = tab.state.downgrade();
        let key = (dir.clone(), change.path.clone());
        tab._load = cx.spawn(async move |this, cx| {
            let patch = cx.background_spawn(async move { git::patch(&dir, &change) }).await;
            _ = this.update(cx, |this, cx| {
                let Some(tab) = this.git.tabs.iter_mut().find(|t| t.same(&key.0, &key.1)) else { return };
                match patch {
                    Ok(p) if tab.patch.as_ref() == Some(&p) => {}
                    Ok(p) => {
                        let language = super::highlighter_for(Path::new(&tab.change.path));
                        match DiffFile::parse(&p) {
                            Ok(files) => {
                                tab.message = if files.is_empty() {
                                    Some("Geen wijzigingen meer t.o.v. HEAD".into())
                                } else if files.iter().any(|f| f.is_binary()) {
                                    Some("Binair bestand".into())
                                } else if files.iter().all(|f| !f.has_changes()) {
                                    Some("Geen inhoudelijke wijziging (alleen rechten of witruimte)".into())
                                } else {
                                    None
                                };
                                let files: Vec<DiffFile> = files.into_iter().map(|f| f.with_language(language)).collect();
                                _ = state.update(cx, |s, cx| s.set_files(files, cx));
                            }
                            Err(e) => tab.message = Some(format!("Kan de diff niet lezen: {}", e.message()).into()),
                        }
                        tab.patch = Some(p);
                    }
                    Err(e) => tab.message = Some(e.into()),
                }
                cx.notify();
            });
        });
    }

    /// After a refresh: re-read every open diff (only a changed patch is re-installed,
    /// so scroll positions survive). A file that left the list keeps its tab.
    fn git_reload_tabs(&mut self, cx: &mut Context<Self>) {
        for ix in 0..self.git.tabs.len() {
            let tab = &self.git.tabs[ix];
            let fresh = self
                .git
                .repos
                .iter()
                .flat_map(|r| r.worktrees.iter())
                .find(|(w, _)| w.path == tab.worktree.path)
                .and_then(|(_, c)| c.as_ref().ok())
                .and_then(|c| c.files.iter().chain(&c.unversioned).find(|f| f.path == tab.change.path).cloned());
            if let Some(f) = fresh {
                self.git.tabs[ix].change = f;
            }
            self.load_diff(ix, cx);
        }
    }

    fn activate_diff(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.git.tabs.get(ix) else { return };
        self.git.active = Some(ix);
        self.git.tab_scroll.scroll_to_item(ix);
        let focus = tab.state.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
        cx.notify();
    }

    pub(super) fn close_diff_at(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if ix >= self.git.tabs.len() {
            return;
        }
        self.git.tabs.remove(ix);
        self.git.active = match self.git.active {
            _ if self.git.tabs.is_empty() => None,
            Some(a) if a > ix => Some(a - 1),
            Some(a) if a == ix => Some(ix.min(self.git.tabs.len() - 1)),
            other => other,
        };
        if let Some(a) = self.git.active {
            self.activate_diff(a, window, cx);
        }
        cx.notify();
    }

    pub(super) fn close_active_diff(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(a) = self.git.active {
            self.close_diff_at(a, window, cx);
        }
    }

    pub(super) fn cycle_diff(&mut self, step: isize, window: &mut Window, cx: &mut Context<Self>) {
        let n = self.git.tabs.len() as isize;
        if let Some(a) = self.git.active {
            self.activate_diff(((a as isize + step).rem_euclid(n)) as usize, window, cx);
        }
    }

    pub(super) fn set_diff_split(&mut self, split: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.update_settings(window, cx, |s| s.diff_split = split);
        let mode = self.diff_mode();
        for tab in &self.git.tabs {
            tab.state.update(cx, |s, cx| s.set_mode(mode, cx));
        }
        cx.notify();
    }

    /// Open the changed file in the code view (at `line`, one-based), when the index
    /// has it: worktrees outside the project are not indexed.
    fn open_in_code(&mut self, path: PathBuf, line: Option<u32>, window: &mut Window, cx: &mut Context<Self>) {
        self.version_control = false;
        self.open_request(crate::launch::Request { root: None, target: Some(path), line, col: None }, window, cx);
        cx.notify();
    }

    // ── rendering ──────────────────────────────────────────────────────────────

    pub(super) fn render_version_control(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let header = self.render_git_pickers(cx);
        let list = self.render_changes(cx);
        v_flex().size_full().child(header).child(list)
    }

    fn render_git_pickers(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let owner = cx.entity().downgrade();
        let repo = self.selected_repo();
        let repo_label = repo.map(|r| r.name.clone()).unwrap_or_else(|| if self.git.loading { "Laden…".into() } else { "Geen repository".into() });
        let repos: Vec<(PathBuf, String, usize)> = self.git.repos.iter().map(|r| (r.path.clone(), r.name.clone(), r.count())).collect();
        let selected_repo = self.git.repo.clone();
        let repo_menu = {
            let owner = owner.clone();
            picker_button("git-repo", Lucide::FolderGit2, repo_label, repo.map(|r| r.count()).filter(|n| *n > 0), cx)
                .tooltip("Repository (gewijzigde bestanden, alle worktrees samen)")
                .dropdown_menu(move |mut menu, _, _| {
                    for (path, name, count) in &repos {
                        let label = if *count > 0 { format!("{name}  ·  {count}") } else { name.clone() };
                        let (owner, path) = (owner.clone(), path.clone());
                        menu = menu.item(PopupMenuItem::new(label).checked(Some(&path) == selected_repo.as_ref()).on_click(move |_, _, cx| {
                            _ = owner.update(cx, |this, cx| this.git_select_repo(path.clone(), cx));
                        }));
                    }
                    menu
                })
        };

        let wt = self.selected_worktree();
        let wts: Vec<(PathBuf, String, usize)> = repo
            .map(|r| {
                r.worktrees
                    .iter()
                    .map(|(w, c)| {
                        let label = if w.main { format!("{}  (hoofdmap)", w.label()) } else { w.label() };
                        (w.path.clone(), label, changed(c))
                    })
                    .collect()
            })
            .unwrap_or_default();
        let wt_count = wt.and_then(|w| wts.iter().find(|(p, _, _)| *p == w.path)).map(|(_, _, n)| *n).filter(|n| *n > 0);
        let selected_wt = self.git.worktree.clone();
        let wt_menu = picker_button("git-worktree", Lucide::GitBranch, wt.map(|w| w.label()).unwrap_or_default(), wt_count, cx)
            .tooltip(wt.map(|w| format!("Worktree: {}", w.path.display())).unwrap_or_default())
            .dropdown_menu(move |mut menu, _, _| {
                for (path, label, count) in &wts {
                    let label = if *count > 0 { format!("{label}  ·  {count}") } else { label.clone() };
                    let (owner, path) = (owner.clone(), path.clone());
                    menu = menu.item(PopupMenuItem::new(label).checked(Some(&path) == selected_wt.as_ref()).on_click(move |_, _, cx| {
                        _ = owner.update(cx, |this, cx| this.git_select_worktree(path.clone(), cx));
                    }));
                }
                menu
            });
        v_flex().flex_none().px_2().pb_2().gap_1().child(repo_menu).when(wt.is_some(), |d| d.child(wt_menu))
    }

    fn render_changes(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let muted = cx.theme().muted_foreground;
        let message = |text: String| div().px_4().py_6().text_sm().text_color(muted).child(text);
        let list = v_flex().id("git-changes").flex_1().min_h_0().overflow_y_scroll().px_2().pb_2();
        let changes = match (self.selected(), self.selected_repo().and_then(|r| r.error.clone())) {
            (_, Some(e)) => return list.child(message(e)),
            (None, _) if self.git.repos.is_empty() && self.git.loaded => return list.child(message("Geen git-repositories in dit project.".into())),
            (None, _) => return list.child(message("Laden…".into())),
            (Some((_, Err(e))), _) => return list.child(message(e.clone())),
            (Some((_, Ok(c))), _) => c.clone(),
        };
        let refresh = Button::new("git-refresh")
            .xsmall()
            .ghost()
            .icon(Icon::new(Lucide::RefreshCw))
            .loading(self.git.loading)
            .tooltip("Vernieuwen")
            .on_click(cx.listener(|this, _, _, cx| this.git_refresh(cx)));
        let mut list = list.child(self.group_header("git-group-changes", "Wijzigingen", changes.files.len(), self.git.changes_open, Some(refresh), cx, |g| &mut g.changes_open));
        if self.git.changes_open {
            if changes.files.is_empty() {
                list = list.child(div().pl_7().py_1().text_sm().text_color(muted).child("Niets te committen"));
            }
            list = self.change_rows(list, "changed", changes.files, cx);
        }
        if !changes.unversioned.is_empty() {
            list = list.child(self.group_header(
                "git-group-unversioned",
                "Niet-geversioneerde bestanden",
                changes.unversioned.len(),
                self.git.unversioned_open,
                None,
                cx,
                |g| &mut g.unversioned_open,
            ));
            if self.git.unversioned_open {
                list = self.change_rows(list, "unversioned", changes.unversioned, cx);
            }
        }
        list
    }

    #[allow(clippy::too_many_arguments)]
    fn group_header(
        &self,
        id: &'static str,
        title: &'static str,
        count: usize,
        open: bool,
        trailing: Option<Button>,
        cx: &mut Context<Self>,
        flag: fn(&mut GitView) -> &mut bool,
    ) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let (muted, hover) = (theme.muted_foreground, theme.list_hover);
        h_flex()
            .id(id)
            .h(px(26.))
            .px_1()
            .gap_1()
            .rounded(px(6.))
            .text_sm()
            .font_weight(FontWeight::SEMIBOLD)
            .cursor_pointer()
            .hover(|s| s.bg(hover))
            .on_click(cx.listener(move |this, _, _, cx| {
                let f = flag(&mut this.git);
                *f = !*f;
                cx.notify();
            }))
            .child(Icon::new(if open { IconName::ChevronDown } else { IconName::ChevronRight }).small().text_color(muted))
            .child(title)
            .child(div().font_weight(FontWeight::NORMAL).text_xs().text_color(muted).child(format!("{count} {}", if count == 1 { "bestand" } else { "bestanden" })))
            .child(div().flex_1())
            .children(trailing)
    }

    fn change_rows(&self, mut list: Stateful<Div>, group: &'static str, files: Vec<Change>, cx: &mut Context<Self>) -> Stateful<Div> {
        let active = self.git.active.and_then(|a| self.git.tabs.get(a));
        let wt = self.git.worktree.clone();
        let total = files.len();
        for (i, change) in files.into_iter().take(MAX_LISTED).enumerate() {
            let selected = active.is_some_and(|t| Some(&t.worktree.path) == wt.as_ref() && t.change.path == change.path);
            list = list.child(self.change_row((group, i), change, selected, cx));
        }
        if total > MAX_LISTED {
            list = list.child(div().pl_7().py_2().text_xs().text_color(cx.theme().muted_foreground).child(format!("… en nog {} bestanden", total - MAX_LISTED)));
        }
        list
    }

    fn change_row(&self, id: (&'static str, usize), change: Change, selected: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (dir, name) = match change.path.trim_end_matches('/').rsplit_once('/') {
            Some((d, n)) => (Some(d.to_string()), n.to_string()),
            None => (None, change.path.trim_end_matches('/').to_string()),
        };
        let folder = change.path.ends_with('/');
        let icon = if folder { Icon::new(Lucide::Folder).small().text_color(cx.theme().muted_foreground).into_any_element() } else { icons::icon(icons::ext_icon(Path::new(&name)), cx) };
        let color = status_color(change.status, cx);
        let theme = cx.theme();
        let (muted, hover, active_bg) = (theme.muted_foreground, theme.list_hover, theme.list_active);
        let (added, removed) = (change.added, change.removed);
        let tip: SharedString = match &change.old_path {
            Some(old) => format!("{}: {old} → {}", change.status.describe(), change.path).into(),
            None => format!("{}: {}", change.status.describe(), change.path).into(),
        };
        let counts = h_flex()
            .flex_none()
            .gap_1()
            .text_xs()
            .children(added.filter(|n| *n > 0).map(|n| div().text_color(theme.success).child(format!("+{n}"))))
            .children(removed.filter(|n| *n > 0).map(|n| div().text_color(theme.danger).child(format!("−{n}"))));
        h_flex()
            .id(id)
            .h(px(26.))
            .pl_6()
            .pr_2()
            .gap_1p5()
            .rounded(px(6.))
            .text_sm()
            .cursor_pointer()
            .when(selected, |d| d.bg(active_bg))
            .when(!selected, |d| d.hover(|s| s.bg(hover)))
            .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx))
            .on_click(cx.listener(move |this, _, window, cx| this.open_diff(change.clone(), window, cx)))
            .child(icon)
            .child(div().flex_none().max_w(relative(0.7)).truncate().text_color(color).child(if folder { format!("{name}/") } else { name }))
            .child(div().flex_1().min_w_0().truncate().text_xs().text_color(muted).children(dir))
            .child(counts)
    }

    /// Diff tabs, styled like the code tabs; the name coloured by status, as IntelliJ
    /// colours its editor tabs.
    pub(super) fn render_diff_tabs(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.git.tabs.is_empty() {
            return None;
        }
        let names: Vec<String> = self.git.tabs.iter().map(|t| t.change.path.trim_end_matches('/').rsplit('/').next().unwrap_or_default().to_string()).collect();
        let mut bar = h_flex().id("diff-tabs").flex_1().min_w_0().h_full().gap_1().overflow_x_scroll().track_scroll(&self.git.tab_scroll);
        for (ix, tab) in self.git.tabs.iter().enumerate() {
            let active = self.git.active == Some(ix);
            let dup = names.iter().filter(|n| **n == names[ix]).count() > 1;
            let detail = if dup { tab.change.path.rsplit('/').nth(1).map(str::to_string) } else { None };
            let icon = icons::icon(icons::ext_icon(Path::new(&names[ix])), cx);
            let color = status_color(tab.change.status, cx);
            let tip: SharedString = format!("{}: {}\n{} — {}", tab.change.status.describe(), tab.change.path, tab.worktree.label(), tab.worktree.path.display()).into();
            let theme = cx.theme();
            let (muted, fg, active_bg, hover) = (theme.muted_foreground, theme.foreground, theme.secondary_active, theme.list_hover);
            let close = div()
                .id(("diff-tab-close", ix))
                .flex_none()
                .size(px(16.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(4.))
                .text_color(muted)
                .when(!active, |d| d.invisible().group_hover("diff-tab", |s| s.visible()))
                .hover(|s| s.bg(hover).text_color(fg))
                .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.close_diff_at(ix, window, cx);
                }))
                .child(Icon::new(Lucide::X).size(px(12.)));
            bar = bar.child(
                h_flex()
                    .id(("diff-tab", ix))
                    .group("diff-tab")
                    .flex_none()
                    .h(px(30.))
                    .pl_2p5()
                    .pr_1()
                    .gap_1p5()
                    .rounded(px(7.))
                    .when(active, |d| d.bg(active_bg))
                    .when(!active, |d| d.hover(|s| s.bg(hover)))
                    .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                    .text_sm()
                    .cursor_pointer()
                    .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx))
                    .on_click(cx.listener(move |this, _, window, cx| this.activate_diff(ix, window, cx)))
                    .on_mouse_down(MouseButton::Middle, cx.listener(move |this, _, window, cx| this.close_diff_at(ix, window, cx)))
                    .child(icon)
                    .child(div().max_w(px(220.)).truncate().text_color(color).when(!active, |d| d.opacity(0.85)).child(names[ix].clone()))
                    .children(detail.map(|p| div().text_xs().text_color(muted).child(p)))
                    .child(close),
            );
        }
        Some(bar.into_any_element())
    }

    /// Split / unified, in the toolbar.
    pub(super) fn render_diff_mode_toggle(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let split = self.settings.diff_split;
        h_flex()
            .flex_none()
            .gap_0p5()
            .child(
                Button::new("diff-unified")
                    .ghost()
                    .small()
                    .icon(Icon::new(Lucide::Rows2))
                    .selected(!split)
                    .tooltip("Unified")
                    .on_click(cx.listener(|this, _, window, cx| this.set_diff_split(false, window, cx))),
            )
            .child(
                Button::new("diff-split")
                    .ghost()
                    .small()
                    .icon(Icon::new(Lucide::Columns2))
                    .selected(split)
                    .tooltip("Split")
                    .on_click(cx.listener(|this, _, window, cx| this.set_diff_split(true, window, cx))),
            )
    }

    pub(super) fn render_diff_body(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let Some(tab) = self.git.active.and_then(|a| self.git.tabs.get(a)) else {
            return div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child("Kies links een gewijzigd bestand")
                .into_any_element();
        };
        let notice = tab.message.clone().map(|m| div().flex_none().px_4().py_2().text_sm().text_color(theme.muted_foreground).border_b_1().border_color(theme.border).child(m));
        let owner = cx.entity().downgrade();
        let path = tab.abs_path();
        let open_owner = owner.clone();
        let open_path = path.clone();
        let deleted = tab.change.status == Status::Deleted;
        let diff = Diff::new(&tab.state)
            .size_full()
            .font_family(theme.mono_font_family.clone())
            .text_size(theme.mono_font_size)
            .change_indicator(DiffChangeIndicator::Bars)
            .hover_highlight(DiffHoverHighlight::LineNumber)
            .header_suffix(move |_, _, _| {
                let (owner, path) = (open_owner.clone(), open_path.clone());
                Button::new("diff-open-code")
                    .ghost()
                    .xsmall()
                    .icon(Icon::new(Lucide::Code))
                    .label("Open in code")
                    .disabled(deleted)
                    .tooltip("Open dit bestand in de codeview (⌘-klik op een regel springt ernaartoe)")
                    .on_click(move |_, window, cx| {
                        _ = owner.update(cx, |this, cx| this.open_in_code(path.clone(), None, window, cx));
                    })
            })
            // ⌘-click a line: the file in the code view, at that line.
            .on_line_click(move |pos, e, window, cx| {
                if !e.modifiers().platform || pos.side() != DiffSide::Modified {
                    return;
                }
                let line = pos.line() as u32;
                _ = owner.update(cx, |this, cx| this.open_in_code(path.clone(), Some(line), window, cx));
            });
        v_flex().size_full().children(notice).child(div().flex_1().min_h_0().child(diff)).into_any_element()
    }
}

fn picker_button(id: &'static str, icon: Lucide, label: String, count: Option<usize>, cx: &App) -> Button {
    let muted = cx.theme().muted_foreground;
    Button::new(id)
        .small()
        .outline()
        .w_full()
        .justify_start()
        .icon(Icon::new(icon))
        .child(
            h_flex()
                .flex_1()
                .min_w_0()
                .gap_1()
                .child(div().flex_1().min_w_0().truncate().text_left().child(label))
                .children(count.map(|n| div().flex_none().text_xs().text_color(muted).child(n.to_string())))
                .child(Icon::new(Lucide::ChevronsUpDown).xsmall().text_color(muted)),
        )
}

/// IntelliJ's file status colours (Darcula / IntelliJ Light): blue changed, green new,
/// grey deleted, red-brown unversioned, red conflicted.
fn status_color(status: Status, cx: &App) -> Hsla {
    let dark = cx.theme().is_dark();
    let hex = match (status, dark) {
        (Status::Modified | Status::Renamed, true) => 0x6897BB,
        (Status::Modified | Status::Renamed, false) => 0x0032A0,
        (Status::Added, true) => 0x629755,
        (Status::Added, false) => 0x067D17,
        (Status::Deleted, true) => 0x8C8C8C,
        (Status::Deleted, false) => 0x6C707E,
        (Status::Untracked, true) => 0xD1675A,
        (Status::Untracked, false) => 0x993300,
        (Status::Conflicted, true) => 0xD5756C,
        (Status::Conflicted, false) => 0xD12424,
    };
    rgb(hex).into()
}

/// Every repo's worktrees and their changes, one thread per repo.
fn summarize(repos: Vec<PathBuf>) -> Vec<RepoSummary> {
    std::thread::scope(|s| {
        let jobs: Vec<_> = repos
            .into_iter()
            .map(|path| {
                s.spawn(move || {
                    let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                    match git::worktrees(&path) {
                        Ok(wts) => {
                            let worktrees = wts
                                .into_iter()
                                .map(|w| {
                                    let c = git::changes(&w);
                                    (w, c)
                                })
                                .collect();
                            RepoSummary { path, name, worktrees, error: None }
                        }
                        Err(e) => RepoSummary { path, name, worktrees: Vec::new(), error: Some(e) },
                    }
                })
            })
            .collect();
        jobs.into_iter().filter_map(|j| j.join().ok()).collect()
    })
}

#[cfg(test)]
mod tests {
    use gpui_kit::component::diff::DiffFile;

    #[test]
    fn untracked_and_renamed_patches_parse() {
        let untracked = "diff --git a/New.kt b/New.kt\nnew file mode 100644\nindex 0000000..1a2b3c4\n--- /dev/null\n+++ b/New.kt\n@@ -0,0 +1 @@\n+class N\n";
        let files = DiffFile::parse(untracked).unwrap();
        assert_eq!((files[0].path().as_ref(), files[0].additions()), ("New.kt", 1));
        let renamed = "diff --git a/old.kt b/new.kt\nsimilarity index 80%\nrename from old.kt\nrename to new.kt\nindex 1..2 100644\n--- a/old.kt\n+++ b/new.kt\n@@ -1,2 +1,2 @@\n class A\n-val x = 1\n+val x = 2\n";
        let files = DiffFile::parse(renamed).unwrap();
        assert_eq!((files[0].path().as_ref(), files[0].additions(), files[0].deletions()), ("new.kt", 1, 1));
    }
}
