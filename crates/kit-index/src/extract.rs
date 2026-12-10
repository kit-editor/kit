use crate::{DeclKind, Import, Lang};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use tree_sitter::{Node, Parser, Tree};

mod csharp;

pub(crate) struct RawDecl {
    pub name: Box<str>,
    pub fqn: Box<str>,
    pub kind: DeclKind,
    pub line: u32,
    pub col: u32,
    pub end_line: u32,
    pub container: Option<usize>,
    pub supertypes: Vec<Box<str>>,
    pub type_ref: Option<Box<str>>,
}

pub(crate) struct FileResult {
    pub path: PathBuf,
    pub lang: Lang,
    pub package: Box<str>,
    pub imports: Vec<Import>,
    pub decls: Vec<RawDecl>,
    pub words: Vec<Box<str>>,
    pub lines: u32,
    pub bytes: u32,
    pub error_nodes: u32,
    pub gone: bool,
}

impl FileResult {
    pub fn gone(path: PathBuf, lang: Lang) -> Self {
        Self { path, lang, package: "".into(), imports: Vec::new(), decls: Vec::new(), words: Vec::new(), lines: 0, bytes: 0, error_nodes: 0, gone: true }
    }
}

pub fn language(lang: Lang) -> tree_sitter::Language {
    match lang {
        Lang::Kotlin => tree_sitter_kotlin_sg::LANGUAGE.into(),
        Lang::Java => tree_sitter_java::LANGUAGE.into(),
        Lang::CSharp => tree_sitter_c_sharp::LANGUAGE.into(),
        Lang::TypeScript | Lang::Vue => tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
        Lang::Tsx => tree_sitter_typescript::LANGUAGE_TSX.into(),
    }
}

thread_local! {
    static PARSERS: RefCell<HashMap<Lang, Parser>> = RefCell::new(HashMap::new());
}

/// Parse a file. For Vue, everything outside `<script>` blocks is blanked out
/// (newlines kept) so positions in the tree match the original file.
pub(crate) fn parse(lang: Lang, src: &str) -> Option<Tree> {
    let masked;
    let text: &str = if lang == Lang::Vue {
        masked = mask_vue(src);
        &masked
    } else {
        src
    };
    PARSERS.with(|ps| {
        let mut ps = ps.borrow_mut();
        let p = ps.entry(lang).or_insert_with(|| {
            let mut p = Parser::new();
            p.set_language(&language(lang)).expect("grammar version");
            p
        });
        p.parse(text, None)
    })
}

pub(crate) fn mask_vue(src: &str) -> String {
    let b = src.as_bytes();
    let mut out: Vec<u8> = b.iter().map(|&c| if c == b'\n' { b'\n' } else { b' ' }).collect();
    let mut i = 0;
    while let Some(off) = find(&b[i..], b"<script") {
        let start = i + off;
        let Some(gt) = find(&b[start..], b">") else { break };
        let body = start + gt + 1;
        let Some(end_off) = find(&b[body..], b"</script>") else { break };
        let end = body + end_off;
        out[body..end].copy_from_slice(&b[body..end]);
        i = end + 9;
    }
    // Only ASCII spaces were substituted for whole UTF-8 sequences or bytes copied verbatim.
    String::from_utf8(out).unwrap_or_default()
}

fn find(h: &[u8], n: &[u8]) -> Option<usize> {
    h.windows(n.len()).position(|w| w == n)
}

pub(crate) fn text<'a>(n: Node, src: &'a str) -> &'a str {
    &src[n.byte_range()]
}

/// Strip generics, nullability and whitespace: `Map<K, V>?` → `Map`.
pub(crate) fn clean_type(t: &str) -> String {
    let t = t.split('<').next().unwrap_or(t);
    t.chars().filter(|c| !c.is_whitespace() && *c != '?' && *c != '!').collect()
}

pub fn count_errors(tree: &Tree) -> u32 {
    let root = tree.root_node();
    if !root.has_error() {
        return 0;
    }
    let mut n = 0;
    let mut c = root.walk();
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        if node.is_error() || node.is_missing() {
            n += 1;
            continue;
        }
        if node.has_error() {
            for ch in node.children(&mut c) {
                stack.push(ch);
            }
        }
    }
    n
}

