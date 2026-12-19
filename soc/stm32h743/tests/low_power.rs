mod common;
use common::*;
use essiun_core::{state::SaveState, time::Tick};
use essiun_stm32h743::{gpio::PortId, sleep::PowerState, system::Stm32h743System as System};
const SCR: u32 = 0xe000_ed10;
const X: u32 = 0x5800_0000;
const TIM: u32 = 0x4000_0000;
const CPUCR: u32 = P + 16;
const WKUPFR: u32 = P + 0x24;
const WKUPEPR: u32 = P + 0x28;

fn pin(s: &mut System, level: bool) {
    s.bus_mut().gpio_mut(PortId::A).set_external(0, Some(level));
}

fn stop(event: bool) -> System {
    let mut s = program_on(
        System::with_hse(Some(8_000_000), true),
        &[if event { 0xbf20 } else { 0xbf30 }, 0x2001, 0xe7fe],
    );
    s.bus_mut().load_flash(0x200, &[0x55, 0x22, 0xfe, 0xe7]); // movs r2,#0x55; b .
    pll(s.bus_mut());
    for (a, v) in [
        (R, 0x1051001),
        (R + 16, if event { 67 } else { 3 }),
        (R + 0xe0, 1),
        (0x58020000, 0),
        (X, 1),
        (X + if event { 132 } else { 128 }, 1),
        (0xe000e100, 64),
        (R + 0xe8, 1),
        (TIM + 44, 65535),
        (TIM, 1),
        (0xe000e014, 99),
        (0xe000e010, 7),
        (SCR, 4),
    ] {
        s.cpu_write32(a, v).unwrap();
    }
    assert_eq!(s.bus().rcc().clocks().cpu_hz, 400_000_000);
    s
}

#[test]
fn stop_freezes_counters_and_wakes_on_exti_irq() {
    let mut s = stop(false);
    assert!(s.step_one(), "{:?}", s.halt_reason());
    let counters = |s: &mut System| [TIM + 0x24, 0xe000e018].map(|a| s.cpu_read32(a).unwrap());
    let before = counters(&mut s);
    s.run_until(Tick(10000));
    assert_eq!(s.current_tick(), Tick(10000));
    assert_eq!(s.executed_instructions(), 1);
    assert_eq!(counters(&mut s), before);
    pin(&mut s, true);
    s.run_until(Tick(10010));
    assert_eq!(s.cpu().reg.r[2], 0x55);
    assert_eq!(s.cpu_read32(R + 16).unwrap() & 63, 0);
    assert_eq!(s.cpu_read32(R).unwrap() & 0x3f033000, 0);
    assert_eq!(s.bus().rcc().clocks().hclk_hz, 32_000_000);
    assert_eq!(s.cpu_read32(CPUCR), Ok(32));
    s.cpu_write32(CPUCR, 512).unwrap();
    assert_eq!(s.cpu_read32(CPUCR), Ok(0));
    let after = counters(&mut s);
    assert_eq!(after[1], before[1] - 10);
    assert!(after[0] > before[0] && after[0] <= before[0] + 10);
}

#[test]
fn stop_event_csi_batch_and_restore() {
    let mut a = stop(true);
    let mut b = stop(true);
    for _ in 0..300 {
        assert!(a.step_one());
    }
    b.run_until(Tick(300));
    assert!(b.is_sleeping());
    assert!(a.save_state().unwrap() == b.save_state().unwrap());
    let mut c = System::new(None);
    c.restore_state(&b.save_state().unwrap()).unwrap();
    for s in [&mut a, &mut b, &mut c] {
        pin(s, true);
    }
    for _ in 0..20 {
        assert!(a.step_one());
    }
    for s in [&mut b, &mut c] {
        s.run_until(Tick(320));
        assert_eq!(s.cpu().reg.r[0], 1);
        assert_eq!(s.cpu_read32(R + 16).unwrap() & 63, 9);
        assert_eq!(s.bus().rcc().clocks().cpu_hz, 4_000_000);
        assert!(a.save_state().unwrap() == s.save_state().unwrap());
    }
}

