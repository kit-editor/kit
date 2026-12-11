//! Settings › Weergave: fonts, theme choice, per-theme colours and background picture, theme files.

use super::*;
use crate::settings::{Backdrop, ColorRole, Settings};
use crate::themes::{self, Catalog};
use gpui_kit::component::color_picker::{ColorPicker, ColorPickerEvent, ColorPickerState};
use gpui_kit::component::searchable_list::{SearchableGroup, SearchableListItem, SearchableVec};
use gpui_kit::component::select::{Select, SelectEvent, SelectState};
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState};
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::{Theme, ThemeConfig, ThemeMode};

/// The live controls of the "Aanpassen" section; they always show the active theme.
pub(super) struct AppearanceControls {
    editor_bg: Entity<ColorPickerState>,
    accent: Entity<ColorPickerState>,
    code: Entity<SliderState>,
    panels: Entity<SliderState>,
    /// Result of the last import, shown under the theme-files row.
    pub notice: Option<(SharedString, bool)>,
    /// Made when Settings first opens: listing the installed fonts takes a moment.
    fonts: Option<FontPickers>,
    /// The themes tab picked, and the mode that was active then. A mode change brings the
    /// tab back to the active mode.
    pub theme_tab: Option<(ThemeMode, ThemeMode)>,
    _subscriptions: Vec<Subscription>,
}

struct FontPickers {
    ui: Entity<SelectState<SearchableVec<FontChoice>>>,
    code: Entity<SelectState<SearchableVec<SearchableGroup<FontChoice>>>>,
    _subscriptions: [Subscription; 2],
}

/// A font family in a picker; the empty family stands for the default.
#[derive(Clone)]
struct FontChoice {
    label: SharedString,
    family: SharedString,
}

impl FontChoice {
    fn default_font() -> Self {
        Self { label: t("Default").into(), family: SharedString::default() }
    }

    fn family(name: &str) -> Self {
        Self { label: SharedString::from(name.to_string()), family: SharedString::from(name.to_string()) }
    }
}

impl SearchableListItem for FontChoice {
    type Value = SharedString;

    fn title(&self) -> SharedString {
        self.label.clone()
    }

    fn value(&self) -> &SharedString {
        &self.family
    }
}

/// Whether a family is most likely monospaced, judged by its name: checking the glyphs would
/// load every installed font.
fn looks_monospaced(name: &str) -> bool {
    const HINTS: [&str; 14] =
        ["mono", "code", "courier", "consol", "menlo", "monaco", "fixed", "terminal", "andale", "iosevka", "inconsolata", "pragmata", "hack", "typewriter"];
    let name = name.to_lowercase();
    HINTS.iter().any(|h| name.contains(h))
}

impl AppearanceControls {
    pub fn new(window: &mut Window, cx: &mut Context<KitApp>) -> Self {
        let editor_bg = cx.new(|cx| ColorPickerState::new(window, cx));
        let accent = cx.new(|cx| ColorPickerState::new(window, cx));
        let percent = || SliderState::new().min(0.).max(100.).step(1.);
        let code = cx.new(|_| percent());
        let panels = cx.new(|_| percent());
        let color = |role: ColorRole| {
            move |this: &mut KitApp, _: &Entity<ColorPickerState>, e: &ColorPickerEvent, window: &mut Window, cx: &mut Context<KitApp>| {
                let ColorPickerEvent::Change(c) = e;
                let hex = c.map(themes::hex);
                this.edit_active_tweaks(window, cx, |t| t.set_color(role, hex));
            }
        };
        let slider = |this: &mut KitApp, _: &Entity<SliderState>, e: &SliderEvent, window: &mut Window, cx: &mut Context<KitApp>| {
            let (code, panels) = this.appearance.slider_values(cx);
            match e {
                SliderEvent::Change(_) => crate::backdrop::set_visibility(code, panels, cx),
                SliderEvent::Release(_) => {
                    let current = this.settings.backdrop(&KitApp::active_theme_name(cx));
                    this.edit_active_tweaks(window, cx, |t| {
                        if let Some(b) = current {
                            t.backdrop = Some(Backdrop { code, panels, ..b });
                        }
                    })
                }
            }
        };
        let subscriptions = vec![
            cx.subscribe_in(&editor_bg, window, color(ColorRole::EditorBackground)),
            cx.subscribe_in(&accent, window, color(ColorRole::Accent)),
            cx.subscribe_in(&code, window, slider),
            cx.subscribe_in(&panels, window, slider),
        ];
        Self { editor_bg, accent, code, panels, notice: None, fonts: None, theme_tab: None, _subscriptions: subscriptions }
    }

