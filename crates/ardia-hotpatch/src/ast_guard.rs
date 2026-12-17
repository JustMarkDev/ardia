use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

use proc_macro2::TokenStream;
use quote::ToTokens;
use syn::{Attribute, ImplItem, Item, TraitItem, UseTree, Visibility};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Change {
    BodyOnly,
    Structural(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Shape {
    Layout {
        member: &'static str,
        header: String,
        fields: Vec<(String, String)>,
    },
    Signature(String),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct FileShape {
    items: BTreeMap<String, Shape>,
}

impl FileShape {
    pub(crate) fn parse(source: &str) -> Result<Self, String> {
        let file = syn::parse_file(source).map_err(|error| error.to_string())?;
        let mut shape = Self::default();
        collect(&file.items, "", &mut shape.items);
        Ok(shape)
    }

    pub(crate) fn diff(&self, new: &Self) -> Change {
        for (key, before) in &self.items {
            match new.items.get(key) {
                None if key.starts_with("fn ") => {
                    let base = base_key(key);
                    if let Some((moved, after)) =
                        new.items.iter().find(|(other, _)| base_key(other) == base)
                        && after != before
                    {
                        return Change::Structural(reason(moved, before, after));
                    }
                }
                None if key.starts_with("use ") || key.starts_with("const ") => {}
                None => return Change::Structural(format!("{} was removed", describe(key))),
                Some(after) if after == before => {}
                Some(after) => return Change::Structural(reason(key, before, after)),
            }
        }
        Change::BodyOnly
    }
}

pub(crate) fn snapshot(roots: &[PathBuf]) -> HashMap<PathBuf, FileShape> {
    let mut files = Vec::new();
    for root in roots {
        rust_files(root, &mut files);
    }
    let workers = std::thread::available_parallelism()
        .map_or(4, |count| count.get())
        .min(16);
    let chunk = files.len().div_ceil(workers).max(1);
    std::thread::scope(|scope| {
        let mut handles = Vec::new();
        for batch in files.chunks(chunk) {
            handles.push(scope.spawn(move || {
                batch
                    .iter()
                    .filter_map(|path| {
                        let shape = FileShape::parse(&fs::read_to_string(path).ok()?).ok()?;
                        Some((path.clone(), shape))
                    })
                    .collect::<Vec<_>>()
            }));
        }
        let mut shapes = HashMap::new();
        for handle in handles {
            if let Ok(found) = handle.join() {
                shapes.extend(found);
            }
        }
        shapes
    })
}

pub(crate) fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            out.push(path);
        }
    }
}

fn tokens<T: ToTokens>(node: &T) -> String {
    node.to_token_stream().to_string()
}

fn repr_and_generics(attrs: &[Attribute], generics: &syn::Generics) -> String {
    let mut header: String = attrs
        .iter()
        .filter(|attr| attr.path().is_ident("repr") || attr.path().is_ident("cfg_attr"))
        .map(tokens)
        .collect();
    header.push_str(&tokens(generics));
    header.push_str(
        &generics
            .where_clause
            .as_ref()
            .map(tokens)
            .unwrap_or_default(),
    );
    header
}

fn cfgs(attrs: &[Attribute]) -> String {
    attrs
        .iter()
        .filter(|attr| attr.path().is_ident("cfg") || attr.path().is_ident("cfg_attr"))
        .map(tokens)
        .collect()
}

fn fields_of<'a>(fields: impl IntoIterator<Item = &'a syn::Field>) -> Vec<(String, String)> {
    fields
        .into_iter()
        .enumerate()
        .map(|(index, field)| {
            let name = field
                .ident
                .as_ref()
                .map_or_else(|| index.to_string(), ToString::to_string);
            (name, format!("{}{}", cfgs(&field.attrs), tokens(&field.ty)))
        })
        .collect()
}

fn conditions(attrs: &[Attribute]) -> String {
    attrs
        .iter()
        .filter(|attr| attr.path().is_ident("cfg"))
        .map(tokens)
        .collect()
}

fn named(kind: &str, prefix: &str, name: &impl ToString, attrs: &[Attribute]) -> String {
    let conditions = conditions(attrs);
    let name = name.to_string();
    if conditions.is_empty() {
        format!("{kind} {prefix}{name}")
    } else {
        format!("{kind} {prefix}{name} {conditions}")
    }
}

const LAYOUT_INTEGERS: [&str; 12] = [
    "usize", "isize", "u8", "u16", "u32", "u64", "u128", "i8", "i16", "i32", "i64", "i128",
];

