use mimop_stm32f4::{chip::F4Chip, f446::Stm32f446};
use std::{path::Path, process::Command};

#[test]
fn reset_table_matches_pinned_svd() {
    let table = Stm32f446::RESET_VALUES;
    assert!(table.iter().all(|(_, value)| *value != 0));
    assert!(table.windows(2).all(|pair| pair[0].0 < pair[1].0));
    let output = Command::new("python3")
        .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."))
        .args([
            "scripts/gen_lenient_reset_values.py",
            "--target",
            "stm32f446",
            "--stdout",
            "--pico-sdk",
            "third_party/pico-sdk",
            "--cmsis-svd-stm32",
            "third_party/cmsis-svd-stm32",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        include_str!("../src/f446/lenient_reset_values.rs")
    );
}
