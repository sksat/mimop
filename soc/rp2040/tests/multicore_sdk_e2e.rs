//! Core 1 launch through the pinned pico-sdk 2.3.1 `multicore_launch_core1_raw`
//! on the full emulator. The firmware links the SDK source and headers directly.
//!
//! The SDK pops a reply after every word of `0, 0, 1, VTOR, SP, ENTRY` and
//! advances only when the reply equals the word, ENTRY included, so core 0
//! returns from the launch only if the emulated boot ROM echoes all six
//! (`essiun_rp2040::multicore`). The firmware first pushes a stale word to
//! exercise the ROM's restart reply (0) and the SDK's drain-before-0.

use essiun_rp2040::system::Rp2040System;

const MARK: u32 = 0x2001_0000;
const RESULT: u32 = 0x2003_FF00;
const CORE1_STACK_TOP: u32 = 0x2003_0000;

fn mem(sys: &Rp2040System, addr: u32) -> u32 {
    sys.bus.sram().read32(addr).unwrap()
}

#[test]
fn pico_sdk_multicore_launch_core1_raw_launches_core1_and_returns() {
    let Some(elf) = essiun_testkit::firmware::build_pico_sdk_mc_launch(
        env!("CARGO_MANIFEST_DIR"),
        essiun_testkit::firmware::PicoSdkPlatform::Rp2040,
    ) else {
        essiun_testkit::toolchain::require_toolchain_or_skip(
            "arm-none-eabi toolchain not available",
        );
        return;
    };
    let mut sys = Rp2040System::new();
    sys.load_elf(&elf).expect("ELF load");

    let mut steps = 0;
    while mem(&sys, RESULT) != 0x600D {
        assert!(sys.step_one().is_some(), "halted: {}", sys.debug_summary());
        steps += 1;
        assert!(
            steps < 100_000,
            "core0 did not return from multicore_launch_core1_raw \
             (core1 running={}, MARK={:x?})",
            sys.core1.is_running(),
            (0..5).map(|i| mem(&sys, MARK + 4 * i)).collect::<Vec<_>>()
        );
    }

    assert!(sys.core1.is_running());
    assert_eq!(mem(&sys, MARK), 0xC0C0, "core0 continued after launch");
    assert_eq!(mem(&sys, MARK + 4), 0xC1C1, "core1 ran its entry");
    assert_eq!(mem(&sys, MARK + 8), 0xC0C1, "core1 saw core0's marker");
    assert_eq!(
        mem(&sys, MARK + 12),
        0x2,
        "core0 FIFO_ST after launch: RDY only (every ROM reply consumed, no ROE/WOF)"
    );
    let sp1 = mem(&sys, MARK + 16);
    assert!(
        (CORE1_STACK_TOP - 64..=CORE1_STACK_TOP).contains(&sp1),
        "core1 runs on the SDK-supplied stack: sp={sp1:#x}"
    );
    assert_eq!(
        sys.core1.scs.nvic.read_reg(0xE000ED08),
        Some(0x2000_0000),
        "core1 VTOR from the handshake"
    );
    let spin = sys.core1.cpu.pc;
    // Both cores keep running (core1 in its final `for (;;)`).
    for _ in 0..32 {
        assert!(sys.step_one().is_some(), "halted: {}", sys.debug_summary());
    }
    assert_eq!(sys.core1.cpu.pc, spin, "core1 parked in its idle loop");
}
