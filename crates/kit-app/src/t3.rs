//! Agent threads in T3 Code, through its `t3` CLI: which threads are open, and sending one a
//! message. Both block on the CLI, so call them off the main thread.

use serde::Deserialize;
use std::ffi::OsStr;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(Clone, Debug, PartialEq)]
pub struct Thread {
    pub id: String,
    pub title: String,
    /// `running`, `completed`, … as T3 reports it.
    pub status: String,
    pub link: Option<String>,
    /// Unix seconds of the thread's last activity.
    pub updated: u64,
    /// The folder whose T3 project the thread belongs to.
    pub project: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Row {
    thread_id: String,
    title: String,
    #[serde(default)]
    status: String,
    #[serde(default)]
    link: Option<String>,
    #[serde(default)]
    settled: bool,
    #[serde(default)]
    parent_thread_id: Option<String>,
    #[serde(default)]
    updated_at: String,
}

/// What one look at the T3 projects found.
#[derive(Debug, Default)]
pub struct Scan {
    /// The open (not settled) top-level threads, most recently active first.
    pub threads: Vec<Thread>,
    /// Folders in no T3 project: no need to ask about them again.
    pub outside: Vec<PathBuf>,
    /// The first other failure, when no folder gave a thread.
    pub error: Option<String>,
}

/// The open threads of the T3 projects holding `dirs`; one `t3` process per folder, run side
/// by side.
pub fn scan(dirs: &[PathBuf]) -> Scan {
    scan_via(&binary(), dirs)
}

fn scan_via(t3: &Path, dirs: &[PathBuf]) -> Scan {
    let lists: Vec<Result<Vec<Thread>, String>> = std::thread::scope(|s| {
        let running: Vec<_> = dirs.iter().map(|d| s.spawn(move || list(t3, d))).collect();
        running.into_iter().map(|h| h.join().unwrap_or_else(|_| Err(crate::t("t3 got stuck").to_string()))).collect()
    });
    let mut scan = Scan::default();
    for (dir, list) in dirs.iter().zip(lists) {
        match list {
            Ok(found) => {
                for t in found {
                    if !scan.threads.iter().any(|seen| seen.id == t.id) {
                        scan.threads.push(t);
                    }
                }
            }
            Err(e) if e.starts_with(NO_PROJECT) => scan.outside.push(dir.clone()),
            Err(e) => {
                scan.error.get_or_insert(e);
            }
        }
    }
    if !scan.threads.is_empty() {
        scan.error = None;
    }
    scan.threads.sort_by(|a, b| b.updated.cmp(&a.updated));
    scan
}

/// How `t3 thread list` says a folder is in no project.
const NO_PROJECT: &str = "No T3 Code project matches";


/// Exact thread lookup, including completed/delegated threads and threads from other projects.
/// The process inspector only needs metadata, never the conversation itself.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct ThreadDetails {
    pub title: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub link: Option<String>,
}

pub fn thread_details(id: &str) -> Result<ThreadDetails, String> {
    #[derive(Deserialize)]
    struct Show { thread: ThreadDetails }
    let json = run(&binary(), [OsStr::new("thread"), OsStr::new("show"), OsStr::new(id), OsStr::new("--json"), OsStr::new("--messages"), OsStr::new("0")], None)?;
    serde_json::from_str::<Show>(&json).map(|s| s.thread).map_err(|e| tf!("unexpected output from t3: {e}", e = e))
}

/// Queue `message` as the thread's next turn; a busy thread is not interrupted.
pub fn send(thread: &str, message: &str) -> Result<(), String> {
    send_via(&binary(), thread, message)
}

fn send_via(t3: &Path, thread: &str, message: &str) -> Result<(), String> {
    run(t3, [OsStr::new("thread"), OsStr::new("send"), OsStr::new(thread), OsStr::new("-")], Some(message)).map(|_| ())
}

fn list(t3: &Path, dir: &Path) -> Result<Vec<Thread>, String> {
    let json = run(t3, [OsStr::new("thread"), OsStr::new("list"), OsStr::new("--json"), OsStr::new("--project"), dir.as_os_str()], None)?;
    let project = dir.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    parse(&json, &project)
}

