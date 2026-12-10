//! IntelliJ "New UI" icons (Apache-2.0, JetBrains; see assets/icons/SOURCE), embedded and
//! rasterised once at 2× so they stay crisp on Retina.

use gpui_kit::*;
use kit_index::{DeclKind, FileId, Index, Lang};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

macro_rules! icons {
    ($($name:literal),* $(,)?) => {
        &[$((
            $name,
            include_bytes!(concat!("../assets/icons/", $name, ".svg")) as &[u8],
            include_bytes!(concat!("../assets/icons/", $name, "_dark.svg")) as &[u8],
        )),*]
    };
}

/// (name, light svg, dark svg)
static ICONS: &[(&str, &[u8], &[u8])] = icons![
    "abstractClassKotlin", "annotation", "annotationKotlin", "archive", "class", "classAbstract", "classKotlin",
    "config", "css", "docker", "editorConfig", "enum", "enumKotlin", "field", "fieldValueKotlin", "folder",
    "function", "functionKotlin", "gitignore", "gradle", "graphql", "groovy", "html", "image", "interface",
    "interfaceKotlin", "java", "javaScript", "json", "kotlin", "kotlinGradleScript", "kotlinScript", "markdown",
    "method", "module", "objectKotlin", "package", "properties", "property", "resourcesRoot", "shell",
    "sourceRoot", "sql", "testRoot", "text", "toml", "typeAlias", "typeScript", "unknown", "variable", "vue",
    "xml", "yaml",
];

thread_local! {
    static CACHE: RefCell<HashMap<(&'static str, bool), Option<Arc<RenderImage>>>> = RefCell::new(HashMap::new());
}

fn image(name: &'static str, cx: &App) -> Option<Arc<RenderImage>> {
    use gpui_kit::component::ActiveTheme;
    let dark = cx.theme().is_dark();
    CACHE.with(|c| {
        c.borrow_mut()
            .entry((name, dark))
            .or_insert_with(|| {
                let entry = ICONS.iter().find(|e| e.0 == name).or_else(|| ICONS.iter().find(|e| e.0 == "unknown"))?;
                let bytes = if dark { entry.2 } else { entry.1 };
                cx.svg_renderer().render_single_frame(bytes, 2.0).ok()
            })
            .clone()
    })
}

/// A 16 px icon (or an empty spacer if it failed to load).
pub fn icon(name: &'static str, cx: &App) -> AnyElement {
    match image(name, cx) {
        Some(img_data) => img(ImageSource::Render(img_data)).size(px(16.)).flex_none().into_any_element(),
        None => div().size(px(16.)).flex_none().into_any_element(),
    }
}

pub fn decl_icon(kind: DeclKind, lang: Lang) -> &'static str {
    match (lang, kind) {
        (Lang::Kotlin, DeclKind::Class) => "classKotlin",
        (Lang::Kotlin, DeclKind::Interface) => "interfaceKotlin",
        (Lang::Kotlin, DeclKind::Enum) => "enumKotlin",
        (Lang::Kotlin, DeclKind::Annotation) => "annotationKotlin",
        (Lang::Kotlin, DeclKind::Function) => "functionKotlin",
        (Lang::Kotlin, DeclKind::Property) => "fieldValueKotlin",
        (_, DeclKind::Object) => "objectKotlin",
        (_, DeclKind::Class | DeclKind::Struct | DeclKind::Record) => "class",
        (_, DeclKind::Delegate) => "typeAlias",
        (_, DeclKind::Interface) => "interface",
        (_, DeclKind::Enum) => "enum",
        (_, DeclKind::Annotation) => "annotation",
        (_, DeclKind::TypeAlias) => "typeAlias",
        (_, DeclKind::Component) => "vue",
        (Lang::Java | Lang::CSharp, DeclKind::Function) => "method",
        (_, DeclKind::Function) => "function",
        (Lang::Java, DeclKind::Property) => "field",
        (_, DeclKind::Property) => "property",
        (_, DeclKind::EnumEntry) => "field",
    }
}

/// IntelliJ shows a class icon for a file that holds exactly one top-level type named after
/// the file, and the language icon otherwise.
pub fn file_icon(index: &Index, file: FileId) -> &'static str {
    let info = &index.files[file as usize];
    let name = info.path.file_name().and_then(|n| n.to_str()).unwrap_or_default();
    match info.lang {
        Lang::Kotlin if name.ends_with(".kts") => {
            if name.starts_with("build.gradle") || name.starts_with("settings.gradle") { "kotlinGradleScript" } else { "kotlinScript" }
        }
        Lang::Kotlin | Lang::Java => {
            let stem = name.rsplit_once('.').map(|(s, _)| s).unwrap_or(name);
            let top: Vec<_> = info.decls.clone().map(|d| index.decl(d)).filter(|d| d.container.is_none()).collect();
            match top.as_slice() {
                [d] if d.kind.is_type() && &*d.name == stem => decl_icon(d.kind, info.lang),
                _ if info.lang == Lang::Java => top.iter().find(|d| d.kind.is_type()).map_or("java", |d| decl_icon(d.kind, Lang::Java)),
                _ => "kotlin",
            }
        }
        Lang::TypeScript | Lang::Tsx => "typeScript",
        Lang::CSharp => info.decls.clone().map(|d| index.decl(d))
            .find(|d| d.container.is_none() && d.kind.is_type())
            .map_or("text", |d| decl_icon(d.kind, Lang::CSharp)),
        Lang::Vue => "vue",
    }
}

/// Icon by file name only, for files outside the index.
#[allow(dead_code)] // used once the tree shows non-indexed files
pub fn ext_icon(path: &Path) -> &'static str {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default();
    if name == "Dockerfile" || name.starts_with("Dockerfile.") {
        return "docker";
    }
    if name == ".gitignore" {
        return "gitignore";
    }
    match path.extension().and_then(|e| e.to_str()).unwrap_or_default() {
        "kt" => "kotlin",
        "kts" => "kotlinScript",
        "java" => "java",
        "ts" | "tsx" | "mts" | "cts" => "typeScript",
        "js" | "mjs" | "cjs" | "jsx" => "javaScript",
        "vue" => "vue",
        "html" | "htm" => "html",
        "css" | "scss" | "less" => "css",
        "json" => "json",
        "yaml" | "yml" => "yaml",
        "md" => "markdown",
        "sql" => "sql",
        "toml" => "toml",
        "xml" => "xml",
        "properties" => "properties",
        "gradle" => "gradle",
        "groovy" => "groovy",
        "sh" | "zsh" | "bash" => "shell",
        "graphql" | "graphqls" | "gql" => "graphql",
        "png" | "jpg" | "jpeg" | "gif" | "svg" | "webp" => "image",
        "zip" | "jar" | "tar" | "gz" => "archive",
        "txt" => "text",
        _ => "unknown",
    }
}
