fn main() {
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    let script = if cfg!(feature = "rp235xa") {
        "memory-rp235xa.x"
    } else {
        "memory-rp2040.x"
    };
    std::fs::copy(script, out.join("memory.x")).unwrap();
    println!("cargo:rustc-link-search={}", out.display());
    println!("cargo:rerun-if-changed={script}");
}