fn imports(tree: &UseTree, path: &str, out: &mut Vec<(String, String)>) {
    match tree {
        UseTree::Path(node) => imports(&node.tree, &format!("{path}{}::", node.ident), out),
        UseTree::Name(node) => out.push((node.ident.to_string(), format!("{path}{}", node.ident))),
        UseTree::Rename(node) => {
            out.push((node.rename.to_string(), format!("{path}{}", node.ident)))
        }
        UseTree::Group(node) => node.items.iter().for_each(|tree| imports(tree, path, out)),
        UseTree::Glob(_) => {}
    }
}

fn is_public(vis: &Visibility) -> bool {
    matches!(vis, Visibility::Public(_))
}

fn layout(member: &'static str, header: String, fields: Vec<(String, String)>) -> Shape {
    Shape::Layout {
        member,
        header,
        fields,
    }
}

fn collect(items: &[Item], prefix: &str, out: &mut BTreeMap<String, Shape>) {
    for item in items {
        match item {
            Item::Struct(node) => {
                let shape = layout(
                    "field",
                    repr_and_generics(&node.attrs, &node.generics),
                    fields_of(&node.fields),
                );
                out.insert(named("struct", prefix, &node.ident, &node.attrs), shape);
            }
            Item::Union(node) => {
                let fields = fields_of(&node.fields.named);
                out.insert(
                    named("union", prefix, &node.ident, &node.attrs),
                    layout(
                        "field",
                        repr_and_generics(&node.attrs, &node.generics),
                        fields,
                    ),
                );
            }
            Item::Enum(node) => {
                let variants = node
                    .variants
                    .iter()
                    .map(|variant| {
                        let discriminant = variant
                            .discriminant
                            .as_ref()
                            .map(|(_, expr)| tokens(expr))
                            .unwrap_or_default();
                        let body = format!(
                            "{}{} {discriminant}",
                            cfgs(&variant.attrs),
                            tokens(&variant.fields)
                        );
                        (variant.ident.to_string(), body)
                    })
                    .collect();
                out.insert(
                    named("enum", prefix, &node.ident, &node.attrs),
                    layout(
                        "variant",
                        repr_and_generics(&node.attrs, &node.generics),
                        variants,
                    ),
                );
            }
            Item::Static(node) => {
                out.insert(
                    named("static", prefix, &node.ident, &node.attrs),
                    Shape::Signature(format!("{} {}", tokens(&node.mutability), tokens(&node.ty))),
                );
            }
            Item::Type(node) => {
                out.insert(
                    named("type", prefix, &node.ident, &node.attrs),
                    Shape::Signature(format!("{}{}", tokens(&node.generics), tokens(&node.ty))),
                );
            }
            Item::Trait(node) => {
                out.insert(
                    named("trait", prefix, &node.ident, &node.attrs),
                    Shape::Signature(trait_signature(node)),
                );
            }
            Item::Fn(node) if is_public(&node.vis) => {
                out.insert(
                    named("fn", prefix, &node.sig.ident, &node.attrs),
                    Shape::Signature(tokens(&node.sig)),
                );
            }
            Item::Impl(node) if node.trait_.is_none() => {
                let owner = tokens(&node.self_ty);
                for member in &node.items {
                    if let ImplItem::Fn(method) = member
                        && is_public(&method.vis)
                    {
                        let signature =
                            format!("{}{}", tokens(&node.generics), tokens(&method.sig));
                        out.insert(
                            named(
                                "fn",
                                &format!("{prefix}<{owner}>::"),
                                &method.sig.ident,
                                &method.attrs,
                            ),
                            Shape::Signature(signature),
                        );
                    }
                }
            }
            Item::Const(node) if LAYOUT_INTEGERS.contains(&tokens(&node.ty).as_str()) => {
                out.insert(
                    named("const", prefix, &node.ident, &node.attrs),
                    Shape::Signature(format!("{} = {}", tokens(&node.ty), tokens(&node.expr))),
                );
            }
            Item::Use(node) => {
                let mut found = Vec::new();
                imports(&node.tree, "", &mut found);
                for (name, path) in found {
                    out.insert(
                        named("use", prefix, &name, &node.attrs),
                        Shape::Signature(path),
                    );
                }
            }
            Item::Mod(node) => {
                if let Some((_, nested)) = &node.content {
                    collect(nested, &format!("{prefix}{}::", node.ident), out);
                }
            }
            Item::Macro(node)
                if node
                    .mac
                    .path
                    .segments
                    .last()
                    .is_some_and(|segment| segment.ident == "thread_local") =>
            {
                for (name, ty) in thread_locals(node.mac.tokens.clone()) {
                    out.insert(format!("thread_local {prefix}{name}"), Shape::Signature(ty));
                }
            }
            _ => {}
        }
    }
}

