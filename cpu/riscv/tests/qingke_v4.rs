mod support;
use mimop_riscv::qingke_v4::*;
use support::Ram;
impl Bus for Ram {
    fn access(&mut self, a: u32, n: usize, w: Option<u32>) -> Result<u32, String> {
        if let Some(v) = w {
            self.load(a, &v.to_le_bytes()[..n]);
        }
        Ok(self.word(a) & (u32::MAX >> (32 - n * 8)))
    }
}
fn program(words: &[u32]) -> Ram {
    let mut r = Ram::new();
    for (i, v) in words.iter().enumerate() {
        r.load(i as u32 * 4, &v.to_le_bytes());
    }
    r
}
#[test]
fn sc_without_reservation_and_after_intervening_store() {
    // QingKe V4 §1.1
    let mut r = program(&[0x1820a1af, 0x1000a22f, 0x1820a1af]);
    let mut h = Hart::default();
    h.x[1] = 64;
    h.x[2] = 42;
    h.x[3] = 1;
    h.step(&mut r).unwrap();
    assert_eq!((h.x[3], r.word(64)), (0, 42));
    h.step(&mut r).unwrap();
    assert_eq!(h.x[4], 42);
    r.load(64, &[0; 4]);
    h.step(&mut r).unwrap();
    assert_eq!((h.x[3], r.word(64)), (0, 42));
}
#[test]
fn shared_integer_semantics() {
    use mimop_riscv::DecodeCache;
    use mimop_riscv::hazard3::Hazard3Config;
    let mut other = mimop_riscv::hazard3::Hart::new(Hazard3Config::default());
    other.set_pc(0);
    let mut cache = DecodeCache::new();
    let mut h = Hart::default();
    let mut r = program(&[
        0xfff00093, 0x00300113, 0x022081b3, 0x40218233, 0x022242b3, 0x00850085,
    ]);
    for _ in 0..7 {
        other.step(&mut r, &(), &mut cache);
        h.step(&mut r).unwrap();
        assert_eq!(h.pc, other.pc());
        assert_eq!(h.x, std::array::from_fn(|i| other.reg(i)));
    }
}
#[test]
fn startup_mret_and_gintenr() {
    let mut h = Hart::default();
    let mut r = program(&[0x30200073, 0x80047073]);
    h.status = 0x1880;
    h.epc = 4;
    h.step(&mut r).unwrap();
    assert_eq!(h.status & 8, 8);
    h.step(&mut r).unwrap();
    assert_eq!(h.status & 8, 0);
}
#[test]
fn unsupported_compressed() {
    assert!(
        Hart::default()
            .step(&mut program(&[0x8800]))
            .unwrap_err()
            .contains("XW")
    );
}

