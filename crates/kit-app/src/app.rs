//! The main window: file tree, read-only code view, navigation, results panel.

use crate::definitions::{KitDefinitions, Shared, parse_origin};
use crate::palette::{self, Mode};
use crate::*;
use gpui_kit::component::command::{Command, CommandItem, CommandState};
use gpui_kit::component::input::{Editor, EditorState, Point, RopeExt};
use gpui_kit::component::list::ListItem;
use gpui_kit::component::resizable::{h_resizable, resizable_panel};
use gpui_kit::component::status_bar::StatusBar;
use gpui_kit::component::tree::{TreeState, tree};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme, Disableable as _, IconName, InteractiveElementExt as _, Selectable as _, Sizable, WindowExt, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use kit_index::{Conf, DeclId, FileId, Index, Target, UsageKind};
mod settings_view;

use crate::icons;
use crate::settings::{ColorMode, Settings};
use settings_view::{RAIL_W, SettingsPage};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Loc {
    file: FileId,
    line: u32,
    col: u32,
}

enum Badge {
    Icon(&'static str),
    Text(&'static str, Hsla),
}

struct ResultRow {
    loc: Loc,
    badge: Badge,
    title: SharedString,
    detail: SharedString,
}

struct Results {
    title: SharedString,
    rows: Vec<ResultRow>,
    loading: bool,
    took: Option<Duration>,
}

pub struct KitApp {
    root: PathBuf,
    focus_handle: FocusHandle,
    index: Option<Arc<Index>>,
    index_time: Duration,
    shared: Rc<RefCell<Shared>>,
    editor: Entity<EditorState>,
    tree_state: Entity<TreeState>,
    tree_icons: Rc<HashMap<SharedString, &'static str>>,
    tree_files: Rc<HashMap<SharedString, FileId>>,
    palette: Entity<CommandState>,
    palette_mode: Mode,
    palette_entries: Vec<palette::Entry>,
    palette_open: bool,
    current: Option<FileId>,
    back: Vec<Loc>,
    forward: Vec<Loc>,
    recent: Vec<FileId>,
    results: Option<Results>,
    results_open: bool,
    sidebar_open: bool,
    /// Left mouse went down on an empty toolbar spot: the next drag moves the window.
    drag_pending: Rc<Cell<bool>>,
    settings: Settings,
    settings_open: bool,
    settings_page: SettingsPage,
    _appearance: Subscription,
    status: SharedString,
    _index_task: Task<()>,
    _usages_task: Task<()>,
}

const WELCOME: &str = "\
// Kit — indexeren…
//
//   ⌘O  / ⌘N        ga naar class
//   ⌘⇧O / ⌘⇧N       ga naar bestand
//   ⌥⌘O             ga naar symbool
//   ⌘E  / ⌘⇧E       recente bestanden
//   ⌘-klik / ⌘B     ga naar definitie (op een declaratie: usages)
//   ⌥⌘B             implementaties
//   ⌥F7             find usages
//   ⌘[  / ⌘]        terug / vooruit
";

impl KitApp {
    pub fn new(root: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let settings = Settings::load();
        settings.apply(window, cx);
        // "System" follows macOS light/dark switches live.
        let appearance = cx.observe_window_appearance(window, |this: &mut Self, window, cx| {
            if this.settings.color_mode == ColorMode::System {
                this.settings.apply(window, cx);
            }
        });
        let shared = Rc::new(RefCell::new(Shared::default()));
        let editor = cx.new(|cx| {
            EditorState::new(window, cx)
                .language("kotlin")
                .line_number(true)
                .folding(true)
                .soft_wrap(false)
                .default_value(WELCOME)
        });

        let owner = cx.weak_entity();
        let provider = Rc::new(KitDefinitions(shared.clone()));
        editor.update(cx, |state, cx| {
            state.lsp_mut().definition_provider = Some(provider);
            state.lsp_mut().show_document = Some(Rc::new(move |params, window, cx| {
                let Some((row, col)) = parse_origin(&params.uri) else {
                    return false;
                };
                // Runs inside the editor's update: navigate once it has released its lease.
                let owner = owner.clone();
                window.defer(cx, move |window, cx| {
                    _ = owner.update(cx, |this, cx| this.navigate_from(row, col, window, cx));
                });
                true
            }));
            cx.notify();
        });

        let focus = editor.focus_handle(cx);
        window.defer(cx, move |window, cx| focus.focus(window, cx));

        let tree_state = cx.new(|cx| TreeState::new(cx));
        let palette = cx.new(|cx| CommandState::new(window, cx));

        let build_root = root.clone();
        let index_task = cx.spawn_in(window, async move |this, cx| {
            let built = cx
                .background_spawn(async move {
                    let t = Instant::now();
                    Index::build(&build_root).map(|i| (i, t.elapsed()))
                })
                .await;
            _ = this.update_in(cx, |this, window, cx| this.on_index(built, window, cx));
        });

        Self {
            root,
            focus_handle: cx.focus_handle(),
            index: None,
            index_time: Duration::ZERO,
            shared,
            editor,
            tree_state,
            tree_icons: Rc::default(),
            tree_files: Rc::default(),
            palette,
            palette_mode: Mode::Class,
            palette_entries: Vec::new(),
            palette_open: false,
            current: None,
            back: Vec::new(),
            forward: Vec::new(),
            recent: Vec::new(),
            results: None,
            results_open: false,
            sidebar_open: true,
            drag_pending: Rc::default(),
            settings,
            // Development aid: KIT_PAGE=settings|shortcuts starts on that settings page.
            settings_open: std::env::var("KIT_PAGE").is_ok_and(|p| p == "settings" || p == "shortcuts"),
            settings_page: if std::env::var("KIT_PAGE").is_ok_and(|p| p == "shortcuts") { SettingsPage::Shortcuts } else { SettingsPage::default() },
            _appearance: appearance,
            status: "indexeren…".into(),
            _index_task: index_task,
            _usages_task: Task::ready(()),
        }
    }

    fn on_index(&mut self, built: anyhow::Result<(Index, Duration)>, window: &mut Window, cx: &mut Context<Self>) {
        match built {
            Ok((index, took)) => {
                let index = Arc::new(index);
                let tree = crate::tree::build(&index);
                self.tree_icons = Rc::new(tree.icons);
                self.tree_files = Rc::new(tree.files);
                self.tree_state.update(cx, |t, cx| t.set_items(tree.items, cx));
                self.shared.borrow_mut().index = Some(index.clone());
                self.index = Some(index);
                self.index_time = took;
                self.status = "klaar — ⌘O om een class te zoeken".into();
                let welcome = WELCOME.replace("indexeren…", "klaar");
                self.editor.update(cx, |st, cx| st.set_value(welcome, window, cx));
                // Development aid: KIT_OPEN=path:line opens a file right after indexing.
                if let Some((path, line)) = std::env::var("KIT_OPEN").ok().and_then(|v| {
                    let (p, l) = v.rsplit_once(':')?;
                    Some((p.to_string(), l.parse::<u32>().ok()?))
                }) && let Some(&file) = self.tree_files.get(&SharedString::from(path))
                {
                    self.jump(Loc { file, line: line.saturating_sub(1), col: 0 }, window, cx);
                }
            }
            Err(e) => self.status = format!("indexeren mislukt: {e}").into(),
        }
        cx.notify();
    }

    // ── navigation ────────────────────────────────────────────────────────────

    fn cursor_loc(&self, cx: &App) -> Option<Loc> {
        let file = self.current?;
        let st = self.editor.read(cx);
        let p = st.text().offset_to_point(st.cursor());
        Some(Loc { file, line: p.row as u32, col: p.column as u32 })
    }

    /// Navigate to `loc`, recording the current position for ⌘[.
    fn jump(&mut self, loc: Loc, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(cur) = self.cursor_loc(cx)
            && (cur.file != loc.file || cur.line != loc.line)
        {
            self.back.push(cur);
            if self.back.len() > 200 {
                self.back.remove(0);
            }
            self.forward.clear();
        }
        self.open_location(loc, window, cx);
    }

    fn open_location(&mut self, loc: Loc, window: &mut Window, cx: &mut Context<Self>) {
        self.settings_open = false;
        if std::env::var_os("KIT_DEBUG").is_some() {
            eprintln!("open_location {loc:?}");
        }
        let Some(index) = self.index.clone() else { return };
        if self.current != Some(loc.file) {
            let path = index.abs_path(loc.file);
            let src = match std::fs::read_to_string(&path) {
                Ok(s) => s,
                Err(e) => {
                    self.status = format!("kan {} niet lezen: {e}", path.display()).into();
                    cx.notify();
                    return;
                }
            };
            let lang = highlighter_for(&path);
            let value = src.clone();
            self.editor.update(cx, |st, cx| {
                st.set_highlighter(lang, cx);
                st.set_value(value, window, cx);
            });
            self.shared.borrow_mut().current = index.ctx_from_source(loc.file, src);
            self.current = Some(loc.file);
            self.recent.retain(|&f| f != loc.file);
            self.recent.push(loc.file);

            let id: SharedString = index.files[loc.file as usize].path.to_string_lossy().to_string().into();
            self.tree_state.update(cx, |t, cx| {
                t.reveal_item(&id, ScrollStrategy::Center, cx);
                if let Some(ix) = t.index_of(&id) {
                    t.set_selected_index(Some(ix), cx);
                }
            });
        }
        self.editor.update(cx, |st, cx| {
            let text = st.text().clone();
            let offset = text.point_to_offset(Point::new(loc.line as usize, loc.col as usize));
            st.set_cursor_position(text.offset_to_position(offset), window, cx);
        });
        cx.notify();
    }

    /// ⌘-click / ⌘B at a 0-based row / byte column of the open file.
    fn navigate_from(&mut self, row: u32, col: u32, window: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.index.clone() else { return };
        let Some(file) = self.current else { return };
        let Some(res) = self.shared.borrow().resolve(row, col) else {
            self.flash("geen symbool onder de cursor", cx);
            return;
        };
        // On a declaration itself, IntelliJ shows its usages.
        if let Some(d) = res.declaration
            && (res.targets.is_empty() || res.targets == [Target::Decl(d)])
        {
            self.find_usages_of(d, window, cx);
            return;
        }
        match res.targets.len() {
            0 => {
                let why = match res.conf {
                    Conf::External => format!("‘{}’ komt van buiten de code (bibliotheek / JDK)", res.name),
                    _ => format!("‘{}’ niet gevonden", res.name),
                };
                self.flash(why, cx);
            }
            1 => {
                let (f, line, col) = index.target_location(file, &res.targets[0]);
                self.jump(Loc { file: f, line, col }, window, cx);
            }
            _ => {
                let rows = res
                    .targets
                    .iter()
                    .map(|t| {
                        let (f, line, col) = index.target_location(file, t);
                        match t {
                            Target::Decl(d) => decl_row(&index, *d),
                            Target::Local { .. } => ResultRow {
                                loc: Loc { file: f, line, col },
                                badge: Badge::Icon("variable"),
                                title: res.name.clone().into(),
                                detail: format!("lokaal · regel {}", line + 1).into(),
                            },
                        }
                    })
                    .collect();
                self.show_results(format!("Definities van ‘{}’ (ambigu)", res.name), rows, cx);
            }
        }
    }

    /// The declaration the cursor is on or refers to.
    fn decl_at_cursor(&mut self, cx: &mut Context<Self>) -> Option<DeclId> {
        let loc = self.cursor_loc(cx)?;
        let Some(res) = self.shared.borrow().resolve(loc.line, loc.col) else {
            self.flash("geen symbool onder de cursor", cx);
            return None;
        };
        if let Some(d) = res.declaration {
            return Some(d);
        }
        let decl = res.targets.iter().find_map(|t| match t {
            Target::Decl(d) => Some(*d),
            _ => None,
        });
        if decl.is_none() {
            self.flash(format!("‘{}’ is geen declaratie uit de index", res.name), cx);
        }
        decl
    }

    fn go_to_definition(&mut self, _: &GoToDefinition, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(loc) = self.cursor_loc(cx) {
            self.navigate_from(loc.line, loc.col, window, cx);
        }
    }

    fn go_to_implementation(&mut self, _: &GoToImplementation, window: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.index.clone() else { return };
        let Some(d) = self.decl_at_cursor(cx) else { return };
        let decl = index.decl(d);
        let t = Instant::now();
        let ids: Vec<DeclId> = if decl.kind.is_type() {
            index.implementations(d).into_iter().map(|(id, _)| id).collect()
        } else {
            index.overrides(d)
        };
        let took = t.elapsed();
        match ids.len() {
            0 => self.flash(format!("geen implementaties van ‘{}’", decl.name), cx),
            1 => {
                let i = index.decl(ids[0]);
                self.jump(Loc { file: i.file, line: i.line, col: i.col }, window, cx);
            }
            n => {
                let rows = ids.iter().map(|&id| decl_row(&index, id)).collect();
                self.show_results(format!("Implementaties van ‘{}’ — {n}", decl.name), rows, cx);
                if let Some(r) = self.results.as_mut() {
                    r.took = Some(took);
                }
            }
        }
    }

    fn find_usages(&mut self, _: &FindUsages, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(d) = self.decl_at_cursor(cx) {
            self.find_usages_of(d, window, cx);
        }
    }

    fn find_usages_of(&mut self, d: DeclId, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.index.clone() else { return };
        let name = index.decl(d).name.to_string();
        self.results_open = true;
        self.results = Some(Results {
            title: format!("Usages van ‘{name}’ — zoeken…").into(),
            rows: Vec::new(),
            loading: true,
            took: None,
        });
        cx.notify();
        let bg = index.clone();
        self._usages_task = cx.spawn(async move |this, cx| {
            let (usages, took) = cx
                .background_spawn(async move {
                    let t = Instant::now();
                    let u = bg.usages(d);
                    (u, t.elapsed())
                })
                .await;
            _ = this.update(cx, |this, cx| {
                let rows: Vec<ResultRow> = usages
                    .iter()
                    .filter(|u| u.kind != UsageKind::Import)
                    .map(|u| {
                        let path = index.files[u.file as usize].path.to_string_lossy();
                        let badge = match u.kind {
                            UsageKind::Sure => Badge::Text("●", rgb(0x3FB68B).into()),
                            UsageKind::Likely => Badge::Text("◐", rgb(0xE8A33D).into()),
                            UsageKind::Possible => Badge::Text("○", rgb(0x8A8F98).into()),
                            UsageKind::Template => Badge::Text("<>", rgb(0x42B883).into()),
                            UsageKind::Import => Badge::Text("im", rgb(0x8A8F98).into()),
                        };
                        ResultRow {
                            loc: Loc { file: u.file, line: u.line, col: u.col },
                            badge,
                            title: u.line_text.trim().to_string().into(),
                            detail: format!("{}:{}", palette::short_path(&path), u.line + 1).into(),
                        }
                    })
                    .collect();
                let n = rows.len();
                this.results = Some(Results {
                    title: format!("Usages van ‘{name}’ — {n}").into(),
                    rows,
                    loading: false,
                    took: Some(took),
                });
                cx.notify();
            });
        });
    }

    fn navigate_back(&mut self, _: &NavigateBack, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(loc) = self.back.pop() {
            if let Some(cur) = self.cursor_loc(cx) {
                self.forward.push(cur);
            }
            self.open_location(loc, window, cx);
        }
    }

    fn navigate_forward(&mut self, _: &NavigateForward, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(loc) = self.forward.pop() {
            if let Some(cur) = self.cursor_loc(cx) {
                self.back.push(cur);
            }
            self.open_location(loc, window, cx);
        }
    }

    fn close_panel(&mut self, _: &ClosePanel, _: &mut Window, cx: &mut Context<Self>) {
        if self.settings_open {
            self.settings_open = false;
        } else {
            self.results_open = false;
        }
        cx.notify();
    }

    fn toggle_results(&mut self, _: &ToggleResults, _: &mut Window, cx: &mut Context<Self>) {
        self.results_open = !self.results_open;
        cx.notify();
    }

    fn toggle_sidebar(&mut self, _: &ToggleSidebar, _: &mut Window, cx: &mut Context<Self>) {
        self.sidebar_open = !self.sidebar_open;
        cx.notify();
    }

    fn show_results(&mut self, title: String, rows: Vec<ResultRow>, cx: &mut Context<Self>) {
        self.results = Some(Results { title: title.into(), rows, loading: false, took: None });
        self.results_open = true;
        cx.notify();
    }

    fn flash(&mut self, msg: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.status = msg.into();
        cx.notify();
    }

    // ── palette ───────────────────────────────────────────────────────────────

    fn go_to_class(&mut self, _: &GoToClass, window: &mut Window, cx: &mut Context<Self>) {
        self.open_palette(Mode::Class, window, cx);
    }

    fn go_to_file(&mut self, _: &GoToFile, window: &mut Window, cx: &mut Context<Self>) {
        self.open_palette(Mode::File, window, cx);
    }

    fn go_to_symbol(&mut self, _: &GoToSymbol, window: &mut Window, cx: &mut Context<Self>) {
        self.open_palette(Mode::Symbol, window, cx);
    }

    fn recent_files(&mut self, _: &RecentFiles, window: &mut Window, cx: &mut Context<Self>) {
        self.open_palette(Mode::Recent, window, cx);
    }

    fn open_palette(&mut self, mode: Mode, window: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.index.clone() else {
            self.flash("nog aan het indexeren…", cx);
            return;
        };
        self.palette_mode = mode;
        self.palette_entries = palette::search(&index, mode, "", &self.recent);
        self.palette.update(cx, |p, cx| p.set_query("", window, cx));
        cx.notify();
        if self.palette_open {
            self.palette.read(cx).focus_handle(cx).focus(window, cx);
            return;
        }
        self.palette_open = true;

        let palette = self.palette.clone();
        let owner = cx.weak_entity();
        let focus_on_mount = Rc::new(Cell::new(true));
        window.open_dialog(cx, move |dialog, _, _| {
            let palette = palette.clone();
            let close_owner = owner.clone();
            let owner = owner.clone();
            let focus_on_mount = focus_on_mount.clone();
            dialog
                .close_button(false)
                .p_0()
                .w(px(760.))
                .on_close(move |_, _, cx| {
                    _ = close_owner.update(cx, |this, _| this.palette_open = false);
                })
                .content(move |content, window, cx| {
                    if focus_on_mount.replace(false) {
                        let palette = palette.clone();
                        window.defer(cx, move |window, cx| palette.read(cx).focus_handle(cx).focus(window, cx));
                    }
                    let (entries, mode) = owner
                        .read_with(cx, |this, _| (this.palette_entries.clone(), this.palette_mode))
                        .unwrap_or((Vec::new(), Mode::Class));
                    let items = entries.into_iter().map(|e| {
                        let label = e.name.clone();
                        CommandItem::new().label(label).child(move |_, cx| palette::render_row(&e, cx))
                    });
                    let query_owner = owner.clone();
                    let confirm_owner = owner.clone();
                    content.child(
                        Command::new(&palette)
                            .bordered(false)
                            .large()
                            .filterable(false)
                            .placeholder(mode.placeholder())
                            .max_h(px(520.))
                            .items(items)
                            .on_query(move |q, window, cx| {
                                _ = query_owner.update(cx, |this, cx| this.on_palette_query(q, cx));
                                window.refresh();
                            })
                            .on_confirm(move |ix, window, cx| {
                                _ = confirm_owner.update(cx, |this, cx| this.on_palette_confirm(ix.row, window, cx));
                            }),
                    )
                })
        });
    }

    fn on_palette_query(&mut self, q: &str, cx: &mut Context<Self>) {
        if let Some(index) = self.index.clone() {
            self.palette_entries = palette::search(&index, self.palette_mode, q, &self.recent);
            cx.notify();
        }
    }

    fn on_palette_confirm(&mut self, row: usize, window: &mut Window, cx: &mut Context<Self>) {
        if std::env::var_os("KIT_DEBUG").is_some() {
            eprintln!("palette confirm row {row} of {}", self.palette_entries.len());
        }
        let Some(e) = self.palette_entries.get(row).cloned() else { return };
        self.palette_open = false;
        window.close_dialog(cx);
        self.jump(Loc { file: e.file, line: e.line, col: e.col }, window, cx);
    }

    // ── rendering ─────────────────────────────────────────────────────────────

    fn render_tree(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let view = cx.entity();
        let tree_icons = self.tree_icons.clone();
        let tree_files = self.tree_files.clone();
        tree(&self.tree_state, move |ix, entry, _selected, _window, cx| {
            let item = entry.item().clone();
            let icon = icons::icon(tree_icons.get(&item.id).copied().unwrap_or(if entry.is_folder() { "folder" } else { "unknown" }), cx);
            let view = view.clone();
            let tree_files = tree_files.clone();
            ListItem::new(ix)
                .w_full()
                .rounded(cx.theme().radius)
                .py_0p5()
                .px_2()
                .pl(px(14.) * entry.depth() + px(8.))
                .child(h_flex().gap_2().overflow_hidden().child(icon).child(div().truncate().child(item.label.clone())))
                .on_click(move |_, window, cx| {
                    if item.is_folder() {
                        return;
                    }
                    let Some(&file) = tree_files.get(&item.id) else { return };
                    view.update(cx, |this, cx| this.jump(Loc { file, line: 0, col: 0 }, window, cx));
                })
        })
        .text_sm()
        .px_1()
        .text_color(cx.theme().sidebar_foreground)
        .h_full()
    }

    fn render_results(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        if !self.results_open {
            return None;
        }
        static EMPTY: std::sync::LazyLock<Results> = std::sync::LazyLock::new(|| Results {
            title: "Nog geen resultaten — ⌥⌘B implementaties, ⌥F7 usages".into(),
            rows: Vec::new(),
            loading: false,
            took: None,
        });
        let r = self.results.as_ref().unwrap_or(&EMPTY);
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let mut list = v_flex().id("results-list").flex_1().overflow_y_scroll().px_1().pb_1();
        for (ix, row) in r.rows.iter().enumerate().take(5000) {
            let loc = row.loc;
            list = list.child(
                h_flex()
                    .id(("result", ix))
                    .gap_2()
                    .px_2()
                    .py(px(3.))
                    .rounded(theme.radius)
                    .cursor_pointer()
                    .hover(|s| s.bg(theme.list_hover))
                    .on_click(cx.listener(move |this, _, window, cx| this.jump(loc, window, cx)))
                    .child(match row.badge {
                        Badge::Icon(name) => icons::icon(name, cx),
                        Badge::Text(t, c) => div().flex_none().w(px(16.)).text_xs().text_color(c).child(t).into_any_element(),
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_family(theme.mono_font_family.clone())
                            .text_sm()
                            .child(row.title.clone()),
                    )
                    .child(div().flex_none().max_w(px(520.)).truncate().text_xs().text_color(muted).child(row.detail.clone())),
            );
        }
        let took = r.took.map(|d| format!("{:.1} ms", d.as_secs_f64() * 1000.)).unwrap_or_default();
        Some(
            v_flex()
                .h(px(280.))
                .flex_none()
                .border_t_1()
                .border_color(theme.border)
                .bg(theme.sidebar)
                .child(
                    h_flex()
                        .px_3()
                        .py_1()
                        .gap_3()
                        .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(r.title.clone()))
                        .when(r.loading, |d| d.child(div().text_xs().text_color(muted).child("…")))
                        .child(div().text_xs().text_color(muted).child(took))
                        .child(div().flex_1())
                        .child(
                            div()
                                .id("close-results")
                                .text_xs()
                                .text_color(muted)
                                .cursor_pointer()
                                .child("esc ✕")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.results_open = false;
                                    cx.notify();
                                })),
                        ),
                )
                .child(list),
        )
    }

    /// An empty toolbar spot that moves the window (and zooms it on double click).
    fn drag_region(&self, id: &'static str) -> Stateful<Div> {
        let (down, up, moved) = (self.drag_pending.clone(), self.drag_pending.clone(), self.drag_pending.clone());
        div()
            .id(id)
            .window_control_area(WindowControlArea::Drag)
            .on_double_click(|_, window, _| window.titlebar_double_click())
            // Buttons prevent the default on press; only bare toolbar starts a move.
            .on_mouse_down(MouseButton::Left, move |_, window, _| down.set(!window.default_prevented()))
            .on_mouse_up(MouseButton::Left, move |_, _, _| up.set(false))
            .on_mouse_move(move |e: &MouseMoveEvent, window, _| {
                if e.pressed_button != Some(MouseButton::Left) {
                    moved.set(false);
                } else if moved.replace(false) {
                    window.start_window_move();
                }
            })
    }

    /// Sidebar toggle + back / forward, right of the traffic lights.
    fn render_nav_buttons(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let lights = if window.is_fullscreen() { px(6.) } else { TRAFFIC_LIGHTS_W - RAIL_W };
        h_flex()
            .flex_none()
            .pl(lights)
            .gap_0p5()
            .child(
                Button::new("toggle-sidebar")
                    .ghost()
                    .small()
                    .icon(IconName::PanelLeft)
                    .tooltip_with_action("Zijbalk", &ToggleSidebar, None)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.sidebar_open = !this.sidebar_open;
                        cx.notify();
                    })),
            )
            .child(
                Button::new("nav-back")
                    .ghost()
                    .small()
                    .icon(IconName::ArrowLeft)
                    .disabled(self.back.is_empty())
                    .tooltip_with_action("Terug", &NavigateBack, None)
                    .on_click(cx.listener(|this, _, window, cx| this.navigate_back(&NavigateBack, window, cx))),
            )
            .child(
                Button::new("nav-forward")
                    .ghost()
                    .small()
                    .icon(IconName::ArrowRight)
                    .disabled(self.forward.is_empty())
                    .tooltip_with_action("Vooruit", &NavigateForward, None)
                    .on_click(cx.listener(|this, _, window, cx| this.navigate_forward(&NavigateForward, window, cx))),
            )
    }

    /// Top of the sidebar: room for the traffic lights, the nav buttons, then a search row.
    fn render_sidebar(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let nav = self.render_nav_buttons(window, cx);
        let tree = self.render_tree(cx);
        let theme = cx.theme();
        v_flex()
            .size_full()
            .bg(theme.sidebar)
            .child(self.drag_region("sidebar-bar").h(TOOLBAR_H).flex_none().flex().items_center().child(nav))
            .child(
                div().px_2().pb_2().flex_none().child(
                    h_flex()
                        .id("sidebar-search")
                        .h(px(30.))
                        .px_2()
                        .gap_2()
                        .rounded(theme.radius)
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .cursor_pointer()
                        .hover(|s| s.bg(theme.list_hover))
                        .on_click(cx.listener(|this, _, window, cx| this.open_palette(Mode::Class, window, cx)))
                        .child(gpui_kit::component::Icon::new(IconName::Search).small())
                        .child(div().flex_1().child("Zoeken"))
                        .child(div().text_xs().child("⌘O")),
                ),
            )
            .child(div().flex_1().min_h_0().child(tree))
    }

    /// Main toolbar: breadcrumb (project / repo / module / file) and panel toggles.
    fn render_toolbar(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let nav = (!self.sidebar_open).then(|| self.render_nav_buttons(window, cx));
        let crumbs = self.breadcrumb(cx);
        let results_open = self.results_open;
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let mut bar = h_flex().size_full().gap_2().pr_2().pl_3().text_sm();
        let n = crumbs.len();
        for (i, (icon, label)) in crumbs.into_iter().enumerate() {
            if i > 0 {
                bar = bar.child(div().text_color(muted).child("/"));
            }
            let last = i + 1 == n;
            bar = bar.child(
                h_flex()
                    .gap_1p5()
                    .flex_none()
                    .when(!last, |d| d.text_color(muted))
                    .when(last, |d| d.font_weight(FontWeight::MEDIUM))
                    .child(icon)
                    .child(label),
            );
        }
        let bar = bar.child(div().flex_1()).child(
            Button::new("toggle-results")
                .ghost()
                .small()
                .icon(IconName::PanelBottom)
                .selected(results_open)
                .tooltip_with_action("Resultaten", &ToggleResults, None)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.results_open = !this.results_open;
                    cx.notify();
                })),
        );
        self.drag_region("main-bar")
            .h(TOOLBAR_H)
            .flex_none()
            .flex()
            .items_center()
            .border_b_1()
            .border_color(theme.border)
            .children(nav)
            .child(bar)
    }

    fn breadcrumb(&self, cx: &App) -> Vec<(AnyElement, SharedString)> {
        let project = self.root.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let folder = |cx: &App| gpui_kit::component::Icon::new(IconName::Folder).small().text_color(cx.theme().muted_foreground).into_any_element();
        let mut out: Vec<(AnyElement, SharedString)> = vec![(folder(cx), project.into())];
        let (Some(index), Some(f)) = (&self.index, self.current) else { return out };
        let path = index.files[f as usize].path.to_string_lossy().to_string();
        let parts: Vec<&str> = path.split('/').collect();
        if parts.len() > 1 {
            out.push((icons::icon("folder", cx), parts[0].to_string().into()));
        }
        // Deepest module (a directory with a build file) below the repo folder.
        if let Some(module) = (2..parts.len())
            .rev()
            .map(|k| parts[..k].join("/"))
            .find(|dir| self.tree_icons.get(&SharedString::from(format!("dir:{dir}"))) == Some(&"module"))
        {
            let name = module.rsplit('/').next().unwrap_or(&module).to_string();
            out.push((icons::icon("module", cx), name.into()));
        }
        let file = parts.last().copied().unwrap_or_default().to_string();
        out.push((icons::icon(icons::file_icon(index, f), cx), file.into()));
        out
    }

    fn render_status(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let stats = match &self.index {
            Some(i) => format!(
                "{} bestanden · {} declaraties · geïndexeerd in {:.2} s",
                i.files.len(),
                i.decls.len(),
                self.index_time.as_secs_f64()
            ),
            None => "indexeren…".to_string(),
        };
        let pos = self
            .cursor_loc(cx)
            .map(|l| format!("{}:{}", l.line + 1, l.col + 1))
            .unwrap_or_default();
        StatusBar::new()
            .left(div().text_xs().text_color(theme.muted_foreground).child(stats))
            .left(div().text_xs().child(self.status.clone()))
            .right(div().text_xs().text_color(theme.muted_foreground).child(pos))
    }
}

