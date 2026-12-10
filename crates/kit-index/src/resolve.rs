//! Heuristic name resolution: go to definition and find usages without a compiler.

use crate::extract::{clean_type, java_type, kt_declared_type, mask_vue, parse, text};
use crate::{DeclId, DeclKind, FileId, Index, Lang};
use rayon::prelude::*;
use tree_sitter::{Node, Point, Tree};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Conf {
    /// Resolved through scope, an explicit import or the same package.
    Exact,
    /// One plausible candidate via wildcard import or a global name match.
    Likely,
    /// Several plausible candidates: show a picker.
    Ambiguous,
    /// Imported from outside the indexed code (library / JDK).
    External,
    NotFound,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Decl(DeclId),
    /// Local variable or parameter (0-based line/col in the same file).
    Local { line: u32, col: u32 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum UsageKind {
    Sure,
    Likely,
    Possible,
    Template,
    Import,
}

#[derive(Debug, Clone)]
pub struct Usage {
    pub file: FileId,
    pub line: u32,
    pub col: u32,
    pub kind: UsageKind,
    pub line_text: String,
}

pub struct FileCtx {
    pub id: FileId,
    pub lang: Lang,
    pub src: String,
    pub tree: Tree,
}

type Res = (Vec<Target>, Conf);

fn is_ident(kind: &str) -> bool {
    matches!(kind, "identifier" | "simple_identifier" | "type_identifier" | "property_identifier" | "shorthand_property_identifier")
}

fn upper(s: &str) -> bool {
    s.starts_with(|c: char| c.is_ascii_uppercase())
}

fn same(a: Node, b: Option<Node>) -> bool {
    b.is_some_and(|b| a.id() == b.id())
}

impl Index {
    pub fn open(&self, file: FileId) -> Option<FileCtx> {
        let f = &self.files[file as usize];
        let src = std::fs::read_to_string(self.abs_path(file)).ok()?;
        let tree = parse(f.lang, &src)?;
        Some(FileCtx { id: file, lang: f.lang, src, tree })
    }

    fn decls_of(&self, file: FileId) -> impl Iterator<Item = DeclId> + '_ {
        let r = self.files[file as usize].decls.clone();
        r
    }

    fn types_named(&self, file: FileId, q: &str) -> Vec<DeclId> {
        self.fqn(file, q).filter(|&d| self.decl(d).kind.is_type()).collect()
    }

    pub(crate) fn fqn<'a>(&'a self, file: FileId, q: &str) -> impl Iterator<Item = DeclId> + use<'a> {
        let lang = self.files[file as usize].lang;
        self.by_fqn.get(q).into_iter().flatten().copied()
            .filter(move |&d| lang.shares_symbols(self.files[self.decl(d).file as usize].lang))
    }

    /// Resolve a (possibly qualified) type name as written in `file`.
    pub fn resolve_type_name(&self, file: FileId, raw: &str, scope: Option<DeclId>) -> (Vec<DeclId>, Conf) {
        let f = &self.files[file as usize];
        let name = clean_type(if f.lang == Lang::CSharp { raw.trim_start_matches("global::") } else { raw });
        if name.is_empty() {
            return (vec![], Conf::NotFound);
        }
        if f.lang.is_typescript() {
            let (t, c) = self.resolve_ts_name(file, &name, true);
            return (t, c);
        }
        if let Some((first, rest)) = name.split_once('.') {
            let v = self.types_named(file, &name);
            if !v.is_empty() {
                return (v, Conf::Exact);
            }
            let (outer, conf) = self.resolve_type_name(file, first, scope);
            let v: Vec<_> = outer.iter().flat_map(|&o| self.types_named(file, &format!("{}.{}", self.decl(o).fqn, rest))).collect();
            return if v.is_empty() { (v, if conf == Conf::External { conf } else { Conf::NotFound }) } else { (v, conf) };
        }
        // 1. nested types visible from the enclosing scope chain
        let mut s = scope;
        let mut package: &str = &f.package;
        while let Some(sc) = s {
            let d = self.decl(sc);
            if d.name.as_ref() == name && d.kind.is_type() {
                return (vec![sc], Conf::Exact);
            }
            let v = self.types_named(file, &format!("{}.{}", d.fqn, name));
            if !v.is_empty() {
                return (v, Conf::Exact);
            }
            s = d.container;
            if s.is_none() && f.lang == Lang::CSharp {
                package = d.fqn.rsplit_once('.').map_or("", |(ns, _)| ns);
            }
        }
        // 2. explicit import
        for imp in &f.imports {
            if imp.local.as_ref() == name {
                let v = self.types_named(file, &imp.target);
                return if v.is_empty() { (v, Conf::External) } else { (v, Conf::Exact) };
            }
        }
        // 3. same package
        let key = if package.is_empty() { name.clone() } else { format!("{package}.{name}") };
        let v = self.types_named(file, &key);
        if !v.is_empty() {
            return (v, Conf::Exact);
        }
        // 4. wildcard imports
        let v: Vec<_> = f
            .imports
            .iter()
            .filter(|i| i.local.as_ref() == "*")
            .flat_map(|i| self.types_named(file, &format!("{}.{}", i.target, name)))
            .collect();
        if !v.is_empty() {
            let c = if v.len() == 1 { Conf::Likely } else { Conf::Ambiguous };
            return (v, c);
        }
        // 5. global by simple name within the language family
        self.global(&name, f.lang, true)
    }

    fn global(&self, name: &str, lang: Lang, types: bool) -> (Vec<DeclId>, Conf) {
        let v: Vec<_> = self
            .by_name
            .get(name)
            .map(|v| v.as_slice())
            .unwrap_or(&[])
            .iter()
            .copied()
            .filter(|&d| {
                let dd = self.decl(d);
                lang.shares_symbols(self.files[dd.file as usize].lang) && (!types || dd.kind.is_type())
            })
            .collect();
        match v.len() {
            0 => (v, Conf::NotFound),
            1 => (v, Conf::Likely),
            _ => (v, Conf::Ambiguous),
        }
    }

    /// TS/Vue: follow the import of `name` to its module file, else same file, else global.
    fn resolve_ts_name(&self, file: FileId, name: &str, _types: bool) -> (Vec<DeclId>, Conf) {
        let f = &self.files[file as usize];
        for imp in &f.imports {
            if imp.local.as_ref() != name {
                continue;
            }
            let Some(base) = self.resolve_module(file, &imp.target) else {
                return (vec![], Conf::External);
            };
            let base = std::path::Path::new(&base);
            let index_module = base.join("index");
            let files: Vec<FileId> = self
                .files
                .iter()
                .enumerate()
                .filter(|(_, g)| {
                    let p = g.path.with_extension("");
                    g.lang.is_typescript() && (p == base || p == index_module || g.path == base)
                })
                .map(|(i, _)| i as FileId)
                .collect();
            let mut v = Vec::new();
            for g in files {
                for d in self.decls_of(g) {
                    let dd = self.decl(d);
                    if dd.container.is_some() {
                        continue;
                    }
                    let want = if imp.imported.as_ref() == "default" { dd.kind == DeclKind::Component || dd.name.as_ref() == name } else { dd.name == imp.imported };
                    if want {
                        v.push(d);
                    }
                }
                if v.is_empty() && imp.imported.as_ref() == "default" {
                    if let Some(first) = self.decls_of(g).next() {
                        v.push(first);
                    }
                }
            }
            return if v.is_empty() { (v, Conf::NotFound) } else { (v, Conf::Exact) };
        }
        let v: Vec<_> = self.decls_of(file).filter(|&d| self.decl(d).name.as_ref() == name && self.decl(d).container.is_none()).collect();
        if !v.is_empty() {
            return (v, Conf::Exact);
        }
        self.global(name, f.lang, false)
    }

    /// Module specifier → path without extension, relative to the index root.
    fn resolve_module(&self, file: FileId, spec: &str) -> Option<String> {
        let from = &self.files[file as usize].path;
        let base = if spec.starts_with('.') {
            from.parent()?.join(spec)
        } else if let Some(rest) = spec.strip_prefix("@/").or_else(|| spec.strip_prefix("~/")) {
            // alias to the nearest `src` directory above the importing file
            let mut dir = from.parent();
            while let Some(d) = dir {
                if d.file_name().is_some_and(|n| n == "src") {
                    break;
                }
                dir = d.parent();
            }
            dir?.join(rest)
        } else {
            return None;
        };
        // normalise `..` and `.`
        let mut parts: Vec<String> = Vec::new();
        for c in base.components() {
            match c {
                std::path::Component::ParentDir => {
                    parts.pop();
                }
                std::path::Component::CurDir => {}
                c => parts.push(c.as_os_str().to_string_lossy().into_owned()),
            }
        }
        let joined = parts.join("/");
        Some(
            joined
                .strip_suffix(".vue")
                .or_else(|| joined.strip_suffix(".ts"))
                .or_else(|| joined.strip_suffix(".js"))
                .unwrap_or(&joined)
                .to_string(),
        )
    }

    /// Top-level (extension) functions named `name` visible from `file`:
    /// explicit import, same package or wildcard import.
    fn visible_top_level_functions(&self, file: FileId, name: &str) -> Vec<DeclId> {
        let f = &self.files[file as usize];
        if !f.lang.is_jvm() {
            return vec![];
        }
        self.by_name
            .get(name)
            .map(|v| v.as_slice())
            .unwrap_or(&[])
            .iter()
            .copied()
            .filter(|&d| {
                let dd = self.decl(d);
                if dd.container.is_some() || dd.kind != DeclKind::Function || !self.files[dd.file as usize].lang.is_jvm() {
                    return false;
                }
                let pkg = dd.fqn.rsplit_once('.').map_or("", |x| x.0);
                pkg == f.package.as_ref()
                    || f.imports.iter().any(|i| (i.local.as_ref() == name && i.target == dd.fqn) || (i.local.as_ref() == "*" && i.target.as_ref() == pkg))
            })
            .collect()
    }

    /// Members named `name` on a type, its supertypes and nested objects (companions).
    pub fn members_of(&self, ty: DeclId, name: &str) -> Vec<DeclId> {
        let mut out = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let mut q = vec![ty];
        while let Some(t) = q.pop() {
            if !seen.insert(t) || seen.len() > 64 {
                continue;
            }
            let d = self.decl(t);
            if d.kind == DeclKind::TypeAlias {
                if let Some(s) = d.supertypes.first() {
                    q.extend(self.resolve_type_name(d.file, s, d.container).0);
                }
                continue;
            }
            out.extend(self.fqn(d.file, &format!("{}.{}", d.fqn, name)));
            if !out.is_empty() {
                break;
            }
            q.extend(self.supers.get(t as usize).into_iter().flatten().copied());
        }
        if out.is_empty() {
            // companion / nested objects
            let d = self.decl(ty);
            for c in self.decls_of(d.file) {
                let cd = self.decl(c);
                if cd.container == Some(ty) && cd.kind == DeclKind::Object {
                    out.extend(self.fqn(cd.file, &format!("{}.{}", cd.fqn, name)));
                }
            }
        }
        out
    }

    fn type_of_decl(&self, d: DeclId) -> Vec<DeclId> {
        let dd = self.decl(d);
        if dd.kind.is_type() {
            return vec![d];
        }
        match &dd.type_ref {
            Some(t) => self.resolve_type_name(dd.file, t, dd.container).0,
            None => vec![],
        }
    }

    /// Innermost-first type declarations enclosing a position.
    fn enclosing_types(&self, file: FileId, row: u32) -> Vec<DeclId> {
        let mut v: Vec<_> = self
            .decls_of(file)
            .filter(|&d| {
                let dd = self.decl(d);
                dd.kind.is_type() && dd.kind != DeclKind::Component && dd.line <= row && row <= dd.end_line
            })
            .collect();
        v.sort_by_key(|&d| std::cmp::Reverse(self.decl(d).line));
        v
    }

    pub fn goto_definition(&self, file: FileId, line: u32, col: u32) -> Option<(String, Res)> {
        let fc = self.open(file)?;
        let p = Point { row: line as usize, column: col as usize };
        let mut node = fc.tree.root_node().descendant_for_point_range(p, p)?;
        if !is_ident(node.kind()) {
            // cursor on a boundary: try the identifier just before
            let p2 = Point { row: line as usize, column: (col as usize).saturating_sub(1) };
            node = fc.tree.root_node().descendant_for_point_range(p2, p2)?;
        }
        if !is_ident(node.kind()) {
            return None;
        }
        let name = text(node, &fc.src).to_string();
        Some((name, self.resolve_node(&fc, node, 0)))
    }

    pub fn resolve_node(&self, fc: &FileCtx, node: Node, depth: u32) -> Res {
        let (t, c) = self.resolve_node_inner(fc, node, depth);
        // Nothing in the indexed code carries this name: it lives in a library / the JDK / stdlib.
        let known = self.by_name.get(text(node, &fc.src)).is_some_and(|v| v.iter().any(|&d| fc.lang.shares_symbols(self.files[self.decl(d).file as usize].lang)));
        if c == Conf::NotFound && t.is_empty() && !known {
            return (t, Conf::External);
        }
        (t, c)
    }

    fn resolve_node_inner(&self, fc: &FileCtx, node: Node, depth: u32) -> Res {
        let src = &fc.src;
        let name = text(node, src);
        let row = node.start_position().row as u32;
        let col = node.start_position().column as u32;
        // On a declaration name: the declaration itself.
        if let Some(d) = self.decls_of(fc.id).find(|&d| self.decl(d).line == row && self.decl(d).col == col) {
            return (vec![Target::Decl(d)], Conf::Exact);
        }
        let Some(parent) = node.parent() else { return (vec![], Conf::NotFound) };
        let decls = |v: Vec<DeclId>| v.into_iter().map(Target::Decl).collect::<Vec<_>>();

        // Member access: receiver.name
        let receiver = match (fc.lang, parent.kind()) {
            (Lang::Kotlin, "navigation_suffix") => parent.parent().filter(|g| g.kind() == "navigation_expression").and_then(|g| g.named_child(0)),
            (Lang::Java, "method_invocation") if same(node, parent.child_by_field_name("name")) => parent.child_by_field_name("object"),
            (Lang::Java, "field_access") if same(node, parent.child_by_field_name("field")) => parent.child_by_field_name("object"),
            (Lang::CSharp, "member_access_expression") if same(node, parent.child_by_field_name("name")) => parent.child_by_field_name("expression"),
            (_, "member_expression") if same(node, parent.child_by_field_name("property")) => parent.child_by_field_name("object"),
            _ => None,
        };
        if let Some(recv) = receiver {
            let tys = self.infer_type(fc, recv, depth + 1);
            let mut v: Vec<DeclId> = tys.iter().flat_map(|&t| self.members_of(t, name)).collect();
            v.dedup();
            if !v.is_empty() {
                return (decls(v), Conf::Exact);
            }
            let ext = self.visible_top_level_functions(fc.id, name);
            if !ext.is_empty() {
                let c = if ext.len() == 1 { Conf::Exact } else { Conf::Ambiguous };
                return (decls(ext), c);
            }
            if !tys.is_empty() {
                // receiver type known but member not in our code (inherited from a library)
                return (vec![], Conf::External);
            }
            // Unknown receiver: any member with this name.
            let v: Vec<_> = self
                .by_name
                .get(name)
                .map(|v| v.as_slice())
                .unwrap_or(&[])
                .iter()
                .copied()
                .filter(|&d| {
                    let dd = self.decl(d);
                    (dd.container.is_some() || dd.kind == DeclKind::Function) && fc.lang.shares_symbols(self.files[dd.file as usize].lang)
                })
                .collect();
            let conf = match v.len() {
                0 => Conf::NotFound,
                1 => Conf::Likely,
                _ => Conf::Ambiguous,
            };
            return (decls(v), conf);
        }

        // Kotlin named argument: `Foo(content = x)` → property `content` of Foo
        if fc.lang == Lang::Kotlin && parent.kind() == "value_argument" && same(node, parent.named_child(0)) && parent.named_child_count() > 1 {
            let call = parent.parent().and_then(|a| a.parent()).and_then(|cs| cs.parent()).filter(|c| c.kind() == "call_expression");
            if let Some(callee) = call.and_then(|c| c.named_child(0)) {
                let ident = match callee.kind() {
                    "navigation_expression" => callee.named_child((callee.named_child_count() as u32).saturating_sub(1)).and_then(|s| s.named_child(0)),
                    "simple_identifier" => Some(callee),
                    _ => None,
                };
                if let Some(ident) = ident {
                    let (targets, conf) = self.resolve_node(fc, ident, depth + 1);
                    let mut v = Vec::new();
                    for t in &targets {
                        if let Target::Decl(d) = t {
                            if self.decl(*d).kind.is_type() {
                                v.extend(self.members_of(*d, name));
                            }
                        }
                    }
                    if !v.is_empty() {
                        return (decls(v), conf.min(Conf::Likely).max(Conf::Exact));
                    }
                    // function parameter: point at the function
                    return (targets, if conf == Conf::Exact { Conf::Likely } else { conf });
                }
            }
        }

        // Qualified names: a.b.C in types / imports
        if matches!(parent.kind(), "user_type" | "identifier" | "qualified_identifier" | "qualified_name" | "scoped_type_identifier" | "scoped_identifier" | "nested_type_identifier") {
            let prefix = src[parent.start_byte()..node.end_byte()].chars().filter(|c| !c.is_whitespace()).collect::<String>();
            if prefix.contains('.') {
                let mut anc = parent.parent();
                while let Some(a) = anc.filter(|a| matches!(a.kind(), "identifier" | "scoped_identifier" | "qualified_identifier" | "qualified_name")) {
                    anc = a.parent();
                }
                let in_import = anc.is_some_and(|g| matches!(g.kind(), "import_header" | "import_declaration" | "package_header" | "package_declaration" | "using_directive"));
                if in_import {
                    let v: Vec<_> = self.fqn(fc.id, &prefix).collect();
                    return if v.is_empty() { (vec![], Conf::External) } else { (decls(v), Conf::Exact) };
                }
                let scope = self.enclosing_types(fc.id, row).first().copied();
                let (v, c) = self.resolve_type_name(fc.id, &prefix, scope);
                return (decls(v), c);
            }
        }

        self.resolve_bare(fc, node, name, depth)
    }

    fn resolve_bare(&self, fc: &FileCtx, node: Node, name: &str, depth: u32) -> Res {
        let row = node.start_position().row as u32;
        let decls = |v: Vec<DeclId>| v.into_iter().map(Target::Decl).collect::<Vec<_>>();
        // 0. the identifier is itself a parameter / local declaration
        if let Some(b) = node.parent().and_then(|p| binding(fc, p, name)).filter(|b| b.name.id() == node.id()) {
            let p = b.name.start_position();
            return (vec![Target::Local { line: p.row as u32, col: p.column as u32 }], Conf::Exact);
        }
        if fc.lang == Lang::Kotlin && name == "it" {
            let mut cur = node.parent();
            while let Some(n) = cur {
                if n.kind() == "lambda_literal" {
                    let p = n.start_position();
                    return (vec![Target::Local { line: p.row as u32, col: p.column as u32 }], Conf::Exact);
                }
                cur = n.parent();
            }
        }
        // 1. locals and parameters
        if let Some(b) = self.find_local(fc, node, name) {
            let p = b.name.start_position();
            return (vec![Target::Local { line: p.row as u32, col: p.column as u32 }], Conf::Exact);
        }
        // 2. members of enclosing types (and their supertypes)
        let enclosing = self.enclosing_types(fc.id, row);
        for &t in &enclosing {
            let v = self.members_of(t, name);
            if !v.is_empty() {
                return (decls(v), Conf::Exact);
            }
        }
        if fc.lang == Lang::CSharp {
            let (v, c) = self.resolve_type_name(fc.id, name, enclosing.first().copied());
            return (decls(v), c);
        }
        if fc.lang.is_typescript() {
            let (v, c) = self.resolve_ts_name(fc.id, name, false);
            return (decls(v), c);
        }
        let f = &self.files[fc.id as usize];
        // 3. explicit import (classes, top-level functions, static imports)
        for imp in &f.imports {
            if imp.local.as_ref() == name {
                let v: Vec<_> = self.fqn(fc.id, &imp.target).collect();
                return if v.is_empty() { (vec![], Conf::External) } else { (decls(v), Conf::Exact) };
            }
        }
        // 4. same package (types and top-level functions)
        let key = if f.package.is_empty() { name.to_string() } else { format!("{}.{}", f.package, name) };
        let v: Vec<_> = self.fqn(fc.id, &key).collect();
        if !v.is_empty() {
            return (decls(v), Conf::Exact);
        }
        // 5. types (nested, wildcard, global)
        let (v, c) = self.resolve_type_name(fc.id, name, enclosing.first().copied());
        if !v.is_empty() || c == Conf::External {
            return (decls(v), c);
        }
        // 6. wildcard-imported top-level functions
        let v: Vec<_> = f.imports.iter().filter(|i| i.local.as_ref() == "*").flat_map(|i| self.fqn(fc.id, &format!("{}.{}", i.target, name))).collect();
        if !v.is_empty() {
            let c = if v.len() == 1 { Conf::Likely } else { Conf::Ambiguous };
            return (decls(v), c);
        }
        let _ = depth;
        // 7. global top-level functions/properties with that name
        let v: Vec<_> = self
            .by_name
            .get(name)
            .map(|v| v.as_slice())
            .unwrap_or(&[])
            .iter()
            .copied()
            .filter(|&d| self.decl(d).container.is_none() && self.files[self.decl(d).file as usize].lang.is_jvm())
            .collect();
        let c = match v.len() {
            0 => Conf::NotFound,
            1 => Conf::Likely,
            _ => Conf::Ambiguous,
        };
        (decls(v), c)
    }

    /// Infer the type declarations of an expression.
    fn infer_type(&self, fc: &FileCtx, expr: Node, depth: u32) -> Vec<DeclId> {
        if depth > 8 {
            return vec![];
        }
        let src = &fc.src;
        let row = expr.start_position().row as u32;
        match expr.kind() {
            "this_expression" | "this" => self.enclosing_types(fc.id, row).into_iter().take(1).collect(),
            k if is_ident(k) => {
                let name = text(expr, src);
                if let Some(b) = self.find_local(fc, expr, name) {
                    if let Some(t) = b.ty {
                        let scope = self.enclosing_types(fc.id, row).first().copied();
                        return self.resolve_type_name(fc.id, &t, scope).0;
                    }
                    if let Some(init) = b.init {
                        return self.infer_type(fc, init, depth + 1);
                    }
                    return vec![];
                }
                let (targets, _) = self.resolve_bare(fc, expr, name, depth + 1);
                let ds: Vec<DeclId> = targets.into_iter().filter_map(|t| if let Target::Decl(d) = t { Some(d) } else { None }).collect();
                if upper(name) && fc.lang != Lang::CSharp {
                    // static access / object / companion: the type itself
                    return ds.into_iter().filter(|&d| self.decl(d).kind.is_type()).collect();
                }
                ds.into_iter().take(1).flat_map(|d| self.type_of_decl(d)).collect()
            }
            "navigation_expression" | "field_access" | "member_expression" | "member_access_expression" => {
                let member = match fc.lang {
                    Lang::Kotlin => expr.named_child((expr.named_child_count() as u32).saturating_sub(1)).and_then(|s| s.named_child(0)),
                    Lang::Java => expr.child_by_field_name("field"),
                    Lang::CSharp => expr.child_by_field_name("name"),
                    _ => expr.child_by_field_name("property"),
                };
                let Some(m) = member else { return vec![] };
                let (targets, _) = self.resolve_node(fc, m, depth + 1);
                self.targets_type(targets)
            }
            "call_expression" | "invocation_expression" => {
                let callee = if fc.lang == Lang::Kotlin { expr.named_child(0) } else { expr.child_by_field_name("function") };
                let Some(callee) = callee else { return vec![] };
                let ident = match callee.kind() {
                    "navigation_expression" => callee.named_child((callee.named_child_count() as u32).saturating_sub(1)).and_then(|s| s.named_child(0)),
                    "member_expression" => callee.child_by_field_name("property"),
                    "member_access_expression" => callee.child_by_field_name("name"),
                    k if is_ident(k) => Some(callee),
                    _ => None,
                };
                let Some(ident) = ident else { return vec![] };
                let (targets, _) = self.resolve_node(fc, ident, depth + 1);
                self.targets_type(targets)
            }
            "method_invocation" => {
                let Some(n) = expr.child_by_field_name("name") else { return vec![] };
                let (targets, _) = self.resolve_node(fc, n, depth + 1);
                self.targets_type(targets)
            }
            "object_creation_expression" => {
                let Some(t) = expr.child_by_field_name("type") else { return vec![] };
                let scope = self.enclosing_types(fc.id, row).first().copied();
                self.resolve_type_name(fc.id, &java_type(t, src), scope).0
            }
            "new_expression" => {
                let Some(t) = expr.child_by_field_name("constructor") else { return vec![] };
                self.resolve_type_name(fc.id, text(t, src), None).0
            }
            _ if expr.named_child_count() == 1 => self.infer_type(fc, expr.named_child(0).unwrap(), depth + 1),
            _ => vec![],
        }
    }

    fn targets_type(&self, targets: Vec<Target>) -> Vec<DeclId> {
        targets
            .into_iter()
            .filter_map(|t| if let Target::Decl(d) = t { Some(d) } else { None })
            .take(1)
            .flat_map(|d| self.type_of_decl(d))
            .collect()
    }

    /// Find a local variable / parameter binding `name` visible at `node`.
    fn find_local<'t>(&self, fc: &'t FileCtx, node: Node<'t>, name: &str) -> Option<Binding<'t>> {
        // Walk up to the nearest function-like scope (stop at type declarations).
        let mut scope = None;
        let mut cur = node.parent();
        while let Some(n) = cur {
            match n.kind() {
                "class_declaration" | "object_declaration" | "interface_declaration" | "struct_declaration" | "enum_declaration" | "record_declaration" | "companion_object" | "class_body" | "source_file" | "program" => break,
                "function_declaration" | "secondary_constructor" | "anonymous_initializer" | "getter" | "setter" | "method_declaration" | "constructor_declaration" | "lambda_expression" | "arrow_function" | "method_definition" | "function_expression" | "lambda_literal" | "anonymous_function" => {
                    scope = Some(n);
                }
                _ => {}
            }
            cur = n.parent();
        }
        let Some(scope) = scope else {
            // constructor parameters (without val/var) are visible in initializers
            let mut cur = node.parent();
            while let Some(n) = cur {
                if n.kind() == "class_declaration" {
                    let mut c = n.walk();
                    let pc = n.named_children(&mut c).find(|x| x.kind() == "primary_constructor")?;
                    let mut c2 = pc.walk();
                    let found = pc.named_children(&mut c2).find_map(|p| binding(fc, p, name));
                    return found;
                }
                cur = n.parent();
            }
            return None;
        };
        let mut best: Option<Binding> = None;
        let mut stack = vec![scope];
        while let Some(n) = stack.pop() {
            if n.start_byte() > node.start_byte() {
                continue;
            }
            if n.id() != scope.id() && matches!(n.kind(), "class_declaration" | "object_declaration" | "class_body" | "object_literal") {
                continue;
            }
            if let Some(b) = binding(fc, n, name) {
                if b.name.id() != node.id() && best.as_ref().is_none_or(|x| x.name.start_byte() < b.name.start_byte()) {
                    best = Some(b);
                }
            }
            let mut c = n.walk();
            for ch in n.named_children(&mut c) {
                stack.push(ch);
            }
        }
        best
    }

    /// All usages of a declaration, ranked: sure → likely → possible.
    pub fn usages(&self, target: DeclId) -> Vec<Usage> {
        let d = self.decl(target).clone();
        let name: &str = &d.name;
        let kebab = kebab(name);
        let mut cand: Vec<FileId> = self.words.get(name).cloned().unwrap_or_default();
        if d.kind == DeclKind::Component {
            cand.extend(self.words.get(kebab.as_str()).cloned().unwrap_or_default());
            cand.sort();
            cand.dedup();
        }
        let overrides: std::collections::HashSet<DeclId> = self.overrides(target).into_iter().collect();
        let mut out: Vec<Usage> = cand
            .par_iter()
            .filter(|&&fid| self.files[d.file as usize].lang.shares_symbols(self.files[fid as usize].lang))
            .flat_map_iter(|&fid| {
                let mut res = Vec::new();
                let Some(fc) = self.open(fid) else { return res.into_iter() };
                let lines: Vec<&str> = fc.src.lines().collect();
                let mut push = |n: Node, kind: UsageKind| {
                    let p = n.start_position();
                    res.push(Usage { file: fid, line: p.row as u32, col: p.column as u32, kind, line_text: lines.get(p.row).unwrap_or(&"").trim().to_string() });
                };
                let mut stack = vec![fc.tree.root_node()];
                while let Some(n) = stack.pop() {
                    if is_ident(n.kind()) && text(n, &fc.src) == name {
                        let in_import = n.parent().and_then(|p| p.parent()).is_some_and(|g| matches!(g.kind(), "import_header" | "import_declaration" | "using_directive"))
                            || n.parent().is_some_and(|p| matches!(p.kind(), "import" | "import_declaration" | "import_specifier" | "using_directive"));
                        let (targets, conf) = self.resolve_node(&fc, n, 0);
                        let is_self = fid == d.file && n.start_position().row as u32 == d.line && n.start_position().column as u32 == d.col;
                        let hit = targets.contains(&Target::Decl(target));
                        let is_override = targets.iter().any(|t| matches!(t, Target::Decl(x) if overrides.contains(x)));
                        if is_self {
                        } else if hit && in_import {
                            push(n, UsageKind::Import);
                        } else if hit || is_override {
                            push(n, match conf {
                                Conf::Exact => UsageKind::Sure,
                                Conf::Likely => UsageKind::Likely,
                                _ => UsageKind::Possible,
                            });
                        } else if targets.is_empty() && conf == Conf::NotFound {
                            push(n, UsageKind::Possible);
                        }
                    }
                    let mut c = n.walk();
                    for ch in n.named_children(&mut c) {
                        stack.push(ch);
                    }
                }
                // Vue templates: tag / identifier matches outside <script>
                if fc.lang == Lang::Vue {
                    let masked = mask_vue(&fc.src);
                    for (row, (orig, m)) in fc.src.lines().zip(masked.lines()).enumerate() {
                        if !m.trim().is_empty() {
                            continue;
                        }
                        for w in [name, kebab.as_str()] {
                            if let Some(col) = find_word(orig, w) {
                                res.push(Usage { file: fid, line: row as u32, col: col as u32, kind: UsageKind::Template, line_text: orig.trim().to_string() });
                                break;
                            }
                        }
                    }
                }
                res.into_iter()
            })
            .collect();
        out.sort_by(|a, b| (a.kind, &self.files[a.file as usize].path, a.line).cmp(&(b.kind, &self.files[b.file as usize].path, b.line)));
        out
    }

    /// Usages of a source file's top-level declarations (a class, functions, etc.).
    /// Keep the strongest result if two declarations lead to the same location.
    pub fn file_usages(&self, file: FileId) -> Vec<Usage> {
        let mut out: Vec<_> = self.decls_of(file)
            .filter(|&d| self.decl(d).container.is_none())
            .flat_map(|d| self.usages(d))
            .collect();
        out.sort_by_key(|u| (u.file, u.line, u.col, u.kind));
        out.dedup_by_key(|u| (u.file, u.line, u.col));
        out.sort_by(|a, b| (a.kind, &self.files[a.file as usize].path, a.line, a.col).cmp(&(b.kind, &self.files[b.file as usize].path, b.line, b.col)));
        out
    }
}

