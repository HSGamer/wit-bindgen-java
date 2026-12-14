use std::fs;
use std::path::PathBuf;
use std::process::Command;

fn bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_wit-bindgen-java"))
}

#[test]
fn generate_and_check_complex_wit() {
    let tmp =
        std::env::temp_dir().join(format!("wit-bindgen-java-test-gen-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).unwrap();

    // Build a WIT with:
    // - variant cases named after java.lang.* classes (float, double, integer, long, string)
    // - a variant with >128 cases (regression for unsigned u8 tag > Byte.MAX_VALUE)
    // - resources, records, flags, lists, strings
    let mut big_cases = String::new();
    for i in 0..140 {
        big_cases.push_str(&format!("        c{i}(u32),\n"));
    }
    let wit = format!(
        r#"package test:demo;

interface types {{
    variant arg-type {{
        float(tuple<option<f32>, option<f32>>),
        double(tuple<option<f64>, option<f64>>),
        integer(tuple<option<s32>, option<s32>>),
        long(tuple<option<s64>, option<s64>>),
        %string(string),
    }}

    variant big-variant {{
{big_cases}    }}

    resource widget {{
        constructor(name: string);
        get-name: func() -> string;
    }}

    process: func(a: arg-type, b: big-variant, w: borrow<widget>) -> string;
}}

world demo {{
    import types;
    export run: func(msg: string) -> string;
}}
"#
    );

    let wit_path = tmp.join("demo.wit");
    let out_dir = tmp.join("out");
    fs::write(&wit_path, wit).unwrap();

    let status = Command::new(bin())
        .args([
            "generate",
            wit_path.to_str().unwrap(),
            "--world",
            "demo",
            "--generate-stub",
            "--out-dir",
            out_dir.to_str().unwrap(),
        ])
        .status()
        .unwrap();
    assert!(status.success(), "wit-bindgen-java generate failed");

    // Verify `--check` succeeds on up-to-date output
    let status = Command::new(bin())
        .args([
            "generate",
            wit_path.to_str().unwrap(),
            "--world",
            "demo",
            "--generate-stub",
            "--check",
            "--out-dir",
            out_dir.to_str().unwrap(),
        ])
        .status()
        .unwrap();
    assert!(status.success(), "wit-bindgen-java generate --check failed");

    let types_java = fs::read_to_string(out_dir.join("wit/imports/test/demo/Types.java")).unwrap();
    assert!(types_java.contains("int tag();"));
    assert!(types_java.contains("return 139;"));
    assert!(types_java.contains("java.lang.Float"));
    assert!(types_java.contains("java.lang.String"));

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn componentize_synthetic_teavm_wasm() {
    use wasm_encoder::{
        AbstractHeapType, CodeSection, EntityType, ExportKind, ExportSection, Function,
        FunctionSection, GlobalType, HeapType, ImportSection, Instruction, MemoryType, Module,
        RefType, TypeSection, ValType,
    };

    let tmp =
        std::env::temp_dir().join(format!("wit-bindgen-java-test-comp-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).unwrap();

    let wit_path = tmp.join("add.wit");
    fs::write(
        &wit_path,
        r#"package test:math;
world adder {
    export add: func(a: s32, b: s32) -> s32;
}
"#,
    )
    .unwrap();

    // Synthesize a TeaVM-style wasm-gc core module with TeaVM JS imports + exports
    let mut m = Module::new();
    let mut types = TypeSection::new();
    types
        .ty()
        .function([ValType::I32, ValType::I32], [ValType::I32]); // 0: add
    types.ty().function([], []); // 1: notifyHeapResized
    types.ty().function(
        [],
        [ValType::Ref(RefType {
            nullable: false,
            heap_type: HeapType::Abstract {
                shared: false,
                ty: AbstractHeapType::Extern,
            },
        })],
    ); // 2: wasm:js-string.fromCharCode
    m.section(&types);

    let mut imports = ImportSection::new();
    imports.import(
        "env",
        "memory",
        MemoryType {
            minimum: 1,
            maximum: Some(16),
            memory64: false,
            shared: false,
            page_size_log2: None,
        },
    );
    imports.import("teavmMemory", "notifyHeapResized", EntityType::Function(1));
    imports.import("wasm:js-string", "fromCharCode", EntityType::Function(2));
    imports.import(
        "teavmMemory",
        "heapOffset",
        GlobalType {
            val_type: ValType::I32,
            mutable: false,
            shared: false,
        },
    );
    m.section(&imports);

    let mut funcs = FunctionSection::new();
    funcs.function(0); // old func 2: add
    m.section(&funcs);

    let mut exports = ExportSection::new();
    exports.export("add", ExportKind::Func, 2);
    exports.export("teavm.malloc", ExportKind::Func, 2);
    exports.export("main", ExportKind::Global, 0);
    m.section(&exports);

    let mut code = CodeSection::new();
    let mut f = Function::new([]);
    f.instruction(&Instruction::Call(0)); // notifyHeapResized
    f.instruction(&Instruction::Call(1)); // fromCharCode -> (ref extern)
    f.instruction(&Instruction::Drop);
    f.instruction(&Instruction::LocalGet(0));
    f.instruction(&Instruction::LocalGet(1));
    f.instruction(&Instruction::I32Add);
    f.instruction(&Instruction::End);
    code.function(&f);
    m.section(&code);

    let input_wasm = tmp.join("input.wasm");
    let output_comp = tmp.join("output.component.wasm");
    fs::write(&input_wasm, m.finish()).unwrap();

    let status = Command::new(bin())
        .args([
            "componentize",
            input_wasm.to_str().unwrap(),
            "--wit",
            wit_path.to_str().unwrap(),
            "--world",
            "adder",
            "-o",
            output_comp.to_str().unwrap(),
        ])
        .status()
        .unwrap();
    assert!(status.success(), "wit-bindgen-java componentize failed");

    let comp_bytes = fs::read(&output_comp).unwrap();
    assert!(wasmparser::Parser::is_component(&comp_bytes));
    wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(&comp_bytes)
        .expect("output component must validate");

    let _ = fs::remove_dir_all(&tmp);
}