fn parse(json: &str, project: &str) -> Result<Vec<Thread>, String> {
    let rows: Vec<Row> = serde_json::from_str(json).map_err(|e| tf!("unexpected output from t3: {e}", e = e))?;
    Ok(rows
        .into_iter()
        .filter(|r| !r.settled && r.parent_thread_id.is_none())
        .map(|r| Thread {
            id: r.thread_id,
            title: r.title,
            status: r.status,
            link: r.link,
            updated: unix_seconds(&r.updated_at).unwrap_or(0),
            project: project.to_string(),
        })
        .collect())
}

fn run<'a>(t3: &Path, args: impl IntoIterator<Item = &'a OsStr>, stdin: Option<&str>) -> Result<String, String> {
    let mut command = Command::new(t3);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = command
        .args(args)
        .stdin(if stdin.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| match e.kind() {
            ErrorKind::NotFound => crate::t("t3 not found: is T3 Code installed?").to_string(),
            _ => tf!("cannot start t3: {e}", e = e),
        })?;
    if let (Some(text), Some(mut pipe)) = (stdin, child.stdin.take()) {
        pipe.write_all(text.as_bytes()).map_err(|e| tf!("cannot write to t3: {e}", e = e))?;
    }
    let out = child.wait_with_output().map_err(|e| tf!("t3 failed: {e}", e = e))?;
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    if out.status.success() {
        return Ok(stdout);
    }
    let stderr = String::from_utf8_lossy(&out.stderr);
    let reason = stderr.lines().chain(stdout.lines()).map(str::trim).find(|l| !l.is_empty());
    Err(reason.map_or_else(|| tf!("t3 failed ({status})", status = out.status), str::to_string))
}

/// A desktop launch may not inherit T3's CLI directory on PATH.
/// `KIT_T3` points elsewhere, e.g. at a stub while testing.
fn binary() -> PathBuf {
    if let Some(t3) = std::env::var_os("KIT_T3") {
        return PathBuf::from(t3);
    }
    if crate::launch::dev_mode() {
        return PathBuf::from(if cfg!(windows) { "kit-dev-has-no-t3" } else { "/usr/bin/false" });
    }
    let names: &[&str] = if cfg!(windows) { &["t3.exe", "t3.cmd"] } else { &["t3"] };
    dirs::home_dir()
        .and_then(|home| {
            let bin = home.join(".t3").join("bin");
            names.iter().map(|name| bin.join(name)).find(|path| path.is_file())
        })
        .unwrap_or_else(|| PathBuf::from("t3"))
}

