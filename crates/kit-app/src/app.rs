//! The main window: file tree, read-only code view, navigation, results panel.

use crate::definitions::{KitDefinitions, Shared, parse_origin};
use crate::palette::{self, Mode};
use crate::*;
use gpui_kit::component::command::{Command, CommandItem, CommandState};
use gpui_kit::component::input::{Editor, EditorState, InputEvent, InputState, Point, RopeExt};
use gpui_kit::component::list::ListItem;
use gpui_kit::component::menu::{PopupMenuItem, ShowContextMenu};
use gpui_kit::component::resizable::{ResizableState, h_resizable, resizable_panel, v_resizable};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::tree::{TreeItem, TreeState};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme, Disableable as _, IconName, InteractiveElementExt as _, Selectable as _, Sizable, WindowExt, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use kit_index::{Conf, DeclId, FileId, Index, Target, Usage, UsageKind};
mod annotations;
mod blame;
mod bottom;
mod diff_nav;
mod diff_notes;
mod file_actions;
mod file_views;
mod file_selection;
mod appearance;
mod git_settings;
mod git_view;
mod indexes;
mod projects;
mod process_view;
mod workspace_drag;
mod sidebar_sections;
mod settings_view;
mod tab_strip;
mod tabs;

use crate::workspace_order::WorkspaceRow;
use workspace_drag::{RowDrag, Surface};
use crate::icons;
use crate::settings::{ColorMode, FolderRule, RepoSort, Settings};
use settings_view::SettingsPage;
use tabs::{OpenTab, TabKind};
use indexes::{FileRef, IndexId, WORKSPACE};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Loc {
    file: FileRef,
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
    pub project: crate::project::Project,
    focus_handle: FocusHandle,
    indexes: indexes::Indexes,
    index_time: Duration,
    tabs: Vec<OpenTab>,
    tab_clock: u64,
    active: Option<usize>,
    tab_scroll: ScrollHandle,
    tree_state: Entity<TreeState>,
    _tree_changes: Subscription,
    file_selection: Option<file_selection::FileSelection>,
    file_view: file_views::FileView,
    file_view_empty: bool,
    file_action_pending: bool,
    changed_files: file_views::ChangedFiles,
    sections: Vec<sidebar_sections::Section>,
    section_scroll: ScrollHandle,
    commit_dates: HashMap<PathBuf, i64>,
    _commit_dates_task: Task<()>,
    _activation: Subscription,
    workspace_tree: Rc<crate::tree::Tree>,
    active_file_tree: Rc<crate::tree::Tree>,
    repo_rows: Rc<HashMap<SharedString, PathBuf>>,
    palette: Entity<CommandState>,
    palette_mode: Mode,
    palette_entries: Vec<palette::Entry>,
    palette_open: bool,
    back: Vec<Loc>,
    forward: Vec<Loc>,
    recent: Vec<FileRef>,
    results: Option<Results>,
    bottom: bottom::BottomPanel,
    processes: process_view::ProcessView,
    review: crate::review::Review,
    review_panel: annotations::ReviewPanel,
    note_popover: Option<annotations::NotePopover>,
    note_seq: u64,
    selection_button: annotations::SelectionButton,
    pending_gutter_menu: Option<(WeakEntity<EditorState>, gpui::Point<Pixels>)>,
    sidebar_open: bool,
    sidebar_split: Entity<ResizableState>,
    bottom_split: Entity<ResizableState>,
    git_sidebar: bool,
    git: git_view::GitView,
    shortcut_recorder: Option<Subscription>,
    shortcut_notice: Option<&'static str>,
    /// Left mouse went down on an empty toolbar spot: the next drag moves the window.
    drag_pending: Rc<Cell<bool>>,
    settings: Settings,
    settings_open: bool,
    settings_page: SettingsPage,
    appearance: appearance::AppearanceControls,
    workspace_draft: Option<projects::Draft>,
    git_form: Option<git_settings::GitForm>,
    folder_pattern_input: Entity<InputState>,
    folder_pattern_error: Option<&'static str>,
    _folder_pattern_events: Subscription,
    project_folder_error: Option<String>,
    _appearance: Subscription,
    /// Short-lived message at the bottom of the code view.
    toast: Option<SharedString>,
    _toast_task: Task<()>,
    index_error: Option<SharedString>,
    /// A file asked for (command line, "Open in") before indexing finished.
    pub pending_open: Option<crate::launch::Request>,
    _index_task: Task<()>,
    _usages_task: Task<()>,
}

/// Shown when no file is open.
const EMPTY_HINTS: &[shortcuts::Shortcut] = &[
    shortcuts::CLASS, shortcuts::FILE, shortcuts::RECENT, shortcuts::DEFINITION, shortcuts::USAGES, shortcuts::ANNOTATE, shortcuts::REVIEW, shortcuts::SETTINGS,
];

