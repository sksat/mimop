//! Phase R-4 coproc Step 1 — GPIO coprocessor (GPIOC, CP0) end to end on
//! the full `Rp2350System`.
//!
//! GPIOC reaches SIO through the real `SystemBus` (so writes raise
//! `SioWriteEffect::GpioDirty` and join the FUNCSEL-merging GPIO resolve).
//! Two kinds of fixture:
//!
//! * `gpioc_ops.c` / `gpioc_ops_sio.s` — a firmware pair doing the same GPIO
//!   sequence through GPIOC and through SIO MMIO stores (built at test time,
//!   skipped when the arm-none-eabi toolchain is missing);
//! * short instruction streams loaded straight into SRAM (always run). Their
//!   halfwords come from `arm-none-eabi-as -mcpu=cortex-m33 -mthumb` on the
//!   mnemonic in the adjacent comment.

use mimop_rp2350::system::{CpuCore, Rp2350System};

const CODE_BASE: u32 = 0x2000_0000;
const CPACR_OFFSET: u32 = 0xD88; // SCS offset of CPACR (0xE000_ED88)
const IO_BANK0_BASE: u32 = 0x4002_8000;
const FUNCSEL_SIO: u32 = 5;
const DONE: u32 = 0x600D_600D;

fn build(name: &str) -> Option<Vec<u8>> {
    if name == "gpioc_ops" {
        mimop_testkit::firmware::build_pico_sdk_rp2350_firmware(env!("CARGO_MANIFEST_DIR"), name)
    } else {
        mimop_testkit::firmware::build_m33_asm(env!("CARGO_MANIFEST_DIR"), name)
    }
}

fn arm(sys: &Rp2350System) -> &mimop_rp2350::cpu::CpuState {
    let CpuCore::Arm(state) = &sys.core0 else {
        unreachable!("core0 is ARM")
    };
    state
}

fn arm_mut(sys: &mut Rp2350System) -> &mut mimop_rp2350::cpu::CpuState {
    let CpuCore::Arm(state) = &mut sys.core0 else {
        unreachable!("core0 is ARM")
    };
    state
}

/// Pad inputs presented to both firmwares (distinct from any OUT value).
const IN_LO: u32 = 0xCAFE_F00D;
const IN_HI: u32 = 0x0000_BEEF;
// pico-sdk hardware/regs/{pads_qspi,sio}.h: SS, SD2 and SD3 have pull-ups after boot.
const QSPI_IDLE: u32 = (1 << 27) | (1 << 30) | (1 << 31);

/// Load `name`, present the pad inputs, run to the `done` sentinel.
fn run_firmware(elf: &[u8]) -> Rp2350System {
    let mut sys = Rp2350System::new();
    sys.load_elf(elf).expect("ELF load");
    sys.set_external_gpio_input(u64::from(IN_LO) | (u64::from(IN_HI) << 32));
    for _ in 0..400 {
        if arm(&sys).reg.r[0] == DONE {
            break;
        }
        assert!(sys.step_one(), "halted: {:?}", sys.halt_reason());
    }
    assert_eq!(arm(&sys).reg.r[0], DONE, "firmware did not finish");
    sys
}

/// (r4..=r12, lr) — the read-back registers of the firmware pair.
fn readbacks(sys: &Rp2350System) -> [u32; 10] {
    let r = &arm(sys).reg;
    [
        r.r[4],
        r.r[5],
        r.r[6],
        r.r[7],
        r.r[8],
        r.r[9],
        r.r[10],
        r.r[11],
        r.r[12],
        r.lr(),
    ]
}

/// (SIO out lo/hi, oe lo/hi, resolved out lo/hi, resolved oe lo/hi).
fn gpio_view(sys: &Rp2350System) -> [u32; 8] {
    [
        sys.periph.sio.gpio.out(),
        sys.periph.sio.gpio_hi.out(),
        sys.periph.sio.gpio.oe(),
        sys.periph.sio.gpio_hi.oe(),
        sys.resolved_gpio.out(),
        sys.resolved_gpio_hi.out(),
        sys.resolved_gpio.oe(),
        sys.resolved_gpio_hi.oe(),
    ]
}

