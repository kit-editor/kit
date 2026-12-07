//! Version control, as IntelliJ's Commit window: pick a repository and one of its
//! worktrees; the sidebar lists what is not committed there, staged or not, the file
//! name coloured by status (unversioned files red). Compared with a branch instead, it
//! lists everything the worktree's branch changes since it left that one, as a pull
//! request does. The user's groups (Settings › Version control) split the list; test
//! code is hidden unless asked for.
//! Each file opens as a diff tab, split or unified. The view has its own tabs; the code
//! tabs stay as they were.

use super::*;
use crate::change_groups::{Class, Classifier};
use crate::git::{self, Against, Base, Change, Changes, Status, Worktree};
use std::collections::HashSet;
use std::sync::Arc;
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::Icon;
use gpui_kit::component::diff::{Diff, DiffChangeIndicator, DiffFile, DiffHoverHighlight, DiffLinePosition, DiffMode, DiffSide, DiffState};
use gpui_kit::component::menu::DropdownMenu as _;

const MAX_DIFF_TABS: usize = 10;
/// Rows a group shows; more is not something to read file by file.
const MAX_LISTED: usize = 1000;

/// One repository and what is not committed in each of its worktrees.
pub struct RepoSummary {
    pub path: PathBuf,
    pub name: String,
    pub worktrees: Vec<(Worktree, Result<Changes, String>)>,
    /// By worktree and path: test code or which group.
    pub classes: HashMap<(PathBuf, String), Class>,
    /// Local branches, then remote ones, most recent first.
    pub branches: Vec<String>,
    pub default_branch: Option<String>,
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
    pub(super) against: Against,
    pub(super) state: Entity<DiffState>,
    pub(super) patch: Option<String>,
    /// The index its files resolve in: the workspace's, or the worktree's own.
    pub(super) ix: super::IndexId,
    /// A new-side line to show once the patch is in.
    pub(super) scroll_to: Option<usize>,
    /// Each side parsed for navigation, on first use: `[new, old]`.
    pub(super) sources: [Option<Option<Rc<super::diff_nav::DiffSource>>>; 2],
    message: Option<SharedString>,
    _load: Task<()>,
}

impl DiffTab {
    pub(super) fn abs_path(&self) -> PathBuf {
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
    /// What every worktree is compared with.
    base: Base,
    show_tests: bool,
    /// Group sections folded away, by name.
    collapsed: HashSet<String>,
    pub(super) tabs: Vec<DiffTab>,
    pub(super) active: Option<usize>,
    /// The review note being written in a diff.
    pub(super) note: Option<super::diff_notes::DiffNote>,
    pub(super) pointer: super::diff_notes::DiffPointer,
    /// The symbol under the pointer while ⌘ is down, underlined as a link.
    pub(super) link: Option<super::diff_nav::DiffLink>,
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
            base: Base::Head,
            show_tests: false,
            collapsed: HashSet::new(),
            tabs: Vec::new(),
            active: None,
            note: None,
            pointer: Default::default(),
            link: None,
            tab_scroll: ScrollHandle::new(),
            _refresh: None,
            _activation: None,
        }
    }
}

impl GitView {
    /// The change to `file` (absolute) in worktree `wt`, when it has one.
    pub(super) fn change_at(&self, wt: &Path, file: &Path) -> Option<(Worktree, Change)> {
        let rel = file.strip_prefix(wt).ok()?.to_str()?;
        self.repos.iter().flat_map(|r| &r.worktrees).filter(|(w, _)| w.path == wt).find_map(|(w, changes)| {
            let changes = changes.as_ref().ok()?;
            let change = changes.files.iter().chain(&changes.unversioned).find(|c| c.path == rel)?;
            Some((w.clone(), change.clone()))
        })
    }

