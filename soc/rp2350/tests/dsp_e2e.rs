//! DSP extension E2E (Phase R-4): gcc -O2 -mcpu=cortex-m33 code using the
//! `arm_acle.h` DSP / SIMD32 intrinsics (plus inline asm for the
//! instructions without one) running on the full `Rp2350System`. Every
//! result, including the GE flags (observed via SEL) and the Q flag
//! (observed via `__saturation_occurred` / MRS), is recomputed by the
//! independent ARM ARM pseudocode model in `cpu/cortex-m/tests/support/dsp_ref.rs`.
//!
//! Firmware: `tests/firmware/dsp_c.c` + `dsp_c_startup.s`, built by
//! testkit (`build_m33_c`). Skips only when the arm-none-eabi toolchain is
//! missing (a build failure panics).

#[path = "../../../cpu/cortex-m/tests/support/dsp_ref.rs"]
mod dsp_ref;

use dsp_ref::*;
use essiun_rp2350::system::{CpuCore, Rp2350System};
use object::{Object, ObjectSymbol};
use std::collections::HashMap;

const IN_U32: [u32; 8] = [
    0x7FFF_8000,
    0x8001_7FFF,
    0xFFFF_0001,
    0x00FF_7F80,
    0x1234_5678,
    0x8000_0000,
    0xDEAD_BEEF,
    0x0102_FEFD,
];

/// `__sel(0xFFFFFFFF, 0)` after a GE-setting instruction.
fn ge_mask(ge: u8) -> u32 {
    sel(0xFFFF_FFFF, 0, ge)
}

/// The modulo (S/U-prefixed) parallel forms are the ones that write GE.
fn sets_ge(mn: &str) -> bool {
    !["q", "sh", "uq", "uh"].iter().any(|p| mn.starts_with(p))
}

fn expected() -> Vec<(String, u32)> {
    let mut r: Vec<(String, u32)> = Vec::new();
    let put = |r: &mut Vec<(String, u32)>, what: String, v: u32| r.push((what, v));
    for k in 0..4usize {
        let (a, b, c) = (IN_U32[k], IN_U32[(k + 3) & 7], IN_U32[(k + 5) & 7]);
        let t = |s: &str| format!("k={k} {s}");
        for mn in PARALLEL_MNEMONICS {
            // GE is never observed stale: every GE read follows a
            // GE-setting instruction.
            let (rd, ge) = parallel(mn, a, b, 0);
            put(&mut r, t(mn), rd);
            if sets_ge(mn) {
                put(&mut r, t(&format!("{mn} GE")), ge_mask(ge));
            }
        }
        let q = |r: &mut Vec<(String, u32)>, what: &str, (v, q): (u32, bool)| {
            r.push((t(what), v));
            r.push((t(&format!("{what} Q")), q as u32));
        };
        q(&mut r, "qadd", qarith("qadd", a, b, false));
        q(&mut r, "qsub", qarith("qsub", a, b, false));
        q(&mut r, "qdbl", qarith("qadd", a, a, false));
        q(&mut r, "qdadd", qarith("qdadd", a, b, false));
        q(&mut r, "qdsub", qarith("qdsub", a, b, false));
        q(&mut r, "ssat16 #8", ssat16(a, 8, false));
        q(&mut r, "usat16 #7", usat16(a, 7, false));

        put(&mut r, t("usad8"), usad8(a, b));
        put(&mut r, t("usada8"), usada8(a, b, c));
        put(&mut r, t("sxtb16"), sxtab16(None, a, 0));
        put(&mut r, t("sxtab16"), sxtab16(Some(a), b, 0));
        put(&mut r, t("uxtb16"), uxtab16(None, a, 0));
        put(&mut r, t("uxtab16"), uxtab16(Some(a), b, 0));
        put(&mut r, t("sxtb16 ror 8"), sxtab16(None, a, 8));
        put(&mut r, t("uxtab16 ror 16"), uxtab16(Some(a), b, 16));
        put(&mut r, t("pkhbt lsl 7"), pkhbt(a, b, 7));
        put(&mut r, t("pkhtb asr 13"), pkhtb(a, b, 13));
        put(&mut r, t("pkhtb asr 32"), pkhtb(a, b, 32));
        put(&mut r, t("pkhbt idiom"), pkhbt(a, b, 16));

        for (mn, x, y) in [
            ("smulbb", false, false),
            ("smulbt", false, true),
            ("smultb", true, false),
            ("smultt", true, true),
        ] {
            put(&mut r, t(mn), smla_xy(a, b, None, x, y, false).0);
        }
        for (mn, x, y) in [
            ("smlabb", false, false),
            ("smlabt", false, true),
            ("smlatb", true, false),
            ("smlatt", true, true),
        ] {
            q(&mut r, mn, smla_xy(a, b, Some(c), x, y, false));
        }
        put(&mut r, t("smulwb"), smlaw(a, b, None, false, false).0);
        put(&mut r, t("smulwt"), smlaw(a, b, None, true, false).0);
        q(&mut r, "smlawb", smlaw(a, b, Some(c), false, false));
        q(&mut r, "smlawt", smlaw(a, b, Some(c), true, false));
        let (lo, hi) = smlal_xy(a, b, c, a, false, false);
        put(&mut r, t("smlalbb lo"), lo);
        put(&mut r, t("smlalbb hi"), hi);
        let (lo, hi) = smlal_xy(a, b, c, b, true, true);
        put(&mut r, t("smlaltt lo"), lo);
        put(&mut r, t("smlaltt hi"), hi);

        q(&mut r, "smuad", smlad(a, b, None, false, false));
        q(&mut r, "smuadx", smlad(a, b, None, true, false));
        put(&mut r, t("smusd"), smlsd(a, b, None, false, false).0);
        put(&mut r, t("smusdx"), smlsd(a, b, None, true, false).0);
        q(&mut r, "smlad", smlad(a, b, Some(c), false, false));
        q(&mut r, "smladx", smlad(a, b, Some(c), true, false));
        q(&mut r, "smlsd", smlsd(a, b, Some(c), false, false));
        q(&mut r, "smlsdx", smlsd(a, b, Some(c), true, false));
        for (mn, sub, x) in [
            ("smlald", false, false),
            ("smlaldx", false, true),
            ("smlsld", true, false),
            ("smlsldx", true, true),
        ] {
            let (lo, hi) = smlald(a, b, c, a, sub, x);
            put(&mut r, t(&format!("{mn} lo")), lo);
            put(&mut r, t(&format!("{mn} hi")), hi);
        }

        put(&mut r, t("smmul"), smm(a, b, None, false, false));
        put(&mut r, t("smmulr"), smm(a, b, None, false, true));
        put(&mut r, t("smmla"), smm(a, b, Some(c), false, false));
        put(&mut r, t("smmlar"), smm(a, b, Some(c), false, true));
        put(&mut r, t("smmls"), smm(a, b, Some(c), true, false));
        put(&mut r, t("smmlsr"), smm(a, b, Some(c), true, true));
        put(&mut r, t("smmul idiom"), smm(a, b, None, false, false));
    }
    for k in 0..2u32 {
        let v = IN_U32[k as usize] << (4 * k);
        put(
            &mut r,
            format!("msr APSR_g #{k}"),
            ge_mask(((v >> 16) & 0xF) as u8),
        );
    }
    r
}

