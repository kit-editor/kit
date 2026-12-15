//! What the version-control view shows, read with the `git` command (so the user's own
//! git config and fsmonitor apply): a repository's worktrees, what changed in one of
//! them (as IntelliJ's Commit window: changed files, and unversioned ones apart) since
//! `HEAD` or since it left another branch, and a file's patch against that.
//!
//! Every function blocks; call them on the background executor.

use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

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
    pub fn describe(self) -> &'static str {
        match self {
            Status::Modified => crate::t("Modified"),
            Status::Added => crate::t("New"),
            Status::Deleted => crate::t("Deleted"),
            Status::Renamed => crate::t("Renamed"),
            Status::Untracked => crate::t("Unversioned"),
            Status::Conflicted => crate::t("Conflict"),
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

/// What a worktree is compared with.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Base {
    /// Its last commit: what is not committed.
    #[default]
    Head,
    /// Where it left the repository's default branch (`origin/HEAD`, else `main` or
    /// `master`): everything its branch changes, committed or not, as a pull request.
    Default,
    /// Where it left this branch.
    Branch(String),
}

/// A [`Base`] resolved in one worktree: what `git diff` takes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Against {
    /// `HEAD`, a merge-base commit, or the empty tree.
    pub rev: String,
    /// The branch `rev` is the merge base with; `None` for `HEAD`.
    pub branch: Option<String>,
}

impl Default for Against {
    fn default() -> Self {
        Against { rev: "HEAD".into(), branch: None }
    }
}

/// What changed in one worktree since its [`Against`].
#[derive(Clone, Debug, Default)]
pub struct Changes {
    /// Tracked files that differ, staged or not (IntelliJ's "Changes").
    pub files: Vec<Change>,
    /// Files git does not track and does not ignore; a folder of them is one entry.
    pub unversioned: Vec<Change>,
    pub against: Against,
}

/// The tree of an empty repository, to diff against before the first commit.
const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

/// Patches larger than this are not shown.
pub const MAX_PATCH: usize = 4 << 20;

fn git_command(dir: &Path) -> Command {
    let mut command = Command::new("git");
    // A GUI app on Windows would otherwise flash a console window for each call.
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command.arg("-C")
        .arg(dir)
        // Paths as they are (no octal escapes), never a pager or colours.
        .args(["-c", "core.quotepath=off", "-c", "color.ui=false", "--no-pager"])
        .env("GIT_OPTIONAL_LOCKS", "0"); // a reader must not take index.lock
    command
}

pub(crate) fn output(dir: &Path, args: &[&str]) -> std::io::Result<Output> {
    git_command(dir).args(args).output()
}

/// Stdout of a command that must succeed.
fn run(dir: &Path, args: &[&str]) -> Result<String, String> {
    let out = output(dir, args).map_err(|e| format!("git: {e}"))?;
    stdout(out)
}

fn stdout(out: Output) -> Result<String, String> {
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(err.lines().next().unwrap_or("git failed").trim().to_string());
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BlameAuthor {
    pub name: String,
    /// Git's author-time, in Unix seconds.
    pub time: i64,
}

/// The author and date of the last commit touching each line of the displayed source. `None`
/// denotes an uncommitted line (Git's all-zero object ID), not the current Git user.
/// Pass the editor snapshot to Git: the file on disk may have changed since it opened.
pub fn blame(path: &Path, source: &str) -> Result<Vec<Option<BlameAuthor>>, String> {
    let dir = path.parent().ok_or("missing parent directory")?;
    let name = path.file_name().ok_or("missing file name")?;
    let mut child = git_command(dir)
        .args(["blame", "--line-porcelain", "--encoding=UTF-8", "--contents", "-", "--"])
        .arg(name)
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped())
        .spawn().map_err(|e| format!("git: {e}"))?;
    let mut stdin = child.stdin.take().unwrap();
    // Read stdout/stderr while writing stdin; neither pipe can fill up and deadlock
    // the other, even on a long file. Dropping stdin signals EOF to Git.
    let (out, written) = std::thread::scope(|scope| {
        let writer = scope.spawn(move || stdin.write_all(source.as_bytes()));
        (child.wait_with_output(), writer.join().unwrap())
    });
    let out = stdout(out.map_err(|e| format!("git: {e}"))?)?;
    written.map_err(|e| format!("git: {e}"))?;
    let authors = parse_blame(&out)?;
    if authors.len() != source.lines().count() {
        return Err("blame does not match the displayed lines".into());
    }
    Ok(authors)
}

fn parse_blame(porcelain: &str) -> Result<Vec<Option<BlameAuthor>>, String> {
    // --line-porcelain repeats the author metadata for every source line. The
    // final line number in the header is in the displayed file, not its parent.
    let mut authors = Vec::new();
    let mut lines = porcelain.lines();
    while let Some(header) = lines.next() {
        let mut fields = header.split_whitespace();
        let oid = fields.next().ok_or("missing blame object ID")?;
        let row = fields.nth(1).and_then(|n| n.parse::<usize>().ok());
        if row != Some(authors.len() + 1) || !matches!(oid.len(), 40 | 64)
            || !oid.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("invalid blame header".into());
        }
        let mut author = None;
        let mut time = None;
        let mut complete = false;
        for line in lines.by_ref() {
            if let Some(name) = line.strip_prefix("author ") {
                author = Some(name.to_string());
            } else if let Some(value) = line.strip_prefix("author-time ") {
                time = value.parse::<i64>().ok();
            } else if line.starts_with('\t') {
                complete = true;
                break;
            }
        }
        if !complete { return Err("incomplete blame line".into()); }
        authors.push(if oid.bytes().all(|b| b == b'0') {
            None
        } else {
            Some(BlameAuthor { name: author.ok_or("missing blame author")?, time: time.ok_or("missing blame author time")? })
        });
    }
    Ok(authors)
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

/// The branches of `repo`, most recently committed first: local ones, then those of
/// its remotes.
pub fn branches(repo: &Path) -> Vec<String> {
    let out = run(repo, &["for-each-ref", "--sort=-committerdate", "--format=%(refname)", "refs/heads", "refs/remotes"]).unwrap_or_default();
    let (mut local, mut remote) = (Vec::new(), Vec::new());
    for name in out.lines() {
        if let Some(b) = name.strip_prefix("refs/heads/") {
            local.push(b.to_string());
        } else if let Some(b) = name.strip_prefix("refs/remotes/").filter(|b| !b.ends_with("/HEAD")) {
            remote.push(b.to_string());
        }
    }
    local.extend(remote);
    local
}

