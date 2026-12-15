//! The code sidebar's view picker and tree toolbar.
use super::*;
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::Icon;
use gpui_kit::component::label::Label;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenu};
use crate::git::{FolderChanges, TreeStatuses};

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum FileView {
    #[default]
    Project,
    Packages,
    Tests,
    Changed,
}

impl FileView {
    const ALL: [Self; 4] = [Self::Project, Self::Packages, Self::Tests, Self::Changed];

    fn label(self) -> &'static str {
        match self {
            Self::Project => t("Workspace"),
            Self::Packages => t("Packages"),
            Self::Tests => t("Tests"),
            Self::Changed => t("All Changed Files"),
        }
    }
}

#[derive(Default)]
pub(super) struct ChangedFiles {
    pub(super) statuses: Rc<TreeStatuses>,
    pub(super) checkout_labels: Rc<HashMap<PathBuf, String>>,
    pub(super) items: Vec<TreeItem>,
    loading: bool,
    refresh_pending: bool,
    error: Option<String>,
    _refresh: Option<Task<()>>,
}

#[derive(Clone, Copy)]
enum CopyPathKind {
    Absolute,
    FileName,
}

impl CopyPathKind {
    fn label(self) -> &'static str {
        match self {
            Self::Absolute => t("Absolute Path"),
            Self::FileName => t("File Name"),
        }
    }

    fn value(self, path: &Path) -> String {
        match self {
            Self::Absolute => path.to_string_lossy().into_owned(),
            Self::FileName => path.file_name().unwrap_or_default().to_string_lossy().into_owned(),
        }
    }

    fn item(self, path: &Path) -> PopupMenuItem {
        let value = self.value(path);
        let preview = value.clone();
        let label = self.label();
        let absolute = matches!(self, Self::Absolute);
        let shortcut = if absolute { "⇧⌘C" } else { "" };
        PopupMenuItem::element(move |_, cx| {
            h_flex().flex_1().min_w_0().gap_2()
                .child(div().flex_none().w(px(116.)).child(label))
                .child(div().flex_none().w(px(44.)).text_color(cx.theme().muted_foreground).child(shortcut))
                .child(div().w(px(244.)).min_w_0().truncate()
                    .when(absolute, |label| label.text_ellipsis_middle())
                    .text_color(cx.theme().muted_foreground).child(preview.clone()))
        })
            .accessibility_label(label)
            .on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(value.clone())))
    }
}

/// The real location of a directory row, including compact folder chains and repo roots.
/// Synthetic package groups do not represent one directory on disk.
pub(super) fn folder_path(root: &Path, id: &str) -> Option<PathBuf> {
    let dir = id.strip_prefix("dir:")?;
    Some(root.join(dir))
}

pub(super) fn changed_file_count_label(count: usize) -> SharedString {
    if count == 1 { t("1 changed file").into() } else { tf!("{n} changed files", n = count).into() }
}

pub(super) fn folder_change_breakdown(changes: FolderChanges) -> SharedString {
    let mut parts = Vec::with_capacity(3);
    if changes.added > 0 { parts.push(tf!("{n} new", n = changes.added)); }
    if changes.modified > 0 { parts.push(tf!("{n} changed", n = changes.modified)); }
    if changes.removed > 0 { parts.push(tf!("{n} removed", n = changes.removed)); }
    parts.join(" · ").into()
}

pub(super) fn folder_change_badge(ix: usize, count: usize, cx: &App) -> impl IntoElement + use<> {
    let theme = cx.theme();
    h_flex().flex_none().min_w(px(20.)).h(px(18.)).px_1().justify_center().rounded_full()
        .bg(theme.sidebar_foreground.opacity(0.12))
        .child(Label::new(count.to_string()).id(("folder-change-count", ix)).text_xs()
            .font_family(theme.mono_font_family.clone()).text_color(theme.sidebar_foreground))
}

#[derive(Clone)]
pub(super) struct RootFolderTooltip {
    name: SharedString,
    path: SharedString,
    branch: SharedString,
    changed_files: Option<SharedString>,
}