fn decl_row(index: &Index, id: DeclId) -> ResultRow {
    let d = index.decl(id);
    let path = index.files[d.file as usize].path.to_string_lossy();
    let container = d.container.map(|c| format!("{} · ", index.decl(c).name)).unwrap_or_default();
    ResultRow {
        loc: Loc { file: d.file, line: d.line, col: d.col },
        badge: Badge::Icon(icons::decl_icon(d.kind, index.files[d.file as usize].lang)),
        title: d.name.to_string().into(),
        detail: format!("{container}{}:{}", palette::short_path(&path), d.line + 1).into(),
    }
}

/// GPUI Kit highlighter name for a path (there is no Vue grammar: HTML is close enough).
fn highlighter_for(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()).unwrap_or_default() {
        "kt" | "kts" => "kotlin",
        "java" => "java",
        "ts" | "mts" | "cts" => "typescript",
        "tsx" => "tsx",
        "js" | "mjs" | "cjs" | "jsx" => "javascript",
        "vue" | "html" | "htm" => "html",
        "css" | "scss" => "css",
        "json" => "json",
        "yaml" | "yml" => "yaml",
        "md" => "markdown",
        "sql" => "sql",
        "toml" => "toml",
        _ => "text",
    }
}

impl Focusable for KitApp {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

const TOOLBAR_H: Pixels = px(48.);
/// Space reserved for the macOS traffic lights (positioned in `main.rs`).
const TRAFFIC_LIGHTS_W: Pixels = px(90.);

impl Render for KitApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rail = self.render_rail(cx);
        let settings = self.settings_open.then(|| self.render_settings(cx));
        let toolbar = self.render_toolbar(window, cx);
        let sidebar = self.sidebar_open.then(|| self.render_sidebar(window, cx));
        let results = self.render_results(cx);
        let status = self.render_status(cx);
        let theme = cx.theme();
        let code = v_flex()
            .size_full()
            .child(toolbar)
            .child(
                div().flex_1().min_h_0().child(
                    Editor::new(&self.editor)
                        .readonly(true)
                        .bordered(false)
                        .p_0()
                        .h(relative(1.))
                        .font_family(theme.mono_font_family.clone())
                        .text_size(theme.mono_font_size),
                ),
            )
            .children(results);