/// The branch pull requests go to: what `origin/HEAD` points at, else the first of
/// `origin/main`, `origin/master`, `main`, `master` that exists.
pub fn default_branch(repo: &Path) -> Option<String> {
    let head = run(repo, &["symbolic-ref", "--quiet", "--short", "refs/remotes/origin/HEAD"]).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    head.or_else(|| ["origin/main", "origin/master", "main", "master"].into_iter().find(|b| rev(repo, &format!("refs/{}{b}", if b.contains('/') { "remotes/" } else { "heads/" })).is_some()).map(str::to_string))
}

/// What `base` means in `dir`: `HEAD`, or where its `HEAD` and the branch last met.
pub fn resolve(dir: &Path, base: &Base) -> Result<Against, String> {
    let branch = match base {
        Base::Head => return Ok(Against { rev: head_or_empty(dir), branch: None }),
        Base::Default => default_branch(dir).ok_or_else(|| crate::t("This repository has no main or master branch.").to_string())?,
        Base::Branch(b) => b.clone(),
    };
    if rev(dir, &format!("{branch}^{{commit}}")).is_none() {
        return Err(tf!("This repository has no branch {branch}.", branch = branch));
    }
    let meet = run(dir, &["merge-base", &branch, "HEAD"]).map(|s| s.trim().to_string()).ok().filter(|s| !s.is_empty());
    let meet = meet.ok_or_else(|| tf!("This branch has no history in common with {branch}.", branch = branch))?;
    Ok(Against { rev: meet, branch: Some(branch) })
}

/// What changed in `wt` since `against`: tracked files (staged or not, renames
/// detected) and, apart, the unversioned ones; both sorted by path.
pub fn changes(wt: &Worktree, against: Against) -> Result<Changes, String> {
    let dir = wt.path.as_path();
    let names = run(dir, &["diff", "--no-ext-diff", "--name-status", "-z", "-M", &against.rev, "--"])?;
    let stats = run(dir, &["diff", "--no-ext-diff", "--numstat", "-z", "-M", &against.rev, "--"])?;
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
    files.sort_by(|a, b| a.path.cmp(&b.path));
    // As `git status` does: an untracked folder is one entry (`dir/`), not its files (a
    // checkout can hold 100k untracked dumps), and a folder holding only ignored files
    // (`build/` under `*/build/*`) is no entry at all.
    let untracked = run(dir, &["ls-files", "--others", "--exclude-standard", "--directory", "--no-empty-directory", "-z"])?;
    let mut unversioned: Vec<Change> = untracked
        .split('\0')
        .filter(|p| !p.is_empty())
        .map(|path| {
            let added = if path.ends_with('/') { None } else { small_text_lines(&dir.join(path)) };
            Change { path: path.to_string(), old_path: None, status: Status::Untracked, added, removed: added.map(|_| 0) }
        })
        .collect();
    unversioned.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(Changes { files, unversioned, against })
}

/// A single file within this checkout. Never follow a directory symlink outside it,
/// accept a collapsed untracked directory, or operate on Git's metadata.
pub fn checked_file_path(dir: &Path, path: &str) -> Result<PathBuf, String> {
    use std::path::Component;
    let invalid = || crate::t("This is not a file in the worktree.").to_string();
    if path.is_empty() || path.ends_with('/') || path.contains('\u{fffd}') { return Err(invalid()); }
    let mut full = dir.canonicalize().map_err(|e| e.to_string())?;
    let mut parts = Path::new(path).components().peekable();
    while let Some(part) = parts.next() {
        let Component::Normal(name) = part else { return Err(invalid()); };
        if name.to_string_lossy().eq_ignore_ascii_case(".git") { return Err(invalid()); }
        full.push(name);
        match std::fs::symlink_metadata(&full) {
            Ok(meta) if parts.peek().is_some() && !meta.file_type().is_dir() => return Err(invalid()),
            Ok(meta) if parts.peek().is_none() && !(meta.is_file() || meta.file_type().is_symlink()) => return Err(invalid()),
            Ok(_) => {},
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}, // a deleted file may need restoring
            Err(e) => return Err(e.to_string()),
        }
    }
    Ok(full)
}

/// Restore the displayed version of one tracked file in both the index and the
/// working tree. A rename has two paths. No other path or commit is changed.
pub fn revert_file(dir: &Path, change: &Change, against: &Against) -> Result<Vec<PathBuf>, String> {
    if change.status == Status::Untracked { return Err(crate::t("Unversioned files cannot be reverted.").into()); }
    let paths: Vec<&str> = std::iter::once(change.path.as_str()).chain(change.old_path.as_deref()).collect();
    let files = paths.iter().map(|p| checked_file_path(dir, p)).collect::<Result<Vec<_>, _>>()?;

    // The menu may have been open while an external Git command changed the list.
    // In particular, never revert a different or no-longer-corresponding rename.
    let names = run(dir, &["diff", "--no-ext-diff", "--name-status", "-z", "-M", &against.rev, "--"])?;
    if !parse_name_status(&names).iter().any(|c| c.path == change.path && c.old_path == change.old_path) {
        return Err(crate::t("This change is no longer in the list. Refresh and try again.").into());
    }

    // Literal pathspecs still match descendants of a directory. Check both trees
    // for directory/file replacements, submodules, and unexpected index entries.
    let entries = |args: &[&str]| -> Result<String, String> {
        let mut command = vec!["--literal-pathspecs"];
        command.extend_from_slice(args);
        command.extend_from_slice(&paths);
        run(dir, &command)
    };
    let source = entries(&["ls-tree", "-z", &against.rev, "--"])?;
    let index = entries(&["ls-files", "--stage", "-z", "--"])?;
    let checked_entries = |data: &str| -> Result<Vec<String>, String> {
        data.split_terminator('\0').map(|entry| {
            let (info, path) = entry.split_once('\t').ok_or("invalid Git entry")?;
            if !paths.contains(&path) || info.starts_with("040000 ") || info.starts_with("160000 ") {
                return Err(crate::t("Cannot revert a directory or submodule as a file.").into());
            }
            Ok(path.to_owned())
        }).collect()
    };
    checked_entries(&source)?;
    let indexed = checked_entries(&index)?;
    for (path, file) in paths.iter().zip(&files) {
        if file.symlink_metadata().is_ok() && !indexed.iter().any(|p| p == path) {
            // E.g. the user recreated the old name of a staged rename. Restoring
            // that name would overwrite a separate unversioned file.
            return Err(tf!("Cannot overwrite unversioned file {path}.", path = file.display()));
        }
    }

    let source = format!("--source={}", against.rev);
    entries(&["restore", &source, "--staged", "--worktree", "--no-recurse-submodules", "--"])?;
    Ok(files)
}