impl KitApp {
    pub fn new(project: crate::project::Project, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let settings = Settings::load();
        settings.apply(window, cx);
        // "System" follows the desktop's light/dark appearance live.
        let appearance = cx.observe_window_appearance(window, |this: &mut Self, window, cx| {
            if this.settings.color_mode == ColorMode::System {
                this.settings.apply(window, cx);
                this.appearance.sync(&this.settings, window, cx);
            }
        });
        let focus = cx.focus_handle();
        let f = focus.clone();
        window.defer(cx, move |window, cx| f.focus(window, cx));

        let activation = cx.observe_window_activation(window, |this: &mut Self, window, cx| {
            if window.is_window_active() {
                this.refresh_commit_dates(cx);
                this.refresh_changed_files(cx);
                this.on_window_active(cx);
            }
        });
        let appearance_controls = appearance::AppearanceControls::new(window, cx);
        let tree_state = cx.new(|cx| TreeState::new(cx));
        let tree_changes = cx.observe(&tree_state, |_, _, cx| cx.notify());
        let folder_pattern_input = cx.new(|cx| InputState::new(window, cx).placeholder("**/build"));
        let folder_pattern_events = cx.subscribe_in(&folder_pattern_input, window, |this: &mut Self, _, event: &InputEvent, window, cx| {
            match event {
                InputEvent::PressEnter { .. } => this.add_folder_pattern(window, cx),
                InputEvent::Change => {
                    this.folder_pattern_error = None;
                    cx.notify();
                }
                _ => {}
            }
        });
        let palette = cx.new(|cx| CommandState::new(window, cx));

        let (build_root, members) = (project.root.clone(), project.members.clone());
        let index_task = cx.spawn_in(window, async move |this, cx| {
            let built = cx
                .background_spawn(async move {
                    let t = Instant::now();
                    Index::build_scoped(&build_root, &members).map(|i| (i, t.elapsed()))
                })
                .await;
            _ = this.update_in(cx, |this, window, cx| this.on_index(built, window, cx));
        });

        let review = crate::review::Review::load(&project.root);
        let indexes = indexes::Indexes::new(&project, window, cx);
        let this = Self {
            project,
            focus_handle: focus,
            indexes,
            index_time: Duration::ZERO,
            tabs: Vec::new(),
            tab_clock: 0,
            active: None,
            tab_scroll: ScrollHandle::new(),
            tree_state,
            _tree_changes: tree_changes,
            file_selection: None,
            file_view: Default::default(),
            file_view_empty: true,
            file_action_pending: false,
            changed_files: Default::default(),
            sections: Vec::new(),
            section_scroll: ScrollHandle::new(),
            commit_dates: HashMap::new(),
            _commit_dates_task: Task::ready(()),
            _activation: activation,
            workspace_tree: Rc::default(),
            active_file_tree: Rc::default(),
            repo_rows: Rc::default(),
            palette,
            palette_mode: Mode::Class,
            palette_entries: Vec::new(),
            palette_open: false,
            back: Vec::new(),
            forward: Vec::new(),
            recent: Vec::new(),
            results: None,
            bottom: Default::default(),
            processes: process_view::ProcessView::new(settings.process_grouping, window, cx),
            review,
            review_panel: Default::default(),
            note_popover: None,
            note_seq: 0,
            selection_button: Default::default(),
            pending_gutter_menu: None,
            sidebar_open: true,
            sidebar_split: cx.new(|_| ResizableState::default()),
            bottom_split: cx.new(|_| ResizableState::default()),
            git_sidebar: std::env::var("KIT_PAGE").as_deref() == Ok("git"),
            git: git_view::GitView::default(),
            shortcut_recorder: None,
            shortcut_notice: None,
            drag_pending: Rc::default(),
            settings,
            // Development aid: KIT_PAGE=settings|shortcuts starts on that settings page.
            settings_open: std::env::var("KIT_PAGE").is_ok_and(|p| ["settings", "projects", "shortcuts", "vcs"].contains(&p.as_str())),
            settings_page: match std::env::var("KIT_PAGE").as_deref() {
                Ok("shortcuts") => SettingsPage::Shortcuts,
                Ok("projects") => SettingsPage::Projects,
                Ok("vcs") => SettingsPage::Git,
                _ => SettingsPage::default(),
            },
            appearance: appearance_controls,
            workspace_draft: None,
            git_form: None,
            folder_pattern_input,
            folder_pattern_error: None,
            _folder_pattern_events: folder_pattern_events,
            project_folder_error: None,
            _appearance: appearance,
            toast: None,
            _toast_task: Task::ready(()),
            index_error: None,
            pending_open: None,
            _index_task: index_task,
            _usages_task: Task::ready(()),
        };
        this.appearance.sync(&this.settings, window, cx);
        let mut this = this;
        this.refresh_changed_files(cx);
        if std::env::var("KIT_PAGE").as_deref() == Ok("processes") {
            this.show_bottom_tab(bottom::BottomTab::Processes, cx);
        }
        if this.git_sidebar {
            this.git_refresh(cx);
        }
        // Back in the window (after an agent or a terminal touched the repo): re-read.
        this.git._activation = Some(cx.observe_window_activation(window, |this: &mut Self, window, cx| {
            let has_git_diff = this.tabs.iter().any(|t| t.diff().is_some_and(|d| d.against.is_some()));
            if window.is_window_active() && (this.git_sidebar || has_git_diff) && !this.settings_open {
                this.git_refresh(cx);
            }
        }));
        this
    }

    fn on_index(&mut self, built: anyhow::Result<(Index, Duration)>, window: &mut Window, cx: &mut Context<Self>) {
        let built = match built {
            Ok((index, took)) => {
                self.index_time = took;
                Ok(index)
            }
            Err(e) => {
                self.index_error = Some(tf!("indexing failed: {e}", e = e).into());
                Err(e)
            }
        };
        self.on_index_built(WORKSPACE, built, cx);
        if let Some(index) = self.index().cloned() {
                self.refresh_commit_dates(cx);
                self.recent = crate::recent_files::load().iter().filter_map(|path| {
                    let relative = dunce::simplified(path).strip_prefix(dunce::simplified(&index.root)).ok()?;
                    self.workspace_tree.files.get(crate::tree::path_id(relative).as_str()).copied().map(FileRef::workspace)
                }).collect();
                // Development aid: KIT_OPEN=path:line[,path:line…] opens files right after indexing.
                for spec in std::env::var("KIT_OPEN").unwrap_or_default().split(',') {
                    let Some((path, line)) = spec.rsplit_once(':') else { continue };
                    let Ok(line) = line.parse::<u32>() else { continue };
                    if let Some(&file) = self.workspace_tree.files.get(crate::tree::path_id(Path::new(path)).as_str()) {
                        self.jump(Loc { file: FileRef::workspace(file), line: line.saturating_sub(1), col: 0 }, window, cx);
                    }
                }
        }
        if self.index().is_some()
            && let Some(req) = self.pending_open.take()
        {
            self.open_request(req, window, cx);
        }
        cx.notify();
    }

    /// Open a file from outside (command line, T3's "Open in"), once the index is there.
    pub fn open_request(&mut self, req: crate::launch::Request, window: &mut Window, cx: &mut Context<Self>) {
        if self.index().is_none() {
            self.pending_open = Some(req);
            return;
        }
        let Some(path) = req.file() else { return };
        let path = dunce::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        match self.indexes.find(&path) {
            Some(file) => {
                let loc = Loc { file, line: req.line.unwrap_or(1).saturating_sub(1), col: req.col.unwrap_or(1).saturating_sub(1) };
                self.jump(loc, window, cx);
            }
            None if self.indexes.building() => self.flash(t("still indexing…"), cx),
            None => {
                let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                self.flash(tf!("{name} is not in the project index", name = name), cx);
            }
        }
    }

    // ── navigation ────────────────────────────────────────────────────────────

    fn cursor_loc(&self, cx: &App) -> Option<Loc> {
        let tab = self.active_tab()?;
        let file = tab.file;
        let st = tab.editor.read(cx);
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
        if std::env::var_os("KIT_DEBUG").is_some() {
            eprintln!("open_location {loc:?}");
        }
        let Some(ix) = self.ensure_tab(loc.file, window, cx) else { return };
        self.activate_tab(ix, window, cx);
        self.tabs[ix].code().expect("code tab").editor.update(cx, |st, cx| {
            let text = st.text().clone();
            let offset = text.point_to_offset(Point::new(loc.line as usize, loc.col as usize));
            let pos = text.offset_to_position(offset);
            // The cursor stops at a fold: open the one hiding the target (e.g. an import).
            st.unfold_at(pos, cx);
            st.set_cursor_position(pos, window, cx);
        });
        cx.notify();
    }

