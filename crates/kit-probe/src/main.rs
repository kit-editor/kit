//! kit-probe <root> [command args...]
//! Without a command: index once, then read commands from stdin (to time warm queries).
//!
//! Commands:
//!   stats                   index statistics and parse error rates
//!   class <query>           fuzzy "Go to Class" (Cmd+O / Cmd+N)
//!   symbol <query>          fuzzy "Go to Symbol"
//!   file <query>            fuzzy "Go to File" (Cmd+Shift+O / Cmd+Shift+N)
//!   impls <Name|FQN>        implementations / subtypes (Cmd+Alt+B)
//!   def <path:line:col>     go to definition (Cmd+B / Cmd+click), 1-based
//!   usages <Name|FQN>       find usages (Alt+F7)
//!   bench-def <n>           resolve n random identifiers, report outcome mix
//!   klikset <file>          score go-to-definition / implementations against reference clicks

mod klikset;

use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;
use kit_index::{Conf, Index, Scope, Target, UsageKind};

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1);
    let root = PathBuf::from(args.next().expect("usage: kit-probe <root> [command args...]"));
    let rest: Vec<String> = args.collect();
    let t = Instant::now();
    let idx = Index::build(&root)?;
    eprintln!("indexed {} files, {} decls in {:.0?}", idx.files.len(), idx.decls.len(), t.elapsed());
    if rest.is_empty() {
        let stdin = std::io::stdin();
        print!("> ");
        std::io::stdout().flush()?;
        for line in stdin.lock().lines() {
            let line = line?;
            let parts: Vec<String> = line.split_whitespace().map(String::from).collect();
            if !parts.is_empty() {
                let t = Instant::now();
                run(&idx, &parts);
                println!("  ({:.1?})", t.elapsed());
            }
            print!("> ");
            std::io::stdout().flush()?;
        }
    } else {
        run(&idx, &rest);
    }
    Ok(())
}

fn run(idx: &Index, parts: &[String]) {
    let arg = parts.get(1).map(String::as_str).unwrap_or("");
    match parts[0].as_str() {
        "stats" => stats(idx),
        "class" | "symbol" => {
            let scope = if parts[0] == "class" { Scope::Types } else { Scope::Symbols };
            for (d, score) in kit_index::fuzzy(idx, arg, scope, 15) {
                let dd = idx.decl(d);
                println!("  {:<10} {:<40} {:>4}  {}", dd.kind.label(), dd.name, score, idx.loc(d));
            }
        }
        "file" => {
            for (f, _) in kit_index::fuzzy_files(idx, arg, 15) {
                println!("  {}", idx.files[f as usize].path.display());
            }
        }
        "impls" => {
            for t in idx.lookup(arg).into_iter().take(3) {
                let td = idx.decl(t);
                println!("{} {} ({})", td.kind.label(), td.fqn, idx.loc(t));
                if td.kind.is_type() {
                    let im = idx.implementations(t);
                    println!("  {} implementations/subtypes", im.len());
                    for (s, depth) in im.iter().take(40) {
                        let sd = idx.decl(*s);
                        println!("  {}{} {} ({})", "  ".repeat(*depth as usize - 1), sd.kind.label(), sd.fqn, idx.loc(*s));
                    }
                    println!("  supertypes: {}", idx.supers[t as usize].iter().map(|&s| idx.decl(s).fqn.to_string()).collect::<Vec<_>>().join(", "));
                } else {
                    for o in idx.overrides(t) {
                        println!("  override {} ({})", idx.decl(o).fqn, idx.loc(o));
                    }
                }
            }
        }
        "def" => {
            let mut it = arg.rsplitn(3, ':');
            let (Some(col), Some(line), Some(path)) = (it.next(), it.next(), it.next()) else {
                println!("  usage: def path:line:col");
                return;
            };
            let Some(fid) = idx.file_by_path(Path::new(path)) else {
                println!("  unknown file");
                return;
            };
            let (line, col): (u32, u32) = (line.parse().unwrap_or(1), col.parse().unwrap_or(1));
            match idx.goto_definition(fid, line - 1, col - 1) {
                None => println!("  no identifier there"),
                Some((name, (targets, conf))) => {
                    println!("  `{name}` → {conf:?}");
                    for t in targets.iter().take(10) {
                        match t {
                            Target::Decl(d) => println!("    {} {} ({})", idx.decl(*d).kind.label(), idx.decl(*d).fqn, idx.loc(*d)),
                            Target::Local { line, col } => println!("    local at {}:{}:{}", path, line + 1, col + 1),
                        }
                    }
                }
            }
        }
        "usages" => {
            for t in idx.lookup(arg).into_iter().take(1) {
                let us = idx.usages(t);
                let count = |k| us.iter().filter(|u| u.kind == k).count();
                println!(
                    "{} {}: {} usages (sure {}, likely {}, possible {}, template {}, import {})",
                    idx.decl(t).kind.label(), idx.decl(t).fqn, us.len(),
                    count(UsageKind::Sure), count(UsageKind::Likely), count(UsageKind::Possible), count(UsageKind::Template), count(UsageKind::Import)
                );
                for u in us.iter().filter(|u| u.kind != UsageKind::Import).take(25) {
                    let mut text = u.line_text.clone();
                    text.truncate(90);
                    println!("  {:<8} {}:{}  {}", format!("{:?}", u.kind), idx.files[u.file as usize].path.display(), u.line + 1, text);
                }
            }
        }
        "tree" => {
            if let Some(fc) = idx.file_by_path(Path::new(arg)).and_then(|f| idx.open(f)) {
                let sx = fc.tree.root_node().to_sexp();
                println!("{}", &sx[..sx.len().min(3000)]);
            }
        }
        "decls" => {
            if let Some(fid) = idx.file_by_path(Path::new(arg)) {
                let f = &idx.files[fid as usize];
                println!("  package {}  imports {}  errors {}", f.package, f.imports.len(), f.error_nodes);
                for d in f.decls.clone() {
                    let dd = idx.decl(d);
                    println!("  {:<10} {} :{} supers={:?} type={:?}", dd.kind.label(), dd.fqn, dd.line + 1, dd.supertypes, dd.type_ref);
                }
            }
        }
        "bench-def" => bench_def(idx, arg.parse().unwrap_or(500)),
        "klikset" => klikset::run(idx, arg),
        c => println!("  unknown command {c}"),
    }
}