struct Binding<'t> {
    name: Node<'t>,
    ty: Option<String>,
    init: Option<Node<'t>>,
}

/// Is `n` a binding (parameter / local) of `name`?
fn binding<'t>(fc: &'t FileCtx, n: Node<'t>, name: &str) -> Option<Binding<'t>> {
    let src = &fc.src;
    match (fc.lang, n.kind()) {
        (Lang::Kotlin, "parameter" | "variable_declaration" | "class_parameter") => {
            let mut c = n.walk();
            let id = n.named_children(&mut c).find(|x| x.kind() == "simple_identifier")?;
            if text(id, src) != name {
                return None;
            }
            let ty = kt_declared_type(n, src);
            let init = if ty.is_none() && n.kind() == "variable_declaration" {
                // `val x = expr` → property_declaration(variable_declaration, expr)
                n.parent().and_then(|p| {
                    let mut c = p.walk();
                    let v: Vec<Node> = p.named_children(&mut c).collect();
                    v.into_iter().skip_while(|x| x.id() != n.id()).nth(1)
                })
            } else {
                None
            };
            Some(Binding { name: id, ty, init })
        }
        (Lang::Java, "formal_parameter" | "catch_formal_parameter" | "enhanced_for_statement" | "spread_parameter") | (Lang::CSharp, "parameter") => {
            let id = n.child_by_field_name("name")?;
            if text(id, src) != name {
                return None;
            }
            Some(Binding { name: id, ty: n.child_by_field_name("type").map(|t| java_type(t, src)), init: None })
        }
        (Lang::Java | Lang::CSharp, "variable_declarator") => {
            let id = n.child_by_field_name("name")?;
            if text(id, src) != name {
                return None;
            }
            let ty = n.parent().and_then(|p| p.child_by_field_name("type")).map(|t| java_type(t, src)).filter(|t| t != "var");
            let init = if fc.lang == Lang::CSharp {
                let mut c = n.walk();
                n.named_children(&mut c).find(|ch| ch.start_byte() >= id.end_byte() && !ch.is_extra())
            } else {
                n.child_by_field_name("value")
            };
            Some(Binding { name: id, ty, init })
        }
        (Lang::Java, "lambda_expression") => {
            let ps = n.child_by_field_name("parameters")?;
            let mut c = ps.walk();
            let id = if ps.kind() == "identifier" { Some(ps) } else { ps.named_children(&mut c).find(|x| x.kind() == "identifier" && text(*x, src) == name) }?;
            (text(id, src) == name).then_some(Binding { name: id, ty: None, init: None })
        }
        (_, "required_parameter" | "optional_parameter") => {
            let id = n.child_by_field_name("pattern")?;
            if id.kind() != "identifier" || text(id, src) != name {
                return None;
            }
            let ty = n.child_by_field_name("type").map(|t| text(t, src).trim_start_matches(':').to_string());
            Some(Binding { name: id, ty, init: None })
        }
        (Lang::TypeScript | Lang::Tsx | Lang::Vue, "variable_declarator") => {
            let id = n.child_by_field_name("name")?;
            if id.kind() != "identifier" || text(id, src) != name {
                return None;
            }
            let ty = n.child_by_field_name("type").map(|t| text(t, src).trim_start_matches(':').to_string());
            Some(Binding { name: id, ty, init: n.child_by_field_name("value") })
        }
        _ => None,
    }
}

