//! `klikset <file>`: replay IntelliJ reference clicks (⌘B / ⌥⌘B) and score Kit against them.
//! The file format is documented at the top of bench/klikset-marcando.txt.

use kit_index::{Conf, DeclId, Index, Target};
use std::collections::BTreeSet;
use std::path::Path;
use std::time::Instant;

type Loc = (String, u32); // (root-relative path, 1-based line)

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Verdict {
    /// Exactly what IntelliJ does.
    Ok,
    /// Correct target, but among other candidates (a picker instead of a jump).
    Picker,
    /// Impls: some but not all / extra results.
    Partial,
    /// Jumps somewhere else.
    Wrong,
    /// No target at all.
    Miss,
    /// The case itself is broken (file not indexed, symbol not on that line).
    Broken,
}

impl Verdict {
    fn label(self) -> &'static str {
        match self {
            Verdict::Ok => "OK",
            Verdict::Picker => "KIEZER",
            Verdict::Partial => "DEELS",
            Verdict::Wrong => "FOUT",
            Verdict::Miss => "MIS",
            Verdict::Broken => "CASE?",
        }
    }
    fn score(self) -> f64 {
        match self {
            Verdict::Ok => 1.0,
            Verdict::Picker | Verdict::Partial => 0.5,
            _ => 0.0,
        }
    }
}

pub fn run(idx: &Index, file: &str) {
    let Ok(text) = std::fs::read_to_string(file) else {
        println!("kan {file} niet lezen");
        return;
    };
    let mut aliases: Vec<(String, String)> = Vec::new();
    let mut results: Vec<(String, Verdict)> = Vec::new();
    let t0 = Instant::now();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(def) = line.strip_prefix('@') {
            if let Some((name, path)) = def.split_once(char::is_whitespace) {
                aliases.push((name.trim().to_string(), path.trim().to_string()));
                // Longest alias first so prefixes don't shadow each other.
                aliases.sort_by_key(|(n, _)| std::cmp::Reverse(n.len()));
            }
            continue;
        }
        let f: Vec<&str> = line.split('|').map(str::trim).collect();
        if f.len() < 5 {
            println!("?? onleesbare regel: {line}");
            continue;
        }
        let (id, kind, src, sym, expected) = (f[0], f[1], f[2], f[3], f[4]);
        let note = f.get(6).copied().unwrap_or("");
        let expand = |s: &str| expand(&aliases, s);
        let t = Instant::now();
        let (verdict, got) = case(idx, kind, &expand(src), sym, expected, &expand);
        let ms = t.elapsed().as_secs_f64() * 1000.0;
        println!("{id:<4} {:<6} {:<28} {ms:>6.1} ms  {got}", verdict.label(), truncate(sym, 28));
        if verdict != Verdict::Ok && !note.is_empty() {
            println!("{:<12}↳ {note}", "");
        }
        results.push((id.to_string(), verdict));
    }

    println!();
    let total: f64 = results.iter().map(|(_, v)| v.score()).sum();
    println!(
        "score {:.1} / {}  ({:.0}%)   in {:.0?}",
        total,
        results.len(),
        100.0 * total / results.len().max(1) as f64,
        t0.elapsed()
    );
    for (prefix, name) in [("k", "Kotlin"), ("j", "Java / Kotlin→Java"), ("v", "Vue"), ("t", "TypeScript"), ("i", "Implementaties")] {
        let group: Vec<_> = results.iter().filter(|(id, _)| id.starts_with(prefix)).collect();
        if group.is_empty() {
            continue;
        }
        let score: f64 = group.iter().map(|(_, v)| v.score()).sum();
        let mut counts = std::collections::BTreeMap::new();
        for (_, v) in &group {
            *counts.entry(*v).or_insert(0) += 1;
        }
        let mix: Vec<String> = counts.iter().map(|(v, n)| format!("{} {n}", v.label())).collect();
        println!("  {name:<20} {score:>4.1} / {:<3} {}", group.len(), mix.join(" · "));
    }
}

