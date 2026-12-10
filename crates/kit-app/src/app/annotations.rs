//! Review notes in the editor: a marker in the gutter (the gutter only widens while the file
//! has notes), a popover to read, write and delete them, and the review panel listing them all.

use super::*;
use crate::review::{Annotation, Span};
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::Icon;
use gpui_kit::component::input::{
    GutterColumn, InputHit, InputHitArea, LineDecoration, LineDecorationCollection, LineDecorationProvider, RangeDecoration,
    RangeDecorationCollection, RangeDecorationStyle, Textarea, TextareaState,
};
use gpui_kit::component::input::default_context_menu;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::native_menu::NativeMenu;
use gpui_kit::base::{ElementExt as _, Popover};
use std::collections::{BTreeSet, HashSet};
use std::time::{Duration, Instant};
use std::ops::Range;
use std::path::PathBuf;

/// One file's notes in its editor's gutter: a marker on each note's first line, and a band
/// over the lines of whole-line notes (a character note gets its own text highlight).
struct NoteMarks(Vec<Span>);

impl LineDecorationProvider for NoteMarks {
    fn line_decorations(&self, rows: Range<usize>, cx: &App) -> Vec<LineDecoration> {
        let color = cx.theme().warning;
        rows.filter_map(|row| {
            let row32 = row as u32;
            let marker = self.0.iter().any(|s| s.start == row32);
            let band = self.0.iter().any(|s| s.cols.is_none() && s.covers(row32));
            let mut mark = LineDecoration::new(row);
            if band {
                mark = mark.with_background(color.opacity(0.16));
            }
            if marker {
                mark = mark.with_gutter_icon(Lucide::MessageSquareText.path(), color);
            }
            (marker || band).then_some(mark)
        })
        .collect()
    }

    fn has_gutter_icons(&self) -> bool {
        true
    }
}

fn selection_span(st: &EditorState) -> Span {
    Span::from_selection(&st.text().to_string(), st.selected_range())
}

/// A file's note decorations: gutter markers and line bands, and character highlights.
pub(super) struct NoteDecorations {
    marks: LineDecorationCollection,
    highlights: RangeDecorationCollection,
    _selection: Subscription,
}

/// The floating "Comment" button by a selection.
#[derive(Default)]
pub(super) struct SelectionButton {
    /// The selection and scroll it was last placed for: re-render only when one of them moves.
    seen: Option<(Range<usize>, gpui::Point<Pixels>)>,
    /// A mouse drag is still making the selection: the button waits until it ends.
    dragging: bool,
}

/// The editor's right-click menu: add a note on the selection, then the usual items.
pub(super) fn editor_context_menu(editor: Entity<EditorState>, blame_visible: bool) -> impl Fn(NativeMenu, &mut Window, &mut App) -> NativeMenu + 'static {
    move |menu, _, cx| {
        let st = editor.read(cx);
        build_editor_menu(menu, st, blame_visible, super::blame::is_blame_gutter(st.context_menu_hit()))
    }
}

fn build_editor_menu(menu: NativeMenu, st: &EditorState, blame_visible: bool, gutter: bool) -> NativeMenu {
    let menu = if gutter {
        menu.menu_with_check(t("Git blame"), blame_visible, Box::new(ToggleBlame)).separator()
    } else { menu };
    let span = selection_span(st);
    let label = match span.cols {
        Some(_) => t("Comment on selection…").to_string(),
        None if span.end > span.start => tf!("Comment on lines {lines}…", lines = span.label()),
        None => tf!("Comment on line {line}…", line = span.label()),
    };
    default_context_menu(menu.menu(label, Box::new(Annotate)).separator(), st.context_menu_capabilities())
}

pub(super) struct NotePopover {
    file: FileRef,
    /// What a new note covers; the popover lists the notes on `span.start`.
    span: Span,
    /// Bumped on every open, so the click that opens another popover does not count as a
    /// click outside the new one.
    seq: u64,
    draft: Option<Draft>,
    /// Re-render when the editor scrolls, so the popover stays on its line.
    _follow: Subscription,
}

struct Draft {
    /// `None` for a new note.
    id: Option<u64>,
    input: Entity<TextareaState>,
    _events: Subscription,
}

impl KitApp {
    pub(super) fn new_note_decorations(editor: &Entity<EditorState>, window: &mut Window, cx: &mut Context<Self>) -> NoteDecorations {
        let selection = cx.observe_in(editor, window, |this: &mut Self, editor, window, cx| {
            let st = editor.read(cx);
            let seen = Some((st.selected_range(), st.scroll_offset()));
            if this.selection_button.seen != seen {
                this.selection_button.seen = seen;
                // The caret is laid out after we render: place the button a frame later.
                cx.on_next_frame(window, |_, _, cx| cx.notify());
            }
        });
        let (marks, highlights) = editor.update(cx, |st, cx| {
            (st.create_line_decorations_collection(Rc::new(NoteMarks(Vec::new())), cx), st.create_range_decorations_collection(Vec::new(), cx))
        });
        let notes = NoteDecorations { marks, highlights, _selection: selection };
        // An empty marker column would still widen the gutter.
        notes.marks.clear(cx);
        notes
    }

