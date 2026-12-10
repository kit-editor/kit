//! kit-index: native code index for Kotlin, Java, C#, TypeScript and Vue.
//!
//! Tree-sitter extracts declarations, imports and supertypes per file. A heuristic
//! resolver (imports → same package → wildcard → global name) answers
//! go-to-definition, implementations and find-usages queries.

mod extract;
mod resolve;
mod search;

pub use resolve::{Conf, FileCtx, Resolution, Target, Usage, UsageKind};

use rayon::prelude::*;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Lang {
    Kotlin,
    Java,
    CSharp,
    TypeScript,
    Tsx,
    Vue,
}

impl Lang {
    pub fn from_path(p: &Path) -> Option<Lang> {
        match p.extension()?.to_str()? {
            "kt" | "kts" => Some(Lang::Kotlin),
            "java" => Some(Lang::Java),
            ext if ext.eq_ignore_ascii_case("cs") => Some(Lang::CSharp),
            "ts" | "mts" | "cts" => Some(Lang::TypeScript),
            "tsx" => Some(Lang::Tsx),
            "vue" => Some(Lang::Vue),
            _ => None,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Lang::Kotlin => "kotlin",
            Lang::Java => "java",
            Lang::CSharp => "csharp",
            Lang::TypeScript => "typescript",
            Lang::Tsx => "tsx",
            Lang::Vue => "vue",
        }
    }
    pub fn is_jvm(self) -> bool {
        matches!(self, Lang::Kotlin | Lang::Java)
    }

    fn is_typescript(self) -> bool {
        matches!(self, Lang::TypeScript | Lang::Tsx | Lang::Vue)
    }

