//! Workspace-local TCP listeners on macOS. A process is identified by its PID *and*
//! kernel start time; neither a reused PID nor a guessed workspace match is stoppable.

use crate::project::Project;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Identity {
    pub pid: i32,
    pub seconds: u64,
    pub micros: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Checkout {
    pub repo: PathBuf,
    pub path: PathBuf,
    pub label: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Agent {
    pub t3: Option<String>,
    pub codex: Option<String>,
    pub exact: bool,
    pub thread: Option<crate::t3::ThreadDetails>,
}

impl Agent {
    /// The Codex desktop app handles codex://threads/<id>. Keep T3's own link
    /// authoritative where a T3 marker exists; provider session IDs are distinct.
    pub fn codex_link(&self) -> Option<String> {
        if self.t3.is_some() { return None; }
        self.codex.as_ref().filter(|id| safe_thread_id(id)).map(|id| format!("codex://threads/{id}"))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listener {
    pub identity: Identity,
    pub name: String,
    pub service: Option<String>,
    /// macOS physical memory footprint in bytes. None when the kernel denies access.
    pub memory_bytes: Option<u64>,
    pub cwd: PathBuf,
    pub checkout: Checkout,
    pub confirmed: bool,
    pub ports: Vec<Endpoint>,
    pub agent: Option<Agent>,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Endpoint {
    pub host: String,
    pub port: u16,
}

impl Endpoint {
    pub fn address(&self) -> String {
        let host = if self.host == "*" { "localhost" } else { &self.host };
        format!("{host}:{}", self.port)
    }
    pub fn url(&self) -> String { format!("http://{}", self.address()) }
}

impl Listener {
    pub fn repo_name(&self) -> String {
        self.checkout.repo.file_name().unwrap_or_default().to_string_lossy().into_owned()
    }
    pub fn title(&self) -> String { self.service.clone().unwrap_or_else(|| self.repo_name()) }
    pub fn memory_label(&self) -> String { format_memory(self.memory_bytes) }
    pub fn port_label(&self) -> String {
        self.ports.iter().map(|p| p.port).collect::<BTreeSet<_>>().into_iter().map(|p| format!(":{p}")).collect::<Vec<_>>().join(", ")
    }
}

/// Group by identity rather than by display name: two repositories may share a
/// basename, and two unrelated conversations may have the same title.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GroupMode {
    Flat,
    #[default]
    Repository,
    Thread,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum GroupKey {
    Flat,
    Repository(PathBuf),
    T3(String),
    Codex(String),
    UnknownThread,
}

impl GroupMode {
    pub fn key(self, row: &Listener) -> GroupKey {
        match self {
            Self::Flat => GroupKey::Flat,
            Self::Repository => GroupKey::Repository(row.checkout.repo.clone()),
            Self::Thread => row.agent.as_ref().and_then(|agent| agent.t3.clone().map(GroupKey::T3)
                .or_else(|| agent.codex.clone().map(GroupKey::Codex))).unwrap_or(GroupKey::UnknownThread),
        }
    }
}

pub struct Group<'a> {
    pub key: GroupKey,
    pub title: String,
    pub link: Option<String>,
    pub rows: Vec<&'a Listener>,
}

impl Group<'_> {
    /// Sum only measured footprints; use a lower bound if a measurement was unavailable.
    /// This is a sum of per-process memory, not a unique physical-memory measurement.
    pub fn memory_label(&self) -> String {
        let mut measured = 0usize;
        let mut sum = 0u64;
        for row in &self.rows {
            if let Some(bytes) = row.memory_bytes {
                measured += 1;
                sum = sum.saturating_add(bytes);
            }
        }
        if measured == 0 { return format_memory(None); }
        let label = format_memory(Some(sum));
        if measured < self.rows.len() { format!("≥ {label}") } else { label }
    }
}

pub fn group_rows<'a>(rows: impl IntoIterator<Item = &'a Listener>, mode: GroupMode) -> Vec<Group<'a>> {
    let mut by_key = BTreeMap::<GroupKey, Vec<&Listener>>::new();
    for row in rows { by_key.entry(mode.key(row)).or_default().push(row); }
    let mut groups: Vec<_> = by_key.into_iter().map(|(key, rows)| {
        let (title, link) = match &key {
            GroupKey::Flat => (String::new(), None),
            GroupKey::Repository(_) => (rows[0].repo_name(), None),
            GroupKey::T3(id) => {
                // If an individual scan could not resolve a thread, another row with
                // the same ID may still have its cached title/link.
                let details = rows.iter().filter_map(|row| row.agent.as_ref()?.thread.as_ref());
                let title = details.clone().find(|d| !d.title.is_empty()).map(|d| d.title.clone())
                    .unwrap_or_else(|| format!("T3 Code · {id}"));
                let link = details.filter_map(|d| d.link.clone()).next();
                (title, link)
            }
            GroupKey::Codex(id) => (format!("Codex · {id}"), rows.iter().find_map(|row| row.agent.as_ref()?.codex_link())),
            GroupKey::UnknownThread => (crate::t("No thread detected").to_string(), None),
        };
        Group { key, title, link, rows }
    }).collect();
    groups.sort_by_key(|g| (g.key == GroupKey::UnknownThread, g.title.to_lowercase(), g.key.clone()));
    // Distinguish repositories with the same basename in the same workspace.
    if mode == GroupMode::Repository {
        let mut counts = HashMap::new();
        for g in &groups { *counts.entry(g.title.clone()).or_insert(0) += 1; }
        for g in &mut groups {
            if counts[&g.title] > 1 && let GroupKey::Repository(path) = &g.key {
                g.title = path.to_string_lossy().into_owned();
            }
        }
    }
    groups
}

/// Decimal KB/MB/GB, as in macOS Activity Monitor. Missing data isn't zero.
pub fn format_memory(bytes: Option<u64>) -> String {
    let Some(bytes) = bytes else { return "—".into(); };
    let bytes = bytes as f64;
    if bytes >= 1_000_000_000.0 { format!("{:.2} GB", bytes / 1_000_000_000.0) }
    else if bytes >= 1_000_000.0 { format!("{:.1} MB", bytes / 1_000_000.0) }
    else if bytes >= 1_000.0 { format!("{:.1} KB", bytes / 1_000.0) }
    else { format!("{bytes:.0} B") }
}

#[derive(Clone, Debug, Default)]
pub struct Scan {
    pub listeners: Vec<Listener>,
    pub error: Option<String>,
}

fn checkouts(project: &Project) -> Vec<Checkout> {
    let repos = if project.members.is_empty() { vec![project.root.clone()] } else { project.members.clone() };
    let mut result = Vec::new();
    for repo in repos {
        let repo = repo.canonicalize().unwrap_or(repo);
        if let Ok(worktrees) = crate::git::worktrees(&repo)
            && worktrees.iter().any(|wt| wt.path.canonicalize().unwrap_or_else(|_| wt.path.clone()) == repo)
        {
            for wt in worktrees {
                let label = wt.label();
                let path = wt.path.canonicalize().unwrap_or(wt.path);
                result.push(Checkout { repo: repo.clone(), path, label });
            }
        }
        if !result.iter().any(|c| c.repo == repo && c.path == repo) {
            let label = repo.file_name().unwrap_or_default().to_string_lossy().into_owned();
            result.push(Checkout { repo: repo.clone(), path: repo, label });
        }
    }
    result
}

fn matching<'a>(path: &Path, checkouts: &'a [Checkout]) -> Option<&'a Checkout> {
    checkouts.iter().filter(|c| path.starts_with(&c.path)).max_by_key(|c| c.path.components().count())
}

