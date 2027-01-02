//! Loss of clk_sys and RESUS (RP2350 datasheet §8.1.5).
use super::*;
use mimop::{state::SaveState, time::Tick};

type System = Rp2350System;
const CLOCKS: u32 = 0x4001_0000;
const XOSC: u32 = 0x4004_8000;
const PLL: u32 = 0x4005_0000;
const ROSC: u32 = 0x400e_8000;
const RESUS: u32 = CLOCKS + 0x84;
/// 255 cycles of the 11 MHz ring oscillator.
const TIMEOUT: u64 = 3_477;
/// Time in which the chip runs a few loops from the ring oscillator.
const RUN: u64 = 500;

fn poke(s: &mut System, address: u32, value: u32) {
    assert_eq!(s.probe_write(address, &value.to_le_bytes()), 4);
}

fn peek(s: &mut System, address: u32) -> u32 {
    sysbus_read32(s, address)
}

fn cpu(s: &mut System) -> &mut CpuState {
    let CpuCore::Arm(core) = &mut s.core0 else {
        unreachable!()
    };
    core
}

fn count(s: &mut System) -> u32 {
    cpu(s).reg.r[7]
}

/// clk_sys runs from the PLL. The core writes `value` to `address`, then counts in r7.
fn breaking(address: u32, value: u32) -> System {
    let mut s = System::new();
    let code: [u16; 3] = [0x6008, 0x3701, 0xe7fd];
    let bytes: Vec<u8> = code.iter().flat_map(|h| h.to_le_bytes()).collect();
    s.bus.sram_mut().load(0x2000_0000, &bytes);
    poke(&mut s, 0x4002_0000 + 0x3000, 1 << 14);
    poke(&mut s, XOSC + 12, 1);
    poke(&mut s, XOSC, 0xfab << 12);
    s.current_tick = Tick(3_300);
    for (offset, value) in [(0, 1), (8, 125), (12, 5 << 16 | 2 << 12), (4, 0)] {
        poke(&mut s, PLL + offset, value);
    }
    poke(&mut s, CLOCKS + 0x3c, 1);
    store(&mut s, address, value);
    s
}

fn store(s: &mut System, address: u32, value: u32) {
    let cpu = cpu(s);
    cpu.reg.set_pc(0x2000_0000);
    cpu.reg.set_sp_main(0x2000_2000);
    cpu.reg.r[0] = value;
    cpu.reg.r[1] = address;
    cpu.reg.r[7] = 0;
}

const BREAKS: [(u32, u32); 4] = [
    (PLL + 4, 1),
    (0x4002_0000 + 0x2000, 1 << 14),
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
        let counted = count(&mut s);
        assert!(counted < 3, "{address:#x}");
        assert!(s.halt_reason().unwrap().starts_with("clk_sys"));
        s.run_until_time(Tick(1_000_000));
        assert_eq!(s.current_tick, Tick(1_000_000));
        assert_eq!(count(&mut s), counted);
        s.run_pin_reset();
        assert!(!s.is_dormant(), "{address:#x}");
        // Table 591: reset selects the ring oscillator as the auxiliary source.
        assert_eq!(peek(&mut s, CLOCKS + 0x3c), 0x41);
    }
}

#[test]
fn resus_moves_clk_sys_to_clk_ref_after_the_timeout() {
    for (address, value) in BREAKS {
        let mut s = breaking(address, value);
        poke(&mut s, CLOCKS + 0xc8, 1);
        poke(&mut s, RESUS, 0x1ff);
        let start = s.time().0;
        let mut slow = s.fork().unwrap();
        s.run_until_time(Tick(start + TIMEOUT - 50));
        let counted = count(&mut s);
        assert!(counted < 3, "{address:#x}");
        let mut restored = s.fork().unwrap();
        s.run_until_time(Tick(start + TIMEOUT + RUN));
        restored.run_until_time(Tick(start + TIMEOUT + RUN));
        while slow.time().0 < start + TIMEOUT + RUN {
            slow.step_one();
        }
        let bytes = s.save_state().unwrap();
        assert!(bytes == restored.save_state().unwrap());
        assert!(bytes == slow.save_state().unwrap());
        assert!(count(&mut s) > counted);
        assert_eq!(s.halt_reason(), None);
        for offset in [0x88, 0xc4, 0xd0, 0x44] {
            assert_eq!(peek(&mut s, CLOCKS + offset), 1);
        }
        assert_ne!(peek(&mut s, 0xe000_e200) & 1 << 30, 0);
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
        let start = s.time().0 + TIMEOUT + RUN;
        s.run_until_time(Tick(start));
        if repaired {
            poke(&mut s, PLL + 4, 0);
        }
        store(&mut s, RESUS, 0x1_01ff);
        s.run_until_time(Tick(start + TIMEOUT - 50));
        assert_eq!(count(&mut s) > 100, repaired);
        s.run_until_time(Tick(start + TIMEOUT + RUN));
        assert_eq!(peek(&mut s, CLOCKS + 0x88), u32::from(!repaired));
    }
}

// §8.2.4: the crystal drives nothing before the startup delay ends.
#[test]
fn the_chip_waits_for_the_crystal() {
    let mut s = breaking(CLOCKS + 0x30, 2);
    poke(&mut s, CLOCKS + 0x3c, 0);
    poke(&mut s, XOSC, 0xd1e << 12);
    poke(&mut s, XOSC, 0xfab << 12);
    let start = s.time().0;
    // STARTUP.DELAY is one, which stands for 256 cycles of 12 MHz.
    s.run_until_time(Tick(start + 3_150));
    assert!(count(&mut s) < 3);
    s.run_until_time(Tick(start + 4_500));
    assert!(count(&mut s) > 10);
}

// "A resus can be triggered by clk_sys running more slowly than expected."
#[test]
fn a_slow_clk_sys_trips_resus() {
    // 150 MHz / 2^15 is below one edge in 42.5 microseconds.
    let mut s = breaking(CLOCKS + 0x40, 0x8000 << 16);
    poke(&mut s, RESUS, 0x1ff);
    let start = s.time().0;
    let mut slow = s.fork().unwrap();
    s.run_until_time(Tick(start + TIMEOUT + RUN));
    while slow.time().0 < start + TIMEOUT + RUN {
        slow.step_one();
    }
    assert!(s.save_state().unwrap() == slow.save_state().unwrap());
    assert_eq!(peek(&mut s, CLOCKS + 0x88), 1);
}
