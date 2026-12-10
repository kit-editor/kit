//! Kit: a native code browser. `kit [path]` opens a folder or file.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[macro_use]
mod i18n;
mod app;
mod app_menu;
mod backdrop;
mod change_groups;
mod definitions;
mod icons;
mod git;
mod launch;
mod palette;
mod project;
mod recent_files;
mod release;
mod updates;
mod review;
mod t3;
mod processes;
mod settings;
mod shortcuts;
mod themes;
mod tree;
mod workspace_order;

pub(crate) use i18n::{n, t};

use gpui_kit::*;

// Lucide icons beyond GPUI Kit's default 101, embedded on top of its `Assets`.
gpui_kit::assets::icon_assets!(ExtraIcons, [SlidersHorizontal, GripVertical, Code, GitPullRequest, GitCommitHorizontal, SunMoon, Keyboard, Settings, FolderGit2, FolderPlus, Folder, Minus, Plus, Search, ArrowLeft, X, MessageSquareText, MessageSquarePlus, Pencil, Trash, GitBranch, GitCompare, RefreshCw, Columns2, Rows2, ChevronsUpDown, Bot, RotateCcwClock, FlaskConical, Eye, EyeOff, ArrowUp, ArrowDown, Crosshair, ListChevronsUpDown, ListChevronsDownUp, Download, Activity, Server, ExternalLink, Square, Copy]);

struct AppAssets;
const KIT_ICON_ASSET: &str = "kit/app-icon.png";

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> Result<Option<std::borrow::Cow<'static, [u8]>>> {
        if path == KIT_ICON_ASSET {
            return Ok(Some(std::borrow::Cow::Borrowed(include_bytes!("../../../assets/app-icon.png"))));
        }
        if let Some(bytes) = ExtraIcons.load(path)? {
            return Ok(Some(bytes));
        }
        gpui_kit::assets::Assets.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut paths = gpui_kit::assets::Assets.list(path)?;
        paths.extend(ExtraIcons.list(path)?);
        if KIT_ICON_ASSET.starts_with(path) { paths.push(KIT_ICON_ASSET.into()); }
        paths.sort();
        paths.dedup();
        Ok(paths)
    }
}

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

actions!(
    kit,
    [
        GoToClass,
        GoToFile,
        GoToSymbol,
        RecentFiles,
        GoToDefinition,
        GoToImplementation,
        FindUsages,
        CopyAbsolutePath,
        NavigateBack,
        NavigateForward,
        ClosePanel,
        ToggleSidebar,
        ExpandSelected,
        CollapseAll,
        ToggleResults,
        OpenSettings,
        CloseTab,
        NextTab,
        PrevTab,
        Annotate,
        ToggleBlame,
        ToggleReview,
        JumpToSource,
        OpenProject,
        ExitKit,
        AboutKit,
        CheckForUpdates,
    ]
);

fn bind_keys(cx: &mut App) {
    shortcuts::bind(cx);
}

/// Replace just the sidebar bindings, retaining component and editor shortcuts in order.
fn bind_sidebar(key: &str, cx: &mut App) {
    let mut bindings: Vec<_> = cx.key_bindings().borrow().bindings()
        .filter(|b| !b.action().as_any().is::<ToggleSidebar>()).cloned().collect();
    for context in [None, Some("Input")] {
        let predicate = context.map(|c| KeyBindingContextPredicate::parse(c).unwrap().into());
        let binding = KeyBinding::load(key, Box::new(ToggleSidebar), predicate, false, None, cx)
            .ok().filter(|b| b.keystrokes().len() == 1 && b.keystrokes()[0].modifiers().modified())
            .unwrap_or_else(|| KeyBinding::new(shortcuts::DEFAULT_SIDEBAR, ToggleSidebar, context));
        bindings.push(binding);
    }
    cx.clear_key_bindings();
    cx.bind_keys(bindings);
}

/// Open project windows, so a request for a file lands in the window that indexed it.
#[derive(Default)]
struct Projects(Vec<(project::Project, WeakEntity<app::KitApp>, AnyWindowHandle)>);

impl Global for Projects {}