#[derive(Debug, Default)]
struct SocketProcess {
    name: String,
    endpoints: BTreeSet<Endpoint>,
}

fn parse_listeners(out: &str) -> BTreeMap<i32, SocketProcess> {
    let mut processes = BTreeMap::<i32, SocketProcess>::new();
    let mut pid = None;
    for field in out.lines() {
        if let Some(p) = field.strip_prefix('p') {
            pid = p.parse::<i32>().ok().filter(|p| *p > 1);
            if let Some(p) = pid { processes.entry(p).or_default(); }
        } else if let Some(p) = pid.and_then(|p| processes.get_mut(&p)) {
            if let Some(name) = field.strip_prefix('c') {
                p.name = name.to_string();
            } else if let Some(addr) = field.strip_prefix('n') {
                // lsof -sTCP:LISTEN only reports listeners; discard malformed names.
                if let Some((host, port)) = addr.rsplit_once(':')
                    && let Ok(port) = port.parse::<u16>()
                    && !host.is_empty() && port != 0
                {
                    p.endpoints.insert(Endpoint { host: host.to_string(), port });
                }
            }
        }
    }
    processes.retain(|_, p| !p.endpoints.is_empty());
    processes
}

fn safe_thread_id(id: &str) -> bool {
    id.len() == 36 && id.bytes().enumerate().all(|(i, b)| if [8, 13, 18, 23].contains(&i) { b == b'-' } else { b.is_ascii_hexdigit() })
}

