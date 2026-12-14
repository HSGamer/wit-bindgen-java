use anyhow::{Context, Result, bail};
use clap::Parser;
use std::borrow::Cow;
use std::fs;
use std::path::{Path, PathBuf};
use std::str;
use wasm_encoder::{Encode, Section};
use wit_bindgen_core::{Files, WorldGenerator, wit_parser::Resolve};
use wit_component::{ComponentEncoder, StringEncoding};

#[derive(Debug, Parser)]
#[command(
    name = "wit-bindgen-java",
    version,
    about = "WIT bindings generator and stock-TeaVM WasmGC componentizer for Java"
)]
enum Cli {
    /// Generate Java guest bindings for a WIT world.
    Generate {
        #[clap(flatten)]
        opts: wit_bindgen_java::Opts,
        #[clap(flatten)]
        args: WitArgs,
        /// Where to place generated Java files.
        #[clap(long = "out-dir")]
        out_dir: Option<PathBuf>,
        /// Check that generated files are up-to-date without writing them.
        #[clap(long)]
        check: bool,
    },

    /// Rewrite a stock TeaVM `wasm-gc` core Wasm module into a standalone core
    /// Wasm module (exporting linear memory and internalizing TeaVM JS imports).
    Shim {
        /// Path to the input core `.wasm` module produced by TeaVM `wasm-gc`.
        #[clap(value_name = "INPUT_WASM")]
        input: PathBuf,
        /// Path to write the rewritten standalone core `.wasm` module.
        #[clap(short, long, value_name = "OUTPUT_WASM")]
        output: PathBuf,
    },

    /// Convert a stock TeaVM `wasm-gc` core Wasm module into a WebAssembly
    /// Component by running the TeaVM standalone shim, embedding WIT metadata,
    /// and encoding with `wit-component`.
    Componentize {
        /// Path to the input core `.wasm` module produced by TeaVM `wasm-gc`.
        #[clap(value_name = "INPUT_WASM")]
        input: PathBuf,
        /// Path to write the output WebAssembly Component `.wasm`.
        #[clap(short, long, value_name = "OUTPUT_WASM")]
        output: PathBuf,
        /// Locations of WIT file(s) describing the component world.
        #[clap(long = "wit", required = true, value_name = "WIT")]
        wit: Vec<PathBuf>,
        /// World within the WIT package to target (optional if there is only one).
        #[clap(short, long)]
        world: Option<String>,
        /// Comma-separated list of WIT features to enable (`@unstable`).
        #[clap(long)]
        features: Vec<String>,
        /// Activate all WIT features (`@unstable`).
        #[clap(long)]
        all_features: bool,
    },
}

#[derive(Debug, Parser)]
struct WitArgs {
    /// Locations of WIT file(s) to generate bindings for.
    #[clap(value_name = "WIT", index = 1, required = true)]
    wit: Vec<PathBuf>,

    /// Optionally specified world that bindings are generated for.
    #[clap(short, long)]
    world: Option<String>,

    /// Comma-separated list of features that should be enabled when processing
    /// WIT files.
    #[clap(long)]
    features: Vec<String>,

    /// Whether or not to activate all WIT features when processing WIT files.
    #[clap(long)]
    all_features: bool,
}

fn load_resolve(
    wit_paths: &[PathBuf],
    world: Option<&str>,
    features: &[String],
    all_features: bool,
) -> Result<(Resolve, wit_bindgen_core::wit_parser::WorldId)> {
    let mut resolve = Resolve {
        all_features,
        ..Default::default()
    };
    for feature_group in features {
        for feature in feature_group
            .split(',')
            .flat_map(|s| s.split_whitespace())
            .filter(|f| !f.is_empty())
        {
            resolve.features.insert(feature.to_string());
        }
    }
    let mut main_packages = Vec::new();
    for wit in wit_paths {
        let (pkg, _files) = resolve
            .push_path(wit)
            .with_context(|| format!("failed to load WIT path {wit:?}"))?;
        main_packages.push(pkg);
    }
    let world_id = resolve.select_world(&main_packages, world)?;
    Ok((resolve, world_id))
}