pub(crate) fn words(src: &str) -> Vec<Box<str>> {
    let b = src.as_bytes();
    let mut set: HashSet<&str> = HashSet::new();
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if c.is_ascii_alphabetic() || c == b'_' || c == b'$' {
            let s = i;
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_' || b[i] == b'$') {
                i += 1;
            }
            if i - s >= 2 {
                set.insert(&src[s..i]);
            }
        } else {
            i += 1;
        }
    }
    set.into_iter().map(Into::into).collect()
}

struct Ctx<'a> {
    src: &'a str,
    lang: Lang,
    prefix_root: String,
    decls: Vec<RawDecl>,
    imports: Vec<Import>,
    package: String,
}

impl Ctx<'_> {
    fn push(
        &mut self,
        name_node: Node,
        name: &str,
        kind: DeclKind,
        full: Node,
        container: Option<usize>,
        supertypes: Vec<Box<str>>,
        type_ref: Option<String>,
    ) -> usize {
        let fqn = match container {
            Some(c) => format!("{}.{}", self.decls[c].fqn, name),
            None if self.prefix_root.is_empty() => name.to_string(),
            None => format!("{}{}{}", self.prefix_root, if self.lang.is_typescript() { "#" } else { "." }, name),
        };
        let p = name_node.start_position();
        self.decls.push(RawDecl {
            name: name.into(),
            fqn: fqn.into(),
            kind,
            line: p.row as u32,
            col: p.column as u32,
            end_line: full.end_position().row as u32,
            container,
            supertypes,
            type_ref: type_ref.map(|t| clean_type(&t).into_boxed_str()).filter(|t| !t.is_empty()),
        });
        self.decls.len() - 1
    }
}

pub(crate) fn extract_file(path: PathBuf, lang: Lang, src: &str) -> FileResult {
    let tree = parse(lang, src);
    let mut ctx = Ctx {
        src,
        lang,
        prefix_root: String::new(),
        decls: Vec::new(),
        imports: Vec::new(),
        package: String::new(),
    };
    let mut error_nodes = 0;
    if let Some(tree) = &tree {
        error_nodes = count_errors(tree);
        let root = tree.root_node();
        match lang {
            Lang::Kotlin | Lang::Java => {
                // package first so FQNs are right
                let mut c = root.walk();
                for ch in root.named_children(&mut c) {
                    if ch.kind() == "package_header" || ch.kind() == "package_declaration" {
                        ctx.package = text(ch, src)
                            .trim_start_matches("package")
                            .trim()
                            .trim_end_matches(';')
                            .chars()
                            .filter(|c| !c.is_whitespace())
                            .collect();
                    }
                }
                ctx.prefix_root = ctx.package.clone();
                if lang == Lang::Kotlin {
                    kotlin(root, &mut ctx, None);
                } else {
                    java(root, &mut ctx, None);
                }
            }
            Lang::CSharp => csharp::extract(root, &mut ctx, None),
            Lang::TypeScript | Lang::Tsx | Lang::Vue => {
                let module = path.with_extension("").to_string_lossy().replace('\\', "/");
                ctx.package = module.clone();
                ctx.prefix_root = module;
                if lang == Lang::Vue {
                    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("Component").to_string();
                    let fqn = format!("{}#{}", ctx.prefix_root, stem);
                    ctx.decls.push(RawDecl {
                        name: stem.into(),
                        fqn: fqn.into(),
                        kind: DeclKind::Component,
                        line: 0,
                        col: 0,
                        end_line: src.lines().count() as u32,
                        container: None,
                        supertypes: Vec::new(),
                        type_ref: None,
                    });
                }
                ts(root, &mut ctx, None);
            }
        }
    }
    FileResult {
        lang,
        package: ctx.package.into(),
        imports: ctx.imports,
        decls: ctx.decls,
        words: words(src),
        lines: src.lines().count() as u32,
        bytes: src.len() as u32,
        error_nodes,
        path,
        gone: false,
    }
}

// ---------------------------------------------------------------- Kotlin ---
// Tree shapes follow the fwcd grammar lineage (tree-sitter-kotlin-sg).

