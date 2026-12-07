//! Review notes in a diff, as in the code view: select text (or lines, in the gutter) and
//! the "Comment" button by the selection, or ⌘⇧A, writes one. Each note shows under its
//! last line, its lines or characters marked. They go into the same review as the notes
//! from the code view.

use super::git_view::DiffTab;
use super::*;
use crate::git::{self, Side, SideText};
use crate::review::Span;
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::Icon;
use gpui_kit::component::diff::{Diff, DiffAnnotation, DiffDecoration, DiffLinePosition, DiffLineRange, DiffSide, DiffSpanHighlight, DiffTextPosition};
use gpui_kit::component::input::{Textarea, TextareaState};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// A note being written or edited in a diff.
pub(super) struct DiffNote {
    /// The file, absolute.
    file: PathBuf,
    old: bool,
    span: Span,
    snippet: String,
    /// `None` for a new note.
    id: Option<u64>,
    input: Entity<TextareaState>,
    _events: Subscription,
}

/// Where the pointer is in the diff, to place a note on selected text: the diff tells what
/// text is selected, but not where it is.
#[derive(Default)]
pub(super) struct DiffPointer {
    /// The character under the pointer, as the diff reports it.
    pub(super) hover: Rc<RefCell<Option<DiffTextPosition>>>,
    /// Where the pointer last went down: where a selection starts.
    anchor: Option<DiffTextPosition>,
    /// Where the pointer came up: where the "Comment" button goes.
    released: Option<gpui::Point<Pixels>>,
}

/// What shows under a line: a saved note, or the one being written.
enum Card {
    Note { id: u64, label: String, body: String },
    Draft { label: String, input: Entity<TextareaState> },
}

fn side(s: DiffSide) -> Side {
    if s == DiffSide::Original { Side::Old } else { Side::New }
}

fn diff_side(old: bool) -> DiffSide {
    if old { DiffSide::Original } else { DiffSide::Modified }
}

impl KitApp {
    /// How a note names `file` (absolute): relative to the project when it lies in it.
    pub(super) fn note_path(&self, file: &Path) -> PathBuf {
        file.strip_prefix(&self.project.root).map_or_else(|_| file.to_path_buf(), Path::to_path_buf)
    }

    fn active_diff(&self) -> Option<&DiffTab> {
        self.git.active.and_then(|a| self.git.tabs.get(a))
    }

    /// A new note on `range` of the active diff.
    fn start_diff_note(&mut self, range: &DiffLineRange, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.active_diff() else { return };
        let Some(patch) = tab.patch.as_deref() else { return };
        let lines = git::patch_lines(patch);
        let from = (side(range.side()), range.start() as u32);
        let to = (side(range.end_side()), range.end() as u32);
        let Some(noted) = git::noted(&lines, from, to) else { return };
        let file = tab.abs_path();
        let span = Span::lines(noted.start - 1, noted.end - 1);
        self.open_diff_note(file, noted.side == Side::Old, span, noted.snippet, None, String::new(), window, cx);
    }

    /// ⌘⇧A in the diff: a note on the selected lines.
    pub(super) fn annotate_diff(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(note) = &self.git.note {
            note.input.read(cx).focus_handle(cx).focus(window, cx);
            return;
        }
        self.git.pointer.released = None;
        let Some(tab) = self.active_diff() else { return };
        let state = tab.state.read(cx);
        if let Some(range) = state.selected_lines() {
            self.start_diff_note(&range, window, cx);
            return;
        }
        let selected = state.selected_text(cx);
        match self.selected_span(&selected) {
            Some((old, span, snippet)) => {
                let file = tab.abs_path();
                self.open_diff_note(file, old, span, snippet, None, String::new(), window, cx);
            }
            None => self.flash(t("select text or lines in the diff"), cx),
        }
    }

    /// Where the selected `text` of the active diff lies: the side, the span in the file,
    /// and its whole lines. Found from where the pointer went down; failing that (the drag
    /// began beside the text), the one place the text occurs.
    fn selected_span(&self, text: &str) -> Option<(bool, Span, String)> {
        let lines = git::patch_lines(self.active_diff()?.patch.as_deref()?);
        let anchor = self.git.pointer.anchor.as_ref();
        let pressed = anchor.map(|a| a.position().side() == DiffSide::Original);
        let mut found = None;
        for old in pressed.into_iter().chain([false, true]) {
            let side = SideText::new(&lines, if old { Side::Old } else { Side::New });
            let at = anchor.filter(|_| pressed == Some(old)).and_then(|a| side.offset(a.position().line() as u32, a.offset()));
            if let Some(range) = at.and_then(|at| git::locate(&side.text, text, at)).or_else(|| git::unique(&side.text, text)) {
                found = Some((old, side, range));
                break;
            }
        }
        let (old, side, range) = found?;
        let within = Span::from_selection(&side.text, range);
        let snippet = side.text.lines().skip(within.start as usize).take((within.end - within.start) as usize + 1).collect::<Vec<_>>().join("\n");
        let span = Span { start: side.number(within.start)? - 1, end: side.number(within.end)? - 1, cols: within.cols };
        Some((old, span, snippet))
    }