#[cfg(target_os = "macos")]
mod system {
    use super::*;
    use std::ffi::OsStr;
    use std::mem::{MaybeUninit, size_of};
    use std::os::unix::ffi::OsStrExt;

    #[derive(Clone, Copy)]
    pub(super) struct Info {
        pub identity: Identity,
        pub parent: i32,
        pub owned: bool,
    }

    fn pid_info<T>(pid: i32, flavor: i32) -> Option<T> {
        let mut value = MaybeUninit::<T>::uninit();
        let size = size_of::<T>() as i32;
        // The kernel fills exactly the structure associated with this libproc flavor.
        let read = unsafe { libc::proc_pidinfo(pid, flavor, 0, value.as_mut_ptr().cast(), size) };
        (read == size).then(|| unsafe { value.assume_init() })
    }

    pub(super) fn info(pid: i32) -> Option<Info> {
        let b: libc::proc_bsdinfo = pid_info(pid, libc::PROC_PIDTBSDINFO)?;
        let uid = unsafe { libc::geteuid() };
        Some(Info {
            identity: Identity { pid, seconds: b.pbi_start_tvsec, micros: b.pbi_start_tvusec },
            parent: b.pbi_ppid as i32,
            owned: b.pbi_uid == uid && b.pbi_ruid == uid,
        })
    }

    pub(super) fn memory(pid: i32) -> Option<u64> {
        // The physical footprint is the memory charged to this process by macOS.
        // It includes compressed memory and is not virtual address-space size.
        let mut usage = MaybeUninit::<libc::rusage_info_v0>::uninit();
        let result = unsafe {
            libc::proc_pid_rusage(pid, libc::RUSAGE_INFO_V0, usage.as_mut_ptr().cast())
        };
        (result == 0).then(|| unsafe { usage.assume_init().ri_phys_footprint })
    }

    pub(super) fn cwd(pid: i32) -> Option<PathBuf> {
        let v: libc::proc_vnodepathinfo = pid_info(pid, libc::PROC_PIDVNODEPATHINFO)?;
        let bytes: Vec<u8> = v.pvi_cdir.vip_path.into_iter().flatten().map(|b| b as u8).take_while(|b| *b != 0).collect();
        if bytes.is_empty() { return None; }
        let path = PathBuf::from(OsStr::from_bytes(&bytes));
        Some(path.canonicalize().unwrap_or(path))
    }

    // KERN_PROCARGS2 returns argc, executable, NUL padding, argv and environment. Only
    // retain two whitelisted, UUID-shaped values; never display/log the raw environment.
    pub(super) fn args(pid: i32) -> Option<Vec<u8>> {
        let mut mib = [libc::CTL_KERN, libc::KERN_ARGMAX];
        let mut max = 0i32;
        let mut size = size_of::<i32>();
        if unsafe { libc::sysctl(mib.as_mut_ptr(), 2, (&mut max as *mut i32).cast(), &mut size, std::ptr::null_mut(), 0) } != 0 || !(4..=16_777_216).contains(&max) {
            return None;
        }
        let mut data = vec![0u8; max as usize];
        let mut length = data.len();
        let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid];
        if unsafe { libc::sysctl(mib.as_mut_ptr(), 3, data.as_mut_ptr().cast(), &mut length, std::ptr::null_mut(), 0) } != 0 { return None; }
        data.truncate(length);
        Some(data)
    }

    pub(super) fn agent(pid: i32) -> Option<Agent> { parse_agent(&args(pid)?) }

    pub(super) fn signal(identity: Identity, force: bool) -> Result<(), String> {
        if identity.pid <= 1 || identity.pid == std::process::id() as i32 { return Err(crate::t("Process is not stoppable").into()); }
        let Some(current) = info(identity.pid) else { return Err(crate::t("Process has already exited").into()); };
        if current.identity != identity || !current.owned { return Err(crate::t("Process identity changed; refresh the list").into()); }
        // Never target Kit or its own launching process chain.
        let mut ancestor = std::process::id() as i32;
        for _ in 0..64 {
            if ancestor <= 1 { break; }
            if ancestor == identity.pid { return Err(crate::t("Process is not stoppable").into()); }
            let Some(p) = info(ancestor) else { break; };
            ancestor = p.parent;
        }
        let sig = if force { libc::SIGKILL } else { libc::SIGTERM };
        if unsafe { libc::kill(identity.pid, sig) } == 0 { Ok(()) } else { Err(std::io::Error::last_os_error().to_string()) }
    }
}

