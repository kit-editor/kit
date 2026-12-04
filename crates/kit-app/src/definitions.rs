//! Cmd-hover / Cmd-click: feeds kit-index resolutions into the editor's LSP hooks.

use gpui_kit::component::input::{DefinitionProvider, Point, Rope, RopeExt};
use gpui_kit::*;
use kit_index::{FileCtx, Index, Resolution};
use std::cell::RefCell;
use std::rc::Rc;
use std::str::FromStr;
use std::sync::Arc;

/// What the provider needs to resolve a symbol in the open file.
#[derive(Default)]
pub struct Shared {
    pub index: Option<Arc<Index>>,
    pub current: Option<FileCtx>,
}

impl Shared {
    /// Resolve at a 0-based row / byte column of the open file.
    pub fn resolve(&self, row: u32, col: u32) -> Option<Resolution> {
        self.index.as_ref()?.resolve_at(self.current.as_ref()?, row, col)
    }
}

pub struct KitDefinitions(pub Rc<RefCell<Shared>>);

/// URI handed to the editor for a navigable symbol; `show_document` turns it back into a
/// (row, byte column) origin and lets the app do the real navigation (other files, pickers).
pub fn origin_uri(row: u32, col: u32) -> lsp_types::Uri {
    lsp_types::Uri::from_str(&format!("kit://origin/{row}/{col}")).expect("valid uri")
}

pub fn parse_origin(uri: &lsp_types::Uri) -> Option<(u32, u32)> {
    let s = uri.as_str().strip_prefix("kit://origin/")?;
    let (r, c) = s.split_once('/')?;
    Some((r.parse().ok()?, c.parse().ok()?))
}

impl DefinitionProvider for KitDefinitions {
    fn definitions(
        &self,
        text: &Rope,
        offset: usize,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Task<anyhow::Result<Vec<lsp_types::LocationLink>>> {
        let p = text.offset_to_point(offset);
        let shared = self.0.borrow();
        let Some(res) = shared.resolve(p.row as u32, p.column as u32) else {
            return Task::ready(Ok(vec![]));
        };
        // Only underline what leads somewhere: a target, or a declaration (→ usages).
        if res.targets.is_empty() && res.declaration.is_none() {
            return Task::ready(Ok(vec![]));
        }
        let start = text.offset_to_position(text.point_to_offset(Point::new(res.line as usize, res.col_start as usize)));
        let end = text.offset_to_position(text.point_to_offset(Point::new(res.line as usize, res.col_end as usize)));
        let range = lsp_types::Range { start, end };
        Task::ready(Ok(vec![lsp_types::LocationLink {
            origin_selection_range: Some(range),
            target_uri: origin_uri(res.line, res.col_start),
            target_range: range,
            target_selection_range: range,
        }]))
    }
}
