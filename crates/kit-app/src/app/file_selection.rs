//! Multi-selection in the file sidebar. TreeState still owns one primary row for
//! keyboard navigation and context menus, while stable IDs identify the whole selection.
use super::*;
use std::collections::HashSet;

#[derive(Clone, Default)]
pub(super) struct FileSelection {
    pub(super) ids: HashSet<SharedString>,
    anchor: Option<SharedString>,
}

impl FileSelection {
    fn click(&mut self, visible: &[SharedString], target: &SharedString, range: bool, additive: bool) -> Option<SharedString> {
        if range {
            let end = visible.iter().position(|id| id == target)?;
            let start = self.anchor.as_ref().and_then(|anchor| visible.iter().position(|id| id == anchor)).unwrap_or(end);
            if !additive { self.ids.clear(); }
            self.ids.extend(visible[start.min(end)..=start.max(end)].iter().cloned());
            self.anchor = Some(visible[start].clone());
        } else {
            if !self.ids.remove(target) { self.ids.insert(target.clone()); }
        }
        let primary = if self.ids.contains(target) { Some(target.clone()) }
            else { visible.iter().rev().find(|id| self.ids.contains(*id)).cloned() };
        if !range { self.anchor = primary.clone(); }
        primary
    }

    fn retain_visible(&mut self, visible: &[SharedString]) {
        let visible: HashSet<_> = visible.iter().collect();
        self.ids.retain(|id| visible.contains(id));
        if self.anchor.as_ref().is_some_and(|anchor| !visible.contains(anchor)) { self.anchor = None; }
    }
}

impl KitApp {
    pub(super) fn visible_file_trees(&self) -> impl Iterator<Item = &Entity<TreeState>> {
        self.sections.iter().filter(|section| !section.collapsed()).map(|section| &section.tree)
            .chain(self.sections.is_empty().then_some(&self.tree_state))
    }

    fn visible_file_ids(&self, cx: &App) -> Vec<SharedString> {
        self.visible_file_trees().flat_map(|tree| {
            let state = tree.read(cx);
            (0..).map_while(|ix| state.entry(ix)).filter(|entry| !entry.is_disabled()).map(|entry| entry.item().id.clone())
        }).collect()
    }

    pub(super) fn clear_file_selection(&mut self, cx: &mut Context<Self>) {
        if self.file_selection.take().is_some() { cx.notify(); }
    }

    pub(super) fn extend_file_selection(&mut self, id: &SharedString, range: bool, additive: bool, clicked_tree: &Entity<TreeState>, window: &mut Window, cx: &mut Context<Self>) {
        let visible = self.visible_file_ids(cx);
        if !visible.contains(id) { return; }
        let mut selection = self.file_selection.take().unwrap_or_else(|| {
            let anchor = self.selected_file_tree(cx).and_then(|tree| tree.read(cx).selected_item()).map(|item| item.id.clone());
            FileSelection { ids: anchor.iter().cloned().collect(), anchor }
        });
        let primary = selection.click(&visible, id, range, additive);
        self.file_selection = Some(selection);
        let focus = self.set_file_primary(primary.as_ref(), cx).unwrap_or_else(|| clicked_tree.clone());
        focus.update(cx, |tree, cx| tree.focus(window, cx));
        cx.notify();
    }

    fn set_file_primary(&self, id: Option<&SharedString>, cx: &mut Context<Self>) -> Option<Entity<TreeState>> {
        let mut primary = None;
        for tree in self.visible_file_trees() {
            let ix = id.and_then(|id| tree.read(cx).index_of(id));
            if ix.is_some() { primary = Some(tree.clone()); }
            if tree.read(cx).selected_index() != ix { tree.update(cx, |state, cx| state.set_selected_index(ix, cx)); }
        }
        primary
    }

    /// Index refreshes and sorting must preserve selections by ID, never by row index.
    pub(super) fn reconcile_file_selection(&mut self, cx: &mut Context<Self>) {
        let Some(mut selection) = self.file_selection.take() else { return; };
        let visible = self.visible_file_ids(cx);
        selection.retain_visible(&visible);
        let primary = self.selected_file_tree(cx).and_then(|tree| tree.read(cx).selected_item()).map(|item| item.id.clone());
        if !primary.as_ref().is_some_and(|id| selection.ids.contains(id)) {
            self.set_file_primary(visible.iter().find(|id| selection.ids.contains(*id)), cx);
        }
        self.file_selection = Some(selection);
    }

    pub(super) fn selected_folder_ids(&self, cx: &App) -> HashSet<SharedString> {
        let Some(selection) = &self.file_selection else {
            return self.selected_file_tree(cx).and_then(|tree| tree.read(cx).selected_entry())
                .filter(|entry| entry.is_folder()).map(|entry| entry.item().id.clone()).into_iter().collect();
        };
        self.visible_file_trees().flat_map(|tree| {
            let state = tree.read(cx);
            (0..).map_while(|ix| state.entry(ix))
                .filter(|entry| entry.is_folder() && selection.ids.contains(&entry.item().id)).map(|entry| entry.item().id.clone())
        }).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn command_click_toggles_multiple_rows_without_relying_on_row_indexes() {
        let visible = ["a", "b", "c", "d"].map(SharedString::from);
        let [a, b, c, _] = &visible;
        let mut selection = FileSelection { ids: HashSet::from([a.clone()]), anchor: Some(a.clone()) };
        assert_eq!(selection.click(&visible, c, false, true), Some(c.clone()));
        assert_eq!(selection.ids, HashSet::from([a.clone(), c.clone()]));
        assert_eq!(selection.click(&visible, a, false, true), Some(c.clone()));
        assert_eq!(selection.ids, HashSet::from([c.clone()]));
        selection.click(&visible, c, false, true);
        assert!(selection.ids.is_empty());
        selection.click(&visible, b, false, true);
        assert_eq!(selection.ids, HashSet::from([b.clone()]));
    }

    #[::core::prelude::v1::test]
    fn shift_click_selects_visible_range_from_a_fixed_anchor_in_either_direction() {
        let visible = ["group-a/repo", "group-a/file", "group-b/repo", "group-b/folder"].map(SharedString::from);
        let [a, b, c, d] = &visible;
        let mut selection = FileSelection { ids: HashSet::from([c.clone()]), anchor: Some(c.clone()) };
        selection.click(&visible, a, true, false);
        assert_eq!(selection.ids, HashSet::from([a.clone(), b.clone(), c.clone()]));
        selection.click(&visible, d, true, false);
        assert_eq!(selection.ids, HashSet::from([c.clone(), d.clone()]));
        selection.retain_visible(&[a.clone(), d.clone()]);
        assert_eq!(selection.ids, HashSet::from([d.clone()]));
        assert!(selection.anchor.is_none());
    }
}
