mod support;
use mimop_riscv::DecodeCache;
use mimop_riscv::hazard3::{Hart, Hazard3Config, StepOutcome};
use std::process::Command;

#[test]
fn clang_assembled_zcb_zcmp() {
    let tool = Command::new("clang")
        .arg("--target=riscv32-unknown-elf")
        .arg("-march=rv32ima_zicsr_zifencei_zba_zbb_zbs_zbkb_zca_zcb_zcmp")
        .args(["-c", "-x", "assembler", "/dev/null", "-o", "/dev/null"])
        .output();
    if !tool.as_ref().is_ok_and(|o| o.status.success())
        || !Command::new("ld.lld")
            .arg("--version")
            .output()
            .is_ok_and(|o| o.status.success())
    {
        mimop_testkit::toolchain::require_toolchain_or_skip(
            "missing clang RISC-V Zcb/Zcmp assembler or ld.lld",
        );
        return;
    }
    let dir = mimop_testkit::scratch::ScratchDir::new("zcmp-smoke");
    let source = dir.join("smoke.S");
    let elf = dir.join("smoke.elf");
    std::fs::write(
        &source,
        r#"
        .text
        .global _start
_start:
        li sp, 1024
        li s0, 42
        li s1, 3
        jal ra, func
        ebreak
func:
        cm.push {ra, s0}, -16
        li s0, 9
        c.mul s0, s1
        c.zext.b s0
        mv a0, s0
        cm.popret {ra, s0}, 16
        .section .tohost,"aw"
        .global tohost
tohost: .word 0
"#,
    )
    .unwrap();
    let build = Command::new("clang")
        .arg("--target=riscv32-unknown-elf")
        .arg("-march=rv32ima_zicsr_zifencei_zba_zbb_zbs_zbkb_zca_zcb_zcmp")
        .args([
            "-mabi=ilp32",
            "-nostdlib",
            "-fuse-ld=lld",
            "-Wl,-Ttext=0x10000",
            "-Wl,-e,_start",
        ])
        .arg(&source)
        .arg("-o")
        .arg(&elf)
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    let bytes = std::fs::read(&elf).unwrap();
    let (mut bus, entry, _) = support::elf::load(&bytes).unwrap();
    let mut hart = Hart::new(Hazard3Config::default());
    hart.set_pc(entry);
    let mut cache = DecodeCache::new();
    let mut outcome = StepOutcome::Retired;
    for _ in 0..20 {
        outcome = hart.step(&mut bus, &(), &mut cache);
        if outcome != StepOutcome::Retired {
            break;
        }
    }
    assert_eq!(outcome, StepOutcome::Trap { mcause: 3 });
    assert_eq!(hart.reg(10), 27);
    assert_eq!(hart.reg(8), 42);
    assert_eq!(hart.reg(2), 1024);
}
