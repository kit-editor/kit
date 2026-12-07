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
use gpui_kit::base::Popover;
use std::collections::BTreeSet;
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

/// The floating "Opmerking" button by a selection.
#[derive(Default)]
pub(super) struct SelectionButton {
    /// The selection and scroll it was last placed for: re-render only when one of them moves.
    seen: Option<(Range<usize>, gpui::Point<Pixels>)>,
    /// A mouse drag is still making the selection: the button waits until it ends.
    dragging: bool,
}

/// The editor's right-click menu: add a note on the selection, then the usual items.
pub(super) fn editor_context_menu(editor: Entity<EditorState>) -> impl Fn(NativeMenu, &mut Window, &mut App) -> NativeMenu + 'static {
    move |menu, _, cx| {
        let st = editor.read(cx);
        let span = selection_span(st);
        let label = match span.cols {
            Some(_) => "Opmerking bij selectie…".to_string(),
            None if span.end > span.start => format!("Opmerking bij regels {}…", span.label()),
            None => format!("Opmerking bij regel {}…", span.label()),
        };
        default_context_menu(menu.menu(label, Box::new(Annotate)).separator(), st.context_menu_capabilities())
    }
}

pub(super) struct NotePopover {
    file: FileId,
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
        let Some(index) = &self.index else { return };
        let color = cx.theme().warning.opacity(0.28);
        for tab in &self.tabs {
            let spans: Vec<Span> = self.review.in_file(&index.files[tab.file as usize].path).map(|n| n.span).collect();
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

    fn notes_on(&self, file: FileId, line: u32) -> Vec<&Annotation> {
        let Some(index) = &self.index else { return Vec::new() };
        self.review.in_file(&index.files[file as usize].path).filter(|n| n.span.covers(line)).collect()
    }

    /// ⌘⇧A: a new note on the selection, or on the cursor's line.
    pub(super) fn annotate(&mut self, _: &Annotate, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(draft) = self.note_popover.as_ref().and_then(|p| p.draft.as_ref()) {
            draft.input.read(cx).focus_handle(cx).focus(window, cx);
            return;
        }
        let Some(tab) = self.active_tab() else {
            self.flash("open eerst een bestand", cx);
            return;
        };
        let span = selection_span(tab.editor.read(cx));
        let file = tab.file;
        self.open_notes(file, span, window, cx);
        self.edit_note(None, window, cx);
    }

    fn open_notes(&mut self, file: FileId, span: Span, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.iter().find(|t| t.file == file) else { return };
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
        let input = cx.new(|cx| TextareaState::new(window, cx).auto_grow(3, 14).placeholder("Opmerking voor de agent…").default_value(body));
        let events = cx.subscribe_in(&input, window, |this: &mut Self, _, event: &InputEvent, window, cx| {
            if let InputEvent::PressEnter { secondary: true, .. } = event {
                this.save_note(window, cx);
            }
        });
        let focus = input.read(cx).focus_handle(cx);
        window.defer(cx, move |window, cx| focus.focus(window, cx));
        if let Some(p) = self.note_popover.as_mut() {
            p.draft = Some(Draft { id, input, _events: events });
        }
        cx.notify();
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
                    let (Some(index), Some(tab)) = (&self.index, self.tabs.iter().find(|t| t.file == file)) else { return };
                    let source = tab.editor.read(cx).text().to_string();
                    self.review.add(&index.files[file as usize].path, span, &source, &body);
                }
            }
            self.sync_note_marks(cx);
        }
        self.close_note_popover(window, cx);
    }

    fn delete_note(&mut self, id: u64, cx: &mut Context<Self>) {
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

    /// A click on a note marker in the gutter opens its notes, before the editor sees the click.
    pub(super) fn on_editor_mouse_down(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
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

    pub(super) fn on_editor_mouse_up(&mut self, _: &MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.selection_button.dragging) {
            cx.on_next_frame(window, |_, _, cx| cx.notify());
            cx.notify();
        }
    }

    /// A button under the caret while the editor has a selection: one click to write a note on it.
    pub(super) fn render_selection_button(&self, window: &Window, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        if self.note_popover.is_some() || self.selection_button.dragging || self.version_control {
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
            .child("Opmerking")
            .child(div().text_color(theme.muted_foreground).child("⌘⇧A"))
            .on_click(cx.listener(|this, _, window, cx| this.annotate(&Annotate, window, cx)));
        let pos = point(at.left(), at.bottom() + px(4.));
        Some(deferred(anchored().position(pos).snap_to_window_with_margin(px(8.)).child(button)).with_priority(1))
    }

    /// From the review panel: go to a note's line, and open the notes there if it is still open.
    fn show_note(&mut self, path: PathBuf, start: u32, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        let key = path.to_string_lossy().to_string();
        let Some(&file) = self.tree_files.get(&SharedString::from(key.clone())) else {
            self.flash(format!("{key} staat niet (meer) in de index"), cx);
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
        let index = self.index.as_ref()?;
        let name = index.files[p.file as usize].path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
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
                        .child(div().flex_1().text_xs().text_color(muted).child("⌘↵ bewaart, esc annuleert"))
                        .child(Button::new("note-cancel").ghost().small().label("Annuleer").on_click(cx.listener(|this, _, window, cx| this.close_note_popover(window, cx))))
                        .child(Button::new("note-save").primary().small().label("Bewaar").on_click(cx.listener(|this, _, window, cx| this.save_note(window, cx)))),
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
                                        .tooltip("Bewerk")
                                        .on_click(cx.listener(move |this, _, window, cx| this.edit_note(Some(id), window, cx))),
                                )
                                .child(
                                    Button::new(("note-delete", ix))
                                        .ghost()
                                        .xsmall()
                                        .icon(Icon::new(Lucide::Trash))
                                        .tooltip("Verwijder")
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
                            .label("Nog een opmerking")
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

    pub(super) fn toggle_review(&mut self, _: &ToggleReview, _: &mut Window, cx: &mut Context<Self>) {
        self.review_panel.open = !self.review_panel.open;
        if self.review_panel.open {
            self.results_open = false;
        }
        cx.notify();
    }

    /// Esc closes the thread picker before the panel.
    pub(super) fn close_review_picker(&mut self, cx: &mut Context<Self>) -> bool {
        let open = self.review_panel.picker.take().is_some();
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
        self.flash(format!("{} gekopieerd als Markdown", notes_label(n)), cx);
    }

    fn delete_review(&mut self, cx: &mut Context<Self>) {
        if self.review_panel.history {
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

    /// Fetch the open T3 threads the notes can go to.
    fn open_agent_picker(&mut self, cx: &mut Context<Self>) {
        let dirs = self.agent_dirs();
        self.review_panel.picker = Some(Picker::Loading);
        self.review_panel._task = Some(cx.spawn(async move |this, cx| {
            let found = cx.background_spawn(async move { crate::t3::open_threads(&dirs) }).await;
            _ = this.update(cx, |this, cx| {
                if this.review_panel.picker.is_some() {
                    this.review_panel.picker = Some(match found {
                        Ok(threads) => Picker::Ready(threads),
                        Err(e) => Picker::Failed(e),
                    });
                    cx.notify();
                }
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
        self.review_panel.picker = None;
        let notes = self.review.chosen(&self.review_panel.selected);
        if self.review_panel.sending || notes.is_empty() {
            cx.notify();
            return;
        }
        let ids: Vec<u64> = notes.iter().map(|n| n.id).collect();
        let md = crate::review::markdown(&self.project.root, &notes);
        self.review_panel.sending = true;
        self.flash(format!("{} naar ‘{}’ sturen…", notes_label(ids.len()), thread.title), cx);
        self.review_panel._task = Some(cx.spawn(async move |this, cx| {
            let id = thread.id.clone();
            let sent = cx.background_spawn(async move { crate::t3::send(&id, &md) }).await;
            _ = this.update(cx, |this, cx| {
                this.review_panel.sending = false;
                match sent {
                    Ok(()) => {
                        let label = format!("{} naar ‘{}’ gestuurd", notes_label(ids.len()), thread.title);
                        let to = crate::review::Recipient { id: thread.id, title: thread.title, link: thread.link };
                        this.review.mark_sent(&ids, to, crate::review::unix_now());
                        this.review_panel.selected.retain(|id| !ids.contains(id));
                        this.sync_note_marks(cx);
                        this.drop_stale_note_popover();
                        this.flash(label, cx);
                    }
                    Err(e) => this.flash(format!("versturen mislukt: {e}"), cx),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// The review panel: the open notes to tick and send, or the history of what was sent.
    pub(super) fn render_review(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let panel = &self.review_panel;
        if !panel.open {
            return None;
        }
        let notes = self.review.chosen(&BTreeSet::new());
        let ticked = notes.iter().filter(|n| panel.selected.contains(&n.id)).count();
        let count = match (panel.history, ticked) {
            (true, _) => match self.review.sent().len() {
                0 => String::new(),
                1 => "1 keer verstuurd".to_string(),
                n => format!("{n} keer verstuurd"),
            },
            (false, 0) if notes.is_empty() => String::new(),
            (false, 0) => notes_label(notes.len()),
            (false, t) => format!("{t} van {} geselecteerd", notes.len()),
        };
        let list = if panel.history { self.render_review_history(cx) } else { self.render_review_notes(&notes, cx) };
        let scope = if ticked > 0 { "selectie" } else { "alles" };
        let nothing = if panel.history { self.review.sent().is_empty() } else { notes.is_empty() };
        let picker = (!panel.history).then(|| self.render_agent_picker(nothing, scope, cx));
        let theme = cx.theme();
        let muted = theme.muted_foreground;

        let mut actions = h_flex().gap_1().child(
            Button::new("review-history")
                .ghost()
                .xsmall()
                .icon(Icon::new(Lucide::RotateCcwClock))
                .selected(panel.history)
                .tooltip(if panel.history { "Terug naar de opmerkingen" } else { "Verstuurde opmerkingen" })
                .on_click(cx.listener(|this, _, _, cx| {
                    this.review_panel.history = !this.review_panel.history;
                    this.review_panel.picker = None;
                    cx.notify();
                })),
        );
        if !panel.history {
            actions = actions.child(
                Button::new("review-copy")
                    .ghost()
                    .xsmall()
                    .icon(IconName::Copy)
                    .tooltip(format!("Kopieer {scope} als Markdown"))
                    .disabled(nothing)
                    .on_click(cx.listener(|this, _, _, cx| this.copy_review(cx))),
            );
        }
        actions = actions.child(
            Button::new("review-delete-all")
                .ghost()
                .xsmall()
                .icon(Icon::new(Lucide::Trash))
                .tooltip(if panel.history { "Wis de geschiedenis".to_string() } else { format!("Wis {scope}") })
                .disabled(nothing)
                .on_click(cx.listener(|this, _, _, cx| this.delete_review(cx))),
        );
        actions = actions.children(picker);
        actions = actions.child(
            Button::new("review-close")
                .ghost()
                .xsmall()
                .icon(Icon::new(Lucide::X))
                .tooltip_with_action("Sluit", &ClosePanel, None)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.review_panel.open = false;
                    this.review_panel.picker = None;
                    cx.notify();
                })),
        );

        Some(
            v_flex()
                .h(px(280.))
                .flex_none()
                .border_t_1()
                .border_color(theme.border)
                .bg(theme.sidebar)
                .child(
                    h_flex()
                        .pl_3()
                        .pr_2()
                        .py_1()
                        .gap_3()
                        .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(if panel.history { "Verstuurd" } else { "Review" }))
                        .child(div().text_xs().text_color(muted).child(count))
                        .child(div().flex_1())
                        .child(actions),
                )
                .child(list),
        )
    }

    /// The robot button and the T3 threads it offers.
    fn render_agent_picker(&self, nothing: bool, scope: &str, cx: &mut Context<Self>) -> AnyElement {
        let button = Button::new("review-send")
            .ghost()
            .xsmall()
            .icon(Icon::new(Lucide::Bot))
            .tooltip(format!("Stuur {scope} naar een agent in T3"))
            .disabled(nothing || self.review_panel.sending);
        if nothing || self.review_panel.sending {
            return button.into_any_element();
        }
        let this = cx.entity().downgrade();
        let picker = self.review_panel.picker.clone();
        let n = self.review.chosen(&self.review_panel.selected).len();
        Popover::new("review-send-picker")
            .anchor(Anchor::BottomRight)
            .offset(px(4.))
            .open(picker.is_some())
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
                    .child(div().px_2().py_1().text_xs().text_color(muted).child(format!("Stuur {} naar…", notes_label(n))));
                let now = crate::review::unix_now();
                let hover = theme.list_hover;
                match picker {
                    None | Some(Picker::Loading) => card = card.child(div().px_2().py_1().text_sm().text_color(muted).child("Threads ophalen…")),
                    Some(Picker::Failed(e)) => card = card.child(div().px_2().py_1().text_sm().whitespace_normal().child(e)),
                    Some(Picker::Ready(threads)) if threads.is_empty() => {
                        card = card.child(div().px_2().py_1().text_sm().text_color(muted).child("Geen open threads in T3 voor je projecten."))
                    }
                    Some(Picker::Ready(threads)) => {
                        for (ix, t) in threads.into_iter().enumerate() {
                            let running = t.status == "running";
                            let meta = format!("{} · {}", t.project, crate::review::ago(t.updated, now));
                            let this = this.clone();
                            card = card.child(
                                h_flex()
                                    .id(("review-thread", ix))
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
            list = list.child(div().px_2().py_1().text_sm().text_color(muted).child("Nog geen opmerkingen. Selecteer code en klik op Opmerking, of druk ⌘⇧A."));
        }
        let this = cx.entity().downgrade();
        for (ix, n) in notes.iter().enumerate() {
            let (id, path, start) = (n.id, n.path.clone(), n.span.start);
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
                    .on_click(cx.listener(move |this, _, window, cx| this.show_note(path.clone(), start, true, window, cx)))
                    .child(
                        // Ticking a note must not also jump to it.
                        div().on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).child(
                            Checkbox::new(("review-tick", ix)).checked(self.review_panel.selected.contains(&id)).on_click(move |on, _, cx| {
                                _ = this.update(cx, |this, cx| this.toggle_selected(id, *on, cx));
                            }),
                        ),
                    )
                    .child(div().flex_1().min_w_0().truncate().text_sm().child(summary))
                    .child(div().flex_none().max_w(px(520.)).truncate().text_xs().text_color(muted).child(palette::short_path(&n.location())))
                    .child(
                        div().invisible().group_hover("review-note", |s| s.visible()).child(
                            Button::new(("review-delete", ix))
                                .ghost()
                                .xsmall()
                                .icon(Icon::new(Lucide::Trash))
                                .tooltip("Verwijder")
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
            list = list.child(div().px_2().py_1().text_sm().text_color(muted).child("Nog niets verstuurd."));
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
                let (path, start) = (n.path.clone(), n.span.start);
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
                        .on_click(cx.listener(move |this, _, window, cx| this.show_note(path.clone(), start, false, window, cx)))
                        .child(div().flex_1().min_w_0().truncate().text_sm().child(n.body.lines().next().unwrap_or_default().to_string()))
                        .child(div().flex_none().max_w(px(520.)).truncate().text_xs().child(palette::short_path(&n.location()))),
                );
                row += 1;
            }
        }
        list
    }
}

fn notes_label(n: usize) -> String {
    if n == 1 { "1 opmerking".to_string() } else { format!("{n} opmerkingen") }
}

/// Esc, copy, delete and send work on the ticked notes, or on all of them.
#[derive(Default)]
pub(super) struct ReviewPanel {
    pub(super) open: bool,
    selected: BTreeSet<u64>,
    /// Showing what was sent instead of the open notes.
    history: bool,
    picker: Option<Picker>,
    /// One send at a time.
    sending: bool,
    _task: Option<Task<()>>,
}

#[derive(Clone)]
enum Picker {
    Loading,
    Ready(Vec<crate::t3::Thread>),
    Failed(String),
}
