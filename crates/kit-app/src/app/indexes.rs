//! The indexes a window navigates with: the workspace's, and one per linked worktree a
//! diff came from (a worktree is another checkout, so it gets its own). A file watcher
//! keeps them current: a change to a source file rebuilds the index holding it in the
//! background, and file ids stay put across rebuilds.

use super::*;
use crate::git::Worktree;
use futures::StreamExt as _;
use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use notify::{EventKind, RecursiveMode, Watcher as _};

/// Which index a file id belongs to.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(super) struct IndexId(u16);

pub(super) const WORKSPACE: IndexId = IndexId(0);

/// A file in one of the indexes.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(super) struct FileRef {
    pub ix: IndexId,
    pub id: FileId,
}

impl FileRef {
    pub(super) fn workspace(id: FileId) -> Self {
        Self { ix: WORKSPACE, id }
    }
}

struct Slot {
    /// What the index's paths are relative to.
    root: PathBuf,
    /// The folders indexed and watched; empty for all of `root`.
    members: Vec<PathBuf>,
    /// A worktree's branch, shown on its tabs.
    label: Option<SharedString>,
    index: Option<Arc<Index>>,
    building: bool,
    /// Files changed while a build ran: build again after it.
    stale: bool,
    _build: Task<()>,
}

impl Slot {
    fn new(root: PathBuf, members: Vec<PathBuf>, label: Option<SharedString>) -> Self {
        Self { root, members, label, index: None, building: false, stale: false, _build: Task::ready(()) }
    }

    fn covers(&self, path: &Path) -> bool {
        let Ok(rel) = path.strip_prefix(&self.root) else { return false };
        kit_index::indexable(rel) && (self.members.is_empty() || self.members.iter().any(|m| path.starts_with(m)))
    }

    fn contains(&self, path: &Path) -> bool {
        path.starts_with(&self.root) && (self.members.is_empty() || self.members.iter().any(|m| path.starts_with(m)))
    }
}

pub(super) struct Indexes {
    slots: Vec<Slot>,
    watcher: Option<notify::RecommendedWatcher>,
    _events: Task<()>,
}

impl Indexes {
    /// The workspace's slot, its first build already under way.
    pub(super) fn new(project: &crate::project::Project, window: &mut Window, cx: &mut Context<KitApp>) -> Self {
        let canonical = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
        let members = project.members.iter().map(|m| canonical(m)).collect();
        let mut workspace = Slot::new(canonical(&project.root), members, None);
        workspace.building = true;
        let (tx, rx) = unbounded();
        // Native events cannot wake a headless GPUI test's single-threaded scheduler.
        // The watcher itself is exercised with a real filesystem and channel below.
        let watcher = if cfg!(test) { None } else {
            watcher(workspace.root.clone(), tx).inspect_err(|e| eprintln!("kit: no file watcher: {e}")).ok()
        };
        let mut this = Self { slots: vec![workspace], watcher, _events: KitApp::watch_files(rx, window, cx) };
        this.watch(WORKSPACE);
        this
    }

    pub(super) fn get(&self, ix: IndexId) -> Option<&Arc<Index>> {
        self.slots.get(ix.0 as usize)?.index.as_ref()
    }

    /// The file at `path` (absolute), in the first index that has it.
    pub(super) fn find(&self, path: &Path) -> Option<FileRef> {
        self.slots.iter().enumerate().find_map(|(i, slot)| {
            let index = slot.index.as_ref()?;
            let id = index.file_by_path(path.strip_prefix(&index.root).ok()?)?;
            Some(FileRef { ix: IndexId(i as u16), id })
        })
    }

    /// Whether an index is still being built.
    pub(super) fn building(&self) -> bool {
        self.slots.iter().any(|s| s.building)
    }

    pub(super) fn label(&self, ix: IndexId) -> Option<&SharedString> {
        self.slots.get(ix.0 as usize)?.label.as_ref()
    }

    fn watch(&mut self, ix: IndexId) {
        let (Some(watcher), Some(slot)) = (self.watcher.as_mut(), self.slots.get(ix.0 as usize)) else { return };
        let folders = if slot.members.is_empty() { std::slice::from_ref(&slot.root) } else { slot.members.as_slice() };
        for folder in folders {
            if let Err(e) = watcher.watch(folder, RecursiveMode::Recursive) {
                eprintln!("kit: cannot watch {}: {e}", folder.display());
            }
        }
    }
}

/// Index updates, commits and branch switches can change file colours even when no
/// source file was written. Do not treat Git's metadata as source files.
fn git_status_event(path: &Path) -> bool {
    if path.file_name().is_some_and(|n| n == ".gitignore") { return true; }
    let Some(git_dir) = path.ancestors().find(|p| p.file_name().is_some_and(|n| n == ".git")) else { return false; };
    let Ok(rel) = path.strip_prefix(git_dir) else { return false; };
    matches!(rel.to_str(), Some("index" | "HEAD" | "packed-refs" | "info/exclude"))
        || rel.starts_with("refs/heads")
}

