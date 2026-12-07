use crate::{DeclId, Index};
use nucleo_matcher::pattern::{CaseMatching, Normalization, Pattern};
use nucleo_matcher::{Config, Matcher, Utf32Str};

pub enum Scope {
    /// Classes, interfaces, objects, enums, components (IntelliJ "Go to Class").
    Types,
    /// Every declaration (IntelliJ "Go to Symbol").
    Symbols,
}

/// Fuzzy search over declaration names, best first.
pub fn fuzzy(index: &Index, query: &str, scope: Scope, limit: usize) -> Vec<(DeclId, u32)> {
    let mut matcher = Matcher::new(Config::DEFAULT);
    let pattern = Pattern::parse(query, CaseMatching::Smart, Normalization::Smart);
    let mut buf = Vec::new();
    let mut hits: Vec<(DeclId, u32)> = index
        .decls
        .iter()
        .enumerate()
        .filter(|(_, d)| match scope {
            Scope::Types => d.kind.is_type(),
            Scope::Symbols => true,
        })
        .filter_map(|(i, d)| {
            let s = pattern.score(Utf32Str::new(&d.name, &mut buf), &mut matcher)?;
            Some((i as DeclId, s))
        })
        .collect();
    hits.sort_by(|a, b| {
        b.1.cmp(&a.1)
            .then_with(|| index.decl(a.0).name.len().cmp(&index.decl(b.0).name.len()))
            .then_with(|| index.decl(a.0).fqn.cmp(&index.decl(b.0).fqn))
    });
    hits.truncate(limit);
    hits
}

/// Fuzzy search over file paths (IntelliJ "Go to File").
pub fn fuzzy_files(index: &Index, query: &str, limit: usize) -> Vec<(u32, u32)> {
    let mut matcher = Matcher::new(Config::DEFAULT.match_paths());
    let pattern = Pattern::parse(query, CaseMatching::Smart, Normalization::Smart);
    let mut buf = Vec::new();
    let mut hits: Vec<(u32, u32)> = index
        .files
        .iter()
        .enumerate()
        .filter(|(_, f)| !f.gone)
        .filter_map(|(i, f)| {
            let p = f.path.to_string_lossy();
            Some((i as u32, pattern.score(Utf32Str::new(&p, &mut buf), &mut matcher)?))
        })
        .collect();
    hits.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| index.files[a.0 as usize].path.as_os_str().len().cmp(&index.files[b.0 as usize].path.as_os_str().len())));
    hits.truncate(limit);
    hits
}