    pub(super) fn on_diff_mouse_down(&mut self, e: &MouseDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if e.button != MouseButton::Left {
            return;
        }
        self.git.pointer.anchor = self.git.pointer.hover.borrow().clone();
        if self.git.pointer.released.take().is_some() {
            cx.notify();
        }
    }

    pub(super) fn on_diff_mouse_up(&mut self, e: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        if e.button == MouseButton::Left && self.git.note.is_none() {
            self.git.pointer.released = Some(e.position);
            cx.notify();
        }
    }

    pub(super) fn on_diff_scroll(&mut self, _: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.git.pointer.released.take().is_some() {
            cx.notify();
        }
    }

    /// The "Comment" button where a selection in the diff was let go.
    pub(super) fn render_diff_selection_button(&self, cx: &mut Context<Self>) -> Option<Deferred> {
        let at = self.git.pointer.released.filter(|_| self.git.note.is_none())?;
        let state = self.active_diff()?.state.read(cx);
        if state.selected_lines().is_none() && state.selected_text(cx).is_empty() {
            return None;
        }
        Some(self.note_button(point(at.x, at.y + px(12.)), cx))
    }

    fn edit_diff_note(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(tab), Some(n)) = (self.active_diff(), self.review.get(id)) else { return };
        let (file, old, span, snippet, body) = (tab.abs_path(), n.old, n.span, n.snippet.clone(), n.body.clone());
        self.open_diff_note(file, old, span, snippet, Some(id), body, window, cx);
    }

    #[allow(clippy::too_many_arguments)]
    fn open_diff_note(&mut self, file: PathBuf, old: bool, span: Span, snippet: String, id: Option<u64>, body: String, window: &mut Window, cx: &mut Context<Self>) {
        let (input, events) = Self::note_input(body, Self::save_diff_note, window, cx);
        self.git.note = Some(DiffNote { file, old, span, snippet, id, input, _events: events });
        cx.notify();
    }

    fn save_diff_note(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(note) = &self.git.note else { return };
        let body = note.input.read(cx).value().to_string();
        if !body.trim().is_empty() {
            match note.id {
                Some(id) => self.review.edit(id, &body),
                None => {
                    let path = self.note_path(&note.file);
                    self.review.add_snippet(&path, note.span, note.snippet.clone(), note.old, &body);
                }
            }
            self.sync_note_marks(cx);
        }
        self.close_diff_note(window, cx);
    }

    /// Drop the note being written in a diff; false when there is none.
    pub(super) fn close_diff_note(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.git.note.take().is_none() {
            return false;
        }
        if let Some(tab) = self.active_diff() {
            let focus = tab.state.read(cx).focus_handle(cx);
            window.focus(&focus, cx);
        }
        cx.notify();
        true
    }

    /// From the review panel: the note's line in its open diff tab. False when no diff tab
    /// shows the file.
    pub(super) fn show_note_in_diff(&mut self, path: &Path, start: u32, old: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(ix) = self.git.tabs.iter().position(|t| self.note_path(&t.abs_path()) == path) else { return false };
        self.version_control = true;
        self.activate_diff(ix, window, cx);
        let state = self.git.tabs[ix].state.clone();
        state.update(cx, |s, cx| {
            if let Some(file) = s.files().first().map(|f| f.path().clone()) {
                s.scroll_to_line(DiffLinePosition::new(file, diff_side(old), start as usize + 1), cx);
            }
        });
        true
    }

    /// The diff of `tab` with its notes: a band over their lines, a card under the last
    /// one (the note being written among them), and the + button that starts one.
    pub(super) fn with_diff_notes(&self, diff: Diff, tab: &DiffTab, cx: &mut Context<Self>) -> Diff {
        let owner = cx.entity().downgrade();
        let Some(path) = tab.state.read(cx).files().first().map(|f| f.path().clone()) else { return diff };
        let file = tab.abs_path();
        let key = self.note_path(&file);
        let name = file.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let (band, fill) = (cx.theme().warning.opacity(0.16), cx.theme().warning.opacity(0.28));
        let editing = self.git.note.as_ref().filter(|n| n.file == file);
        let (mut annotations, mut decorations, mut highlights, mut cards) = (Vec::new(), Vec::new(), Vec::new(), HashMap::new());
        let mut sides: HashMap<bool, SideText> = HashMap::new();
        highlights.extend(self.diff_link_highlight());
        let mut place = |id: SharedString, old: bool, span: Span, card: Card| {
            annotations.push(DiffAnnotation::line(ElementId::Name(id.clone()), DiffLinePosition::new(path.clone(), diff_side(old), span.end as usize + 1)));
            cards.insert(id, card);
        };
        let label = |old: bool, span: Span| if old { tf!("{location} (old)", location = format!("{name}:{}", span.label())) } else { format!("{name}:{}", span.label()) };
        for n in self.review.in_file(&key) {
            match n.span.cols {
                None => {
                    let range = DiffLineRange::new(path.clone(), diff_side(n.old), n.span.start as usize + 1, n.span.end as usize + 1);
                    decorations.push(DiffDecoration::new(range).with_background(band));
                }
                Some(_) => {
                    let side = sides.entry(n.old).or_insert_with(|| {
                        let lines = git::patch_lines(tab.patch.as_deref().unwrap_or_default());
                        SideText::new(&lines, if n.old { Side::Old } else { Side::New })
                    });
                    let Some((from, to)) = n.span.cols else { continue };
                    for (line, bytes) in side.char_ranges(n.span.start + 1, from, n.span.end + 1, to) {
                        highlights.push(DiffSpanHighlight::new(DiffLinePosition::new(path.clone(), diff_side(n.old), line as usize), bytes).with_background(fill));
                    }
                }
            }
            // A note being edited shows as its draft instead.
            if editing.is_none_or(|e| e.id != Some(n.id)) {
                place(format!("note-{}", n.id).into(), n.old, n.span, Card::Note { id: n.id, label: label(n.old, n.span), body: n.body.clone() });
            }
        }
        if let Some(e) = editing {
            place("note-draft".into(), e.old, e.span, Card::Draft { label: label(e.old, e.span), input: e.input.clone() });
        }
        diff.annotations(annotations).decorations(decorations).span_highlights(highlights).render_annotation(move |a, _, cx| {
            let card = match a.id() {
                ElementId::Name(id) => cards.get(id),
                _ => None,
            };
            match card {
                Some(card) => render_card(card, owner.clone(), cx),
                None => div().into_any_element(),
            }
        })
    }
}