    fn slider_values(&self, cx: &App) -> (f32, f32) {
        (self.code.read(cx).value().start() / 100., self.panels.read(cx).value().start() / 100.)
    }

    /// Show the active theme's colours and picture settings.
    pub fn sync(&self, settings: &Settings, window: &mut Window, cx: &mut App) {
        let theme = cx.theme();
        let editor = match crate::backdrop::active(cx) {
            Some(a) => a.base,
            None => theme.highlight_theme.style.editor_background.unwrap_or(theme.background),
        };
        let accent = theme.primary;
        let backdrop = settings.backdrop(theme.theme_name()).unwrap_or_default();
        self.editor_bg.update(cx, |s, cx| s.set_value(editor, window, cx));
        self.accent.update(cx, |s, cx| s.set_value(accent, window, cx));
        self.code.update(cx, |s, cx| s.set_value(backdrop.code * 100., window, cx));
        self.panels.update(cx, |s, cx| s.set_value(backdrop.panels * 100., window, cx));
        if let Some(fonts) = &self.fonts {
            // A font this machine lacks shows as the default, which is what it renders in.
            let shown = |name: &Option<String>| {
                let name = name.clone().unwrap_or_default();
                SharedString::from(if crate::settings::installed_fonts(cx).contains(&name) { name } else { String::new() })
            };
            let (ui, code) = (shown(&settings.ui_font), shown(&settings.code_font));
            fonts.ui.update(cx, |s, cx| s.set_selected_value(&ui, window, cx));
            fonts.code.update(cx, |s, cx| s.set_selected_value(&code, window, cx));
        }
    }
}

impl KitApp {
    /// Make the font pickers, the first time Settings opens.
    pub(super) fn load_font_pickers(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.appearance.fonts.is_some() {
            return;
        }
        let installed = crate::settings::installed_fonts(cx);
        let mut ui_items = vec![FontChoice::default_font()];
        ui_items.extend(installed.iter().map(|n| FontChoice::family(n)));
        let (mono, other): (Vec<&String>, Vec<&String>) = installed.iter().partition(|n| looks_monospaced(n));
        let code_items = vec![
            SearchableGroup::new(t("Monospace")).item(FontChoice::default_font()).items(mono.into_iter().map(|n| FontChoice::family(n))),
            SearchableGroup::new(t("Other fonts")).items(other.into_iter().map(|n| FontChoice::family(n))),
        ];
        let ui = cx.new(|cx| SelectState::new(SearchableVec::new(ui_items), None, window, cx).searchable(true));
        let code = cx.new(|cx| SelectState::new(SearchableVec::new(code_items), None, window, cx).searchable(true));
        let chosen = |family: &Option<SharedString>| family.as_ref().filter(|f| !f.is_empty()).map(|f| f.to_string());
        let subscriptions = [
            cx.subscribe_in(&ui, window, move |this, _, e: &SelectEvent<_>, window, cx| {
                let SelectEvent::Confirm(family) = e;
                let family = chosen(family);
                this.update_settings(window, cx, |s| s.ui_font = family);
            }),
            cx.subscribe_in(&code, window, move |this, _, e: &SelectEvent<_>, window, cx| {
                let SelectEvent::Confirm(family) = e;
                let family = chosen(family);
                this.update_settings(window, cx, |s| s.code_font = family);
            }),
        ];
        self.appearance.fonts = Some(FontPickers { ui, code, _subscriptions: subscriptions });
    }

    fn active_theme_name(cx: &App) -> String {
        Theme::global(cx).theme_name().to_string()
    }

