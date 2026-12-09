//! The code sidebar's view picker and tree toolbar.
use super::*;
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::Icon;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenu};
use crate::git::Status;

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
    pub(super) statuses: Rc<HashMap<PathBuf, Status>>,
    loading: bool,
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

pub(super) fn finder_item(path: PathBuf) -> PopupMenuItem {
    PopupMenuItem::new(t("Open in Finder")).on_click(move |_, _, cx| cx.reveal_path(&path))
}

/// The file under the pointer, not necessarily the selected or open file.
pub(super) fn file_context_menu(menu: PopupMenu, file: FileRef, path: PathBuf, owner: WeakEntity<KitApp>, window: &mut Window, cx: &mut Context<PopupMenu>) -> PopupMenu {
    let copy_path = path.clone();
    menu.submenu(t("Copy Path/Reference"), window, cx, move |menu, _, _| {
        menu.min_w(px(420.)).max_w(px(500.))
            .item(CopyPathKind::Absolute.item(&copy_path))
            .item(CopyPathKind::FileName.item(&copy_path))
    })
        .item(PopupMenuItem::new(t("Find usages"))
            .action(Box::new(FindUsages))
            .on_click(move |_, _, cx| {
                _ = owner.update(cx, |this, cx| this.find_file_usages(file, cx));
            }))
        .item(finder_item(path))
}

impl KitApp {
    fn selected_sidebar_file(&self, cx: &App) -> Option<FileRef> {
        let entry = self.selected_file_tree(cx)?.read(cx).selected_entry()?;
        if entry.is_disabled() { return None; }
        self.tree_files.get(&entry.item().id).copied().map(FileRef::workspace)
    }

    pub(super) fn copy_selected_file_path(&mut self, _: &CopyAbsolutePath, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(path) = self.selected_sidebar_file(cx).and_then(|file| self.file_path(file)) {
            cx.write_to_clipboard(ClipboardItem::new_string(CopyPathKind::Absolute.value(&path)));
        }
    }

    pub(super) fn find_selected_file_usages(&mut self, _: &FindUsages, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(file) = self.selected_sidebar_file(cx) {
            self.find_file_usages(file, cx);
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
            FileView::Project => items,
            FileView::Packages => crate::tree::package_items(items, index, &self.tree_files, &self.repo_rows),
            FileView::Tests => {
                let classifier = crate::change_groups::Classifier::new(&self.settings.git);
                let repos = self.git_repos();
                crate::tree::matching_files(items, &|id| {
                    let path = index.root.join(id.as_ref());
                    let rel = repos.iter().filter_map(|repo| path.strip_prefix(repo).ok().map(|rel| (repo, rel)))
                        .max_by_key(|(repo, _)| repo.components().count()).map_or(Path::new(id.as_ref()), |(_, rel)| rel);
                    classifier.is_test(&rel.to_string_lossy())
                })
            }
            FileView::Changed => crate::tree::matching_files(items, &|id| self.changed_files.statuses.contains_key(&index.root.join(id.as_ref()))),
        }
    }

    pub(super) fn refresh_changed_files(&mut self, cx: &mut Context<Self>) {
        let repos = self.git_repos();
        self.changed_files.loading = true;
        self.changed_files.error = None;
        self.changed_files._refresh = Some(cx.spawn(async move |this, cx| {
            let (statuses, error) = cx.background_spawn(async move {
                let mut statuses = HashMap::new();
                let mut errors = Vec::new();
                for repo in repos {
                    let repo = repo.canonicalize().unwrap_or(repo);
                    match crate::git::file_statuses(&repo) {
                        Ok(files) => statuses.extend(files),
                        Err(error) => errors.push(format!("{}: {error}", repo.display())),
                    }
                }
                (statuses, (!errors.is_empty()).then(|| errors.join("\n")))
            }).await;
            _ = this.update(cx, |this, cx| {
                let changed = *this.changed_files.statuses != statuses;
                this.changed_files.statuses = Rc::new(statuses);
                this.changed_files.error = error;
                this.changed_files.loading = false;
                if this.file_view == FileView::Changed && changed {
                    this.refresh_visible_tree(cx);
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
            SharedString::from(index.files[file as usize].path.to_string_lossy().into_owned())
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
    use super::*;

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
}
