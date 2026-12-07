//! Review notes on lines of code, kept per project until they are sent to an agent, and
//! what was sent, as history. Stored as JSON in ~/Library/Application Support/Kit/reviews/.

use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::ops::Range;
use std::path::{Path, PathBuf};

/// Snippets longer than this are cut in the Markdown export.
const SNIPPET_LINES: usize = 12;

/// What a note points at: whole lines `start..=end` (0-based), or with `cols` the
/// characters from column `cols.0` on `start` up to column `cols.1` on `end` (0-based
/// character columns, end exclusive).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Span {
    pub start: u32,
    pub end: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cols: Option<(u32, u32)>,
}

impl Span {
    pub fn lines(start: u32, end: u32) -> Self {
        Self { start, end, cols: None }
    }

    /// The span of an editor selection (UTF-8 byte offsets into `src`): the cursor's line
    /// when nothing is selected, whole lines when the selection runs from a line's start to
    /// a line's end, else the selected characters.
    pub fn from_selection(src: &str, sel: Range<usize>) -> Self {
        let pos = |offset: usize| {
            let before = &src[..offset];
            let line_start = before.rfind('\n').map_or(0, |i| i + 1);
            (before.matches('\n').count() as u32, before[line_start..].chars().count() as u32, line_start)
        };
        let (start, from, _) = pos(sel.start);
        let (end, to, end_line) = pos(sel.end);
        if sel.is_empty() {
            return Self::lines(start, start);
        }
        // A selection of whole lines often ends at the start of the next one.
        if from == 0 && to == 0 && end > start {
            return Self::lines(start, end - 1);
        }
        let end_len = src[end_line..].split('\n').next().unwrap_or_default().trim_end_matches('\r').chars().count() as u32;
        if from == 0 && to >= end_len {
            return Self::lines(start, end);
        }
        Self { start, end, cols: Some((from, to)) }
    }

    /// The UTF-8 byte range of a character span in `src`; `None` for whole lines.
    pub fn byte_range(&self, src: &str) -> Option<Range<usize>> {
        let (from, to) = self.cols?;
        let offset = |row: u32, col: u32| {
            let start = std::iter::once(0).chain(src.match_indices('\n').map(|(i, _)| i + 1)).nth(row as usize)?;
            let line = src[start..].split('\n').next()?;
            Some(start + line.char_indices().nth(col as usize).map_or(line.len(), |(i, _)| i))
        };
        Some(offset(self.start, from)?..offset(self.end, to)?)
    }

    pub fn covers(&self, line: u32) -> bool {
        (self.start..=self.end).contains(&line)
    }

    /// `12`, `12-14`, `12:5-9` or `12:5-14:3`: 1-based, the end column inclusive.
    pub fn label(&self) -> String {
        match self.cols {
            None if self.end > self.start => format!("{}-{}", self.start + 1, self.end + 1),
            None => format!("{}", self.start + 1),
            Some((a, b)) if self.end > self.start => format!("{}:{}-{}:{}", self.start + 1, a + 1, self.end + 1, b),
            Some((a, b)) => format!("{}:{}-{}", self.start + 1, a + 1, b),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Annotation {
    pub id: u64,
    /// Relative to the project's index root.
    pub path: PathBuf,
    #[serde(flatten)]
    pub span: Span,
    /// The annotated lines (whole) when the note was written, so a reader can find them
    /// again after the file changed.
    pub snippet: String,
    pub body: String,
    /// The lines are those of the file before the change (`HEAD`): a note on deleted or
    /// replaced lines in a diff.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub old: bool,
}

impl Annotation {
    /// `path:12`, `path:12-14` or with columns `path:12:5-9`.
    pub fn location(&self) -> String {
        format!("{}:{}", self.path.display(), self.span.label())
    }

    /// The location as the review panel shows it.
    pub fn label(&self) -> String {
        if self.old { tf!("{location} (old)", location = self.location()) } else { self.location() }
    }

    /// The selected characters of a note on part of its lines.
    pub fn selection(&self) -> Option<String> {
        let (a, b) = self.span.cols?;
        let lines: Vec<&str> = self.snippet.lines().collect();
        let last = lines.len().checked_sub(1)?;
        let picked: Vec<String> = lines
            .iter()
            .enumerate()
            .map(|(i, l)| {
                let from = if i == 0 { a as usize } else { 0 };
                let to = if i == last { b as usize } else { usize::MAX };
                l.chars().skip(from).take(to.saturating_sub(from)).collect()
            })
            .collect();
        Some(picked.join("\n"))
    }
}

/// The agent thread a batch of notes went to.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Recipient {
    pub id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
}

/// Notes sent to an agent in one message.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Sent {
    /// Unix seconds.
    pub at: u64,
    pub to: Recipient,
    pub notes: Vec<Annotation>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Review {
    notes: Vec<Annotation>,
    next_id: u64,
    /// Newest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    sent: Vec<Sent>,
    #[serde(skip)]
    store: Option<PathBuf>,
}

impl Review {
    pub fn load(root: &Path) -> Self {
        let store = crate::settings::path().map(|p| p.with_file_name("reviews").join(store_name(root)));
        match store {
            Some(store) => Self::open(store),
            None => Self::default(),
        }
    }

    fn open(store: PathBuf) -> Self {
        let mut review = match fs::read(&store) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|e| {
                eprintln!("Could not read review {}: {e}", store.display());
                Self::default()
            }),
            Err(_) => Self::default(),
        };
        review.store = Some(store);
        review
    }