    fn shares_symbols(self, other: Self) -> bool {
        self == other || (self.is_jvm() && other.is_jvm()) || (self.is_typescript() && other.is_typescript())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeclKind {
    Class,
    Struct,
    Record,
    Delegate,
    Interface,
    Object,
    Enum,
    Annotation,
    TypeAlias,
    Component,
    Function,
    Property,
    EnumEntry,
}

impl DeclKind {
    pub fn is_type(self) -> bool {
        matches!(
            self,
            DeclKind::Class
                | DeclKind::Struct
                | DeclKind::Record
                | DeclKind::Delegate
                | DeclKind::Interface
                | DeclKind::Object
                | DeclKind::Enum
                | DeclKind::Annotation
                | DeclKind::TypeAlias
                | DeclKind::Component
        )
    }
    pub fn label(self) -> &'static str {
        match self {
            DeclKind::Class => "class",
            DeclKind::Struct => "struct",
            DeclKind::Record => "record",
            DeclKind::Delegate => "delegate",
            DeclKind::Interface => "interface",
            DeclKind::Object => "object",
            DeclKind::Enum => "enum",
            DeclKind::Annotation => "annotation",
            DeclKind::TypeAlias => "typealias",
            DeclKind::Component => "component",
            DeclKind::Function => "fun",
            DeclKind::Property => "val",
            DeclKind::EnumEntry => "entry",
        }
    }
}

pub type DeclId = u32;
pub type FileId = u32;

#[derive(Debug, Clone)]
pub struct Decl {
    pub name: Box<str>,
    pub fqn: Box<str>,
    pub kind: DeclKind,
    pub file: FileId,
    /// 0-based
    pub line: u32,
    pub col: u32,
    pub end_line: u32,
    pub container: Option<DeclId>,
    /// Raw supertype names as written (types) or aliased type (typealias).
    pub supertypes: Vec<Box<str>>,
    /// Declared type of a property / return type of a function.
    pub type_ref: Option<Box<str>>,
}

#[derive(Debug, Clone)]
pub struct Import {
    /// Kotlin/Java/C#: qualified name (or namespace for wildcard). TS: module specifier.
    pub target: Box<str>,
    /// Local binding name; "*" for wildcard imports.
    pub local: Box<str>,
    /// Name in the target module ("default" / "*" for TS default / namespace imports).
    pub imported: Box<str>,
}

#[derive(Debug, Clone)]
pub struct FileInfo {
    pub path: PathBuf,
    pub lang: Lang,
    pub package: Box<str>,
    pub imports: Vec<Import>,
    pub decls: std::ops::Range<DeclId>,
    pub lines: u32,
    pub bytes: u32,
    pub error_nodes: u32,
    /// Deleted (or unreadable) since an earlier build: kept so file ids stay put.
    pub gone: bool,
}

#[derive(Debug, Default, Clone)]
pub struct LangStats {
    pub files: usize,
    pub lines: u64,
    pub decls: usize,
    pub files_with_errors: usize,
    pub error_nodes: u64,
}

#[derive(Debug, Default)]
pub struct BuildStats {
    pub walk: Duration,
    pub parse: Duration,
    pub link: Duration,
    pub per_lang: Vec<(Lang, LangStats)>,
}

pub struct Index {
    pub root: PathBuf,
    pub files: Vec<FileInfo>,
    pub decls: Vec<Decl>,
    pub by_name: HashMap<Box<str>, Vec<DeclId>>,
    pub by_fqn: HashMap<Box<str>, Vec<DeclId>>,
    /// Resolved supertypes per decl.
    pub supers: Vec<Vec<DeclId>>,
    /// Direct subtypes per decl.
    pub subtypes: HashMap<DeclId, Vec<DeclId>>,
    /// Identifier → files containing it (word index for find usages).
    pub words: HashMap<Box<str>, Vec<FileId>>,
    pub stats: BuildStats,
}

const SKIP_DIRS: &[&str] = &[
    "node_modules",
    "build",
    "dist",
    "out",
    "target",
    ".gradle",
    ".idea",
    ".git",
    ".nuxt",
    ".output",
    "generated",
];

/// Dependency, build and metadata directories excluded from recursive project work.
pub fn is_skipped_dir(name: &std::ffi::OsStr) -> bool {
    name.to_str().is_some_and(|n| SKIP_DIRS.contains(&n))
}

/// Whether a change to `path` can change an index: a source file outside the skipped
/// and hidden folders.
pub fn indexable(path: &Path) -> bool {
    Lang::from_path(path).is_some()
        && path.components().all(|c| c.as_os_str().to_str().is_none_or(|n| !SKIP_DIRS.contains(&n) && !(n.starts_with('.') && n.len() > 1 && n != "..")))
}

pub fn walk(root: &Path) -> Vec<PathBuf> {
    let (tx, rx) = std::sync::mpsc::channel();
    ignore::WalkBuilder::new(root)
        .hidden(true)
        .filter_entry(move |e| {
            let is_dir = e.file_type().is_some_and(|t| t.is_dir());
            if !is_dir {
                return true;
            }
            if is_skipped_dir(e.file_name()) {
                return false;
            }
            // A nested linked git worktree (`.git` is a file) is a different checkout of
            // some repo: never mix it into this index. Open it as its own workspace.
            !(e.depth() > 0 && e.path().join(".git").is_file())
        })
        .build_parallel()
        .run(|| {
            let tx = tx.clone();
            Box::new(move |entry| {
                if let Ok(e) = entry {
                    if e.file_type().is_some_and(|t| t.is_file()) && Lang::from_path(e.path()).is_some() {
                        let _ = tx.send(e.into_path());
                    }
                }
                ignore::WalkState::Continue
            })
        });
    drop(tx);
    let mut files: Vec<PathBuf> = rx.into_iter().collect();
    files.sort();
    files
}

impl Index {
    pub fn build(root: &Path) -> anyhow::Result<Index> {
        Self::build_scoped(root, &[])
    }

    /// Index only the `members` folders under `root` (all of `root` when empty); paths stay
    /// relative to `root`, so several repos share one index and resolve across each other.
    pub fn build_scoped(root: &Path, members: &[PathBuf]) -> anyhow::Result<Index> {
        Self::build_from(root, members, None)
    }

