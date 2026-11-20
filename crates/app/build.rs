//! Compiles the `.slint` files into Rust at build time, so the UI is checked by
//! the compiler and ships inside the binary (no files to load at runtime).
//! On Windows it also embeds the app icon and version into the .exe.
fn main() {
    // `fluent` gives native-feeling scrollbars on both macOS and Windows.
    let config = slint_build::CompilerConfiguration::new().with_style("fluent".into());
    slint_build::compile_with_config("../../ui/app.slint", config).expect("the Slint UI should compile");

    // The *target* OS, read at run time: `#[cfg(windows)]` in a build script
    // means the machine running the build, which is a Mac when the Windows
    // app is cross-compiled (scripts/release-local.sh).
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("../../packaging/windows/ClassPing.ico")
            .set("ProductName", "ClassPing")
            .set("FileDescription", "ClassPing")
            .set("CompanyName", "ClassPing")
            .set("LegalCopyright", "Copyright © Kelvin Wilch");
        res.compile()
            .expect("the Windows icon and version info should embed");
    }
}
