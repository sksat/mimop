//! Firmware that provokes the errata of the RP2350 and firmware that works around them
//! (datasheet, appendix D). The sources are `firmware/errata_*.s`. Each reports words, which are
//! compared on every revision, with and without the erratum.

use mimop::{
    time::Tick,
    usb::{Status, UsbHost},
};
use mimop_rp2350::{
    bootrom::{BootMode, BootRom},
    errata::{ErrataConfig, REGISTRY},
    system::Rp2350System,
};
use mimop_testkit::errata::{Coverage, Coverage::Tested, assert_coverage, variants};
use mimop_testkit::{firmware::build_m33_asm_with, hazard3};
use object::{Object, ObjectSymbol};
use std::collections::HashMap;

const COVERAGE: &[(&str, Coverage)] = &[
    ("RP2350-E1", Tested),
    ("RP2350-E2", Tested),
    ("RP2350-E3", Tested),
    ("RP2350-E5", Tested),
    ("RP2350-E6", Tested),
    ("RP2350-E7", Tested),
    ("RP2350-E8", Tested),
    ("RP2350-E9", Tested),
    ("RP2350-E11", Tested),
    ("RP2350-E12", Tested),
    ("RP2350-E13", Tested),
    ("RP2350-E17", Tested),
    ("RP2350-E19", Tested),
    ("RP2350-E22", Tested),
    ("RP2350-E28", Tested),
    ("RP2350-E29", Tested),
    ("RP2350-E31", Tested),
];

#[test]
fn every_reproduced_erratum_has_an_entry() {
    assert_coverage(&REGISTRY, COVERAGE);
}

const RAM: u32 = 0x2000_0000;
const FLASH: u32 = 0x1000_0000;
/// Number of reported words, set at the end, and the words (`errata.inc`, `errata_riscv.inc`).
const COUNT: u32 = 0x2001_0000;

fn arm(name: &str, workaround: bool) -> Option<Vec<u8>> {
    let workaround = format!("WORKAROUND={}", u8::from(workaround));
    let (manifest, name) = (env!("CARGO_MANIFEST_DIR"), format!("errata_{name}"));
    build_m33_asm_with(manifest, &name, &[&workaround], "minimal.ld")
}

/// A flash image with the block loop layout of erratum `defect`.
fn image(defect: u32, workaround: bool) -> Option<Vec<u8>> {
    let workaround = format!("WORKAROUND={}", u8::from(workaround));
    let symbols = [&*workaround, &format!("DEFECT={defect}")];
    let manifest = env!("CARGO_MANIFEST_DIR");
    build_m33_asm_with(manifest, "errata_image", &symbols, "errata_flash.ld")
}

fn riscv(name: &str, workaround: bool) -> Option<Vec<u8>> {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/firmware/errata_");
    let read = |file: &str| std::fs::read_to_string(format!("{dir}{file}")).unwrap();
    let code = format!(
        ".equ WORKAROUND, {}\n{}{}",
        u8::from(workaround),
        read("riscv.inc"),
        read(&format!("{name}.s"))
    );
    hazard3::assemble(RAM, &code)
}

fn symbols(elf: &[u8]) -> HashMap<String, u32> {
    let file = object::File::parse(elf).unwrap();
    file.symbols()
        .filter_map(|s| Some((s.name().ok()?.to_string(), s.address() as u32)))
        .collect()
}

fn word(sys: &Rp2350System, address: u32) -> u32 {
    sys.bus.sram().read32(address).unwrap()
}

/// Runs the firmware. The result is the words that it reports, or why it does not get there.
fn run(
    config: &ErrataConfig,
    elf: &[u8],
    setup: impl Fn(&mut Rp2350System),
) -> Result<Vec<u32>, String> {
    let mut sys = Rp2350System::with_errata(config.clone()).unwrap();
    setup(&mut sys);
    sys.load_elf(elf).map_err(|e| e.to_string())?;
    report(&mut sys)
}