fn proc_parts(data: &[u8]) -> Option<(Vec<&[u8]>, &[u8])> {
    let argc = i32::from_ne_bytes(data.get(..4)?.try_into().ok()?);
    if !(1..=32768).contains(&argc) { return None; }
    let exec_end = data.get(4..)?.iter().position(|b| *b == 0)? + 4;
    let mut pos = exec_end + 1;
    while data.get(pos) == Some(&0) { pos += 1; }
    let mut argv = Vec::new();
    for _ in 0..argc {
        let end = pos + data.get(pos..)?.iter().position(|b| *b == 0)?;
        argv.push(data.get(pos..end)?);
        pos = end + 1;
    }
    Some((argv, data.get(pos..)?))
}

fn parse_agent(data: &[u8]) -> Option<Agent> {
    let (_, env) = proc_parts(data)?;
    let mut agent = Agent { t3: None, codex: None, exact: true, thread: None };
    for field in env.split(|b| *b == 0).take_while(|e| !e.is_empty()) {
        let Ok(value) = std::str::from_utf8(field) else { continue; };
        for (prefix, dest) in [("T3CODE_THREAD_ID=", &mut agent.t3), ("CODEX_THREAD_ID=", &mut agent.codex)] {
            if let Some(id) = value.strip_prefix(prefix).filter(|id| safe_thread_id(id)) { *dest = Some(id.to_string()); }
        }
    }
    (agent.t3.is_some() || agent.codex.is_some()).then_some(agent)
}

/// Recognize common development server/worker commands without retaining arbitrary
/// command-line arguments or environment values (which may contain credentials).
fn service_name(data: &[u8], runtime: &str) -> Option<String> {
    let (args, env) = proc_parts(data)?;
    let args: Vec<_> = args.iter().filter_map(|a| std::str::from_utf8(a).ok()).collect();
    let valid_name = |s: &str| !s.is_empty() && s.len() <= 64 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.$".contains(&b));
    if runtime.eq_ignore_ascii_case("java") {
        for (suffix, label) in [
            (".GradleDaemon", crate::t("Gradle daemon")), (".GradleWrapperMain", crate::t("Gradle wrapper")),
            (".GradleWorkerMain", crate::t("Gradle worker")), (".KotlinCompileDaemon", crate::t("Kotlin compiler")),
        ] {
            if args.iter().any(|a| a.ends_with(suffix)) { return Some(label.into()); }
        }
        if let Some(class) = args.iter().rev().find(|a| valid_name(a) && a.contains('.') && (a.ends_with("Application") || a.ends_with("ApplicationKt"))) {
            return Some(class.rsplit('.').next()?.trim_end_matches("Kt").to_string());
        }
    }
    if ["node", "bun"].iter().any(|name| runtime.eq_ignore_ascii_case(name))
        && args.iter().any(|a| matches!(a.rsplit('/').next(), Some("vite" | "vite.js")))
    {
        // A module-aware dev server often inherits MODULE (e.g. CRM or portal).
        let module = env.split(|b| *b == 0).take_while(|e| !e.is_empty())
            .filter_map(|e| std::str::from_utf8(e).ok()).find_map(|e| e.strip_prefix("MODULE=").filter(|s| valid_name(s)));
        return Some(module.map_or_else(|| "Vite".to_string(), |m| format!("Vite · {m}")));
    }
    None
}

