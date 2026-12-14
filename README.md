# wit-bindgen-java

WIT guest bindings generator and stock-TeaVM `wasm-gc` componentizer for Java WebAssembly Components, maintained for [Pumpkin](https://github.com/Pumpkin-MC/Pumpkin).

## How it works

1. **`wit-bindgen-java generate`** generates plain Java bindings from `.wit` files (using TeaVM `@Import`/`@Export` and `org.teavm.runtime.heap.Heap` / `Address` internally for Canonical ABI lifting/lowering).
2. Compile your Java sources with `javac` and **unmodified stock TeaVM (`0.17.0`+)** targeting `wasm-gc` from Maven Central — no custom TeaVM fork required.
3. **`wit-bindgen-java componentize`** rewrites the stock TeaVM `wasm-gc` core module (exporting linear memory, internalizing TeaVM JS-runtime imports, and stripping JS-only exports), embeds the WIT `component-type` section, and encodes a valid WebAssembly Component that runs directly in Wasmtime with zero JavaScript.

## Usage

```bash
# 1. Generate Java bindings from WIT
wit-bindgen-java generate path/to/wit --world my-world --out-dir src/main/java

# 2. Compile Java bytecode with javac + stock TeaVM wasm-gc -> classes.wasm

# 3. Turn stock TeaVM classes.wasm into a WebAssembly Component
wit-bindgen-java componentize classes.wasm --wit path/to/wit --world my-world -o plugin.wasm
```

If you only want the standalone core Wasm module (without wrapping into a Component):

```bash
wit-bindgen-java shim classes.wasm -o standalone.core.wasm
```

## License

Dual-licensed under Apache-2.0 (with LLVM-exception) or MIT.
