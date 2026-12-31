#[test]
fn console() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    if !root.join("third_party/ch32-hal/Cargo.toml").exists() {
        return;
    }
    assert!(
        std::process::Command::new("sh")
            .arg(root.join("soc/ch32x035/tests/firmware/check.sh"))
            .output()
            .unwrap()
            .status
            .success()
    );
    let result = std::process::Command::new(env!("CARGO_BIN_EXE_mimop"))
        .arg("run")
        .arg(root.join("target/riscv32imc-unknown-none-elf/debug/xiao"))
        .args(["--board", "xiao-ch32x035", "--timeout", "20ms"])
        .output()
        .unwrap();
    assert!(
        result.status.success() && String::from_utf8_lossy(&result.stdout).contains("XIAO\r\n"),
        "{result:?}"
    );
}

#[test]
fn adc_scenario_and_browser_restore() {
    use mimop::assert_dsl::MemWidth;
    use mimop_cli::web_json::Emulator;
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    if !root.join("third_party/ch32-hal/Cargo.toml").exists() {
        return;
    }
    assert!(
        std::process::Command::new("sh")
            .arg(root.join("soc/ch32x035/tests/firmware/check.sh"))
            .output()
            .unwrap()
            .status
            .success()
    );
    let elf = root.join("target/riscv32imc-unknown-none-elf/debug/adc");
    let dir = mimop_testkit::scratch::ScratchDir::new("ch32-adc");
    let path = dir.join("adc.ts");
    std::fs::write(
        &path,
        r#"import type { Scenario } from "mimop-scenario";
export default async function(s: Scenario<"xiao-ch32x035">) {
    s.adc(0).setMillivolts(1650);
    await s.sleep("2ms");
}"#,
    )
    .unwrap();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_mimop"))
        .arg("check")
        .arg(&elf)
        .args(["--board", "xiao-ch32x035", "--scenario"])
        .arg(path)
        .args([
            "--timeout",
            "200000tick",
            "--expect-no-halt",
            "--assert",
            "memory_u16[0x20003000] == 2048",
        ])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let mut web = Emulator::new("xiao-ch32x035").unwrap();
    web.load_elf(&std::fs::read(elf).unwrap()).unwrap();
    web.set_adc_millivolts(0, 1650).unwrap();
    let mut copy = Emulator::new("xiao-ch32x035").unwrap();
    copy.restore_state(&web.save_state(false).unwrap()).unwrap();
    copy.run_slice(96000);
    assert_eq!(
        copy.scenario_board_ref()
            .read_memory(0x20003000, MemWidth::U16),
        Some(2048)
    );
}