fn standby(enable: u32) -> System {
    // ldr r0,=CPUCR; ldr r1,[r0]; ldr r2,[r0,#20]; wfi; b .
    let mut s = program(&[
        0x4802,
        0x6801,
        0x6942,
        0xbf30,
        0xe7fe,
        0xbf00,
        CPUCR as u16,
        (CPUCR >> 16) as u16,
    ]);
    for (a, v) in [(SCR, 4), (CPUCR, 7), (WKUPEPR, enable)] {
        s.cpu_write32(a, v).unwrap();
    }
    s
}
#[test]
fn standby_reset_retains_flags_and_replays() {
    let mut s = standby(1);
    s.cpu_write32(0x24000000, 0x12345678).unwrap();
    s.run_until(Tick(500));
    assert_eq!(s.current_tick(), Tick(500));
    assert_eq!(s.executed_instructions(), 4);
    let mut copy = System::new(None);
    copy.restore_state(&s.save_state().unwrap()).unwrap();
    for m in [&mut s, &mut copy] {
        pin(m, true);
        m.run_until(Tick(503));
        assert_eq!(m.cpu().reg.r[1], 0x1c0);
        assert_eq!(m.cpu().reg.r[2], 1);
        assert_eq!(m.cpu_read32(0x24000000), Ok(0x12345678));
        m.cpu_write32(P + 0x20, 1).unwrap();
        assert_eq!(m.cpu_read32(WKUPFR), Ok(0));
        m.cpu_write32(CPUCR, 512).unwrap();
        assert_eq!(m.cpu_read32(CPUCR), Ok(0));
    }
    assert!(s.save_state().unwrap() == copy.save_state().unwrap());
}
#[test]
fn standby_without_source() {
    let mut s = standby(0);
    s.run_until(Tick(100));
    pin(&mut s, true);
    s.run_until(Tick(1_000_000_000));
    assert_eq!(s.current_tick(), Tick(1_000_000_000));
    assert_eq!(s.executed_instructions(), 4);
    assert!(s.is_sleeping());
}
#[test]
fn unsupported_modes() {
    for (cfg, reason) in [(1, "PDDS"), (2048, "RUN_D3"), (7, "WKUPF"), (0, "UESM")] {
        let mut s = standby(1);
        s.cpu_write32(CPUCR, cfg).unwrap();
        if cfg == 7 {
            pin(&mut s, true);
        }
        if cfg == 0 {
            serial(&mut s, 7);
        }
        s.run_until(Tick(20));
        let msg = s.halt_reason().unwrap();
        assert!(
            msg.contains("unsupported:") && msg.contains(reason) && msg.contains("PC"),
            "{msg}"
        );
    }
}

#[test]
fn falling_wakeup_uses_standby_pulls_and_external_drive() {
    for (i, (port, pin)) in [
        (PortId::A, 0),
        (PortId::A, 2),
        (PortId::I, 8),
        (PortId::C, 13),
        (PortId::I, 11),
        (PortId::C, 1),
    ]
    .into_iter()
    .enumerate()
    {
        let bit = 1 << i;
        let mut s = standby(bit | (bit << 8) | (1 << (16 + i * 2)));
        s.run_until(Tick(40));
        assert_eq!(s.snapshot().power, PowerState::Standby);
        s.bus_mut().gpio_mut(port).set_external(pin, Some(false));
        s.sample_gpio_inputs();
        if port == PortId::I {
            // DS12110: WKUP3 (PI8) and WKUP5 (PI11) are not bonded on LQFP144.
            assert_eq!(s.snapshot().power, PowerState::Standby);
            continue;
        }
        assert_eq!(s.snapshot().power, PowerState::Run, "{:?}", s.bus().pwr());
        assert_eq!(s.cpu_read32(WKUPFR), Ok(bit));
    }
}