fn kt_user_type(n: Node, src: &str) -> String {
    // user_type: type_identifier ('.' type_identifier)* type_arguments?
    let mut parts = Vec::new();
    let mut c = n.walk();
    for ch in n.named_children(&mut c) {
        if ch.kind() == "type_identifier" {
            parts.push(text(ch, src));
        }
    }
    if parts.is_empty() { clean_type(text(n, src)) } else { parts.join(".") }
}

fn kt_first_user_type(n: Node, src: &str) -> Option<String> {
    if n.kind() == "user_type" {
        return Some(kt_user_type(n, src));
    }
    let mut c = n.walk();
    for ch in n.named_children(&mut c) {
        if matches!(ch.kind(), "type_arguments" | "function_body" | "value_arguments" | "class_body" | "call_suffix") {
            continue;
        }
        if let Some(t) = kt_first_user_type(ch, src) {
            return Some(t);
        }
    }
    None
}

fn kt_supertypes(n: Node, src: &str) -> Vec<Box<str>> {
    let mut out = Vec::new();
    let mut c = n.walk();
    for spec in n.named_children(&mut c) {
        if spec.kind() == "delegation_specifier" {
            if let Some(t) = kt_first_user_type(spec, src) {
                out.push(t.into());
            }
        }
    }
    out
}

/// Type annotation of a parameter / variable / function return: the first
/// user_type or nullable_type that is a direct child.
pub(crate) fn kt_declared_type(n: Node, src: &str) -> Option<String> {
    let mut c = n.walk();
    for ch in n.named_children(&mut c) {
        match ch.kind() {
            "user_type" => return Some(kt_user_type(ch, src)),
            "nullable_type" | "not_nullable_type" | "parenthesized_type" => return kt_first_user_type(ch, src),
            _ => {}
        }
    }
    None
}

fn kt_name<'t>(n: Node<'t>, kind: &str) -> Option<Node<'t>> {
    let mut c = n.walk();
    let r = n.named_children(&mut c).find(|x| x.kind() == kind);
    r
}

fn kotlin(node: Node, ctx: &mut Ctx, container: Option<usize>) {
    let src = ctx.src;
    let mut c = node.walk();
    for ch in node.named_children(&mut c) {
        match ch.kind() {
            "import_list" => kotlin(ch, ctx, container),
            "import_header" => {
                let Some(id) = kt_name(ch, "identifier") else { continue };
                let q: String = text(id, src).chars().filter(|c| !c.is_whitespace()).collect();
                let wildcard = kt_name(ch, "wildcard_import").is_some();
                let alias = kt_name(ch, "import_alias").and_then(|a| kt_name(a, "type_identifier")).map(|a| text(a, src).to_string());
                let last = q.rsplit('.').next().unwrap_or(&q).to_string();
                ctx.imports.push(Import {
                    local: if wildcard { "*".into() } else { alias.unwrap_or(last.clone()).into() },
                    imported: if wildcard { "*".into() } else { last.into() },
                    target: q.into(),
                });
            }
            "class_declaration" | "object_declaration" | "companion_object" => {
                let name_node = kt_name(ch, "type_identifier");
                let name = name_node.map(|n| text(n, src)).unwrap_or("Companion");
                let head = &src[ch.start_byte()..name_node.map_or(ch.start_byte(), |n| n.start_byte())];
                let kind = if ch.kind() != "class_declaration" {
                    DeclKind::Object
                } else if has_word(head, "interface") {
                    DeclKind::Interface
                } else if has_word(head, "enum") {
                    DeclKind::Enum
                } else if has_word(head, "annotation") {
                    DeclKind::Annotation
                } else {
                    DeclKind::Class
                };
                let sup = kt_supertypes(ch, src);
                let id = ctx.push(name_node.unwrap_or(ch), name, kind, ch, container, sup, None);
                kotlin(ch, ctx, Some(id));
            }
            "class_body" | "enum_class_body" => kotlin(ch, ctx, container),
            "primary_constructor" => {
                // `class X(private val repo: Repo)` → properties
                let mut c2 = ch.walk();
                for p in ch.named_children(&mut c2) {
                    if p.kind() != "class_parameter" || kt_name(p, "binding_pattern_kind").is_none() {
                        continue;
                    }
                    if let Some(nn) = kt_name(p, "simple_identifier") {
                        let ty = kt_declared_type(p, src);
                        ctx.push(nn, text(nn, src), DeclKind::Property, p, container, Vec::new(), ty);
                    }
                }
            }
            "function_declaration" => {
                if let Some(nn) = kt_name(ch, "simple_identifier") {
                    // return type = type after the parameter list
                    let mut ret = None;
                    let mut after_params = false;
                    let mut c2 = ch.walk();
                    for x in ch.named_children(&mut c2) {
                        if x.kind() == "function_value_parameters" {
                            after_params = true;
                        } else if after_params && matches!(x.kind(), "user_type" | "nullable_type") {
                            ret = if x.kind() == "user_type" { Some(kt_user_type(x, src)) } else { kt_first_user_type(x, src) };
                            break;
                        }
                    }
                    ctx.push(nn, text(nn, src), DeclKind::Function, ch, container, Vec::new(), ret);
                }
            }
            "property_declaration" => {
                if let Some(v) = kt_name(ch, "variable_declaration") {
                    if let Some(nn) = kt_name(v, "simple_identifier") {
                        let ty = kt_declared_type(v, src).or_else(|| kt_ctor_type(ch, src));
                        ctx.push(nn, text(nn, src), DeclKind::Property, ch, container, Vec::new(), ty);
                    }
                }
            }
            "type_alias" => {
                if let Some(nn) = kt_name(ch, "type_identifier") {
                    let aliased = {
                        let mut c2 = ch.walk();
                        ch.named_children(&mut c2)
                            .filter(|x| matches!(x.kind(), "user_type" | "nullable_type"))
                            .last()
                            .and_then(|x| kt_first_user_type(x, src))
                    };
                    ctx.push(nn, text(nn, src), DeclKind::TypeAlias, ch, container, aliased.map(|t| vec![t.into_boxed_str()]).unwrap_or_default(), None);
                }
            }
            "enum_entry" => {
                if let Some(nn) = kt_name(ch, "simple_identifier") {
                    ctx.push(nn, text(nn, src), DeclKind::EnumEntry, ch, container, Vec::new(), None);
                }
            }
            "ERROR" | "source_file" => kotlin(ch, ctx, container),
            _ => {}
        }
    }
}