        let main = match (settings, sidebar) {
            (Some(settings), _) => settings.into_any_element(),
            (None, sidebar) => match sidebar {
            Some(sidebar) => h_resizable("kit-main")
                .child(resizable_panel().size(px(300.)).size_range(px(180.)..px(600.)).child(sidebar))
                .child(code.into_any_element())
                .into_any_element(),
            None => code.into_any_element(),
            },
        };

        v_flex()
            .id("kit")
            .key_context("KitApp")
            .track_focus(&self.focus_handle)
            .size_full()
            .bg(theme.background)
            .text_color(theme.foreground)
            .on_action(cx.listener(Self::go_to_class))
            .on_action(cx.listener(Self::go_to_file))
            .on_action(cx.listener(Self::go_to_symbol))
            .on_action(cx.listener(Self::recent_files))
            .on_action(cx.listener(Self::go_to_definition))
            .on_action(cx.listener(Self::go_to_implementation))
            .on_action(cx.listener(Self::find_usages))
            .on_action(cx.listener(Self::navigate_back))
            .on_action(cx.listener(Self::navigate_forward))
            .on_action(cx.listener(Self::close_panel))
            .on_action(cx.listener(Self::toggle_results))
            .on_action(cx.listener(Self::toggle_sidebar))
            .on_action(cx.listener(Self::open_settings))
            .child(h_flex().flex_1().min_h_0().child(rail).child(div().flex_1().min_w_0().h_full().child(main)))
            .when(!self.settings_open, |d| d.child(status))
    }
}
