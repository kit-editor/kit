//! Confirmed, single-file actions from the file tree and version-control list.
use super::*;
use crate::git::{self, Against, Change};
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::Icon;

#[derive(Clone)]
pub(super) enum FileAction {
    Delete(PathBuf),
    GitDelete(PathBuf, String),
    Revert(PathBuf, Change, Against),
}

impl FileAction {
    fn label(&self) -> &'static str {
        match self { Self::Delete(_) | Self::GitDelete(..) => t("Delete"), Self::Revert(..) => t("Revert") }
    }

    pub(super) fn menu_item(self, owner: WeakEntity<KitApp>) -> PopupMenuItem {
        let icon = if matches!(self, Self::Revert(..)) { Lucide::Undo2 } else { Lucide::Trash };
        PopupMenuItem::new(self.label()).icon(Icon::new(icon)).danger().on_click(move |_, window, cx| {
            _ = owner.update(cx, |this, cx| this.confirm_file_action(self.clone(), window, cx));
        })
    }

    fn paths(&self) -> Vec<PathBuf> {
        match self {
            Self::Delete(path) => vec![path.clone()],
            Self::GitDelete(dir, path) => vec![dir.join(path)],
            Self::Revert(dir, change, _) => std::iter::once(change.path.as_str())
                .chain(change.old_path.as_deref()).map(|p| dir.join(p)).collect(),
        }
    }

    fn confirmation(&self) -> (&'static str, String) {
        let paths = self.paths().iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join("\n");
        match self {
            Self::Delete(_) | Self::GitDelete(..) => (t("Delete file?"), tf!("Permanently delete this file from disk?\n\n{path}", path = paths)),
            Self::Revert(_, _, against) => {
                let warning = if let Some(branch) = &against.branch {
                    tf!("Restore the version from the comparison base with {branch} in both the working tree and the Git index. This may stage a change against HEAD.", branch = branch)
                } else {
                    t("Restore the last committed version in both the working tree and the Git index.").to_string()
                };
                (t("Revert file?"), format!("{warning}\n{}\n\n{paths}", t("Staged and unstaged changes to these paths will be discarded. Files that did not exist in that version will be deleted.")))
            }
        }
    }

    fn execute(&self) -> Result<Vec<PathBuf>, String> {
        match self {
            Self::Delete(path) => delete_file(path).map(|()| vec![path.clone()]),
            Self::GitDelete(dir, path) => {
                let path = git::checked_file_path(dir, path)?;
                delete_file(&path).map(|()| vec![path])
            }
            Self::Revert(dir, change, against) => git::revert_file(dir, change, against),
        }
    }
}

fn delete_file(path: &Path) -> Result<(), String> {
    // The tree's path may still exist but point through a parent that has since
    // been replaced with a symlink. Do not follow it into a different folder.
    let parent = path.parent().ok_or("missing parent directory")?;
    let canonical = parent.canonicalize().map_err(|e| e.to_string())?;
    if dunce::simplified(&canonical) != dunce::simplified(parent) {
        return Err(t("The file's parent folder has changed. Refresh and try again.").into());
    }
    let meta = path.symlink_metadata().map_err(|e| e.to_string())?;
    if !meta.is_file() && !meta.file_type().is_symlink() {
        return Err(t("Only files can be deleted here.").into());
    }
    std::fs::remove_file(path).map_err(|e| e.to_string())
}

impl KitApp {
    pub(super) fn confirm_file_action(&mut self, action: FileAction, window: &mut Window, cx: &mut Context<Self>) {
        if self.file_action_pending { return; }
        let (title, detail) = action.confirmation();
        let answer = window.prompt(PromptLevel::Warning, title, Some(&detail), &[t("Cancel"), action.label()], cx);
        self.file_action_pending = true;
        cx.spawn_in(window, async move |this, cx| {
            let approved = answer.await == Ok(1);
            let result = if approved {
                let action = action.clone();
                Some(cx.background_spawn(async move { action.execute() }).await)
            } else { None };
            _ = this.update_in(cx, |this, window, cx| {
                this.file_action_pending = false;
                match result {
                    Some(Ok(paths)) => {
                        this.after_file_action(&paths, window, cx);
                        this.flash(if matches!(action, FileAction::Revert(..)) { t("File reverted") } else { t("File deleted") }, cx);
                    }
                    Some(Err(error)) => {
                        this.on_files_changed(&action.paths(), cx);
                        if this.git_sidebar || this.git.loaded() { this.git_refresh(cx); }
                        this.flash(tf!("File action failed: {error}", error = error), cx);
                    }
                    None => {}
                }
            });
        }).detach();
    }