fn trait_signature(node: &syn::ItemTrait) -> String {
    let mut signature = format!("{}{}", tokens(&node.generics), tokens(&node.supertraits));
    for member in &node.items {
        let part = match member {
            TraitItem::Fn(method) => tokens(&method.sig),
            TraitItem::Type(assoc) => format!("type {}{}", assoc.ident, tokens(&assoc.bounds)),
            TraitItem::Const(assoc) => format!("const {}: {}", assoc.ident, tokens(&assoc.ty)),
            _ => String::new(),
        };
        signature.push_str(&part);
        signature.push(';');
    }
    signature
}

fn thread_locals(stream: TokenStream) -> Vec<(String, String)> {
    let declarations = |input: syn::parse::ParseStream| {
        let mut found = Vec::new();
        while !input.is_empty() {
            input.call(Attribute::parse_outer)?;
            input.parse::<Visibility>()?;
            input.parse::<syn::Token![static]>()?;
            let name: syn::Ident = input.parse()?;
            input.parse::<syn::Token![:]>()?;
            let ty: syn::Type = input.parse()?;
            input.parse::<syn::Token![=]>()?;
            input.parse::<syn::Expr>()?;
            if input.peek(syn::Token![;]) {
                input.parse::<syn::Token![;]>()?;
            }
            found.push((name.to_string(), tokens(&ty)));
        }
        Ok(found)
    };
    let fallback = stream.to_string();
    syn::parse::Parser::parse2(declarations, stream)
        .unwrap_or_else(|_| vec![("*".to_owned(), fallback)])
}

fn base_key(key: &str) -> &str {
    key.split(" #").next().unwrap_or(key)
}

fn describe(key: &str) -> String {
    let (kind, path) = key.split_once(' ').unwrap_or(("item", key));
    format!("{kind} `{path}`")
}

