use super::{Ctx, DeclKind, Import, clean_type, text};
use tree_sitter::Node;

fn qualified(node: Node, src: &str) -> String {
    clean_type(text(node, src)).trim_start_matches("global::").to_owned()
}

fn base_types(node: Node, src: &str) -> Vec<Box<str>> {
    let mut cursor = node.walk();
    let Some(bases) = node.named_children(&mut cursor).find(|n| n.kind() == "base_list") else {
        return Vec::new();
    };
    bases.named_children(&mut bases.walk())
        .filter(|n| !n.is_extra() && n.kind() != "argument_list")
        .map(|n| qualified(n.child_by_field_name("type").unwrap_or(n), src).into())
        .collect()
}

fn using(node: Node, ctx: &mut Ctx) {
    let alias = node.child_by_field_name("name");
    let mut cursor = node.walk();
    let Some(target) = node.named_children(&mut cursor).filter(|n| !n.is_extra() && Some(*n) != alias).last() else {
        return;
    };
    let local = alias.map(|n| text(n, ctx.src)).unwrap_or("*");
    ctx.imports.push(Import {
        target: qualified(target, ctx.src).into(),
        local: local.into(),
        imported: local.into(),
    });
}

pub(super) fn extract(node: Node, ctx: &mut Ctx, container: Option<usize>) {
    let src = ctx.src;
    let mut cursor = node.walk();
    for ch in node.named_children(&mut cursor) {
        let name = ch.child_by_field_name("name");
        match ch.kind() {
            "using_directive" => using(ch, ctx),
            "namespace_declaration" | "file_scoped_namespace_declaration" => {
                let Some(name) = name else { continue };
                let previous = ctx.prefix_root.clone();
                if !ctx.prefix_root.is_empty() {
                    ctx.prefix_root.push('.');
                }
                ctx.prefix_root.push_str(&qualified(name, src));
                if let Some(body) = ch.child_by_field_name("body") {
                    extract(body, ctx, container);
                    ctx.prefix_root = previous;
                } else {
                    // A file-scoped namespace owns the siblings following its semicolon.
                    ctx.package = ctx.prefix_root.clone();
                }
            }
            "class_declaration" | "struct_declaration" | "interface_declaration" | "record_declaration" | "enum_declaration" | "delegate_declaration" => {
                let Some(name) = name else { continue };
                let kind = match ch.kind() {
                    "struct_declaration" => DeclKind::Struct,
                    "interface_declaration" => DeclKind::Interface,
                    "record_declaration" => DeclKind::Record,
                    "enum_declaration" => DeclKind::Enum,
                    "delegate_declaration" => DeclKind::Delegate,
                    _ => DeclKind::Class,
                };
                let id = ctx.push(name, text(name, src), kind, ch, container, base_types(ch, src), None);
                if let Some(body) = ch.child_by_field_name("body") {
                    extract(body, ctx, Some(id));
                }
            }
            "method_declaration" | "constructor_declaration" | "property_declaration" | "event_declaration" | "enum_member_declaration" => {
                let Some(name) = name else { continue };
                let kind = match ch.kind() {
                    "property_declaration" | "event_declaration" => DeclKind::Property,
                    "enum_member_declaration" => DeclKind::EnumEntry,
                    _ => DeclKind::Function,
                };
                let ty = ch.child_by_field_name("returns").or_else(|| ch.child_by_field_name("type"));
                ctx.push(name, text(name, src), kind, ch, container, Vec::new(), ty.map(|n| qualified(n, src)));
            }
            "field_declaration" | "event_field_declaration" => {
                let mut fields = ch.walk();
                let Some(vars) = ch.named_children(&mut fields).find(|n| n.kind() == "variable_declaration") else { continue };
                let ty = vars.child_by_field_name("type").map(|n| qualified(n, src));
                for var in vars.named_children(&mut vars.walk()).filter(|n| n.kind() == "variable_declarator") {
                    if let Some(name) = var.child_by_field_name("name") {
                        ctx.push(name, text(name, src), DeclKind::Property, ch, container, Vec::new(), ty.clone());
                    }
                }
            }
            "preproc_if" | "preproc_elif" | "preproc_else" | "ERROR" => extract(ch, ctx, container),
            _ => {}
        }
    }
}