fn case(idx: &Index, kind: &str, src: &str, sym: &str, expected: &str, expand: &dyn Fn(&str) -> String) -> (Verdict, String) {
    let Some((path, line)) = parse_loc(src) else {
        return (Verdict::Broken, format!("bron `{src}` is geen pad:regel"));
    };
    let Some(fid) = idx.file_by_path(Path::new(&path)) else {
        return (Verdict::Broken, format!("{path} zit niet in de index"));
    };
    let Some(fc) = idx.open(fid) else {
        return (Verdict::Broken, format!("{path} niet leesbaar"));
    };
    let (name, nth) = match sym.split_once('#') {
        Some((n, k)) => (n, k.parse::<usize>().unwrap_or(1)),
        None => (sym, 1),
    };
    let Some(col) = fc.src.lines().nth(line as usize - 1).and_then(|l| nth_word(l, name, nth)) else {
        return (Verdict::Broken, format!("`{sym}` staat niet op {path}:{line}"));
    };
    let Some(res) = idx.resolve_at(&fc, line - 1, col as u32) else {
        // The symbol is on that line, but Kit sees no identifier there (e.g. a Vue template).
        return (Verdict::Miss, "Kit ziet daar geen identifier (template?)".into());
    };

    match kind {
        "def" => {
            let got: Vec<Loc> = res
                .targets
                .iter()
                .map(|t| match t {
                    Target::Decl(d) => decl_loc(idx, *d),
                    Target::Local { line, .. } => (path.clone(), line + 1),
                })
                .collect();
            let shown = show(&got, res.conf);
            if expected == "extern" {
                let v = match (got.is_empty(), res.conf) {
                    (true, Conf::External) => Verdict::Ok,
                    (true, _) => Verdict::Miss,
                    _ => Verdict::Wrong,
                };
                return (v, shown);
            }
            let want: BTreeSet<Loc> = expected.split(',').filter_map(|s| parse_loc(&expand(s.trim()))).collect();
            let hit = got.iter().any(|g| want.contains(g));
            let v = match (got.len(), hit) {
                (0, _) => Verdict::Miss,
                (1, true) => Verdict::Ok,
                (_, true) => Verdict::Picker,
                _ => Verdict::Wrong,
            };
            (v, shown)
        }
        "impls" => {
            let decl: Option<DeclId> = res.declaration.or_else(|| {
                res.targets.iter().find_map(|t| match t {
                    Target::Decl(d) => Some(*d),
                    _ => None,
                })
            });
            let Some(d) = decl else {
                return (Verdict::Miss, format!("`{name}` niet geresolved ({:?})", res.conf));
            };
            let ids: Vec<DeclId> = if idx.decl(d).kind.is_type() {
                idx.implementations(d).into_iter().map(|(i, _)| i).collect()
            } else {
                idx.overrides(d)
            };
            let got: BTreeSet<Loc> = ids.iter().map(|&i| decl_loc(idx, i)).collect();
            let want: BTreeSet<Loc> = expected.split(',').filter_map(|s| parse_loc(&expand(s.trim()))).collect();
            let common = got.intersection(&want).count();
            let v = if got == want {
                Verdict::Ok
            } else if common > 0 {
                Verdict::Partial
            } else if got.is_empty() {
                Verdict::Miss
            } else {
                Verdict::Wrong
            };
            let missing = want.difference(&got).count();
            let extra = got.difference(&want).count();
            (v, format!("{} gevonden, {common} juist, {missing} ontbreken, {extra} extra", got.len()))
        }
        other => (Verdict::Broken, format!("onbekende soort `{other}`")),
    }
}

fn decl_loc(idx: &Index, d: DeclId) -> Loc {
    let dd = idx.decl(d);
    (idx.files[dd.file as usize].path.to_string_lossy().to_string(), dd.line + 1)
}

fn show(got: &[Loc], conf: Conf) -> String {
    if got.is_empty() {
        return format!("→ niets ({conf:?})");
    }
    let mut s: Vec<String> = got.iter().take(3).map(|(p, l)| format!("{}:{l}", p.rsplit('/').next().unwrap_or(p))).collect();
    if got.len() > 3 {
        s.push(format!("+{}", got.len() - 3));
    }
    format!("→ {} ({conf:?})", s.join(", "))
}

fn expand(aliases: &[(String, String)], s: &str) -> String {
    for (name, path) in aliases {
        if let Some(rest) = s.strip_prefix(name.as_str())
            && (rest.starts_with(':') || rest.starts_with('/'))
        {
            return format!("{path}{rest}");
        }
    }
    s.to_string()
}

fn parse_loc(s: &str) -> Option<Loc> {
    let (p, l) = s.rsplit_once(':')?;
    Some((p.to_string(), l.trim().parse().ok()?))
}

/// Byte column of the n-th (1-based) whole-word occurrence of `w` in `line`.
fn nth_word(line: &str, w: &str, n: usize) -> Option<usize> {
    let b = line.as_bytes();
    let is_w = |c: u8| c.is_ascii_alphanumeric() || c == b'_' || c == b'$';
    let mut seen = 0;
    let mut start = 0;
    while let Some(off) = line[start..].find(w) {
        let i = start + off;
        let before = i == 0 || !is_w(b[i - 1]);
        let after = i + w.len() >= b.len() || !is_w(b[i + w.len()]);
        if before && after {
            seen += 1;
            if seen == n {
                return Some(i);
            }
        }
        start = i + 1;
    }
    None
}

fn truncate(s: &str, n: usize) -> String {
    if s.chars().count() <= n { s.to_string() } else { format!("{}…", s.chars().take(n - 1).collect::<String>()) }
}
