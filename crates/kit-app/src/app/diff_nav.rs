//! ⌘-click and ⌘-hover on a symbol in a diff, as in the code view. Each side of the diff
//! is parsed as the file it shows, so a click on the old side resolves against the old
//! code. A target in the same file scrolls the diff; anything else goes where the code
//! view would go.

use super::*;
use crate::git::{self, Side, SideText};
use gpui_kit::component::diff::{Diff, DiffLinePosition, DiffSide, DiffSpanHighlight, DiffTextPosition};
use kit_index::{FileCtx, Resolution};
use std::ops::Range;

/// One side of a diff tab, parsed for the index.
pub(super) struct DiffSource {
    file: FileRef,
    old: bool,
    /// The diff's line number of each 0-based row of the parsed text.
    lines: Vec<u32>,
    ctx: FileCtx,
}

/// The symbol under the pointer while ⌘ is down.
#[derive(Clone, PartialEq)]
pub(super) struct DiffLink {
    line: DiffLinePosition,
    bytes: Range<usize>,
}

impl DiffSource {
    /// Side `old` of `patch` (made with the whole file as context), parsed as `file`.
    fn parse(index: &Index, file: FileRef, patch: &str, old: bool) -> Option<Self> {
        let side = SideText::new(&git::patch_lines(patch), if old { Side::Old } else { Side::New });
        let lines = side.lines.iter().map(|(n, _)| *n).collect();
        let ctx = index.ctx_from_source(file.id, side.text)?;
        Some(Self { file, old, lines, ctx })
    }

    /// The symbol at byte `offset` of the diff's line `line` on this side.
    fn resolve(&self, index: &Index, line: usize, offset: usize) -> Option<Resolution> {
        let row = self.lines.iter().position(|n| *n as usize == line)?;
        index.resolve_at(&self.ctx, row as u32, offset as u32)
    }

    /// The diff's line number of 0-based row `row`.
    fn line(&self, row: u32) -> Option<usize> {
        self.lines.get(row as usize).map(|n| *n as usize)
    }
}

fn diff_side(old: bool) -> DiffSide {
    if old { DiffSide::Original } else { DiffSide::Modified }
}

impl KitApp {
    /// Hover, ⌘-hover and ⌘-click handlers on `diff`.
    pub(super) fn with_diff_links(&self, diff: Diff, cx: &mut Context<Self>) -> Diff {
        let (hover_owner, click_owner) = (cx.entity().downgrade(), cx.entity().downgrade());
        let hover = self.git.pointer.hover.clone();
        diff.on_text_hover(move |at, modifiers, _, cx| {
            *hover.borrow_mut() = at.cloned();
            _ = hover_owner.update(cx, |this, cx| this.hover_diff_link(at, modifiers.platform, cx));
        })
        .on_text_click(move |at, e, window, cx| {
            e.modifiers().platform && click_owner.update(cx, |this, cx| this.click_diff_link(at, window, cx)).unwrap_or(false)
        })
        .when(self.git.link.is_some(), |diff| diff.text_cursor(CursorStyle::PointingHand))
    }

    /// The underline under the ⌘-hovered symbol.
    pub(super) fn diff_link_highlight(&self) -> Option<DiffSpanHighlight> {
        let link = self.git.link.as_ref()?;
        Some(DiffSpanHighlight::new(link.line.clone(), link.bytes.clone()).with_underline())
    }

    fn hover_diff_link(&mut self, at: Option<&DiffTextPosition>, command: bool, cx: &mut Context<Self>) {
        let link = if command { at.and_then(|at| self.diff_link(at)) } else { None };
        if link != self.git.link {
            self.git.link = link;
            cx.notify();
        }
    }

    fn diff_link(&mut self, at: &DiffTextPosition) -> Option<DiffLink> {
        let (src, res) = self.resolve_in_diff(at)?;
        if res.targets.is_empty() && res.declaration.is_none() {
            return None;
        }
        let line = src.line(res.line)?;
        let line = DiffLinePosition::new(at.position().path().clone(), at.position().side(), line);
        Some(DiffLink { line, bytes: res.col_start as usize..res.col_end as usize })
    }

    /// True when `at` is on a symbol, so the line's own ⌘-click does not run. A target
    /// in this file scrolls the diff, one in another changed file of the worktree opens
    /// that file's diff; the rest goes where the code view would go.
    fn click_diff_link(&mut self, at: &DiffTextPosition, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some((src, res)) = self.resolve_in_diff(at) else { return false };
        self.git.link = None;
        if let [target] = res.targets.as_slice()
            && res.declaration.is_none()
        {
            if let Some((line, old)) = self.line_in_diff(&src, target) {
                let position = DiffLinePosition::new(at.position().path().clone(), diff_side(old), line);
                let state = self.git.active.and_then(|a| self.git.tabs.get(a)).map(|t| t.state.clone());
                if let Some(state) = state.filter(|s| s.read(cx).has_line(&position)) {
                    state.update(cx, |s, cx| s.scroll_to_line(position, cx));
                    cx.notify();
                    return true;
                }
            }
            if self.open_changed_target(&src, target, window, cx) {
                return true;
            }
        }
        self.navigate(src.file, Some(res), window, cx);
        true
    }