    /// Show every open file's notes in its gutter; a file without notes gets its narrow
    /// gutter back.
    pub(super) fn sync_note_marks(&self, cx: &mut App) {
        let color = cx.theme().warning.opacity(0.28);
        for tab in self.tabs.iter().filter_map(OpenTab::code) {
            let Some(key) = self.note_key(tab.file) else { continue };
            let spans: Vec<Span> = self.review.in_file(&key).map(|n| n.span).collect();
            let src = tab.editor.read(cx).text().to_string();
            let highlights = spans
                .iter()
                .filter_map(|s| s.byte_range(&src))
                .map(|r| RangeDecoration::new(r).with_style(RangeDecorationStyle::Fill).with_color(color))
                .collect();
            tab.notes.highlights.set(highlights, cx);
            if spans.is_empty() {
                tab.notes.marks.clear(cx);
            } else {
                tab.notes.marks.set_provider(Rc::new(NoteMarks(spans)), cx);
            }
        }
    }

    fn notes_on(&self, file: FileRef, line: u32) -> Vec<&Annotation> {
        let Some(key) = self.note_key(file) else { return Vec::new() };
        self.review.in_file(&key).filter(|n| n.span.covers(line)).collect()
    }

    /// How the review names `file`.
    fn note_key(&self, file: FileRef) -> Option<PathBuf> {
        Some(self.note_path(&self.file_path(file)?))
    }

    /// ⌘⇧A: a new note on the selection, or on the cursor's line.
    pub(super) fn annotate(&mut self, _: &Annotate, window: &mut Window, cx: &mut Context<Self>) {
        if self.active_diff().is_some() {
            self.annotate_diff(window, cx);
            return;
        }
        if let Some(draft) = self.note_popover.as_ref().and_then(|p| p.draft.as_ref()) {
            draft.input.read(cx).focus_handle(cx).focus(window, cx);
            return;
        }
        let Some(tab) = self.active_tab() else {
            self.flash(t("open a file first"), cx);
            return;
        };
        let span = selection_span(tab.editor.read(cx));
        let file = tab.file;
        self.open_notes(file, span, window, cx);
        self.edit_note(None, window, cx);
    }

    fn open_notes(&mut self, file: FileRef, span: Span, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.iter().filter_map(OpenTab::code).find(|t| t.file == file) else { return };
        let follow = cx.observe_in(&tab.editor, window, |this: &mut Self, _, window, cx| {
            if this.note_popover.is_some() {
                // The editor lays its rows out after we render: place the popover a frame later.
                cx.on_next_frame(window, |_, _, cx| cx.notify());
            }
        });
        self.note_seq += 1;
        self.note_popover = Some(NotePopover { file, span, seq: self.note_seq, draft: None, _follow: follow });
        cx.on_next_frame(window, |_, _, cx| cx.notify());
        cx.notify();
    }

    fn edit_note(&mut self, id: Option<u64>, window: &mut Window, cx: &mut Context<Self>) {
        if self.note_popover.is_none() {
            return;
        }
        let body = id.and_then(|id| self.review.get(id)).map(|n| n.body.clone()).unwrap_or_default();
        let (input, events) = Self::note_input(body, Self::save_note, window, cx);
        if let Some(p) = self.note_popover.as_mut() {
            p.draft = Some(Draft { id, input, _events: events });
        }
        cx.notify();
    }

    /// A focused text field for a note's body; ⌘↵ calls `save`.
    pub(super) fn note_input(
        body: String,
        save: fn(&mut Self, &mut Window, &mut Context<Self>),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Entity<TextareaState>, Subscription) {
        let input = cx.new(|cx| TextareaState::new(window, cx).auto_grow(3, 14).placeholder(t("Comment for the agent…")).default_value(body));
        let events = cx.subscribe_in(&input, window, move |this: &mut Self, _, event: &InputEvent, window, cx| {
            if let InputEvent::PressEnter { secondary: true, .. } = event {
                save(this, window, cx);
            }
        });
        let focus = input.read(cx).focus_handle(cx);
        window.defer(cx, move |window, cx| focus.focus(window, cx));
        (input, events)
    }