#[test]
fn gpioc_firmware_matches_its_sio_mmio_twin() {
    let (Some(gpioc), Some(sio)) = (build("gpioc_ops"), build("gpioc_ops_sio")) else {
        return;
    };
    let via_gpioc = run_firmware(&gpioc);
    let via_sio = run_firmware(&sio);

    assert_eq!(gpio_view(&via_gpioc), gpio_view(&via_sio));
    assert_eq!(readbacks(&via_gpioc), readbacks(&via_sio));

    // Absolute values (worked out from the sequence in gpioc_ops.c), so a
    // shared misunderstanding cannot make both sides agree on garbage.
    // FUNCSEL = SIO only on GPIO0-7, 25, 32-35: resolved = SIO & that mask.
    let (out_lo, out_hi, oe_lo, oe_hi) = (0x0200_0184, 0x1B, 0x0200_00B7, 0x0F);
    assert_eq!(
        gpio_view(&via_gpioc),
        [
            out_lo,
            out_hi,
            oe_lo,
            oe_hi,
            out_lo & 0x0200_00FF,
            out_hi & 0xF,
            oe_lo & 0x0200_00FF,
            oe_hi & 0xF,
        ]
    );
    let (driven_lo, driven_hi) = (oe_lo & 0x0200_00FF, oe_hi & 0xF);
    let in_lo = (out_lo & driven_lo) | (IN_LO & !driven_lo);
    let in_hi = (out_hi & driven_hi) | (IN_HI & !driven_hi) | QSPI_IDLE;
    assert_eq!(
        readbacks(&via_gpioc),
        [
            out_lo, out_hi, oe_lo, oe_hi, out_lo, out_hi, in_lo, in_hi, in_lo, in_hi
        ],
        "IN reads sample the pads: SIO levels where driven, the input elsewhere"
    );
    assert!(
        via_gpioc.resolved_gpio.is_output_high(25),
        "LED pin driven by gpioc_bit_out_set(25)"
    );
}

/// Point core0 at `halfwords` in SRAM with CP0 enabled and FUNCSEL = SIO
/// on `sio_pins`.
fn boot_stream(halfwords: &[u16], sio_pins: &[u32]) -> Rp2350System {
    let bytes: Vec<u8> = halfwords.iter().flat_map(|hw| hw.to_le_bytes()).collect();
    let mut sys = Rp2350System::new();
    sys.bus.sram_mut().load(CODE_BASE, &bytes);
    sys.scs0.write(CPACR_OFFSET, 0b11);
    for pin in 0..48 {
        mimop_rp2350::sysctrl::write(
            &mut sys.periph,
            0x4003_8004 + 4 * pin,
            0x56,
            mimop_rp_common::write_kind::WriteKind::Normal,
            0,
        );
    }
    for &pin in sio_pins {
        sys.periph
            .io_bank0
            .write(IO_BANK0_BASE + 4 + pin * 8, FUNCSEL_SIO);
    }
    let state = arm_mut(&mut sys);
    state.reg.set_pc(CODE_BASE);
    state.reg.set_sp_main(0x2008_0000);
    sys
}

#[test]
fn hilo_mcrr_updates_both_banks_within_one_step() {
    let mut sys = boot_stream(
        &[
            0xEC42, 0x1024, // mcrr p0, #2, r1, r2, c4   gpioc_hilo_oe_set
            0xEC42, 0x1020, // mcrr p0, #2, r1, r2, c0   gpioc_hilo_out_set
            0xE7FE, // b .
        ],
        &[0, 32],
    );
    arm_mut(&mut sys).reg.r[1] = 1; // GPIO0
    arm_mut(&mut sys).reg.r[2] = 1; // GPIO32
    assert!(sys.step_one());
    assert_eq!((sys.resolved_gpio.oe(), sys.resolved_gpio_hi.oe()), (1, 1));
    assert_eq!(
        (sys.resolved_gpio.out(), sys.resolved_gpio_hi.out()),
        (0, 0)
    );
    assert!(sys.step_one());
    // Both halves are visible after the single MCRR step — no tick where
    // only GPIO0 or only GPIO32 went high.
    assert_eq!(
        (sys.resolved_gpio.out(), sys.resolved_gpio_hi.out()),
        (1, 1)
    );
    assert!(sys.resolved_gpio.is_output_high(0));
}