fn symbols(elf: &[u8]) -> HashMap<String, u32> {
    let file = object::File::parse(elf).expect("parse ELF");
    file.symbols()
        .filter_map(|s| Some((s.name().ok()?.to_string(), s.address() as u32)))
        .collect()
}

#[test]
fn gcc_o2_dsp_intrinsics_run_on_rp2350() {
    let Some(elf) = essiun_testkit::firmware::build_m33_c(env!("CARGO_MANIFEST_DIR"), "dsp_c")
    else {
        essiun_testkit::toolchain::require_toolchain_or_skip(
            "arm-none-eabi toolchain not available",
        );
        return;
    };
    let sym = symbols(&elf);
    let addr = |name: &str| *sym.get(name).unwrap_or_else(|| panic!("symbol {name}"));

    let mut sys = Rp2350System::new();
    sys.load_elf(&elf).expect("ELF load");
    let sram = sys.bus.sram_mut();
    for (k, v) in IN_U32.iter().enumerate() {
        sram.load(addr("in_u32") + 4 * k as u32, &v.to_le_bytes());
    }

    let done = addr("dsp_done") & !1;
    let mut steps = 0u32;
    loop {
        let CpuCore::Arm(state) = &sys.core0 else {
            unreachable!()
        };
        if state.reg.pc() == done {
            break;
        }
        assert!(sys.step_one(), "halted: {:?}", sys.halt_reason());
        steps += 1;
        assert!(steps < 200_000, "firmware did not finish");
    }

    let expect = expected();
    let sram = sys.bus.sram_mut();
    let count = sram.read32(addr("n_results")).unwrap();
    assert_eq!(count as usize, expect.len(), "result count");
    let res = addr("results");
    let mut bad = Vec::new();
    for (k, (what, e)) in expect.iter().enumerate() {
        let g = sram.read32(res + 4 * k as u32).unwrap();
        if g != *e {
            bad.push(format!(
                "results[{k}] {what}: got {g:#010x}, expected {e:#010x}"
            ));
        }
    }
    assert!(
        bad.is_empty(),
        "{} mismatches:\n{}",
        bad.len(),
        bad.join("\n")
    );
}
