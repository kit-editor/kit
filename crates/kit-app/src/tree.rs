//! Folder tree for the sidebar, built from the indexed files, IntelliJ style: modules,
//! source roots and dotted packages, each with its icon.

use crate::icons;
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

pub fn build(index: &Index) -> Tree {
    let mut root = Dir::default();
    for (fid, f) in index.files.iter().enumerate() {
        let path = f.path.to_string_lossy();
        let mut parts: Vec<&str> = path.split('/').collect();
        let file = parts.pop().unwrap_or_default().to_string();
        let mut d = &mut root;
        for p in parts {
            d = d.dirs.entry(p.to_string()).or_default();
        }
        d.files.push((file, path.to_string(), fid as FileId));
    }
    let mut tree = Tree { items: Vec::new(), icons: HashMap::new(), files: HashMap::new() };
    tree.items = to_items(index, &root, "", false, &mut tree);
    tree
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