fn kebab(name: &str) -> String {
    let mut s = String::new();
    for (i, c) in name.chars().enumerate() {
        if c.is_ascii_uppercase() {
            if i > 0 {
                s.push('-');
            }
            s.push(c.to_ascii_lowercase());
        } else {
            s.push(c);
        }
    }
    s
}

fn find_word(line: &str, w: &str) -> Option<usize> {
    let b = line.as_bytes();
    let is_w = |c: u8| c.is_ascii_alphanumeric() || c == b'_' || c == b'-';
    let mut start = 0;
    while let Some(off) = line[start..].find(w) {
        let i = start + off;
        let before = i == 0 || !is_w(b[i - 1]);
        let after = i + w.len() >= b.len() || !is_w(b[i + w.len()]);
        if before && after {
            return Some(i);
        }
        start = i + 1;
    }
    None
}

/// What sits under the cursor and where it leads.
#[derive(Debug, Clone)]
pub struct Resolution {
    pub name: String,
    /// 0-based line and byte columns of the identifier under the cursor.
    pub line: u32,
    pub col_start: u32,
    pub col_end: u32,
    pub targets: Vec<Target>,
    pub conf: Conf,
    /// The identifier is the name of this declaration itself.
    pub declaration: Option<DeclId>,
}

impl Index {
    /// Parse already-loaded source for `file` (no disk read).
    pub fn ctx_from_source(&self, file: FileId, src: String) -> Option<FileCtx> {
        let lang = self.files.get(file as usize)?.lang;
        let tree = parse(lang, &src)?;
        Some(FileCtx { id: file, lang, src, tree })
    }