    /// ⌘-click / ⌘B at a 0-based row / byte column of the open file.
    fn navigate_from(&mut self, row: u32, col: u32, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.active_tab() else { return };
        let file = tab.file;
        let resolved = tab.shared.borrow().resolve(row, col);
        self.navigate(file, resolved, window, cx);
    }

    /// Go where `res`, resolved in `file`, leads: the one definition, a pick of several,
    /// or the usages when it is a declaration itself.
    fn navigate(&mut self, file: FileRef, res: Option<kit_index::Resolution>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.indexes.get(file.ix).cloned() else { return };
        let Some(res) = res else {
            self.flash(t("no symbol under the cursor"), cx);
            return;
        };
        // On a declaration itself, IntelliJ shows its usages.
        if let Some(d) = res.declaration
            && (res.targets.is_empty() || res.targets == [Target::Decl(d)])
        {
            self.find_usages_of(file.ix, d, window, cx);
            return;
        }
        match res.targets.len() {
            0 => {
                let why = match res.conf {
                    Conf::External => tf!("‘{name}’ comes from outside the code (library / JDK)", name = res.name),
                    _ => tf!("‘{name}’ not found", name = res.name),
                };
                self.flash(why, cx);
            }
            1 => {
                let (id, line, col) = index.target_location(file.id, &res.targets[0]);
                self.jump(Loc { file: FileRef { ix: file.ix, id }, line, col }, window, cx);
            }
            _ => {
                let rows = res
                    .targets
                    .iter()
                    .map(|t| {
                        let (id, line, col) = index.target_location(file.id, t);
                        match t {
                            Target::Decl(d) => decl_row(&index, file.ix, *d),
                            Target::Local { .. } => ResultRow {
                                loc: Loc { file: FileRef { ix: file.ix, id }, line, col },
                                badge: Badge::Icon("variable"),
                                title: res.name.clone().into(),
                                detail: tf!("local · line {line}", line = line + 1).into(),
                            },
                        }
                    })
                    .collect();
                self.show_results(tf!("Definitions of ‘{name}’ (ambiguous)", name = res.name), rows, cx);
            }
        }
    }

    /// The declaration the cursor is on or refers to.
    fn decl_at_cursor(&mut self, cx: &mut Context<Self>) -> Option<(IndexId, DeclId)> {
        let loc = self.cursor_loc(cx)?;
        let ix = loc.file.ix;
        let resolved = self.active_tab()?.shared.borrow().resolve(loc.line, loc.col);
        let Some(res) = resolved else {
            self.flash(t("no symbol under the cursor"), cx);
            return None;
        };
        if let Some(d) = res.declaration {
            return Some((ix, d));
        }
        let decl = res.targets.iter().find_map(|t| match t {
            Target::Decl(d) => Some(*d),
            _ => None,
        });
        if decl.is_none() {
            self.flash(tf!("‘{name}’ is not a declaration from the index", name = res.name), cx);
        }
        decl.map(|d| (ix, d))
    }

    fn go_to_definition(&mut self, _: &GoToDefinition, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(loc) = self.cursor_loc(cx) {
            self.navigate_from(loc.line, loc.col, window, cx);
        }
    }

    fn go_to_implementation(&mut self, _: &GoToImplementation, window: &mut Window, cx: &mut Context<Self>) {
        let Some((ix, d)) = self.decl_at_cursor(cx) else { return };
        let Some(index) = self.indexes.get(ix).cloned() else { return };
        let decl = index.decl(d);
        let t = Instant::now();
        let ids: Vec<DeclId> = if decl.kind.is_type() {
            index.implementations(d).into_iter().map(|(id, _)| id).collect()
        } else {
            index.overrides(d)
        };
        let took = t.elapsed();
        match ids.len() {
            0 => self.flash(tf!("no implementations of ‘{name}’", name = decl.name), cx),
            1 => {
                let i = index.decl(ids[0]);
                self.jump(Loc { file: FileRef { ix, id: i.file }, line: i.line, col: i.col }, window, cx);
            }
            n => {
                let rows = ids.iter().map(|&id| decl_row(&index, ix, id)).collect();
                self.show_results(tf!("Implementations of ‘{name}’ — {n}", name = decl.name, n = n), rows, cx);
                if let Some(r) = self.results.as_mut() {
                    r.took = Some(took);
                }
            }
        }
    }

    fn find_usages(&mut self, _: &FindUsages, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((ix, d)) = self.decl_at_cursor(cx) {
            self.find_usages_of(ix, d, window, cx);
        }
    }

    fn find_usages_of(&mut self, ix: IndexId, d: DeclId, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.indexes.get(ix).cloned() else { return };
        let name = index.decl(d).name.to_string();
        self.search_usages(ix, index, name, move |index| index.usages(d), cx);
    }

    fn find_file_usages(&mut self, file: FileRef, cx: &mut Context<Self>) {
        let Some(index) = self.indexes.get(file.ix).cloned() else { return };
        let Some(info) = index.files.get(file.id as usize).filter(|f| !f.gone) else { return };
        let name = info.path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        self.search_usages(file.ix, index, name, move |index| index.file_usages(file.id), cx);
    }

    fn search_usages(&mut self, ix: IndexId, index: Arc<Index>, name: String, search: impl FnOnce(&Index) -> Vec<Usage> + Send + 'static, cx: &mut Context<Self>) {
        self.bottom.show(bottom::BottomTab::Results);
        self.results = Some(Results {
            title: tf!("Usages of ‘{name}’ — searching…", name = name).into(),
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
                    let u = search(&bg);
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
                            loc: Loc { file: FileRef { ix, id: u.file }, line: u.line, col: u.col },
                            badge,
                            title: u.line_text.trim().to_string().into(),
                            detail: format!("{}:{}", palette::short_path(&path), u.line + 1).into(),
                        }
                    })
                    .collect();
                let n = rows.len();
                this.results = Some(Results {
                    title: tf!("Usages of ‘{name}’ — {n}", name = name, n = n).into(),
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

    fn close_panel(&mut self, _: &ClosePanel, window: &mut Window, cx: &mut Context<Self>) {
        if self.active_tab().is_some() && self.note_popover.is_some() {
            self.close_note_popover(window, cx);
            return;
        }
        if self.active_diff().is_some() && self.close_diff_note(window, cx) {
            return;
        }
        if self.close_review_picker(cx) {
            return;
        }
        if self.settings_open {
            self.settings_open = false;
        } else {
            self.bottom.open = false;
        }
        self.update_process_polling(cx);
        cx.notify();
    }

    fn toggle_sidebar(&mut self, _: &ToggleSidebar, _: &mut Window, cx: &mut Context<Self>) {
        self.sidebar_open = !self.sidebar_open;
        cx.notify();
    }

    fn show_results(&mut self, title: String, rows: Vec<ResultRow>, cx: &mut Context<Self>) {
        self.results = Some(Results { title: title.into(), rows, loading: false, took: None });
        self.bottom.show(bottom::BottomTab::Results);
        cx.notify();
    }

    fn flash(&mut self, msg: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.toast = Some(msg.into());
        cx.notify();
        self._toast_task = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(2800)).await;
            _ = this.update(cx, |this, cx| {
                this.toast = None;
                cx.notify();
            });
        });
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
        let Some(index) = self.index().cloned() else {
            self.flash(t("still indexing…"), cx);
            return;
        };
        self.palette_mode = mode;
        self.palette_entries = palette::search(&index, mode, "", &self.workspace_recent(), self.workspace_current());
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
        if let Some(index) = self.index().cloned() {
            self.palette_entries = palette::search(&index, self.palette_mode, q, &self.workspace_recent(), self.workspace_current());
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
        self.jump(Loc { file: FileRef::workspace(e.file), line: e.line, col: e.col }, window, cx);
    }