fn main() {
    let cwd = std::env::current_dir().unwrap_or_else(|_| "/".into());
    let req = launch::startup_request(std::env::args().skip(1), &cwd, launch::dev_mode());

    // Called as a command (terminal, T3's "Open in") from the installed app: start it through
    // LaunchServices, so it gets its own Dock icon and outlives the caller.
    #[cfg(target_os = "macos")]
    if let Some(bundle) = launch::bundle_path()
        && std::os::unix::process::parent_id() != 1
        && !req.is_empty()
    {
        if launch::forward_to_bundle(&req) {
            return;
        }
        let mut args: Vec<String> = Vec::new();
        args.extend(req.root.iter().map(|r| r.display().to_string()));
        if let Some(l) = req.line {
            args.extend(["--line".to_string(), l.to_string()]);
        }
        if let Some(c) = req.col {
            args.extend(["--column".to_string(), (c - 1).to_string()]);
        }
        args.extend(req.target.iter().map(|t| t.display().to_string()));
        let launched = std::process::Command::new("/usr/bin/open").arg("-n").arg(&bundle).arg("--args").args(&args).status();
        if launched.is_ok_and(|s| s.success()) {
            return;
        }
    }

    let listener = match launch::instance(&req) {
        Ok(launch::Instance::Forwarded) => return,
        Ok(launch::Instance::New(listener)) => listener,
        Err(error) => {
            eprintln!("Kit: single-instance connection unavailable: {error}");
            None
        }
    };
    let owns_socket = listener.is_some();
    gpui_kit::application()
        .with_assets(AppAssets)
        .run(move |cx| {
            gpui_kit::init(cx);
            app::register_csharp_highlighter();
            themes::Catalog::reload(cx);
            bind_keys(cx);
            let settings = settings::Settings::load();
            i18n::set(settings.language);
            bind_sidebar(&settings.sidebar_shortcut, cx);
            app_menu::init(cx);
            cx.set_global(Projects::default());
            updates::auto_check(cx);
            cx.on_window_closed(move |cx, closed| {
                cx.global_mut::<Projects>().0.retain(|(_, _, w)| w.window_id() != closed);
                if cx.windows().is_empty() {
                    if owns_socket {
                        launch::remove_socket();
                    }
                    cx.quit();
                }
            })
            .detach();
            if let Some(listener) = listener {
                let listener = std::sync::Arc::new(listener);
                cx.spawn(async move |cx| {
                    loop {
                        let l = listener.clone();
                        match cx.background_spawn(async move { launch::accept(&l) }).await {
                            Some(req) => _ = cx.update(|cx| open_request(req, cx)),
                            None => cx.background_executor().timer(std::time::Duration::from_millis(200)).await,
                        }
                    }
                })
                .detach();
            }
            cx.activate(true);
            if !req.is_empty() {
                open_request(req.clone(), cx);
            } else if let Some(project) = settings.startup_project() {
                open_project(project, cx);
            } else {
                app_menu::open_folder_dialog(cx);
            }
        });
}

/// Show `req` in the window of its project, opening one if needed: an open window holding
/// it (the most specific), else a configured workspace holding it, else its folder.
fn open_request(req: launch::Request, cx: &mut App) {
    cx.activate(true);
    // Started again without a path (the Start menu, Explorer): like the first start.
    if req.is_empty() {
        match settings::Settings::load().startup_project() {
            Some(project) => open_project(project, cx),
            None => app_menu::open_folder_dialog(cx),
        }
        return;
    }
    let open: Vec<_> = cx.global::<Projects>().0.iter().filter(|(_, app, _)| app.upgrade().is_some()).cloned().collect();
    let target = req.root.clone().or_else(|| req.target.clone());
    let holding = |p: &project::Project| target.as_deref().and_then(|t| p.affinity(t));
    if let Some((_, app, window)) = open.iter().filter(|(p, _, _)| holding(p).is_some()).max_by_key(|(p, _, _)| holding(p))
        && let Some(app) = app.upgrade()
    {
        _ = window.update(cx, |_, window, cx| {
            window.activate_window();
            app.update(cx, |this, cx| this.open_request(req, window, cx));
        });
        return;
    }
    let workspace = settings::Settings::load().workspaces.iter().filter_map(|w| w.project()).filter(|p| holding(p).is_some()).max_by_key(|p| holding(p));
    let project = match workspace {
        Some(p) => p,
        None => {
            let known: Vec<_> = open.iter().filter(|(p, _, _)| p.members.is_empty()).map(|(p, _, _)| p.root.clone()).collect();
            let Some(root) = launch::resolve_root(&req, &known) else { return };
            project::Project::folder(root)
        }
    };
    open_main_window(project, req, cx);
}

/// Bring up `project`'s window, opening it if needed.
pub fn open_project(project: project::Project, cx: &mut App) {
    let open = cx.global::<Projects>().0.iter().find(|(p, app, _)| p == &project && app.upgrade().is_some()).map(|(_, _, w)| *w);
    match open {
        Some(window) => _ = window.update(cx, |_, window, _| window.activate_window()),
        None => open_main_window(project, launch::Request::default(), cx),
    }
}

fn open_main_window(project: project::Project, req: launch::Request, cx: &mut App) {
    let title = format!("{} — {}", launch::app_name(), project.name);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::centered(None, size(px(1440.), px(900.)), cx)),
        // macOS draws its traffic lights over our toolbar. Windows supplies its own
        // caption, including Snap Layouts, the system menu and the window controls.
        titlebar: Some(TitlebarOptions {
            title: Some(title.into()),
            appears_transparent: cfg!(target_os = "macos"),
            traffic_light_position: cfg!(target_os = "macos").then_some(point(px(16.), px(16.))),
        }),
        app_owns_titlebar_drag: cfg!(target_os = "macos"),
        ..Default::default()
    };
    let p = project.clone();
    let (window, app) = gpui_kit::open_window(options, cx, move |window, cx| {
        cx.new(|cx| {
            let mut app = app::KitApp::new(p, window, cx);
            app.pending_open = Some(req);
            app
        })
    })
    .expect("failed to open window");
    cx.global_mut::<Projects>().0.push((project, app.downgrade(), window));
}