/// `2026-12-07T08:27:26.992Z` → unix seconds (UTC).
fn unix_seconds(iso: &str) -> Option<u64> {
    let num = |r: std::ops::Range<usize>| iso.get(r)?.parse::<i64>().ok();
    let (y, m, d) = (num(0..4)?, num(5..7)?, num(8..10)?);
    let (h, min, s) = (num(11..13)?, num(14..16)?, num(17..19)?);
    // Days from the civil date (Howard Hinnant's algorithm).
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * ((m + 9) % 12) + 2) / 5 + d - 1;
    let days = era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468;
    u64::try_from(days * 86_400 + h * 3_600 + min * 60 + s).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_only_open_top_level_threads() {
        let json = r#"[
            {"threadId":"a","title":"Kit","status":"running","link":"https://t3/a","settled":false,"parentThreadId":null,"updatedAt":"2026-12-07T08:27:26.992Z","itemCount":4},
            {"threadId":"b","title":"Klaar","status":"completed","settled":true,"parentThreadId":null,"updatedAt":"2026-12-07T08:00:00.000Z"},
            {"threadId":"c","title":"Delegate","status":"running","settled":false,"parentThreadId":"a","updatedAt":"2026-12-07T08:00:00.000Z"}
        ]"#;
        let threads = parse(json, "kit").unwrap();
        assert_eq!(threads.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), ["a"], "settled threads and delegates stay out");
        assert_eq!((threads[0].status.as_str(), threads[0].link.as_deref(), threads[0].project.as_str()), ("running", Some("https://t3/a"), "kit"));
        assert_eq!(threads[0].updated, 1_796_632_046);
    }

    /// An executable shell script `name` in `dir`.
    #[cfg(unix)]
    fn stub(dir: &Path, name: &str, body: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        std::fs::create_dir_all(dir).unwrap();
        let path = dir.join(name);
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    /// A batch file `name.cmd` in `dir`.
    #[cfg(windows)]
    fn stub(dir: &Path, name: &str, body: &str) -> PathBuf {
        std::fs::create_dir_all(dir).unwrap();
        let path = dir.join(name).with_extension("cmd");
        std::fs::write(&path, format!("@echo off\r\n{body}\r\n")).unwrap();
        path
    }

    #[test]
    #[cfg(unix)]
    fn a_scan_merges_projects_and_remembers_folders_outside_t3() {
        let dir = std::env::temp_dir().join(format!("kit-t3-scan-{}", std::process::id()));
        let t3 = stub(
            &dir,
            "t3",
            r#"case "$5" in
  */api) echo '[{"threadId":"a","title":"A","updatedAt":"2026-12-07T08:00:00Z"},{"threadId":"b","title":"B","updatedAt":"2026-12-07T09:00:00Z"}]';;
  */api/sub) echo '[{"threadId":"a","title":"A","updatedAt":"2026-12-07T08:00:00Z"}]';;
  */docs) echo "No T3 Code project matches '$5'. Pass a project id or a path inside a project." >&2; exit 1;;
  *) echo 'T3 Code is not running.' >&2; exit 1;;
esac"#,
        );
        let at = |names: &[&str]| names.iter().map(|n| PathBuf::from("/p").join(n)).collect::<Vec<_>>();
        let scan = scan_via(&t3, &at(&["api", "api/sub", "docs"]));
        assert_eq!(scan.threads.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), ["b", "a"], "newest first, once each");
        assert_eq!(scan.outside, at(&["docs"]));
        assert_eq!(scan.error, None);
        let down = scan_via(&t3, &at(&["other"]));
        assert_eq!((down.threads.len(), down.error.as_deref()), (0, Some("T3 Code is not running.")));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn sending_pipes_the_message_and_reports_t3_errors() {
        let dir = std::env::temp_dir().join(format!("kit-t3-{}", std::process::id()));
        let stub = |name: &str, body: &str| stub(&dir, name, body);
        let got = dir.join("got");
        #[cfg(unix)]
        let (ok, busy) = (
            stub("ok", &format!("echo \"$@\" > '{0}'; cat >> '{0}'", got.display())),
            stub("busy", "echo 'Thread t1 not found.' >&2; exit 1"),
        );
        #[cfg(windows)]
        let (ok, busy) = (
            stub("ok", concat!(
                "set \"KIT_STUB_OUTPUT=%~dp0got\"\r\n",
                "set \"KIT_STUB_ARGS=%~1 %~2 %~3 %~4\"\r\n",
                "if not \"%~5\"==\"\" exit /b 2\r\n",
                "powershell.exe -NoProfile -NonInteractive -Command \"[IO.File]::WriteAllText($env:KIT_STUB_OUTPUT, $env:KIT_STUB_ARGS + [char]10 + [Console]::In.ReadToEnd())\""
            )),
            stub("busy", "echo Thread t1 not found. 1>&2\r\nexit /b 1"),
        );
        send_via(&ok, "t1", "1. `A.kt:3`\n   hernoem").unwrap();
        assert_eq!(std::fs::read_to_string(&got).unwrap(), "thread send t1 -\n1. `A.kt:3`\n   hernoem");
        assert_eq!(send_via(&busy, "t1", "x"), Err("Thread t1 not found.".to_string()));
        assert!(send_via(&dir.join("missing"), "t1", "x").unwrap_err().contains("not found"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn iso_times_become_unix_seconds() {
        assert_eq!(unix_seconds("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(unix_seconds("2000-03-01T00:00:01.5Z"), Some(951_868_801));
        assert_eq!(unix_seconds("gisteren"), None);
    }
}