    fn save_note(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = &self.note_popover else { return };
        let Some(draft) = &p.draft else { return };
        let body = draft.input.read(cx).value().to_string();
        let (file, span, id) = (p.file, p.span, draft.id);
        if !body.trim().is_empty() {
            match id {
                Some(id) => self.review.edit(id, &body),
                None => {
                    let (Some(key), Some(tab)) = (self.note_key(file), self.tabs.iter().filter_map(OpenTab::code).find(|t| t.file == file)) else { return };
                    let source = tab.editor.read(cx).text().to_string();
                    self.review.add(&key, span, &source, &body);
                }
            }
            self.sync_note_marks(cx);
        }
        self.close_note_popover(window, cx);
    }

    pub(super) fn delete_note(&mut self, id: u64, cx: &mut Context<Self>) {
        self.review.remove(&[id]);
        self.sync_note_marks(cx);
        if let Some(p) = &self.note_popover
            && p.draft.is_none()
            && self.notes_on(p.file, p.span.start).is_empty()
        {
            self.note_popover = None;
        }
        cx.notify();
    }

    pub(super) fn close_note_popover(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.note_popover = None;
        if let Some(tab) = self.active_tab() {
            tab.editor.focus_handle(cx).focus(window, cx);
        }
        cx.notify();
    }

    /// Gutter clicks handled before the editor: notes on the left, and the whole
    /// gutter context menu on the right (including its otherwise inert padding).
    pub(super) fn on_editor_mouse_down(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if e.button == MouseButton::Right {
            self.pending_gutter_menu = None;
            if self.note_popover.as_ref().is_some_and(|p| p.draft.is_some()) { return; }
            let Some(tab) = self.active_tab() else { return };
            let hit = tab.editor.read(cx).hit_test(e.position);
            if !super::blame::is_blame_gutter(hit) { return; }
            // The native input only receives clicks in its own hitbox, not all
            // of the gutter's padding. Handle the bar consistently here, without
            // also opening a second context menu from the editor.
            cx.stop_propagation();
            tab.editor.update(cx, |st, cx| {
                if let Some(row) = hit.and_then(|h| h.row) {
                    let offset = st.text().line_start_offset(row);
                    if !st.selected_range().contains(&offset) {
                        st.set_cursor_position(lsp_types::Position::new(row as u32, 0), window, cx);
                    }
                }
                st.focus(window, cx);
            });
            self.pending_gutter_menu = Some((tab.editor.downgrade(), e.position));
            return;
        }
        if e.button == MouseButton::Left {
            self.selection_button.dragging = true;
        }
        if e.button != MouseButton::Left || self.note_popover.as_ref().is_some_and(|p| p.draft.is_some()) {
            return;
        }
        let Some(tab) = self.active_tab() else { return };
        let Some(InputHit { area: InputHitArea::Gutter { column: Some(GutterColumn::Icons), .. }, row: Some(row), .. }) = tab.editor.read(cx).hit_test(e.position) else {
            return;
        };
        let (file, row) = (tab.file, row as u32);
        if self.notes_on(file, row).is_empty() {
            return;
        }
        cx.stop_propagation();
        self.open_notes(file, Span::lines(row, row), window, cx);
    }

    pub(super) fn on_editor_mouse_up(&mut self, e: &MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        if e.button == MouseButton::Right {
            if let Some((editor, position)) = self.pending_gutter_menu.take() {
                if let Some(tab) = self.active_tab().filter(|tab| tab.editor.downgrade() == editor)
                    && super::blame::is_blame_gutter(tab.editor.read(cx).hit_test(e.position)) {
                    cx.stop_propagation();
                    let menu = build_editor_menu(NativeMenu::new(), tab.editor.read(cx), tab.blame.visible(), true);
                    menu.show(position, window, cx);
                }
            }
            return;
        }
        if std::mem::take(&mut self.selection_button.dragging) {
            cx.on_next_frame(window, |_, _, cx| cx.notify());
            cx.notify();
        }
    }

    /// A button under the caret while the editor has a selection: one click to write a note on it.
    pub(super) fn render_selection_button(&self, window: &Window, cx: &mut Context<Self>) -> Option<Deferred> {
        if self.active_diff().is_some() {
            return self.render_diff_selection_button(cx);
        }
        if self.note_popover.is_some() || self.selection_button.dragging {
            return None;
        }
        let tab = self.active_tab()?;
        if !tab.editor.focus_handle(cx).contains_focused(window, cx) {
            return None;
        }
        let st = tab.editor.read(cx);
        if st.selected_range().is_empty() {
            return None;
        }
        let caret = st.prepaint_caret_geometry()?;
        let at = caret.cursor_bounds();
        if !caret.input_bounds().contains(&at.center()) {
            return None;
        }
        Some(self.note_button(point(at.left(), at.bottom() + px(4.)), cx))
    }

