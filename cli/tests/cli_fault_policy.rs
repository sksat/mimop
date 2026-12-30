//! `mimop run --fault-policy deliver|halt` and the lockup report printed
//! on halt.
//!
//! The firmware is a hand-built ELF (no toolchain needed): one PT_LOAD
//! segment at 0x2000_0000 holding a vector table (SP, reset; every other
//! vector 0) and `udf #0` at the reset entry. Under `deliver` the
//! UsageFault escalates to HardFault, whose vector 0 is entered with
//! EPSR.T = 0 and locks up on INVSTATE; under `halt` the run stops on the
//! raw `UndefinedInstruction` error before delivery.

use std::path::PathBuf;
use std::process::Command;

const LOAD_ADDR: u32 = 0x2000_0000;
const CODE_OFFSET: u32 = 0x40;

/// Minimal little-endian ELF32 / EM_ARM executable with one PT_LOAD.
fn udf_elf() -> Vec<u8> {
    let mut image = vec![0u8; CODE_OFFSET as usize];
    image[0..4].copy_from_slice(&0x2004_0000u32.to_le_bytes()); // SP
    image[4..8].copy_from_slice(&(LOAD_ADDR + CODE_OFFSET + 1).to_le_bytes());
    image.extend_from_slice(&0xDE00u16.to_le_bytes()); // udf #0
    image.extend_from_slice(&0xE7FEu16.to_le_bytes()); // b .

    const EHDR: u32 = 52;
    const PHDR: u32 = 32;
    let data_off = EHDR + PHDR;
    let mut elf = Vec::new();
    elf.extend_from_slice(&[0x7F, b'E', b'L', b'F', 1, 1, 1, 0]);
    elf.extend_from_slice(&[0; 8]);
    let h16 = |v: u16| v.to_le_bytes();
    let h32 = |v: u32| v.to_le_bytes();
    elf.extend_from_slice(&h16(2)); // ET_EXEC
    elf.extend_from_slice(&h16(40)); // EM_ARM
    elf.extend_from_slice(&h32(1)); // EV_CURRENT
    elf.extend_from_slice(&h32(LOAD_ADDR + CODE_OFFSET + 1)); // e_entry
    elf.extend_from_slice(&h32(EHDR)); // e_phoff
    elf.extend_from_slice(&h32(0)); // e_shoff
    elf.extend_from_slice(&h32(0x0500_0200)); // e_flags (EABI5, soft float)
    elf.extend_from_slice(&h16(EHDR as u16));
    elf.extend_from_slice(&h16(PHDR as u16));
    elf.extend_from_slice(&h16(1)); // e_phnum
    elf.extend_from_slice(&h16(40)); // e_shentsize
    elf.extend_from_slice(&h16(0)); // e_shnum
    elf.extend_from_slice(&h16(0)); // e_shstrndx
    assert_eq!(elf.len() as u32, EHDR);
    elf.extend_from_slice(&h32(1)); // PT_LOAD
    elf.extend_from_slice(&h32(data_off));
    elf.extend_from_slice(&h32(LOAD_ADDR)); // p_vaddr
    elf.extend_from_slice(&h32(LOAD_ADDR)); // p_paddr
    elf.extend_from_slice(&h32(image.len() as u32)); // p_filesz
    elf.extend_from_slice(&h32(image.len() as u32)); // p_memsz
    elf.extend_from_slice(&h32(7)); // RWX
    elf.extend_from_slice(&h32(4));
    elf.extend_from_slice(&image);
    elf
}

fn write_elf(name: &str) -> (mimop_testkit::scratch::ScratchDir, PathBuf) {
    let dir = mimop_testkit::scratch::ScratchDir::new("cli-fault");
    let path = dir.join(name);
    std::fs::write(&path, udf_elf()).unwrap();
    (dir, path)
}

fn run(args: &[&str]) -> (i32, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_mimop"))
        .args(args)
        .output()
        .expect("run mimop");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[test]
fn deliver_is_the_default_and_prints_the_lockup_report() {
    let (_dir, elf) = write_elf("default.elf");
    let elf = elf.to_str().unwrap();
    for extra in [&[][..], &["--fault-policy", "deliver"][..]] {
        let mut args = vec!["run", elf, "--board", "pico2", "--timeout", "100tick"];
        args.extend_from_slice(extra);
        let (code, stderr) = run(&args);
        assert_eq!(code, 1, "{stderr}");
        assert!(stderr.contains("HALTED: core0 lockup"), "{stderr}");
        assert!(
            stderr.contains("LOCKUP: core0 in HardFault (exception 3)"),
            "{stderr}"
        );
        assert!(
            stderr.contains("cause: UsageFault(INVSTATE) at pc=0x00000000"),
            "{stderr}"
        );
        assert!(
            stderr.contains("CFSR=0x00030000 HFSR=0x40000000"),
            "UNDEFINSTR | INVSTATE, FORCED: {stderr}"
        );
    }
}

#[test]
fn halt_policy_stops_before_delivery_without_a_lockup() {
    let (_dir, elf) = write_elf("halt.elf");
    let (code, stderr) = run(&[
        "run",
        elf.to_str().unwrap(),
        "--board",
        "xiao-rp2350",
        "--timeout",
        "100tick",
        "--fault-policy",
        "halt",
    ]);
    assert_eq!(code, 1, "{stderr}");
    assert!(
        stderr.contains("HALTED: core0 cpu error: UndefinedInstruction"),
        "{stderr}"
    );
    assert!(!stderr.contains("LOCKUP"), "{stderr}");
}

#[test]
fn check_prints_the_lockup_report_on_failure() {
    let (_dir, elf) = write_elf("check.elf");
    let (code, stderr) = run(&[
        "check",
        elf.to_str().unwrap(),
        "--board",
        "pico2",
        "--timeout",
        "100tick",
        "--expect-no-halt",
    ]);
    assert_eq!(code, 1, "{stderr}");
    assert!(stderr.contains("[expect-no-halt]"), "{stderr}");
    assert!(stderr.contains("LOCKUP: core0 in HardFault"), "{stderr}");
}

#[test]
fn rp2040_boards_deliver_and_halt() {
    let (_dir, elf) = write_elf("rp2040.elf");
    for board in ["pico", "xiao-rp2040"] {
        let base = [
            "run",
            elf.to_str().unwrap(),
            "--board",
            board,
            "--timeout",
            "100tick",
        ];
        let mut deliver = base.to_vec();
        deliver.extend(["--fault-policy", "deliver"]);
        let (code, stderr) = run(&deliver);
        assert_eq!(code, 1, "{stderr}");
        assert!(stderr.contains("LOCKUP: core0 in HardFault"), "{stderr}");
        assert!(stderr.contains("INVSTATE"), "{stderr}");
        assert!(
            stderr.contains("CFSR=0x00000000 HFSR=0x00000000"),
            "{stderr}"
        );

        let mut halt = base.to_vec();
        halt.extend(["--fault-policy", "halt"]);
        let (code, stderr) = run(&halt);
        assert_eq!(code, 1, "{stderr}");
        assert!(stderr.contains("UndefinedInstruction"), "{stderr}");
        assert!(!stderr.contains("LOCKUP:"), "{stderr}");
    }
}

#[test]
fn invalid_policy_value_is_a_usage_error() {
    let (_dir, elf) = write_elf("bad.elf");
    let (code, stderr) = run(&["run", elf.to_str().unwrap(), "--fault-policy", "ignore"]);
    assert_eq!(code, 2, "{stderr}");
    assert!(
        stderr.contains("deliver") && stderr.contains("halt"),
        "{stderr}"
    );
}
