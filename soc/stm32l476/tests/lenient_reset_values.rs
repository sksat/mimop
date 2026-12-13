use std::process::Command;

#[test]
fn generated_table_matches_pinned_svd() {
    let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let sdk = repo.join("third_party/pico-sdk");
    let svd = repo.join("third_party/cmsis-svd-stm32");
    let output = Command::new("python3")
        .arg(repo.join("scripts/gen_lenient_reset_values.py"))
        .args([
            "--repo-root",
            repo.to_str().unwrap(),
            "--pico-sdk",
            sdk.to_str().unwrap(),
            "--cmsis-svd-stm32",
            svd.to_str().unwrap(),
            "--target",
            "stm32l476",
            "--stdout",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        output.stdout,
        include_bytes!("../src/lenient_reset_values.rs")
    );
}
