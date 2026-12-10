//! What a window shows: one folder, or a workspace of repos indexed together.

use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Project {
    pub name: String,
    /// What indexed paths are relative to: the folder, or the repos' common parent.
    pub root: PathBuf,
    /// A workspace's repos; empty for a plain folder (all of `root`).
    pub members: Vec<PathBuf>,
}

impl Project {
    pub fn folder(root: PathBuf) -> Self {
        let name = root.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| root.display().to_string());
        Self { name, root, members: Vec::new() }
    }

    /// `None` without repos.
    pub fn workspace(name: &str, repos: &[PathBuf]) -> Option<Self> {
        let mut members: Vec<PathBuf> = repos.iter().map(|r| dunce::canonicalize(r).unwrap_or_else(|_| r.clone())).collect();
        members.sort();
        members.dedup();
        let root = common_ancestor(&members)?;
        Some(Self { name: name.to_string(), root, members })
    }

    /// Whether two projects index the same files (their names may differ).
    pub fn same_files(&self, other: &Project) -> bool {
        self.root == other.root && self.members == other.members
    }

    /// A workspace's checkouts, or the repositories in (or holding) an opened folder.
    pub fn git_repos(&self) -> Vec<PathBuf> {
        if !self.members.is_empty() { return self.members.clone(); }
        let repos = repos_in(&self.root);
        if !repos.is_empty() { return repos; }
        self.root.ancestors().find(|dir| dir.join(".git").exists()).map(|dir| vec![dir.to_owned()]).unwrap_or_default()
    }

    /// How specifically `path` belongs here: the depth of the deepest folder of this
    /// project holding it, so a single repo beats a workspace that also holds it.
    pub fn affinity(&self, path: &Path) -> Option<usize> {
        let depth = |p: &Path| p.components().count();
        if self.members.is_empty() {
            return path.starts_with(&self.root).then(|| depth(&self.root));
        }
        self.members.iter().filter(|m| path.starts_with(m)).map(|m| depth(m)).max()
    }
}

/// The git repositories in `folder`: the folder itself if it is one, else its direct
/// subfolders that are.
pub fn repos_in(folder: &Path) -> Vec<PathBuf> {
    if folder.join(".git").exists() {
        return vec![folder.to_path_buf()];
    }
    let mut repos: Vec<PathBuf> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        // A `.git` file marks a linked worktree: another checkout of a repo listed already.
        .filter(|p| p.join(".git").is_dir())
        .collect();
    repos.sort_by_key(|p| p.file_name().map(|n| n.to_string_lossy().to_lowercase()));
    repos
}

fn common_ancestor(paths: &[PathBuf]) -> Option<PathBuf> {
    let (first, rest) = paths.split_first()?;
    if rest.is_empty() {
        return Some(first.clone());
    }
    let mut root = first.parent()?.to_path_buf();
    while !rest.iter().all(|p| p.starts_with(&root)) {
        root = root.parent()?.to_path_buf();
    }
    Some(root)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("kit-project-{name}-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dunce::canonicalize(dir).unwrap()
    }

    #[::core::prelude::v1::test]
    fn repos_are_the_subfolders_with_a_git_folder() {
        let top = tmp("repos");
        for (dir, git) in [("api", "dir"), ("Web", "dir"), ("notes", ""), ("api-wt", "file")] {
            std::fs::create_dir_all(top.join(dir)).unwrap();
            match git {
                "dir" => std::fs::create_dir_all(top.join(dir).join(".git")).unwrap(),
                "file" => std::fs::write(top.join(dir).join(".git"), "gitdir: x").unwrap(),
                _ => {}
            }
        }
        assert_eq!(repos_in(&top), vec![top.join("api"), top.join("Web")]);
        assert_eq!(repos_in(&top.join("api")), vec![top.join("api")]);
        _ = std::fs::remove_dir_all(&top);
    }

    #[::core::prelude::v1::test]
    fn a_workspace_is_rooted_at_its_repos_common_parent() {
        let ws = Project::workspace("M", &["/p/platform/api".into(), "/p/libraries/shop".into(), "/p/platform/web".into()]).unwrap();
        assert_eq!(ws.root, PathBuf::from("/p"));
        let one = Project::workspace("A", &["/p/platform/api".into()]).unwrap();
        assert_eq!(one.root, PathBuf::from("/p/platform/api"));
        assert!(Project::workspace("none", &[]).is_none());
    }

    #[::core::prelude::v1::test]
    fn only_the_workspace_repos_belong_to_it_and_the_most_specific_project_wins() {
        let ws = Project::workspace("M", &["/p/platform/api".into(), "/p/platform/web".into()]).unwrap();
        let file = Path::new("/p/platform/api/src/A.kt");
        assert!(ws.affinity(file).is_some());
        assert_eq!(ws.affinity(Path::new("/p/platform/other/B.kt")), None);
        let top = Project::folder("/p/platform".into());
        assert!(ws.affinity(file) > top.affinity(file));
    }
}