    /// The same folders indexed again. A file keeps its id; a deleted one stays as a
    /// `gone` entry, new ones come after.
    pub fn rebuild(&self, members: &[PathBuf]) -> anyhow::Result<Index> {
        Self::build_from(&self.root, members, Some(self))
    }

    fn build_from(root: &Path, members: &[PathBuf], previous: Option<&Index>) -> anyhow::Result<Index> {
        let root = root.canonicalize()?;
        let t0 = Instant::now();
        let paths = if members.is_empty() {
            walk(&root)
        } else {
            let mut paths: Vec<PathBuf> = members.iter().filter_map(|m| m.canonicalize().ok()).filter(|m| m.starts_with(&root)).flat_map(|m| walk(&m)).collect();
            paths.sort();
            paths.dedup();
            paths
        };
        let mut rels: Vec<PathBuf> = paths.iter().map(|p| p.strip_prefix(&root).unwrap_or(p).to_path_buf()).collect();
        if let Some(previous) = previous {
            let known: std::collections::HashSet<&PathBuf> = previous.files.iter().map(|f| &f.path).collect();
            let fresh: Vec<PathBuf> = rels.into_iter().filter(|p| !known.contains(p)).collect();
            rels = previous.files.iter().map(|f| f.path.clone()).chain(fresh).collect();
        }
        let walk_t = t0.elapsed();

        let t1 = Instant::now();
        let results: Vec<extract::FileResult> = rels
            .into_par_iter()
            .filter_map(|rel| {
                let lang = Lang::from_path(&rel)?;
                Some(match std::fs::read_to_string(root.join(&rel)) {
                    Ok(src) => extract::extract_file(rel, lang, &src),
                    Err(_) => extract::FileResult::gone(rel, lang),
                })
            })
            .collect();
        let parse_t = t1.elapsed();

        let t2 = Instant::now();
        let mut files = Vec::with_capacity(results.len());
        let mut decls: Vec<Decl> = Vec::new();
        let mut words: HashMap<Box<str>, Vec<FileId>> = HashMap::new();
        for (fid, r) in results.into_iter().enumerate() {
            let fid = fid as FileId;
            let base = decls.len() as DeclId;
            for d in r.decls {
                decls.push(Decl {
                    name: d.name,
                    fqn: d.fqn,
                    kind: d.kind,
                    file: fid,
                    line: d.line,
                    col: d.col,
                    end_line: d.end_line,
                    container: d.container.map(|c| base + c as DeclId),
                    supertypes: d.supertypes,
                    type_ref: d.type_ref,
                });
            }
            for w in r.words {
                words.entry(w).or_default().push(fid);
            }
            files.push(FileInfo {
                path: r.path,
                lang: r.lang,
                package: r.package,
                imports: r.imports,
                decls: base..decls.len() as DeclId,
                lines: r.lines,
                bytes: r.bytes,
                error_nodes: r.error_nodes,
                gone: r.gone,
            });
        }
        let mut by_name: HashMap<Box<str>, Vec<DeclId>> = HashMap::new();
        let mut by_fqn: HashMap<Box<str>, Vec<DeclId>> = HashMap::new();
        for (i, d) in decls.iter().enumerate() {
            by_name.entry(d.name.clone()).or_default().push(i as DeclId);
            by_fqn.entry(d.fqn.clone()).or_default().push(i as DeclId);
        }
        let mut idx = Index {
            root,
            files,
            decls,
            by_name,
            by_fqn,
            supers: Vec::new(),
            subtypes: HashMap::new(),
            words,
            stats: BuildStats::default(),
        };
        // Resolve supertypes (parallel, read-only), then invert.
        let supers: Vec<Vec<DeclId>> = (0..idx.decls.len())
            .into_par_iter()
            .map(|i| {
                let d = &idx.decls[i];
                if !d.kind.is_type() || d.kind == DeclKind::TypeAlias {
                    return Vec::new();
                }
                let scope = if idx.files[d.file as usize].lang == Lang::CSharp { Some(i as DeclId) } else { d.container };
                d.supertypes
                    .iter()
                    .flat_map(|s| idx.resolve_type_name(d.file, s, scope).0)
                    .filter(|&s| s as usize != i)
                    .collect()
            })
            .collect();
        for (i, ss) in supers.iter().enumerate() {
            for &s in ss {
                idx.subtypes.entry(s).or_default().push(i as DeclId);
            }
        }
        idx.supers = supers;
        let link_t = t2.elapsed();

        let mut per: HashMap<Lang, LangStats> = HashMap::new();
        for f in &idx.files {
            let s = per.entry(f.lang).or_default();
            s.files += 1;
            s.lines += f.lines as u64;
            s.decls += f.decls.len();
            s.error_nodes += f.error_nodes as u64;
            if f.error_nodes > 0 {
                s.files_with_errors += 1;
            }
        }
        let mut per_lang: Vec<_> = per.into_iter().collect();
        per_lang.sort_by_key(|(_, s)| std::cmp::Reverse(s.files));
        idx.stats = BuildStats { walk: walk_t, parse: parse_t, link: link_t, per_lang };
        Ok(idx)
    }

