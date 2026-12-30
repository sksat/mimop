#[path = "../../hazard3/tests/support/mod.rs"]
mod support;
use mimop_qingke_v4::*;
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
    use mimop_hazard3::{DecodeCache, Hazard3Config};
    let mut other = mimop_hazard3::Hart::new(Hazard3Config::default());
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
            .step(&mut program(&[0x2000]))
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
        .unwrap_or_else(|| PathBuf::from("../hazard3/tests/riscv-tests"));
    if !root.join("isa/rv32ui/add.S").exists() || !root.join("env/p/riscv_test.h").exists() {
        require_toolchain_or_skip("missing cpu/hazard3/tests/riscv-tests or env");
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