/// `val x = Foo(...)` → Foo (constructor call with an uppercase callee).
fn kt_ctor_type(prop: Node, src: &str) -> Option<String> {
    let call = kt_name(prop, "call_expression")?;
    let callee = call.named_child(0)?;
    let t = text(callee, src);
    (callee.kind() == "simple_identifier" && t.starts_with(|c: char| c.is_ascii_uppercase())).then(|| t.to_string())
}

fn has_word(hay: &str, w: &str) -> bool {
    hay.split(|c: char| !c.is_alphanumeric() && c != '_').any(|x| x == w)
}

// ------------------------------------------------------------------ Java ---

pub(crate) fn java_type(n: Node, src: &str) -> String {
    match n.kind() {
        "generic_type" => n.named_child(0).map(|x| java_type(x, src)).unwrap_or_default(),
        "array_type" => n.child_by_field_name("element").map(|x| java_type(x, src)).unwrap_or_default(),
        _ => clean_type(text(n, src)),
    }
}

fn java_type_list(n: Node, src: &str, out: &mut Vec<Box<str>>) {
    let mut c = n.walk();
    for ch in n.named_children(&mut c) {
        match ch.kind() {
            "type_list" => java_type_list(ch, src, out),
            "type_identifier" | "scoped_type_identifier" | "generic_type" => out.push(java_type(ch, src).into()),
            _ => {}
        }
    }
}