/// Changes to any working file can affect Git status. Discard build churn and Git's
/// internal bookkeeping before queueing events. Other worktrees only feed the code index.
fn watcher(workspace: PathBuf, tx: UnboundedSender<Vec<PathBuf>>) -> notify::Result<notify::RecommendedWatcher> {
    notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
        let Ok(event) = event else { return };
        if matches!(event.kind, EventKind::Access(_)) {
            return;
        }
        let paths: Vec<PathBuf> = event.paths.into_iter().filter(|path| match path.strip_prefix(&workspace) {
            Ok(relative) => git_status_event(relative) || !relative.iter().any(kit_index::is_skipped_dir),
            Err(_) => kit_index::Lang::from_path(path).is_some(),
        }).collect();
        if !paths.is_empty() {
            _ = tx.unbounded_send(paths);
        }
    })
}

impl KitApp {
    pub(super) fn index(&self) -> Option<&Arc<Index>> {
        self.indexes.get(WORKSPACE)
    }

    /// Feed file changes from the watcher to the indexes, a burst at a time.
    pub(super) fn watch_files(mut changes: UnboundedReceiver<Vec<PathBuf>>, window: &mut Window, cx: &mut Context<Self>) -> Task<()> {
        cx.spawn_in(window, async move |this, cx| {
            while let Some(mut paths) = changes.next().await {
                cx.background_executor().timer(Duration::from_millis(300)).await;
                while let Ok(more) = changes.try_recv() {
                    paths.extend(more);
                }
                if this.update(cx, |this, cx| this.on_files_changed(&paths, cx)).is_err() {
                    break;
                }
            }
        })
    }

    pub(super) fn on_files_changed(&mut self, paths: &[PathBuf], cx: &mut Context<Self>) {
        let hit: Vec<IndexId> = (0..self.indexes.slots.len())
            .filter(|&i| paths.iter().any(|p| self.indexes.slots[i].covers(p)))
            .map(|i| IndexId(i as u16))
            .collect();
        if paths.iter().any(|p| self.indexes.slots[0].contains(p)) {
            self.refresh_changed_files(cx);
        }
        for ix in hit {
            self.build_index(ix, cx);
        }
    }

    /// The index for files of `wt`: the workspace's when it holds that checkout, else
    /// the worktree's own, built on first use.
    pub(super) fn index_for_worktree(&mut self, wt: &Worktree, cx: &mut Context<Self>) -> IndexId {
        let workspace = &self.indexes.slots[0];
        if wt.main && wt.path.starts_with(&workspace.root) && (workspace.members.is_empty() || workspace.members.contains(&wt.path)) {
            return WORKSPACE;
        }
        if let Some(i) = self.indexes.slots.iter().position(|s| s.root == wt.path) {
            return IndexId(i as u16);
        }
        let ix = IndexId(self.indexes.slots.len() as u16);
        self.indexes.slots.push(Slot::new(wt.path.clone(), Vec::new(), Some(wt.label().into())));
        self.indexes.watch(ix);
        self.build_index(ix, cx);
        ix
    }

    fn build_index(&mut self, ix: IndexId, cx: &mut Context<Self>) {
        let Some(slot) = self.indexes.slots.get_mut(ix.0 as usize) else { return };
        if slot.building {
            slot.stale = true;
            return;
        }
        slot.building = true;
        slot.stale = false;
        let (root, members, previous) = (slot.root.clone(), slot.members.clone(), slot.index.clone());
        slot._build = cx.spawn(async move |this, cx| {
            let built = cx
                .background_spawn(async move {
                    match previous {
                        Some(previous) => previous.rebuild(&members),
                        None => Index::build_scoped(&root, &members),
                    }
                })
                .await;
            _ = this.update(cx, |this, cx| this.on_index_built(ix, built, cx));
        });
    }

