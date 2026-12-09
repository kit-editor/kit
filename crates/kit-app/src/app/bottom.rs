//! The panel under the code, as in IntelliJ: a tab for each thing it shows (usages, review
//! notes, what was sent), each closable on its own, a ▾ menu to open them again, and one
//! toolbar button that shows or hides the whole panel.

use super::*;
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::Icon;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum BottomTab {
    Results,
    Review,
    History,
    Processes,
}

impl BottomTab {
    /// What the ▾ menu offers, in this order.
    const ALL: [BottomTab; 4] = [Self::Results, Self::Review, Self::History, Self::Processes];

    fn label(self) -> &'static str {
        match self {
            Self::Results => t("Results"),
            Self::Review => "Review",
            Self::History => "History",
            Self::Processes => t("Processes"),
        }
    }

    fn icon(self) -> Icon {
        match self {
            Self::Results => Icon::new(IconName::Search),
            Self::Review => Icon::new(Lucide::MessageSquareText),
            Self::History => Icon::new(Lucide::RotateCcwClock),
            Self::Processes => Icon::new(Lucide::Activity),
        }
    }
}

/// Shown or hidden, the open tabs in order, and the one in front.
#[derive(Debug)]
pub(super) struct BottomPanel {
    pub(super) open: bool,
    tabs: Vec<BottomTab>,
    active: Option<BottomTab>,
}

impl Default for BottomPanel {
    fn default() -> Self {
        Self { open: false, tabs: BottomTab::ALL.to_vec(), active: Some(BottomTab::Review) }
    }
}

impl BottomPanel {
    /// The tab in front of a shown panel.
    pub(super) fn active(&self) -> Option<BottomTab> {
        if self.open { self.active } else { None }
    }

    pub(super) fn showing(&self, tab: BottomTab) -> bool {
        self.active() == Some(tab)
    }

    /// Open `tab`, again if it was closed, and bring it to the front.
    pub(super) fn show(&mut self, tab: BottomTab) {
        if !self.tabs.contains(&tab) {
            self.tabs.push(tab);
        }
        self.active = Some(tab);
        self.open = true;
    }

    /// A tab's shortcut: hide the panel when that tab is in front, show it otherwise.
    pub(super) fn toggle(&mut self, tab: BottomTab) {
        if self.showing(tab) {
            self.open = false;
        } else {
            self.show(tab);
        }
    }

    /// Close one tab; the one right of it, or else left of it, comes to the front. The panel
    /// stays up, empty after its last tab.
    pub(super) fn close(&mut self, tab: BottomTab) {
        let Some(ix) = self.tabs.iter().position(|t| *t == tab) else { return };
        self.tabs.remove(ix);
        if self.active == Some(tab) {
            self.active = self.tabs.get(ix).or_else(|| self.tabs.get(ix.wrapping_sub(1))).copied();
        }
    }
}

/// What a tab puts in the panel: a note beside the tabs, buttons on the right, and its body.
pub(super) struct TabParts {
    pub(super) info: Option<AnyElement>,
    pub(super) actions: Option<AnyElement>,
    pub(super) body: AnyElement,
}

impl KitApp {
    /// The toolbar button: show or hide the panel as it was.
    pub(super) fn toggle_bottom_panel(&mut self, cx: &mut Context<Self>) {
        self.bottom.open = !self.bottom.open;
        self.bottom_changed(cx);
    }

    pub(super) fn toggle_results(&mut self, _: &ToggleResults, _: &mut Window, cx: &mut Context<Self>) {
        self.bottom.toggle(BottomTab::Results);
        self.bottom_changed(cx);
    }

    pub(super) fn toggle_review(&mut self, _: &ToggleReview, _: &mut Window, cx: &mut Context<Self>) {
        self.bottom.toggle(BottomTab::Review);
        self.bottom_changed(cx);
    }

    pub(super) fn show_bottom_tab(&mut self, tab: BottomTab, cx: &mut Context<Self>) {
        self.bottom.show(tab);
        self.bottom_changed(cx);
    }

    fn close_bottom_tab(&mut self, tab: BottomTab, cx: &mut Context<Self>) {
        self.bottom.close(tab);
        self.bottom_changed(cx);
    }

    fn bottom_changed(&mut self, cx: &mut Context<Self>) {
        self.review_panel.picker_open = false;
        if self.bottom.showing(BottomTab::Review) {
            // Have the threads ready by the time the robot is clicked.
            self.refresh_threads(annotations::THREADS_FRESH, cx);
        }
        self.update_process_polling(cx);
        cx.notify();
    }

