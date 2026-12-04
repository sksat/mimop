//! Thumb-32 integer ISA completion E2E (Phase R-4): gcc -O2 output for
//! cortex-m33 (64-bit math, long multiplies, variable shifts, TBB/TBH
//! switch tables, struct copies via LDM/STM/LDRD/STRD, PUSH.W/POP.W {.., pc}
//! prologues, LDREX/STREX and LDAEX/STLEX atomics) running on the full
//! `Rp2350System`. Every result is recomputed by a Rust reference model.
//!
//! Firmware: `tests/firmware/int_isa_c.c` + `int_isa_c_startup.s`, built
//! by testkit (`build_m33_c`). Skips when the arm-none-eabi toolchain is
//! missing.

use essiun_rp2350::system::{CpuCore, Rp2350System};
use object::{Object, ObjectSymbol};
use std::collections::HashMap;

const IN_U32: [u32; 8] = [
    0x0000_0025, // shl64 amount 37
    0x0000_002D, // shr64 amount 45
    0xDEAD_BEEF,
    0x8765_4321,
    0x8000_0001,
    0xFFFF_FFFD,
    0xF00D_CAFE,
    0x1234_5678,
];
const IN_U64: [u64; 4] = [
    0x0123_4567_89AB_CDEF,
    0xFEDC_BA98_7654_3210,
    0xFFFF_FFFF_0000_0001,
    0x8000_0000_0000_0005,
];
/// struct S { u32 a, b, c, d; u64 e; u32 f, g; } (32 bytes, e at offset 16).
const SRC_A_D: [u32; 4] = [0x1111_1111, 0x2222_2222, 0x4444_4444, 0x8888_8888];
const SRC_E: u64 = 0x0F0F_0F0F_F0F0_F0F0;
const SRC_FG: [u32; 2] = [0x1357_9BDF, 0x2468_ACE0];

fn body(k: u32) -> u32 {
    let inp = &IN_U32;
    let mut v = inp[(k & 7) as usize];
    for i in 0..3u32 {
        v = v
            .wrapping_mul(k + 3)
            .wrapping_add(inp[((i + k) & 7) as usize]);
        v ^= v >> (k + 1);
        v = v.wrapping_add(inp[((k + 5) & 7) as usize] << (i + 1));
    }
    v.wrapping_add(k)
}

fn expected() -> Vec<u32> {
    let i = &IN_U32;
    let q = &IN_U64;
    let mut r = Vec::new();
    let push64 = |r: &mut Vec<u32>, v: u64| {
        r.push(v as u32);
        r.push((v >> 32) as u32);
    };
    push64(&mut r, q[0].wrapping_mul(q[1]));
    push64(&mut r, (i[4] as i32 as i64 * i[5] as i32 as i64) as u64);
    push64(&mut r, i[6] as u64 * i[7] as u64);
    push64(&mut r, q[2].wrapping_add(i[6] as u64 * i[7] as u64));
    push64(
        &mut r,
        (q[3] as i64).wrapping_add(i[4] as i32 as i64 * i[5] as i32 as i64) as u64,
    );
    r.push(i[0].wrapping_sub(i[1].wrapping_mul(i[2])));
    for n in 0..4u32 {
        let sh = n * 9 + 1;
        r.push((i[3] << sh) ^ (i[3] >> sh) ^ ((i[4] as i32 >> sh) as u32));
    }
    push64(&mut r, q[0] << (i[0] & 63));
    push64(&mut r, ((q[1] as i64) >> (i[1] & 63)) as u64);
    for k in [0u32, 3, 6, 9] {
        r.push(match k {
            0 => 0x11,
            3 => i[1].wrapping_mul(5),
            6 => 0x77,
            _ => 0xEE,
        });
    }
    for k in [0u32, 7, 14, 21] {
        r.push(if k <= 19 { body(k) } else { 0xDEAD });
    }
    r.push(
        SRC_A_D.iter().fold(0, |acc, v| acc ^ v)
            ^ SRC_E as u32
            ^ (SRC_E >> 32) as u32
            ^ SRC_FG[0]
            ^ SRC_FG[1],
    );
    let (a, b) = (i[2], i[3]);
    let v = [
        i[0].wrapping_add(a),
        i[1].wrapping_add(b),
        i[2] ^ a,
        i[3] ^ b,
        i[4].wrapping_sub(a),
        i[5].wrapping_sub(b),
        i[6] | a,
        i[7] | b,
    ];
    let leaf = (a ^ b).wrapping_mul(3).wrapping_add(1);
    r.push(v.iter().enumerate().fold(leaf, |acc, (k, x)| {
        acc.wrapping_add(x.wrapping_mul(k as u32 + 1))
    }));
    r.push(10); // 5 x (relaxed + seq_cst) atomic increments
    let (x, y) = (i[5], i[6]);
    r.push(
        ((x >> 8) as u8 as u32)
            .wrapping_add((x >> 16) as u16 as i16 as i32 as u32)
            .wrapping_add(y.wrapping_add(y as u16 as u32)),
    );
    r
}

fn symbols(elf: &[u8]) -> HashMap<String, u32> {
    let file = object::File::parse(elf).expect("parse ELF");
    file.symbols()
        .filter_map(|s| Some((s.name().ok()?.to_string(), s.address() as u32)))
        .collect()
}

