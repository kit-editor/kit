//! What the version-control view shows, read with the `git` command (so the user's own
//! git config, hooks-free reads and fsmonitor apply): a repository's worktrees, the
//! files that changed in one of them, and a file's patch.
//!
//! Every function blocks; call them on the background executor.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// One checkout of a repository: the main one or a linked worktree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Worktree {
    pub path: PathBuf,
    /// `None` when detached.
    pub branch: Option<String>,
    pub head: String,
    /// The repository's own folder rather than a linked worktree.
    pub main: bool,
}

impl Worktree {
    /// Branch name; detached, the folder name and short commit.
    pub fn label(&self) -> String {
        match &self.branch {
            Some(b) => b.clone(),
            None => {
                let folder = self.path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                format!("{folder} @ {}", &self.head[..self.head.len().min(8)])
            }
        }
    }
}

/// What a change is measured against.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Scope {
    /// Uncommitted work: the working tree against `HEAD`.
    #[default]
    Local,
    /// The whole branch: the working tree against where it left the base branch.
    Branch,
}

impl Scope {
    /// On the trunk you look at what you have not committed yet; on any other branch (an
    /// agent's worktree, a feature branch, a detached checkout) at the whole branch.
    pub fn default_for(wt: &Worktree) -> Self {
        match wt.branch.as_deref() {
            Some("main" | "master" | "develop" | "trunk") => Scope::Local,
            _ => Scope::Branch,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Modified,
    Added,
    Deleted,
    Renamed,
    Untracked,
    Conflicted,
}

impl Status {
    pub fn letter(self) -> &'static str {
        match self {
            Status::Modified => "M",
            Status::Added => "A",
            Status::Deleted => "D",
            Status::Renamed => "R",
            Status::Untracked => "U",
            Status::Conflicted => "!",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    /// Relative to the worktree.
    pub path: String,
    /// Where a renamed file came from.
    pub old_path: Option<String>,
    pub status: Status,
    /// `None` for binary files.
    pub added: Option<u32>,
    pub removed: Option<u32>,
}

/// The changes of one worktree in one scope.
#[derive(Clone, Debug, Default)]
pub struct Changes {
    /// The commit the working tree is compared with (`None`: no commits yet).
    pub base: Option<String>,
    /// What `base` is, for the panel: "HEAD", "main", "origin/master", ….
    pub base_label: String,
    pub files: Vec<Change>,
}

/// The tree of an empty repository, to diff against before the first commit.
const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

/// Patches larger than this are not shown.
pub const MAX_PATCH: usize = 4 << 20;

fn git(dir: &Path, args: &[&str]) -> std::io::Result<Output> {
    Command::new("git")
        .arg("-C")
        .arg(dir)
        // Paths as they are (no octal escapes), never a pager or colours.
        .args(["-c", "core.quotepath=off", "-c", "color.ui=false", "--no-pager"])
        .args(args)
        .env("GIT_OPTIONAL_LOCKS", "0") // a reader must not take index.lock
        .output()
}

/// Stdout of a command that must succeed.
fn run(dir: &Path, args: &[&str]) -> Result<String, String> {
    let out = git(dir, args).map_err(|e| format!("git: {e}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(err.lines().next().unwrap_or("git failed").trim().to_string());
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn rev(dir: &Path, spec: &str) -> Option<String> {
    run(dir, &["rev-parse", "--verify", "--quiet", spec]).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

/// The repository's worktrees, main checkout first, the rest by branch name. Missing
/// (pruned) folders are left out.
pub fn worktrees(repo: &Path) -> Result<Vec<Worktree>, String> {
    let mut list = parse_worktrees(&run(repo, &["worktree", "list", "--porcelain"])?);
    list.retain(|w| w.path.exists());
    list.sort_by_key(|w| (!w.main, w.label().to_lowercase()));
    Ok(list)
}

fn parse_worktrees(porcelain: &str) -> Vec<Worktree> {
    let mut list: Vec<Worktree> = Vec::new();
    for block in porcelain.split("\n\n") {
        let mut wt = Worktree { path: PathBuf::new(), branch: None, head: String::new(), main: list.is_empty() };
        let mut bare = false;
        for line in block.lines() {
            if let Some(p) = line.strip_prefix("worktree ") {
                wt.path = PathBuf::from(p);
            } else if let Some(h) = line.strip_prefix("HEAD ") {
                wt.head = h.to_string();
            } else if let Some(b) = line.strip_prefix("branch ") {
                wt.branch = Some(b.strip_prefix("refs/heads/").unwrap_or(b).to_string());
            } else if line == "bare" {
                bare = true;
            }
        }
        if !wt.path.as_os_str().is_empty() && !bare {
            list.push(wt);
        }
    }
    list
}

/// The branch a feature branch is compared with: the local main/master first (agents
/// branch from it), else the remote's default branch.
fn base_branch(dir: &Path) -> Option<String> {
    let remote_head = run(dir, &["symbolic-ref", "--quiet", "--short", "refs/remotes/origin/HEAD"]).ok().map(|s| s.trim().to_string());
    let local_of_remote = remote_head.as_deref().and_then(|r| r.strip_prefix("origin/")).map(str::to_string);
    [local_of_remote, Some("main".into()), Some("master".into()), remote_head, Some("origin/main".into()), Some("origin/master".into())]
        .into_iter()
        .flatten()
        .find(|b| rev(dir, &format!("refs/heads/{b}")).is_some() || rev(dir, &format!("refs/remotes/{b}")).is_some())
}

/// (base commit, label) for `scope`. On the base branch itself, Branch compares with
/// its upstream, so it shows what is not pushed yet.
fn base(dir: &Path, wt: &Worktree, scope: Scope) -> (Option<String>, String) {
    let head = rev(dir, "HEAD");
    if scope == Scope::Local || head.is_none() {
        return (head, "HEAD".into());
    }
    let Some(branch) = base_branch(dir) else { return (head, "HEAD".into()) };
    let target = if wt.branch.as_deref() == Some(branch.as_str()) {
        match rev(dir, "@{upstream}") {
            Some(_) => run(dir, &["rev-parse", "--abbrev-ref", "@{upstream}"]).map(|s| s.trim().to_string()).unwrap_or(branch),
            None => return (head, "HEAD".into()),
        }
    } else {
        branch
    };
    match run(dir, &["merge-base", &target, "HEAD"]) {
        Ok(c) => (Some(c.trim().to_string()), target),
        Err(_) => (head, "HEAD".into()),
    }
}

/// What changed in `wt` against `scope`'s base: tracked files (staged or not, renames
/// detected) plus untracked ones, sorted by path.
pub fn changes(wt: &Worktree, scope: Scope) -> Result<Changes, String> {
    let dir = wt.path.as_path();
    let (base, base_label) = base(dir, wt, scope);
    let against = base.clone().unwrap_or_else(|| EMPTY_TREE.to_string());
    let names = run(dir, &["diff", "--no-ext-diff", "--name-status", "-z", "-M", &against, "--"])?;
    let stats = run(dir, &["diff", "--no-ext-diff", "--numstat", "-z", "-M", &against, "--"])?;
    let conflicted = run(dir, &["diff", "--name-only", "-z", "--diff-filter=U"]).unwrap_or_default();
    let mut files = parse_name_status(&names);
    let stats = parse_numstat(&stats);
    for f in &mut files {
        if let Some((a, r)) = stats.iter().find(|(p, _, _)| *p == f.path).map(|(_, a, r)| (*a, *r)) {
            (f.added, f.removed) = (a, r);
        }
        if conflicted.split('\0').any(|p| p == f.path) {
            f.status = Status::Conflicted;
        }
    }
    // As `git status` does: an untracked folder is one entry (`dir/`), not its files
    // (a checkout can hold 100k untracked dumps).
    let untracked = run(dir, &["ls-files", "--others", "--exclude-standard", "--directory", "-z"])?;
    for path in untracked.split('\0').filter(|p| !p.is_empty()) {
        let added = if path.ends_with('/') { None } else { small_text_lines(&dir.join(path)) };
        files.push(Change { path: path.to_string(), old_path: None, status: Status::Untracked, added, removed: added.map(|_| 0) });
    }
    files.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(Changes { base, base_label, files })
}

/// Lines of a text file up to 1 MB; `None` for larger or binary files.
fn small_text_lines(path: &Path) -> Option<u32> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > 1 << 20 {
        return None;
    }
    std::fs::read(path).ok().filter(|b| !b.contains(&0)).map(|b| line_count(&b))
}

fn line_count(bytes: &[u8]) -> u32 {
    let n = bytes.iter().filter(|b| **b == b'\n').count();
    (n + usize::from(bytes.last().is_some_and(|b| *b != b'\n'))) as u32
}

/// `git diff --name-status -z`: `X\0path\0`, or `Rnn\0old\0new\0` for renames and copies.
fn parse_name_status(out: &str) -> Vec<Change> {
    let mut parts = out.split('\0').filter(|s| !s.is_empty());
    let mut files = Vec::new();
    while let Some(code) = parts.next() {
        let status = match code.as_bytes().first() {
            Some(b'A') => Status::Added,
            Some(b'D') => Status::Deleted,
            Some(b'R') => Status::Renamed,
            Some(b'C') => Status::Added,
            Some(b'U') => Status::Conflicted,
            _ => Status::Modified,
        };
        let two = matches!(code.as_bytes().first(), Some(b'R' | b'C'));
        let first = parts.next().unwrap_or_default().to_string();
        let (path, old_path) = if two { (parts.next().unwrap_or_default().to_string(), Some(first)) } else { (first, None) };
        let old_path = old_path.filter(|_| status == Status::Renamed);
        files.push(Change { path, old_path, status, added: None, removed: None });
    }
    files
}

/// `git diff --numstat -z`: `a\tr\tpath\0`, or `a\tr\t\0old\0new\0` for renames; `-`
/// counts for binary files.
fn parse_numstat(out: &str) -> Vec<(String, Option<u32>, Option<u32>)> {
    let mut parts = out.split('\0');
    let mut stats = Vec::new();
    while let Some(head) = parts.next() {
        let mut f = head.splitn(3, '\t');
        let (Some(a), Some(r), Some(path)) = (f.next(), f.next(), f.next()) else { continue };
        let path = if path.is_empty() {
            parts.next();
            parts.next().unwrap_or_default()
        } else {
            path
        };
        stats.push((path.to_string(), a.parse().ok(), r.parse().ok()));
    }
    stats
}

/// The patch of one changed file, with the whole file as context so the viewer can open
/// up the unchanged stretches it folds.
pub fn patch(wt: &Path, base: Option<&str>, change: &Change) -> Result<String, String> {
    if change.status == Status::Untracked && change.path.ends_with('/') {
        return Err("Een niet-gevolgde map: git toont de bestanden erin pas als ze gevolgd worden.".into());
    }
    let out = if change.status == Status::Untracked {
        // `--no-index` exits 1 when the files differ, which they always do here.
        let out = git(wt, &["diff", "--no-index", "--no-ext-diff", "--unified=1000000", "--", "/dev/null", &change.path]).map_err(|e| format!("git: {e}"))?;
        String::from_utf8_lossy(&out.stdout).into_owned()
    } else {
        let against = base.unwrap_or(EMPTY_TREE);
        let mut args = vec!["diff", "--no-ext-diff", "-M", "--unified=1000000", against, "--", change.path.as_str()];
        if let Some(old) = &change.old_path {
            args.push(old);
        }
        run(wt, &args)?
    };
    if out.len() > MAX_PATCH {
        return Err(format!("De diff is te groot om te tonen ({} MB)", out.len() >> 20));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sh(dir: &Path, args: &[&str]) {
        let out = Command::new("git").arg("-C").arg(dir).args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false"]).args(args).output().unwrap();
        assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    }

    #[test]
    fn parses_porcelain_worktrees() {
        let out = "worktree /r\nHEAD abc\nbranch refs/heads/main\n\nworktree /w\nHEAD def\ndetached\n\n";
        let list = parse_worktrees(out);
        assert_eq!(list.len(), 2);
        assert!(list[0].main && !list[1].main);
        assert_eq!(list[0].branch.as_deref(), Some("main"));
        assert_eq!(list[1].label(), "w @ def");
    }

    #[test]
    fn parses_renames_and_binary_counts() {
        let names = parse_name_status("M\0a.kt\0R087\0old.kt\0new.kt\0D\0gone.kt\0");
        assert_eq!(names.len(), 3);
        assert_eq!((names[1].path.as_str(), names[1].old_path.as_deref(), names[1].status), ("new.kt", Some("old.kt"), Status::Renamed));
        let stats = parse_numstat("3\t1\ta.kt\0-\t-\timg.png\x001\t1\t\0old.kt\0new.kt\0");
        assert_eq!(stats, vec![("a.kt".into(), Some(3), Some(1)), ("img.png".into(), None, None), ("new.kt".into(), Some(1), Some(1))]);
    }

    #[test]
    fn local_and_branch_changes_in_a_worktree() {
        let tmp = std::env::temp_dir().join(format!("kit-git-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&tmp);
        let repo = tmp.join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        sh(&repo, &["init", "-q", "-b", "main"]);
        std::fs::write(repo.join("A.kt"), "class A\n").unwrap();
        sh(&repo, &["add", "."]);
        sh(&repo, &["commit", "-qm", "one"]);

        // An agent's worktree: one commit on its branch, one uncommitted edit, one new file.
        let wt_path = tmp.join("wt");
        sh(&repo, &["worktree", "add", "-q", "-b", "feature", wt_path.to_str().unwrap()]);
        std::fs::write(wt_path.join("B.kt"), "class B\n").unwrap();
        sh(&wt_path, &["add", "."]);
        sh(&wt_path, &["commit", "-qm", "two"]);
        std::fs::write(wt_path.join("A.kt"), "class A {\n}\n").unwrap();
        std::fs::write(wt_path.join("New.kt"), "class N\n").unwrap();
        std::fs::create_dir_all(wt_path.join("dumps/a")).unwrap();
        std::fs::write(wt_path.join("dumps/a/1.txt"), "x").unwrap();
        std::fs::write(wt_path.join("dumps/2.txt"), "y").unwrap();

        let wts = worktrees(&repo).unwrap();
        assert_eq!(wts.iter().map(|w| w.label()).collect::<Vec<_>>(), ["main", "feature"]);
        let wt = &wts[1];
        assert_eq!(Scope::default_for(wt), Scope::Branch);

        let local = changes(wt, Scope::Local).unwrap();
        let paths = |c: &Changes| c.files.iter().map(|f| (f.path.clone(), f.status)).collect::<Vec<_>>();
        assert_eq!(paths(&local), [("A.kt".into(), Status::Modified), ("New.kt".into(), Status::Untracked), ("dumps/".into(), Status::Untracked)]);
        assert_eq!((local.files[0].added, local.files[0].removed), (Some(2), Some(1)));

        let branch = changes(wt, Scope::Branch).unwrap();
        assert_eq!(branch.base_label, "main");
        assert_eq!(paths(&branch), [("A.kt".into(), Status::Modified), ("B.kt".into(), Status::Added), ("New.kt".into(), Status::Untracked), ("dumps/".into(), Status::Untracked)]);
        assert!(patch(&wt.path, branch.base.as_deref(), &branch.files[3]).is_err());

        let p = patch(&wt.path, branch.base.as_deref(), &branch.files[1]).unwrap();
        assert!(p.contains("+class B"), "{p}");
        let p = patch(&wt.path, branch.base.as_deref(), &branch.files[2]).unwrap();
        assert!(p.contains("+class N"), "{p}");
        _ = std::fs::remove_dir_all(&tmp);
    }
}
