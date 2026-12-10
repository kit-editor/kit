//! Kit as an editor command: `kit [folder | file[:line[:col]]]`, plus the forms other
//! tools (T3 Code's "Open in", VS Code- and JetBrains-style launchers) pass:
//! `--goto file:line:col`, `--new-window folder`, `[project] --line N --column M file`.
//!
//! One Kit runs at a time: a second `kit …` hands its request to the running app over a
//! Unix socket (a window per project) and exits.

use serde::{Deserialize, Serialize};
use std::io::{self, BufRead, BufReader, Write};
#[cfg(unix)]
use std::os::unix::net::{UnixListener, UnixStream};
#[cfg(windows)]
use uds_windows::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// What to open. `line` / `col` are 1-based.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Request {
    /// The project the caller named (JetBrains style), if any.
    pub root: Option<PathBuf>,
    /// A folder or file.
    pub target: Option<PathBuf>,
    pub line: Option<u32>,
    pub col: Option<u32>,
}

impl Request {
    pub fn is_empty(&self) -> bool {
        self.root.is_none() && self.target.is_none()
    }

    pub fn file(&self) -> Option<&Path> {
        self.target.as_deref().filter(|p| p.is_file())
    }
}

/// `path[:line[:col]]`; a path that exists as written wins (file names may hold colons).
fn split_position(spec: &str) -> (String, Option<u32>, Option<u32>) {
    if Path::new(spec).exists() {
        return (spec.to_string(), None, None);
    }
    let mut parts: Vec<&str> = spec.rsplitn(3, ':').collect();
    parts.reverse();
    let num = |s: &str| s.parse::<u32>().ok().filter(|n| *n > 0);
    match parts.as_slice() {
        [p, l, c] if num(l).is_some() && num(c).is_some() => (p.to_string(), num(l), num(c)),
        [p, l, c] if num(c).is_some() => (format!("{p}:{l}"), num(c), None),
        [p, l] if num(l).is_some() => (p.to_string(), num(l), None),
        _ => (spec.to_string(), None, None),
    }
}

fn absolute(path: &str, cwd: &Path) -> PathBuf {
    let p = Path::new(path);
    let p = if p.is_absolute() { p.to_path_buf() } else { cwd.join(p) };
    dunce::canonicalize(&p).unwrap_or(p)
}

pub fn parse_args(args: impl IntoIterator<Item = String>, cwd: &Path) -> Request {
    let mut req = Request::default();
    let mut positional: Vec<(PathBuf, Option<u32>, Option<u32>)> = Vec::new();
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--goto" | "-g" => {
                if let Some(spec) = args.next() {
                    let (p, l, c) = split_position(&spec);
                    positional.push((absolute(&p, cwd), l, c));
                }
            }
            "--line" | "-l" => req.line = args.next().and_then(|n| n.parse().ok()),
            // JetBrains style is 0-based.
            "--column" => req.col = args.next().and_then(|n| n.parse::<u32>().ok()).map(|c| c + 1),
            a if a.starts_with('-') => {} // --new-window, --reuse-window, --wait, …
            spec => {
                let (p, l, c) = split_position(spec);
                positional.push((absolute(&p, cwd), l, c));
            }
        }
    }
    // `project file` (JetBrains) or just one target.
    if positional.len() >= 2 && positional[0].0.is_dir() {
        req.root = Some(positional.remove(0).0);
    }
    if let Some((p, l, c)) = positional.pop() {
        req.target = Some(p);
        req.line = req.line.or(l);
        req.col = req.col.or(c);
    }
    req
}

/// An argument-less development launch should behave like opening the app from
/// the Dock: leave the request empty so the configured startup workspace wins.
/// The installed terminal command still defaults to its working directory. Explorer
/// and Start don't supply a project directory, so on Windows that never applies.
pub fn startup_request(args: impl IntoIterator<Item = String>, cwd: &Path, development: bool) -> Request {
    let mut req = parse_args(args, cwd);
    if !development && !cfg!(windows) && req.is_empty() && cwd.parent().is_some() {
        req.target = Some(dunce::canonicalize(cwd).unwrap_or_else(|_| cwd.to_owned()));
    }
    req
}