pub(super) fn root_folder_tooltip(name: &str, path: &Path, branch: Option<&str>, changed_files: Option<SharedString>) -> RootFolderTooltip {
    RootFolderTooltip { name: name.into(), path: path.to_string_lossy().into_owned().into(), branch: branch.unwrap_or(t("None")).into(), changed_files }
}

impl RootFolderTooltip {
    pub(super) fn content(&self, cx: &App) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let foreground = theme.popover_foreground;
        v_flex().id("root-folder-tooltip").max_w(px(640.)).gap_1p5().px_1().py_1().test_support()
            .child(Label::new(self.name.clone()).id("root-tooltip-name").text_sm()
                .font_weight(FontWeight::SEMIBOLD).text_color(foreground).whitespace_normal())
            .child(h_flex().gap_2().items_start()
                .child(Icon::new(Lucide::Folder).size(px(14.)).text_color(muted))
                .child(Label::new(self.path.clone()).id("root-tooltip-path").min_w_0().text_xs()
                    .text_color(muted).whitespace_normal().line_height(relative(1.3))))
            .child(h_flex().gap_2().items_center()
                .child(Icon::new(Lucide::GitBranch).size(px(14.)).text_color(theme.primary))
                .child(Label::new(self.branch.clone()).id("root-tooltip-branch").min_w_0().text_xs()
                    .text_color(foreground).whitespace_normal().line_height(relative(1.3))))
            .when_some(self.changed_files.clone(), |tip, changes| tip.child(h_flex().gap_2().items_center()
                .child(Icon::new(Lucide::GitCompare).size(px(14.)).text_color(muted))
                .child(Label::new(changes).id("root-tooltip-changes").text_xs().text_color(foreground))))
    }
}

pub(super) fn finder_item(path: PathBuf) -> PopupMenuItem {
    PopupMenuItem::new(t("Open in Finder")).on_click(move |_, _, cx| cx.reveal_path(&path))
}

/// The file under the pointer, not necessarily the selected or open file.
pub(super) fn file_context_menu(menu: PopupMenu, file: Option<FileRef>, path: PathBuf, on_disk: bool, owner: WeakEntity<KitApp>, window: &mut Window, cx: &mut Context<PopupMenu>) -> PopupMenu {
    let copy_path = path.clone();
    let delete = super::file_actions::FileAction::Delete(path.clone());
    let delete_owner = owner.clone();
    let can_delete = on_disk && !path.to_string_lossy().contains('\u{fffd}');
    menu.submenu(t("Copy Path/Reference"), window, cx, move |menu, _, _| {
        menu.min_w(px(420.)).max_w(px(500.))
            .item(CopyPathKind::Absolute.item(&copy_path))
            .item(CopyPathKind::FileName.item(&copy_path))
    })
        .when_some(file, |menu, file| menu.item(PopupMenuItem::new(t("Find usages"))
            .action(Box::new(FindUsages))
            .on_click(move |_, _, cx| {
                _ = owner.update(cx, |this, cx| this.find_file_usages(file, cx));
            })))
        .when(on_disk, |menu| menu.item(finder_item(path)))
        .when(can_delete, |menu| menu.separator().item(delete.menu_item(delete_owner)))
}