fn report(sys: &mut Rp2350System) -> Result<Vec<u32>, String> {
    while word(sys, COUNT) == 0 {
        let now = sys.current_tick.0;
        assert!(now < 2_000_000, "no report: {}", sys.debug_summary());
        sys.run_until(Tick(now + 1_000));
        if sys.is_halted() {
            return Err(sys.halt_reason().unwrap().into());
        }
    }
    let count = word(sys, COUNT);
    Ok((1..=count).map(|i| word(sys, COUNT + 4 * i)).collect())
}

/// The firmware gives `symptom` with the erratum and reports `correct` without it. With the
/// workaround it reports `correct` in spite of the erratum.
fn check<const N: usize>(
    id: &str,
    build: impl Fn(bool) -> Option<Vec<u8>>,
    setup: impl Fn(&mut Rp2350System),
    symptom: Symptom<N>,
    correct: [u32; N],
) {
    let (Some(plain), Some(workaround)) = (build(false), build(true)) else {
        return;
    };
    for (config, present) in variants(&REGISTRY, id) {
        let result = run(&config, &plain, &setup);
        match symptom {
            Reports(words) if present => assert_eq!(result, Ok(words.to_vec()), "{config:?}"),
            Stops(reason) if present => {
                let error = result.unwrap_err();
                assert!(error.contains(id) && error.contains(reason), "{error}");
            }
            _ => assert_eq!(result, Ok(correct.to_vec()), "{config:?}"),
        }
        if present {
            let result = run(&config, &workaround, &setup);
            assert_eq!(result, Ok(correct.to_vec()), "workaround: {config:?}");
        }
    }
}