    fn edit_active_tweaks(&mut self, window: &mut Window, cx: &mut Context<Self>, f: impl FnOnce(&mut crate::settings::Tweaks)) {
        let name = Self::active_theme_name(cx);
        self.update_settings(window, cx, |s| s.edit_tweaks(&name, f));
    }

    fn pick_theme(&mut self, theme: &ThemeConfig, window: &mut Window, cx: &mut Context<Self>) {
        let (name, mode) = (theme.name.to_string(), theme.mode);
        self.update_settings(window, cx, |s| {
            if mode.is_dark() {
                s.dark_theme = Some(name);
            } else {
                s.light_theme = Some(name);
            }
            // Picking a theme of the other mode should show it, unless the system decides.
            if s.color_mode != ColorMode::System {
                s.color_mode = if mode.is_dark() { ColorMode::Dark } else { ColorMode::Light };
            }
        });
    }

    fn choose_backdrop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some(t("Choose image").into()) });
        cx.spawn_in(window, async move |this, cx| {
            let Some(src) = picked.await.ok().and_then(|r| r.ok()).flatten().and_then(|p| p.into_iter().next()) else { return };
            _ = this.update_in(cx, |this, window, cx| match keep_copy(&src) {
                Ok(image) => {
                    let old = this.settings.backdrop(&Self::active_theme_name(cx)).unwrap_or_default();
                    this.edit_active_tweaks(window, cx, |t| {
                        t.backdrop = Some(Backdrop { image, ..old });
                        t.no_backdrop = false;
                    })
                }
                Err(e) => {
                    this.appearance.notice = Some((tf!("Image not loaded: {e}", e = e).into(), true));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn import_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: true, prompt: Some(t("Import").into()) });
        cx.spawn_in(window, async move |this, cx| {
            let Some(files) = picked.await.ok().and_then(|r| r.ok()).flatten() else { return };
            _ = this.update_in(cx, |this, window, cx| {
                let mut names = Vec::new();
                let mut failed = Vec::new();
                for f in &files {
                    match themes::import(f) {
                        Ok(n) => names.extend(n),
                        Err(e) => failed.push(format!("{}: {e}", f.file_name().unwrap_or_default().to_string_lossy())),
                    }
                }
                Catalog::reload(cx);
                this.settings.apply(window, cx);
                this.appearance.notice = Some(if failed.is_empty() {
                    (tf!("Imported: {names}", names = names.join(", ")).into(), false)
                } else {
                    (tf!("Not imported: {names}", names = failed.join("; ")).into(), true)
                });
                cx.notify();
            });
        })
        .detach();
    }

    /// The themes tab shown: the active mode's, unless another was picked since that mode came on.
    fn theme_tab(&self, cx: &App) -> ThemeMode {
        let active = cx.theme().mode;
        match self.appearance.theme_tab {
            Some((picked, when)) if when == active => picked,
            _ => active,
        }
    }

    pub(super) fn render_themes(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let tab = self.theme_tab(cx);
        let active = cx.theme().mode;
        let ui = cx.theme();
        let (primary, muted, border) = (ui.primary, ui.muted_foreground, ui.border);
        // The mode Kit shows now carries a dot, so the tabs say which themes are in use.
        let mode_tab = |label: &'static str, mode: ThemeMode| {
            // Small and quiet: accent on the selected tab, muted like its label otherwise.
            let color = if mode == tab { primary.opacity(0.9) } else { muted.opacity(0.7) };
            let dot = (mode == active).then(|| div().flex_none().size(px(4.)).rounded_full().bg(color));
            // Inside the tab's own box, so the selected tab's fill takes in the dot.
            Tab::new().aria_label(label).child(h_flex().gap(px(5.)).items_center().children(dot).child(label))
        };
        let tabs = TabBar::new("theme-modes")
            .segmented()
            .small()
            .selected_index(if tab.is_dark() { 1 } else { 0 })
            .child(mode_tab(t("Light"), ThemeMode::Light))
            .child(mode_tab(t("Dark"), ThemeMode::Dark))
            .on_click(cx.listener(move |this, ix: &usize, _, cx| {
                let picked = if *ix == 1 { ThemeMode::Dark } else { ThemeMode::Light };
                this.appearance.theme_tab = Some((picked, cx.theme().mode));
                cx.notify();
            }));
        v_flex()
            .child(
                h_flex()
                    .pt_8()
                    .pb_3()
                    .items_center()
                    .child(div().flex_1().text_sm().font_weight(FontWeight::MEDIUM).child(t("Themes")))
                    .child(tabs),
            )
            .child(div().py_3().border_t_1().border_color(border).child(self.theme_grid(tab, cx)))
    }

    fn theme_grid(&self, mode: ThemeMode, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let catalog = Catalog::global(cx);
        let current = catalog.get(self.settings.theme_name(mode), mode).name.clone();
        let themes: Vec<Rc<ThemeConfig>> = catalog.themes(mode).cloned().collect();
        let mut grid = h_flex().flex_wrap().gap_3();
        for theme in themes {
            grid = grid.child(self.theme_card(theme.clone(), theme.name == current, cx));
        }
        grid
    }

    /// A thumbnail of a code view in the theme's colours, with its name below.
    fn theme_card(&self, theme: Rc<ThemeConfig>, selected: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let ui = cx.theme();
        let ring = if selected { ui.primary } else { ui.border };
        let label_color = if selected { ui.foreground } else { ui.muted_foreground };
        let catalog = Catalog::global(cx);
        let thumb = catalog.preview(&theme.name).map(|p| {
            let line = |w: f32, c: Hsla| div().h(px(3.)).w(px(w)).rounded_sm().bg(c);
            h_flex()
                .size_full()
                .bg(p.editor)
                .child(v_flex().w(px(16.)).h_full().bg(p.panel).p(px(3.)).gap(px(3.)).child(line(10., p.text.opacity(0.5))))
                .child(
                    v_flex()
                        .flex_1()
                        .p(px(6.))
                        .gap(px(4.))
                        .child(h_flex().gap(px(3.)).child(line(14., p.ink[0])).child(line(22., p.ink[2])))
                        .child(h_flex().gap(px(3.)).pl(px(6.)).child(line(12., p.ink[0])).child(line(26., p.ink[1])))
                        .child(h_flex().gap(px(3.)).pl(px(6.)).child(line(18., p.ink[3])).child(line(10., p.text)))
                        .child(h_flex().gap(px(3.)).child(line(8., p.text)).child(line(20., p.ink[1]))),
                )
        });
        let name = theme.name.clone();
        v_flex()
            .id(SharedString::from(format!("theme-{name}")))
            .w(px(112.))
            .gap_1()
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, window, cx| this.pick_theme(&theme, window, cx)))
            .child(
                div()
                    .w_full()
                    .h(px(64.))
                    .rounded(px(10.))
                    .border_2()
                    .border_color(ring)
                    .p(px(2.))
                    .child(div().size_full().rounded(px(7.)).overflow_hidden().children(thumb)),
            )
            .child(div().text_xs().truncate().text_color(label_color).child(name))
    }

    pub(super) fn render_customize(&self, cx: &mut Context<Self>) -> AnyElement {
        let tab = self.theme_tab(cx);
        if tab != cx.theme().mode {
            let (label, mode) = if tab.is_dark() { (t("Switch to dark mode"), ColorMode::Dark) } else { (t("Switch to light mode"), ColorMode::Light) };
            let switch = Button::new("customize-switch-mode")
                .outline()
                .small()
                .label(label)
                .on_click(cx.listener(move |this, _, window, cx| this.update_settings(window, cx, |s| s.color_mode = mode)));
            let text = if tab.is_dark() { t("Dark themes can be customized while dark mode is on") } else { t("Light themes can be customized while light mode is on") };
            return v_flex().child(Self::section(t("Customize"), cx)).child(Self::row(text, "", switch, cx)).into_any_element();
        }
        let name = Self::active_theme_name(cx);
        let tweaks = self.settings.tweaks(&name).cloned().unwrap_or_default();
        let ui = cx.theme();
        let editor = self.appearance.editor_bg.read(cx).value().unwrap_or(ui.background);
        // Nearby shades: a light theme with a slightly darker code view, and the like.
        let shades = [-0.12, -0.08, -0.05, -0.03, 0.03, 0.06].map(|d| Hsla { l: (editor.l + d).clamp(0., 1.), ..editor }).to_vec();
        let reset = |id: &'static str, role: ColorRole, cx: &mut Context<Self>| {
            tweaks.color(role).map(|_| {
                Self::link(id, t("Reset"), cx).on_click(cx.listener(move |this, _, window, cx| this.edit_active_tweaks(window, cx, |t| t.set_color(role, None))))
            })
        };
        let editor_control = h_flex()
            .gap_3()
            .items_center()
            .children(reset("reset-editor-bg", ColorRole::EditorBackground, cx))
            .child(ColorPicker::new(&self.appearance.editor_bg).featured_colors(shades).anchor(Anchor::TopRight));
        let accent_control = h_flex()
            .gap_3()
            .items_center()
            .children(reset("reset-accent", ColorRole::Accent, cx))
            .child(ColorPicker::new(&self.appearance.accent).anchor(Anchor::TopRight));

        let picture = self.settings.backdrop(&name).map(|b| b.image.file_name().unwrap_or_default().to_string_lossy().to_string());
        let shipped = crate::backdrop::shipped(&name).is_some();
        let picture_control = h_flex()
            .gap_2()
            .items_center()
            .when_some(picture.clone(), |d, file| d.child(div().max_w(px(180.)).truncate().text_sm().text_color(cx.theme().muted_foreground).child(file)))
            .when(picture.is_some(), |d| {
                d.child(
                    Button::new("backdrop-remove")
                        .ghost()
                        .small()
                        .icon(IconName::Close)
                        .tooltip(t("Remove image"))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.edit_active_tweaks(window, cx, |t| {
                                t.backdrop = None;
                                t.no_backdrop = shipped;
                            })
                        })),
                )
            })
            .child(
                Button::new("backdrop-choose")
                    .outline()
                    .small()
                    .label(if picture.is_some() { t("Other…") } else { t("Choose image…") })
                    .on_click(cx.listener(|this, _, window, cx| this.choose_backdrop(window, cx))),
            );
        let slider = |state: &Entity<SliderState>| div().w(px(200.)).child(Slider::new(state));

        v_flex()
            .child(Self::section_with(t("Customize"), tf!("Only for {name}", name = name), cx))
            .child(Self::row(t("Code background"), t("Color behind the code"), editor_control, cx))
            .child(Self::row(t("Accent color"), t("Selection, cursor, links and buttons"), accent_control, cx))
            .child(Self::row(t("Background image"), t("Dimmed behind the code, blurred behind the sidebar"), picture_control, cx))
            .when(picture.is_some(), |d| {
                d.child(Self::row(t("Visible behind code"), t("Keep it low so the code stays readable"), slider(&self.appearance.code), cx))
                    .child(Self::row(t("Visible behind sidebar"), "", slider(&self.appearance.panels), cx))
            })
            .into_any_element()
    }

    /// Interface and code font, the code size, and a line of code to judge them by.
    pub(super) fn render_fonts(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        use crate::settings::{FONT_SIZES, UI_FONT_SIZES};
        let ui_size = self.size_stepper("ui-font", self.settings.ui_font_size, UI_FONT_SIZES, |s| &mut s.ui_font_size, cx);
        let code_size = self.size_stepper("code-font", self.settings.code_font_size, FONT_SIZES, |s| &mut s.code_font_size, cx);
        let picker = |select: Option<AnyElement>| div().w(px(200.)).children(select);
        let fonts = self.appearance.fonts.as_ref();
        let ui_picker = fonts.map(|f| Select::new(&f.ui).small().placeholder(t("Default")).menu_width(px(260.)).into_any_element());
        let code_picker = fonts.map(|f| Select::new(&f.code).small().placeholder(t("Default")).menu_width(px(260.)).into_any_element());
        let ui_control = h_flex().gap_3().items_center().child(picker(ui_picker)).child(ui_size);
        let code_control = h_flex().gap_3().items_center().child(picker(code_picker)).child(code_size);

        let theme = cx.theme();
        let catalog = Catalog::global(cx);
        let p = catalog.preview(theme.theme_name());
        let (bg, text) = p.map(|p| (p.editor, p.text)).unwrap_or((theme.background, theme.foreground));
        let ink = p.map(|p| p.ink).unwrap_or([theme.primary; 4]);
        let span = |s: &'static str, c: Hsla| div().text_color(c).child(s);
        let sample = h_flex()
            .flex_wrap()
            .child(span("fun ", ink[0]))
            .child(span("greet", ink[2]))
            .child(span("(name: ", text))
            .child(span("String", ink[3]))
            .child(span(") = ", text))
            .child(span("\"Hello, $name 0O 1lI {}[]\"", ink[1]));
        let preview = div()
            .mt_1()
            .mb_3()
            .px_3()
            .py_2()
            .rounded(theme.radius)
            .border_1()
            .border_color(theme.border)
            .bg(bg)
            .font_family(theme.mono_font_family.clone())
            .text_size(theme.mono_font_size)
            .child(sample);

        v_flex()
            .child(Self::section(t("Fonts"), cx))
            .child(Self::row(t("Interface font"), t("Everything outside the code"), ui_control, cx))
            .child(Self::row(t("Code font"), t("Code, diffs and file paths"), code_control, cx))
            .child(preview)
    }

    pub(super) fn render_theme_files(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let errors: Vec<String> = Catalog::global(cx)
            .errors
            .iter()
            .map(|(p, e)| format!("{}: {e}", p.file_name().unwrap_or_default().to_string_lossy()))
            .collect();
        let buttons = h_flex()
            .gap_2()
            .child(Button::new("themes-folder").ghost().small().label(t("Open folder")).on_click(cx.listener(|_, _, _, cx| {
                if let Some(dir) = themes::user_dir() {
                    _ = std::fs::create_dir_all(&dir);
                    cx.open_with_system(&dir);
                }
            })))
            .child(Button::new("themes-import").outline().small().label(t("Import…")).on_click(cx.listener(|this, _, window, cx| this.import_theme(window, cx))));
        let ui = cx.theme();
        let (muted, danger) = (ui.muted_foreground, ui.danger);
        let notice = self.appearance.notice.clone();
        v_flex()
            .child(Self::section(t("Theme files"), cx))
            .child(Self::row(t("Import theme"), t("GPUI Kit or Zed theme (.json); Kit puts it in your themes folder"), buttons, cx))
            .when_some(notice, |d, (msg, bad)| d.child(div().pb_2().text_sm().text_color(if bad { danger } else { muted }).child(msg)))
            .children(errors.into_iter().map(move |e| div().pb_1().text_sm().text_color(danger).child(tf!("Not loaded: {e}", e = e))))
    }

    fn section(title: &'static str, cx: &App) -> impl IntoElement + use<> {
        Self::section_with(title, String::new(), cx)
    }

    fn section_with(title: &'static str, note: String, cx: &App) -> impl IntoElement + use<> {
        h_flex()
            .pt_8()
            .pb_3()
            .gap_2()
            .items_baseline()
            .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(title))
            .when(!note.is_empty(), |d| d.child(div().text_xs().text_color(cx.theme().muted_foreground).child(note)))
    }

    fn link(id: &'static str, label: &'static str, cx: &App) -> Stateful<Div> {
        let ui = cx.theme();
        let fg = ui.foreground;
        div().id(id).text_sm().text_color(ui.muted_foreground).cursor_pointer().hover(move |s| s.text_color(fg)).child(label)
    }
}

/// Copy the picture into Kit's own folder, so moving or deleting the original keeps it.
fn keep_copy(src: &Path) -> Result<PathBuf, String> {
    image::image_dimensions(src).map_err(|e| e.to_string())?;
    let dir = crate::backdrop::dir().ok_or(t("no home folder"))?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let dst = dir.join(src.file_name().ok_or(t("no file name"))?);
    if dst != src {
        std::fs::copy(src, &dst).map_err(|e| e.to_string())?;
    }
    Ok(dst)
}