/// With the `profile` feature the resolve counter shows one GPIO resolve
/// per GPIOC write instruction, including the two-register MCRR.
#[cfg(feature = "profile")]
#[test]
fn hilo_mcrr_costs_one_gpio_resolve() {
    let mut sys = boot_stream(
        &[
            0xEC42, 0x1024, // mcrr p0, #2, r1, r2, c4
            0xEC42, 0x1020, // mcrr p0, #2, r1, r2, c0
            0xE7FE, // b .
        ],
        &[0, 32],
    );
    arm_mut(&mut sys).reg.r[1] = 1;
    arm_mut(&mut sys).reg.r[2] = 1;
    let before = sys.profile.gpio_resolves;
    assert!(sys.step_one());
    assert_eq!(sys.profile.gpio_resolves, before + 1);
    assert!(sys.step_one());
    assert_eq!(sys.profile.gpio_resolves, before + 2);
    assert!(sys.step_one()); // b . — no GPIO write, no resolve
    assert_eq!(sys.profile.gpio_resolves, before + 2);
}

#[test]
fn in_reads_sample_the_pad_input() {
    let mut sys = boot_stream(
        &[
            0xbf00, 0xbf00, // Let the two input synchronizer stages settle.
            0xEE10, 0x3018, // mrc  p0, #0, r3, c0, c8      gpioc_lo_in_get
            0xEC55, 0x4008, // mrrc p0, #0, r4, r5, c8      gpioc_hilo_in_get
            0xEE10, 0x6010, // mrc  p0, #0, r6, c0, c0      gpioc_lo_out_get
            0xE7FE, // b .
        ],
        &[],
    );
    sys.periph.sio.gpio.set_out(0x1111_1111);
    sys.set_external_gpio_input(0xc3c3_a5a5_5a5a);
    for _ in 0..5 {
        assert!(sys.step_one(), "halted: {:?}", sys.halt_reason());
    }
    let r = arm(&sys).reg.r;
    assert_eq!(r[3], 0xA5A5_5A5A);
    assert_eq!((r[4], r[5]), (0xA5A5_5A5A, 0x0000_C3C3 | QSPI_IDLE));
    assert_eq!(r[6], 0x1111_1111, "OUT read returns the latch");
}

#[test]
fn single_bit_writes_drive_the_led_pin() {
    let mut sys = boot_stream(
        &[
            0xEEC0, 0x1014, // mcr p0, #6, r1, c0, c4   gpioc_bit_oe_set(r1)
            0xEEC0, 0x1010, // mcr p0, #6, r1, c0, c0   gpioc_bit_out_set(r1)
            0xE7FE, // b .
        ],
        &[25],
    );
    arm_mut(&mut sys).reg.r[1] = 25;
    for _ in 0..2 {
        assert!(sys.step_one(), "halted: {:?}", sys.halt_reason());
    }
    assert_eq!(sys.periph.sio.gpio.out(), 1 << 25);
    assert!(sys.resolved_gpio.pin_oe(25));
    assert!(sys.resolved_gpio.is_output_high(25));
}

#[test]
fn reserved_gpioc_opcode_faults_as_undefined() {
    // mcr p0, #4, r1, c0, c0 — opc1 4 exists only as MCRR (bit put).
    let mut sys = boot_stream(&[0xEE80, 0x1010, 0xE7FE], &[]);
    arm_mut(&mut sys).reg.r[1] = 0xFFFF_FFFF;
    // UNDEFINSTR UsageFault → (UsageFault disabled) HardFault. With no
    // vector table installed (VTOR = 0, boot ROM reads as zeros) the
    // HardFault handler address is 0 with bit 0 clear, so its first
    // instruction raises INVSTATE inside HardFault → lockup.
    assert!(sys.step_one(), "the UNDEFINSTR fault itself is delivered");
    assert_eq!(sys.scs0.vectactive(), 3);
    assert!(!sys.step_one(), "INVSTATE in HardFault locks up");
    let lockup = sys.lockup().expect("structured lockup reason");
    assert_eq!(lockup.active_exception, 3);
    assert_eq!(lockup.cause, mimop_rp2350::sysexc::FaultCause::InvState);
    let cfsr = sys.scs0.cfsr();
    assert_eq!(
        cfsr,
        mimop_rp2350::scs::cfsr::UNDEFINSTR | mimop_rp2350::scs::cfsr::INVSTATE
    );
    let reason = sys.halt_reason().unwrap_or("");
    assert!(reason.contains("lockup"), "got: {reason}");
    assert_eq!(sys.periph.sio.gpio.out(), 0, "no SIO side effect");
    // The stacked PC of the original fault is the MCR itself.
    let sp = arm(&sys).reg.sp_main();
    assert_eq!(sys.bus.sram().read32(sp + 24), Some(CODE_BASE));
}
