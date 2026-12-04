//! cargo run --release -p kotlin-grammar-check --features fwcd -- <root>
//! cargo run --release -p kotlin-grammar-check --features ng -- <root>
#[cfg(not(any(feature = "ng", feature = "fwcd")))]
compile_error!("enable exactly one feature: --features ng or --features fwcd");
#[cfg(all(feature = "ng", feature = "fwcd"))]
compile_error!("ng and fwcd export the same C symbol; enable only one");

use rayon::prelude::*;
use std::time::Instant;

fn main() {
    let root = std::path::PathBuf::from(std::env::args().nth(1).expect("root"));
    #[cfg(feature = "fwcd")]
    let (name, lang): (&str, tree_sitter::Language) = ("fwcd lineage (tree-sitter-kotlin-sg 0.4)", tree_sitter_kotlin_sg::LANGUAGE.into());
    #[cfg(feature = "ng")]
    let (name, lang): (&str, tree_sitter::Language) = ("tree-sitter-grammars (tree-sitter-kotlin-ng 1.1)", tree_sitter_kotlin_ng::LANGUAGE.into());
    let files: Vec<_> = ignore::WalkBuilder::new(&root)
        .filter_entry(|e| !e.file_name().to_str().is_some_and(|n| ["node_modules", "build", "dist", "target", ".gradle", "generated"].contains(&n)))
        .build()
        .filter_map(Result::ok)
        .map(|e| e.into_path())
        .filter(|p| p.extension().is_some_and(|e| e == "kt"))
        .filter_map(|p| std::fs::read_to_string(&p).ok().map(|s| (p, s)))
        .collect();
    let t = Instant::now();
    let mut per: Vec<(std::path::PathBuf, u32)> = files
        .par_iter()
        .map_init(
            || {
                let mut p = tree_sitter::Parser::new();
                p.set_language(&lang).unwrap();
                p
            },
            |p, (path, src)| (path.strip_prefix(&root).unwrap_or(path).to_path_buf(), p.parse(src, None).map(|t| count_errors(&t)).unwrap_or(1)),
        )
        .collect();
    let el = t.elapsed();
    let bad = per.iter().filter(|(_, n)| *n > 0).count();
    println!("{name}: {} files, {} with errors ({:.2}%), {} error nodes, {:.0?}", per.len(), bad, 100.0 * bad as f64 / per.len().max(1) as f64, per.iter().map(|x| x.1 as u64).sum::<u64>(), el);
    per.sort_by_key(|x| std::cmp::Reverse(x.1));
    for (p, n) in per.iter().take(8).filter(|x| x.1 > 0) {
        println!("  {n:>4}  {}", p.display());
    }
}

fn count_errors(tree: &tree_sitter::Tree) -> u32 {
    let mut n = 0;
    let mut stack = vec![tree.root_node()];
    let mut c = tree.walk();
    while let Some(node) = stack.pop() {
        if node.is_error() || node.is_missing() {
            n += 1;
        } else if node.has_error() {
            stack.extend(node.children(&mut c));
        }
    }
    n
}
