//! Loss of clk_sys and RESUS (RP2040 datasheet §2.15.5).
use mimop::{debug::DebugTarget, state::SaveState, time::Tick};
use mimop_rp2040::system::Rp2040System as System;

const CLOCKS: u32 = 0x4000_8000;
const XOSC: u32 = 0x4002_4000;
const PLL: u32 = 0x4002_8000;
const ROSC: u32 = 0x4006_0000;
const RESUS: u32 = CLOCKS + 0x78;
/// 255 cycles of the 6.5 MHz ring oscillator.
const TIMEOUT: u64 = 4_904;

fn poke(s: &mut System, address: u32, value: u32) {
    assert_eq!(s.write_memory(address, &value.to_le_bytes()), 4);
    s.refresh_system_deadline();
}

fn peek(s: &mut System, address: u32) -> u32 {
    let mut word = [0; 4];
    assert_eq!(s.read_memory(address, &mut word), 4);
    u32::from_le_bytes(word)
}

/// clk_sys runs from the PLL. The core writes `value` to `address`, then counts in r7.
fn breaking(address: u32, value: u32) -> System {
    let mut s = System::new();
    let code: [u16; 3] = [0x6008, 0x3701, 0xe7fd];
    let bytes: Vec<u8> = code.iter().flat_map(|h| h.to_le_bytes()).collect();
    s.bus.sram_mut().load(0x2000_0000, &bytes);
    s.set_boot_params(0x2000_0000, 0x2000_2000, 0x2000_0100);
    s.core0.cpu.pc = 0x2000_0000;
    poke(&mut s, 0x4000_c000 + 0x3000, 1 << 12);
    poke(&mut s, XOSC + 12, 1);
    poke(&mut s, XOSC, 0xfab << 12);
    s.run_until_time(Tick(3_000));
    for (offset, value) in [(0, 1), (8, 125), (12, 6 << 16 | 2 << 12), (4, 0)] {
        poke(&mut s, PLL + offset, value);
    }
    poke(&mut s, CLOCKS + 0x3c, 1);
    s.core0.cpu.pc = 0x2000_0000;
    s.core0.cpu.r[0] = value;
    s.core0.cpu.r[1] = address;
    s.core0.cpu.r[7] = 0;
    s
}

const BREAKS: [(u32, u32); 4] = [
    (PLL + 4, 1),
    (0x4000_c000 + 0x2000, 1 << 12),
    (XOSC, 0xd1e << 12),
    // The auxiliary input is a GPIO pin without a signal.
    (CLOCKS + 0x3c, 1 | 4 << 5),
];

#[test]
fn a_lost_source_stops_the_chip_until_reset() {
    for (address, value) in BREAKS {
        let mut s = breaking(address, value);
        assert_eq!(s.halt_reason(), None);
        s.run_until_time(Tick(10_000));
        let count = s.core0.cpu.r[7];
        assert!(count < 3, "{address:#x}");
        assert!(s.halt_reason().unwrap().starts_with("clk_sys"));
        s.run_until_time(Tick(1_000_000));
        assert_eq!(s.time(), Tick(1_000_000));
        assert_eq!(s.core0.cpu.r[7], count);
        s.run_pin_reset();
        assert_eq!(s.halt_reason(), None, "{address:#x}");
        assert_eq!(peek(&mut s, CLOCKS + 0x44), 1);
    }
}

#[test]
fn resus_moves_clk_sys_to_clk_ref_after_the_timeout() {
    for (address, value) in BREAKS {
        let mut s = breaking(address, value);
        poke(&mut s, CLOCKS + 0xbc, 1);
        poke(&mut s, RESUS, 0x1ff);
        let start = s.time().0;
        let mut slow = s.fork().unwrap();
        s.run_until_time(Tick(start + TIMEOUT - 1));
        let count = s.core0.cpu.r[7];
        assert!(count < 3, "{address:#x}");
        let mut restored = s.fork().unwrap();
        s.run_until_time(Tick(start + TIMEOUT + 50));
        restored.run_until_time(Tick(start + TIMEOUT + 50));
        while slow.time().0 < start + TIMEOUT + 50 {
            slow.step_one();
        }
        let bytes = s.save_state().unwrap();
        assert!(bytes == restored.save_state().unwrap());
        assert!(bytes == slow.save_state().unwrap());
        assert!(s.core0.cpu.r[7] > count);
        assert_eq!(s.halt_reason(), None);
        for offset in [0x7c, 0xb8, 0xc4, 0x44] {
            assert_eq!(peek(&mut s, CLOCKS + offset), 1);
        }
        assert_ne!(peek(&mut s, 0xe000_e200) & 1 << 17, 0);
    }
}