/// The text a group rule looks in: the worktree copy, or the one in `against` for a
/// deleted file. `None` for folders, binary files and files over 1 MB.
pub fn text(dir: &Path, change: &Change, against: &Against) -> Option<String> {
    if change.path.ends_with('/') {
        return None;
    }
    let bytes = if change.status == Status::Deleted {
        output(dir, &["show", &format!("{}:{}", against.rev, change.path)]).ok().filter(|o| o.status.success())?.stdout
    } else {
        let path = dir.join(&change.path);
        if std::fs::metadata(&path).ok()?.len() > 1 << 20 {
            return None;
        }
        std::fs::read(path).ok()?
    };
    (bytes.len() <= 1 << 20 && !bytes.contains(&0)).then(|| String::from_utf8_lossy(&bytes).into_owned())
}

/// `HEAD`, or the empty tree before the first commit.
fn head_or_empty(dir: &Path) -> String {
    if rev(dir, "HEAD").is_some() { "HEAD".to_string() } else { EMPTY_TREE.to_string() }
}

/// The branch of this checkout (including before the first commit), or a short
/// commit ID if HEAD is detached. Read the checkout itself, not its default branch.
pub fn checkout_label(dir: &Path) -> Option<String> {
    if let Ok(head) = run(dir, &["symbolic-ref", "--quiet", "HEAD"]) {
        return head.trim_end_matches('\n').strip_prefix("refs/heads/").map(str::to_owned);
    }
    run(dir, &["rev-parse", "--short", "HEAD"]).ok().map(|head| format!("@ {}", head.trim()))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FolderChanges {
    pub added: usize,
    pub modified: usize,
    pub removed: usize,
}

impl FolderChanges {
    pub fn total(self) -> usize {
        self.added + self.modified + self.removed
    }

    fn record(&mut self, status: Status) {
        match status {
            Status::Added | Status::Untracked => self.added += 1,
            Status::Modified | Status::Renamed | Status::Conflicted => self.modified += 1,
            Status::Deleted => self.removed += 1,
        }
    }
}

#[derive(Default)]
pub struct TreeStatuses {
    /// Absolute paths shown in All Changed Files, including paths removed from disk.
    pub files: HashMap<PathBuf, Status>,
    /// Rename destination to its original checkout-relative path, for opening its diff.
    pub original_paths: HashMap<PathBuf, String>,
    /// Changed files in the checkout (or opened subfolder) and each direct child folder.
    pub folder_counts: HashMap<PathBuf, FolderChanges>,
    /// Every folder below the checkout that holds a change, at any depth.
    pub changed_folders: HashSet<PathBuf>,
}

impl TreeStatuses {
    pub fn folder_changes(&self, path: &Path) -> Option<FolderChanges> {
        self.folder_counts.get(path).copied().filter(|changes| changes.total() > 0)
    }

    pub fn change(&self, checkout: &Path, path: &Path) -> Option<Change> {
        Some(Change {
            path: path.strip_prefix(checkout).ok()?.to_str()?.to_owned(),
            old_path: self.original_paths.get(path).cloned(),
            status: *self.files.get(path)?,
            added: None, removed: None,
        })
    }
}

/// One status read supplies both file colours and folder counts, including untracked files.
pub fn file_statuses(dir: &Path, project_root: &Path) -> Result<TreeStatuses, String> {
    let out = run(dir, &["status", "--porcelain=v1", "-z", "--untracked-files=all", "--renames"])?;
    Ok(parse_file_statuses(dir, project_root, &out))
}

fn parse_file_statuses(dir: &Path, project_root: &Path, out: &str) -> TreeStatuses {
    let scope = project_root.strip_prefix(dir).unwrap_or(Path::new(""));
    let mut total = FolderChanges::default();
    let mut folders = HashMap::<_, FolderChanges>::new();
    let mut files = HashMap::new();
    let mut original_paths = HashMap::new();
    let mut moved_out = Vec::new();
    let mut changed_folders = HashSet::new();
    let mut mark_folders = |file: &Path| {
        for folder in file.ancestors().skip(1).take_while(|folder| !folder.as_os_str().is_empty()) {
            if !changed_folders.insert(dir.join(folder)) { break; }
        }
    };
    let mut entries = out.split_terminator('\0');
    while let Some(entry) = entries.next() {
        let Some(code) = entry.get(..2) else { continue };
        let Some(path) = entry.get(3..) else { continue };
        // With -z, rename and copy records list the destination first, then the
        // original path in its own NUL-terminated field.
        let original = if code.contains(['R', 'C']) { entries.next().map(Path::new) } else { None };
        let status = match code {
            "??" => Status::Untracked,
            "!!" => continue,
            "DD" | "AU" | "UD" | "UA" | "DU" | "AA" | "UU" => Status::Conflicted,
            _ if code.contains('D') => Status::Deleted,
            _ if code.contains('R') => Status::Renamed,
            _ if code.contains(['A', 'C']) => Status::Added,
            _ => Status::Modified,
        };
        let path = Path::new(path);
        mark_folders(path);
        if code.contains('R') && let Some(old) = original {
            original_paths.insert(dir.join(path), old.to_string_lossy().into_owned());
            mark_folders(old);
        }
        // A staged deletion and its untracked replacement share one badge entry:
        // keep the tracked Git change in the summary and the live file's colour in the tree.
        if files.insert(dir.join(path), status).is_some() { continue; }
        let destination = path.strip_prefix(scope).ok();
        let source = original.filter(|_| code.contains('R')).and_then(|path| path.strip_prefix(scope).ok());
        total.record(match (source, destination) {
            (None, None) => continue,
            (Some(_), None) => Status::Deleted,
            (None, Some(_)) if status == Status::Renamed => Status::Added,
            _ => status,
        });
        // A move within a folder is one modification. Across folders it leaves one
        // and enters the other, while still counting only once at the checkout level.
        let to = destination.and_then(top_folder);
        let from = source.and_then(top_folder);
        if let Some(folder) = to {
            let change = if status == Status::Renamed && from != to { Status::Added } else { status };
            folders.entry(folder).or_default().record(change);
        }
        if let Some(folder) = from && from != to {
            folders.entry(folder).or_default().record(Status::Deleted);
        }
        // A move out of a summarized folder or the opened scope has a removal
        // on its original side. Keep that row even if the whole directory is gone.
        if let Some(source) = source && ((from.is_some() && from != to) || destination.is_none()) {
            moved_out.push(dir.join(scope).join(source));
        }
    }
    for path in moved_out { files.entry(path).or_insert(Status::Deleted); }
    let root = dir.join(scope);
    let mut folder_counts: HashMap<_, _> = folders.into_iter().map(|(name, count)| (root.join(name), count)).collect();
    folder_counts.insert(root, total);
    TreeStatuses { files, original_paths, folder_counts, changed_folders }
}

fn top_folder(relative_file: &Path) -> Option<&std::ffi::OsStr> {
    relative_file.parent()?.iter().next()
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

/// The patch of one changed file since `against`, with the whole file as context so the
/// viewer can open up the unchanged stretches it folds.
pub fn patch(wt: &Path, change: &Change, against: &Against) -> Result<String, String> {
    patch_since(wt, change, Some(&against.rev))
}

/// Local status can list a staged addition whose working copy has already been
/// removed. Its deleted contents then exist in the index, but never existed in HEAD.
pub fn local_patch(wt: &Path, change: &Change) -> Result<String, String> {
    if change.status == Status::Untracked { return patch_since(wt, change, None); }
    let patch = patch_since(wt, change, Some(&head_or_empty(wt)))?;
    if patch.is_empty() { patch_since(wt, change, None) } else { Ok(patch) }
}

fn patch_since(wt: &Path, change: &Change, revision: Option<&str>) -> Result<String, String> {
    if change.status == Status::Untracked && change.path.ends_with('/') {
        return Err(crate::t("An untracked folder: git shows the files in it once they are tracked.").into());
    }
    let out = if change.status == Status::Untracked {
        // `--no-index` exits 1 when the files differ, which they always do here.
        let out = output(wt, &["diff", "--no-index", "--no-ext-diff", "--unified=1000000", "--", "/dev/null", &change.path]).map_err(|e| format!("git: {e}"))?;
        String::from_utf8_lossy(&out.stdout).into_owned()
    } else {
        let mut args = vec!["--literal-pathspecs", "diff", "--no-ext-diff", "-M", "--unified=1000000"];
        args.extend(revision);
        args.extend(["--", change.path.as_str()]);
        if let Some(old) = &change.old_path {
            args.push(old);
        }
        run(wt, &args)?
    };
    if out.len() > MAX_PATCH {
        return Err(tf!("The diff is too large to show ({mb} MB)", mb = out.len() >> 20));
    }
    Ok(out)
}

/// A side of a change: the file before it (`HEAD` or the merge base) or after it (the
/// worktree).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Old,
    New,
}

/// One body line of a patch: its 1-based number on each side it is on, and its text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PatchLine {
    pub old: Option<u32>,
    pub new: Option<u32>,
    pub text: String,
}

