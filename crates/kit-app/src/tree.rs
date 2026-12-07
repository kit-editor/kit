//! Folder tree for the sidebar, built from the indexed files, IntelliJ style: modules,
//! source roots and dotted packages, each with its icon.

use crate::{icons, settings::{FolderRule, RepoSort, Workspace}};
use crate::workspace_order::WorkspaceRow;
use globset::{GlobBuilder, GlobMatcher};
use std::path::{Path, PathBuf};
use gpui_kit::SharedString;
use gpui_kit::component::tree::TreeItem;
use kit_index::{FileId, Index};
use std::collections::{BTreeMap, HashMap};

#[derive(Default)]
struct Dir {
    dirs: BTreeMap<String, Dir>,
    files: Vec<(String, String, FileId)>, // (label, id, file)
}

pub struct Tree {
    pub items: Vec<TreeItem>,
    /// Tree item id → icon name.
    pub icons: HashMap<SharedString, &'static str>,
    /// Tree item id (root-relative path) → file.
    pub files: HashMap<SharedString, FileId>,
}

const SOURCE_SETS: &[&str] = &["main", "test", "testFixtures", "integrationTest"];
const SOURCE_LANGS: &[&str] = &["kotlin", "java", "groovy", "resources"];

/// `…/src/<set>/<lang>` → its root icon.
fn source_root(path: &str) -> Option<&'static str> {
    let mut it = path.rsplit('/');
    let (lang, set, src) = (it.next()?, it.next()?, it.next()?);
    if src != "src" || !SOURCE_SETS.contains(&set) || !SOURCE_LANGS.contains(&lang) {
        return None;
    }
    Some(if lang == "resources" { "resourcesRoot" } else if set == "main" { "sourceRoot" } else { "testRoot" })
}

pub fn build(index: &Index, members: &[PathBuf]) -> Tree {
    let mut root = Dir::default();
    let mut repos = BTreeMap::new();
    for member in members {
        if let Ok(relative) = member.strip_prefix(&index.root) {
            repos.insert(relative, Dir::default());
        }
    }
    for (fid, f) in index.files.iter().enumerate().filter(|(_, f)| !f.gone) {
        let path = f.path.to_string_lossy();
        // Nested workspace members own their files independently of their parent repo.
        let owner = if repos.is_empty() { None } else { f.path.ancestors().skip(1).find(|p| repos.contains_key(p)) };
        let (mut d, relative) = match owner {
            Some(repo) => (repos.get_mut(repo).unwrap(), f.path.strip_prefix(repo).unwrap()),
            None => (&mut root, f.path.as_path()),
        };
        for part in relative.parent().into_iter().flat_map(Path::iter) {
            d = d.dirs.entry(part.to_string_lossy().into_owned()).or_default();
        }
        let file = relative.file_name().unwrap_or_default().to_string_lossy().into_owned();
        d.files.push((file, path.into_owned(), fid as FileId));
    }
    let mut tree = Tree { items: Vec::new(), icons: HashMap::new(), files: HashMap::new() };
    tree.items = to_items(index, &root, "", false, &mut tree);
    for (repo, dir) in repos {
        let relative = repo.to_string_lossy();
        let prefix = if relative.is_empty() { String::new() } else { format!("{relative}/") };
        let children = to_items(index, &dir, &prefix, false, &mut tree);
        let id: SharedString = format!("dir:{relative}").into();
        let full = index.root.join(repo);
        let basename = full.file_name();
        let ambiguous = members.iter().filter(|m| m.file_name() == basename).count() > 1;
        let label = if ambiguous { relative.into_owned() } else { basename.unwrap_or_default().to_string_lossy().into_owned() };
        tree.icons.insert(id.clone(), "module");
        tree.items.push(TreeItem::new(id, label).children(children));
    }
    tree
}

/// Consecutive loose repositories share a tree. A named section owns a separate tree.
pub struct RepositorySection {
    pub name: Option<String>,
    pub collapsed: bool,
    pub sort: RepoSort,
    pub repositories: Vec<TreeItem>,
}