    pub(super) fn loaded(&self) -> bool {
        self.loaded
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

    /// What the files of worktree `wt` are compared with, as last read.
    fn against_in(&self, wt: &Path) -> Against {
        let changes = self.git.repos.iter().flat_map(|r| &r.worktrees).find(|(w, _)| w.path == wt).and_then(|(_, c)| c.as_ref().ok());
        changes.map(|c| c.against.clone()).unwrap_or_default()
    }

    /// Re-read every repository (worktrees and their changes), then the open diffs. Runs
    /// when the view opens, the window comes back, or on request.
    pub(super) fn git_refresh(&mut self, cx: &mut Context<Self>) {
        let repos = self.git_repos();
        let classifier = Arc::new(Classifier::new(&self.settings.git));
        let base = self.git.base.clone();
        self.git.loading = true;
        cx.notify();
        self.git._refresh = Some(cx.spawn(async move |this, cx| {
            let summaries = cx.background_spawn(async move { summarize(repos, &classifier, &base) }).await;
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
        let file = self.current().and_then(|f| self.file_path(f));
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

    fn git_select_base(&mut self, base: Base, cx: &mut Context<Self>) {
        if self.git.base != base {
            self.git.base = base;
            self.git_refresh(cx);
        }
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
        Some(self.add_diff_in(wt, change, cx))
    }

    /// The tab for `change` in `wt`, opened if needed, and made the active one.
    pub(super) fn add_diff_in(&mut self, wt: Worktree, change: Change, cx: &mut Context<Self>) -> usize {
        if let Some(ix) = self.git.tabs.iter().position(|t| t.same(&wt.path, &change.path)) {
            self.git.active = Some(ix);
            return ix;
        }
        let ix = self.index_for_worktree(&wt, cx);
        let against = self.against_in(&wt.path);
        let mode = self.diff_mode();
        let state = cx.new(|cx| DiffState::new(Vec::new(), cx).with_mode(mode).with_context_lines(Some(3)));
        let at = self.git.active.map_or(self.git.tabs.len(), |a| a + 1);
        self.git.tabs.insert(at, DiffTab { worktree: wt, change, against, state, patch: None, ix, scroll_to: None, sources: Default::default(), message: None, _load: Task::ready(()) });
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
        at
    }

    fn load_diff(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(tab) = self.git.tabs.get_mut(ix) else { return };
        let (dir, change, against) = (tab.worktree.path.clone(), tab.change.clone(), tab.against.clone());
        let state = tab.state.downgrade();
        let key = (dir.clone(), change.path.clone());
        tab._load = cx.spawn(async move |this, cx| {
            let patch = cx.background_spawn(async move { git::patch(&dir, &change, &against) }).await;
            _ = this.update(cx, |this, cx| {
                let Some(tab) = this.git.tabs.iter_mut().find(|t| t.same(&key.0, &key.1)) else { return };
                match patch {
                    Ok(p) if tab.patch.as_ref() == Some(&p) => {}
                    Ok(p) => {
                        let language = super::highlighter_for(Path::new(&tab.change.path));
                        match DiffFile::parse(&p) {
                            Ok(files) => {
                                tab.message = if files.is_empty() {
                                    Some(match &tab.against.branch {
                                        Some(b) => tf!("No changes since {branch} anymore", branch = b).into(),
                                        None => t("No changes against HEAD anymore").into(),
                                    })
                                } else if files.iter().any(|f| f.is_binary()) {
                                    Some(t("Binary file").into())
                                } else if files.iter().all(|f| !f.has_changes()) {
                                    Some(t("No change in content (only permissions or whitespace)").into())
                                } else {
                                    None
                                };
                                let files: Vec<DiffFile> = files.into_iter().map(|f| f.with_language(language)).collect();
                                let scroll_to = tab.scroll_to.take();
                                _ = state.update(cx, |s, cx| {
                                    s.set_files(files, cx);
                                    let file = s.files().first().map(|f| f.path().clone());
                                    if let (Some(line), Some(file)) = (scroll_to, file) {
                                        s.scroll_to_line(DiffLinePosition::new(file, DiffSide::Modified, line), cx);
                                    }
                                });
                            }
                            Err(e) => tab.message = Some(tf!("Cannot read the diff: {e}", e = e.message()).into()),
                        }
                        tab.patch = Some(p);
                        tab.sources = Default::default();
                    }
                    Err(e) => tab.message = Some(e.into()),
                }
                cx.notify();
            });
        });
    }

    /// After a refresh: re-read every open diff (only a changed patch is re-installed,
    /// so scroll positions survive), compared with what the list now is. A file that
    /// left the list keeps its tab.
    fn git_reload_tabs(&mut self, cx: &mut Context<Self>) {
        for ix in 0..self.git.tabs.len() {
            let tab = &self.git.tabs[ix];
            let changes = self.git.repos.iter().flat_map(|r| r.worktrees.iter()).find(|(w, _)| w.path == tab.worktree.path).and_then(|(_, c)| c.as_ref().ok());
            let fresh = changes.and_then(|c| Some((c.files.iter().chain(&c.unversioned).find(|f| f.path == tab.change.path)?.clone(), c.against.clone())));
            if let Some((change, against)) = fresh {
                (self.git.tabs[ix].change, self.git.tabs[ix].against) = (change, against);
            }
            self.load_diff(ix, cx);
        }
    }

    pub(super) fn activate_diff(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.git.tabs.get(ix) else { return };
        self.git.active = Some(ix);
        self.git.tab_scroll.scroll_to_item(ix);
        let focus = tab.state.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
        cx.notify();
    }

    pub(super) fn close_diff_at(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.close_diff_tabs(|i| i == ix, window, cx);
    }

    /// Close every diff tab `close` picks; if the active one goes, its neighbour takes over.
    pub(super) fn close_diff_tabs(&mut self, close: impl Fn(usize) -> bool, window: &mut Window, cx: &mut Context<Self>) {
        let was = self.git.active;
        let active = was.and_then(|a| self.git.tabs.get(a)).map(|t| (t.worktree.path.clone(), t.change.path.clone()));
        let mut i = 0;
        self.git.tabs.retain(|_| {
            i += 1;
            !close(i - 1)
        });
        self.git.active = match active.and_then(|(wt, path)| self.git.tabs.iter().position(|t| t.same(&wt, &path))) {
            Some(a) => Some(a),
            None if self.git.tabs.is_empty() => None,
            None => {
                // The first tab left at or after where the active one was.
                let gone_before = was.map_or(0, |a| (0..a).filter(|i| close(*i)).count());
                Some(was.map_or(0, |a| a - gone_before).min(self.git.tabs.len() - 1))
            }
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
        let repo_label = repo.map(|r| r.name.clone()).unwrap_or_else(|| if self.git.loading { t("Loading…").into() } else { t("No repository").into() });
        let repos: Vec<(PathBuf, String, usize)> = self.git.repos.iter().map(|r| (r.path.clone(), r.name.clone(), r.count())).collect();
        let selected_repo = self.git.repo.clone();
        let repo_menu = {
            let owner = owner.clone();
            picker_button("git-repo", Lucide::FolderGit2, repo_label, repo.map(|r| r.count()).filter(|n| *n > 0), cx)
                .tooltip(t("Repository (changed files, all worktrees together)"))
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
                        let label = if w.main { tf!("{label}  (main folder)", label = w.label()) } else { w.label() };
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
        let base_menu = wt.is_some().then(|| self.render_base_picker(cx));
        v_flex().flex_none().px_2().pb_2().gap_1().child(repo_menu).when(wt.is_some(), |d| d.child(wt_menu)).children(base_menu)
    }

    /// What the worktree is compared with: its last commit, or a branch it left.
    fn render_base_picker(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let owner = cx.entity().downgrade();
        let repo = self.selected_repo();
        let default = repo.and_then(|r| r.default_branch.clone());
        let branches = repo.map(|r| r.branches.clone()).unwrap_or_default();
        let since = |b: &str| tf!("Since {branch}", branch = b);
        let label = match &self.git.base {
            Base::Head => t("Uncommitted changes").to_string(),
            Base::Default => since(default.as_deref().unwrap_or(t("the default branch"))),
            Base::Branch(b) => since(b),
        };
        let current = self.git.base.clone();
        picker_button("git-base", Lucide::GitCompare, label, None, cx)
            .tooltip(t("Compare with: what is not committed, or everything this branch changed since it left another one, as in a pull request"))
            .dropdown_menu(move |menu, _, _| {
                let pick = |label: String, base: Base| {
                    let owner = owner.clone();
                    let checked = base == current;
                    PopupMenuItem::new(label).checked(checked).on_click(move |_, _, cx| {
                        _ = owner.update(cx, |this, cx| this.git_select_base(base.clone(), cx));
                    })
                };
                let mut menu = menu.scrollable(true).max_h(px(420.)).item(pick(t("Uncommitted changes").into(), Base::Head));
                if let Some(d) = &default {
                    menu = menu.item(pick(tf!("Since {branch} (default branch)", branch = d), Base::Default));
                }
                if !branches.is_empty() {
                    menu = menu.separator().label(t("Since branch"));
                }
                for b in &branches {
                    menu = menu.item(pick(b.clone(), Base::Branch(b.clone())));
                }
                menu
            })
    }

    /// A toolbar (counts, test code, refresh), the groups, then (pinned below them) how
    /// many test files the list leaves out.
    fn render_changes(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let muted = cx.theme().muted_foreground;
        let message = |text: String| div().px_4().py_6().text_sm().text_color(muted).child(text);
        let mut list = v_flex().id("git-changes").flex_1().min_h_0().overflow_y_scroll().px_2().pb_2();
        let pane = v_flex().flex_1().min_h_0();
        let changes = match (self.selected(), self.selected_repo().and_then(|r| r.error.clone())) {
            (_, Some(e)) => return pane.child(self.changes_toolbar(None, cx)).child(list.child(message(e))),
            (None, _) if self.git.repos.is_empty() && self.git.loaded => return pane.child(list.child(message(t("No git repositories in this project.").into()))),
            (None, _) => return pane.child(list.child(message(t("Loading…").into()))),
            (Some((_, Err(e))), _) => return pane.child(self.changes_toolbar(None, cx)).child(list.child(message(e.clone()))),
            (Some((_, Ok(c))), _) => c.clone(),
        };
        let against = changes.against.clone();
        let groups = &self.settings.git.groups;
        let sorted = self.sort_changes(changes);
        let toolbar = self.changes_toolbar(Some(&sorted), cx);
        if sorted.production() == 0 {
            let empty = match &against.branch {
                Some(b) => tf!("No changes since {branch}", branch = b),
                None => t("Nothing to commit").to_string(),
            };
            list = list.child(div().px_2().py_1().text_sm().text_color(muted).child(empty));
        }
        if groups.is_empty() {
            list = self.change_rows(list, sorted.groups.into_iter().flatten().collect(), false, cx);
        } else {
            for (i, files) in sorted.groups.into_iter().enumerate() {
                let name = groups.get(i).map_or(t("Other"), |g| g.name.as_str());
                list = self.change_section(list, i, name, files, cx);
            }
        }
        if self.git.show_tests && !sorted.tests.is_empty() {
            list = self.change_section(list, usize::MAX, "Tests", sorted.tests.clone(), cx);
        }
        let hidden = (!self.git.show_tests && !sorted.tests.is_empty()).then(|| {
            let n = sorted.tests.len();
            let theme = cx.theme();
            h_flex()
                .id("git-tests-hidden")
                .flex_none()
                .px_4()
                .py_2()
                .gap_1()
                .border_t_1()
                .border_color(theme.border)
                .text_xs()
                .text_color(muted)
                .child(Icon::new(Lucide::FlaskConical).xsmall())
                .child(if n == 1 { tf!("{n} test file hidden", n = n) } else { tf!("{n} test files hidden", n = n) })
                .child("·")
                .child(div().text_color(theme.link).hover(|s| s.underline()).child(t("show")))
                .cursor_pointer()
                .on_click(cx.listener(|this, _, _, cx| {
                    this.git.show_tests = true;
                    cx.notify();
                }))
        });
        pane.child(toolbar).child(list).children(hidden)
    }

    /// How many files, the test-code toggle and refresh, above the groups.
    fn changes_toolbar(&self, sorted: Option<&Sorted>, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let muted = cx.theme().muted_foreground;
        let count = sorted.map(|s| {
            let n = s.production();
            if n == 1 { tf!("{n} file", n = n) } else { tf!("{n} files", n = n) }
        });
        let refresh = Button::new("git-refresh")
            .xsmall()
            .ghost()
            .icon(Icon::new(Lucide::RefreshCw))
            .loading(self.git.loading)
            .tooltip(t("Refresh"))
            .on_click(cx.listener(|this, _, _, cx| this.git_refresh(cx)));
        h_flex()
            .flex_none()
            .h(px(28.))
            .px_3()
            .gap_1()
            .text_xs()
            .text_color(muted)
            .children(count)
            .child(div().flex_1())
            .children(sorted.map(|s| self.tests_toggle(s.tests.len(), cx)))
            .child(refresh)
    }

    /// The worktree's changes, tracked and unversioned together by path, split into
    /// test code and the groups (the last one "Other").
    fn sort_changes(&self, changes: Changes) -> Sorted {
        let wt = self.git.worktree.clone().unwrap_or_default();
        let classes = self.selected_repo().map(|r| &r.classes);
        let mut all: Vec<Change> = changes.files.into_iter().chain(changes.unversioned).collect();
        all.sort_by(|a, b| a.path.cmp(&b.path));
        let n = self.settings.git.groups.len();
        let mut sorted = Sorted { groups: vec![Vec::new(); n + 1], tests: Vec::new() };
        for change in all {
            let class = classes.and_then(|c| c.get(&(wt.clone(), change.path.clone()))).copied().unwrap_or_default();
            if class.test {
                sorted.tests.push(change);
            } else {
                sorted.groups[class.group.filter(|g| *g < n).unwrap_or(n)].push(change);
            }
        }
        sorted
    }

    fn tests_toggle(&self, count: usize, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let show = self.git.show_tests;
        let muted = cx.theme().muted_foreground;
        Button::new("git-tests")
            .xsmall()
            .ghost()
            .selected(show)
            .tooltip(if show { t("Hide test code") } else { t("Show test code") })
            .child(
                h_flex()
                    .gap_1()
                    .text_xs()
                    .text_color(muted)
                    .child(Icon::new(if show { Lucide::Eye } else { Lucide::EyeOff }).xsmall())
                    .child(Icon::new(Lucide::FlaskConical).xsmall())
                    .child(count.to_string()),
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.git.show_tests = !this.git.show_tests;
                cx.notify();
            }))
    }

    /// A group's header and, unless folded, its files. Empty groups are left out.
    fn change_section(&self, list: Stateful<Div>, ix: usize, name: &str, files: Vec<Change>, cx: &mut Context<Self>) -> Stateful<Div> {
        if files.is_empty() {
            return list;
        }
        let open = !self.git.collapsed.contains(name);
        let theme = cx.theme();
        let (muted, hover) = (theme.muted_foreground, theme.list_hover);
        let key = name.to_string();
        let count = files.len();
        let header = h_flex()
            .id(("git-section", ix))
            .h(px(26.))
            .px_1()
            .gap_1()
            .rounded(px(6.))
            .text_sm()
            .font_weight(FontWeight::SEMIBOLD)
            .cursor_pointer()
            .hover(|s| s.bg(hover))
            .on_click(cx.listener(move |this, _, _, cx| {
                if !this.git.collapsed.remove(&key) {
                    this.git.collapsed.insert(key.clone());
                }
                cx.notify();
            }))
            .child(Icon::new(if open { IconName::ChevronDown } else { IconName::ChevronRight }).small().text_color(muted))
            .child(name.to_string())
            .child(div().font_weight(FontWeight::NORMAL).text_xs().text_color(muted).child(count.to_string()));
        let list = list.child(header);
        if open { self.change_rows(list, files, true, cx) } else { list }
    }

    fn change_rows(&self, mut list: Stateful<Div>, files: Vec<Change>, nested: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let active = self.git.active.and_then(|a| self.git.tabs.get(a));
        let wt = self.git.worktree.clone();
        let total = files.len();
        for change in files.into_iter().take(MAX_LISTED) {
            let selected = active.is_some_and(|t| Some(&t.worktree.path) == wt.as_ref() && t.change.path == change.path);
            list = list.child(self.change_row(change, selected, nested, cx));
        }
        if total > MAX_LISTED {
            list = list.child(div().pl_7().py_2().text_xs().text_color(cx.theme().muted_foreground).child(tf!("… and {n} more files", n = total - MAX_LISTED)));
        }
        list
    }

    fn change_row(&self, change: Change, selected: bool, nested: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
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
            // By path: rows of different groups share one list, so an index would repeat.
            .id(SharedString::from(format!("git-row:{}", change.path)))
            .h(px(26.))
            .when(nested, |d| d.pl_6())
            .when(!nested, |d| d.pl_2())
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
            let since = tab.against.branch.as_ref().map(|b| format!("\n{}", tf!("Since {branch}", branch = b))).unwrap_or_default();
            let tip: SharedString = format!("{}: {}\n{} — {}{since}", tab.change.status.describe(), tab.change.path, tab.worktree.label(), tab.worktree.path.display()).into();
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
            let el = h_flex()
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
                .child(close);
            let el = self.tab_behaviour(el, super::tab_strip::Strip::Diff, ix, self.git.tabs.len(), names[ix].clone().into(), cx);
            bar = bar.child(el);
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
                .child(t("Choose a changed file on the left"))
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
                    .tooltip(t("Open this file in the code view (⌘-click on a symbol goes to its definition, elsewhere on a line to that line)"))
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
        let diff = self.with_diff_links(diff, cx);
        let diff = self.with_diff_notes(diff, tab, cx);
        let diff = div()
            .flex_1()
            .min_h_0()
            .capture_any_mouse_down(cx.listener(Self::on_diff_mouse_down))
            .capture_any_mouse_up(cx.listener(Self::on_diff_mouse_up))
            .on_scroll(cx.listener(Self::on_diff_scroll))
            .child(diff);
        v_flex().size_full().children(notice).child(diff).into_any_element()
    }
}

/// The worktree's changes as the list shows them.
struct Sorted {
    /// One list per group in the settings, then "Other".
    groups: Vec<Vec<Change>>,
    tests: Vec<Change>,
}

impl Sorted {
    fn production(&self) -> usize {
        self.groups.iter().map(Vec::len).sum()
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

/// Every repo's worktrees and their changes since `base`, one thread per repo.
fn summarize(repos: Vec<PathBuf>, classifier: &Classifier, base: &Base) -> Vec<RepoSummary> {
    std::thread::scope(|s| {
        let jobs: Vec<_> = repos
            .into_iter()
            .map(|path| {
                s.spawn(move || {
                    let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                    match git::worktrees(&path) {
                        Ok(wts) => {
                            let worktrees: Vec<_> = wts
                                .into_iter()
                                .map(|w| {
                                    let c = git::resolve(&w.path, base).and_then(|a| git::changes(&w, a));
                                    (w, c)
                                })
                                .collect();
                            let mut classes = HashMap::new();
                            for (w, c) in &worktrees {
                                let Ok(c) = c else { continue };
                                for change in c.files.iter().chain(&c.unversioned) {
                                    let class = classifier.classify(&change.path, || git::text(&w.path, change, &c.against));
                                    classes.insert((w.path.clone(), change.path.clone()), class);
                                }
                            }
                            let (branches, default_branch) = (git::branches(&path), git::default_branch(&path));
                            RepoSummary { path, name, worktrees, classes, branches, default_branch, error: None }
                        }
                        Err(e) => RepoSummary { path, name, worktrees: Vec::new(), classes: HashMap::new(), branches: Vec::new(), default_branch: None, error: Some(e) },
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
