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

#[test]
fn shim_cli_strips_teavm_imports_and_exports_memory() {
    use wasm_encoder::{
        CodeSection, EntityType, ExportKind, ExportSection, Function, FunctionSection, GlobalType,
        ImportSection, Instruction, MemoryType, Module, TypeSection, ValType,
    };

    let tmp =
        std::env::temp_dir().join(format!("wit-bindgen-java-test-shim-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).unwrap();

    let mut m = Module::new();
    let mut types = TypeSection::new();
    types.ty().function([ValType::I32], [ValType::I32]); // 0
    types.ty().function([ValType::F64], [ValType::F64]); // 1: math
    m.section(&types);

    let mut imports = ImportSection::new();
    imports.import(
        "env",
        "memory",
        MemoryType {
            minimum: 2,
            maximum: Some(32),
            memory64: false,
            shared: false,
            page_size_log2: None,
        },
    );
    imports.import("teavmMath", "cos", EntityType::Function(1));
    imports.import("host:pkg/iface", "ping", EntityType::Function(0));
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
    funcs.function(0);
    m.section(&funcs);

    let mut exports = ExportSection::new();
    exports.export("run", ExportKind::Func, 2);
    exports.export("teavm.free", ExportKind::Func, 2);
    m.section(&exports);

    let mut code = CodeSection::new();
    let mut f = Function::new([]);
    f.instruction(&Instruction::F64Const(0.0.into()));
    f.instruction(&Instruction::Call(0)); // cos
    f.instruction(&Instruction::Drop);
    f.instruction(&Instruction::LocalGet(0));
    f.instruction(&Instruction::GlobalGet(0)); // heapOffset
    f.instruction(&Instruction::I32Add);
    f.instruction(&Instruction::Call(1)); // host:pkg/iface.ping
    f.instruction(&Instruction::End);
    code.function(&f);
    m.section(&code);

    let input_wasm = tmp.join("raw.wasm");
    let output_wasm = tmp.join("standalone.wasm");
    fs::write(&input_wasm, m.finish()).unwrap();

    let status = Command::new(bin())
        .args([
            "shim",
            input_wasm.to_str().unwrap(),
            "-o",
            output_wasm.to_str().unwrap(),
        ])
        .status()
        .unwrap();
    assert!(status.success(), "wit-bindgen-java shim failed");

    let out_bytes = fs::read(&output_wasm).unwrap();
    assert!(!wasmparser::Parser::is_component(&out_bytes));
    wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(&out_bytes)
        .expect("shimmed core module must validate");

    let mut remaining_imports = Vec::new();
    let mut remaining_exports = Vec::new();
    for payload in wasmparser::Parser::new(0).parse_all(&out_bytes) {
        match payload.unwrap() {
            wasmparser::Payload::ImportSection(r) => {
                for imp in r.into_imports() {
                    let imp = imp.unwrap();
                    remaining_imports.push((imp.module.to_string(), imp.name.to_string()));
                }
            }
            wasmparser::Payload::ExportSection(r) => {
                for exp in r {
                    remaining_exports.push(exp.unwrap().name.to_string());
                }
            }
            _ => {}
        }
    }
    assert_eq!(
        remaining_imports,
        vec![("host:pkg/iface".to_string(), "ping".to_string())]
    );
    assert_eq!(
        remaining_exports,
        vec!["run".to_string(), "memory".to_string()]
    );

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn generate_async_futures_streams_and_helper_outlining() {
    let tmp = std::env::temp_dir().join(format!(
        "wit-bindgen-java-test-async-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).unwrap();

    // Generate a large variant (60 cases with multi-field records) to verify
    // large variant lift/lower helper outlining (`abiLift*` / `abiLower*`).
    let mut big_variant_cases = String::new();
    for i in 0..60 {
        big_variant_cases.push_str(&format!("        v{i}(payload-rec),\n"));
    }

    let wit = format!(
        r#"package test:full;

interface api {{
    record payload-rec {{
        a: string,
        b: list<u8>,
        c: option<string>,
        d: tuple<u32, u64>,
        e: string,
        f: string,
        g: string,
        h: string,
        i: string,
        j: string,
    }}

    flags perms {{ read, write, execute }}

    enum status {{ ok, failed }}

    variant big {{
{big_variant_cases}    }}

    resource handle {{
        constructor(label: string);
        fetch: async func(b: big) -> result<big, error-context>;
    }}

    exchange: async func(f: future<string>, s: stream<u8>, p: perms) -> status;
}}

world app {{
    use api.{{big}};
    import api;
    export run: async func(b: big) -> big;
}}
"#
    );

    let wit_path = tmp.join("full.wit");
    let out_dir = tmp.join("out");
    fs::write(&wit_path, wit).unwrap();

    let status = Command::new(bin())
        .args([
            "generate",
            wit_path.to_str().unwrap(),
            "--world",
            "app",
            "--generate-stub",
            "--out-dir",
            out_dir.to_str().unwrap(),
        ])
        .status()
        .unwrap();
    assert!(status.success(), "wit-bindgen-java generate failed");

    let app_java = fs::read_to_string(out_dir.join("wit/worlds/App.java")).unwrap();
    assert!(
        app_java.contains("abiLift") && app_java.contains("abiLower"),
        "expected large variant lift/lower helper outlining in App.java"
    );
    assert!(app_java.contains("[async-lift-stackful]run"));

    let api_java = fs::read_to_string(out_dir.join("wit/imports/test/full/Api.java")).unwrap();
    assert!(api_java.contains("FutureReader<"));
    assert!(api_java.contains("StreamReader<"));
    assert!(api_java.contains("ErrorContext"));
    assert!(api_java.contains("abiLift") || api_java.contains("abiLower"));

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn generate_chainable_methods() {
    let tmp = std::env::temp_dir().join(format!(
        "wit-bindgen-java-test-chain-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).unwrap();

    let wit = r#"package test:cmd@0.1.0;

interface command {
    resource command-node {
        literal: static func(name: string) -> command-node;
        then: func(node: command-node);
        execute-with-handler-id: func(id: u32);
    }

    resource command {
        constructor(names: list<string>, description: string);
        then: func(node: command-node);
        execute-with-handler-id: func(id: u32);
        get-description: func() -> string;
    }

    resource other {
        constructor();
        ping: func();
    }
}

world plugin {
    import command;
    export run: func();
}
"#;

    let wit_path = tmp.join("cmd.wit");
    let out_dir = tmp.join("out");
    fs::write(&wit_path, wit).unwrap();

    let status = Command::new(bin())
        .args([
            "generate",
            wit_path.to_str().unwrap(),
            "--world",
            "plugin",
            "--chainable-methods",
            "test:cmd/command@0.1.0#command,test:cmd/command@0.1.0#command-node",
            "--out-dir",
            out_dir.to_str().unwrap(),
        ])
        .status()
        .unwrap();
    assert!(
        status.success(),
        "wit-bindgen-java generate with --chainable-methods failed"
    );

    let cmd_java = fs::read_to_string(out_dir.join("wit/imports/test/cmd/Command.java")).unwrap();
    assert!(
        cmd_java.contains("public Command_ then(@wit.Owned CommandNode node)"),
        "Command_.then should return Command_:\n{cmd_java}"
    );
    assert!(
        cmd_java.contains("public Command_ executeWithHandlerId(int id)"),
        "Command_.executeWithHandlerId should return Command_"
    );
    assert!(
        cmd_java.contains("public CommandNode then(@wit.Owned CommandNode node)"),
        "CommandNode.then should return CommandNode"
    );
    assert!(
        cmd_java.contains("public CommandNode executeWithHandlerId(int id)"),
        "CommandNode.executeWithHandlerId should return CommandNode"
    );
    assert!(
        cmd_java.contains("return this;"),
        "chainable methods should return this"
    );
    assert!(
        cmd_java.contains("public String getDescription()"),
        "non-void method should keep its return type"
    );
    assert!(
        cmd_java.contains("public void ping()"),
        "unmatched resource method should remain void"
    );

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn drops_borrowed_export_resources() {
    let tmp = std::env::temp_dir().join(format!(
        "wit-bindgen-java-test-borrow-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).unwrap();

    let wit = r#"package test:demo2;

interface types {
    resource widget {
        constructor();
        get-name: func() -> string;
    }
}

world demo {
    use types.{widget};
    import types;

    export run: func(id: u32, w: borrow<widget>);
    export run-async: async func(id: u32, w: borrow<widget>);
}
"#;

    let wit_path = tmp.join("demo.wit");
    let out_dir = tmp.join("out");
    fs::write(&wit_path, wit).unwrap();

    let status = Command::new(bin())
        .args([
            "generate",
            wit_path.to_str().unwrap(),
            "--world",
            "demo",
            "--out-dir",
            out_dir.to_str().unwrap(),
        ])
        .status()
        .unwrap();
    assert!(status.success(), "wit-bindgen-java generate failed");

    let types_java = fs::read_to_string(out_dir.join("wit/imports/test/demo2/Types.java")).unwrap();
    assert!(
        types_java.contains("public void dropBorrowed()"),
        "resource class should expose dropBorrowed()"
    );

    let world_java = fs::read_to_string(out_dir.join("wit/worlds/Demo.java")).unwrap();
    let sync_start = world_java
        .find("wasmExportRun(")
        .expect("sync export wrapper should exist");
    let sync_end = world_java[sync_start..]
        .find("wasmExportRunAsync")
        .map(|offset| sync_start + offset)
        .unwrap_or(world_java.len());
    let sync_wrapper = &world_java[sync_start..sync_end];
    let sync_call = sync_wrapper
        .find("wit.worlds.DemoImpl.run(")
        .expect("sync export wrapper should call handler");
    let sync_drop = sync_wrapper
        .find("borrowed.dropBorrowed();")
        .expect("sync export wrapper should drop borrowed handle");
    assert!(
        sync_call < sync_drop,
        "borrow must be dropped after handler returns"
    );
    assert!(
        sync_wrapper.contains("finally {") && sync_wrapper.contains("if (borrowed != null)"),
        "sync export wrapper should release the borrow in finally"
    );

    let async_start = world_java
        .find("wasmExportRunAsync")
        .expect("async export wrapper should exist");
    let async_tail = &world_java[async_start..];
    let async_drop = async_tail
        .find("borrowed.dropBorrowed();")
        .expect("async export wrapper should drop borrowed handle");
    let async_return = async_tail
        .find("wasmTaskReturnRunAsync();")
        .expect("async export wrapper should call task-return");
    assert!(
        async_drop < async_return,
        "borrow must be dropped before task-return"
    );
    assert!(
        async_tail.contains("finally {")
            && async_tail[..async_return].contains("borrowed.dropBorrowed();"),
        "async export wrapper should release the borrow in finally"
    );

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn drops_borrowed_export_resource_through_export_interface_alias() {
    let tmp = std::env::temp_dir().join(format!(
        "wit-bindgen-java-test-borrow-alias-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).unwrap();

    let wit = r#"package test:demo8;

interface types {
    resource widget {
        constructor();
        get-name: func() -> string;
    }
}

interface callbacks {
    use types.{widget};
    invoke: func(callback: u32, w: borrow<widget>);
}

world demo {
    import types;
    export callbacks;
}
"#;

    let wit_path = tmp.join("demo.wit");
    let out_dir = tmp.join("out");
    fs::write(&wit_path, wit).unwrap();

    let status = Command::new(bin())
        .args([
            "generate",
            wit_path.to_str().unwrap(),
            "--world",
            "demo",
            "--out-dir",
            out_dir.to_str().unwrap(),
        ])
        .status()
        .unwrap();
    assert!(status.success(), "wit-bindgen-java generate failed");

    let callbacks_java =
        fs::read_to_string(out_dir.join("wit/exports/test/demo8/Callbacks.java")).unwrap();
    let invoke = export_wrapper(&callbacks_java, "Invoke");
    assert!(invoke.contains("wit.imports.test.demo8.Types.Widget borrowed = null;"));
    assert!(invoke.contains("borrowed = wit.imports.test.demo8.Types.Widget.fromBorrow(p1);"));
    assert!(invoke.contains("borrowed.dropBorrowed();"));
    assert!(invoke.contains("finally {") && invoke.contains("if (borrowed != null)"));

    let _ = fs::remove_dir_all(&tmp);
}

fn export_wrapper<'a>(source: &'a str, name: &str) -> &'a str {
    let marker = format!("wasmExport{name}(");
    let start = source
        .find(&marker)
        .unwrap_or_else(|| panic!("missing export wrapper {name}"));
    let rest = &source[start..];
    let end = rest
        .find("\n    }\n")
        .map(|offset| offset + "\n    }\n".len())
        .unwrap_or(rest.len());
    &rest[..end]
}

#[test]
fn drops_nested_and_returning_borrowed_export_resources() {
    let tmp = std::env::temp_dir().join(format!(
        "wit-bindgen-java-test-borrow-return-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).unwrap();

    let wit = r#"package test:demo2;

interface types {
    resource widget {
        constructor();
        get-name: func() -> string;
    }
}

world demo {
    use types.{widget};
    import types;

    record holder {
        w: borrow<widget>,
        id: u32,
    }

    export run-nested: func(h: holder);
    export get: func(id: u32, w: borrow<widget>) -> string;
    export get-async: async func(id: u32, w: borrow<widget>) -> string;
}
"#;

    let wit_path = tmp.join("demo.wit");
    let out_dir = tmp.join("out");
    fs::write(&wit_path, wit).unwrap();

    let status = Command::new(bin())
        .args([
            "generate",
            wit_path.to_str().unwrap(),
            "--world",
            "demo",
            "--out-dir",
            out_dir.to_str().unwrap(),
        ])
        .status()
        .unwrap();
    assert!(status.success(), "wit-bindgen-java generate failed");

    let world_java = fs::read_to_string(out_dir.join("wit/worlds/Demo.java")).unwrap();

    let nested = export_wrapper(&world_java, "RunNested");
    assert!(nested.contains("borrowed = wit.imports.test.demo2.Types.Widget.fromBorrow(p0);"));
    let nested_call = nested.find("wit.worlds.DemoImpl.runNested(").unwrap();
    let nested_drop = nested.find("borrowed.dropBorrowed();").unwrap();
    assert!(nested_call < nested_drop);
    assert!(nested.contains("finally {") && nested.contains("if (borrowed != null)"));

    let get = export_wrapper(&world_java, "Get");
    let get_call = get.find("wit.worlds.DemoImpl.get(").unwrap();
    let get_drop = get.find("borrowed.dropBorrowed();").unwrap();
    let get_return = get.find("return wit.worlds.Demo.RETURN_AREA;").unwrap();
    assert!(get_call < get_drop && get_drop < get_return);
    assert!(get.contains("finally {") && get.contains("if (borrowed != null)"));

    let get_async = export_wrapper(&world_java, "GetAsync");
    let async_call = get_async.find("wit.worlds.DemoImpl.getAsync(").unwrap();
    let async_drop = get_async.find("borrowed.dropBorrowed();").unwrap();
    let async_return = get_async
        .find("wasmTaskReturnGetAsync(address.toInt(), bytes.length);")
        .unwrap();
    assert!(async_call < async_drop && async_drop < async_return);
    assert!(get_async.contains("finally {") && get_async.contains("if (borrowed != null)"));

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn close_drops_borrowed_import_resources() {
    let tmp = std::env::temp_dir().join(format!(
        "wit-bindgen-java-test-close-borrowed-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).unwrap();

    let wit = r#"package test:demo6;

interface types {
    resource widget {
        constructor();
        get-name: func() -> string;
    }
}

world demo {
    import types;
}
"#;

    let wit_path = tmp.join("demo.wit");
    let out_dir = tmp.join("out");
    fs::write(&wit_path, wit).unwrap();

    let status = Command::new(bin())
        .args([
            "generate",
            wit_path.to_str().unwrap(),
            "--world",
            "demo",
            "--out-dir",
            out_dir.to_str().unwrap(),
        ])
        .status()
        .unwrap();
    assert!(status.success(), "wit-bindgen-java generate failed");

    let types_java = fs::read_to_string(out_dir.join("wit/imports/test/demo6/Types.java")).unwrap();
    assert!(
        types_java.contains("public static Widget fromBorrow(int handle)"),
        "resource class should expose fromBorrow"
    );
    assert!(
        !types_java.contains("boolean owned"),
        "close() should not gate on an owned flag"
    );
    let close_start = types_java
        .find("public void close()")
        .expect("resource class should expose close");
    let close_body = &types_java[close_start..];
    assert!(
        close_body.contains("if (handle != 0) {"),
        "close() should drop borrowed handles as well as owned handles"
    );

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn escapes_java_literal_and_restricted_keywords() {
    let tmp = std::env::temp_dir().join(format!(
        "wit-bindgen-java-test-keywords-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).unwrap();

    let wit = r#"package test:keywords;

interface types {
    variant value {
        null,
        true,
        false,
        default,
        new,
        open,
        when,
    }

    record item {
        null: u32,
    }
}

world demo {
    import types;
}
"#;

    let wit_path = tmp.join("demo.wit");
    let out_dir = tmp.join("out");
    fs::write(&wit_path, wit).unwrap();

    let status = Command::new(bin())
        .args([
            "generate",
            wit_path.to_str().unwrap(),
            "--world",
            "demo",
            "--out-dir",
            out_dir.to_str().unwrap(),
        ])
        .status()
        .unwrap();
    assert!(status.success(), "wit-bindgen-java generate failed");

    let types_java =
        fs::read_to_string(out_dir.join("wit/imports/test/keywords/Types.java")).unwrap();
    assert!(types_java.contains("static Value null_()"));
    assert!(types_java.contains("static Value true_()"));
    assert!(types_java.contains("static Value false_()"));
    assert!(types_java.contains("static Value default_()"));
    assert!(types_java.contains("static Value new_()"));
    assert!(types_java.contains("static Value open()"));
    assert!(types_java.contains("static Value when()"));
    assert!(!types_java.contains("Value null("));
    assert!(!types_java.contains("Value true("));
    assert!(!types_java.contains("Value false("));
    assert!(types_java.contains("int null_"));

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn frees_async_import_return_areas() {
    let tmp = std::env::temp_dir().join(format!(
        "wit-bindgen-java-test-async-retarea-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).unwrap();

    let wit = r#"package test:asyncarea;

interface host {
    fetch: async func(name: string) -> string;
}

world demo {
    import host;
}
"#;

    let wit_path = tmp.join("demo.wit");
    let out_dir = tmp.join("out");
    fs::write(&wit_path, wit).unwrap();

    let status = Command::new(bin())
        .args([
            "generate",
            wit_path.to_str().unwrap(),
            "--world",
            "demo",
            "--out-dir",
            out_dir.to_str().unwrap(),
        ])
        .status()
        .unwrap();
    assert!(status.success(), "wit-bindgen-java generate failed");

    let host_java =
        fs::read_to_string(out_dir.join("wit/imports/test/asyncarea/Host.java")).unwrap();
    assert!(
        host_java.contains("Address retArea = wit.worlds.Demo.Memory.malloc("),
        "async import wrapper should allocate a per-call return area"
    );
    let frees = host_java
        .matches("wit.worlds.Demo.Memory.free(retArea,")
        .count();
    assert!(
        frees >= 2,
        "both blocking and async import wrappers should free the return area, got {frees}"
    );

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn auto_closes_owned_export_resources() {
    let tmp = std::env::temp_dir().join(format!(
        "wit-bindgen-java-test-owned-export-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).unwrap();

    let wit = r#"package test:owned;

interface types {
    resource widget {
        constructor();
        get-name: func() -> string;
    }
}

world demo {
    use types.{widget};
    import types;

    export consume: func(w: widget);
    export consume-async: async func(w: widget);
}
"#;

    let wit_path = tmp.join("demo.wit");
    let out_dir = tmp.join("out");
    fs::write(&wit_path, wit).unwrap();

    let status = Command::new(bin())
        .args([
            "generate",
            wit_path.to_str().unwrap(),
            "--world",
            "demo",
            "--out-dir",
            out_dir.to_str().unwrap(),
        ])
        .status()
        .unwrap();
    assert!(status.success(), "wit-bindgen-java generate failed");

    let types_java = fs::read_to_string(out_dir.join("wit/imports/test/owned/Types.java")).unwrap();
    assert!(types_java.contains("private boolean retained;"));
    assert!(types_java.contains("public void retain()"));
    assert!(types_java.contains("public void autoClose()"));

    let world_java = fs::read_to_string(out_dir.join("wit/worlds/Demo.java")).unwrap();
    let sync_wrapper = export_wrapper(&world_java, "Consume");
    assert!(sync_wrapper.contains("owned = wit.imports.test.owned.Types.Widget.fromOwn(p0);"));
    assert!(sync_wrapper.contains("owned.autoClose();"));
    assert!(sync_wrapper.contains("finally {") && sync_wrapper.contains("if (owned != null)"));

    let async_wrapper = export_wrapper(&world_java, "ConsumeAsync");
    let async_call = async_wrapper.find("DemoImpl.consumeAsync(owned);").unwrap();
    let async_close = async_wrapper.find("owned.autoClose();").unwrap();
    let async_return = async_wrapper.find("wasmTaskReturnConsumeAsync();").unwrap();
    assert!(async_call < async_close && async_close < async_return);
    assert!(async_wrapper.contains("finally {") && async_wrapper.contains("if (owned != null)"));

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn closes_owned_resources_in_records() {
    let tmp = std::env::temp_dir().join(format!(
        "wit-bindgen-java-test-close-records-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).unwrap();

    let wit = r#"package test:records;

interface types {
    resource widget {
        constructor();
    }

    record holder {
        w: widget,
        name: string,
    }

    record wrapped {
        items: list<widget>,
        maybe: option<widget>,
    }

    variant choice {
        none,
        some(widget),
    }

    record boxed {
        choice: choice,
    }
}

world demo {
    use types.{widget, holder, wrapped, choice, boxed};
    import types;

    export get: func(w: widget) -> result<holder, string>;
    export make: func() -> boxed;
}
"#;

    let wit_path = tmp.join("demo.wit");
    let out_dir = tmp.join("out");
    fs::write(&wit_path, wit).unwrap();

    let status = Command::new(bin())
        .args([
            "generate",
            wit_path.to_str().unwrap(),
            "--world",
            "demo",
            "--out-dir",
            out_dir.to_str().unwrap(),
        ])
        .status()
        .unwrap();
    assert!(status.success(), "wit-bindgen-java generate failed");

    let types_java =
        fs::read_to_string(out_dir.join("wit/imports/test/records/Types.java")).unwrap();
    assert!(types_java.contains(
        "public record Holder(@wit.Owned Widget w, String name) implements AutoCloseable"
    ));
    assert!(types_java.contains("public record Wrapped(ArrayList<Widget> items, java.util.Optional<Widget> maybe) implements AutoCloseable"));
    assert!(types_java.contains("public sealed interface Choice extends AutoCloseable"));
    assert!(types_java.contains("void close();"));
    assert!(types_java.contains("public record Boxed(Choice choice) implements AutoCloseable"));
    assert!(types_java.contains("@wit.Owned"));
    assert!(types_java.contains("@wit.Borrowed"));
    assert!(out_dir.join("wit/Owned.java").is_file());
    assert!(out_dir.join("wit/Borrowed.java").is_file());
    assert!(types_java.contains("closeValue0"));
    assert!(types_java.contains("closeList"));
    assert!(types_java.contains("closeOption"));

    let world_java = fs::read_to_string(out_dir.join("wit/worlds/Demo.java")).unwrap();
    assert!(
        world_java.contains("public static final class Result<Ok, Err> implements AutoCloseable")
    );
    assert!(world_java.contains("public void close()"));

    let _ = fs::remove_dir_all(&tmp);
}