    /// Open the diff of the file `target` is declared in, when the worktree changed it.
    fn open_changed_target(&mut self, src: &DiffSource, target: &Target, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Target::Decl(d) = target else { return false };
        let (Some(index), Some(tab)) = (self.indexes.get(src.file.ix), self.git.active.and_then(|a| self.git.tabs.get(a))) else { return false };
        let d = index.decl(*d);
        let Some((wt, change)) = self.git.change_at(&tab.worktree.path, &index.abs_path(d.file)) else { return false };
        let line = d.line as usize + 1;
        let ix = self.add_diff_in(wt, change, cx);
        let tab = &mut self.git.tabs[ix];
        let state = tab.state.clone();
        let file = state.read(cx).files().first().map(|f| f.path().clone());
        match file {
            Some(file) => state.update(cx, |s, cx| s.scroll_to_line(DiffLinePosition::new(file, DiffSide::Modified, line), cx)),
            None => tab.scroll_to = Some(line),
        }
        self.activate_diff(ix, window, cx);
        true
    }

    /// Where `target` is in this diff, when it is in the same file: its line and side.
    fn line_in_diff(&self, src: &DiffSource, target: &Target) -> Option<(usize, bool)> {
        match target {
            Target::Local { line, .. } => src.line(*line).map(|n| (n, src.old)),
            Target::Decl(d) => {
                let d = self.indexes.get(src.file.ix)?.decl(*d);
                (d.file == src.file.id).then_some((d.line as usize + 1, false))
            }
        }
    }

    fn resolve_in_diff(&mut self, at: &DiffTextPosition) -> Option<(Rc<DiffSource>, Resolution)> {
        let ix = self.git.active?;
        let src = self.diff_source(ix, at.position().side() == DiffSide::Original)?;
        let res = src.resolve(self.indexes.get(src.file.ix)?, at.position().line(), at.offset())?;
        Some((src, res))
    }

    /// Side `old` of diff tab `ix`, parsed once per patch.
    fn diff_source(&mut self, ix: usize, old: bool) -> Option<Rc<DiffSource>> {
        let tab = self.git.tabs.get(ix)?;
        if let Some(cached) = &tab.sources[old as usize] {
            return cached.clone();
        }
        // Not cached while the index or the patch is still loading: it comes later.
        let index = self.indexes.get(tab.ix).cloned()?;
        let patch = tab.patch.as_deref()?;
        let file = tab.abs_path().strip_prefix(&index.root).ok().and_then(|rel| index.file_by_path(rel));
        let source = file.and_then(|id| DiffSource::parse(&index, FileRef { ix: tab.ix, id }, patch, old)).map(Rc::new);
        self.git.tabs[ix].sources[old as usize] = Some(source.clone());
        source
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::{Change, Status};
    use std::process::Command;

    fn git(dir: &Path, args: &[&str]) {
        let out = Command::new("git").arg("-C").arg(dir).args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false"]).args(args).output().unwrap();
        assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    }

    #[::core::prelude::v1::test]
    fn each_side_of_a_diff_resolves_against_its_own_code() {
        let repo = std::env::temp_dir().join(format!("kit-diff-nav-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&repo);
        std::fs::create_dir_all(&repo).unwrap();
        git(&repo, &["init", "-q", "-b", "main"]);
        let before = "class Greeter {\n    fun hello(name: String): String = \"hi \" + name\n}\n";
        std::fs::write(repo.join("Greeter.kt"), before).unwrap();
        git(&repo, &["add", "."]);
        git(&repo, &["commit", "-qm", "one"]);
        let after = "class Greeter {\n    fun greet(name: String): String {\n        val text = \"hi \" + name\n        return text\n    }\n}\n";
        std::fs::write(repo.join("Greeter.kt"), after).unwrap();

        let root = repo.canonicalize().unwrap();
        let index = Index::build(&root).unwrap();
        let file = index.file_by_path(Path::new("Greeter.kt")).unwrap();
        let change = Change { path: "Greeter.kt".into(), old_path: None, status: Status::Modified, added: None, removed: None };
        let patch = git::patch(&root, &change, &Default::default()).unwrap();
        let file = FileRef::workspace(file);
        let new = DiffSource::parse(&index, file, &patch, false).unwrap();
        let old = DiffSource::parse(&index, file, &patch, true).unwrap();

        // `text` in `return text` (new line 4) is the local declared on new line 3.
        let res = new.resolve(&index, 4, "        return t".len()).unwrap();
        assert_eq!(res.name, "text");
        let [Target::Local { line, .. }] = res.targets.as_slice() else { panic!("{:?}", res.targets) };
        assert_eq!(new.line(*line), Some(3));

        // Line 2 is `greet` on the new side and `hello` on the old one.
        let col = "    fun g".len();
        assert_eq!(new.resolve(&index, 2, col).unwrap().name, "greet");
        assert_eq!(old.resolve(&index, 2, col).unwrap().name, "hello");
        assert!(old.resolve(&index, 4, 0).is_none(), "the old side has no line 4");
        _ = std::fs::remove_dir_all(&repo);
    }
}
