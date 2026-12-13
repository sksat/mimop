use std::process::Command;

#[test]
fn runs_nucleo_l476_hello() {
    let Some(elf) = essiun_testkit::firmware::build_l476_asm(env!("CARGO_MANIFEST_DIR"), "hello")
    else {
        return;
    };
    let scratch = essiun_testkit::scratch::ScratchDir::new("cli-l476-hello");
    let path = scratch.join("hello.elf");
    std::fs::write(&path, elf).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_essiun"))
        .args([
            "run",
            path.to_str().unwrap(),
            "--board",
            "nucleo-l476rg",
            "--timeout",
            "100000",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.stdout, b"Hello from L476\r\n");
}

// The unmodified stm32l4xx-hal `adc` example logs over RTT. An undriven PC0 reads zero.
#[test]
fn rtt_streams_l476_hal_adc_log() {
    let Some(fw) = essiun_testkit::firmware::build_l476_hal(env!("CARGO_MANIFEST_DIR")) else {
        return;
    };
    let scratch = essiun_testkit::scratch::ScratchDir::new("cli-l476-rtt-adc");
    let path = scratch.join("adc.elf");
    std::fs::write(&path, fw.adc).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_essiun"))
        .args([
            "run",
            path.to_str().unwrap(),
            "--board",
            "nucleo-l476rg",
            "--rtt",
            "--timeout",
            "400000",
        ])
        .output()
        .unwrap();
    // The CLI writes RTT text to stderr.
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("Initializing... done.\nValue: 0\n"),
        "{stderr}"
    );
}

#[test]
fn l476_fault_capabilities() {
    let output = Command::new(env!("CARGO_BIN_EXE_essiun"))
        .args(["faults", "--board", "nucleo-l476rg", "--json"])
        .output()
        .unwrap();
    assert!(output.status.success());
    let caps: essiun_core::fault::FaultCapabilities =
        serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(caps.sram[1].base, 0x10000000);
    assert!(!caps.watchdog_reset);
}

#[cfg(feature = "scenario")]
#[test]
fn check_l476_scenario_wakes_from_stop2() {
    let Some(elf) = essiun_testkit::firmware::build_l476_asm(env!("CARGO_MANIFEST_DIR"), "stop2")
    else {
        return;
    };
    let scratch = essiun_testkit::scratch::ScratchDir::new("cli-l476-stop");
    let path = scratch.join("stop2.elf");
    let script = scratch.join("wake.ts");
    std::fs::write(&path, elf).unwrap();
    std::fs::write(
        &script,
        r#"import type { Scenario } from "essiun-scenario";
export default async function (s: Scenario<"nucleo-l476rg">) {
  await s.sleep("10ms");
  s.button("B1").press();
  await s.sleep("1ms");
}"#,
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_essiun"))
        .arg("check")
        .arg(path)
        .args(["--board", "nucleo-l476rg", "--scenario"])
        .arg(script)
        .args(["--expect-uart", "MSI"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}
