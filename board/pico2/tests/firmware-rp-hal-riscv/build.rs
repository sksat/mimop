fn main() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../../third_party/rp-hal/rp235x-hal-examples");
    println!("cargo:rustc-link-search={}", dir.display());
    println!("cargo:rerun-if-changed={}", dir.join("rp235x_riscv.x").display());
}