fn has_component_type_sections(wasm: &[u8]) -> bool {
    for payload in wasmparser::Parser::new(0).parse_all(wasm) {
        if let Ok(wasmparser::Payload::CustomSection(s)) = payload
            && s.name().starts_with("component-type")
        {
            return true;
        }
    }
    false
}

fn write_output(path: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)
            .with_context(|| format!("failed to create directory {parent:?}"))?;
    }
    fs::write(path, bytes).with_context(|| format!("failed to write {path:?}"))?;
    Ok(())
}

fn main() -> Result<()> {
    env_logger::init();

    match Cli::parse() {
        Cli::Generate {
            opts,
            args,
            out_dir,
            check,
        } => {
            let (mut resolve, world) = load_resolve(
                &args.wit,
                args.world.as_deref(),
                &args.features,
                args.all_features,
            )?;
            let mut files = Files::default();
            let mut generator: Box<dyn WorldGenerator> = opts.build();
            generator.generate(&mut resolve, world, &mut files)?;

            for (name, contents) in files.iter() {
                let dst = match &out_dir {
                    Some(path) => path.join(name),
                    None => PathBuf::from(name),
                };
                eprintln!("Generating {dst:?}");

                if check {
                    let prev = fs::read(&dst).with_context(|| format!("failed to read {dst:?}"))?;
                    if prev != contents {
                        if let (Ok(utf8_prev), Ok(utf8_contents)) =
                            (str::from_utf8(&prev), str::from_utf8(contents))
                            && !utf8_prev
                                .chars()
                                .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
                            && utf8_prev.lines().eq(utf8_contents.lines())
                        {
                            bail!(
                                "{} differs only in line endings (CRLF vs. LF).",
                                dst.display()
                            );
                        }
                        bail!("not up to date: {}", dst.display());
                    }
                    continue;
                }

                write_output(&dst, contents)?;
            }
        }

        Cli::Shim { input, output } => {
            let raw = fs::read(&input).with_context(|| format!("failed to read {input:?}"))?;
            let standalone = wit_bindgen_java::wasm_shim::standalone_teavm_wasm(&raw)
                .with_context(|| format!("failed to rewrite TeaVM wasm module {input:?}"))?;
            wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
                .validate_all(&standalone)
                .context("rewritten core wasm module failed validation")?;
            write_output(&output, &standalone)?;
        }

        Cli::Componentize {
            input,
            output,
            wit,
            world,
            features,
            all_features,
        } => {
            let raw = fs::read(&input).with_context(|| format!("failed to read {input:?}"))?;
            let mut core_wasm = wit_bindgen_java::wasm_shim::standalone_teavm_wasm(&raw)
                .with_context(|| format!("failed to rewrite TeaVM wasm module {input:?}"))?;

            if !has_component_type_sections(&core_wasm) {
                let (resolve, world_id) =
                    load_resolve(&wit, world.as_deref(), &features, all_features)?;
                let encoded = wit_component::metadata::encode(
                    &resolve,
                    world_id,
                    StringEncoding::UTF8,
                    None,
                    false,
                )?;
                let section = wasm_encoder::CustomSection {
                    name: Cow::Borrowed("component-type"),
                    data: Cow::Borrowed(&encoded),
                };
                core_wasm.push(section.id());
                section.encode(&mut core_wasm);
            }

            let component = ComponentEncoder::default()
                .module(&core_wasm)
                .context("failed to load core module into ComponentEncoder")?
                .validate(true)
                .encode()
                .context("failed to encode WebAssembly Component")?;

            wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
                .validate_all(&component)
                .context("encoded component failed validation")?;

            write_output(&output, &component)?;
        }
    }

    Ok(())
}

#[test]
fn verify_cli() {
    use clap::CommandFactory;
    Cli::command().debug_assert();
}