// "There is no way for resus to revive the chip if clk_ref is also stopped."
#[test]
fn resus_needs_clk_ref() {
    for source in [2, 0] {
        let (address, value) = if source == 2 {
            (XOSC, 0xd1e << 12)
        } else {
            (PLL + 4, 1)
        };
        let mut s = breaking(address, value);
        if source == 2 {
            poke(&mut s, CLOCKS + 0x30, source);
        } else {
            poke(&mut s, ROSC, 0xd1e << 12);
        }
        poke(&mut s, RESUS, 0x1ff);
        s.run_until_time(Tick(100_000));
        assert!(s.halt_reason().is_some(), "{source}");
    }
}

// Clearing RESUS returns clk_sys to its source, which is still stopped.
#[test]
fn clear_trips_again_until_the_source_runs() {
    for repaired in [false, true] {
        let mut s = breaking(PLL + 4, 1);
        poke(&mut s, RESUS, 0x1ff);
        let start = s.time().0 + TIMEOUT + 50;
        s.run_until_time(Tick(start));
        if repaired {
            poke(&mut s, PLL + 4, 0);
        }
        s.core0.cpu.pc = 0x2000_0000;
        s.core0.cpu.r[0] = 0x1_01ff;
        s.core0.cpu.r[1] = RESUS;
        s.core0.cpu.r[7] = 0;
        s.run_until_time(Tick(start + TIMEOUT - 50));
        assert_eq!(s.core0.cpu.r[7] > 100, repaired);
        s.run_until_time(Tick(start + TIMEOUT + 100));
        assert_eq!(peek(&mut s, CLOCKS + 0x7c), u32::from(!repaired));
    }
}

// §2.16.3: the crystal drives nothing before the startup delay ends.
#[test]
fn the_chip_waits_for_the_crystal() {
    let mut s = breaking(CLOCKS + 0x30, 2);
    poke(&mut s, CLOCKS + 0x3c, 0);
    poke(&mut s, XOSC, 0xd1e << 12);
    poke(&mut s, XOSC, 0xfab << 12);
    let start = s.time().0;
    // STARTUP.DELAY is one, which stands for 256 cycles of 12 MHz.
    s.run_until_time(Tick(start + 2_600));
    assert!(s.core0.cpu.r[7] < 3);
    s.run_until_time(Tick(start + 4_000));
    assert!(s.core0.cpu.r[7] > 10);
}

#[test]
fn an_external_clock_restarts_the_chip() {
    let mut s = breaking(CLOCKS + 0x3c, 1 | 4 << 5);
    s.run_until_time(Tick(10_000));
    let count = s.core0.cpu.r[7];
    s.set_gpin_hz(0, 48_000_000);
    s.run_until_time(Tick(10_100));
    assert!(s.core0.cpu.r[7] > count);
    s.set_gpin_hz(0, 0);
    let count = s.core0.cpu.r[7];
    s.run_until_time(Tick(20_000));
    assert_eq!(s.core0.cpu.r[7], count);
}

// "A resus can be triggered by clk_sys running more slowly than expected."
#[test]
fn a_slow_clk_sys_trips_resus() {
    // 125 MHz / 2^23 is below one edge in 42.5 microseconds.
    let mut s = breaking(CLOCKS + 0x40, 0x80_0000 << 8);
    poke(&mut s, RESUS, 0x1ff);
    let start = s.time().0;
    let mut slow = s.fork().unwrap();
    s.run_until_time(Tick(start + TIMEOUT + 50));
    while slow.time().0 < start + TIMEOUT + 50 {
        slow.step_one();
    }
    assert!(s.save_state().unwrap() == slow.save_state().unwrap());
    assert_eq!(peek(&mut s, CLOCKS + 0x7c), 1);
}

// §2.15.6.2: the frequency counter sees no edges from a stopped oscillator.
#[test]
fn a_restored_chip_knows_that_the_ring_oscillator_is_off() {
    for (rosc, khz) in [(0xfab, 6_500), (0xd1e, 0)] {
        // The core selects the oscillator as the input of the counter.
        let mut s = breaking(CLOCKS + 0x94, 3);
        poke(&mut s, CLOCKS + 0x30, 2);
        poke(&mut s, CLOCKS + 0x80, 12_000);
        poke(&mut s, ROSC, rosc << 12);
        let mut restored = System::new();
        restored.restore_state(&s.save_state().unwrap()).unwrap();
        for mut s in [restored, s] {
            s.run_until_time(Tick(s.time().0 + 1_000_000));
            assert_eq!(peek(&mut s, CLOCKS + 0x9c) >> 5, khz);
        }
    }
}
