// Both the desktop app and the standalone CLI compile the same model catalog.
// Keep this in sync with the target dependencies in the desktop Cargo.toml.
pub fn main() {
    println!("cargo:rustc-check-cfg=cfg(sotto_sherpa)");
    if supported() {
        println!("cargo:rustc-cfg=sotto_sherpa");
    }
}

pub fn supported() -> bool {
    matches!(
        std::env::var("CARGO_CFG_TARGET_OS").as_deref(),
        Ok("windows" | "macos")
    ) || linux()
}

pub fn linux() -> bool {
    std::env::var("TARGET").as_deref() == Ok("x86_64-unknown-linux-gnu")
}
