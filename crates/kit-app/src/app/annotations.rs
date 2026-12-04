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
use gpui_kit::component::native_menu::NativeMenu;
use std::ops::Range;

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
                mark = mark.with_background(color.opacity(0.08));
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
    pub(super) fn new_note_decorations(editor: &Entity<EditorState>, cx: &mut App) -> NoteDecorations {
        let notes = editor.update(cx, |st, cx| NoteDecorations {
            marks: st.create_line_decorations_collection(Rc::new(NoteMarks(Vec::new())), cx),
            highlights: st.create_range_decorations_collection(Vec::new(), cx),
        });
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
        self.review.remove(id);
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

    /// From the review panel: go to the note and open it.
    fn show_note(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(n) = self.review.get(id) else { return };
        let (start, path) = (n.span.start, n.path.to_string_lossy().to_string());
        let Some(&file) = self.tree_files.get(&SharedString::from(path.clone())) else {
            self.flash(format!("{path} staat niet (meer) in de index"), cx);
            return;
        };
        self.jump(Loc { file, line: start, col: 0 }, window, cx);
        self.open_notes(file, Span::lines(start, start), window, cx);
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
        self.review_open = !self.review_open;
        if self.review_open {
            self.results_open = false;
        }
        cx.notify();
    }

    fn copy_review(&mut self, cx: &mut Context<Self>) {
        let md = self.review.to_markdown(&self.project.root);
        cx.write_to_clipboard(ClipboardItem::new_string(md));
        let n = self.review.notes().len();
        self.flash(if n == 1 { "1 opmerking gekopieerd als Markdown".to_string() } else { format!("{n} opmerkingen gekopieerd als Markdown") }, cx);
    }

    /// The review panel: every note of this project, in file and line order.
    pub(super) fn render_review(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        if !self.review_open {
            return None;
        }
        let theme = cx.theme();
        let (muted, warning) = (theme.muted_foreground, theme.warning);
        let mut notes: Vec<&Annotation> = self.review.notes().iter().collect();
        notes.sort_by(|a, b| (&a.path, a.span.start).cmp(&(&b.path, b.span.start)));
        let count = match notes.len() {
            0 => String::new(),
            1 => "1 opmerking".to_string(),
            n => format!("{n} opmerkingen"),
        };
        let mut list = v_flex().id("review-list").flex_1().overflow_y_scroll().px_1().pb_1();
        if notes.is_empty() {
            list = list.child(div().px_2().py_1().text_sm().text_color(muted).child("Nog geen opmerkingen. ⌘⇧A zet er een op de regel of selectie onder de cursor."));
        }
        for (ix, n) in notes.iter().enumerate() {
            let id = n.id;
            let summary = n.body.lines().next().unwrap_or_default().to_string();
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
                    .on_click(cx.listener(move |this, _, window, cx| this.show_note(id, window, cx)))
                    .child(Icon::new(Lucide::MessageSquareText).size(px(14.)).text_color(warning))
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
                                    this.delete_note(id, cx);
                                })),
                        ),
                    ),
            );
        }
        let empty = notes.is_empty();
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
                        .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child("Review"))
                        .child(div().text_xs().text_color(muted).child(count))
                        .child(div().flex_1())
                        .child(
                            Button::new("review-copy")
                                .ghost()
                                .xsmall()
                                .icon(IconName::Copy)
                                .label("Kopieer als Markdown")
                                .disabled(empty)
                                .on_click(cx.listener(|this, _, _, cx| this.copy_review(cx))),
                        )
                        .child(
                            Button::new("review-clear")
                                .ghost()
                                .xsmall()
                                .icon(Icon::new(Lucide::Trash))
                                .label("Wis alles")
                                .disabled(empty)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.review.clear();
                                    this.sync_note_marks(cx);
                                    this.note_popover = None;
                                    cx.notify();
                                })),
                        )
                        .child(
                            div()
                                .id("close-review")
                                .text_xs()
                                .text_color(muted)
                                .cursor_pointer()
                                .child("esc ✕")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.review_open = false;
                                    cx.notify();
                                })),
                        ),
                )
                .child(list),
        )
    }
}