#[cfg(target_os = "macos")]
pub fn scan(project: &Project, previous: &[Listener]) -> Scan {
    let checkouts = checkouts(project);
    let output = match Command::new("/usr/sbin/lsof").args(["-nP", "-iTCP", "-sTCP:LISTEN", "-Fpcn"]).output() {
        Ok(o) if o.status.success() || (o.status.code() == Some(1) && o.stderr.is_empty()) => o.stdout,
        Ok(o) => return Scan { error: Some(String::from_utf8_lossy(&o.stderr).trim().to_string()), ..Default::default() },
        Err(e) => return Scan { error: Some(e.to_string()), ..Default::default() },
    };
    let mut listeners = Vec::new();
    let mut threads = HashMap::new();
    for (pid, socket) in parse_listeners(&String::from_utf8_lossy(&output)) {
        let Some(info) = system::info(pid).filter(|p| p.owned) else { continue; };
        if pid == std::process::id() as i32 { continue; }
        let cwd = system::cwd(pid).unwrap_or_default();
        let own = matching(&cwd, &checkouts);
        let mut parents = Vec::new();
        let mut parent = info.parent;
        for _ in 0..12 {
            if parent <= 1 { break; }
            let Some(p) = system::info(parent).filter(|p| p.owned) else { break; };
            parents.push(parent);
            if p.parent == parent { break; }
            parent = p.parent;
        }
        let probable = if own.is_none() {
            parents.iter().find_map(|p| system::cwd(*p).and_then(|path| matching(&path, &checkouts)))
        } else { None };
        let Some(checkout) = own.or(probable).cloned() else { continue; };
        let prior_agent = previous.iter().find(|p| p.identity == info.identity).and_then(|p| p.agent.clone());
        let args = system::args(pid);
        let service = args.as_deref().and_then(|args| service_name(args, &socket.name));
        let mut agent = args.as_deref().and_then(parse_agent).or_else(|| prior_agent.clone().filter(|a| a.exact)).or_else(|| {
            let mut a = parents.iter().find_map(|p| system::agent(*p))?;
            a.exact = false;
            Some(a)
        }).or(prior_agent.clone());
        if let Some(a) = &mut agent
            && let Some(id) = &a.t3
        {
            // Lookup by ID, not project: Kit itself may be the thread's project. Keep a
            // previously resolved link if T3 is temporarily offline or the thread settled.
            a.thread = threads.entry(id.clone()).or_insert_with(|| crate::t3::thread_details(id).ok()).clone()
                .or_else(|| prior_agent.filter(|p| p.t3.as_ref() == Some(id)).and_then(|p| p.thread));
        }
        let memory_bytes = system::memory(pid);
        // Check again: the PID may have vanished/reused while collecting metadata.
        if system::info(pid).is_none_or(|p| p.identity != info.identity || !p.owned) { continue; }
        listeners.push(Listener { identity: info.identity, name: socket.name, service, memory_bytes, cwd, checkout, confirmed: own.is_some(), ports: socket.endpoints.into_iter().collect(), agent });
    }
    listeners.sort_by_key(|p| (p.repo_name().to_lowercase(), p.checkout.label.clone(), p.identity));
    Scan { listeners, error: None }
}

#[cfg(not(target_os = "macos"))]
pub fn scan(_: &Project, _: &[Listener]) -> Scan {
    Scan { error: Some(crate::t("Process detection is available on macOS").into()), ..Default::default() }
}

pub fn stop(listener: &Listener, force: bool) -> Result<(), String> {
    if !listener.confirmed { return Err(crate::t("Process is not stoppable").into()); }
    #[cfg(target_os = "macos")]
    {
        // The process's working directory must still belong to the confirmed checkout.
        if !system::cwd(listener.identity.pid).is_some_and(|cwd| cwd.starts_with(&listener.checkout.path)) {
            return Err(crate::t("Process identity changed; refresh the list").into());
        }
        // Recheck the kernel listener too, not just the PID and cwd from the old scan.
        // If the endpoint disappeared or changed since confirmation, do not signal.
        let output = Command::new("/usr/sbin/lsof").args(["-nP", "-a", "-p", &listener.identity.pid.to_string(), "-iTCP", "-sTCP:LISTEN", "-Fpcn"]).output().map_err(|e| e.to_string())?;
        let sockets = parse_listeners(&String::from_utf8_lossy(&output.stdout));
        if !output.status.success() || !sockets.get(&listener.identity.pid).is_some_and(|p| listener.ports.iter().all(|e| p.endpoints.contains(e))) {
            return Err(crate::t("Process listener changed; refresh the list").into());
        }
        system::signal(listener.identity, force)
    }
    #[cfg(not(target_os = "macos"))]
    { let _ = force; Err(crate::t("Process detection is available on macOS").into()) }
}