impl PatchLine {
    fn on(&self, side: Side) -> Option<u32> {
        match side {
            Side::Old => self.old,
            Side::New => self.new,
        }
    }
}

/// The body lines of a patch, in patch order.
pub fn patch_lines(patch: &str) -> Vec<PatchLine> {
    let mut out = Vec::new();
    let (mut old, mut new) = (0u32, 0u32);
    let mut in_hunk = false;
    for line in patch.lines() {
        if let Some(rest) = line.strip_prefix("@@ ") {
            // `@@ -a[,b] +c[,d] @@`
            let mut starts = rest.split_whitespace().take(2).map(|r| r.get(1..).and_then(|r| r.split(',').next()).and_then(|n| n.parse().ok()).unwrap_or(0));
            (old, new) = (starts.next().unwrap_or(0), starts.next().unwrap_or(0));
            in_hunk = true;
            continue;
        }
        if !in_hunk {
            continue;
        }
        let text = line.get(1..).unwrap_or_default().to_string();
        match line.as_bytes().first() {
            Some(b' ') => {
                out.push(PatchLine { old: Some(old), new: Some(new), text });
                (old, new) = (old + 1, new + 1);
            }
            Some(b'-') => {
                out.push(PatchLine { old: Some(old), new: None, text });
                old += 1;
            }
            Some(b'+') => {
                out.push(PatchLine { old: None, new: Some(new), text });
                new += 1;
            }
            Some(b'\\') => {}
            _ => in_hunk = false,
        }
    }
    out
}

/// The lines a note covers: 1-based `start..=end` on one side, and their text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Noted {
    pub side: Side,
    pub start: u32,
    pub end: u32,
    pub snippet: String,
}

/// What a note from line `from` to line `to` covers. On one side, the lines between them.
/// Across sides (a unified selection from deleted into added lines), the lines between
/// them in patch order, on the new side when any of them is there.
pub fn noted(lines: &[PatchLine], from: (Side, u32), to: (Side, u32)) -> Option<Noted> {
    let (side, start, end) = if from.0 == to.0 {
        (from.0, from.1.min(to.1), from.1.max(to.1))
    } else {
        let at = |(side, n): (Side, u32)| lines.iter().position(|l| l.on(side) == Some(n));
        let (a, b) = (at(from)?, at(to)?);
        let covered = &lines[a.min(b)..=a.max(b)];
        let side = if covered.iter().any(|l| l.new.is_some()) { Side::New } else { Side::Old };
        let numbers = covered.iter().filter_map(|l| l.on(side));
        (side, numbers.clone().min()?, numbers.max()?)
    };
    let snippet: Vec<&str> = lines.iter().filter(|l| l.on(side).is_some_and(|n| (start..=end).contains(&n))).map(|l| l.text.as_str()).collect();
    Some(Noted { side, start, end, snippet: snippet.join("\n") })
}

/// One side of a patch as text: its lines joined by newlines, with each line's 1-based
/// number and the byte where it starts.
pub struct SideText {
    pub text: String,
    pub lines: Vec<(u32, usize)>,
}