    // ── rendering ─────────────────────────────────────────────────────────────

    fn rebuild_tree(&mut self, cx: &mut Context<Self>) {
        let Some(index) = self.index().cloned() else { return };
        let expanded = crate::tree::expanded_ids(&self.workspace_tree.items);
        let saved = self.settings.workspace_index(&self.project).map(|i| &self.settings.workspaces[i]);
        let members = if saved.is_some() { self.project.members.as_slice() } else { &[] };
        self.repo_rows = Rc::new(saved.map(|ws| crate::tree::repository_ids(&index.root, ws)).unwrap_or_default());
        let tree = crate::tree::build(&index, members);
        crate::tree::keep_expanded(&tree.items, &expanded);
        self.workspace_tree = Rc::new(tree);
        self.refresh_visible_tree(cx);
    }

    fn refresh_visible_tree(&mut self, cx: &mut Context<Self>) {
        let workspace = self.settings.workspace_index(&self.project).map(|i| &self.settings.workspaces[i]);
        self.active_file_tree = if self.file_view == file_views::FileView::Changed && let Some(index) = self.index() {
            let members = if workspace.is_some() { self.project.members.as_slice() } else { &[] };
            let tree = crate::tree::build_changed(index, members, &self.workspace_tree, &self.changed_files.statuses);
            crate::tree::keep_changed_expansion(&tree.items, &self.changed_files.items);
            self.changed_files.items = tree.items.clone();
            Rc::new(tree)
        } else {
            self.workspace_tree.clone()
        };
        let items = self.file_view_items(crate::tree::visible_items(&self.active_file_tree.items, self.settings.folder_rules(&self.project)));
        self.file_view_empty = items.is_empty();
        if self.file_view == file_views::FileView::Packages {
            let expanded: std::collections::HashSet<_> = self.sections.iter().map(|s| &s.tree).chain([&self.tree_state]).flat_map(|state| {
                let state = state.read(cx);
                (0..).map_while(|i| state.entry(i)).filter(|entry| entry.is_root())
                    .flat_map(|e| crate::tree::expanded_ids(std::slice::from_ref(e.item()))).collect::<Vec<_>>()
            }).collect();
            crate::tree::keep_expanded(&items, &expanded);
        }
        let selected = self.sections.iter().map(|section| &section.tree).chain([&self.tree_state])
            .find_map(|tree| tree.read(cx).selected_item().map(|item| item.id.clone()));
        self.sections.clear();
        if let Some(ws) = workspace {
            let mut sections = crate::tree::repository_sections(items, &self.repo_rows, ws);
            if self.file_view != file_views::FileView::Project { sections.retain(|section| !section.repositories.is_empty()); }
            for section in &mut sections {
                section.sort_repositories(&self.repo_rows, &self.commit_dates);
            }
            self.tree_state.update(cx, |t, cx| t.set_items(Vec::new(), cx));
            self.sections = sections.into_iter().map(|s| sidebar_sections::Section::new(s, cx)).collect();
        } else {
            self.tree_state.update(cx, |t, cx| t.set_items(items, cx));
        }
        if let Some(id) = selected {
            for state in self.sections.iter().map(|s| &s.tree).chain([&self.tree_state]) {
                if let Some(ix) = state.read(cx).index_of(&id) { state.update(cx, |t,cx| t.set_selected_index(Some(ix), cx)); }
            }
        }
        self.reconcile_file_selection(cx);
    }