    pub fn file_by_path(&self, rel: &Path) -> Option<FileId> {
        self.files.iter().position(|f| f.path == rel && !f.gone).map(|i| i as FileId)
    }

    pub fn abs_path(&self, file: FileId) -> PathBuf {
        self.root.join(&self.files[file as usize].path)
    }

    pub fn decl(&self, id: DeclId) -> &Decl {
        &self.decls[id as usize]
    }

    /// Short human location: `path:line`.
    pub fn loc(&self, id: DeclId) -> String {
        let d = self.decl(id);
        format!("{}:{}", self.files[d.file as usize].path.display(), d.line + 1)
    }

    /// All transitive subtypes (implementations) of a type.
    pub fn implementations(&self, ty: DeclId) -> Vec<(DeclId, u32)> {
        let mut out = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let mut q = std::collections::VecDeque::from([(ty, 0u32)]);
        while let Some((t, depth)) = q.pop_front() {
            for &s in self.subtypes.get(&t).map(|v| v.as_slice()).unwrap_or(&[]) {
                if seen.insert(s) {
                    out.push((s, depth + 1));
                    q.push_back((s, depth + 1));
                }
            }
        }
        out
    }

    /// Overrides of a member function in subtypes of its container.
    pub fn overrides(&self, member: DeclId) -> Vec<DeclId> {
        let d = self.decl(member);
        let Some(c) = d.container else { return Vec::new() };
        self.implementations(c)
            .into_iter()
            .flat_map(|(sub, _)| {
                let key = format!("{}.{}", self.decl(sub).fqn, d.name);
                self.fqn(d.file, &key)
            })
            .collect()
    }

    /// Resolve a name or FQN typed by the user to declarations.
    pub fn lookup(&self, q: &str) -> Vec<DeclId> {
        if let Some(v) = self.by_fqn.get(q) {
            return v.clone();
        }
        let mut v = self.by_name.get(q).cloned().unwrap_or_default();
        v.sort_by_key(|&d| (!self.decl(d).kind.is_type(), self.decl(d).fqn.len()));
        v
    }

    pub fn approx_heap_bytes(&self) -> usize {
        let decls: usize = self
            .decls
            .iter()
            .map(|d| {
                std::mem::size_of::<Decl>()
                    + d.name.len()
                    + d.fqn.len()
                    + d.supertypes.iter().map(|s| s.len() + 16).sum::<usize>()
                    + d.type_ref.as_ref().map_or(0, |t| t.len())
            })
            .sum();
        let words: usize = self.words.iter().map(|(k, v)| k.len() + 48 + v.len() * 4).sum();
        let maps = (self.by_name.len() + self.by_fqn.len()) * 64 + self.decls.len() * 8;
        decls + words + maps
    }
}

pub use extract::count_errors;
pub use search::{fuzzy, fuzzy_files, Scope};

/// The Kotlin grammar kit-index is built with.
pub fn kotlin_language() -> tree_sitter::Language {
    extract::language(Lang::Kotlin)
}

#[cfg(test)]
mod scoped_tests {
    use super::*;

