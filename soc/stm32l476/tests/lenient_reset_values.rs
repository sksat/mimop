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

#[test]
fn gpio_speed_defaults_match_silicon() {
    use essiun_stm32l476::gpio::{GpioPortInstance, PortId};
    for port in PortId::ALL {
        let expected = if port == PortId::A { 0x0c00_0000 } else { 0 };
        assert_eq!(port.capabilities().ospeedr, expected);
        let reset = essiun_stm32l476::lenient_reset_values::RESET_VALUES
            .iter()
            .find(|(addr, _)| *addr == port.base() + essiun_stm32l476::gpio::reg::OSPEEDR)
            .map_or(0, |(_, value)| *value);
        assert_eq!(reset, expected);
    }
}