fn reason(key: &str, before: &Shape, after: &Shape) -> String {
    let item = describe(key);
    let (
        Shape::Layout {
            member,
            header: old_header,
            fields: old,
        },
        Shape::Layout {
            header: new_header,
            fields: new,
            ..
        },
    ) = (before, after)
    else {
        return format!("the signature of {item} changed");
    };
    if old_header != new_header {
        return format!("the generics or #[repr] of {item} changed");
    }
    if let Some((name, _)) = new
        .iter()
        .find(|(name, _)| !old.iter().any(|(old_name, _)| old_name == name))
    {
        return format!("{member} `{name}` was added to {item}");
    }
    if let Some((name, _)) = old
        .iter()
        .find(|(name, _)| !new.iter().any(|(new_name, _)| new_name == name))
    {
        return format!("{member} `{name}` was removed from {item}");
    }
    if old
        .iter()
        .zip(new)
        .any(|((old_name, _), (new_name, _))| old_name != new_name)
    {
        return format!("the {member}s of {item} were reordered");
    }
    match old
        .iter()
        .zip(new)
        .find(|(old_field, new_field)| old_field != new_field)
    {
        Some(((name, _), _)) => format!("the type of {member} `{name}` in {item} changed"),
        None => format!("the layout of {item} changed"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: &str = r#"
        pub struct TabRowState { pub hovered: bool, pub width: f32 }
        pub enum Mode { Docked, Floating(u8) }
        static GLOBAL_ROWS: AtomicUsize = AtomicUsize::new(0);
        thread_local! { static BUILDING: RefCell<Vec<u32>> = RefCell::new(Vec::new()); }
        pub fn row_height(scale: f32) -> f32 { 28.0 * scale }
        fn label(text: &str) -> String { text.to_owned() }
        impl TabRowState { pub fn new() -> Self { Self { hovered: false, width: 0.0 } } }
        mod inner { pub struct Pill { radius: f32 } }
    "#;

    fn classify(edited: &str) -> Change {
        let base = FileShape::parse(BASE).expect("base parses");
        base.diff(&FileShape::parse(edited).expect("edit parses"))
    }

    fn edit(from: &str, to: &str) -> Change {
        assert!(BASE.contains(from), "{from}");
        classify(&BASE.replace(from, to))
    }

    #[test]
    fn body_only_edits_are_patchable() {
        assert_eq!(edit("28.0 * scale", "30.0 * scale + 1.0"), Change::BodyOnly);
        assert_eq!(
            edit("text.to_owned()", "format!(\"{text}!\")"),
            Change::BodyOnly
        );
        assert_eq!(
            edit(
                "fn label(text: &str) -> String",
                "fn label(text: &str, n: u8) -> String"
            ),
            Change::BodyOnly
        );
        assert_eq!(
            edit(
                "RefCell::new(Vec::new())",
                "RefCell::new(Vec::with_capacity(4))"
            ),
            Change::BodyOnly
        );
        assert_eq!(
            classify(&format!(
                "{BASE}\npub struct Fresh {{ a: u8 }}\npub fn extra() {{}}"
            )),
            Change::BodyOnly
        );
    }

    #[test]
    fn adding_a_struct_field_needs_a_rebuild() {
        assert_eq!(
            edit("pub width: f32 }", "pub width: f32, pub pinned: bool }"),
            Change::Structural("field `pinned` was added to struct `TabRowState`".into())
        );
        assert_eq!(
            edit("radius: f32", "radius: f32, inset: f32"),
            Change::Structural("field `inset` was added to struct `inner::Pill`".into())
        );
    }

    #[test]
    fn reordering_struct_fields_needs_a_rebuild() {
        assert_eq!(
            edit(
                "pub hovered: bool, pub width: f32",
                "pub width: f32, pub hovered: bool"
            ),
            Change::Structural("the fields of struct `TabRowState` were reordered".into())
        );
    }

    #[test]
    fn changing_a_field_type_needs_a_rebuild() {
        assert_eq!(
            edit("pub width: f32 }", "pub width: f64 }"),
            Change::Structural("the type of field `width` in struct `TabRowState` changed".into())
        );
        assert_eq!(
            edit("Floating(u8)", "Floating(u16)"),
            Change::Structural("the type of variant `Floating` in enum `Mode` changed".into())
        );
    }

    #[test]
    fn abi_edits_outside_struct_bodies_need_a_rebuild() {
        assert_eq!(
            edit(
                "pub fn row_height(scale: f32)",
                "pub fn row_height(scale: f64)"
            ),
            Change::Structural("the signature of fn `row_height` changed".into())
        );
        assert_eq!(
            edit("pub fn new() -> Self", "pub fn new(width: f32) -> Self"),
            Change::Structural("the signature of fn `<TabRowState>::new` changed".into())
        );
        assert_eq!(
            edit("GLOBAL_ROWS: AtomicUsize", "GLOBAL_ROWS: AtomicU64"),
            Change::Structural("the signature of static `GLOBAL_ROWS` changed".into())
        );
        assert_eq!(
            edit("RefCell<Vec<u32>>", "RefCell<Vec<u64>>"),
            Change::Structural("the signature of thread_local `BUILDING` changed".into())
        );
        assert_eq!(
            edit(
                "pub struct TabRowState",
                "#[repr(C)] pub struct TabRowState"
            ),
            Change::Structural("the generics or #[repr] of struct `TabRowState` changed".into())
        );
        assert_eq!(
            edit("Docked, ", ""),
            Change::Structural("variant `Docked` was removed from enum `Mode`".into())
        );
        assert_eq!(
            classify(&BASE.replace("pub enum Mode { Docked, Floating(u8) }", "")),
            Change::Structural("enum `Mode` was removed".into())
        );
    }

    #[test]
    fn conditional_layout_attributes_and_cfg_exclusive_twins_are_tracked() {
        let base = FileShape::parse(
            "#[cfg_attr(target_os = \"macos\", repr(C))] pub struct Header { a: u8, b: u32 }\n\
             #[cfg(target_os = \"macos\")] struct View { width: f32 }\n\
             #[cfg(not(target_os = \"macos\"))] struct View { width: f64 }",
        )
        .expect("parses");
        let packed = FileShape::parse(
            "#[cfg_attr(target_os = \"macos\", repr(packed))] pub struct Header { a: u8, b: u32 }\n\
             #[cfg(target_os = \"macos\")] struct View { width: f32 }\n\
             #[cfg(not(target_os = \"macos\"))] struct View { width: f64 }",
        )
        .expect("parses");
        assert_eq!(
            base.diff(&packed),
            Change::Structural("the generics or #[repr] of struct `Header` changed".into())
        );
        let mac_field = FileShape::parse(
            "#[cfg_attr(target_os = \"macos\", repr(C))] pub struct Header { a: u8, b: u32 }\n\
             #[cfg(target_os = \"macos\")] struct View { width: f32, height: f32 }\n\
             #[cfg(not(target_os = \"macos\"))] struct View { width: f64 }",
        )
        .expect("parses");
        assert!(
            matches!(base.diff(&mac_field), Change::Structural(reason) if reason.contains("height"))
        );
    }

    #[test]
    fn aliases_layout_constants_and_imports_that_feed_fields_are_tracked() {
        let base = FileShape::parse(
            "use crate::units::Width;\ntype Inner = u32;\nconst N: usize = 4;\nconst SCALE: f32 = 1.0;\n\
             struct View { a: Inner, b: [u8; N], c: Width }",
        )
        .expect("parses");
        let edit = |from: &str, to: &str| {
            let source = "use crate::units::Width;\ntype Inner = u32;\nconst N: usize = 4;\nconst SCALE: f32 = 1.0;\n\
                          struct View { a: Inner, b: [u8; N], c: Width }";
            base.diff(&FileShape::parse(&source.replace(from, to)).expect("parses"))
        };
        assert!(matches!(
            edit("type Inner = u32", "type Inner = u64"),
            Change::Structural(_)
        ));
        assert!(matches!(
            edit("const N: usize = 4", "const N: usize = 8"),
            Change::Structural(_)
        ));
        assert!(matches!(
            edit("crate::units::Width", "crate::wide::Width"),
            Change::Structural(_)
        ));
        assert_eq!(
            edit("const SCALE: f32 = 1.0", "const SCALE: f32 = 2.0"),
            Change::BodyOnly
        );
        assert_eq!(
            edit(
                "use crate::units::Width;",
                "use crate::units::Width;\nuse std::fmt;"
            ),
            Change::BodyOnly
        );
    }

    #[test]
    fn a_new_cfg_cannot_hide_a_public_signature_change() {
        let base = FileShape::parse("pub fn width() -> u32 { 1 }").expect("parses");
        let gated = FileShape::parse("#[cfg(target_os = \"macos\")] pub fn width() -> u64 { 1 }")
            .expect("parses");
        assert!(
            matches!(base.diff(&gated), Change::Structural(reason) if reason.contains("width"))
        );
        let same = FileShape::parse("#[cfg(target_os = \"macos\")] pub fn width() -> u32 { 2 }")
            .expect("parses");
        assert_eq!(base.diff(&same), Change::BodyOnly);
    }

    #[test]
    fn thread_local_types_with_associated_type_bindings_are_read_whole() {
        let base = FileShape::parse(
            "thread_local! { static CELL: Box<dyn std::ops::Deref<Target = u32>> = Box::new(Holder(1)); }",
        )
        .expect("parses");
        let wider = FileShape::parse(
            "thread_local! { static CELL: Box<dyn std::ops::Deref<Target = u64>> = Box::new(Holder(1)); }",
        )
        .expect("parses");
        assert!(matches!(base.diff(&wider), Change::Structural(reason) if reason.contains("CELL")));
        let body = FileShape::parse(
            "thread_local! { static CELL: Box<dyn std::ops::Deref<Target = u32>> = Box::new(Holder(2)); }",
        )
        .expect("parses");
        assert_eq!(base.diff(&body), Change::BodyOnly);
    }

    #[test]
    fn syntax_errors_wait_for_the_next_save() {
        assert!(FileShape::parse("pub struct Broken { a: u8").is_err());
    }

    #[test]
    fn snapshots_cover_every_rust_file_under_the_roots() {
        let root = std::env::temp_dir().join(format!("hr-wave5-ast-{}", std::process::id()));
        fs::create_dir_all(root.join("sidebar")).expect("made");
        fs::write(root.join("lib.rs"), BASE).expect("written");
        fs::write(root.join("sidebar/tab_row.rs"), "pub struct Row { a: u8 }").expect("written");
        fs::write(root.join("notes.md"), "pub struct Ignored;").expect("written");
        let shapes = snapshot(std::slice::from_ref(&root));
        assert_eq!(shapes.len(), 2);
        assert_eq!(
            shapes[&root.join("lib.rs")],
            FileShape::parse(BASE).expect("parses")
        );
        fs::remove_dir_all(&root).expect("cleaned");
    }
}