    pub fn notes(&self) -> &[Annotation] {
        &self.notes
    }

    pub fn sent(&self) -> &[Sent] {
        &self.sent
    }

    /// The notes an action works on, in file and line order: the selected ones, or all of
    /// them when none of the selected ones is left.
    pub fn chosen(&self, selected: &BTreeSet<u64>) -> Vec<&Annotation> {
        let any = self.notes.iter().any(|n| selected.contains(&n.id));
        let mut notes: Vec<&Annotation> = self.notes.iter().filter(|n| !any || selected.contains(&n.id)).collect();
        notes.sort_by(|a, b| (&a.path, a.span.start, a.span.cols).cmp(&(&b.path, b.span.start, b.span.cols)));
        notes
    }

    pub fn in_file<'a>(&'a self, path: &Path) -> impl Iterator<Item = &'a Annotation> + use<'a> {
        let path = path.to_path_buf();
        self.notes.iter().filter(move |n| n.path == path)
    }

    pub fn get(&self, id: u64) -> Option<&Annotation> {
        self.notes.iter().find(|n| n.id == id)
    }

    /// Add a note on `span` of `source`, the file's text.
    pub fn add(&mut self, path: &Path, span: Span, source: &str, body: &str) -> u64 {
        let snippet = source.lines().skip(span.start as usize).take((span.end - span.start) as usize + 1).collect::<Vec<_>>().join("\n");
        self.add_snippet(path, span, snippet, false, body)
    }

    /// Add a note on `span` whose lines read `snippet`; `old` for lines of the file before
    /// the change.
    pub fn add_snippet(&mut self, path: &Path, span: Span, snippet: String, old: bool, body: &str) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        self.notes.push(Annotation { id, path: path.to_owned(), span, snippet, body: body.trim().to_string(), old });
        self.save();
        id
    }

    pub fn edit(&mut self, id: u64, body: &str) {
        if let Some(n) = self.notes.iter_mut().find(|n| n.id == id) {
            n.body = body.trim().to_string();
            self.save();
        }
    }

    pub fn remove(&mut self, ids: &[u64]) {
        self.notes.retain(|n| !ids.contains(&n.id));
        self.save();
    }

    /// Move the notes `ids`, in that order, into the history as sent to `to` at `at`.
    pub fn mark_sent(&mut self, ids: &[u64], to: Recipient, at: u64) {
        let notes: Vec<Annotation> = ids.iter().filter_map(|id| self.get(*id).cloned()).collect();
        if notes.is_empty() {
            return;
        }
        self.notes.retain(|n| !ids.contains(&n.id));
        self.sent.insert(0, Sent { at, to, notes });
        self.save();
    }

    pub fn clear_sent(&mut self) {
        self.sent.clear();
        self.save();
    }

    fn save(&self) {
        let Some(store) = &self.store else { return };
        if let Err(e) = self.write(store) {
            eprintln!("Could not save review in {}: {e}", store.display());
        }
    }

    fn write(&self, store: &Path) -> io::Result<()> {
        if self.notes.is_empty() && self.sent.is_empty() {
            return match fs::remove_file(store) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            };
        }
        if let Some(dir) = store.parent() {
            fs::create_dir_all(dir)?;
        }
        let tmp = store.with_extension("tmp");
        fs::write(&tmp, serde_json::to_vec_pretty(self)?)?;
        fs::rename(tmp, store)
    }
}

