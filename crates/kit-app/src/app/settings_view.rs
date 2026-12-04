//! Sidebar navigation and the full-window settings page.

use super::*;
use crate::settings::{ColorMode, FONT_SIZES};
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::Icon;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum SettingsPage {
    #[default]
    Appearance,
    Projects,
    Shortcuts,
}

const CONTENT_MAX_W: Pixels = px(728.);

const SHORTCUTS: &[(&str, &str)] = &[
    ("Ga naar class", "⌘O  ·  ⌘N"),
    ("Ga naar bestand", "⌘⇧O  ·  ⌘⇧N"),
    ("Ga naar symbool", "⌥⌘O"),
    ("Recente bestanden", "⌘E  ·  ⌘⇧E"),
    ("Ga naar definitie", "⌘B  ·  ⌘-klik"),
    ("Implementaties", "⌥⌘B"),
    ("Find usages", "⌥F7"),
    ("Terug / vooruit", "⌘[  ·  ⌘]  ·  muisknoppen"),
    ("Tab sluiten", "⌘W  ·  middelklik"),
    ("Volgende / vorige tab", "⌘⇧]  ·  ⌘⇧["),
    ("Resultatenpaneel", "⌘3"),
    ("Instellingen", "⌘,"),
    ("Paneel of instellingen sluiten", "esc"),
];

impl KitApp {
    pub(super) fn open_settings(&mut self, _: &OpenSettings, window: &mut Window, cx: &mut Context<Self>) {
        self.show_settings(true, window, cx);
    }

    /// Opening re-reads the themes folder, so hand-edited or dropped-in themes show up.
    fn show_settings(&mut self, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        if open && !self.settings_open {
            self.sidebar_open = true;
            self.replace_settings(Settings::load(), cx);
            crate::themes::Catalog::reload(cx);
            self.appearance.notice = None;
            self.settings.apply(window, cx);
            self.appearance.sync(&self.settings, window, cx);
        }
        self.shortcut_recorder = None;
        self.shortcut_notice = None;
        self.settings_open = open;
        cx.notify();
    }

    pub(super) fn update_settings(&mut self, window: &mut Window, cx: &mut Context<Self>, f: impl FnOnce(&mut crate::settings::Settings)) {
        // Start from the file: another window may have saved since this one loaded it.
        let mut settings = Settings::load();
        f(&mut settings);
        settings.save();
        self.replace_settings(settings, cx);
        self.settings.apply(window, cx);
        self.appearance.sync(&self.settings, window, cx);
        cx.notify();
    }

    pub(super) fn replace_settings(&mut self, settings: Settings, cx: &mut Context<Self>) {
        let before = self.settings.workspace_index(&self.project).map(|i| &self.settings.workspaces[i]);
        let after = settings.workspace_index(&self.project).map(|i| &settings.workspaces[i]);
        let regroup = before.is_some() != after.is_some();
        let changed = before != after || self.settings.folder_rules(&self.project) != settings.folder_rules(&self.project);
        self.settings = settings;
        if regroup { self.rebuild_tree(cx); } else if changed { self.refresh_visible_tree(cx); }
        cx.notify();
    }