#[test]
fn run_wakeup_masks_and_clear() {
    for policy in [
        essiun_core::board::MmioPolicy::Strict,
        essiun_core::board::MmioPolicy::Lenient,
    ] {
        let mut s = program(&[0xe7fe]);
        s.set_mmio_policy(policy);
        s.cpu_write32(WKUPEPR, 0xf000_c0c1).unwrap();
        assert_eq!(s.cpu_read32(WKUPEPR), Ok(1));
        pin(&mut s, true);
        assert_eq!(s.cpu_read32(WKUPFR), Ok(1));
        s.cpu_write32(WKUPFR, 0).unwrap();
        assert_eq!(s.cpu_read32(WKUPFR), Ok(1));
        s.cpu_write32(P + 32, 1).unwrap();
        assert_eq!(s.cpu_read32(P + 32), Ok(0));
        assert_eq!(s.cpu_read32(WKUPFR), Ok(0));
        assert_eq!(s.lenient_mmio_warning_count(), 0);
    }
}

#[test]
fn retirement_tick_pending_skips_unsupported_entry() {
    // str r1,[r0] sets SLEEPDEEP. SysTick pends at WFI retirement.
    let mut s = program(&[0x6001, 0xbf30, 0xe7fe]);
    s.cpu_mut().r[..2].copy_from_slice(&[SCR, 4]);
    s.cpu_mut().primask = true;
    for (a, v) in [(CPUCR, 1), (0xe000e014, 1), (0xe000e010, 7)] {
        s.cpu_write32(a, v).unwrap();
    }
    s.run_until(Tick(4));
    assert_eq!(s.current_tick(), Tick(4), "{:?}", s.halt_reason());
    assert_eq!(s.snapshot().power, PowerState::Run, "{:?}", s.bus().pwr());
    assert_eq!(s.executed_instructions(), 4);
}

#[test]
fn stop_shifts_usart_deadlines_and_rebinds_independent_kernel() {
    use essiun_stm32h743::usart::UsartId::Usart3;
    let mut s = stop(false);
    s.cpu_write32(R + 0x54, 3).unwrap();
    serial(&mut s, 9);
    s.cpu_write32(U + 40, 65).unwrap();
    assert_eq!(s.bus().usart(Usart3).frame_ticks(), Some(6250));
    s.run_until(Tick(20001));
    assert!(s.take_tx(Usart3).is_empty());
    pin(&mut s, true);
    s.sample_gpio_inputs();
    assert_eq!(s.bus().usart(Usart3).frame_ticks(), Some(1000));
    s.run_until(Tick(28000));
    assert_eq!(s.take_tx(Usart3)[0].end, Tick(27250));
}

#[test]
fn stop_firmware_keeps_hsidiv_and_checks_flash_latency_on_wake() {
    for div in [0, 1] {
        // str r1,[r0]; str r3,[r2]; str r5,[r4]; str r5,[r6]; wfi; b .
        let mut s = program(&[0x6001, 0x6013, 0x6025, 0x6035, 0xbf30, 0xe7fe]);
        s.cpu_mut().r[..7].copy_from_slice(&[SCR, 4, CPUCR, 0, X, 1, X + 128]);
        for (a, v) in [
            (R, 0x81 | (div << 3)),
            (R + 16, 1),
            (R, 0x80 | (div << 3)),
            (F, 0),
            (R + 0xe0, 1),
            (0x58020000, 0),
            (0xe000e100, 64),
        ] {
            s.cpu_write32(a, v).unwrap();
        }
        s.run_until(Tick(200));
        assert_eq!(s.snapshot().power, PowerState::Stop);
        pin(&mut s, true);
        s.run_until(Tick(201));
        assert_eq!(s.sys_clk_hz(), 64_000_000 >> div);
        if div == 0 {
            assert!(s.halt_reason().unwrap().contains("FLASH_ACR latency"));
        } else {
            assert!(!s.is_halted());
        }
    }
}
