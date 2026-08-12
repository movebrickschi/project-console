fn main() {
    // The sidecar produced by `scripts/prepare-sidecar.mjs` is named with the
    // build target triple, so the runtime needs to know it to find the binary.
    let target = std::env::var("TARGET").unwrap_or_default();
    println!("cargo:rustc-env=PROJECT_CONSOLE_TARGET_TRIPLE={target}");
    tauri_build::build();
}
