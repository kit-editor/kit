//! An opt-in author column in the code editor's gutter. Git runs off the UI thread,
//! and the column uses the editor's own row geometry, including folds and scroll.

use super::*;
use crate::git::BlameAuthor;
use chrono::{DateTime, Local, NaiveDate};
use gpui_kit::component::input::{GutterDecorationCollection, InputHit, InputHitArea};
use std::collections::{BTreeMap, HashSet};

const PADDING: Pixels = px(6.);
const DATE_GAP: Pixels = px(8.);

#[derive(Clone, Copy, Debug, PartialEq)]
struct Columns {
    width: Pixels,
    date_width: Pixels,
}

#[derive(PartialEq)]
struct MeasureKey {
    family: SharedString,
    font_size: Pixels,
    today: NaiveDate,
    // Re-measure the localized labels after switching languages.
    translated: [&'static str; 3],
}

#[derive(Default)]
pub(super) struct Blame {
    gutter: Option<GutterDecorationCollection>,
    authors: Option<Rc<[AuthorLabel]>>,
    measured: RefCell<Option<(MeasureKey, Columns)>>,
    _load: Option<Task<()>>,
}

#[derive(Clone)]
struct AuthorLabel {
    name: SharedString,
    hue: Option<f32>,
    date: Option<NaiveDate>,
}

impl AuthorLabel {
    fn date_label(&self, today: NaiveDate) -> SharedString {
        match self.date {
            Some(date) if date == today => t("Today").into(),
            Some(date) => date.format("%d/%m/%Y").to_string().into(),
            None => "".into(),
        }
    }

    /// Each author keeps their hue; older commits have quieter backgrounds.
    fn background(&self, today: NaiveDate, cx: &App) -> Hsla {
        let age = self.date.map_or(0, |date| (today - date).num_days().max(0)) as f32;
        let freshness = 365. / (365. + age);
        match (self.hue, cx.theme().is_dark()) {
            (Some(hue), true) => hsla(hue, 0.28 + 0.20 * freshness, 0.15 + 0.15 * freshness, 1.),
            (Some(hue), false) => hsla(hue, 0.48, 0.95 - 0.14 * freshness, 1.),
            (None, true) => hsla(0., 0., 0.23, 1.),
            (None, false) => hsla(0., 0., 0.91, 1.),
        }
    }

