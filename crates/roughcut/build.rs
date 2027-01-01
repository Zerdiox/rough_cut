use std::env;
use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};

const LIBRARY_LOADED_AT_ITS_FIRST_CALL: &str = "libmpv-2.dll";
const TOOLS_FOLDER_VARIABLE: &str = "ROUGHCUT_TOOLS";
const WHERE_THE_DEVELOPER_COMMANDS_PUT_THEIR_OUTPUT: &str = "../../target";
const NO_TOOLS: &str = "[]";
const NO_NOTICES: &str = "";
const PARTS_OF_THE_BUNDLE: [&str; 3] = ["tools.zst", "manifest.json", "NOTICES.txt"];

fn main() -> Result<(), Box<dyn Error>> {
    let elements_can_be_found_by_tests = env::var("PROFILE")? != "release";
    let fluent = slint_build::CompilerConfiguration::new()
        .with_style("fluent".into())
        .with_debug_info(elements_can_be_found_by_tests);
    slint_build::compile_with_config("ui/main.slint", fluent)?;
    println!("cargo:rustc-link-arg=/DELAYLOAD:{LIBRARY_LOADED_AT_ITS_FIRST_CALL}");
    println!("cargo:rustc-link-arg=delayimp.lib");

    let target = PathBuf::from(env::var("CARGO_MANIFEST_DIR")?)
        .join(WHERE_THE_DEVELOPER_COMMANDS_PUT_THEIR_OUTPUT);
    let generated = PathBuf::from(env::var("OUT_DIR")?);
    println!("cargo:rerun-if-env-changed={TOOLS_FOLDER_VARIABLE}");
    let tools = match env::var_os(TOOLS_FOLDER_VARIABLE).filter(|named| !named.is_empty()) {
        Some(named) => PathBuf::from(named),
        None => target.join("tools"),
    };
    let bundle = target.join("bundle");
    built_in(
        "ROUGHCUT_TOOLS_FETCHED",
        &tools.join("pins.json"),
        &generated.join("no-tools.json"),
        NO_TOOLS,
    )?;
    built_in(
        "ROUGHCUT_NOTICES",
        &bundle.join("NOTICES.txt"),
        &generated.join("no-notices.txt"),
        NO_NOTICES,
    )?;
    if env::var_os("CARGO_FEATURE_BUNDLED_TOOLS").is_some() {
        let missing: Vec<&str> = PARTS_OF_THE_BUNDLE
            .into_iter()
            .filter(|part| !bundle.join(part).is_file())
            .collect();
        if !missing.is_empty() {
            return Err(format!(
                "the bundled-tools feature needs {} in {}; run `cargo xtask fetch-tools`, \
                 `cargo xtask pack-tools` and `cargo xtask notices` first",
                missing.join(", "),
                bundle.display()
            )
            .into());
        }
        for part in PARTS_OF_THE_BUNDLE {
            println!("cargo:rerun-if-changed={}", bundle.join(part).display());
        }
        println!("cargo:rustc-env=ROUGHCUT_BUNDLE={}", bundle.display());
    }
    Ok(())
}

fn built_in(
    variable: &str,
    written_by_a_developer_command: &Path,
    stand_in: &Path,
    said_when_it_is_missing: &str,
) -> Result<(), Box<dyn Error>> {
    println!(
        "cargo:rerun-if-changed={}",
        written_by_a_developer_command.display()
    );
    let taken = if written_by_a_developer_command.is_file() {
        written_by_a_developer_command
    } else {
        fs::write(stand_in, said_when_it_is_missing)?;
        stand_in
    };
    println!("cargo:rustc-env={variable}={}", taken.display());
    Ok(())
}
