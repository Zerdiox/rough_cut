use std::env;
use std::error::Error;

const LIBRARY_LOADED_AT_ITS_FIRST_CALL: &str = "libmpv-2.dll";

fn main() -> Result<(), Box<dyn Error>> {
    let elements_can_be_found_by_tests = env::var("PROFILE")? != "release";
    let fluent = slint_build::CompilerConfiguration::new()
        .with_style("fluent".into())
        .with_debug_info(elements_can_be_found_by_tests);
    slint_build::compile_with_config("ui/main.slint", fluent)?;
    println!("cargo:rustc-link-arg=/DELAYLOAD:{LIBRARY_LOADED_AT_ITS_FIRST_CALL}");
    println!("cargo:rustc-link-arg=delayimp.lib");
    Ok(())
}
