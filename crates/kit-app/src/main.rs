//! Kit: fast native code browser. `kit [path]` opens a folder (default: current dir).

mod app;
mod definitions;
mod palette;
mod tree;

use gpui_kit::*;

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

actions!(
    kit,
    [
        GoToClass,
        GoToFile,
        GoToSymbol,
        GoToDefinition,
        GoToImplementation,
        FindUsages,
        NavigateBack,
        NavigateForward,
        ClosePanel,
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
                "def" => KeyBinding::new(key, GoToDefinition, ctx),
                "impl" => KeyBinding::new(key, GoToImplementation, ctx),
                "usages" => KeyBinding::new(key, FindUsages, ctx),
                "back" => KeyBinding::new(key, NavigateBack, ctx),
                _ => KeyBinding::new(key, NavigateForward, ctx),
            });
        }
    }
    bindings.push(KeyBinding::new("escape", ClosePanel, Some("KitApp")));
    cx.bind_keys(bindings);
}

fn main() {
    let root = std::env::args()
        .nth(1)
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::env::current_dir().expect("cwd"));
    let root = root.canonicalize().unwrap_or(root);

    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            bind_keys(cx);
            gpui_kit::component::Theme::change(gpui_kit::component::ThemeMode::Dark, None, cx);
            cx.activate(true);
            let title = format!("Kit — {}", root.file_name().and_then(|n| n.to_str()).unwrap_or("workspace"));
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::centered(None, size(px(1440.), px(900.)), cx)),
                titlebar: Some(TitlebarOptions { title: Some(title.into()), ..Default::default() }),
                ..Default::default()
            };
            let root = root.clone();
            gpui_kit::open_window(options, cx, move |window, cx| cx.new(|cx| app::KitApp::new(root.clone(), window, cx)))
                .expect("failed to open window");
        });
}
