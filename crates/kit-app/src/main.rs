//! Kit: fast native code browser. `kit [path]` opens a folder (default: current dir).

mod app;
mod definitions;
mod icons;
mod palette;
mod settings;
mod tree;

use gpui_kit::*;

// Lucide icons beyond GPUI Kit's default 101, embedded on top of its `Assets`.
gpui_kit::assets::icon_assets!(ExtraIcons, [FolderTree, Clock, SunMoon, Keyboard, CircleUser, Minus, Plus, Search, ArrowLeft, X]);

struct AppAssets;

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> Result<Option<std::borrow::Cow<'static, [u8]>>> {
        if let Some(bytes) = ExtraIcons.load(path)? {
            return Ok(Some(bytes));
        }
        gpui_kit::assets::Assets.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut paths = gpui_kit::assets::Assets.list(path)?;
        paths.extend(ExtraIcons.list(path)?);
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
        NavigateBack,
        NavigateForward,
        ClosePanel,
        ToggleSidebar,
        ToggleResults,
        OpenSettings,
        CloseTab,
        NextTab,
        PrevTab,
    ]
);

fn bind_keys(cx: &mut App) {
    // IntelliJ (macOS) keymap, plus the "classic" Cmd+N / Cmd+Shift+N variants.
    let global = [
        ("cmd-o", "class"),
        ("cmd-n", "class"),
        ("cmd-shift-o", "file"),
        ("cmd-shift-n", "file"),
        ("cmd-alt-o", "symbol"),
        ("cmd-e", "recent"),
        ("cmd-shift-e", "recent"),
        ("cmd-b", "def"),
        ("cmd-alt-b", "impl"),
        ("alt-f7", "usages"),
        ("cmd-[", "back"),
        ("cmd-]", "forward"),
        ("cmd-alt-left", "back"),
        ("cmd-alt-right", "forward"),
    ];
    let mut bindings = Vec::new();
    // Bind both globally and in the editor's "Input" context: the read-only editor would
    // otherwise swallow Cmd-[ / Cmd-] as Outdent / Indent.
    for ctx in [None, Some("Input")] {
        for (key, what) in global {
            bindings.push(match what {
                "class" => KeyBinding::new(key, GoToClass, ctx),
                "file" => KeyBinding::new(key, GoToFile, ctx),
                "symbol" => KeyBinding::new(key, GoToSymbol, ctx),
                "recent" => KeyBinding::new(key, RecentFiles, ctx),
                "def" => KeyBinding::new(key, GoToDefinition, ctx),
                "impl" => KeyBinding::new(key, GoToImplementation, ctx),
                "usages" => KeyBinding::new(key, FindUsages, ctx),
                "back" => KeyBinding::new(key, NavigateBack, ctx),
                _ => KeyBinding::new(key, NavigateForward, ctx),
            });
        }
    }
    bindings.push(KeyBinding::new("escape", ClosePanel, Some("KitApp")));
    // IntelliJ tool windows: ⌘1 project, ⌘3 find.
    for ctx in [None, Some("Input")] {
        bindings.push(KeyBinding::new("cmd-1", ToggleSidebar, ctx));
        bindings.push(KeyBinding::new("cmd-3", ToggleResults, ctx));
        bindings.push(KeyBinding::new("cmd-,", OpenSettings, ctx));
        // IntelliJ (macOS) editor tabs.
        bindings.push(KeyBinding::new("cmd-w", CloseTab, ctx));
        bindings.push(KeyBinding::new("cmd-shift-]", NextTab, ctx));
        bindings.push(KeyBinding::new("cmd-shift-[", PrevTab, ctx));
        bindings.push(KeyBinding::new("ctrl-right", NextTab, ctx));
        bindings.push(KeyBinding::new("ctrl-left", PrevTab, ctx));
    }
    cx.bind_keys(bindings);
}

fn main() {
    // An explicit folder, or the working directory when started from a shell. Launched from
    // Finder / the Dock the cwd is "/": ask for a folder instead of indexing the whole disk.
    let root = std::env::args()
        .nth(1)
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::current_dir().ok().filter(|d| d.parent().is_some()))
        .map(|r| r.canonicalize().unwrap_or(r));

    gpui_kit::application()
        .with_assets(AppAssets)
        .run(move |cx| {
            gpui_kit::init(cx);
            bind_keys(cx);
            cx.activate(true);
            match root.clone() {
                Some(root) => open_main_window(root, cx),
                None => {
                    let picked = cx.prompt_for_paths(PathPromptOptions {
                        files: false,
                        directories: true,
                        multiple: false,
                        prompt: Some("Open in Kit".into()),
                    });
                    cx.spawn(async move |cx| {
                        let root = picked.await.ok().and_then(|r| r.ok()).flatten().and_then(|p| p.into_iter().next());
                        _ = cx.update(|cx| match root {
                            Some(root) => open_main_window(root, cx),
                            None => cx.quit(),
                        });
                    })
                    .detach();
                }
            }
        });
}

fn open_main_window(root: std::path::PathBuf, cx: &mut App) {
    let title = format!("Kit — {}", root.file_name().and_then(|n| n.to_str()).unwrap_or("workspace"));
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::centered(None, size(px(1440.), px(900.)), cx)),
        // Unified toolbar: the app draws the title bar and owns dragging; traffic lights are
        // centred in the 48 px toolbar.
        titlebar: Some(TitlebarOptions {
            title: Some(title.into()),
            appears_transparent: true,
            traffic_light_position: Some(point(px(16.), px(16.))),
        }),
        app_owns_titlebar_drag: true,
        ..Default::default()
    };
    gpui_kit::open_window(options, cx, move |window, cx| cx.new(|cx| app::KitApp::new(root, window, cx)))
        .expect("failed to open window");
}
