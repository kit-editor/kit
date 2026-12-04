//! The left rail and the full-window settings page (Codex style).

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

pub const RAIL_W: Pixels = px(52.);
const NAV_W: Pixels = px(232.);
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
    ("Zijbalk", "⌘1"),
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
            crate::themes::Catalog::reload(cx);
            self.appearance.notice = None;
            self.settings.apply(window, cx);
            self.appearance.sync(&self.settings, window, cx);
        }
        self.settings_open = open;
        cx.notify();
    }

    pub(super) fn update_settings(&mut self, window: &mut Window, cx: &mut Context<Self>, f: impl FnOnce(&mut crate::settings::Settings)) {
        // Start from the file: another window may have saved since this one loaded it.
        self.settings = crate::settings::Settings::load();
        f(&mut self.settings);
        self.settings.save();
        self.settings.apply(window, cx);
        self.appearance.sync(&self.settings, window, cx);
        cx.notify();
    }

    /// Narrow icon rail on the far left; the gear at the bottom opens settings.
    pub(super) fn render_rail(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let files_on = self.sidebar_open && !self.settings_open;
        let settings_on = self.settings_open;
        let theme = cx.theme();
        let rail_button = |id: &'static str, icon: Lucide, on: bool| {
            Button::new(id).ghost().icon(Icon::new(icon)).selected(on)
        };
        // The top strip under the traffic lights has no divider: the toolbar line runs across
        // it, and the rail's own border starts below.
        let strip = self
            .drag_region("rail-bar")
            .h(TOOLBAR_H)
            .w_full()
            .flex_none()
            .when(!self.settings_open, |d| d.border_b_1().border_color(theme.border));
        let rail = v_flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .items_center()
            .pt_2()
            .border_r_1()
            .border_color(theme.border)
            .child(
                v_flex()
                    .gap_1()
                    .child(
                        rail_button("rail-files", Lucide::FolderTree, files_on)
                            .tooltip_with_action("Bestanden", &ToggleSidebar, None)
                            .on_click(cx.listener(|this, _, _, cx| {
                                if this.settings_open {
                                    this.settings_open = false;
                                    this.sidebar_open = true;
                                } else {
                                    this.sidebar_open = !this.sidebar_open;
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        rail_button("rail-search", Lucide::Search, false)
                            .tooltip_with_action("Ga naar class", &GoToClass, None)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.settings_open = false;
                                this.open_palette(Mode::Class, window, cx);
                            })),
                    )
                    .child(
                        rail_button("rail-recent", Lucide::Clock, false)
                            .tooltip_with_action("Recente bestanden", &RecentFiles, None)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.settings_open = false;
                                this.open_palette(Mode::Recent, window, cx);
                            })),
                    ),
            )
            .child(div().flex_1())
            .child(
                div().pb_3().child(
                    rail_button("rail-settings", Lucide::Settings, settings_on)
                        .tooltip_with_action("Instellingen", &OpenSettings, None)
                        .on_click(cx.listener(|this, _, window, cx| this.show_settings(!this.settings_open, window, cx))),
                ),
            );
        v_flex()
            .w(RAIL_W)
            .flex_none()
            .h_full()
            .relative()
            .overflow_hidden()
            .bg(theme.sidebar)
            .children(crate::backdrop::glass(point(px(0.), px(0.)), window, cx))
            .child(strip)
            .child(rail)
    }

    pub(super) fn render_settings(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let nav = self.render_settings_nav(window, cx);
        let page = match self.settings_page {
            SettingsPage::Appearance => self.render_appearance(cx).into_any_element(),
            SettingsPage::Projects => self.render_projects(cx).into_any_element(),
            SettingsPage::Shortcuts => self.render_shortcuts(cx).into_any_element(),
        };
        let theme = cx.theme();
        h_flex()
            .size_full()
            .child(nav)
            .child(
                v_flex()
                    .flex_1()
                    .h_full()
                    .bg(theme.background)
                    .child(self.drag_region("settings-bar").h(TOOLBAR_H).w_full().flex_none())
                    .child(
                        div()
                            .id("settings-scroll")
                            .flex_1()
                            .overflow_y_scroll()
                            .child(div().w_full().flex().justify_center().px_8().pb_16().child(div().w_full().max_w(CONTENT_MAX_W).child(page))),
                    ),
            )
    }

    fn render_settings_nav(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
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
                    this.settings_page = target;
                    cx.notify();
                }))
        };
        let appearance = item("nav-appearance", Lucide::SunMoon, "Weergave", SettingsPage::Appearance, cx);
        let projects = item("nav-projects", Lucide::FolderGit2, "Projecten", SettingsPage::Projects, cx);
        let shortcuts = item("nav-shortcuts", Lucide::Keyboard, "Sneltoetsen", SettingsPage::Shortcuts, cx);
        let theme = cx.theme();
        v_flex()
            .w(NAV_W)
            .flex_none()
            .h_full()
            .relative()
            .overflow_hidden()
            .bg(theme.sidebar)
            .border_r_1()
            .border_color(theme.border)
            .children(crate::backdrop::glass(point(RAIL_W, px(0.)), window, cx))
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
            .child(
                div().p_2().child(
                    h_flex()
                        .id("settings-back")
                        .h(px(30.))
                        .px_2()
                        .gap_2()
                        .rounded(theme.radius)
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .cursor_pointer()
                        .hover(|s| s.bg(theme.list_hover))
                        .child(Icon::new(Lucide::ArrowLeft).small())
                        .child(div().flex_1().child("Terug naar code"))
                        .child(div().text_xs().child("esc"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.settings_open = false;
                            cx.notify();
                        })),
                ),
            )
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
                                this.update_settings(window, cx, |s| *s = crate::settings::Settings { tweaks: std::mem::take(&mut s.tweaks), ..Default::default() })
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

    fn render_shortcuts(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let mut list = v_flex();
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
            .child(Self::page_header("Sneltoetsen", "IntelliJ-toetsen (macOS); aanpassen komt later", cx))
            .child(list)
    }
}