    fn render_file_tree(&self, state: &Entity<TreeState>, grouped: bool, sort: RepoSort, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        use gpui_kit::component::menu::ContextMenuExt as _;
        let view = cx.entity();
        let menu_view = view.downgrade();
        let repo_rows = self.repo_rows.clone();
        let file_tree = self.active_file_tree.clone();
        let root = self.index().map(|index| index.root.clone());
        let statuses = self.changed_files.statuses.clone();
        let checkout_labels = self.changed_files.checkout_labels.clone();
        let project_view = self.file_view == file_views::FileView::Project;
        let changed_view = self.file_view == file_views::FileView::Changed;
        let show_folder_changes = project_view || changed_view;
        let scroll = state.read(cx).scroll_handle().clone();
        // Workspace sections are full-height trees inside one shared scroll area.
        // Standalone projects keep the virtual list's own scrollbar and bounce.
        let sectioned = !self.sections.is_empty();
        let list_style = sidebar_sections::file_list_style(sectioned);
        let menu_focus: Rc<RefCell<Option<FocusHandle>>> = Rc::default();
        let row_menu_focus = menu_focus.clone();
        let multi_selection = self.file_selection.clone();
        let clicked_tree = state.downgrade();
        let tree = gpui_kit::base::Tree::new(state).item(move |ix, entry, entry_state, _window, cx| {
            let item = entry.item();
            let test_folder = crate::tree::in_test_folder(&item.id);
            let file = file_tree.files.get(&item.id).copied();
            let file_path = root.as_ref().filter(|_| file.is_some() || (changed_view && !entry.is_folder()))
                .map(|r| r.join(item.id.as_ref()));
            let status = file_path.as_ref().and_then(|path| statuses.files.get(path).copied());
            let folder_changes = if show_folder_changes && file.is_none() {
                file_tree.top_level_folders.get(&item.id).and_then(|path| statuses.folder_changes(path))
            } else { None };
            let change_detail = folder_changes.map(file_views::folder_change_breakdown);
            let repo = repo_rows.get(&item.id);
            let folder_path = root.as_deref().and_then(|root| file_views::folder_path(root, &item.id));
            // Deeper folders carry the accent alone; only top-level rows count their files.
            let holds_changes = project_view && file.is_none()
                && (folder_changes.is_some() || folder_path.as_ref().is_some_and(|path| statuses.changed_folders.contains(path)));
            let checkout_label = folder_path.as_ref().and_then(|path| checkout_labels.get(path));
            let root_tooltip = if entry.is_root() || repo.is_some() || checkout_label.is_some() || folder_changes.is_some() {
                folder_path.as_ref().map(|path| {
                    let branch = checkout_label.or_else(|| path.ancestors().skip(1).find_map(|dir| checkout_labels.get(dir)));
                    file_views::root_folder_tooltip(&item.label, path, branch.map(String::as_str), change_detail.clone())
                })
            } else { None };
            let label = if let Some(branch) = checkout_label {
                h_flex().min_w_0().items_baseline().gap_1()
                    .child(div().min_w_0().truncate().child(item.label.clone()))
                    .child(div().min_w_0().truncate().text_xs().text_color(cx.theme().muted_foreground).child(branch.clone()))
                    .into_any_element()
            } else {
                item.label.clone().into_any_element()
            };
            let icon = if repo.is_some() {
                gpui_kit::component::Icon::new(IconName::Folder).small().into_any_element()
            } else {
                icons::icon(file_tree.icons.get(&item.id).copied().unwrap_or(if item.id.starts_with("package:") { "package" } else { "folder" }), cx)
            };
            let row = repo.filter(|_| project_view).cloned().map(WorkspaceRow::Repo);
            let view = view.clone();
            let selected = multi_selection.as_ref().map_or(entry_state.is_selected(), |selection| selection.ids.contains(&item.id));
            let selection = ListItem::new(ix)
                .when_some(status, |row, status| row.accessibility_label(format!("{}, {}", item.label, status.describe())))
                .when_some(folder_changes.zip(change_detail), |row, (changes, detail)| {
                    let total = file_views::changed_file_count_label(changes.total());
                    row.accessibility_label(format!("{}, {total}, {detail}", item.label))
                })
                .when(holds_changes && folder_changes.is_none(), |row| row.accessibility_label(tf!("{name}, contains changes", name = item.label)))
                .when_some(row, |el, row| {
                    let drag = RowDrag::new(view.downgrade(), Surface::Sidebar, row, item.label.clone());
                    let el = drag.source(el);
                    if sort == RepoSort::Manual { drag.target(el, grouped) } else { el }
                })
                .w_full()
                // ListItem defaults to the full base size; the rest of the sidebar is one step smaller.
                .text_sm()
                .rounded(cx.theme().radius)
                .selected(selected)
                .secondary_selected(entry_state.is_right_clicked())
                .disabled(entry.is_disabled())
                .h(sidebar_sections::ROW_HEIGHT)
                .pr(px(4.))
                .pl(px(14.) * entry.depth() + px(4.))
                .child(h_flex().w_full().gap_2().overflow_hidden()
                    .child(icon).child(div().flex_1().min_w_0().truncate()
                        .when(holds_changes && !selected, |label| label.text_color(cx.theme().primary))
                        .when_some(status, |label, status| label.text_color(git_view::status_color(status, cx)))
                        .when(status == Some(crate::git::Status::Deleted), |label| label.line_through())
                        .child(label))
                    .when_some(folder_changes, |row, changes| row.child(file_views::folder_change_badge(ix, changes.total(), cx))));
            // The test tint spans the entire row. Selection, hover and the context-menu
            // outline are independent, rounded highlights inset on both sides.
            let click_id = item.id.clone();
            let is_file = file_path.is_some();
            let clicked_tree = clicked_tree.clone();
            let mut row = div().id(("file-tree-row", ix)).w_full().h(sidebar_sections::ROW_HEIGHT).px(px(4.))
                .when(test_folder, |row| row.bg(cx.theme().success.opacity(0.14)))
                .when_some(root_tooltip, |row, tip| row.tooltip_show_delay(Duration::from_secs(1))
                    .tooltip(move |window, cx| {
                        let tip = tip.clone();
                        gpui_kit::component::tooltip::Tooltip::element(move |_, cx| tip.content(cx)).build(window, cx)
                    }))
                .child(selection)
                .when(!entry.is_disabled(), |row| row.on_click(move |event, window, cx| {
                    let modifiers = event.modifiers();
                    if modifiers.platform || modifiers.shift {
                        if let Some(clicked_tree) = clicked_tree.upgrade() {
                            view.update(cx, |this, cx| this.extend_file_selection(&click_id, modifiers.shift, modifiers.platform, &clicked_tree, window, cx));
                        }
                        // A modifier-click selects only: it must neither open a file nor
                        // let the underlying single-selection tree toggle a folder.
                        cx.stop_propagation();
                    } else {
                        view.update(cx, |this, cx| {
                            this.clear_file_selection(cx);
                            if is_file { this.open_sidebar_file(&click_id, window, cx); }
                        });
                    }
                }));
            if entry_state.is_selected() {
                let focus = cx.focus_handle();
                row = row.track_focus(&focus);
                *row_menu_focus.borrow_mut() = Some(focus);
            }
            let id = item.id.clone();
            let disabled = entry.is_disabled();
            let menu_view = menu_view.clone();
            let folder_tree = file_tree.clone();
            row.test_support().context_menu(move |menu, window, cx| {
                if disabled { return menu; }
                if let Some(path) = &file_path {
                    return file_views::file_context_menu(menu, file.map(FileRef::workspace), path.clone(), status != Some(crate::git::Status::Deleted), menu_view.clone(), window, cx);
                }
                let menu = if let Some(path) = &folder_path { menu.item(file_views::finder_item(path.clone())) } else { menu };
                let Some(dir) = id.strip_prefix("dir:").filter(|p| !p.is_empty()) else { return menu; };
                let path = Path::new(dir);
                let owner = menu_view.clone();
                let hide = move |label: String, path: &Path| {
                    let owner = owner.clone();
                    let rule = FolderRule::Folder(path.to_string_lossy().into_owned());
                    PopupMenuItem::new(label).on_click(move |_, window, cx| {
                        _ = owner.update(cx, |this, cx| this.add_folder_rule(rule.clone(), window, cx));
                    })
                };
                let menu = menu.item(hide(t("Hide").into(), path));
                let compact_parents: Vec<_> = path.ancestors().skip(1)
                    .take_while(|p| !p.as_os_str().is_empty() && !folder_tree.icons.contains_key(format!("dir:{}", p.display()).as_str()))
                    .map(Path::to_owned).collect();
                if compact_parents.is_empty() { return menu; }
                menu.submenu(t("Hide parent folder"), window, cx, move |menu, _, _| {
                    compact_parents.iter().fold(menu, |m, path| m.item(hide(path.to_string_lossy().into_owned(), path)))
                })
            }).into_any_element()
        })
        .list_style(list_style)
        .relative().size_full();
        let forwarding = Cell::new(false);
        let tree = div().id(SharedString::from(format!("file-tree-{}", state.entity_id())))
            .key_context("KitFileTree")
            .size_full().relative().text_sm().px_1().text_color(cx.theme().sidebar_foreground)
            .on_action(cx.listener(Self::copy_selected_file_path))
            .on_action(cx.listener(Self::find_selected_file_usages))
            // Preserve Shift+F10 on the tree's selected row without moving keyboard focus.
            .on_action(move |action: &ShowContextMenu, window, cx| {
                let focus = menu_focus.borrow().clone();
                if !forwarding.get() && let Some(focus) = focus.filter(|f| f.is_rendered(window)) {
                    forwarding.set(true);
                    focus.dispatch_action(action, window, cx);
                    forwarding.set(false);
                } else { cx.propagate(); }
            })
            .map(|container| {
                if sectioned {
                    container.child(tree)
                } else {
                    container.child(gpui_kit::base::ScrollBounce::new("tree-scroll-bounce", &scroll, tree))
                        .vertical_scrollbar(&scroll)
                }
            });
        let state = state.clone();
        let confirm_tree = state.clone();
        // ← on a file or a folded folder folds its parent, as in IntelliJ: select the
        // parent and let the tree's own ← fold it. An open folder the tree folds itself.
        use gpui_kit::base::actions::{SelectDown, SelectLeft, SelectRight, SelectUp, Confirm};
        div().size_full().child(tree)
            .capture_action(cx.listener(|this, _: &SelectUp, window, cx| this.prepare_file_tree_keyboard_navigation(window, cx)))
            .capture_action(cx.listener(|this, _: &SelectDown, window, cx| this.prepare_file_tree_keyboard_navigation(window, cx)))
            .capture_action(cx.listener(|this, _: &SelectRight, window, cx| this.prepare_file_tree_keyboard_navigation(window, cx)))
            .capture_action(cx.listener(move |this, _: &Confirm, window, cx| {
                this.prepare_file_tree_keyboard_navigation(window, cx);
                if let Some(entry) = confirm_tree.read(cx).selected_entry().filter(|e| !e.is_folder() && !e.is_disabled()) {
                    this.open_sidebar_file(&entry.item().id.clone(), window, cx);
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, _: &SelectLeft, window, cx| this.prepare_file_tree_keyboard_navigation(window, cx)))
            .capture_action(move |_: &SelectLeft, _, cx| {
            state.update(cx, |t, cx| {
                let Some(ix) = t.selected_index() else { return };
                let Some(entry) = t.entry(ix) else { return };
                if entry.is_folder() && entry.is_expanded() {
                    return;
                }
                let depth = entry.depth();
                if let Some(parent) = (0..ix).rev().find(|i| t.entry(*i).is_some_and(|e| e.depth() < depth)) {
                    t.set_selected_index(Some(parent), cx);
                    t.scroll_to_item(parent, ScrollStrategy::Nearest);
                }
            });
        })
    }

    /// The Resultaten tab of the bottom panel: the last usages or implementations.
    fn results_parts(&self, cx: &mut Context<Self>) -> bottom::TabParts {
        let title = tf!("No results yet — {implementations} implementations, {usages} usages",
            implementations = shortcuts::IMPLEMENTATIONS.primary_label(), usages = shortcuts::USAGES.primary_label());
        let empty = Results { title: title.into(), rows: Vec::new(), loading: false, took: None };
        let r = self.results.as_ref().unwrap_or(&empty);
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
        let info = h_flex()
            .gap_3()
            .child(div().text_sm().text_color(theme.foreground).child(r.title.clone()))
            .when(r.loading, |d| d.child("…"))
            .child(took);
        bottom::TabParts { info: Some(info.into_any_element()), actions: None, body: list.into_any_element() }
    }

    /// An empty toolbar spot that moves the window (and zooms it on double click).
    fn drag_region(&self, id: &'static str) -> Stateful<Div> {
        if !cfg!(target_os = "macos") {
            return div().id(id);
        }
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

    /// Sidebar toggle right of the traffic lights, then back / forward. `spread` (in the
    /// sidebar) pushes back / forward to its right edge, like Codex.
    fn render_nav_buttons(&self, spread: bool, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let lights = if cfg!(target_os = "macos") && !window.is_fullscreen() { TRAFFIC_LIGHTS_W } else { px(6.) };
        h_flex()
            .when(spread, |d| d.flex_1().pr_2())
            .when(!spread, |d| d.flex_none())
            .pl(lights)
            .gap_0p5()
            .child(
                Button::new("toggle-sidebar")
                    .ghost()
                    .small()
                    .icon(IconName::PanelLeft)
                    .tooltip_with_action(t("Sidebar"), &ToggleSidebar, None)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.sidebar_open = !this.sidebar_open;
                        cx.notify();
                    })),
            )
            .when(spread, |d| d.child(div().flex_1()))
            .child(
                Button::new("nav-back")
                    .ghost()
                    .small()
                    .icon(IconName::ArrowLeft)
                    .disabled(self.back.is_empty())
                    .tooltip_with_action(t("Back"), &NavigateBack, None)
                    .on_click(cx.listener(|this, _, window, cx| this.navigate_back(&NavigateBack, window, cx))),
            )
            .child(
                Button::new("nav-forward")
                    .ghost()
                    .small()
                    .icon(IconName::ArrowRight)
                    .disabled(self.forward.is_empty())
                    .tooltip_with_action(t("Forward"), &NavigateForward, None)
                    .on_click(cx.listener(|this, _, window, cx| this.navigate_forward(&NavigateForward, window, cx))),
            )
    }

