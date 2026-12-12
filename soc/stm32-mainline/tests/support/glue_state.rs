//! Included via `#[path]` by `soc/stm32f411/tests/state_format.rs` and
//! `soc/stm32f103/tests/state_format.rs`. `cargo test -p essiun-stm32-mainline`
//! does not build this module. Each includer must provide `System` and `SleepKind` in `super`.

use super::System;
use essiun_core::time::Tick;

pub fn enter_hardfault(system: &mut System) {
    // IRQ6's UDF escalates to HardFault while UsageFault is disabled. Nest
    // NMI so WFI can retain pending interrupts and the exception entry event.
    let bus = system.bus_mut();
    for (vector, value) in [
        (0, 0x2000_5000u32),
        (1, 0x0800_0101),
        (2, 0x0800_0107),
        (3, 0x0800_0105),
        (16 + 6, 0x0800_0103),
    ] {
        bus.load_flash(vector * 4, &value.to_le_bytes());
    }
    for (i, word) in [0xe7feu16, 0xde00, 0xe7fe, 0xbf30].into_iter().enumerate() {
        bus.load_flash(0x100 + 2 * i, &word.to_le_bytes());
    }
    system.reset().unwrap();
    system.cpu_write32(0xe000_e100, 1 << 6).unwrap();
    system.cpu_write32(0xe000_e200, 1 << 6).unwrap();
    assert!(system.step_one());
    assert!(system.snapshot().scs.hardfault_active);
}

pub fn sleep_in_nmi(system: &mut System) {
    for (address, value) in [
        (0xe000_ed08, 0x0800_0000),
        (0xe000_ed0c, 0x05fa_0500),
        (0xe000_ed10, 1 << 4),
        (0xe000_ed14, 0x218),
        (0xe000_ed18, 0x0030_2010),
        (0xe000_ed1c, 0x4000_0000),
        (0xe000_ed20, 0x6050_0000),
        (0xe000_ed24, 0x0007_0000),
        (0xe000_ed34, 0x2000_1234),
        (0xe000_edfc, 1 << 24),
        (0xe000_1000, 1),
        (0xe000_1004, 0x1234_5678),
        (0xe000_e014, 9),
        (0xe000_e018, 0),
        (0xe000_e010, 7),
        (0xe000_e100, 1 << 7),
        (0xe000_e104, (1 << 5) | (1 << 8)),
        (0xe000_e200, 1 << 7),
        (0xe000_e204, 1 << 5),
        (0xe000_e404, 0x8070_0000),
        (0xe000_e424, 0x0000_9000),
        (0xe000_e428, 0xa0),
        (0xe000_ed04, (1 << 31) | (1 << 28)),
    ] {
        system.cpu_write32(address, value).unwrap();
    }
    system.scs_mut().nvic.set_line(0, true);
    system.run_until(Tick(16));

    // Materialize the lazy counter after a wrap, preserving COUNTFLAG.
    let val = system.cpu_read32(0xe000_e018).unwrap();
    assert_ne!(val, 0);
    assert_eq!(system.cpu_read32(0xe000_edfc), Ok(1 << 24));
    assert_eq!(system.cpu_read32(0xe000_1000), Ok(1));
    assert_eq!(system.cpu_read32(0xe000_1004), Ok(0x1234_5678 + 15));

    // Pin outstanding requests before the next execution boundary consumes them.
    system.cpu_write32(0xe000_ed04, 1 << 31).unwrap();
    system.cpu_write32(0xe000_ed0c, 0x05fa_0504).unwrap();
    let snapshot = system.snapshot();
    assert_eq!(snapshot.sleep, Some(super::SleepKind::Wfi));
    assert!(snapshot.event_register);
    let scs = snapshot.scs;
    assert_eq!(scs.vtor, 0x0800_0000);
    assert_eq!(scs.aircr_prigroup, 0x500);
    assert_eq!(scs.scr, 1 << 4);
    assert_eq!(scs.ccr, 0x218);
    assert_eq!(scs.shpr, [0x0030_2010, 0x4000_0000, 0x6050_0000]);
    assert_eq!(scs.shcsr, 0x0007_0000);
    assert_eq!(scs.cfsr, 1 << 16);
    assert_eq!(scs.hfsr, 1 << 30);
    assert_eq!(scs.mmfar, 0x2000_1234);
    assert_eq!(scs.bfar, scs.mmfar);
    assert_eq!(scs.icsr & 0x1ff, 2);
    assert!(scs.nmi_active && scs.hardfault_active && scs.reset_request);
    assert_eq!(scs.system_pending, [true; 3]);
    assert_eq!(scs.systick_rvr, 9);
    assert_eq!(scs.systick_cvr, val);
    assert_eq!(scs.systick_csr, 0x10007);
    assert_eq!(&scs.nvic_enabled[..2], &[0xc0, 0x120]);
    assert_eq!(&scs.nvic_pending[..2], &[0x81, 0x20]);
    assert_eq!(scs.nvic_active[0], 1 << 6);
    assert_eq!(scs.nvic_line[0], 1);
    assert_eq!(&scs.nvic_priority[6..8], &[0x70, 0x80]);
    assert_eq!(scs.nvic_priority[37], 0x90);
    assert_eq!(scs.nvic_priority[40], 0xa0);
}