    fn after_file_action(&mut self, paths: &[PathBuf], window: &mut Window, cx: &mut Context<Self>) {
        let affected = |path: &Path| paths.iter().any(|p| dunce::simplified(p) == dunce::simplified(path));
        // The source editors hold read-only snapshots. Close only tabs for the
        // files actually changed, so they cannot continue showing obsolete text.
        let close: Vec<_> = self.tabs.iter().map(|tab| {
            tab.code().and_then(|tab| self.file_path(tab.file)).or_else(|| tab.diff().map(|tab| tab.abs_path())).is_some_and(|p| affected(&p))
        }).collect();
        if close.contains(&true) { self.close_tabs(|i| close[i], window, cx); }
        let indexes = &self.indexes;
        let missing = |file: FileRef| indexes.get(file.ix).is_some_and(|i| {
            let path = i.abs_path(file.id);
            affected(&path) && path.symlink_metadata().is_err()
        });
        self.recent.retain(|f| !missing(*f));
        self.back.retain(|loc| !missing(loc.file));
        self.forward.retain(|loc| !missing(loc.file));
        self.on_files_changed(paths, cx);
        if self.git_sidebar || self.git.loaded() { self.git_refresh(cx); }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{delete_file, FileRef, KitApp};
    use crate::{git, t};
    use gpui_kit::{AppContext, WindowBounds, WindowOptions, px, size};
    use gpui_kit::test::TestWindowExt;
    use std::path::Path;

    fn open(root: &Path, cx: &mut gpui_kit::TestAppContext) -> (gpui_kit::AnyWindowHandle, gpui_kit::Entity<KitApp>) {
        let project = crate::project::Project::folder(root.to_owned());
        let result = cx.update(|cx| {
            gpui_kit::init(cx);
            crate::themes::Catalog::reload(cx);
            crate::bind_keys(cx);
            cx.set_global(crate::Projects::default());
            gpui_kit::open_window(WindowOptions { window_bounds: Some(WindowBounds::centered(None, size(px(1000.), px(650.)), cx)), ..Default::default() }, cx,
                |window, cx| cx.new(|cx| {
                    let mut app = KitApp::new(project, window, cx);
                    app
                })).unwrap()
        });
        cx.run_until_parked();
        result
    }

    #[core::prelude::v1::test]
    fn delete_never_recurses_into_a_directory() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let file = root.join("A.kt");
        std::fs::write(&file, "class A").unwrap();
        assert!(delete_file(&root).is_err());
        assert!(file.exists());
        delete_file(&file).unwrap();
        assert!(!file.exists());
        assert!(root.is_dir());
    }

