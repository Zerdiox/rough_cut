use std::env;
use std::error::Error;
use std::fs;
use std::path::PathBuf;

const LIBRARY_LOADED_AT_ITS_FIRST_CALL: &str = "libmpv-2.dll";
const IMPORT_LIBRARY_IN_THE_ARCHIVE: &str = "libmpv.dll.a";
const IMPORT_LIBRARY_THE_LINKER_LOOKS_FOR: &str = "mpv.lib";

fn main() -> Result<(), Box<dyn Error>> {
    let elements_can_be_found_by_tests = env::var("PROFILE")? != "release";
    let fluent = slint_build::CompilerConfiguration::new()
        .with_style("fluent".into())
        .with_debug_info(elements_can_be_found_by_tests);
    slint_build::compile_with_config("ui/main.slint", fluent)?;
    link_libmpv_without_needing_it_at_start()?;
    Ok(())
}

fn link_libmpv_without_needing_it_at_start() -> Result<(), Box<dyn Error>> {
    let unpacked = PathBuf::from(env::var("CARGO_MANIFEST_DIR")?)
        .join("target")
        .join("mpv");
    let from_the_archive = unpacked.join(IMPORT_LIBRARY_IN_THE_ARCHIVE);
    let for_the_linker = unpacked.join(IMPORT_LIBRARY_THE_LINKER_LOOKS_FOR);
    println!("cargo:rerun-if-changed={}", from_the_archive.display());
    fs::copy(&from_the_archive, &for_the_linker).map_err(|failure| {
        format!(
            "{} could not be copied to {}: {failure}; unpack the mpv-dev archive into {} first",
            from_the_archive.display(),
            for_the_linker.display(),
            unpacked.display()
        )
    })?;
    println!("cargo:rustc-link-search=native={}", unpacked.display());
    println!("cargo:rustc-link-arg-bins=/DELAYLOAD:{LIBRARY_LOADED_AT_ITS_FIRST_CALL}");
    println!("cargo:rustc-link-arg-bins=delayimp.lib");
    Ok(())
}