impl RepositorySection {
    pub fn sort_repositories(&mut self, ids: &HashMap<SharedString, PathBuf>, dates: &HashMap<PathBuf, i64>) {
        if self.sort == RepoSort::Manual { return; }
        self.repositories.sort_by_cached_key(|repo| {
            let date = if self.sort == RepoSort::LastUpdated { ids.get(&repo.id).and_then(|path| dates.get(path)).copied() } else { None };
            (std::cmp::Reverse(date), repo.label.to_lowercase(), repo.id.clone())
        });
    }
}

pub fn repository_ids(root: &Path, workspace: &Workspace) -> HashMap<SharedString, PathBuf> {
    workspace.repos.iter().filter_map(|path| {
        let canonical = path.canonicalize().unwrap_or_else(|_| path.clone());
        let rel = canonical.strip_prefix(root).ok()?;
        Some((format!("dir:{}", rel.display()).into(), path.clone()))
    }).collect()
}

pub fn repository_sections(items: Vec<TreeItem>, ids: &HashMap<SharedString, PathBuf>, workspace: &Workspace) -> Vec<RepositorySection> {
    let mut repos: HashMap<_, _> = items.into_iter().filter_map(|item| Some((ids.get(&item.id)?.clone(), item))).collect();
    let mut sections: Vec<RepositorySection> = Vec::new();
    for row in workspace.ordered_roots() {
        match row {
            WorkspaceRow::Repo(path) => {
                let Some(repo) = repos.remove(&path) else { continue };
                if let Some(section) = sections.last_mut().filter(|s| s.name.is_none()) {
                    section.repositories.push(repo);
                } else {
                    sections.push(RepositorySection { name: None, collapsed: false, sort: workspace.ungrouped_sort, repositories: vec![repo] });
                }
            }
            WorkspaceRow::Group(name) => {
                let Some(group) = workspace.groups.iter().find(|g| g.name == name) else { continue };
                let repositories = group.repos.iter().filter_map(|path| repos.remove(path)).collect();
                sections.push(RepositorySection { name: Some(name), collapsed: group.collapsed, sort: group.sort, repositories });
            }
        }
    }
    sections
}

fn is_module(index: &Index, path: &str) -> bool {
    let dir = index.root.join(path);
    ["build.gradle.kts", "build.gradle", "pom.xml", "package.json"].iter().any(|f| dir.join(f).is_file())
}

fn to_items(index: &Index, d: &Dir, prefix: &str, in_source: bool, tree: &mut Tree) -> Vec<TreeItem> {
    let mut out = Vec::new();
    for (name, sub) in &d.dirs {
        let mut label = name.clone();
        let mut path = format!("{prefix}{name}");
        let mut cur = sub;
        let mut root_icon = (!in_source).then(|| source_root(&path)).flatten();
        // Collapse single-child chains (IntelliJ "compact middle packages"), but stop at a
        // source root so `src/main/kotlin` and the package below it stay separate rows.
        while root_icon.is_none() && cur.files.is_empty() && cur.dirs.len() == 1 && (in_source || !is_module(index, &path)) {
            let (n, s) = cur.dirs.iter().next().unwrap();
            label = if in_source { format!("{label}.{n}") } else { format!("{label}/{n}") };
            path = format!("{path}/{n}");
            cur = s;
            if !in_source {
                root_icon = source_root(&path);
            }
        }
        let icon = match root_icon {
            Some(i) => i,
            None if in_source => "package",
            None if is_module(index, &path) => "module",
            None => "folder",
        };
        let id: SharedString = format!("dir:{path}").into();
        tree.icons.insert(id.clone(), icon);
        let children = to_items(index, cur, &format!("{path}/"), in_source || root_icon.is_some(), tree);
        out.push(TreeItem::new(id, label).children(children));
    }
    let mut files = d.files.clone();
    files.sort();
    for (label, id, fid) in files {
        let id: SharedString = id.into();
        let icon = icons::file_icon(index, fid);
        // Like IntelliJ: a file that *is* one class is shown as that class, without extension.
        let label = match (icon, label.rsplit_once('.')) {
            ("kotlin" | "kotlinScript" | "kotlinGradleScript" | "java" | "typeScript" | "vue", _) | (_, None) => label,
            (_, Some((stem, _))) => stem.to_string(),
        };
        tree.icons.insert(id.clone(), icon);
        tree.files.insert(id.clone(), fid);
        out.push(TreeItem::new(id, label));
    }
    out
}