/// Notes as one prompt for an agent, in the given order.
pub fn markdown(root: &Path, notes: &[&Annotation]) -> String {
    let count = match notes.len() {
        1 => crate::t("1 comment").to_string(),
        n => tf!("{n} comments", n = n),
    };
    let mut out = tf!("Code review from Kit, {count}. Paths are relative to `{root}`.", count = count, root = root.display()) + "\n";
    for (i, n) in notes.iter().enumerate() {
        let lang = n.path.extension().and_then(|e| e.to_str()).unwrap_or_default();
        let before = if n.old { crate::t(" (lines from before the change, as in `HEAD`)") } else { "" };
        out.push_str(&format!("\n{}. `{}`{before}\n", i + 1, n.location()));
        out.push_str(&format!("   ```{lang}\n"));
        for line in dedent(&n.snippet, SNIPPET_LINES) {
            out.push_str(&format!("   {line}\n").replace("   \n", "\n"));
        }
        out.push_str("   ```\n");
        if let Some(sel) = n.selection().filter(|s| !s.contains('\n') && !s.contains('`') && s.chars().count() <= 120) {
            out.push_str(&format!("   {}: `{sel}`\n", crate::t("Selection")));
        }
        for line in n.body.lines() {
            out.push_str(&format!("   {line}\n").replace("   \n", "\n"));
        }
    }
    out
}

pub fn unix_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// How long ago `then` (unix seconds) was, short: `just now`, `12 min`, `3 h`, `5 d`.
pub fn ago(then: u64, now: u64) -> String {
    let s = now.saturating_sub(then);
    match s {
        0..60 => crate::t("just now").to_string(),
        60..3_600 => format!("{} min", s / 60),
        3_600..86_400 => tf!("{n} h", n = s / 3_600),
        _ => format!("{} d", s / 86_400),
    }
}

/// `/Users/me/projects/kit` → `Users_me_projects_kit.json`.
fn store_name(root: &Path) -> String {
    let name: String = root
        .to_string_lossy()
        .trim_matches('/')
        .chars()
        .map(|c| if c.is_alphanumeric() || c == '-' || c == '.' { c } else { '_' })
        .collect();
    format!("{name}.json")
}

