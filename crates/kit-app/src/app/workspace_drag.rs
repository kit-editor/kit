//! Shared drag gestures and insertion feedback for the tree and workspace editor.
use super::*;
use crate::workspace_order::{Placement, WorkspaceRow};

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Surface { Sidebar, Editor }

#[derive(Clone)]
pub(super) struct RowDrag {
    owner: WeakEntity<KitApp>,
    surface: Surface,
    row: WorkspaceRow,
    label: SharedString,
    hover: Rc<RefCell<Option<(WorkspaceRow, Placement)>>>,
}

impl Render for RowDrag {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div().px_2().py_1().rounded(cx.theme().radius).bg(cx.theme().popover)
            .text_sm().text_color(cx.theme().foreground).child(self.label.clone())
    }
}

impl RowDrag {
    pub fn new(owner: WeakEntity<KitApp>, surface: Surface, row: WorkspaceRow, label: SharedString) -> Self {
        Self { owner, surface, row, label, hover: Rc::default() }
    }

    pub fn source<T: StatefulInteractiveElement>(&self, element: T) -> T {
        element.on_drag(self.clone(), |drag, _, _, cx| cx.new(|_| drag.clone()))
    }

    pub fn target<T: InteractiveElement>(self, element: T, nested: bool) -> T {
        let target = self.row.clone();
        let owner = self.owner.clone();
        let surface = self.surface;
        let marker = target.clone();
        let destination = target.clone();
        element.on_drag_move(move |event: &DragMoveEvent<RowDrag>, window, cx| {
            let drag = event.drag(cx);
            if drag.owner != owner || drag.surface != surface || drag.row == target || !event.bounds.contains(&event.event.position)
                || (nested && matches!(drag.row, WorkspaceRow::Group(_))) { return; }
            let y = (event.event.position.y - event.bounds.origin.y) / event.bounds.size.height;
            let into_group = matches!(target, WorkspaceRow::Group(_)) && matches!(drag.row, WorkspaceRow::Repo(_));
            let placement = if into_group && (0.25..0.75).contains(&y) { Placement::Inside }
                else if y < 0.5 { Placement::Before } else { Placement::After };
            let mut hover = drag.hover.borrow_mut();
            if !hover.as_ref().is_some_and(|(r, p)| r == &target && *p == placement) {
                *hover = Some((target.clone(), placement));
                window.refresh();
            }
        }).drag_over::<RowDrag>(move |style, drag, _, cx| {
            let hover = drag.hover.borrow();
            match hover.as_ref().filter(|(r, _)| r == &marker).map(|(_, p)| p) {
                Some(Placement::Before) => style.border_t_2().border_color(cx.theme().primary),
                Some(Placement::After) => style.border_b_2().border_color(cx.theme().primary),
                Some(Placement::Inside) => style.bg(cx.theme().tokens.drop_target),
                None => style,
            }
        }).on_drop(move |drag: &RowDrag, _, cx| {
            if drag.owner != self.owner || drag.surface != surface { return; }
            let Some((_, placement)) = drag.hover.borrow().clone().filter(|(r, _)| r == &destination) else { return };
            _ = self.owner.update(cx, |this, cx| match surface {
                Surface::Editor => {
                    if let Some(draft) = &mut this.workspace_draft {
                        draft.layout.move_row(&drag.row, &destination, placement);
                        cx.notify();
                    }
                }
                Surface::Sidebar => {
                    let mut settings = Settings::load();
                    if let Some(i) = settings.workspace_index(&this.project)
                        && settings.workspaces[i].move_row(&drag.row, &destination, placement) {
                        settings.save();
                        this.replace_settings(settings, cx);
                    }
                }
            });
        })
    }
}