/// Match whole folder paths, with * confined to one component and ** crossing components.
pub fn folder_pattern(raw: &str) -> Result<GlobMatcher, &'static str> {
    let path = raw.trim_end_matches('/');
    if path.is_empty() || path.starts_with('/') || path.split('/').any(|p| matches!(p, "" | "." | "..")) {
        return Err(crate::t("Use a path from the project folder, for example **/build."));
    }
    // A folder rule already includes its descendants. Ant's trailing /** also matches the folder itself.
    let path = path.strip_suffix("/**").unwrap_or(path);
    GlobBuilder::new(path).literal_separator(true).build().map(|g| g.compile_matcher())
        .map_err(|_| crate::t("Invalid pattern. Use for example **/build or modules/*/cache."))
}

/// Clones share each row's expansion state with the original tree.
/// The folders open in `items`.
pub fn expanded_ids(items: &[TreeItem]) -> std::collections::HashSet<SharedString> {
    fn walk(items: &[TreeItem], out: &mut std::collections::HashSet<SharedString>) {
        for item in items {
            if item.is_expanded() {
                out.insert(item.id.clone());
            }
            walk(&item.children, out);
        }
    }
    let mut out = std::collections::HashSet::new();
    walk(items, &mut out);
    out
}

/// Open the folders of `items` named in `ids` (a rebuilt tree keeps what was open).
pub fn keep_expanded(items: &[TreeItem], ids: &std::collections::HashSet<SharedString>) {
    for item in items {
        if ids.contains(&item.id) {
            // A clone shares the item's state.
            _ = item.clone().expanded(true);
        }
        keep_expanded(&item.children, ids);
    }
}

pub fn visible_items(all: &[TreeItem], rules: &[FolderRule]) -> Vec<TreeItem> {
    let mut items = all.to_vec();
    if rules.is_empty() {
        return items;
    }
    let mut folders = std::collections::HashSet::new();
    let mut patterns = Vec::new();
    for rule in rules {
        match rule {
            FolderRule::Folder(path) => { folders.insert(Path::new(path)); }
            FolderRule::Pattern(pattern) => patterns.extend(folder_pattern(pattern)),
        }
    }
    fn keep(item: &mut TreeItem, parent: &Path, hidden: &impl Fn(&Path) -> bool) -> bool {
        let Some(dir) = item.id.strip_prefix("dir:") else { return true; };
        let path = Path::new(dir);
        // A compact row can span several folders, any one of which may match a rule.
        if hidden(path) || path.ancestors().skip(1).take_while(|p| *p != parent && !p.as_os_str().is_empty()).any(hidden) { return false; }
        if item.children.is_empty() { return true; }
        item.children.retain_mut(|child| keep(child, path, hidden));
        !item.children.is_empty()
    }
    let hidden = |path: &Path| folders.contains(path) || patterns.iter().any(|glob| glob.is_match(path));
    items.retain_mut(|item| keep(item, Path::new(""), &hidden));
    items
}

#[cfg(test)]
mod tests {
    use super::*;
    fn dir(path: &str) -> TreeItem {
        TreeItem::new(format!("dir:{path}"), path.to_owned()).child(TreeItem::new(format!("{path}/A.kt"), "A.kt"))
    }

