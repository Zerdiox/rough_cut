use std::env;
use std::error::Error;
use std::fs;
use std::path::PathBuf;

const LIBRARY_LOADED_AT_ITS_FIRST_CALL: &str = "libmpv-2.dll";
const IMPORT_LIBRARY_THAT_WAS_FETCHED: &str = "libmpv.dll.a";
const IMPORT_LIBRARY_THE_LINKER_LOOKS_FOR: &str = "mpv.lib";
const FOLDER_VARIABLE: &str = "ROUGHCUT_TOOLS";
const WHERE_THE_DEVELOPER_COMMAND_PUTS_THEM: &str = "../../target/tools";

fn main() -> Result<(), Box<dyn Error>> {
    println!("cargo:rerun-if-env-changed={FOLDER_VARIABLE}");
    let tools = match env::var_os(FOLDER_VARIABLE).filter(|named| !named.is_empty()) {
        Some(named) => PathBuf::from(named),
        None => PathBuf::from(env::var("CARGO_MANIFEST_DIR")?)
            .join(WHERE_THE_DEVELOPER_COMMAND_PUTS_THEM),
    };
    let fetched = tools.join(IMPORT_LIBRARY_THAT_WAS_FETCHED);
    let for_the_linker = PathBuf::from(env::var("OUT_DIR")?);
    println!("cargo:rerun-if-changed={}", fetched.display());
    fs::copy(
        &fetched,
        for_the_linker.join(IMPORT_LIBRARY_THE_LINKER_LOOKS_FOR),
    )
    .map_err(|failure| {
        format!(
            "{} could not be read: {failure}; run `cargo xtask fetch-tools` first, or set \
             {FOLDER_VARIABLE} to a folder that holds the fetched tools",
            fetched.display()
        )
    })?;
    println!(
        "cargo:rustc-link-search=native={}",
        for_the_linker.display()
    );
    println!("cargo:rustc-link-arg=/DELAYLOAD:{LIBRARY_LOADED_AT_ITS_FIRST_CALL}");
    println!("cargo:rustc-link-arg=delayimp.lib");
    Ok(())
}
