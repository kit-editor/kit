//! What the code tabs and the diff tabs share, as in IntelliJ: a right-click menu
//! (close this, others, all, to the left or right) and dragging a tab to reorder.

use super::*;
use gpui_kit::component::menu::ContextMenuExt as _;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum CloseScope {
    This,
    Others,
    All,
    Left,
    Right,
}

impl CloseScope {
    const MENU: [(CloseScope, &'static str); 5] = [
        (CloseScope::This, n("Close")),
        (CloseScope::Others, n("Close other tabs")),
        (CloseScope::All, n("Close all tabs")),
        (CloseScope::Left, n("Close tabs to the left")),
        (CloseScope::Right, n("Close tabs to the right")),
    ];

    /// Whether tab `i` goes when the menu was opened on tab `ix`.
    pub(super) fn closes(self, i: usize, ix: usize) -> bool {
        match self {
            CloseScope::This => i == ix,
            CloseScope::Others => i != ix,
            CloseScope::All => true,
            CloseScope::Left => i < ix,
            CloseScope::Right => i > ix,
        }
    }
}

/// A tab being dragged to another place in its strip.
#[derive(Clone)]
pub(super) struct TabDrag {
    ix: usize,
    label: SharedString,
}

impl Render for TabDrag {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        div().px_2p5().py_1().rounded(px(7.)).bg(theme.popover).border_1().border_color(theme.border).text_sm().text_color(theme.foreground).child(self.label.clone())
    }
}

/// Move the item at `from` to `to`, keeping `active` on the same item.
pub(super) fn move_item<T>(items: &mut Vec<T>, active: &mut Option<usize>, from: usize, to: usize) {
    if from == to || from >= items.len() || to >= items.len() {
        return;
    }
    let item = items.remove(from);
    items.insert(to, item);
    *active = active.map(|a| match a {
        a if a == from => to,
        a if from < a && a <= to => a - 1,
        a if to <= a && a < from => a + 1,
        a => a,
    });
}

impl KitApp {
    /// The menu and drag-and-drop for tab `ix` in the shared strip.
    pub(super) fn tab_behaviour(&self, tab: Stateful<Div>, ix: usize, count: usize, label: SharedString, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let primary = cx.theme().primary;
        let owner = cx.entity().downgrade();
        tab.on_drag(TabDrag { ix, label }, |drag, _, _, cx| cx.new(|_| drag.clone()))
            .drag_over::<TabDrag>(move |style, drag, _, _| match drag {
                d if d.ix == ix => style,
                // The tab lands where this one is: before it coming from the right.
                d if d.ix > ix => style.border_l_2().border_color(primary),
                _ => style.border_r_2().border_color(primary),
            })
            .on_drop(cx.listener(move |this, drag: &TabDrag, _, cx| {
                move_item(&mut this.tabs, &mut this.active, drag.ix, ix);
                cx.notify();
            }))
            .test_support()
            .context_menu(move |mut menu, _, _| {
                for (scope, label) in CloseScope::MENU {
                    let owner = owner.clone();
                    let none = !(0..count).any(|i| scope.closes(i, ix));
                    if scope == CloseScope::All {
                        menu = menu.separator();
                    }
                    menu = menu.item(PopupMenuItem::new(t(label)).disabled(none).on_click(move |_, window, cx| {
                        _ = owner.update(cx, |this, cx| this.close_tabs(|i| scope.closes(i, ix), window, cx));
                    }));
                }
                menu
            })
    }


}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn a_moved_tab_keeps_the_active_one_active() {
        let order = |from, to, active| {
            let mut v = vec!['a', 'b', 'c', 'd'];
            let mut a = Some(active);
            move_item(&mut v, &mut a, from, to);
            let s: String = v.into_iter().collect();
            let on = a.and_then(|a| s.chars().nth(a));
            (s, on)
        };
        assert_eq!(order(0, 2, 0), ("bcad".into(), Some('a')), "the active tab itself moves");
        assert_eq!(order(0, 2, 1), ("bcad".into(), Some('b')));
        assert_eq!(order(3, 1, 1), ("adbc".into(), Some('b')));
        assert_eq!(order(3, 1, 0), ("adbc".into(), Some('a')));
        assert_eq!(order(1, 9, 1), ("abcd".into(), Some('b')), "out of range: nothing");
    }

    #[::core::prelude::v1::test]
    fn the_menu_closes_what_it_says() {
        let closed = |scope: CloseScope| (0..5).filter(|i| scope.closes(*i, 2)).collect::<Vec<_>>();
        assert_eq!(closed(CloseScope::This), [2]);
        assert_eq!(closed(CloseScope::Others), [0, 1, 3, 4]);
        assert_eq!(closed(CloseScope::All), [0, 1, 2, 3, 4]);
        assert_eq!(closed(CloseScope::Left), [0, 1]);
        assert_eq!(closed(CloseScope::Right), [3, 4]);
    }
}