    #[test]
    fn section_sort_is_a_view_and_undated_repositories_follow_dated_ones() {
        let paths = ["zoo", "Beta", "alpha"].map(PathBuf::from);
        let ids = paths.iter().map(|p| (p.to_string_lossy().into_owned().into(), p.clone())).collect();
        let dates = HashMap::from([(paths[0].clone(), 100), (paths[1].clone(), 200)]);
        let ordered = |sort| {
            let mut section = RepositorySection { name: None, collapsed: false, sort, repositories: paths.iter().map(|p| {
                let name = p.display().to_string();
                TreeItem::new(name.clone(), name)
            }).collect() };
            section.sort_repositories(&ids, &dates);
            section.repositories.into_iter().map(|r| r.label.to_string()).collect::<Vec<_>>()
        };
        assert_eq!(ordered(RepoSort::Alphabetical), ["alpha", "Beta", "zoo"]);
        assert_eq!(ordered(RepoSort::LastUpdated), ["Beta", "zoo", "alpha"]);
        assert_eq!(ordered(RepoSort::Manual), ["zoo", "Beta", "alpha"]);
    }

    #[test]
    fn grouping_uses_repository_paths_and_preserves_index_navigation_and_filters() {
        let base = std::env::temp_dir().join(format!("kit-repo-groups-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        for path in ["libs/api", "apps/api", "apps/api/nested", "empty"] {
            std::fs::create_dir_all(base.join(path)).unwrap();
            if path != "empty" { std::fs::write(base.join(path).join("A.kt"), "class A").unwrap(); }
        }
        let root = base.canonicalize().unwrap();
        let members = ["libs/api", "apps/api", "apps/api/nested", "empty"].map(|p| root.join(p));
        let index = Index::build_scoped(&root, &members).unwrap();
        let tree = build(&index, &members);
        assert_eq!(tree.files.len(), 3);
        assert_eq!(tree.items.iter().find(|r| r.id == "dir:apps/api").unwrap().children.len(), 1);
        let groups = vec![crate::settings::RepoGroup { name: "Archief".into(), repos: vec![members[0].clone(), members[2].clone(), members[3].clone()], collapsed: true, ..Default::default() }];
        let mut ws = Workspace { repos: members.to_vec(), groups, ..Default::default() };
        let items = repository_sections(visible_items(&tree.items, &[FolderRule::Folder("empty".into())]), &repository_ids(&root, &ws), &ws);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].repositories[0].label, "apps/api");
        assert_eq!(items[1].name.as_deref(), Some("Archief"));
        assert!(items[1].collapsed);
        assert_eq!(items[1].repositories.len(), 2);
        assert!(items[1].repositories.iter().any(|repo| repo.ancestors(&"apps/api/nested/A.kt".into()).is_some()));
        let index = Index::build(&members[0]).unwrap();
        let single = build(&index, &members[..1]);
        ws.repos = members[..1].to_vec();
        assert_eq!(repository_sections(single.items, &repository_ids(&members[0], &ws), &ws)[0].repositories[0].label, "api");
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn wildcards_match_compact_folders_and_only_whole_components() {
        let all = ["build", "app/test/build/src", "api/build-old", "builds"].map(dir);
        for pat in ["**/build", "**/build/**", "**/build/"] {
            let shown = visible_items(&all, &[FolderRule::Pattern(pat.into())]);
            assert_eq!(shown.iter().map(|i| i.label.as_ref()).collect::<Vec<_>>(), ["api/build-old", "builds"]);
        }
        let single = folder_pattern("modules/*/cache?").unwrap();
        assert!(single.is_match("modules/api/cache1"));
        assert!(!single.is_match("modules/a/b/cache1"));
        assert!(!single.is_match("modules/api/cache11"));
        assert!(folder_pattern("[broken").is_err());
    }

    #[test]
    fn exact_folders_are_literal_and_removing_a_rule_restores_the_original_rows() {
        let top = TreeItem::new("dir:src", "src").children(vec![dir("src/[dev]"), dir("src/d"), dir("src/other/[dev]")]).expanded(true);
        let all = vec![top];
        let shown = visible_items(&all, &[FolderRule::Folder("src/[dev]".into())]);
        assert_eq!(shown[0].children.len(), 2);
        assert!(shown[0].is_expanded());
        assert_eq!(visible_items(&all, &[])[0].children.len(), 3);
    }
}