fn java(node: Node, ctx: &mut Ctx, container: Option<usize>) {
    let src = ctx.src;
    let mut c = node.walk();
    for ch in node.named_children(&mut c) {
        match ch.kind() {
            "import_declaration" => {
                let t = text(ch, src);
                let body: String = t
                    .trim_start_matches("import")
                    .trim()
                    .trim_end_matches(';')
                    .trim_start_matches("static")
                    .chars()
                    .filter(|c| !c.is_whitespace())
                    .collect();
                let wildcard = body.ends_with(".*");
                let target = body.trim_end_matches(".*").to_string();
                let last = target.rsplit('.').next().unwrap_or(&target).to_string();
                ctx.imports.push(Import {
                    local: if wildcard { "*".into() } else { last.clone().into() },
                    imported: if wildcard { "*".into() } else { last.into() },
                    target: target.into(),
                });
            }
            "class_declaration" | "interface_declaration" | "enum_declaration" | "record_declaration" | "annotation_type_declaration" => {
                let Some(nn) = ch.child_by_field_name("name") else { continue };
                let kind = match ch.kind() {
                    "interface_declaration" => DeclKind::Interface,
                    "enum_declaration" => DeclKind::Enum,
                    "annotation_type_declaration" => DeclKind::Annotation,
                    _ => DeclKind::Class,
                };
                let mut sup = Vec::new();
                if let Some(s) = ch.child_by_field_name("superclass") {
                    java_type_list(s, src, &mut sup);
                }
                if let Some(s) = ch.child_by_field_name("interfaces") {
                    java_type_list(s, src, &mut sup);
                }
                let mut c2 = ch.walk();
                for x in ch.named_children(&mut c2) {
                    if x.kind() == "extends_interfaces" {
                        java_type_list(x, src, &mut sup);
                    }
                }
                let id = ctx.push(nn, text(nn, src), kind, ch, container, sup, None);
                if let Some(body) = ch.child_by_field_name("body") {
                    java(body, ctx, Some(id));
                }
            }
            "method_declaration" => {
                if let Some(nn) = ch.child_by_field_name("name") {
                    let ret = ch.child_by_field_name("type").map(|t| java_type(t, src));
                    ctx.push(nn, text(nn, src), DeclKind::Function, ch, container, Vec::new(), ret);
                }
            }
            "field_declaration" | "constant_declaration" => {
                let ty = ch.child_by_field_name("type").map(|t| java_type(t, src));
                let mut c2 = ch.walk();
                for d in ch.children_by_field_name("declarator", &mut c2) {
                    if let Some(nn) = d.child_by_field_name("name") {
                        ctx.push(nn, text(nn, src), DeclKind::Property, ch, container, Vec::new(), ty.clone());
                    }
                }
            }
            "enum_constant" => {
                if let Some(nn) = ch.child_by_field_name("name") {
                    ctx.push(nn, text(nn, src), DeclKind::EnumEntry, ch, container, Vec::new(), None);
                }
            }
            "class_body" | "interface_body" | "enum_body" | "enum_body_declarations" | "program" | "ERROR" => java(ch, ctx, container),
            _ => {}
        }
    }
}

// ------------------------------------------------------------ TypeScript ---

