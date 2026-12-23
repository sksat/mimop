use std::process::Command;

#[test]
fn generated_table_matches_pinned_svd() {
    let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let sdk = repo.join("third_party/pico-sdk");
    let svd = repo.join("third_party/cmsis-svd-stm32");
    let required = std::env::var("ESSIUN_REQUIRE_SVD").as_deref() == Ok("1");
    if !required
        && ["STM32H743.svd", "STM32H753.svd"]
            .iter()
            .any(|file| !svd.join("stm32h7").join(file).exists())
    {
        return;
    }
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
            "stm32h743",
            "--stdout",
        ])
        .output();
    let output = match output {
        Err(e) if !required && e.kind() == std::io::ErrorKind::NotFound => return,
        result => result.unwrap(),
    };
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

#[test]
fn crypto_windows_are_h753_only() {
    use essiun_stm32h743::{Part, system::Stm32h743System};
    for part in [Part::H743, Part::H753] {
        let mut sys = Stm32h743System::with_part(part, None);
        for (a, name) in [(0x48021000, "CRYP"), (0x48021400, "HASH")] {
            assert!(sys.cpu_read32(a).is_err());
            assert_eq!(part.decode(a), (part == Part::H753).then_some((name, a, a)));
            sys.set_mmio_policy(essiun_core::board::MmioPolicy::Lenient);
            assert_eq!(sys.cpu_read32(a).is_ok(), part == Part::H753);
            sys.set_mmio_policy(essiun_core::board::MmioPolicy::Strict);
        }
    }
}