    fn text_color(&self, today: NaiveDate, cx: &App) -> Hsla {
        let theme = cx.theme();
        if self.date == Some(today) || self.hue.is_none() { theme.foreground }
        else { theme.foreground.blend(theme.muted_foreground.opacity(0.55)) }
    }
}

fn shape_label(window: &Window, family: &SharedString, font_size: Pixels, text: SharedString, color: Hsla) -> ShapedLine {
    let run = TextRun { len: text.len(), font: font(family.clone()), color, background_color: None, underline: None, strikethrough: None };
    window.text_system().shape_line(text, font_size, &[run], None)
}

/// Align date and author columns, fitting the widest values in the whole file,
/// not just the visible rows. Measure each distinct value only once.
fn measure_columns(authors: Option<&[AuthorLabel]>, today: NaiveDate, mut measure: impl FnMut(SharedString) -> Pixels) -> Columns {
    let mut date_width = px(0.);
    let mut author_width = px(0.);
    let mut standalone_width = px(0.);
    if let Some(authors) = authors {
        let mut dates = HashSet::new();
        let mut names = HashSet::new();
        let mut uncommitted = false;
        for author in authors {
            if author.hue.is_none() {
                uncommitted = true;
                continue;
            }
            if dates.insert(author.date) {
                date_width = date_width.max(measure(author.date_label(today)).ceil());
            }
            if names.insert(author.name.as_ref()) {
                author_width = author_width.max(measure(author.name.clone()).ceil());
            }
        }
        if !names.is_empty() { author_width += date_width + DATE_GAP; }
        if uncommitted { standalone_width = measure(t("Not committed").into()).ceil(); }
    } else {
        standalone_width = measure(t("Loading Git blame…").into()).ceil();
    }
    Columns { width: author_width.max(standalone_width) + PADDING * 2., date_width }
}

/// Keep each author's color consistent across lines and usually across files too.
/// Resolve similar hues within the file, so different authors don't look identical.
fn labels(authors: Vec<Option<BlameAuthor>>) -> Rc<[AuthorLabel]> {
    let mut hues: BTreeMap<&str, f32> = authors.iter().filter_map(|a| a.as_ref().map(|a| (a.name.as_str(), 0.))).collect();
    let separation = 0.065_f32.min(0.4 / hues.len().max(1) as f32);
    let mut used: Vec<f32> = Vec::new();
    for (name, hue) in &mut hues {
        // A stable hash, independent of process and of the author's first line.
        let hash = name.bytes().fold(2166136261_u32, |hash, b| (hash ^ u32::from(b)).wrapping_mul(16777619));
        let mut candidate = (hash as f64 / (u32::MAX as f64 + 1.)) as f32;
        if used.iter().any(|&other| {
            let distance = (candidate - other).abs();
            distance.min(1. - distance) < separation
        }) {
            // Pick the midpoint of the largest free interval on the color wheel.
            used.sort_by(f32::total_cmp);
            let (start, gap) = used.iter().zip(used.iter().skip(1).copied().chain([used[0] + 1.]))
                .map(|(&start, end)| (start, end - start))
                .max_by(|a, b| a.1.total_cmp(&b.1)).unwrap();
            candidate = (start + gap / 2.).fract();
        }
        *hue = candidate;
        used.push(candidate);
    }
    let by_name: BTreeMap<_, _> = hues.into_iter().map(|(name, hue)| (name, (SharedString::from(name.to_owned()), hue))).collect();
    authors.iter().map(|author| match author {
        Some(author) => {
            let (name, hue) = &by_name[author.name.as_str()];
            let date = DateTime::from_timestamp(author.time, 0).map(|time| time.with_timezone(&Local).date_naive());
            AuthorLabel { name: name.clone(), hue: Some(*hue), date }
        }
        None => AuthorLabel { name: "".into(), hue: None, date: None },
    }).collect::<Vec<_>>().into()
}

/// The whole gutter is one context-menu target: also the padding, fold and
/// note columns, the blame strip itself, and the gutter past the last row.
pub(super) fn is_blame_gutter(hit: Option<InputHit>) -> bool {
    matches!(hit, Some(InputHit { area: InputHitArea::Gutter { .. }, .. }))
}

impl Blame {
    pub(super) fn visible(&self) -> bool { self.gutter.is_some() }

    fn hide(&mut self, cx: &mut App) {
        if let Some(gutter) = self.gutter.take() { gutter.dispose(cx); }
        *self = Self::default();
    }