    /// "Opmerking ⌘⇧A" at `pos`: one click to write a note on the selection.
    pub(super) fn note_button(&self, pos: gpui::Point<Pixels>, cx: &mut Context<Self>) -> Deferred {
        let theme = cx.theme();
        let button = h_flex()
            .id("note-from-selection")
            .occlude()
            .gap_1p5()
            .px_2()
            .py_1()
            .rounded(theme.radius)
            .border_1()
            .border_color(theme.border)
            .bg(theme.popover)
            .text_color(theme.popover_foreground)
            .text_xs()
            .shadow_md()
            .cursor_pointer()
            .hover(|d| d.bg(theme.accent))
            .child(Icon::new(Lucide::MessageSquarePlus).size(px(14.)).text_color(theme.warning))
            .child(t("Comment"))
            .child(div().text_color(theme.muted_foreground).child(shortcuts::ANNOTATE.primary_label()))
            .on_click(cx.listener(|this, _, window, cx| this.annotate(&Annotate, window, cx)))
            // Pressing it must not clear the diff's text selection it acts on.
            .keep_text_selection("note-from-selection-keep");
        deferred(anchored().position(pos).snap_to_window_with_margin(px(8.)).child(button)).with_priority(1)
    }

    /// From the review panel: go to a note's line, and open the notes there if it is still open.
    /// In the version-control view, or for a file outside the index, its diff tab when one
    /// is open.
    fn show_note(&mut self, path: PathBuf, start: u32, old: bool, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        let key = crate::tree::path_id(&path);
        let file = self.workspace_tree.files.get(&SharedString::from(key.clone())).copied().map(FileRef::workspace);
        if (self.active_diff().is_some() || file.is_none() || old) && self.show_note_in_diff(&path, start, old, window, cx) {
            return;
        }
        let Some(file) = file else {
            self.flash(tf!("{key} is not in the index (anymore)", key = key), cx);
            return;
        };
        self.jump(Loc { file, line: start, col: 0 }, window, cx);
        if open {
            self.open_notes(file, Span::lines(start, start), window, cx);
        }
    }

