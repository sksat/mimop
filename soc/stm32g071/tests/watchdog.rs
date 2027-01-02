use mimop::{bus::BusAccessor, state::SaveState, time::Tick};
use mimop_stm32g071::system::Stm32g071System as System;
const KR: u32 = 0x4000_3000;
const RESET_FLAGS: u32 = 0x4002_1060;
const IWDGRSTF: u32 = 1 << 29;
fn system() -> System {
    boot(System::new(None))
}
include!("../../tests/stm32_watchdog.rs");

const APB_ENR: u32 = 0x4002_103c;
const WWDGEN: u32 = 1 << 11;
const WWDG: u32 = 0x4000_2c00;
const WWDGRSTF: u32 = 1 << 30;
const RCC_GCR: Option<u32> = None;
const DBG_FREEZE: u32 = 0x4001_5808;
const DBG_WWDG: u32 = 1 << 11;

const TIM2_IRQ: u32 = 15;
const STANDBY: u32 = 0x203;
const STATUS: u32 = 16;
const SBF: u32 = 256;
include!("../../tests/stm32_deep_watchdog.rs");

// RM0444 §3.7.8 FLASH_OPTR.IWDG_STOP and IWDG_STDBY are independent.
#[test]
fn watchdog_options_survive_reset_and_sleep_snapshot() {
    for mode in [0, 1, 3] {
        let mut s = system();
        s.bus_mut().set_watchdog_options(mode == 3, mode != 3);
        s.reset().unwrap();
        s.bus_mut().load_flash(64, &0xbf30u16.to_le_bytes());
        for (addr, value) in [
            (APB_ENR, 1 << 28),
            (0x4000_7000, mode),
            (0xe000_ed10, 4),
            (KR, 0xcccc),
            (KR, 0x5555),
            (KR + 8, 3),
            (KR, 0xaaaa),
        ] {
            s.cpu_write32(addr, value).unwrap();
        }
        s.run_until(Tick(137));
        assert!(s.is_sleeping());
        let mut replay = s.fork().unwrap();
        replay.run_until(Tick(40000));
        assert!(replay.is_sleeping());
        assert_eq!(replay.last_watchdog_reset(), None);
    }
}
// RM0444 §§26.4.10, 26.7.1–8. The counter inherits the selected kernel rate.
#[test]
fn lptim_sync_and_wrap() {
    let mut reset = system();
    reset.cpu_write32(APB_ENR, 1 << 31).unwrap();
    assert_eq!(reset.cpu_read32(0x4000_7c18), Ok(1));
    let mut s = system();
    let base = 0x4000_7c00;
    for (addr, value) in [
        (APB_ENR, 1 << 31),
        (base + 8, 2),
        (base + 16, 1),
        (base + 24, 15),
        (base + 20, 6),
    ] {
        s.cpu_write32(addr, value).unwrap();
    }
    assert_eq!(s.cpu_read32(base).unwrap() & 0x18, 0);
    s.run_until(Tick(8));
    assert_eq!(s.cpu_read32(base).unwrap() & 0x18, 0x18);
    s.cpu_write32(base + 16, 5).unwrap();
    s.run_until(Tick(13));
    let mut copy = s.fork().unwrap();
    s.run_until(Tick(45));
    while copy.current_tick() < Tick(45) {
        assert!(copy.step_one());
    }
    for m in [&mut s, &mut copy] {
        // The counter starts three clocks after CNTSTRT.
        assert_eq!(m.cpu_read32(base + 28), Ok(2));
        assert_eq!(m.cpu_read32(base).unwrap() & 3, 3);
        assert_ne!(m.cpu_read32(0xe000_e200).unwrap() & (1 << 17), 0);
    }
}