/// The snippet without its common indentation, at most `max` lines.
fn dedent(snippet: &str, max: usize) -> Vec<String> {
    let lines: Vec<&str> = snippet.lines().collect();
    let indent = lines.iter().filter(|l| !l.trim().is_empty()).map(|l| l.len() - l.trim_start().len()).min().unwrap_or(0);
    let mut out: Vec<String> = lines.iter().take(max).map(|l| l.get(indent..).unwrap_or("").trim_end().to_string()).collect();
    if lines.len() > max {
        out.push("…".to_string());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    use Span as S;
    fn lines(start: u32, end: u32) -> Span {
        Span::lines(start, end)
    }

    const SRC: &str = "fun main() {\n    val a = 1\n    if (a > 0) {\n        println(a)\n    }\n}\n";

    #[test]
    fn notes_persist_across_loads_and_vanish_when_cleared() {
        let dir = std::env::temp_dir().join(format!("kit-review-{}", std::process::id()));
        let store = dir.join("reviews/p.json");
        let mut r = Review::open(store.clone());
        let a = r.add(Path::new("src/Main.kt"), lines(1, 1), SRC, "  noem dit beter  ");
        let b = r.add(Path::new("src/Main.kt"), lines(2, 4), SRC, "te diep genest");
        r.edit(a, "hernoem `a`");
        let r = Review::open(store.clone());
        assert_eq!(r.notes().len(), 2);
        assert_eq!(r.get(a).unwrap().body, "hernoem `a`");
        assert_eq!(r.get(b).unwrap().snippet, "    if (a > 0) {\n        println(a)\n    }");
        let mut r = r;
        let c = r.add(Path::new("src/Other.kt"), lines(0, 0), SRC, "x");
        assert!(c > b, "ids are not reused after a reload");
        r.remove(&[a]);
        assert_eq!(Review::open(store.clone()).notes().iter().map(|n| n.id).collect::<Vec<_>>(), [b, c]);
        r.remove(&[b, c]);
        assert!(!store.exists());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn markdown_lists_notes_by_file_and_line_with_dedented_snippets() {
        let mut r = Review::default();
        r.add(Path::new("src/Main.kt"), lines(2, 4), SRC, "te diep genest\n\nmaak er een guard van");
        r.add(Path::new("src/Main.kt"), lines(1, 1), SRC, "hernoem `a`");
        let md = markdown(Path::new("/p/kit"), &r.chosen(&BTreeSet::new()));
        assert_eq!(
            md,
            "Code review from Kit, 2 comments. Paths are relative to `/p/kit`.\n\
             \n1. `src/Main.kt:2`\n   ```kt\n   val a = 1\n   ```\n   hernoem `a`\n\
             \n2. `src/Main.kt:3-5`\n   ```kt\n   if (a > 0) {\n       println(a)\n   }\n   ```\n   te diep genest\n\n   maak er een guard van\n"
        );
    }

    #[test]
    fn a_note_on_old_lines_says_so_and_keeps_its_flag() {
        let dir = std::env::temp_dir().join(format!("kit-review-old-{}", std::process::id()));
        let store = dir.join("reviews/p.json");
        let mut r = Review::open(store.clone());
        r.add_snippet(Path::new("/w/A.kt"), lines(2, 2), "    val y = 2".into(), true, "waarom weg?");
        let r = Review::open(store);
        let n = &r.notes()[0];
        assert_eq!((n.old, n.label().as_str()), (true, "/w/A.kt:3 (old)"));
        let md = markdown(Path::new("/p"), &r.chosen(&BTreeSet::new()));
        assert!(md.contains("\n1. `/w/A.kt:3` (lines from before the change, as in `HEAD`)\n   ```kt\n   val y = 2\n   ```\n   waarom weg?\n"), "{md}");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn long_snippets_are_cut() {
        let src = (0..30).map(|i| format!("line {i}")).collect::<Vec<_>>().join("\n");
        let mut r = Review::default();
        r.add(Path::new("a.ts"), lines(0, 29), &src, "te lang");
        let md = markdown(Path::new("/p"), &r.chosen(&BTreeSet::new()));
        assert!(md.contains("   line 11\n   …\n   ```"));
        assert!(!md.contains("line 12"));
    }

    #[test]
    fn a_character_selection_is_located_by_column_and_quoted() {
        let mut r = Review::default();
        r.add(Path::new("src/Main.kt"), Span { start: 3, end: 3, cols: Some((8, 18)) }, SRC, "log niet");
        r.add(Path::new("src/Main.kt"), Span { start: 1, end: 2, cols: Some((8, 14)) }, SRC, "x");
        let notes = r.notes();
        assert_eq!(notes[0].location(), "src/Main.kt:4:9-18");
        assert_eq!(notes[0].selection().as_deref(), Some("println(a)"));
        assert_eq!(notes[1].location(), "src/Main.kt:2:9-3:14");
        assert_eq!(notes[1].selection().as_deref(), Some("a = 1\n    if (a > 0)"));
        let md = markdown(Path::new("/p"), &r.chosen(&BTreeSet::new()));
        assert!(md.contains("`src/Main.kt:4:9-18`\n   ```kt\n   println(a)\n   ```\n   Selection: `println(a)`\n   log niet\n"), "{md}");
        assert!(!md.contains("Selection: `a = 1"), "multi-line selections are not quoted inline");
    }

    #[test]
    fn selections_become_lines_or_characters() {
        let at = |line: usize, col: usize| SRC.split_inclusive('\n').take(line).map(str::len).sum::<usize>() + col;
        assert_eq!(S::from_selection(SRC, at(3, 4)..at(3, 4)), lines(3, 3), "no selection: the cursor's line");
        assert_eq!(S::from_selection(SRC, at(1, 0)..at(3, 0)), lines(1, 2), "whole lines up to the next line's start");
        assert_eq!(S::from_selection(SRC, at(1, 0)..at(2, 16)), lines(1, 2), "whole lines up to a line's end");
        let token = S::from_selection(SRC, at(3, 8)..at(3, 18));
        assert_eq!(token, S { start: 3, end: 3, cols: Some((8, 18)) });
        assert_eq!(&SRC[token.byte_range(SRC).unwrap()], "println(a)");
        let across = S::from_selection(SRC, at(1, 8)..at(2, 14));
        assert_eq!(&SRC[across.byte_range(SRC).unwrap()], "a = 1\n    if (a > 0)");
        assert_eq!(lines(1, 2).byte_range(SRC), None);
        let wide = "val é = \"ü\"\n";
        let span = S::from_selection(wide, 4..wide.find(" =").unwrap());
        assert_eq!((span.cols, &wide[span.byte_range(wide).unwrap()]), (Some((4, 5)), "é"), "columns count characters");
    }

    #[test]
    fn notes_without_columns_from_older_files_still_load() {
        let json = r#"{"notes":[{"id":0,"path":"a.kt","start":1,"end":2,"snippet":"x","body":"y"}],"next_id":1}"#;
        let r: Review = serde_json::from_str(json).unwrap();
        assert_eq!(r.notes()[0].span, lines(1, 2));
        assert!(!serde_json::to_string(&r).unwrap().contains("cols"));
    }

    #[test]
    fn actions_work_on_the_selection_or_else_on_everything() {
        let mut r = Review::default();
        let a = r.add(Path::new("src/B.kt"), lines(0, 0), SRC, "a");
        let b = r.add(Path::new("src/A.kt"), lines(3, 3), SRC, "b");
        let c = r.add(Path::new("src/A.kt"), lines(1, 1), SRC, "c");
        let ids = |sel: &[u64]| r.chosen(&sel.iter().copied().collect()).iter().map(|n| n.id).collect::<Vec<_>>();
        assert_eq!(ids(&[]), [c, b, a], "all, in file and line order");
        assert_eq!(ids(&[a, c]), [c, a]);
        assert_eq!(ids(&[99]), [c, b, a], "a selection of notes that are gone means all");
    }

    #[test]
    fn sent_notes_move_to_the_history_and_persist() {
        let dir = std::env::temp_dir().join(format!("kit-review-sent-{}", std::process::id()));
        let store = dir.join("reviews/p.json");
        let mut r = Review::open(store.clone());
        let a = r.add(Path::new("src/Main.kt"), lines(1, 1), SRC, "a");
        let b = r.add(Path::new("src/Main.kt"), lines(2, 2), SRC, "b");
        let to = Recipient { id: "t1".into(), title: "Kit".into(), link: None };
        r.mark_sent(&[b], to.clone(), 100);
        let r = Review::open(store.clone());
        assert_eq!(r.notes().iter().map(|n| n.id).collect::<Vec<_>>(), [a]);
        assert_eq!(r.sent().len(), 1);
        assert_eq!((r.sent()[0].at, &r.sent()[0].to, r.sent()[0].notes[0].body.as_str()), (100, &to, "b"));
        let mut r = r;
        r.mark_sent(&[a], to, 200);
        assert!(r.notes().is_empty());
        assert_eq!(r.sent().iter().map(|s| s.at).collect::<Vec<_>>(), [200, 100], "newest first");
        assert!(store.exists(), "history alone keeps the file");
        r.clear_sent();
        assert!(!store.exists());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn ago_is_short() {
        assert_eq!([ago(100, 130), ago(0, 600), ago(0, 7_200), ago(0, 3 * 86_400), ago(500, 100)], ["just now", "10 min", "2 h", "3 d", "just now"]);
    }

    #[test]
    fn store_names_are_flat_files() {
        assert_eq!(store_name(Path::new("/Users/me/projects/kit")), "Users_me_projects_kit.json");
    }
}
