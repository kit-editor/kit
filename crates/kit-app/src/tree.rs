//! Folder tree for the sidebar, built from the indexed files, IntelliJ style: modules,
//! source roots and dotted packages, each with its icon.

use crate::{icons, settings::{FolderRule, RepoSort, Workspace}};
use crate::workspace_order::WorkspaceRow;
use globset::{GlobBuilder, GlobMatcher};
use std::path::{Path, PathBuf};
use gpui_kit::{Context, ScrollStrategy, SharedString};
use gpui_kit::component::tree::{TreeItem, TreeState};
use kit_index::{FileId, Index};
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Default)]
struct Dir {
    dirs: BTreeMap<String, Dir>,
    files: Vec<(String, String, Option<FileId>)>, // (label, id, indexed file)
}

#[derive(Default)]
pub struct Tree {
    pub items: Vec<TreeItem>,
    /// Tree item id → icon name.
    pub icons: HashMap<SharedString, &'static str>,
    /// Tree item id (root-relative path) → file.
    pub files: HashMap<SharedString, FileId>,
    /// Top-level row → folder whose changes it summarizes. A compact row starts at its first folder.
    pub top_level_folders: HashMap<SharedString, PathBuf>,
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

/// Tree rows and breadcrumbs use the same slash-separated IDs on both platforms.
pub fn path_id(path: &Path) -> String {
    let value = path.to_string_lossy();
    if cfg!(windows) { value.replace('\\', "/") } else { value.into_owned() }
}

/// The row represents a test folder or something inside it. Use the full path,
/// including folders compacted into a single row and files in the Packages view.
pub fn in_test_folder(id: &str) -> bool {
    if id.starts_with("package:") { return false; }
    let folder = match id.strip_prefix("dir:") {
        Some(dir) => Path::new(dir),
        None => Path::new(id).parent().unwrap_or(Path::new("")),
    };
    folder.iter().any(|part| matches!(part.to_str(), Some("test" | "tests" | "testFixtures" | "integrationTest" | "integrationTests" | "androidTest" | "__tests__")))
}

pub fn build(index: &Index, members: &[PathBuf]) -> Tree {
    let paths = index.files.iter().enumerate().filter(|(_, file)| !file.gone)
        .map(|(id, file)| (file.path.as_path(), Some(id as FileId)));
    build_paths(index, members, paths, true, &|path, in_source| {
        if in_source { return None; }
        source_root(path).or_else(|| is_module(index, path).then_some("module"))
    })
}

/// Build from the Git snapshot, including paths the source index cannot supply.
/// Reuse the workspace's folder boundaries and icons without probing the working tree.
pub fn build_changed(index: &Index, members: &[PathBuf], workspace: &Tree, changes: &crate::git::TreeStatuses) -> Tree {
    let paths = changes.files.iter().filter_map(|(absolute, status)| {
        let relative = absolute.strip_prefix(&index.root).ok()?;
        let file = if *status == crate::git::Status::Deleted { None } else {
            workspace.files.get(path_id(relative).as_str()).copied()
        };
        Some((relative, file))
    });
    build_paths(index, members, paths, false, &|path, in_source| {
        workspace.icons.get(format!("dir:{path}").as_str()).copied()
            .or_else(|| if in_source { None } else { source_root(path) })
    })
}

fn build_paths<'a>(
    index: &Index, members: &[PathBuf], paths: impl Iterator<Item = (&'a Path, Option<FileId>)>,
    include_empty_repos: bool, folder_icon: &impl Fn(&str, bool) -> Option<&'static str>,
) -> Tree {
    let mut root = Dir::default();
    let mut repos = BTreeMap::new();
    for member in members {
        if let Ok(relative) = dunce::simplified(member).strip_prefix(dunce::simplified(&index.root)) {
            repos.insert(relative, Dir::default());
        }
    }
    for (path, file) in paths {
        // Nested workspace members own their files independently of their parent repo.
        let owner = if repos.is_empty() { None } else { path.ancestors().skip(1).find(|p| repos.contains_key(p)) };
        let (mut d, relative) = match owner {
            Some(repo) => (repos.get_mut(repo).unwrap(), path.strip_prefix(repo).unwrap()),
            None => (&mut root, path),
        };
        for part in relative.parent().into_iter().flat_map(Path::iter) {
            d = d.dirs.entry(part.to_string_lossy().into_owned()).or_default();
        }
        let name = relative.file_name().unwrap_or_default().to_string_lossy().into_owned();
        d.files.push((name, path_id(path), file));
    }
    let mut tree = Tree::default();
    tree.items = to_items(index, &root, "", false, Some(&index.root), folder_icon, &mut tree);
    for (repo, dir) in repos {
        if !include_empty_repos && dir.dirs.is_empty() && dir.files.is_empty() { continue; }
        let relative = path_id(repo);
        let prefix = if relative.is_empty() { String::new() } else { format!("{relative}/") };
        let full = index.root.join(repo);
        let children = to_items(index, &dir, &prefix, false, Some(&full), folder_icon, &mut tree);
        let id: SharedString = format!("dir:{relative}").into();
        let basename = full.file_name();
        let ambiguous = members.iter().filter(|m| m.file_name() == basename).count() > 1;
        let label = if ambiguous { relative } else { basename.unwrap_or_default().to_string_lossy().into_owned() };
        tree.icons.insert(id.clone(), "module");
        tree.top_level_folders.insert(id.clone(), full);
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
        let canonical = dunce::canonicalize(path).unwrap_or_else(|_| path.clone());
        let rel = dunce::simplified(&canonical).strip_prefix(dunce::simplified(root)).ok()?;
        Some((format!("dir:{}", path_id(rel)).into(), path.clone()))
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

fn to_items(index: &Index, d: &Dir, prefix: &str, in_source: bool, top_level: Option<&Path>,
            folder_icon: &impl Fn(&str, bool) -> Option<&'static str>, tree: &mut Tree) -> Vec<TreeItem> {
    let mut out = Vec::new();
    for (name, sub) in &d.dirs {
        let mut label = name.clone();
        let mut path = format!("{prefix}{name}");
        let mut cur = sub;
        let mut boundary = folder_icon(&path, in_source);
        // Collapse single-child chains (IntelliJ "compact middle packages"), but stop at a
        // source root so `src/main/kotlin` and the package below it stay separate rows.
        while boundary.is_none() && cur.files.is_empty() && cur.dirs.len() == 1 {
            let (n, s) = cur.dirs.iter().next().unwrap();
            label = if in_source { format!("{label}.{n}") } else { format!("{label}/{n}") };
            path = format!("{path}/{n}");
            cur = s;
            boundary = folder_icon(&path, in_source);
        }
        let icon = boundary.unwrap_or(if in_source { "package" } else { "folder" });
        let id: SharedString = format!("dir:{path}").into();
        tree.icons.insert(id.clone(), icon);
        if let Some(root) = top_level {
            tree.top_level_folders.insert(id.clone(), root.join(name));
        }
        let in_source = in_source || matches!(icon, "sourceRoot" | "testRoot" | "resourcesRoot");
        let children = to_items(index, cur, &format!("{path}/"), in_source, None, folder_icon, tree);
        out.push(TreeItem::new(id, label).children(children));
    }
    let mut files = d.files.clone();
    files.sort();
    for (mut label, id, file) in files {
        let id: SharedString = id.into();
        let icon = if let Some(fid) = file {
            let icon = icons::file_icon(index, fid);
            // A file representing a single class is shown as that class.
            if !matches!(icon, "kotlin" | "kotlinScript" | "kotlinGradleScript" | "java" | "typeScript" | "vue")
                && let Some(dot) = label.rfind('.') { label.truncate(dot); }
            tree.files.insert(id.clone(), fid);
            icon
        } else {
            icons::ext_icon(Path::new(id.as_ref()))
        };
        tree.icons.insert(id.clone(), icon);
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

/// Changed paths can appear or disappear as Git status refreshes. Existing
/// folders keep their expansion, while new folders reveal their changed files.
pub fn keep_changed_expansion(items: &[TreeItem], previous: &[TreeItem]) {
    fn collect(items: &[TreeItem], states: &mut HashMap<SharedString, bool>) {
        for item in items.iter().filter(|item| item.is_folder()) {
            states.insert(item.id.clone(), item.is_expanded());
            collect(&item.children, states);
        }
    }
    fn apply(items: &[TreeItem], states: &HashMap<SharedString, bool>) {
        for item in items.iter().filter(|item| item.is_folder()) {
            _ = item.clone().expanded(states.get(&item.id).copied().unwrap_or(true));
            apply(&item.children, states);
        }
    }
    let mut states = HashMap::new();
    collect(previous, &mut states);
    apply(items, &states);
}

/// Change the expansion of selected subtrees (or the entire tree when targets is None).
/// Consume each clone rather than cloning a subtree again for each folder.
fn set_expansion(mut item: TreeItem, targets: Option<&HashSet<SharedString>>, expanded: bool) -> TreeItem {
    let targets = targets.filter(|ids| !ids.contains(&item.id));
    if !item.is_folder() { return item; }
    item.children = item.children.into_iter().map(|child| set_expansion(child, targets, expanded)).collect();
    if targets.is_none() { item.expanded(expanded) } else { item }
}

fn tree_roots(state: &TreeState) -> impl Iterator<Item = TreeItem> + '_ {
    (0..).map_while(|ix| state.entry(ix)).filter(|entry| entry.is_root()).map(|entry| entry.item().clone())
}

pub fn expand_selected(state: &mut TreeState, ids: &HashSet<SharedString>, cx: &mut Context<TreeState>) {
    if !(0..).map_while(|ix| state.entry(ix)).any(|entry| entry.is_folder() && ids.contains(&entry.item().id)) { return; }
    let primary = state.selected_item().map(|item| item.id.clone());
    let items: Vec<_> = tree_roots(state).map(|item| set_expansion(item, Some(ids), true)).collect();
    state.set_items(items, cx);
    state.set_selected_index(primary.and_then(|id| state.index_of(&id)), cx);
}

pub fn collapse_all(state: &mut TreeState, cx: &mut Context<TreeState>) {
    // Keep the selected root visible even if the selected file or folder becomes hidden.
    let selected_root = state.selected_index().and_then(|ix| {
        (0..=ix).rev().filter_map(|ix| state.entry(ix)).find(|entry| entry.is_root())
            .map(|entry| entry.item().id.clone())
    });
    let items: Vec<_> = tree_roots(state).map(|item| set_expansion(item, None, false)).collect();
    state.set_items(items, cx);
    let selected = selected_root.and_then(|id| state.index_of(&id));
    state.set_selected_index(selected, cx);
    if let Some(ix) = selected { state.scroll_to_item(ix, ScrollStrategy::Nearest); }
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

/// Retain matching files and their ancestors.
pub fn matching_files(
    items: Vec<TreeItem>,
    matches_file: &impl Fn(&SharedString) -> bool,
) -> Vec<TreeItem> {
    items.into_iter().filter_map(|mut item| {
        if item.id.starts_with("dir:") {
            item.children = matching_files(item.children, matches_file);
            (!item.children.is_empty()).then_some(item)
        } else {
            matches_file(&item.id).then_some(item)
        }
    }).collect()
}

/// Flat, dotted JVM packages (from the declaration, not the folder name) and
/// containing directories for other languages. Keep the outer repository rows.
pub fn package_items(items: Vec<TreeItem>, index: &Index, files: &HashMap<SharedString, FileId>, repos: &HashMap<SharedString, PathBuf>) -> Vec<TreeItem> {
    fn collect(items: Vec<TreeItem>, scope: &str, index: &Index, files: &HashMap<SharedString, FileId>, groups: &mut BTreeMap<String, Vec<TreeItem>>) {
        for item in items {
            if let Some(file) = files.get(&item.id) {
                let f = &index.files[*file as usize];
                let label = if f.lang.is_jvm() && !f.package.is_empty() {
                    f.package.to_string()
                } else if f.lang.is_jvm() {
                    crate::t("Default package").to_string()
                } else {
                    let relative = f.path.strip_prefix(scope).unwrap_or(&f.path);
                    relative.parent().filter(|p| !p.as_os_str().is_empty()).map_or_else(|| crate::t("Project root").to_string(), |p| path_id(p).replace('/', "."))
                };
                groups.entry(label).or_default().push(item);
            } else {
                collect(item.children, scope, index, files, groups);
            }
        }
    }
    let group = |items, scope: &str| {
        let mut groups = BTreeMap::new();
        collect(items, scope, index, files, &mut groups);
        groups.into_iter().map(|(name, mut files)| {
            files.sort_by(|a, b| a.label.cmp(&b.label).then(a.id.cmp(&b.id)));
            // Classes with the same name can exist in different source sets or modules.
            let mut counts = HashMap::new();
            for file in &files { *counts.entry(file.label.clone()).or_insert(0u32) += 1; }
            for file in &mut files {
                if counts[&file.label] > 1 {
                    let path = Path::new(file.id.as_ref());
                    let relative = path.strip_prefix(scope).unwrap_or(path);
                    file.label = format!("{} — {}", file.label, relative.display()).into();
                }
            }
            TreeItem::new(format!("package:{scope}/{name}"), name).children(files)
        }).collect::<Vec<_>>()
    };
    let (repositories, loose): (Vec<_>, Vec<_>) = items.into_iter().partition(|item| repos.contains_key(&item.id));
    let mut out = group(loose, "");
    for mut repo in repositories {
        let scope = repo.id.strip_prefix("dir:").unwrap_or_default();
        repo.children = group(repo.children, scope);
        if !repo.children.is_empty() { out.push(repo); }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    fn dir(path: &str) -> TreeItem {
        TreeItem::new(format!("dir:{path}"), path.to_owned()).child(TreeItem::new(format!("{path}/A.kt"), "A.kt"))
    }

    #[test]
    fn expand_selected_is_recursive_and_leaves_other_branches_unchanged() {
        let selected = TreeItem::new("selected", "Selected").child(dir("selected/deep"));
        let sibling = dir("sibling");
        let root = TreeItem::new("root", "Root").children([selected.clone(), sibling.clone()]).expanded(true);

        let result = set_expansion(root, Some(&HashSet::from([selected.id.clone()])), true);
        assert!(result.is_expanded());
        assert!(selected.is_expanded());
        assert!(selected.children[0].is_expanded());
        assert!(!selected.children[0].children[0].is_expanded());
        assert!(!sibling.is_expanded());
    }

    #[test]
    fn expand_multiple_selected_subtrees_leaves_unselected_siblings_closed() {
        let a = TreeItem::new("a", "A").child(dir("a/deep"));
        let b = TreeItem::new("b", "B").child(dir("b/deep"));
        let untouched = dir("untouched");
        let root = TreeItem::new("root", "Root").children([a.clone(), b.clone(), untouched.clone()]).expanded(true);
        let ids = HashSet::from([a.id.clone(), b.id.clone()]);
        set_expansion(root, Some(&ids), true);
        assert!(a.is_expanded() && a.children[0].is_expanded());
        assert!(b.is_expanded() && b.children[0].is_expanded());
        assert!(!untouched.is_expanded());
    }

    #[test]
    fn collapse_all_also_resets_hidden_descendants() {
        let deep = dir("deep").expanded(true);
        let closed = TreeItem::new("closed", "Closed").child(deep.clone());
        let open = dir("open").expanded(true);
        let root = TreeItem::new("root", "Root").children([closed, open.clone()]).expanded(true);

        let result = set_expansion(root, None, false);
        assert!(expanded_ids(&[result]).is_empty());
        assert!(!deep.is_expanded());
        assert!(!open.is_expanded());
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
    fn compact_top_level_rows_summarize_the_whole_folder_in_projects_and_workspaces() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let module = root.join("awen-graph");
        let package = module.join("src/main/kotlin/be/example");
        std::fs::create_dir_all(&package).unwrap();
        std::fs::write(package.join("Graph.kt"), "package be.example\nclass Graph").unwrap();
        let index = Index::build(&root).unwrap();
        let compact: SharedString = "dir:awen-graph/src/main/kotlin".into();
        let project = build(&index, &[]);
        assert_eq!(project.top_level_folders, [(compact.clone(), module.clone())].into());
        let workspace = build(&index, std::slice::from_ref(&root));
        assert_eq!(workspace.top_level_folders, [(compact, module), ("dir:".into(), root)].into());
    }

    #[test]
    fn grouping_uses_repository_paths_and_preserves_index_navigation_and_filters() {
        let base = std::env::temp_dir().join(format!("kit-repo-groups-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        for path in ["libs/api", "apps/api", "apps/api/nested", "empty"] {
            std::fs::create_dir_all(base.join(path)).unwrap();
            if path != "empty" { std::fs::write(base.join(path).join("A.kt"), "class A").unwrap(); }
        }
        let root = dunce::canonicalize(&base).unwrap();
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
    fn alternate_views_keep_file_ids_and_respect_hidden_folders() {
        let base = std::env::temp_dir().join(format!("kit-file-views-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&base);
        for (path, source) in [
            ("src/main/kotlin/elsewhere/A.kt", "package org.example\nclass A"),
            ("src/test/kotlin/elsewhere/ATest.kt", "package org.example\nclass ATest"),
            ("src/hidden/Hidden.kt", "package org.example\nclass Hidden"),
            ("web/components/A.vue", "<template><div /></template>"),
        ] {
            let path = base.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, source).unwrap();
        }
        let index = Index::build(&base).unwrap();
        let tree = build(&index, &[]);
        let visible = visible_items(&tree.items, &[FolderRule::Folder("src/hidden".into())]);
        let packages = package_items(visible.clone(), &index, &tree.files, &HashMap::new());
        let jvm = packages.iter().find(|p| p.label == "org.example").unwrap();
        assert_eq!(jvm.children.len(), 2);
        assert!(jvm.ancestors(&"src/main/kotlin/elsewhere/A.kt".into()).is_some());
        assert!(packages.iter().any(|p| p.label == "web.components"));
        let classifier = crate::change_groups::Classifier::new(&Default::default());
        let tests = matching_files(visible, &|id| classifier.is_test(id));
        assert_eq!(tests.len(), 1);
        assert!(tests[0].ancestors(&"src/test/kotlin/elsewhere/ATest.kt".into()).is_some());
        assert!(tests[0].ancestors(&"src/main/kotlin/elsewhere/A.kt".into()).is_none());
        std::fs::remove_dir_all(base).unwrap();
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
