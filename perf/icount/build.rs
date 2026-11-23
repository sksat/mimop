fn main() {
    let rustc = std::env::var("RUSTC").unwrap_or_else(|_| "rustc".into());
    let output = std::process::Command::new(rustc)
        .arg("-V")
        .output()
        .expect("rustc -V");
    assert!(output.status.success(), "rustc -V failed");
    let version = String::from_utf8(output.stdout).expect("rustc version UTF-8");
    println!("cargo:rustc-env=ESSIUN_BUILD_RUSTC={}", version.trim());
}