    pub(super) fn render_bottom_panel(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        if !self.bottom.open {
            return None;
        }
        let parts = match self.bottom.active {
            Some(BottomTab::Results) => self.results_parts(cx),
            Some(BottomTab::Review) => self.review_parts(false, cx),
            Some(BottomTab::History) => self.review_parts(true, cx),
            Some(BottomTab::Processes) => self.process_parts(cx),
            None => TabParts {
                info: None,
                actions: None,
                body: v_flex()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(t("No tabs open. Open one via ▾."))
                    .into_any_element(),
            },
        };
        let tabs: Vec<Stateful<Div>> = self.bottom.tabs.iter().map(|tab| self.render_bottom_tab(*tab, cx)).collect();
        let owner = cx.entity().downgrade();
        let menu = Button::new("bottom-tabs-menu").ghost().xsmall().icon(IconName::ChevronDown).tooltip(t("Open tab")).dropdown_menu(move |mut menu, _, cx| {
            let open: Vec<BottomTab> = owner.upgrade().map(|app| app.read(cx).bottom.tabs.clone()).unwrap_or_default();
            for tab in BottomTab::ALL {
                let owner = owner.clone();
                menu = menu.item(PopupMenuItem::new(tab.label()).icon(tab.icon()).disabled(open.contains(&tab)).on_click(move |_, _, cx| {
                    _ = owner.update(cx, |this, cx| this.show_bottom_tab(tab, cx));
                }));
            }
            menu
        });
        let theme = cx.theme();
        Some(
            v_flex()
                .size_full()
                .bg(theme.sidebar)
                .child(
                    h_flex()
                        .h(px(32.))
                        .flex_none()
                        .pr_2()
                        .gap_2()
                        .border_b_1()
                        .border_color(theme.border)
                        .child(h_flex().h_full().children(tabs))
                        .child(menu)
                        .children(parts.info.map(|info| div().pl_1().text_xs().text_color(theme.muted_foreground).child(info)))
                        .child(div().flex_1())
                        .children(parts.actions),
                )
                .child(parts.body),
        )
    }

    /// A tab like a terminal tab: icon and name, and on hover a cross that closes the tab.
    fn render_bottom_tab(&self, tab: BottomTab, cx: &mut Context<Self>) -> Stateful<Div> {
        let theme = cx.theme();
        let (muted, fg, active_bg, hover) = (theme.muted_foreground, theme.foreground, theme.secondary_active, theme.list_hover);
        let active = self.bottom.active == Some(tab);
        let group: SharedString = format!("bottom-tab-{}", tab.label()).into();
        let close = div()
            .id(("bottom-tab-close", tab as usize))
            .flex_none()
            .size(px(16.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(4.))
            .text_color(muted)
            .invisible()
            .group_hover(group.clone(), |s| s.visible())
            .hover(|s| s.bg(hover).text_color(fg))
            .tooltip(|window, cx| gpui_kit::component::tooltip::Tooltip::new(t("Close tab")).build(window, cx))
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.close_bottom_tab(tab, cx);
            }))
            .child(Icon::new(Lucide::X).size(px(12.)));
        h_flex()
            .id(("bottom-tab", tab as usize))
            .group(group)
            .h_full()
            .pl_3()
            .pr_1p5()
            .gap_1p5()
            .border_r_1()
            .border_color(theme.border)
            .text_sm()
            .cursor_pointer()
            .when(active, |d| d.bg(active_bg).text_color(fg))
            .when(!active, |d| d.text_color(muted).hover(|s| s.bg(hover)))
            .on_click(cx.listener(move |this, _, _, cx| this.show_bottom_tab(tab, cx)))
            .child(tab.icon().size(px(14.)))
            .child(tab.label())
            .child(close)
    }
}

#[cfg(test)]
mod tests {
    use super::BottomPanel;
    use super::BottomTab::*;

    #[test]
    fn a_tab_shortcut_shows_its_tab_or_hides_the_panel() {
        let mut p = BottomPanel::default();
        p.toggle(Results);
        assert_eq!(p.active(), Some(Results));
        p.toggle(Review);
        assert_eq!(p.active(), Some(Review), "another tab comes to the front");
        p.toggle(Review);
        assert_eq!(p.active(), None, "the tab in front hides the panel");
    }

    #[test]
    fn closing_tabs_keeps_the_panel_and_the_menu_brings_them_back() {
        let mut p = BottomPanel::default();
        p.show(Review);
        p.close(Review);
        assert_eq!((p.open, p.active()), (true, Some(History)), "the right neighbour comes forward");
        p.close(History);
        assert_eq!(p.active(), Some(Processes));
        p.close(Processes);
        assert_eq!(p.active(), Some(Results), "or else the left one");
        p.close(Results);
        assert_eq!((p.open, p.active(), p.tabs.len()), (true, None, 0), "empty, still shown");
        p.show(History);
        p.show(Review);
        assert_eq!((p.tabs.clone(), p.active()), (vec![History, Review], Some(Review)), "reopened at the end");
    }
}