fn ts(node: Node, ctx: &mut Ctx, container: Option<usize>) {
    let src = ctx.src;
    let mut c = node.walk();
    for ch in node.named_children(&mut c) {
        match ch.kind() {
            "import_statement" => {
                let Some(source) = ch.child_by_field_name("source") else { continue };
                let module: Box<str> = text(source, src).trim_matches(|c| c == '"' || c == '\'' || c == '`').into();
                let mut c2 = ch.walk();
                for clause in ch.named_children(&mut c2) {
                    if clause.kind() != "import_clause" {
                        continue;
                    }
                    let mut c3 = clause.walk();
                    for x in clause.named_children(&mut c3) {
                        match x.kind() {
                            "identifier" => ctx.imports.push(Import { target: module.clone(), local: text(x, src).into(), imported: "default".into() }),
                            "namespace_import" => {
                                let mut c4 = x.walk();
                                if let Some(id) = x.named_children(&mut c4).find(|y| y.kind() == "identifier") {
                                    ctx.imports.push(Import { target: module.clone(), local: text(id, src).into(), imported: "*".into() });
                                }
                            }
                            "named_imports" => {
                                let mut c4 = x.walk();
                                for spec in x.named_children(&mut c4) {
                                    if spec.kind() != "import_specifier" {
                                        continue;
                                    }
                                    let Some(name) = spec.child_by_field_name("name") else { continue };
                                    let alias = spec.child_by_field_name("alias").unwrap_or(name);
                                    ctx.imports.push(Import { target: module.clone(), local: text(alias, src).into(), imported: text(name, src).into() });
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }
            "class_declaration" | "abstract_class_declaration" | "interface_declaration" => {
                let Some(nn) = ch.child_by_field_name("name") else { continue };
                let kind = if ch.kind() == "interface_declaration" { DeclKind::Interface } else { DeclKind::Class };
                let mut sup = Vec::new();
                let mut c2 = ch.walk();
                for x in ch.named_children(&mut c2) {
                    if matches!(x.kind(), "class_heritage" | "extends_type_clause") {
                        ts_heritage(x, src, &mut sup);
                    }
                }
                let id = ctx.push(nn, text(nn, src), kind, ch, container, sup, None);
                if let Some(body) = ch.child_by_field_name("body") {
                    ts(body, ctx, Some(id));
                }
            }
            "function_declaration" | "generator_function_declaration" | "function_signature" => {
                if let Some(nn) = ch.child_by_field_name("name") {
                    let ret = ch.child_by_field_name("return_type").map(|t| text(t, src).trim_start_matches(':').to_string());
                    ctx.push(nn, text(nn, src), DeclKind::Function, ch, container, Vec::new(), ret);
                }
            }
            "method_definition" | "method_signature" | "abstract_method_signature" => {
                if let Some(nn) = ch.child_by_field_name("name") {
                    let ret = ch.child_by_field_name("return_type").map(|t| text(t, src).trim_start_matches(':').to_string());
                    ctx.push(nn, text(nn, src), DeclKind::Function, ch, container, Vec::new(), ret);
                }
            }
            "public_field_definition" | "property_signature" => {
                if let Some(nn) = ch.child_by_field_name("name") {
                    let ty = ch.child_by_field_name("type").map(|t| text(t, src).trim_start_matches(':').to_string());
                    ctx.push(nn, text(nn, src), DeclKind::Property, ch, container, Vec::new(), ty);
                }
            }
            "type_alias_declaration" => {
                if let Some(nn) = ch.child_by_field_name("name") {
                    ctx.push(nn, text(nn, src), DeclKind::TypeAlias, ch, container, Vec::new(), None);
                }
            }
            "enum_declaration" => {
                if let Some(nn) = ch.child_by_field_name("name") {
                    ctx.push(nn, text(nn, src), DeclKind::Enum, ch, container, Vec::new(), None);
                }
            }
            "lexical_declaration" | "variable_declaration" if container.is_none() || ctx.lang == Lang::Vue => {
                let mut c2 = ch.walk();
                for d in ch.named_children(&mut c2) {
                    if d.kind() != "variable_declarator" {
                        continue;
                    }
                    let Some(nn) = d.child_by_field_name("name") else { continue };
                    if nn.kind() != "identifier" {
                        continue;
                    }
                    let is_fn = d.child_by_field_name("value").is_some_and(|v| matches!(v.kind(), "arrow_function" | "function_expression" | "function"));
                    let ty = d.child_by_field_name("type").map(|t| text(t, src).trim_start_matches(':').to_string());
                    let kind = if is_fn { DeclKind::Function } else { DeclKind::Property };
                    ctx.push(nn, text(nn, src), kind, d, container, Vec::new(), ty);
                }
            }
            "export_statement" | "program" | "class_body" | "interface_body" | "object_type" | "ambient_declaration" | "ERROR" => {
                ts(ch, ctx, container)
            }
            "module" | "internal_module" => {
                if let Some(body) = ch.child_by_field_name("body") {
                    ts(body, ctx, container);
                }
            }
            "statement_block" if ctx.lang == Lang::Vue && container.is_none() => {}
            _ => {}
        }
    }
}

fn ts_heritage(n: Node, src: &str, out: &mut Vec<Box<str>>) {
    let mut c = n.walk();
    for ch in n.named_children(&mut c) {
        match ch.kind() {
            "extends_clause" | "implements_clause" | "extends_type_clause" => ts_heritage(ch, src, out),
            "identifier" | "type_identifier" | "nested_type_identifier" | "member_expression" => out.push(clean_type(text(ch, src)).into()),
            "generic_type" => {
                if let Some(x) = ch.named_child(0) {
                    out.push(clean_type(text(x, src)).into())
                }
            }
            _ => {}
        }
    }
}
