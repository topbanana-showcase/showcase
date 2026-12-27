fn main() {
    // The tests that start Tauri (tests/updates_fetch.rs) need the Windows
    // controls that tauri_build asks for in the app itself.
    println!("cargo:rustc-link-arg-tests=/MANIFEST:EMBED");
    println!("cargo:rustc-link-arg-tests=/MANIFESTDEPENDENCY:type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'");
    // Counts the finished builds, so two copies are easy to compare: one more
    // with every release build.
    println!("cargo:rerun-if-changed=build-number.txt");
    println!("cargo:rustc-env=SHOWCASE_BUILD={}", std::fs::read_to_string("build-number.txt").unwrap_or_default().trim());
    tauri_build::build()
}