    fn render_sidebar(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let nav = self.render_nav_buttons(true, window, cx);
        let contents = if self.git_sidebar { self.render_version_control(cx).into_any_element() } else {
            let toolbar = self.render_file_toolbar(cx);
            let tree = self.render_tree(cx);
            let muted = cx.theme().muted_foreground;
            v_flex().size_full().child(toolbar)
                .children(self.file_view_notice().map(|msg| div().px_3().py_2().text_sm().text_color(muted).child(msg)))
                .child(div().flex_1().min_h_0().child(tree)).into_any_element()
        };
        let theme = cx.theme();
        v_flex()
            .size_full()
            .relative()
            .overflow_hidden()
            .bg(theme.sidebar)
            .children(crate::backdrop::glass(point(px(0.), px(0.)), window, cx))
            .child(self.drag_region("sidebar-bar").h(TOOLBAR_H).flex_none().flex().items_center()
                .border_b_1().border_color(theme.border).child(nav))
            .child(div().flex_1().min_h_0().child(contents))
            .child(self.sidebar_footer(cx))
    }

    /// Main toolbar: breadcrumb (project / repo / module / file) and panel toggles.
    /// Main toolbar: the open tabs and the results toggle.
    fn render_toolbar(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let nav = (!self.sidebar_open).then(|| self.render_nav_buttons(false, window, cx));
        let tabs = self.render_tabs(cx);
        let diff_mode = self.active_diff().is_some().then(|| self.render_diff_mode_toggle(cx));
        let theme = cx.theme();
        self.drag_region("main-bar")
            .h(TOOLBAR_H)
            .flex_none()
            .flex()
            .items_center()
            .gap_2()
            .pl_2()
            .pr_2()
            .border_b_1()
            .border_color(theme.border)
            .children(nav)
            // The tab strip takes the free width itself (a second flex_1 would halve it).
            .when(tabs.is_none(), |d| d.child(div().flex_1()))
            .children(tabs)
            .children(diff_mode)
            .child(
                Button::new("toggle-bottom-panel")
                    .ghost()
                    .small()
                    .icon(IconName::PanelBottom)
                    .selected(self.bottom.open)
                    .tooltip(t("Bottom panel"))
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_bottom_panel(cx))),
            )
    }

    /// Below the code, as in IntelliJ: project / repo / module / file, each one revealing
    /// itself in the tree.
    fn render_breadcrumbs(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        self.active_tab()?;
        let crumbs = self.breadcrumb(cx);
        let theme = cx.theme();
        let (muted, hover) = (theme.muted_foreground, theme.list_hover);
        let mut bar = h_flex()
            .h(px(28.))
            .flex_none()
            .px_2()
            .gap_0p5()
            .border_t_1()
            .border_color(theme.border)
            .text_xs()
            .overflow_hidden();
        let n = crumbs.len();
        for (i, (icon, label, target)) in crumbs.into_iter().enumerate() {
            if i > 0 {
                bar = bar.child(div().text_color(muted).child("›"));
            }
            let last = i + 1 == n;
            bar = bar.child(
                h_flex()
                    .id(("crumb", i))
                    .gap_1()
                    .flex_none()
                    .px_1()
                    .py_0p5()
                    .rounded(px(4.))
                    .cursor_pointer()
                    .hover(|s| s.bg(hover))
                    .when(!last, |d| d.text_color(muted))
                    .on_click(cx.listener(move |this, _, _, cx| this.reveal_in_tree(target.clone(), cx)))
                    .child(icon)
                    .child(label),
            );
        }
        Some(bar)
    }

    /// (icon, label, tree item to reveal); the project crumb has no tree item.
    fn breadcrumb(&self, cx: &App) -> Vec<(AnyElement, SharedString, Option<SharedString>)> {
        let project = self.project.name.clone();
        let folder = |cx: &App| gpui_kit::component::Icon::new(IconName::Folder).small().text_color(cx.theme().muted_foreground).into_any_element();
        let Some(f) = self.current() else { return vec![(folder(cx), project.into(), None)] };
        let top = self.indexes.label(f.ix).cloned().unwrap_or(project.into());
        let mut out: Vec<(AnyElement, SharedString, Option<SharedString>)> = vec![(folder(cx), top, None)];
        let Some(index) = self.indexes.get(f.ix) else { return out };
        let path = crate::tree::path_id(&index.files[f.id as usize].path);
        let parts: Vec<&str> = path.split('/').collect();
        // The tree row for the first `k` path parts: collapsed chains (a/b/c, x.y.z) are one
        // row keyed by their last folder, so take the first existing row at or below it.
        let dir_id = |k: usize| {
            (k..parts.len())
                .map(|j| SharedString::from(format!("dir:{}", parts[..j].join("/"))))
                .find(|id| self.workspace_tree.icons.contains_key(id))
        };
        if parts.len() > 1 {
            out.push((icons::icon("folder", cx), parts[0].to_string().into(), dir_id(1)));
        }
        // Deepest module (a directory with a build file) below the repo folder.
        if let Some(k) = (2..parts.len())
            .rev()
            .find(|&k| self.workspace_tree.icons.get(&SharedString::from(format!("dir:{}", parts[..k].join("/")))) == Some(&"module"))
        {
            out.push((icons::icon("module", cx), parts[k - 1].to_string().into(), dir_id(k)));
        }
        let file = parts.last().copied().unwrap_or_default().to_string();
        out.push((icons::icon(icons::file_icon(index, f.id), cx), file.into(), Some(path.into())));
        out
    }

    /// Breadcrumb click: show that folder (opened) or file in the tree.
    fn reveal_in_tree(&mut self, id: Option<SharedString>, cx: &mut Context<Self>) {
        self.sidebar_open = true;
        self.settings_open = false;
        let file_id: Option<SharedString> = self
            .current()
            .filter(|f| f.ix == WORKSPACE)
            .zip(self.index())
            .map(|(f, index)| crate::tree::path_id(&index.files[f.id as usize].path).into());
        if let Some(id) = id {
            if id.starts_with("dir:") && self.file_view != file_views::FileView::Project {
                self.set_file_view(file_views::FileView::Project, cx);
            }
            if let Some(file_id) = file_id {
                self.reveal_sidebar_item(&file_id, ScrollStrategy::Center, cx);
            }
            self.reveal_sidebar_item(&id, ScrollStrategy::Top, cx);
        } else {
            self.clear_file_selection(cx);
            for state in self.sections.iter().map(|s| &s.tree).chain([&self.tree_state]) {
                state.update(cx, |t, cx| t.set_selected_index(None, cx));
            }
            self.tree_state.read(cx).scroll_handle().scroll_to_item(0, ScrollStrategy::Top);
            self.section_scroll.set_offset(Default::default());
        }
        cx.notify();
    }

    /// No file open: the main shortcuts, like IntelliJ's empty editor, plus index stats.
    fn render_empty(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let stats: SharedString = match (self.index(), &self.index_error) {
            (_, Some(e)) => e.clone(),
            (Some(i), _) => tf!(
                "{files} files · {decls} declarations · indexed in {secs} s",
                files = i.files.len(),
                decls = i.decls.len(),
                secs = format!("{:.2}", self.index_time.as_secs_f64())
            )
            .into(),
            (None, _) => t("indexing…").into(),
        };
        let mut hints = v_flex().gap_2();
        for shortcut in EMPTY_HINTS {
            hints = hints.child(
                h_flex()
                    .gap_6()
                    .child(div().w(px(160.)).text_right().text_color(muted).child(t(shortcut.name)))
                    .child(div().font_family(theme.mono_font_family.clone()).child(shortcut.primary_label())),
            );
        }
        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .gap_8()
            .text_sm()
            .child(hints)
            .child(div().text_xs().text_color(muted).child(stats))
    }

    fn render_toast(&self, cx: &App) -> Option<impl IntoElement + use<>> {
        let msg = self.toast.clone()?;
        let theme = cx.theme();
        Some(
            h_flex().absolute().bottom_4().left_0().right_0().justify_center().child(
                div()
                    .px_3()
                    .py_1p5()
                    .rounded(theme.radius_lg)
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.popover)
                    .text_color(theme.popover_foreground)
                    .text_sm()
                    .shadow_md()
                    .child(msg),
            ),
        )
    }
}