// RM0444 §§26.4, 26.7. LSI stays available in Stop and IRQ17 is shared with TIM6.
#[test]
fn lptim_lsi_wakes_stop() {
    let mut s = system();
    s.bus_mut().load_flash(64, &[0x30, 0xbf, 0xfe, 0xe7]);
    let t = 0x4000_7c00;
    for (a, v) in [
        (APB_ENR, 1 << 31),
        (RESET_FLAGS, 1),
        (0x4002_1054, 1 << 18),
        (t + 8, 2),
        (t + 16, 1),
        (t + 24, 10),
        (t + 16, 5),
        (0xe000_e100, 1 << 17),
        (0xe000_ed10, 4),
    ] {
        s.cpu_write32(a, v).unwrap();
    }
    s.run_until(Tick(1000));
    assert!(s.is_sleeping(), "{:?}", s.halt_reason());
    s.run_until(Tick(9000));
    assert!(!s.is_sleeping());
    assert_ne!(s.cpu_read32(t).unwrap() & 2, 0);
}

// RM0444 §26.7.5. Switching from single to continuous preserves the count.
#[test]
fn lptim_start_and_counter_reset() {
    let mut s = system();
    let base = 0x4000_7c00;
    for (addr, value) in [
        (APB_ENR, 1 << 31),
        (base + 16, 1),
        (base + 24, 300),
        (base + 16, 3),
    ] {
        s.cpu_write32(addr, value).unwrap();
    }
    s.run_until(Tick(12));
    s.cpu_write32(base + 16, 21).unwrap();
    s.run_until(Tick(20));
    // ENABLE takes two clocks and SNGSTRT three.
    assert_eq!(s.cpu_read32(base + 28), Ok(15));
    assert_eq!(s.cpu_read32(base + 28), Ok(0));
    s.cpu_write32(base + 16, 9).unwrap();
    let mut copy = s.fork().unwrap();
    s.run_until(Tick(30));
    while copy.current_tick() < Tick(30) {
        assert!(copy.step_one());
    }
    for m in [&mut s, &mut copy] {
        assert_eq!(m.cpu_read32(base + 28), Ok(7));
        assert_eq!(m.cpu_read32(base + 16), Ok(1));
    }
}

// RM0444 §26.3. LPTIM2 has no encoder mode.
#[test]
fn lptim_encoder_bits_depend_on_the_instance() {
    let mut s = system();
    s.cpu_write32(APB_ENR, 1 << 31 | 1 << 30).unwrap();
    for (base, encoder) in [(0x4000_7c00, true), (0x4000_9400, false)] {
        for (offset, bits) in [(8, 0x60), (12, 1 << 24), (36, 0x10)] {
            s.cpu_write32(base + offset, bits).unwrap();
            let expected = if encoder { bits } else { 0 };
            assert_eq!(
                s.cpu_read32(base + offset),
                Ok(expected),
                "{base:#x}+{offset}"
            );
        }
    }
}

// RM0444 §26.4.12. Input 1 clocks the counter without an internal oscillator.
#[test]
fn lptim_counts_pulses_in_stop() {
    use mimop_stm32g071::gpio::PortId;
    let mut s = system();
    s.bus_mut().load_flash(64, &[0x30, 0xbf, 0xfe, 0xe7]);
    let t = 0x4000_7c00;
    for (a, v) in [
        (APB_ENR, 1 << 31),
        (0x4002_1034, 2),
        (0x5000_0400, !0 ^ 1 << 10),
        (0x5000_0420, 5 << 20),
        (t + 8, 2),
        (t + 12, 1),
        (t + 16, 1),
        (t + 24, 10),
        (t + 16, 5),
        (0xe000_e100, 1 << 17),
        (0xe000_ed10, 4),
    ] {
        s.cpu_write32(a, v).unwrap();
    }
    s.run_until(Tick(1000));
    assert!(s.is_sleeping(), "{:?}", s.halt_reason());
    let mut pulses = 0;
    while s.is_sleeping() {
        pulses += 1;
        assert!(pulses < 30);
        for high in [true, false] {
            s.bus_mut().set_external(PortId::B, 5, Some(high));
            s.run_until(Tick(s.current_tick().0 + 500));
        }
    }
    // ENABLE and the start consume five edges. ARRM follows the match on 10.
    assert!((15..=17).contains(&pulses), "{pulses}");
    assert_ne!(s.cpu_read32(t).unwrap() & 2, 0);
}