#[test]
fn riscv_tests() {
    use mimop_testkit::toolchain::require_toolchain_or_skip;
    use std::{fs, path::PathBuf, process::Command};
    let root = std::env::var_os("MIMOP_RISCV_TESTS_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("tests/riscv-tests"));
    if !root.join("isa/rv32ui/add.S").exists() || !root.join("env/p/riscv_test.h").exists() {
        require_toolchain_or_skip("missing cpu/riscv/tests/riscv-tests or env");
        return;
    }
    if !Command::new("clang")
        .arg("--print-targets")
        .output()
        .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains("riscv32"))
        || !Command::new("ld.lld")
            .arg("--version")
            .output()
            .is_ok_and(|o| o.status.success())
    {
        require_toolchain_or_skip("missing clang riscv32 or ld.lld");
        return;
    }
    let tmp = mimop_testkit::scratch::ScratchDir::new("v4c");
    fs::write(
        tmp.join("riscv_test.h"),
        r#"
#include_next "riscv_test.h"
#undef RVTEST_CODE_BEGIN
#undef RVTEST_CODE_END
#undef RVTEST_PASS
#undef RVTEST_FAIL
#define RVTEST_CODE_BEGIN .section .text.init; .globl _start; _start:
#define RVTEST_CODE_END unimp
#define RVTEST_PASS li t0,1; la t1,tohost; sw t0,0(t1); j .
#define RVTEST_FAIL li t0,2; la t1,tohost; sw t0,0(t1); j .
"#,
    )
    .unwrap();
    for suite in ["rv32ui", "rv32um", "rv32uc", "rv32ua"] {
        let mut count = 0;
        for src in fs::read_dir(root.join("isa").join(suite)).unwrap() {
            let path = src.unwrap().path();
            if path.extension().is_none_or(|s| s != "S")
                || matches!(path.file_stem().unwrap().to_str(), Some("lrsc" | "ma_data"))
            {
                continue;
            }
            let elf = tmp.join("test");
            assert!(
                Command::new("clang")
                    .args([
                        "--target=riscv32-unknown-elf",
                        "-march=rv32imac_zicsr_zifencei",
                        "-mabi=ilp32",
                        "-mno-relax",
                        "-nostdlib",
                        "-fuse-ld=lld",
                        "-I"
                    ])
                    .arg(tmp.join("."))
                    .arg("-I")
                    .arg(root.join("env/p"))
                    .arg("-I")
                    .arg(root.join("isa/macros/scalar"))
                    .arg("-T")
                    .arg(root.join("env/p/link.ld"))
                    .arg(&path)
                    .arg("-o")
                    .arg(&elf)
                    .status()
                    .unwrap()
                    .success()
            );
            let (mut bus, entry, tohost) = support::elf::load(&fs::read(elf).unwrap()).unwrap();
            let mut h = Hart::default();
            h.pc = entry;
            for _ in 0..1_000_000 {
                h.step(&mut bus).unwrap_or_else(|e| panic!("{path:?} {e}"));
                if bus.word(tohost) != 0 {
                    break;
                }
            }
            assert_eq!(bus.word(tohost), 1, "{path:?}");
            count += 1;
        }
        assert!(count > 0, "empty {suite}");
    }
}
const MRET: u32 = 0x30200073;
const WFI: u32 = 0x10500073;
#[test]
fn nesting_and_tail_chain() {
    // RM §§7.5.2.11, 7.5.3.1 and V4 §3.4
    let mut h = Hart::default();
    h.status = 8;
    h.intsyscr = 3;
    h.vector = 0x101;
    let mut b = program(&[]);
    for id in 16..19 {
        b.load(0x100 + 4 * id, &MRET.to_le_bytes());
    }
    h.pfic.access(0x100, 4, Some(7 << 16)).unwrap();
    h.pfic.access(0x410, 1, Some(0x80)).unwrap();
    h.x[1] = 1;
    h.pfic.pend(16);
    h.step(&mut b).unwrap();
    assert_eq!(h.pc, 0x140);
    h.x[1] = 2;
    h.pfic.pend(17);
    h.step(&mut b).unwrap();
    assert_eq!(h.pc, 0x144);
    h.x[1] = 3;
    h.x[8] = 4;
    h.pfic.pend(18);
    assert_eq!(h.pfic.access(0x4c, 4, None).unwrap(), 0x303);
    h.step(&mut b).unwrap();
    assert_eq!((h.pc, h.x[1]), (0x148, 2));
    h.step(&mut b).unwrap();
    assert_eq!(h.pc, 0x140);
    h.step(&mut b).unwrap();
    assert_eq!((h.pc, h.x[1], h.x[8]), (0, 1, 4));
}
#[test]
fn event_latch() {
    // V4 §§6.1–6.2, RM §7.5.2.38
    let mut b = program(&[WFI, WFI, WFI]);
    let mut h = Hart::default();
    h.pfic.access(0xd10, 4, Some(0x38)).unwrap();
    h.step(&mut b).unwrap();
    assert!(!h.sleeping());
    h.step(&mut b).unwrap();
    assert!(h.sleeping());
    h.pfic.pend(20);
    h.step(&mut b).unwrap();
    assert_eq!(h.pc, 12);
    assert!(h.sleeping());
}
#[test]
fn vectors() {
    // RM §§7.5.2.12–16, 7.5.3.2
    for mode in 0..4 {
        let mut b = program(&[0x73]);
        let mut h = Hart::default();
        h.vector = 0x100 | mode;
        let slot = 0x100 + 20 * (mode & 1);
        b.load(slot, &0x200u32.to_le_bytes());
        h.step(&mut b).unwrap();
        assert_eq!(h.cause, 11);
        assert_eq!(h.pc, if mode < 2 { slot } else { 0x200 });
    }
    for i in 0..4 {
        let mut h = Hart::default();
        h.status = 8;
        h.pfic.access(0x50 + i, 1, Some(20)).unwrap();
        h.pfic.access(0x60 + 4 * i, 4, Some(0x101)).unwrap();
        h.pfic.access(0x100, 4, Some(1 << 20)).unwrap();
        h.pfic.pend(20);
        h.step(&mut program(&[])).unwrap();
        assert_eq!(h.pc, 0x100);
    }
}
#[test]
fn systick() {
    // RM §7.5.5, V4 §5
    let mut t = SysTick::default();
    for offset in (0..24).step_by(4) {
        assert_eq!(t.access(offset, None).unwrap(), 0)
    }
    t.access(16, Some(2)).unwrap();
    t.access(0, Some(11)).unwrap();
    assert_eq!(t.next(), 16);
    t.advance(15);
    assert_eq!(t.next(), 1);
    t.advance(1);
    assert!(t.irq());
    assert_eq!(t.access(8, None).unwrap(), 0);
    t.access(4, Some(0)).unwrap();
    assert!(!t.irq());
    t.access(0, Some(0x8000003f)).unwrap();
    assert!(t.software());
    t.advance(2);
    assert!(t.irq());
    assert_eq!(t.access(8, None).unwrap(), 2);
}
#[test]
fn overflow_and_suppression() {
    // RM §§7.5.2.11, 7.5.3.1
    let mut h = Hart::default();
    let mut b = program(&[0x73]);
    h.intsyscr = 1;
    h.step(&mut b).unwrap();
    h.step(&mut b).unwrap();
    assert!(h.step(&mut b).unwrap_err().contains("overflow"));
    h.intsyscr |= 32;
    h.x[1] = 9;
    b.load(0, &MRET.to_le_bytes());
    h.step(&mut b).unwrap();
    assert_eq!((h.x[1], h.intsyscr), (9, 1));
}
#[test]
fn wfi_and_sleep_on_exit() {
    // V4 §6.2 and RM §7.5.2.38
    let mut h = Hart::default();
    h.status = 8;
    h.vector = 8;
    let mut b = program(&[WFI, 0, MRET]);
    h.pfic.access(0xd10, 4, Some(2)).unwrap();
    h.step(&mut b).unwrap();
    assert!(h.sleeping());
    h.pfic.pend(12);
    h.step(&mut b).unwrap();
    assert!(h.sleeping());
    h.pfic.access(0x100, 4, Some(1 << 12)).unwrap();
    h.step(&mut b).unwrap();
    assert_eq!(h.pc, 8);
    h.step(&mut b).unwrap();
    assert!(h.sleeping());
    assert_eq!(h.pc, 4);
}
#[test]
fn priorities_and_threshold() {
    // RM §§7.5.2.9, 7.5.2.37
    let mut h = Hart::default();
    for (a, val) in [
        (0, 12),
        (4, 0),
        (32, 0),
        (64, 0),
        (72, 0),
        (76, 0),
        (80, 0),
        (96, 0),
        (0x300, 0),
        (0x410, 0),
        (0xd10, 0),
    ] {
        assert_eq!(h.pfic.access(a, 4, None).unwrap(), val)
    }
    h.status = 8;
    h.vector = 0x101;
    h.pfic.access(0x410, 4, Some(0x3f40)).unwrap();
    assert_eq!(h.pfic.access(0x410, 4, None).unwrap(), 0x2040);
    h.pfic.access(0x40, 4, Some(32)).unwrap();
    h.pfic.access(0x100, 4, Some(3 << 16)).unwrap();
    h.pfic.pend(16);
    h.pfic.pend(17);
    let mut r = program(&[0x13]);
    h.step(&mut r).unwrap();
    assert_eq!(h.pc, 4);
    h.pfic.access(0x40, 4, Some(0)).unwrap();
    h.step(&mut r).unwrap();
    assert_eq!(h.pc, 0x144);
}
#[test]
fn breakpoints_without_hpe() {
    // V4 §2.2, RM §7.3
    for opcode in [0x00100073, 0x9002] {
        let mut h = Hart::default();
        h.vector = 0x101;
        let mut r = program(&[opcode]);
        r.load(0x124, &MRET.to_le_bytes());
        h.step(&mut r).unwrap();
        assert_eq!((h.epc, h.pc, h.cause), (0, 0x124, 3));
        h.x[10] = 123;
        h.step(&mut r).unwrap();
        assert_eq!(h.x[10], 123);
    }
}

#[test]
fn qingke_xwchc() {
    // llvm-mc -triple=riscv32 -mattr=+c,+xwchc -show-encoding
    for (store, load, base, offset, value) in [
        (0xbd70, 0x3d70, 10, 31, 0xab),
        (0xbd72, 0x3d72, 10, 62, 0x89ab),
        (0x87d0, 0x8790, 2, 15, 0xab),
        (0x87f0, 0x87b0, 2, 30, 0x89ab),
        (0xb110, 0x3110, 10, 1, 0xab),
        (0xa132, 0x2132, 10, 2, 0x89ab),
    ] {
        let mut r = program(&[store | load << 16]);
        let mut h = Hart::default();
        h.x[base] = 64;
        h.x[12] = 0xffff89ab;
        h.step(&mut r).unwrap();
        assert_eq!(r.word(64 + offset), value);
        h.x[12] = 0;
        h.step(&mut r).unwrap();
        assert_eq!((h.x[12], h.pc), (value, 4));
    }
    let mut h = Hart::default();
    h.x[10] = 65;
    let before = h.x;
    assert!(
        h.step(&mut program(&[0x2112]))
            .unwrap_err()
            .contains("misaligned")
    );
    assert_eq!((h.pc, h.x), (0, before));
}