fn decl_row(index: &Index, ix: IndexId, id: DeclId) -> ResultRow {
    let d = index.decl(id);
    let path = index.files[d.file as usize].path.to_string_lossy();
    let container = d.container.map(|c| format!("{} · ", index.decl(c).name)).unwrap_or_default();
    ResultRow {
        loc: Loc { file: FileRef { ix, id: d.file }, line: d.line, col: d.col },
        badge: Badge::Icon(icons::decl_icon(d.kind, index.files[d.file as usize].lang)),
        title: d.name.to_string().into(),
        detail: format!("{container}{}:{}", palette::short_path(&path), d.line + 1).into(),
    }
}

pub(super) fn register_csharp_highlighter() {
    use gpui_kit::component::highlighter::{GrammarConfig, LanguageRegistry};
    // GPUI's built-in C# configuration leaves the highlight query empty.
    let config = GrammarConfig::new(
        "csharp", tree_sitter_c_sharp::LANGUAGE.into(), vec![], tree_sitter_c_sharp::HIGHLIGHTS_QUERY, "", "",
    );
    LanguageRegistry::singleton().register("csharp", &config);
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn csharp_keywords_get_a_highlight_in_the_editor() {
    use gpui_kit::component::highlighter::{HighlightTheme, SyntaxHighlighter};
    register_csharp_highlighter();
    let mut highlighter = SyntaxHighlighter::new(highlighter_for(Path::new("Player.CS")));
    let source = "public class Player {}";
    assert!(highlighter.update(None, &source.into(), None));
    let theme = HighlightTheme::default_dark();
    assert!(highlighter.styles(&(7..12), theme.as_ref()).iter().any(|(_, style)| style.color.is_some()));
}

/// GPUI Kit highlighter name for a path (there is no Vue grammar: HTML is close enough).
fn highlighter_for(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()).unwrap_or_default() {
        "kt" | "kts" => "kotlin",
        "java" => "java",
        ext if ext.eq_ignore_ascii_case("cs") => "csharp",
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

        let toolbar = self.render_toolbar(window, cx);

        let crumbs = self.render_breadcrumbs(cx);
        let toast = self.render_toast(cx);
        let bottom = self.render_bottom_panel(cx);
        let note = self.render_note_popover(cx);
        let selection_button = self.render_selection_button(window, cx);
        let body = match self.active_tab() {
            _ if self.active_diff().is_some() => self.render_diff_body(cx),
            Some(tab) => {
                let theme = cx.theme();
                let editor = Editor::new(&tab.editor)
                    .context_menu(annotations::editor_context_menu(tab.editor.clone(), tab.blame.visible()))
                    .readonly(true)
                    .bordered(false)
                    .p_0()
                    .h(relative(1.))
                    .font_family(theme.mono_font_family.clone())
                    .text_size(theme.mono_font_size)
                    .into_any_element();
                div().relative().size_full().child(editor)
                    .children(tab.blame.render(&tab.editor, window, cx))
                    .into_any_element()
            }
            None => self.render_empty(cx).into_any_element(),
        };
        let editor = v_flex()
            .size_full()
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .capture_any_mouse_down(cx.listener(Self::on_editor_mouse_down))
                    .capture_any_mouse_up(cx.listener(Self::on_editor_mouse_up))
                    .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_editor_mouse_up))
                    .on_mouse_up_out(MouseButton::Right, cx.listener(Self::on_editor_mouse_up))
                    .child(body)
                    .children(toast)
                    .children(selection_button)
                    .children(note),
            )
            .children(crumbs);
        let stage = match bottom {
            Some(bottom) => v_resizable("kit-bottom")
                .with_state(&self.bottom_split)
                .child(editor.into_any_element())
                .child(resizable_panel().size(px(280.)).size_range(px(120.)..px(900.)).child(bottom))
                .into_any_element(),
            None => editor.into_any_element(),
        };
        let code = v_flex().size_full().child(toolbar).child(div().flex_1().min_h_0().child(stage));

        let content = if self.settings_open { self.render_settings(window, cx).into_any_element() } else { code.into_any_element() };
        let main = if self.sidebar_open {
            let sidebar = if self.settings_open { self.render_settings_nav(window, cx).into_any_element() } else { self.render_sidebar(window, cx).into_any_element() };
            h_resizable("kit-main")
                .with_state(&self.sidebar_split)
                .child(resizable_panel().size(px(300.)).size_range(px(180.)..px(600.)).child(sidebar))
                .child(content)
                .into_any_element()
        } else {
            content
        };

        let theme = cx.theme();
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
            .on_action(cx.listener(Self::toggle_review))
            .on_action(cx.listener(Self::jump_to_source))
            .on_action(cx.listener(Self::annotate))
            .on_action(cx.listener(Self::toggle_blame))
            .on_action(cx.listener(Self::toggle_sidebar))
            .on_action(cx.listener(Self::expand_selected))
            .on_action(cx.listener(Self::collapse_all))
            .on_action(cx.listener(Self::open_settings))
            // Mouse back / forward buttons (and the swipe some mice send instead), caught
            // before the editor sees the click.
            .capture_any_mouse_down(cx.listener(|this, e: &MouseDownEvent, window, cx| match e.button {
                MouseButton::Navigate(NavigationDirection::Back) => {
                    cx.stop_propagation();
                    this.navigate_back(&NavigateBack, window, cx);
                }
                MouseButton::Navigate(NavigationDirection::Forward) => {
                    cx.stop_propagation();
                    this.navigate_forward(&NavigateForward, window, cx);
                }
                _ => {}
            }))
            .on_action(cx.listener(Self::close_tab))
            .on_action(cx.listener(Self::next_tab))
            .on_action(cx.listener(Self::prev_tab))
            .relative()
            .children(crate::backdrop::scene(cx))
            .child(div().relative().flex_1().min_h_0().child(main))
    }
}