    pub(super) fn render_note_popover(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let p = self.note_popover.as_ref()?;
        let tab = self.active_tab().filter(|t| t.file == p.file)?;
        let line = tab.editor.read(cx).row_bounds(p.span.end as usize)?;
        let name = self.file_path(p.file)?.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let theme = cx.theme();
        let (muted, warning) = (theme.muted_foreground, theme.warning);
        let seq = p.seq;
        let mut card = v_flex()
            .id("note-popover")
            .occlude()
            .w(px(460.))
            .p_3()
            .gap_2()
            .rounded(theme.radius_lg)
            .border_1()
            .border_color(theme.border)
            .bg(theme.popover)
            .text_color(theme.popover_foreground)
            .text_sm()
            .shadow_lg();
        if let Some(draft) = &p.draft {
            card = card
                .child(div().text_xs().text_color(muted).child(format!("{name}:{}", p.span.label())))
                .child(Textarea::new(&draft.input))
                .child(
                    h_flex()
                        .gap_2()
                        .child(div().flex_1().text_xs().text_color(muted).child(tf!("{save} saves, esc cancels", save = if cfg!(target_os = "macos") { "⌘↵" } else { "Ctrl+Enter" })))
                        .child(Button::new("note-cancel").ghost().small().label(t("Cancel")).on_click(cx.listener(|this, _, window, cx| this.close_note_popover(window, cx))))
                        .child(Button::new("note-save").primary().small().label(t("Save")).on_click(cx.listener(|this, _, window, cx| this.save_note(window, cx)))),
                );
        } else {
            let notes = self.notes_on(p.file, p.span.start);
            let first = notes.first().map(|n| n.span);
            for (ix, n) in notes.into_iter().enumerate() {
                let id = n.id;
                card = card.child(
                    v_flex()
                        .gap_1()
                        .when(ix > 0, |d| d.pt_2().border_t_1().border_color(theme.border))
                        .child(
                            h_flex()
                                .gap_1()
                                .child(Icon::new(Lucide::MessageSquareText).size(px(14.)).text_color(warning))
                                .child(div().flex_1().text_xs().text_color(muted).child(format!("{name}:{}", n.span.label())))
                                .child(
                                    Button::new(("note-edit", ix))
                                        .ghost()
                                        .xsmall()
                                        .icon(Icon::new(Lucide::Pencil))
                                        .tooltip(t("Edit"))
                                        .on_click(cx.listener(move |this, _, window, cx| this.edit_note(Some(id), window, cx))),
                                )
                                .child(
                                    Button::new(("note-delete", ix))
                                        .ghost()
                                        .xsmall()
                                        .icon(Icon::new(Lucide::Trash))
                                        .tooltip(t("Delete"))
                                        .on_click(cx.listener(move |this, _, _, cx| this.delete_note(id, cx))),
                                ),
                        )
                        .child(div().whitespace_normal().child(n.body.clone())),
                );
            }
            card = card
                .child(
                    h_flex().justify_end().child(
                        Button::new("note-add")
                            .ghost()
                            .small()
                            .icon(Icon::new(Lucide::MessageSquarePlus))
                            .label(t("Another comment"))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if let (Some(p), Some(span)) = (this.note_popover.as_mut(), first) {
                                    p.span = span;
                                }
                                this.edit_note(None, window, cx);
                            })),
                    ),
                )
                .on_mouse_down_out(cx.listener(move |this, _, _, cx| {
                    if this.note_popover.as_ref().is_some_and(|p| p.seq == seq && p.draft.is_none()) {
                        this.note_popover = None;
                        cx.notify();
                    }
                }));
        }
        // Under the (last) line, a little in from the gutter.
        let at = point(line.left() + px(48.), line.bottom() + px(2.));
        Some(deferred(anchored().position(at).snap_to_window_with_margin(px(8.)).child(card)).with_priority(1))
    }

    /// Back in the window with the panel open: threads may have started or settled meanwhile.
    pub(super) fn on_window_active(&mut self, cx: &mut Context<Self>) {
        if self.bottom.showing(super::bottom::BottomTab::Review) {
            self.refresh_threads(THREADS_FRESH, cx);
        }
    }

    /// Esc closes the thread picker before the panel.
    pub(super) fn close_review_picker(&mut self, cx: &mut Context<Self>) -> bool {
        let open = std::mem::take(&mut self.review_panel.picker_open);
        if open {
            cx.notify();
        }
        open
    }

    fn copy_review(&mut self, cx: &mut Context<Self>) {
        let notes = self.review.chosen(&self.review_panel.selected);
        let md = crate::review::markdown(&self.project.root, &notes);
        let n = notes.len();
        cx.write_to_clipboard(ClipboardItem::new_string(md));
        self.flash(tf!("{notes} copied as Markdown", notes = notes_label(n)), cx);
    }

    fn delete_review(&mut self, cx: &mut Context<Self>) {
        if self.bottom.showing(super::bottom::BottomTab::History) {
            self.review.clear_sent();
        } else {
            let ids: Vec<u64> = self.review.chosen(&self.review_panel.selected).iter().map(|n| n.id).collect();
            self.review.remove(&ids);
            self.review_panel.selected.clear();
            self.sync_note_marks(cx);
            self.drop_stale_note_popover();
        }
        cx.notify();
    }

    /// A popover that only shows notes (no draft) goes when they do.
    fn drop_stale_note_popover(&mut self) {
        if self.note_popover.as_ref().is_some_and(|p| p.draft.is_none()) {
            self.note_popover = None;
        }
    }

    fn toggle_selected(&mut self, id: u64, on: bool, cx: &mut Context<Self>) {
        if on {
            self.review_panel.selected.insert(id);
        } else {
            self.review_panel.selected.remove(&id);
        }
        cx.notify();
    }

    /// Show the threads known so far at once, and look again unless they are only seconds old.
    fn open_agent_picker(&mut self, cx: &mut Context<Self>) {
        self.review_panel.picker_open = true;
        self.refresh_threads(Duration::from_secs(5), cx);
        cx.notify();
    }

    /// Ask T3 for its open threads in the background, unless a list younger than `max_age`
    /// is there or a look is under way. The old list stays up meanwhile.
    pub(super) fn refresh_threads(&mut self, max_age: Duration, cx: &mut Context<Self>) {
        let known = &self.review_panel.threads;
        if known.fetching || known.fetched.is_some_and(|at| at.elapsed() < max_age) {
            return;
        }
        let dirs: Vec<PathBuf> = self.agent_dirs().into_iter().filter(|d| !known.outside.contains(d)).collect();
        self.review_panel.threads.fetching = true;
        self.review_panel.threads._task = Some(cx.spawn(async move |this, cx| {
            let scan = cx.background_spawn(async move { crate::t3::scan(&dirs) }).await;
            _ = this.update(cx, |this, cx| {
                let known = &mut this.review_panel.threads;
                known.fetching = false;
                known.fetched = Some(Instant::now());
                known.outside.extend(scan.outside);
                match scan.error {
                    // A failed look keeps the threads from the last one that worked.
                    Some(e) if known.list.is_some() => eprintln!("Refreshing T3 threads failed: {e}"),
                    Some(e) => known.error = Some(e),
                    None => {
                        known.list = Some(scan.threads);
                        known.error = None;
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// Where to look for T3 projects (the CLI lists threads one project at a time): this
    /// project and the top folder of each note, every repo of every workspace, and every
    /// folder in the project folders.
    fn agent_dirs(&self) -> Vec<PathBuf> {
        let root = &self.project.root;
        let notes = self.review.notes().iter().filter_map(|n| n.path.components().next().map(|c| root.join(c)));
        let repos = self.settings.workspaces.iter().flat_map(|w| w.repos.iter().cloned());
        let folders = self.settings.project_folders.iter().filter_map(|f| std::fs::read_dir(f).ok()).flatten().flatten().filter(|e| !e.file_name().to_string_lossy().starts_with('.')).map(|e| e.path());
        let mut dirs: Vec<PathBuf> = Vec::new();
        for dir in std::iter::once(root.clone()).chain(notes).chain(repos).chain(folders) {
            if dir.is_dir() && !dirs.contains(&dir) {
                dirs.push(dir);
            }
        }
        dirs
    }

    /// Send the chosen notes to `thread` as one message; once T3 has them they move to the
    /// history.
    fn send_review(&mut self, thread: crate::t3::Thread, cx: &mut Context<Self>) {
        self.review_panel.picker_open = false;
        let notes = self.review.chosen(&self.review_panel.selected);
        if self.review_panel.sending || notes.is_empty() {
            cx.notify();
            return;
        }
        let ids: Vec<u64> = notes.iter().map(|n| n.id).collect();
        let md = crate::review::markdown(&self.project.root, &notes);
        self.review_panel.sending = true;
        self.flash(tf!("Sending {notes} to ‘{thread}’…", notes = notes_label(ids.len()), thread = thread.title), cx);
        self.review_panel._send = Some(cx.spawn(async move |this, cx| {
            let id = thread.id.clone();
            let sent = cx.background_spawn(async move { crate::t3::send(&id, &md) }).await;
            _ = this.update(cx, |this, cx| {
                this.review_panel.sending = false;
                match sent {
                    Ok(()) => {
                        let label = tf!("Sent {notes} to ‘{thread}’", notes = notes_label(ids.len()), thread = thread.title);
                        let to = crate::review::Recipient { id: thread.id, title: thread.title, link: thread.link };
                        this.review.mark_sent(&ids, to, crate::review::unix_now());
                        this.review_panel.selected.retain(|id| !ids.contains(id));
                        this.sync_note_marks(cx);
                        this.drop_stale_note_popover();
                        this.flash(label, cx);
                    }
                    Err(e) => this.flash(tf!("sending failed: {e}", e = e), cx),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// The Review tab, the open notes to tick and send, or with `history` the History tab,
    /// what was sent.
    pub(super) fn review_parts(&self, history: bool, cx: &mut Context<Self>) -> super::bottom::TabParts {
        let panel = &self.review_panel;
        let notes = self.review.chosen(&BTreeSet::new());
        let ticked = notes.iter().filter(|n| panel.selected.contains(&n.id)).count();
        let count = match (history, ticked) {
            (true, _) => match self.review.sent().len() {
                0 => String::new(),
                1 => t("Sent once").to_string(),
                n => tf!("Sent {n} times", n = n),
            },
            (false, 0) if notes.is_empty() => String::new(),
            (false, 0) => notes_label(notes.len()),
            (false, t) => tf!("{t} of {total} selected", t = t, total = notes.len()),
        };
        let list = if history { self.render_review_history(cx) } else { self.render_review_notes(&notes, cx) };
        let scope = if ticked > 0 { t("selection") } else { t("all") };
        let nothing = if history { self.review.sent().is_empty() } else { notes.is_empty() };
        let picker = (!history).then(|| self.render_agent_picker(nothing, scope, cx));
        let mut actions = h_flex().gap_1();
        if !history {
            actions = actions.child(
                Button::new("review-copy")
                    .ghost()
                    .xsmall()
                    .icon(IconName::Copy)
                    .tooltip(tf!("Copy {scope} as Markdown", scope = scope))
                    .disabled(nothing)
                    .on_click(cx.listener(|this, _, _, cx| this.copy_review(cx))),
            );
        }
        actions = actions.child(
            Button::new("review-delete-all")
                .ghost()
                .xsmall()
                .icon(Icon::new(Lucide::Trash))
                .tooltip(if history { t("Clear the history").to_string() } else { tf!("Clear {scope}", scope = scope) })
                .disabled(nothing)
                .on_click(cx.listener(|this, _, _, cx| this.delete_review(cx))),
        );
        actions = actions.children(picker);
        super::bottom::TabParts { info: Some(count.into_any_element()), actions: Some(actions.into_any_element()), body: list.into_any_element() }
    }

    /// The robot button and the T3 threads it offers.
    fn render_agent_picker(&self, nothing: bool, scope: &str, cx: &mut Context<Self>) -> AnyElement {
        let button = Button::new("review-send")
            .ghost()
            .xsmall()
            .icon(Icon::new(Lucide::Bot))
            .tooltip(tf!("Send {scope} to an agent in T3", scope = scope))
            .disabled(nothing || self.review_panel.sending);
        if nothing || self.review_panel.sending {
            return button.into_any_element();
        }
        let this = cx.entity().downgrade();
        let known = &self.review_panel.threads;
        let (threads, error, fetching) = (known.list.clone(), known.error.clone(), known.fetching);
        let picker_open = self.review_panel.picker_open;
        let n = self.review.chosen(&self.review_panel.selected).len();
        Popover::new("review-send-picker")
            .anchor(Anchor::BottomRight)
            .offset(px(4.))
            .open(picker_open)
            .on_open_change({
                let this = this.clone();
                move |open, _, cx| {
                    _ = this.update(cx, |this, cx| {
                        if *open {
                            this.open_agent_picker(cx);
                        } else {
                            this.close_review_picker(cx);
                        }
                    });
                }
            })
            .trigger(button)
            .content(move |_, _, cx| {
                let theme = cx.theme();
                let (muted, border) = (theme.muted_foreground, theme.border);
                let mut card = v_flex()
                    .id("review-send-threads")
                    .w(px(400.))
                    .max_h(px(360.))
                    .overflow_y_scroll()
                    .p_1()
                    .rounded(theme.radius_lg)
                    .border_1()
                    .border_color(border)
                    .bg(theme.popover)
                    .text_color(theme.popover_foreground)
                    .shadow_lg()
                    .child(
                        h_flex()
                            .px_2()
                            .py_1()
                            .text_xs()
                            .text_color(muted)
                            .child(div().flex_1().child(tf!("Send {notes} to…", notes = notes_label(n))))
                            .when(fetching && threads.is_some(), |d| d.child(t("updating…"))),
                    );
                let now = crate::review::unix_now();
                let hover = theme.list_hover;
                match (threads, error) {
                    (None, Some(e)) => card = card.child(div().px_2().py_1().text_sm().whitespace_normal().child(e)),
                    (None, None) => card = card.child(div().px_2().py_1().text_sm().text_color(muted).child(t("Fetching threads…"))),
                    (Some(threads), _) if threads.is_empty() => {
                        card = card.child(div().px_2().py_1().text_sm().text_color(muted).child(t("No open threads in T3 for your projects.")))
                    }
                    (Some(threads), _) => {
                        for t in threads {
                            let running = t.status == "running";
                            let meta = format!("{} · {}", t.project, crate::review::ago(t.updated, now));
                            let this = this.clone();
                            card = card.child(
                                h_flex()
                                    // Keyed by thread: a refresh that reorders the list mid-click
                                    // cannot turn the click into one on another thread.
                                    .id(ElementId::Name(format!("review-thread-{}", t.id).into()))
                                    .gap_2()
                                    .px_2()
                                    .py_1()
                                    .rounded(theme.radius)
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(hover))
                                    .child(div().size(px(7.)).flex_none().rounded_full().bg(if running { rgb(0x3FB68B).into() } else { muted.opacity(0.5) }))
                                    .child(div().flex_1().min_w_0().truncate().text_sm().child(t.title.clone()))
                                    .child(div().flex_none().text_xs().text_color(muted).child(meta))
                                    .on_click(move |_, _, cx| {
                                        let t = t.clone();
                                        _ = this.update(cx, |this, cx| this.send_review(t, cx));
                                    }),
                            );
                        }
                    }
                }
                card
            })
            .into_any_element()
    }

    fn render_review_notes(&self, notes: &[&Annotation], cx: &mut Context<Self>) -> Stateful<Div> {
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let mut list = v_flex().id("review-list").flex_1().overflow_y_scroll().px_1().pb_1();
        if notes.is_empty() {
            list = list.items_center().justify_center().child(empty_state(
                tf!("No comments yet. Select code and click Comment, or press {key}.", key = shortcuts::ANNOTATE.primary_label()), muted));
        }
        let this = cx.entity().downgrade();
        for (ix, n) in notes.iter().enumerate() {
            let (id, path, start, old) = (n.id, n.path.clone(), n.span.start, n.old);
            let summary = n.body.lines().next().unwrap_or_default().to_string();
            let this = this.clone();
            list = list.child(
                h_flex()
                    .id(("review-note", ix))
                    .group("review-note")
                    .gap_2()
                    .px_2()
                    .py(px(3.))
                    .rounded(theme.radius)
                    .cursor_pointer()
                    .hover(|s| s.bg(theme.list_hover))
                    .on_click(cx.listener(move |this, _, window, cx| this.show_note(path.clone(), start, old, true, window, cx)))
                    .child(
                        // Ticking a note must not also jump to it.
                        div().on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).child(
                            Checkbox::new(("review-tick", ix)).checked(self.review_panel.selected.contains(&id)).on_click(move |on, _, cx| {
                                _ = this.update(cx, |this, cx| this.toggle_selected(id, *on, cx));
                            }),
                        ),
                    )
                    .child(div().flex_1().min_w_0().truncate().text_sm().child(summary))
                    .child(div().flex_none().max_w(px(520.)).truncate().text_xs().text_color(muted).child(palette::short_path(&n.label())))
                    .child(
                        div().invisible().group_hover("review-note", |s| s.visible()).child(
                            Button::new(("review-delete", ix))
                                .ghost()
                                .xsmall()
                                .icon(Icon::new(Lucide::Trash))
                                .tooltip(t("Delete"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.review_panel.selected.remove(&id);
                                    this.delete_note(id, cx);
                                })),
                        ),
                    ),
            );
        }
        list
    }

    fn render_review_history(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let mut list = v_flex().id("review-history-list").flex_1().overflow_y_scroll().px_1().pb_1();
        if self.review.sent().is_empty() {
            list = list.items_center().justify_center().child(empty_state(t("Nothing sent yet."), muted));
        }
        let now = crate::review::unix_now();
        let mut row = 0usize;
        for (bx, batch) in self.review.sent().iter().enumerate() {
            let link = batch.to.link.clone();
            list = list.child(
                h_flex()
                    .id(("review-batch", bx))
                    .gap_2()
                    .px_2()
                    .pt_2()
                    .pb(px(2.))
                    .when(link.is_some(), |d| d.cursor_pointer().hover(|s| s.text_color(theme.accent_foreground)))
                    .on_click(move |_, _, cx| {
                        if let Some(link) = &link {
                            cx.open_url(link);
                        }
                    })
                    .child(Icon::new(Lucide::Bot).size(px(14.)).text_color(muted))
                    .child(div().text_sm().font_weight(FontWeight::MEDIUM).truncate().child(batch.to.title.clone()))
                    .child(div().flex_none().text_xs().text_color(muted).child(format!("{} · {}", notes_label(batch.notes.len()), crate::review::ago(batch.at, now)))),
            );
            for n in &batch.notes {
                let (path, start, old) = (n.path.clone(), n.span.start, n.old);
                list = list.child(
                    h_flex()
                        .id(("review-sent-note", row))
                        .gap_2()
                        .pl(px(30.))
                        .pr_2()
                        .py(px(2.))
                        .rounded(theme.radius)
                        .cursor_pointer()
                        .text_color(muted)
                        .hover(|s| s.bg(theme.list_hover))
                        .on_click(cx.listener(move |this, _, window, cx| this.show_note(path.clone(), start, old, false, window, cx)))
                        .child(div().flex_1().min_w_0().truncate().text_sm().child(n.body.lines().next().unwrap_or_default().to_string()))
                        .child(div().flex_none().max_w(px(520.)).truncate().text_xs().child(palette::short_path(&n.label()))),
                );
                row += 1;
            }
        }
        list
    }
}

/// The text of an empty list, in the middle of it.
fn empty_state(text: impl Into<SharedString>, color: Hsla) -> Div {
    div().px_4().text_sm().text_center().text_color(color).child(text.into())
}

fn notes_label(n: usize) -> String {
    if n == 1 { t("1 comment").to_string() } else { tf!("{n} comments", n = n) }
}

/// Esc, copy, delete and send work on the ticked notes, or on all of them.
#[derive(Default)]
pub(super) struct ReviewPanel {
    selected: BTreeSet<u64>,
    pub(super) picker_open: bool,
    threads: KnownThreads,
    /// One send at a time.
    sending: bool,
    _send: Option<Task<()>>,
}

/// A list of threads older than this is looked up again when the panel opens.
pub(super) const THREADS_FRESH: Duration = Duration::from_secs(30);

/// The T3 threads from the last look, kept so the picker shows them at once.
#[derive(Default)]
struct KnownThreads {
    list: Option<Vec<crate::t3::Thread>>,
    /// Why the first look failed; a later failure keeps the old list instead.
    error: Option<String>,
    fetched: Option<Instant>,
    fetching: bool,
    /// Folders that are no T3 project: not asked again this session.
    outside: HashSet<PathBuf>,
    _task: Option<Task<()>>,
}