    #[cfg(unix)]
    #[core::prelude::v1::test]
    fn delete_does_not_follow_a_symlink_into_another_directory() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let other = root.join("other");
        std::fs::create_dir(&other).unwrap();
        let file = other.join("A.kt");
        std::fs::write(&file, "class A").unwrap();
        std::os::unix::fs::symlink(&other, root.join("link")).unwrap();
        assert!(delete_file(&root.join("link/A.kt")).is_err());
        assert!(git::checked_file_path(&root, "link/A.kt").is_err());
        assert!(file.exists());
        std::os::unix::fs::symlink(&file, root.join("link.kt")).unwrap();
        delete_file(&root.join("link.kt")).unwrap();
        assert!(file.exists());
    }

    #[gpui_kit::test]
    fn tree_delete_targets_the_clicked_file_and_refreshes_the_tree_after_confirmation(cx: &mut gpui_kit::TestAppContext) {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        for name in ["A.kt", "B.kt"] { std::fs::write(root.join(name), "class Example\n").unwrap(); }
        let (window, view) = open(&root, cx);
        let click_delete = |cx: &mut gpui_kit::TestAppContext| {
            cx.update_window(window, |_, window, cx| {
                window.render_frame(cx);
                let row = view.read(cx).tree_state.read(cx).index_of(&"B.kt".into()).unwrap();
                window.right_click(("file-tree-row", row), cx);
            }).unwrap();
            cx.run_until_parked();
            cx.update_window(window, |_, window, cx| {
                window.render_frame(cx);
                let mut menu = window.within("popup-menu");
                assert_eq!(menu.find(4usize).label(), Some(t("Delete")));
                menu.click(4usize, cx);
            }).unwrap();
        };
        cx.update_window(window, |_, window, cx| {
            view.update(cx, |app, cx| {
                let file = FileRef::workspace(app.index().unwrap().file_by_path(Path::new("A.kt")).unwrap());
                let at = app.ensure_tab(file, window, cx).unwrap();
                app.mark_tab_active(at);
            });
        }).unwrap();
        click_delete(cx);
        assert!(cx.pending_prompt().unwrap().1.contains("B.kt"));
        cx.simulate_prompt_answer(t("Cancel"));
        cx.run_until_parked();
        assert!(root.join("B.kt").exists());
        click_delete(cx);
        cx.simulate_prompt_answer(t("Delete"));
        cx.run_until_parked();
        assert!(!root.join("B.kt").exists());
        assert!(root.join("A.kt").exists());
        cx.update_window(window, |_, _, cx| {
            let app = view.read(cx);
            assert!(!app.workspace_tree.files.contains_key("B.kt"));
            assert!(app.workspace_tree.files.contains_key("A.kt"));
            assert_eq!(app.tabs.len(), 1);
            assert_eq!(app.file_path(app.current().unwrap()).as_deref(), Some(root.join("A.kt").as_path()));
        }).unwrap();
    }

    #[gpui_kit::test]
    fn git_context_menu_deletes_and_restores_the_file_in_the_selected_checkout(cx: &mut gpui_kit::TestAppContext) {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let git = |args: &[&str]| {
            let result = std::process::Command::new("git").current_dir(&root)
                .args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false"]).args(args).output().unwrap();
            assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
        };
        git(&["init", "-q", "-b", "main"]);
        std::fs::write(root.join("App.kt"), "class App\n").unwrap();
        git(&["add", "."]);
        git(&["commit", "-qm", "initial"]);
        std::fs::write(root.join("App.kt"), "class Modified\n").unwrap();
        std::fs::write(root.join("Untracked.kt"), "class New\n").unwrap();
        let (window, view) = open(&root, cx);
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click("sidebar-git", cx);
        }).unwrap();
        cx.run_until_parked();

        let menu_action = |cx: &mut gpui_kit::TestAppContext, name: &str, action: &str, ix: usize, has_revert: bool| {
            cx.update_window(window, |_, window, cx| {
                window.render_frame(cx);
                window.right_click(gpui_kit::SharedString::from(format!("git-row:{name}")), cx);
            }).unwrap();
            cx.run_until_parked();
            cx.update_window(window, |_, window, cx| {
                window.render_frame(cx);
                let mut menu = window.within("popup-menu");
                assert_eq!(menu.find(ix).label(), Some(action));
                if !has_revert { assert!(menu.try_find(3usize).is_none()); }
                menu.click(ix, cx);
            }).unwrap();
            assert!(cx.pending_prompt().unwrap().1.contains(name));
            cx.simulate_prompt_answer(action);
            cx.run_until_parked();
        };

        menu_action(cx, "App.kt", t("Delete"), 2, true);
        assert!(!root.join("App.kt").exists());
        cx.update_window(window, |_, _, cx| {
            let app = view.read(cx);
            let (_, change) = app.git.change_at(&root, &root.join("App.kt")).unwrap();
            assert_eq!(change.status, git::Status::Deleted);
            assert!(!app.workspace_tree.files.contains_key("App.kt"));
        }).unwrap();
        menu_action(cx, "App.kt", t("Revert"), 2, true);
        assert_eq!(std::fs::read_to_string(root.join("App.kt")).unwrap(), "class App\n");
        menu_action(cx, "Untracked.kt", t("Delete"), 2, false);
        assert!(!root.join("Untracked.kt").exists());
        cx.update_window(window, |_, _, cx| {
            let app = view.read(cx);
            assert!(app.git.change_at(&root, &root.join("App.kt")).is_none());
            assert!(app.git.change_at(&root, &root.join("Untracked.kt")).is_none());
            assert!(app.workspace_tree.files.contains_key("App.kt"));
        }).unwrap();
    }
}