fn render_card(card: &Card, owner: WeakEntity<KitApp>, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let (muted, warning) = (theme.muted_foreground, theme.warning);
    let shell = v_flex()
        .max_w(px(680.))
        .my_1()
        .ml(px(56.))
        .p_3()
        .gap_2()
        .rounded(theme.radius_lg)
        .border_1()
        .border_color(theme.border)
        .bg(theme.popover)
        .text_color(theme.popover_foreground)
        .text_sm()
        .font_family(theme.font_family.clone());
    let card = match card {
        Card::Note { id, label, body } => {
            let id = *id;
            let (edit, delete) = (owner.clone(), owner);
            shell
                .child(
                    h_flex()
                        .gap_1()
                        .child(Icon::new(Lucide::MessageSquareText).size(px(14.)).text_color(warning))
                        .child(div().flex_1().text_xs().text_color(muted).child(label.clone()))
                        .child(Button::new(("diff-note-edit", id as usize)).ghost().xsmall().icon(Icon::new(Lucide::Pencil)).tooltip(t("Edit")).on_click(move |_, window, cx| {
                            _ = edit.update(cx, |this, cx| this.edit_diff_note(id, window, cx));
                        }))
                        .child(Button::new(("diff-note-delete", id as usize)).ghost().xsmall().icon(Icon::new(Lucide::Trash)).tooltip(t("Delete")).on_click(move |_, _, cx| {
                            _ = delete.update(cx, |this, cx| this.delete_note(id, cx));
                        })),
                )
                .child(div().whitespace_normal().child(body.clone()))
        }
        Card::Draft { label, input } => {
            let (cancel, save) = (owner.clone(), owner);
            shell
                .child(div().text_xs().text_color(muted).child(label.clone()))
                .child(Textarea::new(input))
                .child(
                    h_flex()
                        .gap_2()
                        .child(div().flex_1().text_xs().text_color(muted).child(t("⌘↵ saves, esc cancels")))
                        .child(Button::new("diff-note-cancel").ghost().small().label(t("Cancel")).on_click(move |_, window, cx| {
                            _ = cancel.update(cx, |this, cx| this.close_diff_note(window, cx));
                        }))
                        .child(Button::new("diff-note-save").primary().small().label(t("Save")).on_click(move |_, window, cx| {
                            _ = save.update(cx, |this, cx| this.save_diff_note(window, cx));
                        })),
                )
        }
    };
    card.into_any_element()
}