/// The folder Kit indexes for `req`, given the projects in open windows: the deepest
/// of those holding the target, else the target's git repository, else the target folder itself.
pub fn resolve_root(req: &Request, known: &[PathBuf]) -> Option<PathBuf> {
    if let Some(root) = &req.root {
        return Some(root.clone());
    }
    let target = req.target.as_ref()?;
    if target.is_dir() && req.line.is_none() {
        // An explicit folder is the project, unless it sits inside a known one.
        return Some(deepest_containing(known, target).unwrap_or_else(|| target.clone()));
    }
    if let Some(root) = deepest_containing(known, target) {
        return Some(root);
    }
    let dir = if target.is_dir() { target.as_path() } else { target.parent()? };
    Some(dir.ancestors().find(|d| d.join(".git").exists()).unwrap_or(dir).to_path_buf())
}

fn deepest_containing(roots: &[PathBuf], path: &Path) -> Option<PathBuf> {
    roots.iter().filter(|r| path.starts_with(r)).max_by_key(|r| r.components().count()).cloned()
}

// ── single instance ────────────────────────────────────────────────────────────

/// Dev is a separate bundle and process, even when launched directly from Finder.
pub fn dev_mode() -> bool {
    std::env::var_os("KIT_DEV").is_some() || std::env::current_exe().ok()
        .is_some_and(|exe| is_dev_executable(&exe))
}

fn is_dev_executable(exe: &Path) -> bool {
    exe.file_stem().is_some_and(|name| name == "kit-dev")
}

pub fn app_name() -> &'static str {
    if dev_mode() { "Kit Dev" } else { "Kit" }
}

/// A macOS bundle has one instance; Windows keeps each copy of kit.exe independent.
/// Development builds never hand their files to the installed app.
pub fn socket_path() -> Option<PathBuf> {
    if dev_mode() { return None; }
    if let Some(p) = std::env::var_os("KIT_SOCKET") {
        return Some(PathBuf::from(p));
    }
    #[cfg(windows)]
    {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let mut hash = DefaultHasher::new();
        std::env::current_exe().ok()?.hash(&mut hash);
        Some(std::env::temp_dir().join(format!("kit-{:016x}.sock", hash.finish())))
    }
    #[cfg(not(windows))]
    {
        bundle_path()?;
        Some(crate::settings::support_dir()?.join("kit.sock"))
    }
}

/// `…/Kit.app` when running from the bundle.
pub fn bundle_path() -> Option<PathBuf> {
    // Do not forward to or update the installed Kit from the development bundle.
    if dev_mode() { return None; }
    let exe = std::env::current_exe().ok()?.canonicalize().ok()?;
    exe.ancestors().find(|p| p.extension().is_some_and(|e| e == "app")).map(Path::to_path_buf)
}

fn forward(req: &Request, mut stream: UnixStream) -> io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(3)))?;
    writeln!(stream, "{}", serde_json::to_string(req)?)?;
    let mut reply = String::new();
    BufReader::new(stream).read_line(&mut reply)?;
    if reply.trim() != "ok" {
        return Err(io::Error::other("Kit did not acknowledge the request"));
    }
    Ok(())
}

#[cfg(target_os = "macos")]
pub fn forward_to_bundle(req: &Request) -> bool {
    socket_path().and_then(|path| UnixStream::connect(path).ok()).is_some_and(|stream| forward(req, stream).is_ok())
}

pub enum Instance {
    Forwarded,
    New(Option<UnixListener>),
}

pub fn instance(req: &Request) -> io::Result<Instance> {
    let Some(path) = socket_path() else { return Ok(Instance::New(None)) };
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    // Two simultaneous starts must agree on who serves the socket, including when
    // a previous process left a stale socket behind. The guard covers just startup.
    let guard = std::fs::File::options().read(true).write(true).create(true).truncate(false).open(path.with_added_extension("lock"))?;
    guard.lock()?;
    match UnixStream::connect(&path) {
        Ok(stream) => {
            forward(req, stream)?;
            return Ok(Instance::Forwarded);
        }
        Err(e) if e.kind() == io::ErrorKind::ConnectionRefused && is_socket_file(&path) => std::fs::remove_file(&path)?,
        Err(_) => {}
    }
    Ok(Instance::New(Some(UnixListener::bind(path)?)))
}

fn is_socket_file(path: &Path) -> bool {
    let Ok(meta) = std::fs::symlink_metadata(path) else { return false };
    #[cfg(unix)]
    {
        use std::os::unix::fs::FileTypeExt;
        meta.file_type().is_socket()
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // Windows stores AF_UNIX sockets as non-symlink reparse points.
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 && !meta.file_type().is_symlink()
    }
}