    /// Resolve the identifier at a 0-based line / byte column.
    pub fn resolve_at(&self, fc: &FileCtx, line: u32, col: u32) -> Option<Resolution> {
        let p = Point { row: line as usize, column: col as usize };
        let root = fc.tree.root_node();
        let mut node = root.descendant_for_point_range(p, p)?;
        if !is_ident(node.kind()) && col > 0 {
            let p2 = Point { row: line as usize, column: col as usize - 1 };
            node = root.descendant_for_point_range(p2, p2)?;
        }
        if !is_ident(node.kind()) {
            return None;
        }
        let start = node.start_position();
        let declaration = self
            .decls_of(fc.id)
            .find(|&d| self.decl(d).line == start.row as u32 && self.decl(d).col == start.column as u32);
        let (targets, conf) = self.resolve_node(fc, node, 0);
        Some(Resolution {
            name: text(node, &fc.src).to_string(),
            line: start.row as u32,
            col_start: start.column as u32,
            col_end: node.end_position().column as u32,
            targets,
            conf,
            declaration,
        })
    }

    /// Location of a target (file, 0-based line, byte column).
    pub fn target_location(&self, file: FileId, t: &Target) -> (FileId, u32, u32) {
        match t {
            Target::Decl(d) => {
                let d = self.decl(*d);
                (d.file, d.line, d.col)
            }
            Target::Local { line, col } => (file, *line, *col),
        }
    }
}