    pub(super) fn sidebar_footer(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        h_flex()
            .flex_none()
            .px_3()
            .py_2()
            .gap_1()
            .child(
                Button::new("sidebar-code")
                    .ghost()
                    .icon(Icon::new(Lucide::Code))
                    .selected(!self.settings_open && !self.version_control)
                    .tooltip("Code")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.version_control = false;
                        this.show_settings(false, window, cx);
                    })),
            )
            .child(
                Button::new("sidebar-git")
                    .ghost()
                    .icon(Icon::new(Lucide::GitPullRequest))
                    .selected(!self.settings_open && self.version_control)
                    .tooltip("Versiebeheer")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.version_control = true;
                        this.show_settings(false, window, cx);
                    })),
            )
            .child(div().flex_1())
            .child(
                Button::new("sidebar-settings")
                    .ghost()
                    .icon(Icon::new(Lucide::Settings))
                    .selected(self.settings_open)
                    .tooltip_with_action("Instellingen", &OpenSettings, None)
                    .on_click(cx.listener(|this, _, window, cx| this.show_settings(true, window, cx))),
            )
    }

    pub(super) fn render_version_control(&self, cx: &App) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let section = |name| div().mt_5().mb_1().font_weight(FontWeight::SEMIBOLD).child(name);
        let file = |name, status, color| h_flex().gap_2().py_1()
            .child(Icon::new(Lucide::Code).small().text_color(theme.muted_foreground))
            .child(div().flex_1().truncate().child(name))
            .child(div().text_xs().text_color(color).child(status));
        v_flex().px_3().text_sm()
            .child(div().font_weight(FontWeight::SEMIBOLD).child("Versiebeheer"))
            .child(div().text_xs().text_color(theme.muted_foreground).child("Voorbeeld met fictieve Git-gegevens"))
            .child(section("Wijzigingen"))
            .child(file("Settings.kt", "M", theme.warning))
            .child(file("SettingsTest.kt", "A", theme.success))
            .child(section("Geschiedenis"))
            .child(h_flex().gap_2()
                .child(Icon::new(Lucide::GitCommitHorizontal).small().text_color(theme.primary))
                .child(div().truncate().child("Voeg instellingen toe")))
    }

    pub(super) fn render_settings(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let nav = (!self.sidebar_open).then(|| self.render_nav_buttons(false, window, cx));
        let page = match self.settings_page {
            SettingsPage::Appearance => self.render_appearance(cx).into_any_element(),
            SettingsPage::Projects => self.render_projects(cx).into_any_element(),
            SettingsPage::Shortcuts => self.render_shortcuts(cx).into_any_element(),
        };
        let theme = cx.theme();
        v_flex()
            .size_full()
            .bg(theme.background)
            .child(self.drag_region("settings-bar").h(TOOLBAR_H).w_full().flex_none().flex().items_center().children(nav))
            .child(div().id("settings-scroll").flex_1().overflow_y_scroll()
                .child(div().w_full().flex().justify_center().px_8().pb_16().child(div().w_full().max_w(CONTENT_MAX_W).child(page))))
    }

    pub(super) fn render_settings_nav(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let page = self.settings_page;
        let item = |id: &'static str, icon: Lucide, label: &'static str, target: SettingsPage, cx: &mut Context<Self>| {
            let selected = page == target;
            let theme = cx.theme();
            h_flex()
                .id(id)
                .h(px(30.))
                .px_2()
                .gap_2()
                .rounded(theme.radius)
                .text_sm()
                .cursor_pointer()
                .when(selected, |d| d.bg(theme.list_active))
                .when(!selected, |d| d.hover(|s| s.bg(theme.list_hover)))
                .child(Icon::new(icon).small().text_color(theme.muted_foreground))
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.shortcut_recorder = None;
                    this.shortcut_notice = None;
                    this.settings_page = target;
                    cx.notify();
                }))
        };
        let appearance = item("nav-appearance", Lucide::SunMoon, "Weergave", SettingsPage::Appearance, cx);
        let projects = item("nav-projects", Lucide::FolderGit2, "Projecten", SettingsPage::Projects, cx);
        let shortcuts = item("nav-shortcuts", Lucide::Keyboard, "Sneltoetsen", SettingsPage::Shortcuts, cx);
        let theme = cx.theme();
        v_flex()
            .size_full()
            .relative()
            .overflow_hidden()
            .bg(theme.sidebar)
            .children(crate::backdrop::glass(point(px(0.), px(0.)), window, cx))
            .child(self.drag_region("settings-nav-bar").h(TOOLBAR_H).w_full().flex_none())
            .child(div().px_4().pb_3().text_lg().font_weight(FontWeight::SEMIBOLD).child("Instellingen"))
            .child(
                v_flex()
                    .px_2()
                    .gap_0p5()
                    .child(div().px_2().pt_2().pb_1().text_sm().text_color(theme.muted_foreground).child("App"))
                    .child(appearance)
                    .child(projects)
                    .child(shortcuts),
            )
            .child(div().flex_1())
            .child(self.sidebar_footer(cx))
    }

    pub(super) fn page_header(title: &'static str, subtitle: &'static str, cx: &App) -> impl IntoElement + use<> {
        v_flex()
            .pt_10()
            .pb_8()
            .gap_1()
            .child(div().text_2xl().font_weight(FontWeight::MEDIUM).child(title))
            .child(div().text_sm().text_color(cx.theme().muted_foreground).child(subtitle))
    }

    /// One settings row: title + description left, control right, hairline on top.
    pub(super) fn row<E: IntoElement>(title: &'static str, description: &'static str, control: E, cx: &App) -> impl IntoElement + use<E> {
        let theme = cx.theme();
        h_flex()
            .items_center()
            .when(description.is_empty(), |d| d.py_2p5())
            .when(!description.is_empty(), |d| d.py_3())
            .gap_6()
            .border_t_1()
            .border_color(theme.border)
            .child(
                v_flex()
                    .flex_1()
                    .gap_0p5()
                    .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(title))
                    .when(!description.is_empty(), |d| d.child(div().text_sm().text_color(theme.muted_foreground).child(description))),
            )
            .child(control)
    }

    fn render_appearance(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let mode = self.settings.color_mode;
        let size = self.settings.code_font_size as i32;
        let cards = h_flex()
            .gap_3()
            .child(self.mode_card(ColorMode::System, "Systeem", mode, cx))
            .child(self.mode_card(ColorMode::Light, "Licht", mode, cx))
            .child(self.mode_card(ColorMode::Dark, "Donker", mode, cx));
        let stepper = {
            let theme = cx.theme();
            h_flex()
                .gap_1()
                .items_center()
                .border_1()
                .border_color(theme.border)
                .rounded_full()
                .px_1()
                .child(
                    Button::new("font-smaller")
                        .ghost()
                        .xsmall()
                        .icon(Icon::new(Lucide::Minus))
                        .disabled(size <= *FONT_SIZES.start())
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.update_settings(window, cx, |s| s.code_font_size = (s.code_font_size - 1.).max(*FONT_SIZES.start() as f32))
                        })),
                )
                .child(div().w(px(28.)).text_center().text_sm().child(size.to_string()))
                .child(
                    Button::new("font-larger")
                        .ghost()
                        .xsmall()
                        .icon(Icon::new(Lucide::Plus))
                        .disabled(size >= *FONT_SIZES.end())
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.update_settings(window, cx, |s| s.code_font_size = (s.code_font_size + 1.).min(*FONT_SIZES.end() as f32))
                        })),
                )
        };
        let themes = self.render_themes(cx);
        let customize = self.render_customize(cx);
        let files = self.render_theme_files(cx);
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let border = theme.border;
        v_flex()
            .child(Self::page_header("Weergave", "Thema, kleuren, achtergrond en lettergrootte", cx))
            .child(div().pb_3().text_sm().font_weight(FontWeight::MEDIUM).child("Stijl"))
            .child(Self::row("Kleurmodus", "Licht of donker, of volg je systeeminstelling", cards, cx))
            .child(Self::row("Lettergrootte code", "Grootte van de code in de editor", stepper, cx))
            .child(themes)
            .child(customize)
            .child(files)
            .child(
                h_flex()
                    .mt_6()
                    .py_3()
                    .border_t_1()
                    .border_b_1()
                    .border_color(border)
                    .text_sm()
                    .text_color(muted)
                    .child(div().flex_1())
                    .child(
                        div()
                            .id("reset-appearance")
                            .cursor_pointer()
                            .hover(|s| s.text_color(theme.foreground))
                            .child("Standaard herstellen")
                            .on_click(cx.listener(|this, _, window, cx| {
                                // Per-theme tweaks have their own reset links; keep them.
                                this.update_settings(window, cx, |s| {
                                    let defaults = Settings::default();
                                    s.color_mode = defaults.color_mode;
                                    s.code_font_size = defaults.code_font_size;
                                    s.light_theme = None;
                                    s.dark_theme = None;
                                })
                            })),
                    ),
            )
    }

    /// A miniature window in light, dark or split (system) colours.
    fn mode_card(&self, value: ColorMode, label: &'static str, current: ColorMode, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let selected = value == current;
        let theme = cx.theme();
        let ring = if selected { theme.primary } else { theme.border };
        let mini = |dark: bool| {
            let (bg, side, line, accent) = if dark {
                (rgb(0x1E1E22), rgb(0x2B2B31), rgb(0x55585F), rgb(0x4C8DFF))
            } else {
                (rgb(0xFFFFFF), rgb(0xEEEEF1), rgb(0xC9CCD3), rgb(0x2F6FEB))
            };
            h_flex()
                .flex_1()
                .h_full()
                .bg(bg)
                .child(v_flex().w(px(14.)).h_full().bg(side).p(px(3.)).gap(px(3.)).child(div().h(px(3.)).w_full().rounded_sm().bg(line)))
                .child(
                    v_flex()
                        .flex_1()
                        .p(px(6.))
                        .gap(px(4.))
                        .child(div().h(px(3.)).w(px(28.)).rounded_sm().bg(line))
                        .child(div().h(px(3.)).w(px(20.)).rounded_sm().bg(accent))
                        .child(div().h(px(3.)).w(px(24.)).rounded_sm().bg(line))
                        .child(div().h(px(3.)).w(px(16.)).rounded_sm().bg(accent)),
                )
        };
        let preview = match value {
            ColorMode::System => h_flex().size_full().child(mini(false)).child(mini(true)),
            ColorMode::Light => h_flex().size_full().child(mini(false)),
            ColorMode::Dark => h_flex().size_full().child(mini(true)),
        };
        v_flex()
            .id(SharedString::from(format!("mode-{label}")))
            .items_center()
            .gap_1()
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, window, cx| this.update_settings(window, cx, |s| s.color_mode = value)))
            .child(
                div()
                    .w(px(84.))
                    .h(px(58.))
                    .rounded(px(10.))
                    .border_2()
                    .border_color(ring)
                    .p(px(2.))
                    .child(div().size_full().rounded(px(7.)).overflow_hidden().child(preview)),
            )
            .child(div().text_xs().text_color(if selected { theme.foreground } else { theme.muted_foreground }).child(label))
    }

    fn record_sidebar_shortcut(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.shortcut_notice = None;
        if self.shortcut_recorder.take().is_none() {
            let owner = cx.weak_entity();
            let id = window.window_handle().window_id();
            self.shortcut_recorder = Some(cx.intercept_keystrokes(move |event, window, cx| {
                if window.window_handle().window_id() != id {
                    return;
                }
                _ = owner.update(cx, |this, cx| {
                    if !this.settings_open || this.settings_page != SettingsPage::Shortcuts {
                        this.shortcut_recorder = None;
                        return;
                    }
                    cx.stop_propagation();
                    let key = &event.keystroke;
                    if key.is_modifier_key() {
                        return;
                    }
                    if key.key == "escape" {
                        this.shortcut_recorder = None;
                        this.shortcut_notice = None;
                    } else if !(key.modifiers.platform || key.modifiers.control || key.modifiers.alt) {
                        this.shortcut_notice = Some("Gebruik ⌘, ⌃ of ⌥ in je combinatie.");
                    } else if cx.key_bindings().borrow().all_bindings_for_input(std::slice::from_ref(key))
                        .iter().any(|b| !b.action().as_any().is::<ToggleSidebar>())
                        && !key.should_match(&KeybindingKeystroke::from_keystroke(Keystroke::parse("cmd-s").unwrap()))
                    {
                        this.shortcut_notice = Some("Deze combinatie is al in gebruik.");
                    } else {
                        let binding = key.unparse(cx.platform_info().os);
                        this.shortcut_recorder = None;
                        this.shortcut_notice = None;
                        crate::bind_sidebar(&binding, cx);
                        this.update_settings(window, cx, |s| s.sidebar_shortcut = binding);
                    }
                    cx.notify();
                });
            }));
        }
        cx.notify();
    }

    fn render_shortcuts(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let recording = self.shortcut_recorder.is_some();
        let label = if recording {
            "Druk een combinatie…".to_string()
        } else {
            cx.key_bindings().borrow().bindings().rev()
                .find(|b| b.action().as_any().is::<ToggleSidebar>())
                .map(|b| b.keystrokes()[0].display(cx.platform_info().os).to_string())
                .unwrap_or_default()
        };
        let change = Button::new("sidebar-shortcut").small().outline().label(label)
            .on_click(cx.listener(|this, _, window, cx| this.record_sidebar_shortcut(window, cx)));
        let note = self.shortcut_notice.unwrap_or(if recording { "Esc om te annuleren" } else { "Klik om de combinatie te wijzigen" });
        let mut list = v_flex().child(Self::row("Zijbalk", note, change, cx));
        for (label, keys) in SHORTCUTS {
            list = list.child(Self::row(
                label,
                "",
                div()
                    .px_2()
                    .py_0p5()
                    .rounded(theme.radius)
                    .bg(theme.muted)
                    .text_sm()
                    .font_family(theme.mono_font_family.clone())
                    .child(*keys),
                cx,
            ));
        }
        v_flex()
            .child(Self::page_header("Sneltoetsen", "Toetscombinaties voor Kit op macOS", cx))
            .child(list)
    }
}
