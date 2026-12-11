//! Core 1 launch through the pinned pico-sdk 2.3.1 `multicore_launch_core1_raw`
//! on the full emulator. The firmware links the SDK source and headers directly.
//!
//! The SDK pops a reply after every word of `0, 0, 1, VTOR, SP, ENTRY` and
//! advances only when the reply equals the word, ENTRY included, so core 0
//! returns from the launch only if the emulated boot ROM echoes all six
//! (`essiun_rp2350::multicore`). The firmware first pushes a stale word to
//! exercise the ROM's restart reply (0) and the SDK's drain-before-0.

use essiun_rp_common::errata::{Package, Rp2350Stepping, Stepping};
use essiun_rp2350::bootrom::{BootMode, BootRom};
use essiun_rp2350::errata::{ChipVariant, ErrataConfig};
use essiun_rp2350::system::{CpuCore, Rp2350System};

const MARK: u32 = 0x2001_0000;
const RESULT: u32 = 0x2003_FF00;
const CORE1_STACK_TOP: u32 = 0x2003_0000;

fn mem(sys: &mut Rp2350System, addr: u32) -> u32 {
    sys.bus.sram_mut().read32(addr).unwrap()
}

#[test]
fn pico_sdk_multicore_launch_core1_raw_launches_core1_and_returns() {
    let Some(elf) = essiun_testkit::firmware::build_pico_sdk_mc_launch(
        env!("CARGO_MANIFEST_DIR"),
        essiun_testkit::firmware::PicoSdkPlatform::Rp2350,
    ) else {
        return;
    };
    let mut sys = Rp2350System::new();
    sys.load_elf(&elf).expect("ELF load");

    let mut steps = 0;
    while mem(&mut sys, RESULT) != 0x600D {
        assert!(sys.step_one(), "halted: {:?}", sys.halt_reason());
        steps += 1;
        assert!(
            steps < 100_000,
            "core0 did not return from multicore_launch_core1_raw \
             (core1 running={}, MARK={:x?})",
            sys.core1_is_running(),
            (0..5)
                .map(|i| mem(&mut sys, MARK + 4 * i))
                .collect::<Vec<_>>()
        );
    }

    assert!(sys.core1_is_running());
    assert_eq!(mem(&mut sys, MARK), 0xC0C0, "core0 continued after launch");
    assert_eq!(mem(&mut sys, MARK + 4), 0xC1C1, "core1 ran its entry");
    assert_eq!(mem(&mut sys, MARK + 8), 0xC0C1, "core1 saw core0's marker");
    assert_eq!(
        mem(&mut sys, MARK + 12),
        0x2,
        "core0 FIFO_ST after launch: RDY only (every ROM reply consumed, no ROE/WOF)"
    );
    let sp1 = mem(&mut sys, MARK + 16);
    assert!(
        (CORE1_STACK_TOP - 64..=CORE1_STACK_TOP).contains(&sp1),
        "core1 runs on the SDK-supplied stack: sp={sp1:#x}"
    );
    assert_eq!(
        sys.scs1.vtor(),
        0x2000_0000,
        "core1 VTOR from the handshake"
    );
    let CpuCore::Arm(s1) = &sys.core1 else {
        unreachable!()
    };
    let spin = s1.reg.pc();
    // Both cores keep running (core1 in its final `for (;;)`).
    for _ in 0..32 {
        assert!(sys.step_one(), "halted: {:?}", sys.halt_reason());
    }
    let CpuCore::Arm(s1) = &sys.core1 else {
        unreachable!()
    };
    assert_eq!(s1.reg.pc(), spin, "core1 parked in its idle loop");
}

#[test]
fn pico_sdk_multicore_launch_uses_real_rom_core1_handshake() {
    let Some(path) = essiun_testkit::bootrom::supplied_rp2350_rom() else {
        return;
    };
    let Some(mc_elf) = essiun_testkit::firmware::build_pico_sdk_mc_launch(
        env!("CARGO_MANIFEST_DIR"),
        essiun_testkit::firmware::PicoSdkPlatform::Rp2350,
    ) else {
        return;
    };
    let Some(fw) = essiun_testkit::firmware::build_pico_sdk_rp2350(env!("CARGO_MANIFEST_DIR"))
    else {
        return;
    };
    let rom = BootRom::new(std::fs::read(path).unwrap()).unwrap();
    let stepping = match rom.version() {
        2 => Rp2350Stepping::A2,
        3 => Rp2350Stepping::A3,
        4 => Rp2350Stepping::A4,
        _ => panic!("unsupported ROM version"),
    };
    let variant = ChipVariant::new(Stepping::Rp2350(stepping), Package::Qfn60).unwrap();
    let mut sys = Rp2350System::with_errata(ErrataConfig::new(variant)).unwrap();
    sys.set_boot_mode(BootMode::RomFlash(rom)).unwrap();
    let mc = essiun_rp_common::elf::load_elf(&mut sys.bus, &mc_elf).unwrap();
    let sdk_target =
        essiun_rp2350::image_def::boot_target_in_elf(&fw.hello_serial, 4 * 1024 * 1024).unwrap();
    sys.load_elf(&fw.hello_serial).unwrap();
    // The existing SDK multicore fixture is linked into SRAM and has no
    // IMAGE_DEF. A stock SDK block supplies the ROM metadata while its entry
    // points at the fixture, preserving the exact linked multicore.c oracle.
    let mut patched = false;
    for offset in (0..4096).step_by(4) {
        let addr = 0x1000_0000 + offset;
        if sys.bus.xip().read32(addr) == Some(sdk_target.pc | 1) {
            sys.load_flash_bytes(addr, &(mc.entry_point | 1).to_le_bytes())
                .unwrap();
            patched = true;
            break;
        }
    }
    assert!(patched, "SDK IMAGE_DEF entry point was not found");
    let mut steps = 0;
    let mut saw_rom_core1_wait = false;
    while mem(&mut sys, RESULT) != 0x600D {
        if let CpuCore::Arm(core0) = &sys.core0
            && core0.reg.pc() == mc.entry_point
        {
            let CpuCore::Arm(core1) = &sys.core1 else {
                unreachable!()
            };
            saw_rom_core1_wait = core1.reg.pc() < 0x8000 && sys.is_wfe_sleeping(1);
        }
        assert!(
            sys.step_one(),
            "step {steps} pc={:?}: {:?}",
            sys.core0,
            sys.halt_reason()
        );
        steps += 1;
        assert!(
            steps < 200_000,
            "real ROM multicore launch stalled at step {steps}"
        );
    }
    assert!(
        saw_rom_core1_wait,
        "core1 did not wait in the real ROM before the SDK launch"
    );
    assert_eq!(mem(&mut sys, MARK), 0xC0C0);
    assert_eq!(mem(&mut sys, MARK + 4), 0xC1C1);
    assert_eq!(mem(&mut sys, MARK + 8), 0xC0C1);
    assert_eq!(mem(&mut sys, MARK + 12), 0x2);
}