impl SideText {
    pub fn new(patch: &[PatchLine], side: Side) -> Self {
        let mut text = String::new();
        let mut lines = Vec::new();
        for l in patch {
            let Some(n) = l.on(side) else { continue };
            if !lines.is_empty() {
                text.push('\n');
            }
            lines.push((n, text.len()));
            text.push_str(&l.text);
        }
        Self { text, lines }
    }

    /// The byte of `offset` into line `line`.
    pub fn offset(&self, line: u32, offset: usize) -> Option<usize> {
        self.lines.iter().find(|(n, _)| *n == line).map(|(_, start)| start + offset)
    }

    /// The bytes from character `from` on line `start` to character `to` on line `end`
    /// (1-based lines), per line.
    pub fn char_ranges(&self, start: u32, from: u32, end: u32, to: u32) -> Vec<(u32, Range<usize>)> {
        let line = |n: u32| {
            let ix = self.lines.iter().position(|(line, _)| *line == n)?;
            let begin = self.lines[ix].1;
            let stop = self.lines.get(ix + 1).map_or(self.text.len(), |(_, next)| next - 1);
            self.text.get(begin..stop)
        };
        let byte = |text: &str, col: u32| text.char_indices().nth(col as usize).map_or(text.len(), |(i, _)| i);
        (start..=end)
            .filter_map(|n| {
                let text = line(n)?;
                let a = if n == start { byte(text, from) } else { 0 };
                let b = if n == end { byte(text, to) } else { text.len() };
                (a < b).then_some((n, a..b))
            })
            .collect()
    }

    /// The file's line number of the text's `ix`th line.
    pub fn number(&self, ix: u32) -> Option<u32> {
        self.lines.get(ix as usize).map(|(n, _)| *n)
    }
}

/// Where `selected` lies in `text` when it occurs there once.
pub fn unique(text: &str, selected: &str) -> Option<Range<usize>> {
    let mut found = text.match_indices(selected).filter(|_| !selected.is_empty());
    let (start, s) = found.next()?;
    found.next().is_none().then(|| start..start + s.len())
}