/// Mnemonics the firmware is written to make gcc emit (arm-none-eabi-gcc
/// 16.2 does). This is a *coverage* report, not a correctness check: the
/// result comparison below is what the test asserts, and every one of
/// these encodings is also pinned by the decode / execute unit tests
/// (`thumb32_int.rs`). Another gcc version (e.g. CI's) may pick different
/// but equivalent code, so a missing mnemonic is only reported.
const EXPECTED_MNEMONICS: &[&str] = &[
    "umull", "smull", "umlal", "smlal", "mla", "mls", "mul.w", "lsl.w", "lsr.w", "tbb", "tbh",
    "ldrd", "strd", "ldmia.w", "stmia.w", "stmdb", "ldrex", "strex", "ldaex", "stlex", "uxtah",
];

/// Mnemonics from [`EXPECTED_MNEMONICS`] absent in `objdump -d` output,
/// plus whether a 32-bit `{.., pc}` epilogue (objdump prints POP.W as
/// `ldmia.w sp!, {..}` or `pop.w {..}` depending on binutils) is present.
fn codegen_coverage(disasm: &str) -> (Vec<&'static str>, bool) {
    let present: std::collections::HashSet<&str> = disasm
        .lines()
        .filter_map(|l| l.split('\t').nth(2))
        .filter_map(|m| m.split_whitespace().next())
        .collect();
    let missing = EXPECTED_MNEMONICS
        .iter()
        .copied()
        .filter(|m| !present.contains(m))
        .collect();
    let pop_w_pc = disasm.lines().any(|l| {
        (l.contains("\tldmia.w\tsp!, {") || l.contains("\tpop.w\t{")) && l.contains(", pc}")
    });
    (missing, pop_w_pc)
}

#[test]
fn codegen_coverage_is_tolerant_of_objdump_spelling() {
    let ldmia = "  10:\te8bd 81f0 \tldmia.w\tsp!, {r4, r5, r6, r7, r8, pc}\n";
    let pop = "  10:\te8bd 81f0 \tpop.w\t{r4, r5, r6, r7, r8, pc}\n";
    assert!(codegen_coverage(ldmia).1);
    assert!(codegen_coverage(pop).1);
    assert!(!codegen_coverage("  10:\tbdf0      \tpop\t{r4, r5, r6, r7, pc}\n").1);
    assert!(codegen_coverage(pop).0.contains(&"umull"));
}

fn report_codegen_coverage(elf: &[u8]) {
    let path = std::env::temp_dir().join(format!("essiun-int-isa-{}.elf", std::process::id()));
    std::fs::write(&path, elf).expect("write temp ELF");
    let out = std::process::Command::new("arm-none-eabi-objdump")
        .arg("-d")
        .arg(&path)
        .output();
    let _ = std::fs::remove_file(&path);
    let Ok(out) = out else {
        essiun_testkit::toolchain::require_toolchain_or_skip(
            "arm-none-eabi-objdump unavailable for codegen coverage report",
        );
        return;
    };
    assert!(
        out.status.success(),
        "arm-none-eabi-objdump failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let (missing, pop_w_pc) = codegen_coverage(&String::from_utf8_lossy(&out.stdout));
    if !missing.is_empty() || !pop_w_pc {
        eprintln!(
            "note: this arm-none-eabi-gcc did not emit {missing:?}{} for int_isa_c.c; \
             the E2E run still checks results, but those encodings are only \
             covered by the unit tests with this compiler",
            if pop_w_pc {
                ""
            } else {
                " / a POP.W {.., pc} epilogue"
            }
        );
    }
}

#[test]
fn gcc_o2_integer_code_runs_on_rp2350() {
    let Some(elf) = essiun_testkit::firmware::build_m33_c(env!("CARGO_MANIFEST_DIR"), "int_isa_c")
    else {
        essiun_testkit::toolchain::require_toolchain_or_skip(
            "arm-none-eabi toolchain not available",
        );
        return;
    };
    report_codegen_coverage(&elf);
    let sym = symbols(&elf);
    let addr = |name: &str| *sym.get(name).unwrap_or_else(|| panic!("symbol {name}"));

    let mut sys = Rp2350System::new();
    sys.load_elf(&elf).expect("ELF load");
    let sram = sys.bus.sram_mut();
    for (k, v) in IN_U32.iter().enumerate() {
        sram.load(addr("in_u32") + 4 * k as u32, &v.to_le_bytes());
    }
    for (k, v) in IN_U64.iter().enumerate() {
        sram.load(addr("in_u64") + 8 * k as u32, &v.to_le_bytes());
    }
    let s = addr("src_struct");
    for (k, v) in SRC_A_D.iter().enumerate() {
        sram.load(s + 4 * k as u32, &v.to_le_bytes());
    }
    sram.load(s + 16, &SRC_E.to_le_bytes());
    sram.load(s + 24, &SRC_FG[0].to_le_bytes());
    sram.load(s + 28, &SRC_FG[1].to_le_bytes());

    let done = addr("int_isa_done") & !1;
    let mut steps = 0u32;
    loop {
        let CpuCore::Arm(state) = &sys.core0 else {
            unreachable!()
        };
        if state.reg.pc == done {
            break;
        }
        assert!(sys.step_one(), "halted: {:?}", sys.halt_reason());
        steps += 1;
        assert!(steps < 200_000, "firmware did not finish");
    }

    let expect = expected();
    let res = addr("results");
    let sram = sys.bus.sram_mut();
    let count = sram.read32(res + 63 * 4).unwrap();
    assert_eq!(count as usize, expect.len(), "result count");
    let got: Vec<u32> = (0..count)
        .map(|k| sram.read32(res + 4 * k).unwrap())
        .collect();
    for (k, (g, e)) in got.iter().zip(&expect).enumerate() {
        assert_eq!(g, e, "results[{k}]: got {g:#010x}, expected {e:#010x}");
    }
}