    pub(super) fn render(&self, editor: &Entity<EditorState>, window: &Window, cx: &mut App) -> Option<impl IntoElement + use<>> {
        if !self.visible() { return None; }
        let theme = cx.theme();
        let key = MeasureKey {
            family: theme.font_family.clone(),
            font_size: theme.mono_font_size.min(px(16.)),
            today: Local::now().date_naive(),
            translated: [t("Today"), t("Not committed"), t("Loading Git blame…")],
        };
        let mut cache = self.measured.borrow_mut();
        let columns = if let Some((_, columns)) = cache.as_ref().filter(|(previous, _)| *previous == key) {
            *columns
        } else {
            let columns = measure_columns(self.authors.as_deref(), key.today, |text| {
                shape_label(window, &key.family, key.font_size, text, theme.muted_foreground).width()
            });
            // Reserve exactly the paint width before the editor lays out.
            editor.update(cx, |state, cx| state.set_gutter_decorations_width(columns.width, cx));
            *cache = Some((key, columns));
            columns
        };
        drop(cache);
        let editor = editor.clone();
        let authors = self.authors.clone();
        // GPUI's decoration strip reserves space outside the existing line numbers,
        // note icons and folds. Draw the names on top of it, after the editor has
        // laid out its rows. The canvas has no mouse hitbox of its own: scrolling
        // and right-clicking here still go to the editor.
        Some(canvas(move |_, window, cx| {
            let state = editor.read(cx);
            let rows = state.visible_row_range()?;
            let height = state.line_height()?;
            // The input has its own padding inside the Editor widget. Use its
            // actual origin rather than guessing that padding from the overlay.
            let input = state.input_bounds();
            let width = columns.width.min(input.size.width);
            if width <= PADDING * 2. { return None; }
            let bounds = Bounds::new(input.origin, size(width, input.size.height));
            let clip = Bounds::from_corners(point(bounds.left() + PADDING, bounds.top()), point(bounds.right() - PADDING, bounds.bottom()));
            let theme = cx.theme();
            let family = theme.font_family.clone();
            // Keep the compact metadata column readable at larger code font sizes.
            let font_size = theme.mono_font_size.min(px(16.));
            let muted = theme.muted_foreground;
            let border = theme.border;
            let today = Local::now().date_naive();
            let shape = |name, color| shape_label(window, &family, font_size, name, color);
            let fit = |name: SharedString, color, max_width: Pixels| {
                let line = shape(name.clone(), color);
                if line.width() <= max_width { return line; }
                let ellipsis = shape("…".into(), color);
                if ellipsis.width() >= max_width { return shape("".into(), color); }
                // Leave room for an ellipsis, without splitting UTF-8 names.
                let end = line.index_for_x(max_width - ellipsis.width()).unwrap_or(name.len());
                shape(format!("{}…", &name[..name.floor_char_boundary(end)]).into(), color)
            };
            let name_x = (clip.left() + columns.date_width + DATE_GAP).min(clip.right());
            let mut lines = Vec::new();
            if let Some(authors) = &authors {
                for row in rows {
                    let Some(author) = authors.get(row) else { continue };
                    let Some(row_bounds) = state.row_bounds(row) else { continue };
                    let color = author.text_color(today, cx);
                    let background = author.background(today, cx);
                    let (date, name) = if author.hue.is_some() {
                        let date = fit(author.date_label(today), color, (name_x - clip.left() - DATE_GAP).max(px(0.)));
                        let name = fit(author.name.clone(), color, clip.right() - name_x);
                        (Some(date), name)
                    } else {
                        (None, fit(t("Not committed").into(), color, clip.size.width))
                    };
                    lines.push((row_bounds.top(), Some(background), date, name));
                }
            } else {
                lines.push((bounds.top(), None, None, fit(t("Loading Git blame…").into(), muted, clip.size.width)));
            }
            Some((lines, height, bounds, clip, name_x, border))
        }, move |_, data, window, cx| {
            let Some((lines, height, bounds, clip, name_x, border)) = data else { return };
            window.with_content_mask(Some(ContentMask { bounds }), |window| {
                // One continuous background per attributed line (no chips or gaps).
                for (y, background, _, _) in &lines {
                    if let Some(color) = background {
                        window.paint_quad(fill(Bounds::new(point(bounds.left(), *y), size(bounds.size.width, height)), *color));
                    }
                }
                window.paint_quad(fill(Bounds::new(point(bounds.right() - px(1.), bounds.top()), size(px(1.), bounds.size.height)), border));
            });
            window.with_content_mask(Some(ContentMask { bounds: clip }), |window| {
                for (y, _, date, name) in lines {
                    let x = if let Some(date) = date {
                        _ = date.paint(point(clip.left(), y), height, TextAlign::Left, None, window, cx);
                        name_x
                    } else { clip.left() };
                    _ = name.paint(point(x, y), height, TextAlign::Left, None, window, cx);
                }
            });
        }).absolute().top_0().left_0().size_full())
    }
}

impl KitApp {
    pub(super) fn toggle_blame(&mut self, _: &ToggleBlame, _: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.active_tab() else { return };
        let Some(path) = self.file_path(tab.file) else { return };
        let editor = tab.editor.clone();
        let tab = self.tabs[self.active.unwrap()].code_mut().unwrap();
        if tab.blame.visible() {
            tab.blame.hide(cx);
            cx.notify();
            return;
        }
        let source = editor.read(cx).text().to_string();
        tab.blame.gutter = Some(editor.update(cx, |state, cx| state.create_gutter_decorations_collection(Vec::new(), cx)));
        let editor = editor.downgrade();
        tab.blame._load = Some(cx.spawn(async move |this, cx| {
            let result = cx.background_spawn(async move { crate::git::blame(&path, &source) }).await;
            _ = this.update(cx, |this, cx| {
                let Some(tab) = this.tabs.iter_mut().filter_map(OpenTab::code_mut).find(|tab| tab.editor.downgrade() == editor && tab.blame.visible()) else { return };
                match result {
                    Ok(authors) => {
                        tab.blame.authors = Some(labels(authors));
                        *tab.blame.measured.borrow_mut() = None;
                    }
                    Err(error) => {
                        tab.blame.hide(cx);
                        this.flash(tf!("Could not load Git blame: {error}", error = error), cx);
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{DATE_GAP, PADDING, is_blame_gutter, labels, measure_columns};
    use crate::{ToggleBlame, app::{KitApp, indexes::FileRef}, git::BlameAuthor};
    use chrono::{Local, NaiveDate, TimeZone};
    use gpui_kit::{App, AppContext, Bounds, Focusable, TestAppContext, Window, WindowBounds, WindowOptions, point, px, size};
    #[cfg(target_os = "macos")]
    use gpui_kit::{InputEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent};
    use gpui_kit::component::input::{FoldRange, GutterColumn, InputHitArea};
    use gpui_kit::component::{ActiveTheme, Theme};
    use gpui_kit::test::TestWindowExt;
    use std::path::Path;

    #[test]
    fn width_fits_the_longest_date_and_name_without_unused_space() {
        let old = 1665403200; // 10 October 2022
        let authors = labels(vec![
            Some(BlameAuthor { name: "eli".into(), time: old }),
            Some(BlameAuthor { name: "Sander".into(), time: old }),
        ]);
        let today = NaiveDate::from_ymd_opt(2026, 12, 9).unwrap();
        let measure = |text: gpui_kit::SharedString| px(text.chars().count() as f32 * 7.);
        let columns = measure_columns(Some(&authors), today, measure);
        assert_eq!(columns.date_width, px(70.));
        assert_eq!(columns.width, px(70. + 42.) + DATE_GAP + PADDING * 2.);
        let shorter = measure_columns(Some(&authors[..1]), today, measure);
        assert_eq!(columns.width - shorter.width, px(21.));
        let uncommitted = measure_columns(Some(&labels(vec![None])), today, measure);
        assert_eq!(uncommitted.width, measure(crate::t("Not committed").into()) + PADDING * 2.);
    }

    #[test]
    fn colors_are_per_author_not_per_commit_or_line() {
        let author = |name: &str, time| Some(BlameAuthor { name: name.into(), time });
        let authors = labels(vec![author("Alice", 0), author("Bob", 1), author("Alice", 2), None]);
        assert_eq!(authors[0].hue, authors[2].hue);
        assert_ne!(authors[0].hue, authors[1].hue);
        assert_eq!(authors[3].hue, None);
        let reordered = labels(vec![author("Bob", 3), author("Alice", 4)]);
        assert_eq!(authors[0].hue, reordered[1].hue);
        assert_eq!(authors[1].hue, reordered[0].hue);
    }

    #[test]
    fn dates_use_day_month_year_and_today_in_the_local_timezone() {
        let old = NaiveDate::from_ymd_opt(2022, 10, 10).unwrap();
        let today = NaiveDate::from_ymd_opt(2026, 12, 9).unwrap();
        let timestamp = |date: NaiveDate| Local.from_local_datetime(&date.and_hms_opt(12, 0, 0).unwrap()).single().unwrap().timestamp();
        let author = |date| Some(BlameAuthor { name: "Alice".into(), time: timestamp(date) });
        let authors = labels(vec![author(old), author(today), None]);
        assert_eq!(authors[0].date_label(today).as_ref(), "10/10/2022");
        assert!(matches!(authors[1].date_label(today).as_ref(), "Today" | "Vandaag"));
        assert_eq!(authors[2].date_label(today).as_ref(), "");
    }

    #[gpui_kit::test]
    fn blame_column_is_per_tab_and_paints_at_the_editor_rows(cx: &mut TestAppContext) {
        let directory = std::env::temp_dir().join(format!("kit-blame-ui-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&directory);
        std::fs::create_dir_all(&directory).unwrap();
        let directory = directory.canonicalize().unwrap();
        let source = (0..100).map(|i| format!("// Line {i}\n")).collect::<String>();
        std::fs::write(directory.join("App.kt"), &source).unwrap();
        std::fs::write(directory.join("Other.kt"), "class Other\n").unwrap();
        let git = |args: &[&str]| {
            let out = std::process::Command::new("git").arg("-C").arg(&directory)
                .args(["-c", "user.name=Alice", "-c", "user.email=alice@example.org", "-c", "commit.gpgsign=false"])
                .args(args).output().unwrap();
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        };
        git(&["init", "-q"]);
        git(&["add", "."]);
        git(&["commit", "-qm", "first", "--date", "2022-10-10T12:00:00+00:00"]);
        std::fs::write(directory.join("App.kt"), source.replace("// Line 1\n", "// Changed\n")).unwrap();
        git(&["commit", "-qam", "second", "--author", "Bob <bob@example.org>"]);
        let project = crate::project::Project::folder(directory.clone());
        let (window, view) = cx.update(|cx| {
            gpui_kit::init(cx);
            crate::themes::Catalog::reload(cx);
            crate::bind_keys(cx);
            cx.set_global(crate::Projects::default());
            gpui_kit::open_window(WindowOptions { window_bounds: Some(WindowBounds::centered(None, size(px(1000.), px(650.)), cx)), ..Default::default() }, cx,
                |window, cx| cx.new(|cx| {
                    let mut app = KitApp::new(project, window, cx);
                    app.indexes.stop_watching();
                    app
                })).unwrap()
        });
        cx.run_until_parked();
        let (editor, original_left) = cx.update_window(window, |_, window, cx| {
            let editor = view.update(cx, |app, cx| {
                let file = FileRef::workspace(app.index().unwrap().file_by_path(Path::new("App.kt")).unwrap());
                let at = app.ensure_tab(file, window, cx).unwrap();
                app.mark_tab_active(at);
                let editor = app.active_tab().unwrap().editor.clone();
                editor.focus_handle(cx).focus(window, cx);
                editor
            });
            window.render_frame(cx);
            let state = editor.read(cx);
            let row = state.row_bounds(0).unwrap();
            let y = row.center().y;
            let points = (-6..100).map(|x| point(row.left() + px(x as f32), y)).collect::<Vec<_>>();
            let target = |column| *points.iter().find(|&&p| matches!(state.hit_test(p).map(|h| h.area), Some(InputHitArea::Gutter { column: c, .. }) if c == column)).expect("gutter target");
            let margin = point(state.range_to_bounds(&(0..0)).unwrap().left() - px(3.), state.row_bounds(1).unwrap().center().y);
            assert!(matches!(state.hit_test(margin).map(|h| h.area), Some(InputHitArea::Gutter { column: None, .. })));
            for column in [None, Some(GutterColumn::LineNumbers), Some(GutterColumn::FoldIcons)] {
                let p = target(column);
                assert!(is_blame_gutter(state.hit_test(p)), "right-click in gutter column {column:?}");
            }
            let left = state.range_to_bounds(&(0..0)).unwrap().left();
            assert!(!is_blame_gutter(state.hit_test(point(left + px(10.), y))));
            // The real editor must also register clicks in the otherwise empty
            // margin, not merely report that it belongs to the gutter.
            #[cfg(target_os = "macos")]
            {
                window.dispatch_event(MouseMoveEvent { position: margin, pressed_button: None, modifiers: Default::default() }.to_platform_input(), cx);
                window.render_frame(cx);
                window.dispatch_event(MouseDownEvent { position: margin, button: MouseButton::Right, modifiers: Default::default(), click_count: 1, first_mouse: false }.to_platform_input(), cx);
                window.render_frame(cx);
                assert_eq!(view.read(cx).pending_gutter_menu.as_ref().map(|(_, p)| *p), Some(margin));
                assert_eq!(editor.read(cx).cursor_position().line, 1);
                window.dispatch_event(MouseUpEvent { position: margin, button: MouseButton::Right, modifiers: Default::default(), click_count: 1 }.to_platform_input(), cx);
                window.render_frame(cx);
                assert!(view.read(cx).pending_gutter_menu.is_none());
            }
            // The native menu dispatches this same action when Git blame is chosen.
            window.dispatch_action(Box::new(ToggleBlame), cx);
            (editor, left)
        }).unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let tab = view.read(cx).active_tab().unwrap();
            let authors = tab.blame.authors.as_ref().expect("blame loaded").clone();
            let columns = tab.blame.measured.borrow().as_ref().unwrap().1;
            assert!(columns.width < px(208.), "short authors should make a compact column: {columns:?}");
            assert_eq!(authors[0].name.as_ref(), "Alice");
            assert_eq!(authors[1].name.as_ref(), "Bob");
            let today = Local::now().date_naive();
            assert!(authors[0].date.unwrap() < authors[1].date.unwrap());
            assert_eq!(authors[1].date, Some(today));
            assert_ne!(authors[0].background(today, cx), authors[1].background(today, cx));
            let mut recent_alice = authors[0].clone();
            recent_alice.date = Some(today);
            assert_eq!(authors[0].background(today, cx).h, recent_alice.background(today, cx).h);
            assert_ne!(authors[0].background(today, cx).l, recent_alice.background(today, cx).l);
            let assert_row = |row: usize, window: &Window, cx: &App| {
                let row_bounds = editor.read(cx).row_bounds(row).expect("visible row");
                let scale = window.scale_factor();
                let expected = Bounds::new(row_bounds.origin, size(columns.width, editor.read(cx).line_height().unwrap())).scale(scale);
                assert!(window.painted_quads().iter().any(|q| q.background == authors[row].background(today, cx).into() && q.bounds == expected), "missing author background at row {row}: {expected:?}");
            };
            let extra = editor.read(cx).range_to_bounds(&(0..0)).unwrap().left() - original_left - columns.width;
            // GPUI adds its own small gap between the decoration strip and the line numbers.
            assert!(extra >= px(0.) && extra <= px(4.));
            assert_row(0, window, cx);
            assert_row(1, window, cx);
            let row = editor.read(cx).row_bounds(0).unwrap();
            assert!(is_blame_gutter(editor.read(cx).hit_test(point(row.left() + px(12.), row.center().y))));

            // Font changes must resize both the reserved gutter and its painted content.
            let font_size = cx.theme().mono_font_size;
            Theme::update(cx, |theme| theme.mono_font_size = px(16.));
            window.render_frame(cx);
            let resized = view.read(cx).active_tab().unwrap().blame.measured.borrow().as_ref().unwrap().1;
            if font_size < px(16.) { assert!(resized.width > columns.width); }
            Theme::update(cx, |theme| theme.mono_font_size = font_size);
            window.render_frame(cx);
            assert_eq!(view.read(cx).active_tab().unwrap().blame.measured.borrow().as_ref().unwrap().1, columns);

            editor.update(cx, |state, cx| {
                state.apply_highlighter_fold_candidates(vec![FoldRange::new(0, 3)], cx);
                state.set_folded(0, true, cx);
            });
            window.render_frame(cx);
            assert!(editor.read(cx).row_bounds(1).is_none());
            assert_row(0, window, cx);
            assert_row(4, window, cx);

            editor.update(cx, |state, cx| state.set_scroll_offset(point(px(0.), px(-500.)), cx));
            window.render_frame(cx);
            let row = editor.read(cx).visible_row_range().unwrap().start + 1;
            assert!(row > 4);
            assert_row(row, window, cx);
            assert_eq!(view.read(cx).active_tab().unwrap().blame.measured.borrow().as_ref().unwrap().1, columns);

            view.update(cx, |app, cx| {
                let file = FileRef::workspace(app.index().unwrap().file_by_path(Path::new("Other.kt")).unwrap());
                let at = app.ensure_tab(file, window, cx).unwrap();
                app.mark_tab_active(at);
                assert!(!app.active_tab().unwrap().blame.visible());
                app.mark_tab_active(0);
                assert!(app.active_tab().unwrap().blame.visible());
                app.toggle_blame(&ToggleBlame, window, cx);
                assert!(!app.active_tab().unwrap().blame.visible());
            });
            editor.update(cx, |state, cx| state.set_scroll_offset(point(px(0.), px(0.)), cx));
            window.render_frame(cx);
            assert_eq!(editor.read(cx).range_to_bounds(&(0..0)).unwrap().left(), original_left);
            window.remove_window();
        }).unwrap();
        // Drop the app (and its filesystem watcher) before touching the fixture again.
        drop(view);
        cx.run_until_parked();
        _ = std::fs::remove_dir_all(&directory);
    }
}
