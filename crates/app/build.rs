//! Compiles the `.slint` files into Rust at build time, so the UI is checked by
//! the compiler and ships inside the binary (no files to load at runtime).
fn main() {
    // `fluent` gives native-feeling scrollbars on both macOS and Windows.
    let config = slint_build::CompilerConfiguration::new().with_style("fluent".into());
    slint_build::compile_with_config("../../ui/app.slint", config).expect("the Slint UI should compile");
}