/// Where `selected` lies in `text`, given that the pointer went down on byte `anchor`: the
/// occurrence that starts or ends there (a drag either way; the press may land beside the
/// boundary it snaps to), or that holds it (a double-click on a word).
pub fn locate(text: &str, selected: &str, anchor: usize) -> Option<Range<usize>> {
    if selected.is_empty() {
        return None;
    }
    text.match_indices(selected)
        .map(|(start, s)| start..start + s.len())
        .map(|r| {
            let gap = if r.contains(&anchor) { 0 } else { r.start.abs_diff(anchor).min(r.end.abs_diff(anchor)) };
            (gap, r)
        })
        .filter(|(gap, _)| *gap <= 1)
        .min_by_key(|(gap, _)| *gap)
        .map(|(_, r)| r)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sh(dir: &Path, args: &[&str]) {
        let out = Command::new("git").arg("-C").arg(dir).args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false"]).args(args).output().unwrap();
        assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    }

    #[test]
    fn revert_only_the_selected_file_in_its_worktree() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("repo");
        std::fs::create_dir(&repo).unwrap();
        sh(&repo, &["init", "-q", "-b", "main"]);
        for name in ["A[1].kt", "A1.kt", "Old.kt", "Gone.kt"] {
            std::fs::write(repo.join(name), format!("original {name}\n")).unwrap();
        }
        sh(&repo, &["add", "."]);
        sh(&repo, &["commit", "-qm", "initial"]);
        let checkout = tmp.path().join("checkout");
        sh(&repo, &["worktree", "add", "-qb", "feature", checkout.to_str().unwrap()]);
        let wt = worktrees(&repo).unwrap().into_iter().find(|w| !w.main).unwrap();
        let dir = &wt.path;
        std::fs::write(dir.join("A[1].kt"), "staged\n").unwrap();
        std::fs::write(dir.join("A1.kt"), "unrelated staged\n").unwrap();
        std::fs::write(dir.join("New.kt"), "new\n").unwrap();
        sh(dir, &["add", "."]);
        std::fs::write(dir.join("A[1].kt"), "unstaged\n").unwrap();
        std::fs::remove_file(dir.join("Gone.kt")).unwrap();
        sh(dir, &["mv", "Old.kt", "Renamed.kt"]);
        std::fs::write(dir.join("Untracked.kt"), "untracked\n").unwrap();
        let c = changes(&wt, resolve(dir, &Base::Head).unwrap()).unwrap();
        for name in ["A[1].kt", "Gone.kt", "New.kt", "Renamed.kt"] {
            let change = c.files.iter().find(|c| c.path == name).unwrap();
            revert_file(dir, change, &c.against).unwrap();
        }
        assert_eq!(std::fs::read_to_string(dir.join("A[1].kt")).unwrap(), "original A[1].kt\n");
        assert_eq!(std::fs::read_to_string(dir.join("Gone.kt")).unwrap(), "original Gone.kt\n");
        assert_eq!(std::fs::read_to_string(dir.join("Old.kt")).unwrap(), "original Old.kt\n");
        assert!(!dir.join("Renamed.kt").exists());
        assert!(!dir.join("New.kt").exists());
        assert_eq!(std::fs::read_to_string(dir.join("A1.kt")).unwrap(), "unrelated staged\n");
        assert_eq!(run(dir, &["diff", "--cached", "--name-only"]).unwrap().trim(), "A1.kt");
        assert!(revert_file(dir, &c.unversioned[0], &c.against).is_err());
        assert!(dir.join("Untracked.kt").exists());
        assert!(file_statuses(&repo, &repo).unwrap().files.is_empty());
    }

    #[test]
    fn revert_uses_the_displayed_comparison_base_without_rewriting_commits() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        sh(dir, &["init", "-q", "-b", "main"]);
        std::fs::write(dir.join("App.kt"), "base\n").unwrap();
        sh(dir, &["add", "."]);
        sh(dir, &["commit", "-qm", "base"]);
        sh(dir, &["switch", "-qc", "feature"]);
        std::fs::write(dir.join("App.kt"), "committed feature\n").unwrap();
        sh(dir, &["commit", "-qam", "feature"]);
        let head = rev(dir, "HEAD").unwrap();
        let wt = &worktrees(dir).unwrap()[0];
        let c = changes(wt, resolve(dir, &Base::Branch("main".into())).unwrap()).unwrap();
        revert_file(dir, &c.files[0], &c.against).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("App.kt")).unwrap(), "base\n");
        assert_eq!(run(dir, &["show", ":App.kt"]).unwrap(), "base\n");
        assert_eq!(rev(dir, "HEAD").as_deref(), Some(head.as_str()));
        assert!(changes(wt, c.against).unwrap().files.is_empty());
    }

    #[test]
    fn revert_refuses_to_overwrite_a_recreated_untracked_rename_source() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        sh(dir, &["init", "-q", "-b", "main"]);
        std::fs::write(dir.join("Old.kt"), "original\n").unwrap();
        sh(dir, &["add", "."]);
        sh(dir, &["commit", "-qm", "initial"]);
        sh(dir, &["mv", "Old.kt", "New.kt"]);
        std::fs::write(dir.join("Old.kt"), "precious untracked file\n").unwrap();
        let c = changes(&worktrees(dir).unwrap()[0], Against::default()).unwrap();
        assert_eq!(c.files[0].status, Status::Renamed);
        assert!(revert_file(dir, &c.files[0], &c.against).is_err());
        assert_eq!(std::fs::read_to_string(dir.join("Old.kt")).unwrap(), "precious untracked file\n");
        assert_eq!(std::fs::read_to_string(dir.join("New.kt")).unwrap(), "original\n");
    }

    #[test]
    fn staged_file_can_be_reverted_even_before_the_first_commit() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        sh(dir, &["init", "-q", "-b", "main"]);
        std::fs::write(dir.join("App.kt"), "new\n").unwrap();
        sh(dir, &["add", "."]);
        let c = changes(&worktrees(dir).unwrap()[0], resolve(dir, &Base::Head).unwrap()).unwrap();
        revert_file(dir, &c.files[0], &c.against).unwrap();
        assert!(!dir.join("App.kt").exists());
        assert!(file_statuses(dir, dir).unwrap().files.is_empty());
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
    fn checkout_labels_follow_the_actual_branch_even_without_file_changes() {
        let tmp = std::env::temp_dir().join(format!("kit-git-checkout-label-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&tmp);
        let repo = tmp.join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        assert_eq!(checkout_label(&tmp), None);
        sh(&repo, &["init", "-q", "-b", "main"]);
        assert_eq!(checkout_label(&repo).as_deref(), Some("main"));
        sh(&repo, &["commit", "-qm", "first", "--allow-empty"]);
        sh(&repo, &["switch", "-qc", "feature/next"]);
        assert_eq!(checkout_label(&repo).as_deref(), Some("feature/next"));
        assert!(file_statuses(&repo, &repo).unwrap().files.is_empty());

        let wt = tmp.join("checkout");
        sh(&repo, &["worktree", "add", "-q", wt.to_str().unwrap(), "main"]);
        assert_eq!(checkout_label(&wt).as_deref(), Some("main"));
        sh(&wt, &["switch", "-q", "--detach"]);
        let hash = run(&wt, &["rev-parse", "--short", "HEAD"]).unwrap();
        assert_eq!(checkout_label(&wt), Some(format!("@ {}", hash.trim())));
        assert_eq!(checkout_label(&repo).as_deref(), Some("feature/next"));
        _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn blame_uses_the_displayed_snapshot_and_commit_authors_in_a_worktree() {
        let tmp = std::env::temp_dir().join(format!("kit-git-blame-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&tmp);
        let repo = tmp.join("repo");
        std::fs::create_dir_all(repo.join("src")).unwrap();
        sh(&repo, &["init", "-q", "-b", "main"]);
        let file = repo.join("src/with spaces.kt");
        std::fs::write(&file, "one\ntwo\nthree\n").unwrap();
        sh(&repo, &["add", "."]);
        sh(&repo, &["commit", "-qm", "first", "--author", "Alice Example <alice@example.org>", "--date", "2022-10-10T12:00:00+00:00"]);
        let wt = tmp.join("checkout");
        sh(&repo, &["worktree", "add", "-qb", "feature", wt.to_str().unwrap()]);
        let file = wt.join("src/with spaces.kt");
        std::fs::write(&file, "one\ndeux\nthree\n").unwrap();
        sh(&wt, &["add", "."]);
        sh(&wt, &["commit", "-qm", "second", "--author", "Élodie Test <elodie@example.org>", "--date", "2026-01-06T12:00:00+00:00"]);

        // Even if the disk changes, blame must match the snapshot in the editor.
        std::fs::write(&file, "different file on disk\n").unwrap();
        let authors = blame(&file, "one\nnew line\ndeux\nthree\n").unwrap();
        let author = |name: &str, date: &str| Some(BlameAuthor {
            name: name.into(), time: chrono::DateTime::parse_from_rfc3339(date).unwrap().timestamp(),
        });
        let alice = author("Alice Example", "2022-10-10T12:00:00+00:00");
        let elodie = author("Élodie Test", "2026-01-06T12:00:00+00:00");
        assert_eq!(authors, vec![alice.clone(), None, elodie, alice.clone()]);
        // The main checkout has a different HEAD and must not inherit Élodie's commit.
        assert_eq!(blame(&repo.join("src/with spaces.kt"), "one\ntwo\nthree\n").unwrap(), vec![alice; 3]);
        // Git returns no attribution for the extra empty editor row after a final newline.
        assert_eq!(blame(&file, "one\ndeux\nthree").unwrap().len(), 3);
        assert!(blame(&wt.join("src/untracked.kt"), "untracked\n").is_err());
        _ = std::fs::remove_dir_all(&tmp);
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
    fn changes_and_unversioned_files_in_a_worktree() {
        let tmp = std::env::temp_dir().join(format!("kit-git-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&tmp);
        let repo = tmp.join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        sh(&repo, &["init", "-q", "-b", "main"]);
        std::fs::write(repo.join("A.kt"), "class A\n").unwrap();
        std::fs::write(repo.join("Old.kt"), "class O\n").unwrap();
        sh(&repo, &["add", "."]);
        sh(&repo, &["commit", "-qm", "one"]);

        // A worktree with a staged new file, an unstaged edit, a delete, untracked files
        // and empty folders, which git does not show.
        let wt_path = tmp.join("wt");
        sh(&repo, &["worktree", "add", "-q", "-b", "feature", wt_path.to_str().unwrap()]);
        std::fs::write(wt_path.join("B.kt"), "class B\n").unwrap();
        sh(&wt_path, &["add", "B.kt"]);
        std::fs::write(wt_path.join("A.kt"), "class A {\n}\n").unwrap();
        std::fs::remove_file(wt_path.join("Old.kt")).unwrap();
        std::fs::write(wt_path.join("New.kt"), "class N\n").unwrap();
        std::fs::create_dir_all(wt_path.join("build/a")).unwrap();
        std::fs::write(wt_path.join("build/a/1.txt"), "x").unwrap();
        std::fs::create_dir_all(wt_path.join("src/main/generated")).unwrap();
        // Ignored contents, as `*/build/*` does in marcando-api: not listed at all.
        std::fs::write(wt_path.join(".git-info-exclude-check"), "").unwrap();
        std::fs::create_dir_all(wt_path.join("module/out/classes")).unwrap();
        std::fs::write(wt_path.join("module/out/classes/A.class"), "x").unwrap();

        std::fs::write(repo.join(".git/info/exclude"), "*/out/*\n.git-info-exclude-check\n").unwrap();
        let wts = worktrees(&repo).unwrap();
        assert_eq!(wts.iter().map(|w| w.label()).collect::<Vec<_>>(), ["main", "feature"]);
        let c = changes(&wts[1], resolve(&wts[1].path, &Base::Head).unwrap()).unwrap();
        let paths = |l: &[Change]| l.iter().map(|f| (f.path.clone(), f.status)).collect::<Vec<_>>();
        assert_eq!(paths(&c.files), [("A.kt".into(), Status::Modified), ("B.kt".into(), Status::Added), ("Old.kt".into(), Status::Deleted)]);
        assert_eq!((c.files[0].added, c.files[0].removed), (Some(2), Some(1)));
        assert_eq!(paths(&c.unversioned), [("New.kt".into(), Status::Untracked), ("build/".into(), Status::Untracked)]);

        // The code tree lists individual Git paths in this checkout, including deleted files.
        let status = file_statuses(&wt_path, &wt_path).unwrap();
        let expected = [("A.kt", Status::Modified), ("B.kt", Status::Added), ("New.kt", Status::Untracked),
            ("Old.kt", Status::Deleted), ("build/a/1.txt", Status::Untracked)]
            .into_iter().map(|(p, s)| (wt_path.join(p), s)).collect();
        assert_eq!(status.files, expected);
        assert_eq!(status.folder_counts[&wt_path], FolderChanges { added: 3, modified: 1, removed: 1 });
        assert_eq!(status.folder_counts[&wt_path.join("build")].added, 1);
        assert_eq!(file_statuses(&repo, &repo).unwrap().folder_counts[&repo].total(), 0);
        // A staged edit and an unstaged reversal still count as a changed file.
        sh(&wt_path, &["add", "A.kt"]);
        std::fs::write(wt_path.join("A.kt"), "class A\n").unwrap();
        assert_eq!(file_statuses(&wt_path, &wt_path).unwrap().files.get(&wt_path.join("A.kt")), Some(&Status::Modified));
        // Editing a staged new file does not turn it blue.
        std::fs::write(wt_path.join("B.kt"), "class B2\n").unwrap();
        assert_eq!(file_statuses(&wt_path, &wt_path).unwrap().files.get(&wt_path.join("B.kt")), Some(&Status::Added));

        let wt = &wts[1].path;
        assert!(patch(wt, &c.files[1], &c.against).unwrap().contains("+class B"));
        assert!(patch(wt, &c.unversioned[0], &c.against).unwrap().contains("+class N"));
        assert!(patch(wt, &c.unversioned[1], &c.against).is_err());
        _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn code_tree_statuses_have_the_rename_destination_and_keep_conflicts() {
        let root = Path::new("/repo");
        let statuses = parse_file_statuses(root, root, "RM new name.kt\0old name.kt\0UU conflict.kt\0AM staged.kt\0 D deleted.kt\0?? src/new\nfile.kt\0!! ignored.kt\0");
        let expected = [
            ("new name.kt", Status::Renamed), ("conflict.kt", Status::Conflicted),
            ("staged.kt", Status::Added), ("deleted.kt", Status::Deleted), ("src/new\nfile.kt", Status::Untracked),
        ].into_iter().map(|(p, s)| (root.join(p), s)).collect();
        assert_eq!(statuses.files, expected);
        assert_eq!(statuses.change(root, &root.join("new name.kt")).unwrap().old_path.as_deref(), Some("old name.kt"));
        assert_eq!(statuses.folder_counts[root], FolderChanges { added: 2, modified: 2, removed: 1 });
        assert_eq!(statuses.folder_counts[&root.join("src")], FolderChanges { added: 1, ..Default::default() });
        assert_eq!(statuses.changed_folders, [root.join("src")].into());
    }

    #[test]
    fn changed_folders_reach_every_depth_and_both_sides_of_a_move() {
        let root = Path::new("/repo");
        let statuses = parse_file_statuses(root, root, " M api/src/main/A.kt\0R  web/new/B.kt\0web/old/B.kt\0?? top.txt\0");
        let expected = ["api", "api/src", "api/src/main", "web", "web/new", "web/old"].map(|folder| root.join(folder));
        assert_eq!(statuses.changed_folders, expected.into());
    }

    #[test]
    fn folder_counts_follow_moves_and_count_each_file_once_in_the_opened_subfolder() {
        let repo = Path::new("/repo");
        let scope = repo.join("modules");
        let records = concat!(
            "MM modules/api/src/A.kt\0 D modules/api/Deleted.kt\0",
            "R  modules/web/New.kt\0modules/api/Old.kt\0",
            "R  modules/web/Renamed.kt\0modules/web/Original.kt\0",
            "C  modules/web/Copy.kt\0modules/api/A.kt\0",
            "D  modules/web/replaced.txt\0?? modules/web/replaced.txt\0",
            "R  elsewhere/Moved.kt\0modules/api/Moved.kt\0",
            " M elsewhere/Ignore.kt\0!! modules/api/ignored.kt\0",
        );
        let statuses = parse_file_statuses(repo, &scope, records);
        assert_eq!(statuses.folder_counts, [
            (scope.clone(), FolderChanges { added: 1, modified: 3, removed: 3 }),
            (scope.join("api"), FolderChanges { added: 0, modified: 1, removed: 3 }),
            (scope.join("web"), FolderChanges { added: 2, modified: 1, removed: 1 }),
        ].into());
        assert_eq!(statuses.files[&scope.join("web/replaced.txt")], Status::Untracked);
        assert_eq!(statuses.files[&scope.join("api/Moved.kt")], Status::Deleted);
        assert_eq!(statuses.files[&scope.join("api/Old.kt")], Status::Deleted);
        assert!(!statuses.files.contains_key(&scope.join("web/Original.kt")));
    }

    #[test]
    fn local_patch_shows_the_index_contents_of_a_removed_staged_addition() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path();
        sh(repo, &["init", "-q"]);
        let path = repo.join("[a].txt");
        std::fs::write(&path, "only in the index\n").unwrap();
        std::fs::write(repo.join("a.txt"), "another file\n").unwrap();
        sh(repo, &["add", "."]);
        std::fs::remove_file(&path).unwrap();
        let change = file_statuses(repo, repo).unwrap().change(repo, &path).unwrap();
        assert_eq!(change.status, Status::Deleted);
        let patch = local_patch(repo, &change).unwrap();
        assert!(patch.contains("-only in the index"));
        assert!(!patch.contains("another file"));
    }

    #[test]
    fn a_branch_is_compared_from_where_it_left_the_base() {
        let tmp = std::env::temp_dir().join(format!("kit-git-base-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        sh(&tmp, &["init", "-q", "-b", "main"]);
        std::fs::write(tmp.join("A.kt"), "class A\n").unwrap();
        sh(&tmp, &["add", "."]);
        sh(&tmp, &["commit", "-qm", "one"]);
        // The branch commits one file and leaves another uncommitted; main moves on.
        sh(&tmp, &["checkout", "-q", "-b", "feature"]);
        std::fs::write(tmp.join("B.kt"), "class B\n").unwrap();
        sh(&tmp, &["add", "."]);
        sh(&tmp, &["commit", "-qm", "two"]);
        sh(&tmp, &["checkout", "-q", "main"]);
        std::fs::write(tmp.join("Main.kt"), "class M\n").unwrap();
        sh(&tmp, &["add", "."]);
        sh(&tmp, &["commit", "-qm", "three"]);
        sh(&tmp, &["checkout", "-q", "feature"]);
        std::fs::write(tmp.join("A.kt"), "class A2\n").unwrap();

        let wt = worktrees(&tmp).unwrap().remove(0);
        let paths = |c: &Changes| c.files.iter().map(|f| (f.path.clone(), f.status)).collect::<Vec<_>>();
        let head = changes(&wt, resolve(&tmp, &Base::Head).unwrap()).unwrap();
        assert_eq!(paths(&head), [("A.kt".into(), Status::Modified)]);
        let since = resolve(&tmp, &Base::Default).unwrap();
        assert_eq!(since.branch.as_deref(), Some("main"));
        let branch = changes(&wt, since).unwrap();
        assert_eq!(paths(&branch), [("A.kt".into(), Status::Modified), ("B.kt".into(), Status::Added)]);
        assert!(patch(&tmp, &branch.files[1], &branch.against).unwrap().contains("+class B"));
        assert!(resolve(&tmp, &Base::Branch("nope".into())).is_err());
        assert_eq!(branches(&tmp).len(), 2);
        _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn a_note_covers_lines_on_one_side_or_across_a_change() {
        let patch = "diff --git a/A.kt b/A.kt\n--- a/A.kt\n+++ b/A.kt\n@@ -1,4 +1,4 @@\n class A {\n-    val x = 1\n-    val y = 2\n+    val x = 10\n+    val z = 3\n }\n\\ No newline at end of file\n";
        let lines = patch_lines(patch);
        assert_eq!(lines.len(), 6);
        assert_eq!((lines[2].old, lines[2].new), (Some(3), None));
        assert_eq!((lines[5].old, lines[5].new, lines[5].text.as_str()), (Some(4), Some(4), "}"));

        let new = noted(&lines, (Side::New, 3), (Side::New, 2)).unwrap();
        assert_eq!((new.side, new.start, new.end, new.snippet.as_str()), (Side::New, 2, 3, "    val x = 10\n    val z = 3"));
        let old = noted(&lines, (Side::Old, 3), (Side::Old, 3)).unwrap();
        assert_eq!((old.side, old.start, old.snippet.as_str()), (Side::Old, 3, "    val y = 2"));
        // From a deleted line into the added ones: the added lines it reaches.
        let across = noted(&lines, (Side::Old, 2), (Side::New, 2)).unwrap();
        assert_eq!((across.side, across.start, across.end), (Side::New, 2, 2));
        // Only deleted lines: they stay on the old side.
        let deleted = noted(&lines, (Side::Old, 2), (Side::Old, 3)).unwrap();
        assert_eq!((deleted.side, deleted.start, deleted.end), (Side::Old, 2, 3));
    }

    #[test]
    fn a_text_selection_is_found_from_where_the_pointer_went_down() {
        let lines = patch_lines("@@ -1,3 +1,3 @@\n val a = a + a\n-val b = 1\n+val b = 2\n end\n");
        let new = SideText::new(&lines, Side::New);
        assert_eq!(new.text, "val a = a + a\nval b = 2\nend");
        assert_eq!((new.offset(2, 4), new.number(2)), (Some(18), Some(3)));
        let old = SideText::new(&lines, Side::Old);
        assert_eq!(old.text, "val a = a + a\nval b = 1\nend");

        // `a` stands four times on line 1: the one the drag started on, dragged forwards
        // (pressed on it) or backwards (pressed just after it).
        assert_eq!(locate(&new.text, "a", 8), Some(8..9));
        assert_eq!(locate(&new.text, "a", 13), Some(12..13));
        assert_eq!(locate(&new.text, "a + a", 13), Some(8..13));
        // A double-click inside a word.
        assert_eq!(locate(&new.text, "val", 15), Some(14..17));
        // Across lines.
        assert_eq!(locate(&new.text, "2\nend", 22), Some(22..27));
        // A note's characters back to bytes per line, past a multi-byte character.
        let wide = SideText::new(&patch_lines("@@ -0,0 +1,2 @@\n+é = 1\n+x = é\n"), Side::New);
        assert_eq!(wide.char_ranges(1, 2, 2, 1), vec![(1, 3..6), (2, 0..1)]);
        assert_eq!((unique(&new.text, "end"), unique(&new.text, "val")), (Some(24..27), None));
        // Text that is not where the pointer was.
        assert_eq!(locate(&new.text, "end", 0), None);
        assert_eq!(locate(&new.text, "", 0), None);
    }
}
