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
    pub fn port_label(&self) -> String {
        self.ports.iter().map(|p| p.port).collect::<BTreeSet<_>>().into_iter().map(|p| format!(":{p}")).collect::<Vec<_>>().join(", ")
    }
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
        // Check again: the PID may have vanished/reused while collecting metadata.
        if system::info(pid).is_none_or(|p| p.identity != info.identity || !p.owned) { continue; }
        listeners.push(Listener { identity: info.identity, name: socket.name, service, cwd, checkout, confirmed: own.is_some(), ports: socket.endpoints.into_iter().collect(), agent });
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

    #[test]
    fn uncertain_match_is_not_stoppable() {
        let listener = Listener {
            identity: Identity { pid: 1, seconds: 0, micros: 0 },
            name: "test".into(), service: None, cwd: PathBuf::new(),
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
    fn scans_a_real_child_and_only_stops_the_confirmed_identity() {
        use std::process::{Child, Stdio};
        use std::time::{Duration, Instant};
        struct ChildGuard(Child);
        impl Drop for ChildGuard {
            fn drop(&mut self) { let _ = self.0.kill(); let _ = self.0.wait(); }
        }
        let dir = tempfile::tempdir().unwrap();
        let marker = "11111111-2222-3333-4444-555555555555";
        let child = Command::new(std::env::current_exe().unwrap())
            .args(["--ignored", "--exact", "processes::tests::child_listener_fixture"])
            .current_dir(dir.path())
            .env("KIT_CHILD_LISTENER_DIR", dir.path())
            .env_remove("T3CODE_THREAD_ID")
            .env("CODEX_THREAD_ID", marker)
            .stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
        let mut child = ChildGuard(child);
        let started = Instant::now();
        while !dir.path().join("port").exists() && started.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(20));
        }
        let port: u16 = std::fs::read_to_string(dir.path().join("port")).unwrap().parse().unwrap();
        let project = Project::folder(dir.path().canonicalize().unwrap());
        let found = scan(&project, &[]);
        let listener = found.listeners.iter().find(|p| p.identity.pid == child.0.id() as i32).expect("fixture process");
        assert!(listener.confirmed);
        assert!(listener.ports.iter().any(|p| p.port == port));
        let agent = listener.agent.as_ref().expect("Codex marker in fixture process");
        assert!(agent.exact);
        assert_eq!(agent.codex.as_deref(), Some(marker));
        let mut stale = listener.clone();
        stale.identity.micros ^= 1;
        assert!(stop(&stale, false).is_err());
        assert!(child.0.try_wait().unwrap().is_none());
        stop(listener, false).unwrap();
        let started = Instant::now();
        while child.0.try_wait().unwrap().is_none() && started.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(child.0.try_wait().unwrap().is_some());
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
        let agent = listener.agent.as_ref().expect("agent metadata");
        assert!(agent.exact);
        assert_eq!(agent.t3.as_deref(), Some(expected.as_str()));
        let thread = agent.thread.as_ref().expect("resolved T3 thread");
        assert!(thread.link.is_some());
        eprintln!("{} ({}) {} PID {} · {} · {} · {}", listener.title(), listener.name, listener.port_label(), listener.identity.pid, listener.repo_name(), thread.title, thread.link.as_deref().unwrap());
    }
}
