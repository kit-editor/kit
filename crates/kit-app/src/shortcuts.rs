//! Bindings and the hints shown in the editor, search and settings: ⌘ on macOS, Ctrl elsewhere.
use crate::*;
use gpui_kit::component::kbd::Kbd;

macro_rules! primary {
    ($key:literal) => {
        const { if cfg!(target_os = "macos") { concat!("cmd-", $key) } else { concat!("ctrl-", $key) } }
    };
}

/// Bound globally and in the read-only editor's "Input" context, which would otherwise
/// swallow Cmd-[ / Cmd-] as Outdent / Indent.
const EVERYWHERE: &[Option<&str>] = &[None, Some("Input")];

#[derive(Clone, Copy)]
pub struct Shortcut {
    /// English; `t` translates it where it is shown.
    pub name: &'static str,
    keys: &'static [&'static str],
    gesture: Option<&'static str>,
    contexts: &'static [Option<&'static str>],
}

impl Shortcut {
    const fn new(name: &'static str, keys: &'static [&'static str]) -> Self {
        Self { name, keys, gesture: None, contexts: EVERYWHERE }
    }

    const fn with_gesture(mut self, gesture: &'static str) -> Self {
        self.gesture = Some(gesture);
        self
    }

    const fn within(mut self, contexts: &'static [Option<&'static str>]) -> Self {
        self.contexts = contexts;
        self
    }

    fn key_label(key: &'static str) -> String {
        Kbd::format(&Keystroke::parse(key).expect("invalid Kit shortcut"))
    }

    pub fn primary_label(self) -> String {
        Self::key_label(self.keys[0])
    }

    pub fn description(self) -> String {
        self.keys.iter().map(|key| Self::key_label(key)).chain(self.gesture.map(|g| t(g).to_string())).collect::<Vec<_>>().join("  ·  ")
    }

    fn bind(self, bindings: &mut Vec<KeyBinding>, action: impl Action + Clone) {
        for key in self.keys {
            for context in self.contexts {
                bindings.push(KeyBinding::new(key, action.clone(), *context));
            }
        }
    }
}

pub const CLASS: Shortcut = Shortcut::new(n("Go to class"), &[primary!("o"), primary!("n")]);
pub const FILE: Shortcut = Shortcut::new(n("Go to file"), &[primary!("shift-o"), primary!("shift-n")]);
pub const SYMBOL: Shortcut = Shortcut::new(n("Go to symbol"), &[primary!("alt-o")]);
pub const RECENT: Shortcut = Shortcut::new(n("Recent files"), &[primary!("e"), primary!("shift-e")]);
pub const DEFINITION: Shortcut = Shortcut::new(n("Go to definition"), &[primary!("b")]).with_gesture(PRIMARY_CLICK);
pub const PRIMARY_CLICK: &str = if cfg!(target_os = "macos") { n("⌘-click") } else { n("Ctrl-click") };
pub const DEFAULT_SIDEBAR: &str = primary!("s");
pub const IMPLEMENTATIONS: Shortcut = Shortcut::new(n("Implementations"), &[primary!("alt-b")]);
pub const USAGES: Shortcut = Shortcut::new(n("Find usages"), &["alt-f7"]);
const COPY_PATH: Shortcut = Shortcut::new(n("Copy absolute path"), &[primary!("shift-c")]).within(&[Some("KitFileTree")]);
const BACK_ARROW: &str = if cfg!(target_os = "macos") { "cmd-alt-left" } else { "alt-left" };
const FORWARD_ARROW: &str = if cfg!(target_os = "macos") { "cmd-alt-right" } else { "alt-right" };
const BACK: Shortcut = Shortcut::new(n("Back"), &[primary!("["), BACK_ARROW]).with_gesture(n("mouse back button"));
const FORWARD: Shortcut = Shortcut::new(n("Forward"), &[primary!("]"), FORWARD_ARROW]).with_gesture(n("mouse forward button"));
const EXPAND: Shortcut = Shortcut::new(n("Expand selected"), &[primary!("+")]);
const COLLAPSE: Shortcut = Shortcut::new(n("Collapse all"), &[primary!("-")]);
const CLOSE: Shortcut = Shortcut::new(n("Close tab"), &[primary!("w")]).with_gesture(n("middle click"));
const NEXT: Shortcut = Shortcut::new(n("Next tab"), if cfg!(target_os = "macos") { &["cmd-shift-]", "ctrl-right"] } else { &["ctrl-tab"] });
const PREV: Shortcut = Shortcut::new(n("Previous tab"), if cfg!(target_os = "macos") { &["cmd-shift-[", "ctrl-left"] } else { &["ctrl-shift-tab"] });
const RESULTS: Shortcut = Shortcut::new(n("Results panel"), &[primary!("3")]);
pub const ANNOTATE: Shortcut = Shortcut::new(n("Add comment"), &[primary!("shift-a")]);
pub const REVIEW: Shortcut = Shortcut::new(n("Review"), &[primary!("4")]);
const JUMP_TO_SOURCE: Shortcut = Shortcut::new(n("Jump to source"), &["f4"]);
pub const SETTINGS: Shortcut = Shortcut::new(n("Settings"), &[primary!(",")]);
const DISMISS: Shortcut = Shortcut::new(n("Close panel or settings"), &["escape"]).within(&[Some("KitApp")]);
/// Windows closes the window with Alt-F4 instead.
const EXIT: &[&str] = if cfg!(target_os = "macos") { &["cmd-q"] } else { &[] };

pub const ALL: &[Shortcut] = &[
    CLASS, FILE, SYMBOL, RECENT, DEFINITION, IMPLEMENTATIONS, USAGES, COPY_PATH, BACK, FORWARD, EXPAND, COLLAPSE,
    CLOSE, NEXT, PREV, RESULTS, ANNOTATE, REVIEW, JUMP_TO_SOURCE, SETTINGS, DISMISS,
];

pub fn bind(cx: &mut App) {
    let mut bindings: Vec<KeyBinding> = EXIT.iter().map(|key| KeyBinding::new(key, ExitKit, None)).collect();
    DISMISS.bind(&mut bindings, ClosePanel);
    CLASS.bind(&mut bindings, GoToClass);
    FILE.bind(&mut bindings, GoToFile);
    SYMBOL.bind(&mut bindings, GoToSymbol);
    RECENT.bind(&mut bindings, RecentFiles);
    DEFINITION.bind(&mut bindings, GoToDefinition);
    IMPLEMENTATIONS.bind(&mut bindings, GoToImplementation);
    USAGES.bind(&mut bindings, FindUsages);
    COPY_PATH.bind(&mut bindings, CopyAbsolutePath);
    BACK.bind(&mut bindings, NavigateBack);
    FORWARD.bind(&mut bindings, NavigateForward);
    EXPAND.bind(&mut bindings, ExpandSelected);
    COLLAPSE.bind(&mut bindings, CollapseAll);
    CLOSE.bind(&mut bindings, CloseTab);
    NEXT.bind(&mut bindings, NextTab);
    PREV.bind(&mut bindings, PrevTab);
    RESULTS.bind(&mut bindings, ToggleResults);
    ANNOTATE.bind(&mut bindings, Annotate);
    REVIEW.bind(&mut bindings, ToggleReview);
    JUMP_TO_SOURCE.bind(&mut bindings, JumpToSource);
    SETTINGS.bind(&mut bindings, OpenSettings);
    cx.bind_keys(bindings);
}