impl KitApp {
    fn selected_sidebar_file_id<'a>(&self, cx: &'a App) -> Option<&'a SharedString> {
        let entry = self.selected_file_tree(cx)?.read(cx).selected_entry()?;
        if entry.is_disabled() || entry.is_folder() || entry.item().id.starts_with("dir:") { return None; }
        Some(&entry.item().id)
    }

    pub(super) fn open_sidebar_file(&mut self, id: &SharedString, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(&file) = self.active_file_tree.files.get(id) {
            self.jump(Loc { file: FileRef::workspace(file), line: 0, col: 0 }, window, cx);
        } else if self.file_view == FileView::Changed && let Some(index) = self.index() {
            let path = index.root.join(id.as_ref());
            if let Some((repo, label)) = path.ancestors().skip(1).find_map(|dir| self.changed_files.checkout_labels.get_key_value(dir))
                && let Some(change) = self.changed_files.statuses.change(repo, &path) {
                let tab = self.add_diff_tab(repo.clone(), label.clone(), change, None, WORKSPACE, cx);
                self.activate_tab(tab, window, cx);
            }
        }
    }

    pub(super) fn copy_selected_file_path(&mut self, _: &CopyAbsolutePath, _: &mut Window, cx: &mut Context<Self>) {
        if let Some((id, index)) = self.selected_sidebar_file_id(cx).zip(self.index()) {
            let path = index.root.join(id.as_ref());
            cx.write_to_clipboard(ClipboardItem::new_string(CopyPathKind::Absolute.value(&path)));
        }
    }

    pub(super) fn find_selected_file_usages(&mut self, _: &FindUsages, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(&file) = self.selected_sidebar_file_id(cx).and_then(|id| self.active_file_tree.files.get(id)) {
            self.find_file_usages(FileRef::workspace(file), cx);
        }
    }

    pub(super) fn render_file_toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let current = self.file_view;
        let owner = cx.entity().downgrade();
        let theme = cx.theme();
        let picker = Button::new("file-view-picker").ghost().small().min_w_0().justify_start()
                .child(h_flex().gap_1().min_w_0()
                    .child(div().truncate().child(current.label()))
                    .child(Icon::new(IconName::ChevronDown).xsmall()))
                .dropdown_menu(move |mut menu, _, _| {
                    for view in FileView::ALL {
                        let owner = owner.clone();
                        menu = menu.item(PopupMenuItem::new(view.label()).checked(view == current).on_click(move |_, _, cx| {
                            _ = owner.update(cx, |this, cx| this.set_file_view(view, cx));
                        }));
                    }
                    menu
                });
        h_flex().w_full().flex_none().h(px(34.)).pl_2().pr_1().gap_1().border_b_1().border_color(theme.border)
            .child(h_flex().flex_1().min_w_0().overflow_hidden().child(picker).child(div().flex_1()))
            .child(Button::new("select-open-file").ghost().small().flex_none().icon(Icon::new(Lucide::Crosshair))
                .disabled(self.current().is_none())
                .tooltip(t("Select opened file"))
                .accessibility_label(t("Select opened file"))
                .on_click(cx.listener(|this, _, _, cx| this.locate_open_file(cx))))
            .child(Button::new("expand-selected").ghost().small().flex_none().icon(Icon::new(Lucide::ListChevronsUpDown))
                .disabled(self.selected_folder_ids(cx).is_empty())
                .tooltip_with_action(t("Expand selected"), &ExpandSelected, None)
                .accessibility_label(t("Expand selected"))
                .on_click(cx.listener(|this, _, window, cx| this.expand_selected(&ExpandSelected, window, cx))))
            .child(Button::new("collapse-all").ghost().small().flex_none().icon(Icon::new(Lucide::ListChevronsDownUp))
                .disabled(self.file_view_empty)
                .tooltip_with_action(t("Collapse all"), &CollapseAll, None)
                .accessibility_label(t("Collapse all"))
                .on_click(cx.listener(|this, _, window, cx| this.collapse_all(&CollapseAll, window, cx))))
    }

    pub(super) fn expand_selected(&mut self, _: &ExpandSelected, _: &mut Window, cx: &mut Context<Self>) {
        if self.settings_open || self.git_sidebar || !self.sidebar_open || self.palette_open { return; }
        let selected = self.selected_folder_ids(cx);
        if selected.is_empty() { return; }
        for tree in self.visible_file_trees() {
            tree.update(cx, |state, cx| crate::tree::expand_selected(state, &selected, cx));
        }
        cx.notify();
    }

    pub(super) fn collapse_all(&mut self, _: &CollapseAll, _: &mut Window, cx: &mut Context<Self>) {
        if self.settings_open || self.git_sidebar || !self.sidebar_open || self.palette_open { return; }
        self.clear_file_selection(cx);
        for tree in self.sections.iter().map(|section| &section.tree).chain([&self.tree_state]) {
            tree.update(cx, |state, cx| crate::tree::collapse_all(state, cx));
        }
        cx.notify();
    }

    pub(super) fn set_file_view(&mut self, view: FileView, cx: &mut Context<Self>) {
        if self.file_view != view {
            self.clear_file_selection(cx);
            self.file_view = view;
            self.refresh_visible_tree(cx);
            cx.notify();
        }
        if view == FileView::Changed { self.refresh_changed_files(cx); }
    }

    pub(super) fn file_view_items(&self, items: Vec<TreeItem>) -> Vec<TreeItem> {
        let Some(index) = self.index() else { return items };
        match self.file_view {
            FileView::Project | FileView::Changed => items,
            FileView::Packages => crate::tree::package_items(items, index, &self.workspace_tree.files, &self.repo_rows),
            FileView::Tests => {
                let classifier = crate::change_groups::Classifier::new(&self.settings.git);
                let repos = self.project.git_repos();
                crate::tree::matching_files(items, &|id| {
                    let path = index.root.join(id.as_ref());
                    let rel = repos.iter().filter_map(|repo| path.strip_prefix(repo).ok().map(|rel| (repo, rel)))
                        .max_by_key(|(repo, _)| repo.components().count()).map_or(Path::new(id.as_ref()), |(_, rel)| rel);
                    classifier.is_test(&rel.to_string_lossy())
                })
            }
        }
    }

    /// Counts and colours update in place. Only membership and deleted-file labels affect the tree.
    fn changed_view_paths_differ(&self, next: &TreeStatuses) -> bool {
        let previous = &self.changed_files.statuses;
        previous.files.len() != next.files.len()
            || previous.files.iter().any(|(path, old)| next.files.get(path).is_none_or(|new|
                (*old == crate::git::Status::Deleted) != (*new == crate::git::Status::Deleted)))
    }

    pub(super) fn refresh_changed_files(&mut self, cx: &mut Context<Self>) {
        if self.changed_files.loading {
            self.changed_files.refresh_pending = true;
            return;
        }
        let project = self.project.clone();
        self.changed_files.loading = true;
        self.changed_files.error = None;
        self.changed_files._refresh = Some(cx.spawn(async move |this, cx| {
            let (statuses, checkout_labels, error) = cx.background_spawn(async move {
                let mut statuses = TreeStatuses::default();
                let mut checkout_labels = HashMap::new();
                let mut errors = Vec::new();
                for repo in project.git_repos() {
                    let repo = repo.canonicalize().unwrap_or(repo);
                    if let Some(label) = crate::git::checkout_label(&repo) {
                        checkout_labels.insert(repo.clone(), label);
                    }
                    match crate::git::file_statuses(&repo, &project.root) {
                        Ok(repo_status) => {
                            statuses.files.extend(repo_status.files);
                            statuses.original_paths.extend(repo_status.original_paths);
                            statuses.folder_counts.extend(repo_status.folder_counts);
                            statuses.changed_folders.extend(repo_status.changed_folders);
                        }
                        Err(error) => errors.push(format!("{}: {error}", repo.display())),
                    }
                }
                (statuses, checkout_labels, (!errors.is_empty()).then(|| errors.join("\n")))
            }).await;
            _ = this.update(cx, |this, cx| {
                let refilter = this.file_view == FileView::Changed && this.changed_view_paths_differ(&statuses);
                this.changed_files.statuses = Rc::new(statuses);
                this.changed_files.checkout_labels = Rc::new(checkout_labels);
                this.changed_files.error = error;
                this.changed_files.loading = false;
                if refilter {
                    this.refresh_visible_tree(cx);
                }
                if std::mem::take(&mut this.changed_files.refresh_pending) {
                    this.refresh_changed_files(cx);
                } else {
                    this.refresh_local_diff_tabs(cx);
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(super) fn file_view_notice(&self) -> Option<SharedString> {
        if self.file_view == FileView::Changed && let Some(error) = &self.changed_files.error {
            return Some(error.clone().into());
        }
        if self.file_view == FileView::Project || !self.file_view_empty { return None; }
        Some(if self.index().is_none() || (self.file_view == FileView::Changed && self.changed_files.loading) {
            t("Loading…")
        } else {
            match self.file_view {
                FileView::Project | FileView::Packages => t("No files found"),
                FileView::Tests => t("No test files found"),
                FileView::Changed => t("No changed files found"),
            }
        }.into())
    }

    fn reveal_current_file(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(id) = self.workspace_current().zip(self.index()).map(|(file, index)| {
            SharedString::from(crate::tree::path_id(&index.files[file as usize].path))
        }) else { return false; };
        self.reveal_sidebar_item(&id, ScrollStrategy::Center, cx)
    }

    fn locate_open_file(&mut self, cx: &mut Context<Self>) {
        if self.reveal_current_file(cx) { return; }
        // A production file is absent from Tests, for example. Fall back to Project
        // so the button still finds it instead of doing nothing.
        if self.file_view != FileView::Project {
            self.set_file_view(FileView::Project, cx);
            if self.reveal_current_file(cx) { return; }
        }
        self.flash(t("The opened file is not in the project tree"), cx);
    }
}

#[cfg(test)]
mod tests {
    use super::{CopyPathKind, FileView, KitApp, folder_path, root_folder_tooltip};
    use gpui_kit::{AppContext, ScrollStrategy, SharedString, WindowBounds, WindowOptions, px, size};
    use gpui_kit::test::TestWindowExt;
    use std::{path::Path, time::Duration};

    #[gpui_kit::test]
    fn all_changed_files_shows_git_paths_even_when_the_repository_has_no_changed_source_files(cx: &mut gpui_kit::TestAppContext) {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let indexation = root.join("marcando-indexation");
        let api = root.join("marcando-api");
        let clean = root.join("clean-repo");
        let git = |repo: &Path, args: &[&str]| {
            let result = std::process::Command::new("git").current_dir(repo)
                .args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false"]).args(args).output().unwrap();
            assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
        };
        for repo in [&indexation, &api, &clean] {
            std::fs::create_dir(repo).unwrap();
            git(repo, &["init", "-q", "-b", "master"]);
            std::fs::write(repo.join("App.kt"), "class App\n").unwrap();
        }
        std::fs::create_dir_all(indexation.join(".codex/environments")).unwrap();
        std::fs::create_dir_all(indexation.join("docs/http")).unwrap();
        for path in [".codex/environments/environment.toml", "docs/http/reindex.http", "docs/http/suspend.http", "docs/http/removed.http"] {
            std::fs::write(indexation.join(path), "before\n").unwrap();
        }
        for repo in [&indexation, &api, &clean] {
            git(repo, &["add", "."]);
            git(repo, &["commit", "-qm", "initial"]);
        }
        for path in [".codex/environments/environment.toml", "docs/http/reindex.http", "docs/http/suspend.http"] {
            std::fs::write(indexation.join(path), "after\n").unwrap();
        }
        std::fs::remove_file(indexation.join("docs/http/removed.http")).unwrap();
        std::fs::write(indexation.join("docs/http/new.http"), "new\n").unwrap();
        std::fs::write(api.join("App.kt"), "class Modified\n").unwrap();
        let repos = vec![api.clone(), indexation.clone(), clean.clone()];
        let workspace = crate::settings::Workspace {
            name: "Changed test".into(), repos: repos.clone(),
            groups: vec![crate::settings::RepoGroup { name: "Core".into(), repos, ..Default::default() }],
            ..Default::default()
        };
        let project = workspace.project().unwrap();
        let (window, view) = cx.update(|cx| {
            gpui_kit::init(cx);
            crate::themes::Catalog::reload(cx);
            crate::bind_keys(cx);
            cx.set_global(crate::Projects::default());
            gpui_kit::open_window(WindowOptions { window_bounds: Some(WindowBounds::centered(None, size(px(1000.), px(650.)), cx)), ..Default::default() }, cx,
                |window, cx| cx.new(|cx| {
                    let mut app = KitApp::new(project, window, cx);
                    app.settings.workspaces.push(workspace);
                    app
                })).unwrap()
        });
        cx.run_until_parked();
        cx.update_window(window, |_, _, cx| {
            view.update(cx, |app, cx| app.set_file_view(FileView::Changed, cx));
        }).unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            let app = view.read(cx);
            assert_eq!(app.sections.len(), 1);
            let tree = app.sections[0].tree.read(cx);
            assert!(tree.index_of(&"dir:marcando-indexation".into()).is_some());
            assert!(tree.index_of(&"dir:clean-repo".into()).is_none());
            assert!(tree.index_of(&"marcando-api/App.kt".into()).is_some());
            assert!(tree.index_of(&"marcando-indexation/App.kt".into()).is_none());
            for path in [".codex/environments/environment.toml", "docs/http/reindex.http", "docs/http/suspend.http", "docs/http/new.http", "docs/http/removed.http"] {
                let id = format!("marcando-indexation/{path}");
                assert!(!app.workspace_tree.files.contains_key(id.as_str()), "{id} is outside the symbol index");
                let row = tree.index_of(&id.into()).expect("Git path appears in the tree");
                assert_eq!(tree.entry(row).unwrap().item().label.as_ref(), Path::new(path).file_name().unwrap().to_str().unwrap());
            }
            let row = tree.index_of(&"marcando-indexation/docs/http/reindex.http".into()).unwrap();
            window.render_frame(cx);
            window.click(("file-tree-row", row), cx);
        }).unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            let app = view.read(cx);
            let tab = app.active_diff().unwrap();
            assert_eq!(tab.abs_path(), indexation.join("docs/http/reindex.http"));
            assert!(tab.patch.as_ref().unwrap().contains("+after"));
            let row = app.sections[0].tree.read(cx).index_of(&"marcando-indexation/docs/http/new.http".into()).unwrap();
            window.render_frame(cx);
            window.right_click(("file-tree-row", row), cx);
        }).unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let mut menu = window.within("popup-menu");
            assert_eq!(menu.find(3usize).label(), Some(crate::t("Delete")));
            menu.click(3usize, cx);
        }).unwrap();
        cx.simulate_prompt_answer(crate::t("Delete"));
        cx.run_until_parked();
        assert!(!indexation.join("docs/http/new.http").exists());
        cx.update_window(window, |_, _, cx| {
            let app = view.read(cx);
            assert!(app.sections[0].tree.read(cx).index_of(&"marcando-indexation/docs/http/new.http".into()).is_none());
            assert!(app.sections[0].tree.read(cx).index_of(&"marcando-indexation/docs/http/reindex.http".into()).is_some());
        }).unwrap();
    }

    #[::core::prelude::v1::test]
    fn finder_resolves_real_folder_rows_to_their_absolute_path() {
        let root = Path::new("/workspace");
        assert_eq!(folder_path(root, "dir:repo/src/main/kotlin/be/a"), Some(root.join("repo/src/main/kotlin/be/a")));
        assert_eq!(folder_path(root, "dir:repo"), Some(root.join("repo")));
        assert_eq!(folder_path(root, "dir:"), Some(root.to_owned()));
        assert_eq!(folder_path(root, "package:repo/be.a"), None);
    }

    #[::core::prelude::v1::test]
    fn copying_a_file_name_uses_its_real_name_not_the_tree_label() {
        let path = Path::new("/repo with spaces/src/AppSettingsService.kt");
        assert_eq!(CopyPathKind::Absolute.value(path), "/repo with spaces/src/AppSettingsService.kt");
        assert_eq!(CopyPathKind::FileName.value(path), "AppSettingsService.kt");
    }

    #[::core::prelude::v1::test]
    fn root_folder_tooltip_contains_untruncated_name_path_and_branch() {
        let path = Path::new("/workspace/very-long-repository-name");
        let tooltip = root_folder_tooltip("very-long-repository-name", path, Some("feature/a-long-branch-name"), None);
        assert_eq!(tooltip.name.as_str(), "very-long-repository-name");
        assert_eq!(tooltip.path.as_str(), path.to_str().unwrap());
        assert_eq!(tooltip.branch.as_str(), "feature/a-long-branch-name");
    }

    #[gpui_kit::test]
    fn folders_below_the_top_level_mark_their_changes_without_a_count(cx: &mut gpui_kit::TestAppContext) {
        use gpui_kit::test::TestQueryExt as _;
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().canonicalize().unwrap();
        let changed = root.join("module/src/deep/App.kt");
        let quiet = root.join("module/quiet/Still.kt");
        for file in [&changed, &quiet] {
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, "class Base\n").unwrap();
        }
        let git = |args: &[&str]| assert!(std::process::Command::new("git").current_dir(&root)
            .args(["-c", "user.name=Test", "-c", "user.email=t@t", "-c", "commit.gpgsign=false"])
            .args(args).status().unwrap().success());
        git(&["init", "-q"]);
        git(&["add", "."]);
        git(&["commit", "-qm", "base"]);
        std::fs::write(&changed, "class Changed\n").unwrap();
        let project = crate::project::Project::folder(root.clone());
        let (window, view) = cx.update(|cx| {
            gpui_kit::init(cx);
            crate::themes::Catalog::reload(cx);
            crate::bind_keys(cx);
            cx.set_global(crate::Projects::default());
            gpui_kit::open_window(WindowOptions { window_bounds: Some(WindowBounds::centered(None, size(px(1000.), px(650.)), cx)), ..Default::default() }, cx,
                |window, cx| cx.new(|cx| KitApp::new(project, window, cx))).unwrap()
        });
        cx.run_until_parked();
        let marked = |name: &str| tf!("{name}, contains changes", name = name);
        cx.update_window(window, |_, window, cx| {
            let tree = view.read(cx).tree_state.clone();
            for file in ["module/src/deep/App.kt", "module/quiet/Still.kt"] {
                tree.update(cx, |tree, cx| tree.reveal_item(&SharedString::from(file), ScrollStrategy::Nearest, cx));
            }
            window.render_frame(cx);
            assert!(window.try_find_by_label(&marked("src/deep")).is_some());
            assert!(window.try_find_by_label(&marked("quiet")).is_none());
            assert!(window.try_find_by_label(&marked("module")).is_none());
            assert_eq!(window.find_all(("folder-change-count", 0usize)).len(), 1);
            assert!((1..8usize).all(|ix| window.try_find(("folder-change-count", ix)).is_none()));
        }).unwrap();
        // Every row in All Changed Files holds a change, so none of them is marked.
        cx.update(|cx| view.update(cx, |this, cx| this.set_file_view(FileView::Changed, cx)));
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find_by_label(&marked("src/deep")).is_none());
        }).unwrap();
    }

    #[gpui_kit::test]
    fn root_folder_shows_changed_file_count_and_reveals_details_after_a_long_hover(cx: &mut gpui_kit::TestAppContext) {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().canonicalize().unwrap();
        let folder = root.join("very-long-root-folder-name");
        std::fs::create_dir(&folder).unwrap();
        let app = folder.join("App.kt");
        let gone = folder.join("old-package");
        std::fs::create_dir(&gone).unwrap();
        let old = gone.join("Old.kt");
        let old_id = SharedString::from(old.strip_prefix(&root).unwrap().to_string_lossy().into_owned());
        let note = folder.join("note.txt");
        let note_id = SharedString::from(note.strip_prefix(&root).unwrap().to_string_lossy().into_owned());
        std::fs::write(&app, "class App\n").unwrap();
        std::fs::write(&old, "class Old\n").unwrap();
        let git = |args: &[&str]| assert!(std::process::Command::new("git").current_dir(&root)
            .args(["-c", "user.name=Test", "-c", "user.email=t@t", "-c", "commit.gpgsign=false"])
            .args(args).status().unwrap().success());
        git(&["init", "-q", "-b", "feature/tooltip"]);
        git(&["add", "."]);
        git(&["commit", "-qm", "base"]);
        std::fs::write(&note, "new file outside the source index").unwrap();
        std::fs::write(&app, "class Changed\n").unwrap();
        std::fs::remove_dir_all(&gone).unwrap();
        let project = crate::project::Project::folder(root.clone());
        let (window, view) = cx.update(|cx| {
            gpui_kit::init(cx);
            crate::themes::Catalog::reload(cx);
            crate::bind_keys(cx);
            cx.set_global(crate::Projects::default());
            gpui_kit::open_window(WindowOptions { window_bounds: Some(WindowBounds::centered(None, size(px(1000.), px(650.)), cx)), ..Default::default() }, cx,
                |window, cx| cx.new(|cx| KitApp::new(project, window, cx))).unwrap()
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            assert_eq!(view.read(cx).changed_files.checkout_labels.get(&root).map(String::as_str), Some("feature/tooltip"));
            window.render_frame(cx);
            let badge = window.find(("folder-change-count", 0usize));
            assert_eq!(badge.value(), Some("3"));
            let row = window.find(("file-tree-row", 0usize)).bounds();
            let right_inset = row.right() - badge.bounds().right();
            assert!((px(0.)..=px(24.)).contains(&right_inset), "badge should sit at the right edge of the row");
            let module = view.read(cx).tree_state.read(cx).entry(0).unwrap().item();
            assert!(module.ancestors(&old_id).is_none());
            assert!(module.ancestors(&note_id).is_none());
        }).unwrap();
        cx.update(|cx| view.update(cx, |this, cx| this.set_file_view(FileView::Changed, cx)));
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(window.find(("folder-change-count", 0usize)).value(), Some("3"));
            window.hover(("file-tree-row", 0usize), cx);
            assert!(window.try_find("root-folder-tooltip").is_none());
        }).unwrap();
        cx.run_until_parked();
        cx.background_executor.advance_clock(Duration::from_millis(500));
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("root-folder-tooltip").is_none());
        }).unwrap();
        cx.background_executor.advance_clock(Duration::from_millis(500));
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let tooltip = window.within("root-folder-tooltip");
            assert_eq!(tooltip.find("root-tooltip-name").value(), Some("very-long-root-folder-name"));
            assert_eq!(tooltip.find("root-tooltip-path").value(), root.join("very-long-root-folder-name").to_str());
            assert_eq!(tooltip.find("root-tooltip-branch").value(), Some("feature/tooltip"));
            let breakdown = [tf!("{n} new", n = 1), tf!("{n} changed", n = 1), tf!("{n} removed", n = 1)].join(" · ");
            assert_eq!(tooltip.find("root-tooltip-changes").value(), Some(breakdown.as_str()));
            // New changed folders are already expanded on entering the view.
            assert!(view.read(cx).tree_state.read(cx).entry(0).unwrap().is_expanded());
            window.render_frame(cx);
            let state = view.read(cx).tree_state.read(cx);
            let module = state.entry(0).unwrap().item();
            assert_eq!(module.children.len(), 3);
            assert!(module.ancestors(&old_id).is_some());
            let note = state.index_of(&note_id).unwrap();
            assert_eq!(state.entry(note).unwrap().item().label, "note.txt");
            window.click(("file-tree-row", note), cx);
        }).unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, _, cx| {
            let tab = view.read(cx).active_diff().unwrap();
            assert!(tab.patch.as_deref().unwrap().contains("+new file outside the source index"));
        }).unwrap();
        std::fs::remove_file(note).unwrap();
        std::fs::write(app, "class App\n").unwrap();
        std::fs::create_dir(&gone).unwrap();
        std::fs::write(&old, "class Old\n").unwrap();
        cx.update(|cx| view.update(cx, |this, cx| this.refresh_changed_files(cx)));
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find(("folder-change-count", 0usize)).is_none());
            assert!(view.read(cx).file_view_empty);
        }).unwrap();
        // The last file and its whole parent directory are gone, even from the index.
        std::fs::remove_dir_all(&gone).unwrap();
        git(&["add", "-u"]);
        cx.update(|cx| view.update(cx, |this, cx| this.refresh_changed_files(cx)));
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(window.find(("folder-change-count", 0usize)).value(), Some("1"));
            let state = view.read(cx).tree_state.read(cx);
            let folder = state.entry(0).unwrap().item();
            assert_eq!(folder.label.as_ref(), "very-long-root-folder-name");
            assert!(folder.ancestors(&old_id).is_some());
            let tree = view.read(cx).tree_state.clone();
            tree.update(cx, |tree, cx| tree.reveal_item(&old_id, ScrollStrategy::Nearest, cx));
            window.render_frame(cx);
            let ix = tree.read(cx).index_of(&old_id).unwrap();
            assert_eq!(tree.read(cx).entry(ix).unwrap().item().label, "Old.kt");
            window.click(("file-tree-row", ix), cx);
        }).unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, _, cx| {
            let app = view.read(cx);
            let tab = app.active_diff().unwrap();
            assert!(!app.git_sidebar);
            assert!(tab.against.is_none());
            assert_eq!(tab.change.status, crate::git::Status::Deleted);
            assert_eq!(tab.abs_path(), old);
            assert!(tab.patch.as_deref().unwrap().contains("-class Old"));
            assert!(tab.state.read(cx).files().iter().any(|f| f.has_changes()));
        }).unwrap();
    }
}