/// Request a graceful stop for each explicitly confirmed member independently.
/// A stale identity or other failure must not prevent stopping the remaining members.
pub fn stop_group(listeners: &[Listener]) -> Vec<(Identity, Result<(), String>)> {
    listeners.iter().map(|listener| (listener.identity, stop(listener, false))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_listeners_and_deduplicates_sockets() {
        let p = parse_listeners("p123\ncjava\nn*:8080\nn*:8080\nn[::1]:8081\np345\ncnode\nn127.0.0.1:5173\np999\ncother\n");
        assert_eq!(p.len(), 2);
        assert_eq!(p[&123].endpoints.len(), 2);
        assert_eq!(p[&345].endpoints.iter().next().unwrap().address(), "127.0.0.1:5173");
    }

    #[test]
    fn matches_deepest_checkout_not_similar_prefix() {
        let checkout = |s: &str| Checkout { repo: "/repo".into(), path: s.into(), label: s.into() };
        let paths = [checkout("/repo"), checkout("/repo/sub"), checkout("/other/worktree")];
        assert_eq!(matching(Path::new("/repo/sub/a"), &paths).unwrap().path, Path::new("/repo/sub"));
        assert!(matching(Path::new("/repo-other"), &paths).is_none());
        assert_eq!(matching(Path::new("/other/worktree/src"), &paths).unwrap().repo, Path::new("/repo"));
    }

    #[test]
    fn only_whitelisted_environment_ids_not_argv_are_read() {
        let id = "11111111-2222-3333-4444-555555555555";
        let mut data = 2i32.to_ne_bytes().to_vec();
        data.extend(format!("/bin/test\0\0\0test\0T3CODE_THREAD_ID={id}\0SECRET=never\0CODEX_THREAD_ID={id}\0\0").as_bytes());
        let agent = parse_agent(&data).unwrap();
        assert_eq!(agent.codex.as_deref(), Some(id));
        assert_eq!(agent.t3, None);
        assert_eq!(agent.codex_link().as_deref(), Some(format!("codex://threads/{id}").as_str()));
        let mut t3_agent = agent;
        t3_agent.t3 = Some(id.to_string());
        assert!(t3_agent.codex_link().is_none());
        assert!(safe_thread_id(id));
        assert!(!safe_thread_id("not-a-thread"));
    }

    #[test]
    fn recognizes_development_services_without_exposing_environment() {
        let fixture = |argv: &[&str], env: &str| {
            let mut bytes = (argv.len() as i32).to_ne_bytes().to_vec();
            bytes.extend(b"/bin/test\0\0");
            for arg in argv { bytes.extend(arg.as_bytes()); bytes.push(0); }
            bytes.extend(env.as_bytes()); bytes.push(0);
            bytes
        };
        let vite = fixture(&["node", "/a/node_modules/.bin/vite", "--port", "3001"], "MODULE=crm\0PRIVATE=secret");
        assert_eq!(service_name(&vite, "node").as_deref(), Some("Vite · crm"));
        let java = fixture(&["java", "-Dsecret=value", "be.marcando.api.MarcandoAPIApplicationKt"], "");
        assert_eq!(service_name(&java, "java").as_deref(), Some("MarcandoAPIApplication"));
        let daemon = fixture(&["java", "org.gradle.launcher.daemon.bootstrap.GradleDaemon"], "");
        assert_eq!(service_name(&daemon, "java").as_deref(), Some(crate::t("Gradle daemon")));
    }

    fn sample(pid: i32, repo: &str, checkout: &str, agent: Option<Agent>, memory: Option<u64>) -> Listener {
        Listener {
            identity: Identity { pid, seconds: 1, micros: 0 },
            name: "java".into(), service: None, memory_bytes: memory, cwd: checkout.into(),
            checkout: Checkout { repo: repo.into(), path: checkout.into(), label: "main".into() },
            confirmed: true, ports: vec![], agent,
        }
    }

    fn t3_agent(id: &str, title: Option<&str>) -> Agent {
        Agent { t3: Some(id.into()), codex: Some("other-provider-id".into()), exact: true,
            thread: title.map(|title| crate::t3::ThreadDetails { title: title.into(), status: "completed".into(), link: Some(format!("https://t3/{id}")) }) }
    }

    #[test]
    fn repositories_group_all_worktrees_by_path_not_basename() {
        let rows = [
            sample(1, "/work/api", "/work/api", None, Some(100_000_000)),
            sample(2, "/work/api", "/worktrees/fix", None, Some(200_000_000)),
            sample(3, "/other/api", "/other/api", None, None),
        ];
        let groups = group_rows(&rows, GroupMode::Repository);
        assert_eq!(groups.len(), 2);
        let group = groups.iter().find(|g| g.key == GroupKey::Repository("/work/api".into())).unwrap();
        assert_eq!(group.rows.iter().map(|p| p.identity.pid).collect::<Vec<_>>(), [1, 2]);
        assert_eq!(group.title, "/work/api");
        assert_eq!(group.memory_label(), "300.0 MB");
        assert_eq!(groups.iter().find(|g| g.key == GroupKey::Repository("/other/api".into())).unwrap().memory_label(), "—");
        assert_eq!(group_rows(&rows, GroupMode::Flat)[0].rows.len(), 3);
    }

    #[test]
    fn thread_groups_cross_repositories_preserve_ids_and_unknowns() {
        let id = "11111111-2222-3333-4444-555555555555";
        let another = "66666666-7777-8888-9999-aaaaaaaaaaaa";
        let rows = [
            sample(1, "/api", "/api", Some(t3_agent(id, None)), Some(500_000_000)),
            sample(2, "/vue", "/vue", Some(t3_agent(id, Some("Same title"))), None),
            sample(3, "/vue", "/vue", Some(t3_agent(another, Some("Same title"))), Some(800_000_000)),
            sample(4, "/api", "/api", Some(Agent { t3: None, codex: Some(id.into()), exact: false, thread: None }), Some(100_000_000)),
            sample(5, "/api", "/api", None, None),
        ];
        let groups = group_rows(&rows, GroupMode::Thread);
        assert_eq!(groups.len(), 4);
        let t3 = groups.iter().find(|g| g.key == GroupKey::T3(id.into())).unwrap();
        assert_eq!(t3.rows.iter().map(|p| p.identity.pid).collect::<Vec<_>>(), [1,2]);
        assert_eq!(t3.title, "Same title");
        assert_eq!(t3.link.as_deref(), Some(format!("https://t3/{id}").as_str()));
        assert_eq!(t3.memory_label(), "≥ 500.0 MB");
        let codex = groups.iter().find(|g| g.key == GroupKey::Codex(id.into())).unwrap();
        assert_eq!(codex.link.as_deref(), Some(format!("codex://threads/{id}").as_str()));
        assert_eq!(groups.last().unwrap().key, GroupKey::UnknownThread);
    }

    #[test]
    fn memory_formats_actual_bytes_and_unknown_without_confusing_zero() {
        assert_eq!(format_memory(None), "—");
        assert_eq!(format_memory(Some(0)), "0 B");
        assert_eq!(format_memory(Some(1_500)), "1.5 KB");
        assert_eq!(format_memory(Some(123_456_789)), "123.5 MB");
        assert_eq!(format_memory(Some(2_365_000_000)), "2.37 GB");
    }

    #[test]
    fn uncertain_match_is_not_stoppable() {
        let listener = Listener {
            identity: Identity { pid: 1, seconds: 0, micros: 0 },
            name: "test".into(), service: None, memory_bytes: None, cwd: PathBuf::new(),
            checkout: Checkout { repo: "/repo".into(), path: "/repo".into(), label: "test".into() },
            confirmed: false, ports: vec![], agent: None,
        };
        assert!(stop(&listener, false).is_err());
    }

    // Test against a real child with a local listening socket; never signal a user's
    // development process. A separate ignored test entry point is our child fixture.
    #[cfg(target_os = "macos")]
    #[test]
    #[ignore]
    fn child_listener_fixture() {
        let dir = std::env::var("KIT_CHILD_LISTENER_DIR").unwrap();
        let socket = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        std::fs::write(Path::new(&dir).join("port"), socket.local_addr().unwrap().port().to_string()).unwrap();
        std::thread::sleep(std::time::Duration::from_secs(30));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn scans_real_children_and_stops_only_the_confirmed_group_identities() {
        use std::process::{Child, Stdio};
        use std::time::{Duration, Instant};
        struct ChildGuard(Child);
        impl Drop for ChildGuard {
            fn drop(&mut self) { let _ = self.0.kill(); let _ = self.0.wait(); }
        }
        let dir = tempfile::tempdir().unwrap();
        let marker = "11111111-2222-3333-4444-555555555555";
        let spawn_child = |name: &str| {
            let path = dir.path().join(name);
            std::fs::create_dir(&path).unwrap();
            let child = ChildGuard(Command::new(std::env::current_exe().unwrap())
                .args(["--ignored", "--exact", "processes::tests::child_listener_fixture"])
                .current_dir(&path)
                .env("KIT_CHILD_LISTENER_DIR", &path)
                .env_remove("T3CODE_THREAD_ID")
                .env("CODEX_THREAD_ID", marker)
                .stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap());
            let started = Instant::now();
            while !path.join("port").exists() && started.elapsed() < Duration::from_secs(5) {
                std::thread::sleep(Duration::from_millis(20));
            }
            let port: u16 = std::fs::read_to_string(path.join("port")).unwrap().parse().unwrap();
            (child, port)
        };
        let (mut child, port) = spawn_child("first");
        let (mut second, _) = spawn_child("second");
        let (mut untouched, _) = spawn_child("untouched");
        let project = Project::folder(dir.path().canonicalize().unwrap());
        let found = scan(&project, &[]);
        let listener = found.listeners.iter().find(|p| p.identity.pid == child.0.id() as i32).expect("fixture process");
        let second_listener = found.listeners.iter().find(|p| p.identity.pid == second.0.id() as i32).expect("second fixture process");
        let untouched_listener = found.listeners.iter().find(|p| p.identity.pid == untouched.0.id() as i32).expect("unselected fixture process");
        assert!(listener.confirmed);
        assert!(listener.ports.iter().any(|p| p.port == port));
        assert!(listener.memory_bytes.is_some_and(|bytes| bytes > 0), "kernel memory measurement");
        let agent = listener.agent.as_ref().expect("Codex marker in fixture process");
        assert!(agent.exact);
        assert_eq!(agent.codex.as_deref(), Some(marker));
        let mut stale = untouched_listener.clone();
        stale.identity.micros ^= 1;
        assert!(stop(&stale, false).is_err());
        assert!(untouched.0.try_wait().unwrap().is_none());
        let results = stop_group(&[stale.clone(), listener.clone(), second_listener.clone()]);
        assert_eq!(results.len(), 3);
        assert_eq!(results[0].0, stale.identity);
        assert!(results[0].1.is_err());
        assert_eq!(results[1], (listener.identity, Ok(())));
        assert_eq!(results[2], (second_listener.identity, Ok(())));
        for fixture in [&mut child, &mut second] {
            let started = Instant::now();
            while fixture.0.try_wait().unwrap().is_none() && started.elapsed() < Duration::from_secs(5) {
                std::thread::sleep(Duration::from_millis(20));
            }
            assert!(fixture.0.try_wait().unwrap().is_some());
        }
        assert!(untouched.0.try_wait().unwrap().is_none());
    }

    /// Explicit live proof only (never starts a process or sends a message).
    #[test]
    #[ignore]
    fn live_workspace_agent_link() {
        let repo = std::env::var("KIT_PROCESS_TEST_REPO").expect("set KIT_PROCESS_TEST_REPO");
        let port: u16 = std::env::var("KIT_PROCESS_TEST_PORT").expect("set KIT_PROCESS_TEST_PORT").parse().unwrap();
        let expected = std::env::var("T3CODE_THREAD_ID").unwrap();
        let result = scan(&Project::folder(repo.into()), &[]);
        assert!(result.error.is_none(), "{:?}", result.error);
        let listener = result.listeners.iter().find(|p| p.ports.iter().any(|e| e.port == port)).expect("workspace listener");
        assert!(listener.memory_bytes.is_some_and(|bytes| bytes > 0), "kernel memory measurement");
        let agent = listener.agent.as_ref().expect("agent metadata");
        assert!(agent.exact);
        assert_eq!(agent.t3.as_deref(), Some(expected.as_str()));
        let thread = agent.thread.as_ref().expect("resolved T3 thread");
        assert!(thread.link.is_some());
        eprintln!("{} ({}) {} PID {} · {} · {} · {} · {}", listener.title(), listener.name, listener.port_label(), listener.identity.pid, listener.memory_label(), listener.repo_name(), thread.title, thread.link.as_deref().unwrap());
    }
}
