//! Ordering and moving the rows of a workspace, independent of the file index.
use crate::settings::Workspace;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkspaceRow {
    Repo(PathBuf),
    Group(String),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Placement {
    Before,
    Inside,
    After,
}

impl Workspace {
    /// The selected repositories are authoritative; old group/order entries must not
    /// leave unchecked repositories behind in the layout editor.
    pub fn prune_layout(&mut self) {
        for group in &mut self.groups {
            group.repos.retain(|repo| self.repos.contains(repo));
        }
        self.root_order = self.ordered_roots();
    }

    pub fn set_repo_selected(&mut self, repo: &Path, selected: bool) {
        if selected {
            if !self.repos.iter().any(|p| p == repo) { self.repos.push(repo.to_owned()); }
        } else {
            self.repos.retain(|p| p != repo);
            self.ungroup_repo(repo);
            self.root_order.retain(|row| !matches!(row, WorkspaceRow::Repo(p) if p == repo));
        }
    }

    pub fn ungroup_repo(&mut self, repo: &Path) {
        for group in &mut self.groups { group.repos.retain(|p| p != repo); }
    }

    /// Fill in older workspaces and newly selected repositories without losing saved positions.
    pub fn ordered_roots(&self) -> Vec<WorkspaceRow> {
        let grouped: BTreeSet<_> = self.groups.iter().flat_map(|g| &g.repos).collect();
        let defaults: Vec<_> = self.repos.iter().filter(|p| !grouped.contains(p)).cloned().map(WorkspaceRow::Repo)
            .chain(self.groups.iter().map(|g| WorkspaceRow::Group(g.name.clone()))).collect();
        let mut available: BTreeSet<_> = defaults.iter().collect();
        self.root_order.iter().chain(&defaults).filter(|r| available.remove(*r)).cloned().collect()
    }

    pub fn move_row(&mut self, source: &WorkspaceRow, target: &WorkspaceRow, placement: Placement) -> bool {
        use WorkspaceRow::*;
        if source == target { return false; }
        let mut roots = self.ordered_roots();
        let exists = |row: &WorkspaceRow| match row {
            Repo(path) => self.repos.contains(path),
            Group(name) => self.groups.iter().any(|g| &g.name == name),
        };
        if !exists(source) || !exists(target) { return false; }
        let destination = match (target, placement) {
            (Group(name), Placement::Inside) => self.groups.iter().position(|g| &g.name == name),
            (Repo(_), Placement::Inside) => return false,
            (Repo(repo), _) => self.groups.iter().position(|g| g.repos.contains(repo)),
            (Group(_), _) => None,
        };
        if destination.is_some() && matches!(source, Group(_)) { return false; }
        roots.retain(|r| r != source);
        if let Repo(repo) = source {
            self.ungroup_repo(repo);
        }
        let offset = usize::from(placement == Placement::After);
        if let Some(i) = destination {
            let repos = &mut self.groups[i].repos;
            let position = match target {
                Repo(p) => repos.iter().position(|r| r == p).unwrap() + offset,
                Group(_) => repos.len(),
            };
            if let Repo(repo) = source { repos.insert(position, repo.clone()); }
        } else {
            let position = roots.iter().position(|r| r == target).unwrap() + offset;
            roots.insert(position, source.clone());
        }
        self.root_order = roots;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::RepoGroup;
    use Placement::*;
    use WorkspaceRow::*;

    #[test]
    fn removing_a_repo_from_the_layout_keeps_other_checkouts_of_the_same_name() {
        let old = PathBuf::from("/platform/marcando-base");
        let current = PathBuf::from("/erp/marcando-base");
        let mut ws = Workspace {
            repos: vec![old.clone(), current.clone()],
            groups: vec![RepoGroup { name: "Core".into(), repos: vec![old.clone(), current.clone()], ..Default::default() }],
            root_order: vec![Group("Core".into()), Repo(old.clone())],
            ..Default::default()
        };
        ws.ungroup_repo(&old);
        assert!(ws.repos.contains(&old));
        assert_eq!(ws.ordered_roots(), [Group("Core".into()), Repo(old.clone())]);
        assert!(ws.move_row(&Repo(old.clone()), &Group("Core".into()), Inside));
        ws.set_repo_selected(&old, false);
        assert_eq!(ws.repos, [current.clone()]);
        assert_eq!(ws.groups[0].repos, [current]);
        assert_eq!(ws.ordered_roots(), [Group("Core".into())]);
        ws.set_repo_selected(&old, true);
        assert_eq!(ws.ordered_roots(), [Group("Core".into()), Repo(old)]);
    }

    #[test]
    fn editing_a_workspace_discards_stale_group_and_order_entries() {
        let selected = PathBuf::from("/old-project-folder/repo");
        let unchecked = PathBuf::from("/unchecked/repo");
        let mut ws = Workspace {
            repos: vec![selected.clone()],
            groups: vec![RepoGroup { name: "Core".into(), repos: vec![unchecked.clone(), selected.clone()], collapsed: true, ..Default::default() }],
            root_order: vec![Repo(unchecked), Group("Core".into())],
            ..Default::default()
        };
        ws.prune_layout();
        assert_eq!(ws.repos, [selected.clone()]);
        assert_eq!(ws.groups[0].repos, [selected]);
        assert!(ws.groups[0].collapsed);
        assert_eq!(ws.root_order, [Group("Core".into())]);
    }

    #[test]
    fn old_workspaces_can_mix_groups_and_repos_and_move_between_levels() {
        let (a, b, c) = (PathBuf::from("a"), PathBuf::from("b"), PathBuf::from("c"));
        let (first, last) = (Group("First".into()), Group("Last".into()));
        let mut ws = Workspace {
            repos: vec![a.clone(), b.clone(), c.clone()],
            groups: vec![RepoGroup { name: "First".into(), repos: vec![c.clone()], collapsed: true, ..Default::default() },
                         RepoGroup { name: "Last".into(), ..Default::default() }],
            ..Default::default()
        };
        let (a, b, c) = (Repo(a), Repo(b), Repo(c));
        assert_eq!(ws.ordered_roots(), [a.clone(), b.clone(), first.clone(), last.clone()]);
        assert!(ws.move_row(&last, &a, Before));
        assert!(ws.move_row(&a, &first, Inside));
        assert!(ws.move_row(&a, &c, Before));
        assert!(!ws.move_row(&last, &a, After));
        assert!(ws.move_row(&c, &last, Inside));
        assert!(ws.move_row(&a, &b, After));
        let saved: Workspace = serde_json::from_slice(&serde_json::to_vec(&ws).unwrap()).unwrap();
        assert_eq!(saved.ordered_roots(), [last, b, a, first]);
        assert!(saved.groups[0].collapsed && saved.groups[0].repos.is_empty());
        assert_eq!(saved.groups[1].repos, [PathBuf::from("c")]);
        assert_eq!(ws.repos.len(), 3);
    }
}
