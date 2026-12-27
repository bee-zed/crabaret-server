// Icon, version and name for Windows, compiled beforehand by packaging/windows/build.ps1
fn main() {
    println!("cargo:rerun-if-env-changed=CRABARET_RES");
    if let Ok(f) = std::env::var("CRABARET_RES") {
        println!(
            "cargo:rustc-link-arg-bins={f}\\{}.res",
            std::env::var("CARGO_PKG_NAME").unwrap()
        )
    }
}