    /// Install a finished build of slot `ix`.
    pub(super) fn on_index_built(&mut self, ix: IndexId, built: anyhow::Result<Index>, cx: &mut Context<Self>) {
        let Some(slot) = self.indexes.slots.get_mut(ix.0 as usize) else { return };
        slot.building = false;
        match built {
            Ok(index) => {
                let index = Arc::new(index);
                let previous = slot.index.replace(index.clone());
                for tab in self.tabs.iter().filter_map(OpenTab::code).filter(|t| t.file.ix == ix) {
                    tab.shared.borrow_mut().index = Some(index.clone());
                }
                // A file that was missing may be there now.
                for tab in self.tabs.iter_mut().filter_map(OpenTab::diff_mut).filter(|t| t.ix == ix) {
                    tab.sources = Default::default();
                }
                let files_changed = previous.is_none_or(|p| p.files.len() != index.files.len() || p.files.iter().zip(&index.files).any(|(a, b)| a.gone != b.gone));
                if ix == WORKSPACE && files_changed {
                    self.rebuild_tree(cx);
                } else if ix == WORKSPACE && self.file_view == file_views::FileView::Packages {
                    self.refresh_visible_tree(cx);
                }
            }
            Err(e) => eprintln!("kit: indexing {} failed: {e}", slot.root.display()),
        }
        if std::env::var_os("KIT_DEBUG").is_some()
            && let Some(index) = self.indexes.get(ix)
        {
            eprintln!("index {} ready: {} files", index.root.display(), index.files.iter().filter(|f| !f.gone).count());
        }
        if self.indexes.slots[ix.0 as usize].stale {
            self.build_index(ix, cx);
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn git_metadata_changes_can_refresh_status_without_reindexing_source() {
        for path in ["repo/.git/index", "repo/.git/HEAD", "repo/.git/refs/heads/main", "repo/.git/packed-refs", "repo/.git/info/exclude", "repo/.gitignore"] {
            assert!(git_status_event(Path::new(path)), "{path}");
        }
        for path in ["repo/.git/index.lock", "repo/.git/logs/HEAD", "repo/.git/objects/ab/cd", "repo/src/A.kt"] {
            assert!(!git_status_event(Path::new(path)), "{path}");
        }
    }

    #[::core::prelude::v1::test]
    fn a_file_of_a_worktree_beside_the_repo_is_found_in_the_worktree_index() {
        let tmp = std::env::temp_dir().join(format!("kit-find-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&tmp);
        for dir in ["repo/src", "repo-feature/src"] {
            std::fs::create_dir_all(tmp.join(dir)).unwrap();
        }
        std::fs::write(tmp.join("repo/src/A.kt"), "class A").unwrap();
        std::fs::write(tmp.join("repo-feature/src/A.kt"), "class A { fun b() = 1 }").unwrap();
        let root = tmp.canonicalize().unwrap();
        let (repo, feature) = (root.join("repo"), root.join("repo-feature"));
        let slot = |root: &Path, members: Vec<PathBuf>| Slot {
            index: Some(Arc::new(Index::build_scoped(root, &members).unwrap())),
            ..Slot::new(root.to_path_buf(), members, None)
        };
        let indexes = Indexes { slots: vec![slot(&root, vec![repo.clone()]), slot(&feature, Vec::new())], watcher: None, _events: Task::ready(()) };

        let found = indexes.find(&feature.join("src/A.kt")).unwrap();
        assert_eq!(found.ix, IndexId(1), "the worktree's own index, not the workspace's");
        assert_eq!(indexes.get(found.ix).unwrap().abs_path(found.id), feature.join("src/A.kt"));
        assert_eq!(indexes.find(&repo.join("src/A.kt")).map(|f| f.ix), Some(WORKSPACE));
        _ = std::fs::remove_dir_all(&tmp);
    }

    #[::core::prelude::v1::test]
    fn a_saved_source_file_reaches_the_index_that_holds_it() {
        let tmp = std::env::temp_dir().join(format!("kit-watch-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(tmp.join("src")).unwrap();
        std::fs::create_dir_all(tmp.join("build")).unwrap();
        let root = tmp.canonicalize().unwrap();
        let slot = Slot::new(root.clone(), Vec::new(), None);
        let (tx, mut rx) = unbounded();
        let mut w = watcher(root.clone(), tx).unwrap();
        // As the app does: the slot's own (canonical) root, which events then start with.
        w.watch(&slot.root, RecursiveMode::Recursive).unwrap();
        std::thread::sleep(Duration::from_millis(300));
        std::fs::write(tmp.join("build/Generated.kt"), "class G").unwrap();
        std::fs::write(tmp.join("notes.txt"), "x").unwrap();
        std::fs::write(tmp.join("src/A.kt"), "class A").unwrap();

        let mut events = Vec::new();
        let received = |events: &[PathBuf], suffix: &str| events.iter().any(|p| p.ends_with(suffix));
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline && !(received(&events, "src/A.kt") && received(&events, "notes.txt")) {
            while let Ok(paths) = rx.try_recv() {
                events.extend(paths);
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(received(&events, "src/A.kt") && slot.covers(&root.join("src/A.kt")));
        assert!(received(&events, "notes.txt") && !slot.covers(&root.join("notes.txt")), "refresh Git without reindexing");
        assert!(!received(&events, "build/Generated.kt"), "build output does not trigger a refresh");
        _ = std::fs::remove_dir_all(&tmp);
    }
}