/// What the emulated chip does with an erratum.
enum Symptom<const N: usize> {
    Reports([u32; N]),
    /// It does not get any further. The emulator stops with the erratum and this reason.
    Stops(&'static str),
}
use Symptom::{Reports, Stops};

#[test]
fn e1_interpolator_overflow_flag() {
    // Samples 1 and 2 are inside the texture, 3 and 4 outside.
    check(
        "RP2350-E1",
        |w| arm("e1", w),
        |_| {},
        Reports([0b11110]),
        [0b11000],
    );
}

#[test]
fn e2_spinlocks_released_by_other_registers() {
    // The locks that D.9.2 lists as usable.
    let safe: u32 = [5, 6, 7, 10, 11]
        .into_iter()
        .chain(18..32)
        .map(|i| 1 << i)
        .sum();
    check("RP2350-E2", |w| arm("e2", w), |_| {}, Reports([!safe]), [0]);
}

#[test]
fn e3_nonsecure_access_to_pads() {
    const RESET: u32 = 0x116;
    const CONFIGURED: u32 = 0x42;
    check(
        "RP2350-E3",
        |w| riscv("e3", w),
        |_| {},
        Reports([CONFIGURED, RESET]),
        [RESET, CONFIGURED],
    );
}

#[test]
fn e5_dma_chain_after_abort() {
    check(
        "RP2350-E5",
        |w| arm("e5", w),
        |_| {},
        Reports([0x600D, 1]),
        [0, 0],
    );
}

#[test]
fn e6_pmp_permission_order() {
    const ILLEGAL_STORE: u32 = 1 << 7;
    const NO_FETCH_OR_LOAD: u32 = 1 << 1 | 1 << 5;
    check(
        "RP2350-E6",
        |w| riscv("e6", w),
        |_| {},
        Reports([0, 0, ILLEGAL_STORE | NO_FETCH_OR_LOAD]),
        [1234, 42, ILLEGAL_STORE],
    );
}

#[test]
fn e7_interrupts_in_user_mode() {
    check("RP2350-E7", |w| riscv("e7", w), |_| {}, Reports([0]), [1]);
}

#[test]
fn e8_dma_chain_of_empty_transfer() {
    check(
        "RP2350-E8",
        |w| arm("e8", w),
        |_| {},
        Reports([0x600D, 0]),
        [0x600D, 0x600D],
    );
}

#[test]
fn e9_pull_down_after_high() {
    check(
        "RP2350-E9",
        |w| arm("e9", w),
        |_| {},
        Reports([1, 1]),
        [1, 0],
    );
}

#[test]
fn e11_cache_clean_by_set_and_way() {
    const IN_FLASH: u32 = 0xF1A5_F1A5;
    const IN_PSRAM: u32 = 0x1122_3344;
    let psram = "aps6404".parse().unwrap();
    check(
        "RP2350-E11",
        |w| arm("e11", w),
        |sys| {
            sys.periph.attach_bus_component(&psram).unwrap();
            sys.bus.xip_mut().load(FLASH, &IN_FLASH.to_le_bytes());
        },
        Reports([IN_PSRAM, IN_PSRAM, IN_PSRAM]),
        [IN_FLASH, IN_PSRAM, IN_PSRAM],
    );
}

/// The clock phase that loses the status is not simulated, so the test picks the moment.
#[test]
fn e12_lost_usb_host_status() {
    const READY: u32 = 0x2000_8000;
    const DESCRIPTOR: u32 = 0x0112;
    let (Some(plain), Some(workaround)) = (arm("e12", false), arm("e12", true)) else {
        return;
    };
    for (config, present) in variants(&REGISTRY, "RP2350-E12") {
        let run = |elf: &[u8]| {
            let mut sys = Rp2350System::with_errata(config.clone()).unwrap();
            sys.load_elf(elf).unwrap();
            sys.usb_peer_input("cdc", &[]).unwrap();
            while word(&sys, READY) == 0 {
                // Shorter than the transaction that follows.
                sys.run_until(Tick(sys.current_tick.0 + 200));
                assert!(!sys.is_halted(), "{:?}", sys.halt_reason());
                assert!(sys.current_tick.0 < 2_000_000, "{}", sys.debug_summary());
            }
            assert_eq!(sys.lose_usb_host_status(), present);
            report(&mut sys).unwrap()
        };
        let expected = if present { 0 } else { DESCRIPTOR };
        assert_eq!(run(&plain), [expected], "{config:?}");
        assert_eq!(run(&workaround), [DESCRIPTOR], "{config:?}");
    }
}

#[test]
fn e13_image_for_the_rp2040_before_the_image() {
    let symptom = Stops("RP2040 IMAGE_DEF precedes");
    check("RP2350-E13", |w| image(13, w), |_| {}, symptom, [1]);
}

#[test]
fn e17_guarded_read_checks_both_rows() {
    let symptom = Reports([0xBAD]);
    check("RP2350-E17", |w| arm("e17", w), |_| {}, symptom, [0x1234]);
}

/// FRCE_OFF survives the restart and holds core 0 in reset, so a debugger has to clear it. That
/// completes the restart only without the erratum.
#[test]
fn e19_restart_with_stages_forced_off() {
    use mimop::debug::DebugMachine;
    const FRCE_OFF: u32 = 0x4001_8004;
    let (Some(plain), Some(workaround)) = (arm("e19", false), arm("e19", true)) else {
        return;
    };
    for (config, present) in variants(&REGISTRY, "RP2350-E19") {
        let mut sys = Rp2350System::with_errata(config.clone()).unwrap();
        sys.load_elf(&plain).unwrap();
        sys.run_until(Tick(100_000));
        assert_eq!(sys.is_halted(), present, "{config:?}");
        assert_eq!(word(&sys, COUNT), 0, "{config:?}");
        if present {
            assert_eq!(sys.halt_reason(), Some("RP2350-E19 boot ROM hang"));
            assert_eq!(run(&config, &workaround, |_| {}), Ok(vec![1]), "{config:?}");
        } else {
            sys.patch(FRCE_OFF, &[0; 4]);
            assert_eq!(report(&mut sys), Ok(vec![1]), "{config:?}");
        }
    }
}

/// Without the erratum the boot ROM rejects the image instead of hanging, so only the
/// workaround boots.
#[test]
fn e22_block_loop_that_does_not_return_to_its_start() {
    let (Some(plain), Some(workaround)) = (image(22, false), image(22, true)) else {
        return;
    };
    for (config, present) in variants(&REGISTRY, "RP2350-E22") {
        let result = Rp2350System::with_errata(config.clone())
            .unwrap()
            .load_elf(&plain);
        let hangs = result.is_err_and(|e| e.to_string().contains("RP2350-E22: boot ROM hangs"));
        assert_eq!(hangs, present, "{config:?}");
        assert_eq!(run(&config, &workaround, |_| {}), Ok(vec![1]), "{config:?}");
    }
}

/// The images with the layouts of E13 and E22 on the real ROM of an unaffected revision.
#[test]
fn e13_and_e22_on_the_boot_rom() {
    let Some(path) = mimop_testkit::bootrom::supplied_rp2350_rom() else {
        return;
    };
    let rom = BootRom::new(std::fs::read(path).unwrap()).unwrap();
    if rom.version() < 3 {
        eprintln!("skipped: the errata are in the boot ROM of A2");
        return;
    }
    let config = ErrataConfig::new(
        REGISTRY
            .variant(&format!("A{}", rom.version()), "QFN60")
            .unwrap(),
    );
    for (defect, workaround, boots) in [
        (13, false, true),
        (13, true, true),
        (22, false, false),
        (22, true, true),
    ] {
        let Some(elf) = image(defect, workaround) else {
            return;
        };
        let mut sys = Rp2350System::with_errata(config.clone()).unwrap();
        sys.set_boot_mode(BootMode::RomFlash(rom.clone())).unwrap();
        sys.load_elf(&elf).unwrap();
        sys.set_cable(true);
        // BOOTSEL mode of the ROM connects to USB.
        while word(&sys, COUNT) == 0 && sys.status() == Status::Detached {
            sys.run_until(Tick(sys.current_tick.0 + 100_000));
            assert!(!sys.is_halted(), "{:?}", sys.halt_reason());
            assert!(sys.current_tick.0 < 100_000_000, "E{defect}");
        }
        let booted = word(&sys, COUNT) == 1;
        assert_eq!(booted, boots, "E{defect} {workaround}");
    }
}

#[test]
fn e28_keys_do_not_protect_the_lock_words_of_their_page() {
    const LOCK_NS: u32 = 1 << 2;
    let symptom = Reports([LOCK_NS, u32::MAX]);
    check("RP2350-E28", |w| arm("e28", w), |_| {}, symptom, [0, 0]);
}

/// Firmware cannot set the breakpoint, because mimop has no guest Trigger Unit. The test takes the
/// place of the debugger.
#[test]
fn e29_breakpoint_on_a_csr_write() {
    use mimop::debug::DebugMachine;
    let Some(elf) = riscv("e29", false) else {
        return;
    };
    let run = |config: &ErrataConfig, symbol: &str| {
        let breakpoint = symbols(&elf)[symbol];
        let mut sys = Rp2350System::with_errata(config.clone()).unwrap();
        sys.load_elf(&elf).unwrap();
        while DebugMachine::reg(&sys, 0, 32) != Some(breakpoint) {
            assert!(sys.step_one(), "{:?}", sys.halt_reason());
        }
        let instruction = word(&sys, breakpoint);
        sys.hardware_breakpoint(0, instruction);
        report(&mut sys).unwrap()
    };
    for (config, present) in variants(&REGISTRY, "RP2350-E29") {
        let expected = if present { [0xB, 0xB] } else { [0xA, 0xB] };
        assert_eq!(run(&config, "swap"), expected, "{config:?}");
        assert_eq!(run(&config, "before_swap"), [0xA, 0xB], "{config:?}");
    }
}

#[test]
fn e31_bus_fault_of_the_last_load_of_popret() {
    const LOAD_FAULT: u32 = 5;
    let symptom = Stops("mepc is unspecified");
    let correct = [LOAD_FAULT, 1, 1234];
    check("RP2350-E31", |w| riscv("e31", w), |_| {}, symptom, correct);
}
