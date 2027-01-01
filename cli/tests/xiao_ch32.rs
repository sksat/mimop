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

// CH32X035 RM §§8, 18.2.3. GET_DESCRIPTOR uses both host DMA banks.
#[test]
fn usb_host_descriptor() {
    use std::{fs, process::Command};
    let dir = mimop_testkit::scratch::ScratchDir::new("usb-host");
    let asm = dir.join("host.S");
    let elf = dir.join("host.elf");
    fs::write(
        &asm,
        r#"
.text
.global _start
_start:
    li t0,0x40021000
    sw zero,4(t0)
    li t1,17
    sw t1,24(t0)
    li t0,0x40010018
    li t1,128
    sw t1,0(t0)
    li t0,0x4001101c
    li t1,0x44444488
    sw t1,0(t0)
    li t0,0x40023400
    li t1,0x89
    sb t1,0(t0)
    li t1,1
    sb t1,1(t0)
    li t1,0x48
    sb t1,13(t0)
    li t1,256
    sh t1,24(t0)
    li t1,512
    sh t1,28(t0)
    li t2,0x20000200
    li t1,0x01000680
    sw t1,0(t2)
    li t1,0x80000
    sw t1,4(t2)
    li t1,8
    sb t1,44(t0)
    li t1,0xd0
    sb t1,40(t0)
1:  lbu t1,6(t0)
    andi t1,t1,2
    beqz t1,1b
    sb t1,6(t0)
    li t1,128
    sb t1,42(t0)
    li t1,0x90
    sb t1,40(t0)
2:  j 2b
"#,
    )
    .unwrap();
    let status = Command::new("clang")
        .args([
            "--target=riscv32",
            "-march=rv32imac",
            "-fuse-ld=lld",
            "-nostdlib",
            "-Wl,-N,--image-base=0,-Ttext=0",
        ])
        .arg(&asm)
        .arg("-o")
        .arg(&elf)
        .status();
    let Ok(status) = status else {
        mimop_testkit::toolchain::require_toolchain_or_skip("missing clang");
        return;
    };
    assert!(status.success());
    fs::write(
        dir.join("mimop.toml"),
        r#"format_version=1
name="USB"
[[boards]]
id="main"
type="xiao-ch32x035"
firmware="host.elf"
usb_peer="hub:keyboard,cdc"
"#,
    )
    .unwrap();
    for project in [false, true] {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_mimop"));
        cmd.arg("check");
        if project {
            cmd.arg(dir.path());
        } else {
            cmd.arg(&elf)
                .args(["--board", "xiao-ch32x035", "--usb-peer", "storage"]);
        }
        let out = cmd
            .args([
                "--timeout",
                "5000tick",
                "--expect-no-halt",
                "--assert",
                "memory_u16[0x20000100] == 274",
            ])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
    }
}