/// Block for the next request on `listener` (run on a background thread).
pub fn accept(listener: &UnixListener) -> Option<Request> {
    let (stream, _) = listener.accept().ok()?;
    stream.set_read_timeout(Some(Duration::from_secs(3))).ok()?;
    let mut line = String::new();
    let mut reader = BufReader::new(&stream);
    reader.read_line(&mut line).ok()?;
    let req = serde_json::from_str(line.trim()).ok()?;
    _ = (&stream).write_all(b"ok\n");
    Some(req)
}

pub fn remove_socket() {
    if let Some(p) = socket_path() {
        _ = std::fs::remove_file(p);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(target_os = "macos")]
    fn development_has_separate_data_and_no_installed_socket() {
        assert!(is_dev_executable(Path::new("/tmp/Kit Dev.app/Contents/MacOS/kit-dev")));
        assert!(!is_dev_executable(Path::new("/Applications/Kit.app/Contents/MacOS/kit")));
        if std::env::var_os("KIT_TEST_DEV_CHILD").is_some() {
            let home = PathBuf::from(std::env::var_os("HOME").unwrap());
            let data = home.join("Library/Application Support/Kit Dev");
            assert_eq!(app_name(), "Kit Dev");
            assert!(socket_path().is_none());
            assert!(bundle_path().is_none());
            assert_eq!(crate::settings::path(), Some(data.join("settings.json")));
            assert_eq!(crate::themes::user_dir(), Some(data.join("themes")));
            assert_eq!(crate::backdrop::dir(), Some(data.join("backdrops")));
            return;
        }
        // Child process: no environment mutation in the parallel test runner.
        let home = tempfile::tempdir().unwrap();
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .env("KIT_TEST_DEV_CHILD", "1")
            .env("KIT_DEV", "1")
            .env("HOME", home.path())
            .env_remove("KIT_SETTINGS")
            .env("KIT_SOCKET", home.path().join("installed.sock"))
            .args(["--exact", "launch::tests::development_has_separate_data_and_no_installed_socket", "--nocapture"])
            .output().unwrap();
        assert!(out.status.success(), "{}\n{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        assert!(String::from_utf8_lossy(&out.stdout).contains("1 passed"));
    }

    fn parse(args: &[&str], cwd: &Path) -> Request {
        parse_args(args.iter().map(|s| s.to_string()), cwd)
    }

    #[test]
    fn forms() {
        let tmp = std::env::temp_dir().join(format!("kit-launch-{}", std::process::id()));
        let file = tmp.join("src/A.kt");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "class A\n").unwrap();
        let tmp = dunce::canonicalize(tmp).unwrap();
        let file = dunce::canonicalize(file).unwrap();

        // T3 / VS Code style
        let r = parse(&["--goto", &format!("{}:12:5", file.display())], Path::new("/"));
        assert_eq!((r.target.as_deref(), r.line, r.col), (Some(file.as_path()), Some(12), Some(5)));
        let r = parse(&["--new-window", tmp.to_str().unwrap()], Path::new("/"));
        assert_eq!((r.target.as_deref(), r.line), (Some(tmp.as_path()), None));
        // Zed style, relative
        let r = parse(&["src/A.kt:3"], &tmp);
        assert_eq!((r.target.as_deref(), r.line, r.col), (Some(file.as_path()), Some(3), None));
        // JetBrains style: 0-based column
        let r = parse(&[tmp.to_str().unwrap(), "--line", "7", "--column", "0", file.to_str().unwrap()], Path::new("/"));
        assert_eq!((r.root.as_deref(), r.target.as_deref(), r.line, r.col), (Some(tmp.as_path()), Some(file.as_path()), Some(7), Some(1)));

        // Root: a known project holding the file wins; else the git repo; else its folder.
        let r = parse(&[file.to_str().unwrap()], Path::new("/"));
        assert_eq!(resolve_root(&r, &[tmp.clone()]), Some(tmp.clone()));
        assert_eq!(resolve_root(&r, &[]), Some(tmp.join("src")));
        std::fs::create_dir_all(tmp.join(".git")).unwrap();
        assert_eq!(resolve_root(&r, &[]), Some(tmp.clone()));
        _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn argumentless_dev_launch_leaves_room_for_the_startup_workspace() {
        let directory = tempfile::tempdir().unwrap();
        let cwd = dunce::canonicalize(directory.path()).unwrap();
        assert!(startup_request([], &cwd, true).is_empty());
        if !cfg!(windows) {
            assert_eq!(startup_request([], &cwd, false).target, Some(cwd.clone()));
        }
        assert!(startup_request([], Path::new("/"), false).is_empty());
        assert_eq!(startup_request([".".to_owned()], &cwd, true).target, Some(cwd));
    }
}
