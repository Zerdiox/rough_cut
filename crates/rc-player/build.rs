const LIBRARY_LOADED_AT_ITS_FIRST_CALL: &str = "libmpv-2.dll";

fn main() {
    println!("cargo:rustc-link-arg=/DELAYLOAD:{LIBRARY_LOADED_AT_ITS_FIRST_CALL}");
    println!("cargo:rustc-link-arg=delayimp.lib");
}
