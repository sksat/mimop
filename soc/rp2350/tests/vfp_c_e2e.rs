//! FPv5-SP-D16 completeness E2E: GCC `-O2 -mfloat-abi=hard
//! -mfpu=fpv5-sp-d16` compiled C (`tests/firmware/fpv5_ops_c.c`) running on
//! the full `Rp2350System`, linked against the hard-float libgcc.
//!
//! The firmware exercises the instructions the libc/libgcc decode audit
//! found missing (VRINT*, VCVTA/N/M, VSEL, VMAXNM/VMINNM, fixed-point and
//! half-precision VCVT, VPUSH/VPOP, VLDM/VSTM, VLDR/VSTR.64, 64-bit and
//! scalar VMOV) and stores every result as a raw word; each expected value
//! is recomputed here on the host. Soft-float double arithmetic is left
//! out on purpose (libgcc's helpers need integer Thumb-2 encodings tracked
//! separately). Skips when the arm-none-eabi toolchain (with its hard-float
//! multilib) is unavailable.

use essiun_rp2350::system::{CpuCore, Rp2350System};

const OUT: u32 = 0x2003_0000;
const MARKER_BASE: u32 = 0xC0FF_EE00;

fn f(v: f32) -> u32 {
    v.to_bits()
}

/// The `out[]` words `run_all` must produce, in order.
fn expected() -> Vec<u32> {
    let mut e = Vec::new();
    for a in [2.5f32, -2.5, -0.3, 1.75, -1.75] {
        e.push(f(a.round())); // VRINTA
        e.push(f(a.floor())); // VRINTM
        e.push(f(a.ceil())); // VRINTP
        e.push(f(a.trunc())); // VRINTZ
        e.push(f(a.round_ties_even())); // VRINTX (FPSCR = RN)
        e.push(f(a.round_ties_even())); // VRINTR
        e.push(f(a.round_ties_even())); // VRINTN
        e.push(a.round() as i32 as u32); // VCVTA.S32
        e.push(a.floor() as i32 as u32);
        e.push(a.ceil() as i32 as u32);
        e.push(a.round_ties_even() as u32); // VCVTN.U32 (saturates at 0)
        e.push(a.floor() as i32 as u32); // VCVTM.S32
    }
    // VMAXNM / VMINNM.
    e.extend([f(1.0), f(1.0), f(0.0), f(-0.0)]);
    // VSEL.
    e.extend([f(10.0), f(20.0), f(10.0), f(20.0)]);
    // Fixed point (Q16): RTZ + saturation, and exact scaling back.
    e.extend([(-98304i32) as u32, 0x7FFF_FFFF, f(-1.5), f(1.0 / 65536.0)]);
    // Half precision: 3.140625 is exact in binary16, 70000 overflows.
    e.extend([f(3.140625), f(f32::INFINITY)]);
    // VPUSH/VPOP-preserved live values.
    e.push(f(23.75));
    // D-register traffic (a = sNaN, b = -0.0): D5 via 64-bit VMOV, D4[1]
    // via scalar VMOV, VLDMIA! base offset, D6 via VSTR/VLDR.64, then the
    // VSTMDB! image in memory.
    let (a, b) = (0x7F80_0001, 0x8000_0000);
    e.extend([b, a, b, 16, a, b, a, a]);
    let n = e.len() as u32;
    e.push(MARKER_BASE | n);
    e
}

#[test]
fn fpv5_c_firmware_matches_host_reference() {
    let Some(elf) =
        essiun_testkit::firmware::build_m33_c_hardfp(env!("CARGO_MANIFEST_DIR"), "fpv5_ops_c")
    else {
        eprintln!("arm-none-eabi-gcc (hard-float multilib) unavailable; skipping");
        return;
    };
    let want = expected();
    let marker_addr = OUT + 4 * (want.len() as u32 - 1);

    let mut sys = Rp2350System::new();
    sys.load_elf(&elf).expect("ELF load");
    let mut done = false;
    for _ in 0..500_000 {
        if sys.bus.sram().read32(marker_addr) == want.last().copied() {
            done = true;
            break;
        }
        assert!(sys.step_one(), "halted: {:?}", sys.halt_reason());
    }
    let CpuCore::Arm(state) = &sys.core0 else {
        unreachable!()
    };
    assert!(
        done,
        "firmware did not finish (pc = {:#010X})",
        state.reg.pc
    );

    let got: Vec<u32> = (0..want.len() as u32)
        .map(|i| sys.bus.sram().read32(OUT + 4 * i).unwrap())
        .collect();
    let mismatches: Vec<String> = got
        .iter()
        .zip(&want)
        .enumerate()
        .filter(|(_, (g, w))| g != w)
        .map(|(i, (g, w))| format!("out[{i}]: got {g:#010X}, want {w:#010X}"))
        .collect();
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}
