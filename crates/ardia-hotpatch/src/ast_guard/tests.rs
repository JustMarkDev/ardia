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
    let layout = |repr: &str, fields: &str| {
        FileShape::parse(&format!(
            r#"#[cfg_attr(target_os = "macos", repr({repr}))] pub struct Header {{ a: u8, b: u32 }}
               #[cfg(target_os = "macos")] struct View {{ {fields} }}
               #[cfg(not(target_os = "macos"))] struct View {{ width: f64 }}"#
        ))
        .expect("parses")
    };
    let base = layout("C", "width: f32");
    let packed = layout("packed", "width: f32");
    assert_eq!(
        base.diff(&packed),
        Change::Structural("the generics or #[repr] of struct `Header` changed".into())
    );
    let mac_field = layout("C", "width: f32, height: f32");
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
    let conditional = |signature: &str| {
        FileShape::parse(&format!(r#"#[cfg(target_os = "macos")] {signature}"#)).expect("parses")
    };
    let gated = conditional("pub fn width() -> u64 { 1 }");
    assert!(matches!(base.diff(&gated), Change::Structural(reason) if reason.contains("width")));
    let same = conditional("pub fn width() -> u32 { 2 }");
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