    #[test]
    fn file_usages_include_all_top_level_declarations() {
        let root = std::env::temp_dir().join(format!("kit-file-usages-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("Api.kt"), "package demo\nclass Api\nclass Other\n").unwrap();
        std::fs::write(root.join("Client.kt"), "package demo\nval api = Api()\nval other = Other()\n").unwrap();
        let index = Index::build(&root).unwrap();
        let api = index.file_by_path(Path::new("Api.kt")).unwrap();
        let client = index.file_by_path(Path::new("Client.kt")).unwrap();
        let found = index.file_usages(api);
        assert!(found.iter().any(|u| u.file == client && u.line == 1 && u.kind != UsageKind::Import));
        assert!(found.iter().any(|u| u.file == client && u.line == 2 && u.kind != UsageKind::Import));
        let mut positions: Vec<_> = found.iter().map(|u| (u.file, u.line, u.col)).collect();
        positions.sort_unstable();
        positions.dedup();
        assert_eq!(positions.len(), found.len());
        _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_rebuild_keeps_file_ids_and_sees_new_and_deleted_files() {
        let root = std::env::temp_dir().join(format!("kit-rebuild-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("A.kt"), "class A\n").unwrap();
        std::fs::write(root.join("C.kt"), "class C\n").unwrap();
        let before = Index::build(&root).unwrap();
        let c = before.file_by_path(Path::new("C.kt")).unwrap();

        std::fs::remove_file(root.join("A.kt")).unwrap();
        std::fs::write(root.join("B.kt"), "class B : C()\n").unwrap();
        let after = before.rebuild(&[]).unwrap();
        assert_eq!(after.file_by_path(Path::new("C.kt")), Some(c));
        assert_eq!(after.file_by_path(Path::new("A.kt")), None);
        assert!(after.lookup("A").is_empty());
        let b = after.lookup("B")[0];
        assert_eq!(after.decl(b).file as usize, 2, "a new file comes after the known ones");
        assert_eq!(after.implementations(after.lookup("C")[0]).len(), 1);
        let files: Vec<u32> = crate::fuzzy_files(&after, "kt", 10).into_iter().map(|(f, _)| f).collect();
        assert!(!files.contains(&(before.file_by_path(Path::new("A.kt")).unwrap())), "a deleted file is not offered");
        _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_workspace_indexes_only_its_repos_and_resolves_across_them() {
        let root = std::env::temp_dir().join(format!("kit-scoped-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&root);
        for (file, src) in [
            ("lib/src/Base.kt", "package shared\nopen class Base\n"),
            ("app/src/Impl.kt", "package app\nimport shared.Base\nclass Impl : Base()\n"),
            ("other/src/Stray.kt", "package other\nclass Stray : shared.Base()\n"),
        ] {
            let p = root.join(file);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, src).unwrap();
        }
        let idx = Index::build_scoped(&root, &[root.join("lib"), root.join("app")]).unwrap();
        let paths: Vec<&Path> = idx.files.iter().map(|f| f.path.as_path()).collect();
        assert_eq!(paths, [Path::new("app/src/Impl.kt"), Path::new("lib/src/Base.kt")]);
        let base = idx.lookup("Base")[0];
        let subs: Vec<&str> = idx.implementations(base).iter().map(|(d, _)| &*idx.decl(*d).name).collect();
        assert_eq!(subs, ["Impl"]);
        _ = std::fs::remove_dir_all(&root);
    }
}