fn stats(idx: &Index) {
    let s = &idx.stats;
    println!("walk {:.0?}  parse+extract {:.0?}  link {:.0?}", s.walk, s.parse, s.link);
    println!("{:<11} {:>7} {:>10} {:>9} {:>13} {:>8}", "lang", "files", "lines", "decls", "files w/ err", "err %");
    for (l, st) in &s.per_lang {
        println!(
            "{:<11} {:>7} {:>10} {:>9} {:>13} {:>7.2}%",
            l.name(), st.files, st.lines, st.decls, st.files_with_errors, 100.0 * st.files_with_errors as f64 / st.files.max(1) as f64
        );
    }
    let edges: usize = idx.supers.iter().map(Vec::len).sum();
    let unresolved: usize = idx
        .decls
        .iter()
        .enumerate()
        .filter(|(i, d)| d.kind.is_type() && d.supertypes.len() > idx.supers[*i].len())
        .count();
    println!("supertype edges resolved: {edges}  (types with ≥1 unresolved/external supertype: {unresolved})");
    println!("words: {}  approx index heap: {:.1} MiB", idx.words.len(), idx.approx_heap_bytes() as f64 / 1048576.0);
}

/// Resolve a deterministic sample of identifier occurrences and report the mix of outcomes.
fn bench_def(idx: &Index, n: usize) {
    use std::collections::BTreeMap;
    let mut mix: BTreeMap<String, usize> = BTreeMap::new();
    let mut total = 0;
    let t = Instant::now();
    let step = (idx.files.len() / n.max(1)).max(1);
    let mut samples = Vec::new();
    for fid in (0..idx.files.len()).step_by(step) {
        let fid = fid as u32;
        let Some(fc) = idx.open(fid) else { continue };
        // pick every 7th identifier in the file, max 5 per file
        let mut ids = Vec::new();
        let mut stack = vec![fc.tree.root_node()];
        while let Some(nd) = stack.pop() {
            if matches!(nd.kind(), "identifier" | "simple_identifier" | "type_identifier" | "property_identifier") {
                ids.push(nd);
            }
            let mut c = nd.walk();
            for ch in nd.named_children(&mut c) {
                stack.push(ch);
            }
        }
        for nd in ids.iter().step_by(7).take(5) {
            let (targets, conf) = idx.resolve_node(&fc, *nd, 0);
            let key = match (conf, targets.first()) {
                (Conf::Exact, Some(Target::Local { .. })) => "exact: local".to_string(),
                (Conf::Exact, _) => "exact: decl".to_string(),
                (c, _) => format!("{c:?}").to_lowercase(),
            };
            *mix.entry(format!("{} {}", idx.files[fid as usize].lang.name(), key)).or_default() += 1;
            total += 1;
            let path = idx.files[fid as usize].path.to_string_lossy().to_string();
            if conf == Conf::NotFound && samples.len() < 40 && !path.ends_with(".kts") && fid % 3 == 0 {
                let p = nd.start_position();
                let line = fc.src.lines().nth(p.row).unwrap_or("").trim();
                samples.push(format!("{}:{} `{}`  | {}", path.rsplit('/').next().unwrap_or(""), p.row + 1, &fc.src[nd.byte_range()], &line[..line.len().min(80)]));
            }
        }
    }
    println!("resolved {total} identifiers in {:.0?} ({:.2} ms avg)", t.elapsed(), t.elapsed().as_secs_f64() * 1000.0 / total.max(1) as f64);
    for (k, v) in mix {
        println!("  {:<32} {:>5}  {:>5.1}%", k, v, 100.0 * v as f64 / total as f64);
    }
    println!("  sample not-found:");
    for s in samples {
        println!("    {s}");
    }
}
