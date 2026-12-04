//! Folder tree for the sidebar, built from the indexed files.

use gpui_kit::component::tree::TreeItem;
use kit_index::Index;
use std::collections::BTreeMap;

#[derive(Default)]
struct Dir {
    dirs: BTreeMap<String, Dir>,
    files: Vec<(String, String)>, // (label, id)
}

/// Tree items: folders first, then files; ids are root-relative paths.
pub fn build(index: &Index) -> Vec<TreeItem> {
    let mut root = Dir::default();
    for f in &index.files {
        let path = f.path.to_string_lossy();
        let mut parts: Vec<&str> = path.split('/').collect();
        let file = parts.pop().unwrap_or_default().to_string();
        let mut d = &mut root;
        for p in parts {
            d = d.dirs.entry(p.to_string()).or_default();
        }
        d.files.push((file, path.to_string()));
    }
    to_items(&root, "")
}

fn to_items(d: &Dir, prefix: &str) -> Vec<TreeItem> {
    let mut out = Vec::new();
    for (name, sub) in &d.dirs {
        // Collapse single-child folder chains: src/main/kotlin/be/marcando → one row.
        let mut label = name.clone();
        let mut path = format!("{prefix}{name}");
        let mut cur = sub;
        while cur.files.is_empty() && cur.dirs.len() == 1 {
            let (n, s) = cur.dirs.iter().next().unwrap();
            label = format!("{label}/{n}");
            path = format!("{path}/{n}");
            cur = s;
        }
        out.push(TreeItem::new(format!("dir:{path}"), label).children(to_items(cur, &format!("{path}/"))));
    }
    let mut files = d.files.clone();
    files.sort();
    for (label, id) in files {
        out.push(TreeItem::new(id, label));
    }
    out
}
