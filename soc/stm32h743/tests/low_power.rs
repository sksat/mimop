mod common;
use common::*;
use mimop::{state::SaveState, time::Tick};
use mimop_stm32h743::{gpio::PortId, sleep::PowerState, system::Stm32h743System as System};
const SCR: u32 = 0xe000_ed10;
const NVIC_ISER0: u32 = 0xe000_e100;
const NVIC_ISER4: u32 = NVIC_ISER0 + 16;
const X: u32 = 0x5800_0000;
const TIM2: u32 = 0x4000_0000;
const TIM_CNT: u32 = TIM2 + 0x24;
const PWR_CPUCR: u32 = P + 16;
const PWR_CPUCR_RUN_D3: u32 = 1 << 11;
const PWR_CPUCR_STOPF: u32 = 1 << 5;
const PWR_WKUPFR: u32 = P + 0x24;
const PWR_WKUPEPR: u32 = P + 0x28;
const RCC_CFGR: u32 = R + 16;
const RCC_CFGR_SWS: u32 = 0x38;
const RCC_D3CCIPR: u32 = R + 0x58;
const RCC_D3CCIPR_LPUART1SEL_HSI: u32 = 3;
const RCC_APB4ENR: u32 = R + 0xf4;
const RCC_APB4ENR_LPUART1EN: u32 = 1 << 3;
const I2C4_CR1: u32 = 0x5800_1c00;
const I2C_CR1_WUPEN: u32 = 1 << 18;
const LPUART1: u32 = 0x5800_0c00;
const LPUART1_CR1: u32 = LPUART1;
const LPUART1_BRR: u32 = LPUART1 + 12;
const LPUART1_CR3: u32 = LPUART1 + 8;
const LPUART1_ISR: u32 = LPUART1 + 28;
const LPUART1_RDR: u32 = LPUART1 + 36;
const LPUART1_IRQ_BIT: u32 = 1 << (142 - 128);
const USART_CR1_UE: u32 = 1;
const USART_CR1_UESM: u32 = 1 << 1;
const USART_CR1_RE: u32 = 1 << 2;
const USART_CR1_RXNEIE: u32 = 1 << 5;
const USART_CR3_WUS_START: u32 = 2 << 20;
const USART_CR3_WUFIE: u32 = 1 << 22;
const USART_ISR_RXNE: u32 = 1 << 5;

fn pin(s: &mut System, level: bool) {
    s.bus_mut().gpio_mut(PortId::A).set_external(0, Some(level));
}

fn configure_lpuart1(s: &mut System, cr1: u32, cr3: u32) {
    s.bus_mut()
        .load_flash(4 * 142, &0x0800_0201u32.to_le_bytes());
    s.cpu_write32(RCC_APB4ENR, RCC_APB4ENR_LPUART1EN).unwrap();
    // RM0433 RCC_D3CCIPR.LPUART1SEL = 3: HSI.
    s.cpu_write32(RCC_D3CCIPR, RCC_D3CCIPR_LPUART1SEL_HSI)
        .unwrap();
    // LPUART BRR is 256 * kernel clocks per baud; 0x300 gives a
    // 10-bit frame of 38,400 CPU ticks with HCLK=32 MHz and HSI=64 MHz.
    s.cpu_write32(LPUART1_BRR, 0x300).unwrap();
    s.cpu_write32(LPUART1_CR3, cr3).unwrap();
    s.cpu_write32(LPUART1_CR1, cr1).unwrap();
    s.cpu_write32(NVIC_ISER4, LPUART1_IRQ_BIT).unwrap();
}

fn run_step_to(s: &mut System, tick: u64) {
    while s.current_tick() < Tick(tick) {
        assert!(s.step_one(), "{:?}", s.halt_reason());
    }
    assert_eq!(s.current_tick(), Tick(tick));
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
        (RCC_CFGR, if event { 67 } else { 3 }),
        (R + 0xe0, 1),
        (0x58020000, 0),
        (X, 1),
        (X + if event { 132 } else { 128 }, 1),
        (NVIC_ISER0, 64),
        (R + 0xe8, 1),
        (TIM2 + 44, 65535),
        (TIM2, 1),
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
    let counters = |s: &mut System| [TIM_CNT, 0xe000e018].map(|a| s.cpu_read32(a).unwrap());
    let before = counters(&mut s);
    s.run_until(Tick(10000));
    assert_eq!(s.current_tick(), Tick(10000));
    assert_eq!(s.executed_instructions(), 1);
    assert_eq!(counters(&mut s), before);
    pin(&mut s, true);
    s.run_until(Tick(10002));
    assert_eq!(s.current_tick(), Tick(10002));
    assert_eq!(s.cpu().exception_number, 16 + 6);
    s.run_until(Tick(10010));
    assert_eq!(s.current_tick(), Tick(10010));
    assert_eq!(s.cpu().reg.r[2], 0x55);
    assert_eq!(s.cpu_read32(R + 16).unwrap() & 63, 0);
    assert_eq!(s.cpu_read32(R).unwrap() & 0x3f033000, 0);
    assert_eq!(s.bus().rcc().clocks().hclk_hz, 32_000_000);
    assert_eq!(s.cpu_read32(PWR_CPUCR), Ok(32));
    s.cpu_write32(PWR_CPUCR, 512).unwrap();
    assert_eq!(s.cpu_read32(PWR_CPUCR), Ok(0));
    let after = counters(&mut s);
    assert_eq!(after[1], before[1] - 10);
    assert_eq!(after[0], before[0] + 5);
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
    assert!(a.step_one());
    c.run_until_clock_change(Tick(320));
    assert_eq!((c.current_tick(), c.sys_clk_hz()), (Tick(301), 4_000_000));
    assert!(a.save_state().unwrap() == c.save_state().unwrap());
    for _ in 1..20 {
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
    // ldr r0,=PWR_CPUCR; ldr r1,[r0]; ldr r2,[r0,#20]; wfi; b .
    let mut s = program(&[
        0x4802,
        0x6801,
        0x6942,
        0xbf30,
        0xe7fe,
        0xbf00,
        PWR_CPUCR as u16,
        (PWR_CPUCR >> 16) as u16,
    ]);
    for (a, v) in [(SCR, 4), (PWR_CPUCR, 7), (PWR_WKUPEPR, enable)] {
        s.cpu_write32(a, v).unwrap();
    }
    s
}
#[test]
fn standby_reset_retains_flags_and_replays() {
    let mut s = standby(1);
    s.cpu_write32(0x24000000, 0x12345678).unwrap();
    s.cpu_write32(0xe000_1fb0, 0xc5ac_ce55).unwrap();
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
        assert_eq!(m.cpu_read32(0xe000_1fb4), Ok(3), "DWT lock");
        m.cpu_write32(P + 0x20, 1).unwrap();
        assert_eq!(m.cpu_read32(PWR_WKUPFR), Ok(0));
        m.cpu_write32(PWR_CPUCR, 512).unwrap();
        assert_eq!(m.cpu_read32(PWR_CPUCR), Ok(0));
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
    for (cfg, reason) in [(1, "PDDS"), (7, "WKUPF"), (0, "UESM")] {
        let mut s = standby(1);
        s.cpu_write32(PWR_CPUCR, cfg).unwrap();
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

// RM0433 §47.4, wake-up from Stop on address match.
#[test]
fn stop_wakes_only_on_matching_i2c_address() {
    for addr in [40, 41] {
        let mut s = stop(false);
        s.cpu_write32(RCC_APB4ENR, 1 << 7).unwrap();
        s.cpu_mut().primask = true;
        s.cpu_write32(RCC_D3CCIPR, 2 << 8).unwrap();
        s.cpu_write32(I2C4_CR1 + 8, 0x8050).unwrap();
        s.cpu_write32(I2C4_CR1, I2C_CR1_WUPEN | 9).unwrap();
        s.cpu_write32(0xe000e108, 1 << 31).unwrap();
        s.run_until(Tick(20));
        assert!(s.is_sleeping(), "{:?}", s.halt_reason());
        s.bus_mut()
            .i2c_transfer(
                mimop::board_io::I2cTransfer {
                    bus: 4,
                    address: addr,
                    write: vec![1],
                    read: 0,
                    restart: false,
                    hz: 100000,
                },
                1000000,
            )
            .unwrap();
        s.run_until(Tick(180));
        assert_eq!(s.is_sleeping(), addr != 40, "{:?}", s.halt_reason());
    }
}

#[test]
fn run_d3_stop_is_event_driven_and_replayable() {
    let mut step = stop(false);
    step.cpu_write32(PWR_CPUCR, 1 << 11).unwrap();
    let mut run = System::new(None);
    run.restore_state(&step.save_state().unwrap()).unwrap();
    for _ in 0..300 {
        assert!(step.step_one());
    }
    run.run_until(Tick(300));
    assert_eq!(step.snapshot().power, PowerState::StopRunD3);
    assert_eq!(step.save_state().unwrap(), run.save_state().unwrap());
    assert_eq!(step.cpu_read32(PWR_CPUCR).unwrap() & (1 << 5), 0);
}

#[test]
fn usart_uesm_hsi_wakes_stop_at_wire_start() {
    use mimop_stm32h743::usart::UsartId::Usart3;
    const USART3_CR3: u32 = U + 8;
    const NVIC_ISER1: u32 = 0xe000_e104;
    let mut s = stop(false);
    s.cpu_write32(RCC_CFGR + 0x44, 3).unwrap();
    serial(&mut s, 7);
    s.cpu_write32(USART3_CR3, (2 << 20) | (1 << 22)).unwrap();
    s.cpu_write32(NVIC_ISER1, 1 << (Usart3.irq() - 32)).unwrap();
    s.run_until(Tick(100));
    assert_eq!(s.snapshot().power, PowerState::Stop);
    assert!(s.push_rx(Usart3, 0xbe, Tick(200)));
    let mut step = s.fork().unwrap();
    while step.current_tick() < Tick(200) {
        assert!(step.step_one());
    }
    s.run_until_clock_change(Tick(300));
    assert_eq!(s.current_tick(), Tick(200));
    assert_eq!(s.sys_clk_hz(), 64_000_000);
    assert!(s.save_state().unwrap() == step.save_state().unwrap());
    assert_eq!(s.cpu().exception_number, (16 + Usart3.irq()) as u16);
    assert_eq!(s.snapshot().power, PowerState::Run);
    assert_eq!(s.cpu_read32(PWR_CPUCR).unwrap() & (1 << 5), 1 << 5);
}

#[test]
fn lpuart1_uesm_wakes_system_stop() {
    use mimop_stm32h743::usart::UsartId::Lpuart1;

    const START_TICK: u64 = 200;
    const RXNE_TICK: u64 = START_TICK + 38_400;
    let mut s = stop(false);
    configure_lpuart1(
        &mut s,
        USART_CR1_UE | USART_CR1_UESM | USART_CR1_RE | USART_CR1_RXNEIE,
        USART_CR3_WUS_START | USART_CR3_WUFIE,
    );
    s.run_until(Tick(100));
    assert_eq!(s.snapshot().power, PowerState::Stop);
    assert_eq!(s.cpu_read32(PWR_CPUCR).unwrap() & PWR_CPUCR_RUN_D3, 0);
    assert!(s.push_rx(Lpuart1, 0xa5, Tick(START_TICK)));

    s.run_until(Tick(START_TICK));
    assert_eq!(s.current_tick(), Tick(START_TICK));
    assert_eq!(s.cpu().exception_number, (16 + Lpuart1.irq()) as u16);
    assert_eq!(s.snapshot().power, PowerState::Run);
    assert_eq!(
        s.cpu_read32(PWR_CPUCR).unwrap() & PWR_CPUCR_STOPF,
        PWR_CPUCR_STOPF
    );
    assert_eq!(s.cpu_read32(RCC_CFGR).unwrap() & RCC_CFGR_SWS, 0);

    s.run_until(Tick(RXNE_TICK));
    assert_eq!(s.current_tick(), Tick(RXNE_TICK));
    assert_ne!(s.cpu_read32(LPUART1_ISR).unwrap() & USART_ISR_RXNE, 0);
    assert_eq!(s.cpu_read32(LPUART1_RDR), Ok(0xa5));
}

#[test]
fn run_d3_stop_lpuart1_rx_wakes_without_system_stop() {
    use mimop_stm32h743::usart::UsartId::Lpuart1;

    const START_TICK: u64 = 200;
    const RXNE_TICK: u64 = START_TICK + 188;
    let mut s = stop(false);
    configure_lpuart1(&mut s, USART_CR1_UE | USART_CR1_RE | USART_CR1_RXNEIE, 0);
    s.cpu_write32(PWR_CPUCR, PWR_CPUCR_RUN_D3).unwrap();
    let sysclk = s.sys_clk_hz();
    let hclk = s.bus().rcc().clocks().hclk_hz;
    s.run_until(Tick(100));
    assert_eq!(s.snapshot().power, PowerState::StopRunD3);
    assert!(s.push_rx(Lpuart1, 0x5a, Tick(START_TICK)));
    s.run_until(Tick(START_TICK));
    assert_eq!(s.current_tick(), Tick(START_TICK));
    assert_eq!(s.snapshot().power, PowerState::StopRunD3);
    assert_eq!(s.cpu_read32(LPUART1_ISR).unwrap() & USART_ISR_RXNE, 0);

    s.run_until(Tick(RXNE_TICK - 1));
    assert_eq!(s.current_tick(), Tick(RXNE_TICK - 1));
    assert_eq!(
        s.cpu().exception_number,
        0,
        "halt={:?} power={:?} pc={:#x} executed={}",
        s.halt_reason(),
        s.snapshot().power,
        s.cpu().pc(),
        s.executed_instructions()
    );
    assert_eq!(s.snapshot().power, PowerState::StopRunD3);
    s.run_until(Tick(RXNE_TICK));
    assert_eq!(s.current_tick(), Tick(RXNE_TICK));
    assert_eq!(s.cpu().exception_number, (16 + Lpuart1.irq()) as u16);
    assert_eq!(s.cpu_read32(LPUART1_RDR), Ok(0x5a));
    assert_eq!(s.cpu_read32(PWR_CPUCR).unwrap() & PWR_CPUCR_STOPF, 0);
    assert_eq!(s.sys_clk_hz(), sysclk);
    assert_eq!(s.bus().rcc().clocks().hclk_hz, hclk);
}

fn configure_usart3_uesm(s: &mut System) {
    use mimop_stm32h743::usart::UsartId::Usart3;

    s.cpu_write32(RCC_CFGR + 0x44, 3).unwrap();
    serial(s, 7);
    s.cpu_write32(U + 8, (2 << 20) | (1 << 22)).unwrap();
    s.cpu_write32(0xe000_e104, 1 << (Usart3.irq() - 32))
        .unwrap();
}

fn assert_systems_same(a: &mut System, b: &mut System) {
    assert_eq!(a.current_tick(), b.current_tick());
    assert_eq!(a.save_state().unwrap(), b.save_state().unwrap());
}

#[test]
fn run_d3_stop_usart3_wakes_at_wire_start() {
    use mimop_stm32h743::usart::UsartId::Usart3;

    let mut step = stop(false);
    let mut run = stop(false);
    for s in [&mut step, &mut run] {
        configure_usart3_uesm(s);
        s.cpu_write32(PWR_CPUCR, PWR_CPUCR_RUN_D3).unwrap();
        s.run_until(Tick(100));
        assert_eq!(s.snapshot().power, PowerState::StopRunD3);
        assert!(s.push_rx(Usart3, 0xbe, Tick(200)));
    }
    run_step_to(&mut step, 199);
    assert_eq!(step.snapshot().power, PowerState::StopRunD3);
    run_step_to(&mut step, 200);
    assert_eq!(step.cpu().exception_number, (16 + Usart3.irq()) as u16);
    assert_eq!(step.snapshot().power, PowerState::Run);

    // A limit beyond wire start exposes a missed wake deadline.
    run_step_to(&mut step, 210);
    run.run_until(Tick(210));
    assert_systems_same(&mut step, &mut run);
}

#[test]
fn stop_wake_paths_match_step_one_and_run_until() {
    use mimop_stm32h743::usart::UsartId::{Lpuart1, Usart3};

    // (a) EXTI IRQ wake from system Stop.
    let mut step = stop(false);
    let mut run = stop(false);
    run_step_to(&mut step, 100);
    run.run_until(Tick(100));
    assert_systems_same(&mut step, &mut run);
    pin(&mut step, true);
    pin(&mut run, true);
    run_step_to(&mut step, 10_002);
    run.run_until(Tick(10_002));
    assert_systems_same(&mut step, &mut run);
    run_step_to(&mut step, 10_010);
    run.run_until(Tick(10_010));
    assert_systems_same(&mut step, &mut run);

    // (b) USART3 UESM wake from system Stop.
    let mut step = stop(false);
    let mut run = stop(false);
    configure_usart3_uesm(&mut step);
    configure_usart3_uesm(&mut run);
    run_step_to(&mut step, 100);
    run.run_until(Tick(100));
    assert_systems_same(&mut step, &mut run);
    assert!(step.push_rx(Usart3, 0xbe, Tick(200)));
    assert!(run.push_rx(Usart3, 0xbe, Tick(200)));
    run_step_to(&mut step, 200);
    run.run_until(Tick(200));
    assert_systems_same(&mut step, &mut run);
    run_step_to(&mut step, 210);
    run.run_until(Tick(210));
    assert_systems_same(&mut step, &mut run);

    // (c) LPUART1 RUN_D3 wake on RXNE.
    let mut step = stop(false);
    let mut run = stop(false);
    configure_lpuart1(&mut step, USART_CR1_UE | USART_CR1_RE | USART_CR1_RXNEIE, 0);
    configure_lpuart1(&mut run, USART_CR1_UE | USART_CR1_RE | USART_CR1_RXNEIE, 0);
    step.cpu_write32(PWR_CPUCR, PWR_CPUCR_RUN_D3).unwrap();
    run.cpu_write32(PWR_CPUCR, PWR_CPUCR_RUN_D3).unwrap();
    run_step_to(&mut step, 100);
    run.run_until(Tick(100));
    assert_systems_same(&mut step, &mut run);
    assert!(step.push_rx(Lpuart1, 0x5a, Tick(200)));
    assert!(run.push_rx(Lpuart1, 0x5a, Tick(200)));
    run_step_to(&mut step, 200);
    run.run_until(Tick(200));
    assert_systems_same(&mut step, &mut run);
    run_step_to(&mut step, 387);
    run.run_until(Tick(387));
    assert_systems_same(&mut step, &mut run);
    run_step_to(&mut step, 388);
    run.run_until(Tick(388));
    assert_systems_same(&mut step, &mut run);
    run_step_to(&mut step, 398);
    run.run_until(Tick(398));
    assert_systems_same(&mut step, &mut run);

    // (d) Standby wake and reset.
    let mut step = standby(1);
    let mut run = standby(1);
    run_step_to(&mut step, 500);
    run.run_until(Tick(500));
    assert_systems_same(&mut step, &mut run);
    pin(&mut step, true);
    pin(&mut run, true);
    run_step_to(&mut step, 503);
    run.run_until(Tick(503));
    assert_systems_same(&mut step, &mut run);
    run_step_to(&mut step, 510);
    run.run_until(Tick(510));
    assert_systems_same(&mut step, &mut run);
}

#[test]
fn run_d3_stop_restores_mid_transfer() {
    use mimop_stm32h743::usart::UsartId::Lpuart1;

    const FRAME_START_TICK: u64 = 200;
    const MID_FRAME_TICK: u64 = 250;
    const FRAME_END_TICK: u64 = 388;
    let mut original = stop(false);
    configure_lpuart1(
        &mut original,
        USART_CR1_UE | USART_CR1_RE | USART_CR1_RXNEIE,
        0,
    );
    original.cpu_write32(PWR_CPUCR, PWR_CPUCR_RUN_D3).unwrap();
    original.run_until(Tick(100));
    assert!(original.push_rx(Lpuart1, 0x6c, Tick(FRAME_START_TICK)));
    original.run_until(Tick(MID_FRAME_TICK));
    assert_eq!(original.current_tick(), Tick(MID_FRAME_TICK));

    let saved = original.save_state().unwrap();
    let mut restored = System::new(None);
    restored.restore_state(&saved).unwrap();
    original.run_until(Tick(FRAME_END_TICK));
    restored.run_until(Tick(FRAME_END_TICK));
    assert_systems_same(&mut original, &mut restored);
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
        assert_eq!(s.cpu_read32(PWR_WKUPFR), Ok(bit));
    }
}

#[test]
fn run_wakeup_masks_and_clear() {
    for policy in [
        mimop::board::MmioPolicy::Strict,
        mimop::board::MmioPolicy::Lenient,
    ] {
        let mut s = program(&[0xe7fe]);
        s.set_mmio_policy(policy);
        s.cpu_write32(PWR_WKUPEPR, 0xf000_c0c1).unwrap();
        assert_eq!(s.cpu_read32(PWR_WKUPEPR), Ok(1));
        pin(&mut s, true);
        assert_eq!(s.cpu_read32(PWR_WKUPFR), Ok(1));
        s.cpu_write32(PWR_WKUPFR, 0).unwrap();
        assert_eq!(s.cpu_read32(PWR_WKUPFR), Ok(1));
        s.cpu_write32(P + 32, 1).unwrap();
        assert_eq!(s.cpu_read32(P + 32), Ok(0));
        assert_eq!(s.cpu_read32(PWR_WKUPFR), Ok(0));
        assert_eq!(s.lenient_mmio_warning_count(), 0);
    }
}

#[test]
fn retirement_tick_pending_skips_unsupported_entry() {
    // str r1,[r0] sets SLEEPDEEP. SysTick pends at WFI retirement.
    let mut s = program(&[0x6001, 0xbf30, 0xe7fe]);
    s.cpu_mut().r[..2].copy_from_slice(&[SCR, 4]);
    s.cpu_mut().primask = true;
    for (a, v) in [(PWR_CPUCR, 1), (0xe000e014, 1), (0xe000e010, 7)] {
        s.cpu_write32(a, v).unwrap();
    }
    s.run_until(Tick(4));
    assert_eq!(s.current_tick(), Tick(4), "{:?}", s.halt_reason());
    assert_eq!(s.snapshot().power, PowerState::Run, "{:?}", s.bus().pwr());
    assert_eq!(s.executed_instructions(), 4);
}

#[test]
fn stop_shifts_usart_deadlines_and_rebinds_independent_kernel() {
    use mimop_stm32h743::usart::UsartId::Usart3;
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
    use mimop::board::OpLimitPolicy;
    for (div, policy) in [0, 1]
        .into_iter()
        .flat_map(|div| [OpLimitPolicy::Warn, OpLimitPolicy::Strict].map(|policy| (div, policy)))
    {
        // str r1,[r0]; str r3,[r2]; str r5,[r4]; str r5,[r6]; wfi; b .
        let mut s = program(&[0x6001, 0x6013, 0x6025, 0x6035, 0xbf30, 0xe7fe]);
        s.set_op_limit_policy(policy);
        s.cpu_mut().r[..7].copy_from_slice(&[SCR, 4, PWR_CPUCR, 0, X, 1, X + 128]);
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
        if div == 0 && policy == OpLimitPolicy::Strict {
            assert!(s.halt_reason().unwrap().contains("FLASH_ACR latency"));
            continue;
        }
        assert!(!s.is_halted(), "{:?}", s.halt_reason());
        let warnings = s.op_limit_warnings();
        if div == 0 {
            assert_eq!(warnings.len(), 1, "{warnings:?}");
            assert!(
                warnings[0].starts_with("operating condition: FLASH_ACR latency"),
                "{warnings:?}"
            );
        } else {
            assert!(warnings.is_empty(), "{warnings:?}");
        }
    }
}

#[test]
fn bdma_changes_clock_during_wfi() {
    use mimop_stm32h743::usart::UsartId::Lpuart1;
    const RCC_AHB4ENR: u32 = R + 0xe0;
    const RCC_D1CFGR: u32 = R + 0x18;
    const USART_CR3_DMAR: u32 = 1 << 6;
    const BDMA: u32 = 0x5802_5400;
    const BDMA_CCR0: u32 = BDMA + 8;
    const BDMA_CNDTR0: u32 = BDMA + 12;
    const BDMA_CPAR0: u32 = BDMA + 16;
    const BDMA_CMAR0: u32 = BDMA + 20;
    const DMAMUX2_C0CR: u32 = BDMA + 0x400;

    let mut s = program(&[0xbf30, 0xe7fe]);
    configure_lpuart1(&mut s, USART_CR1_UE | USART_CR1_RE, USART_CR3_DMAR);
    // A byte transfer to D1CPRE can halve the clock without waking the CPU.
    for (addr, value) in [
        (RCC_AHB4ENR, 1 << 21),
        (DMAMUX2_C0CR, 9),
        (BDMA_CNDTR0, 1),
        (BDMA_CPAR0, LPUART1_RDR),
        (BDMA_CMAR0, RCC_D1CFGR + 1),
        (BDMA_CCR0, 1),
    ] {
        s.cpu_write32(addr, value).unwrap();
    }
    let start = Tick(100);
    let end = Tick(start.0 + s.bus().usart(Lpuart1).frame_ticks().unwrap());
    let limit = Tick(end.0 + 1000);
    for (entry, expected) in [(start, end), (end, Tick(end.0 + 1))] {
        let mut run = s.fork().unwrap();
        // Fork before queuing RX because saving synchronizes the UART without servicing BDMA.
        let mut step = s.fork().unwrap();
        for system in [&mut run, &mut step] {
            system.run_until(entry);
            assert!(system.is_sleeping());
            assert!(system.push_rx(Lpuart1, 8, start));
        }
        let hz = run.sys_clk_hz();
        while step.sys_clk_hz() == hz && step.current_tick() < limit {
            assert!(step.step_one());
        }
        assert_eq!(step.current_tick(), expected);
        assert_eq!(step.sys_clk_hz(), hz / 2);
        run.run_until_clock_change(limit);
        assert_eq!(run.current_tick(), step.current_tick());
        assert_eq!(run.sys_clk_hz(), step.sys_clk_hz());
        assert!(run.is_sleeping() && step.is_sleeping());
        assert!(run.save_state().unwrap() == step.save_state().unwrap());
    }
}

#[test]
fn iwdg_in_standby_resets() {
    let mut s = standby(0);
    const KR: u32 = 0x5800_4800;
    for (off, v) in [(0, 0xcccc), (0, 0x5555), (8, 3), (0, 0xaaaa)] {
        s.cpu_write32(KR + off, v).unwrap();
    }
    s.run_until(Tick(50000));
    assert_ne!(s.cpu_read32(R + 0xd0).unwrap() & (1 << 26), 0);
}

#[test]
fn halted_standby_wake_resets_without_execution() {
    use mimop::debug::DebugTarget;
    let mut s = standby(1);
    s.run_until(Tick(10));
    s.halt(0);
    pin(&mut s, true);
    s.run_until(Tick(100));
    assert_eq!(s.snapshot().power, PowerState::Run);
    assert_eq!(s.cpu().pc(), 0x0800_0100);
    assert_eq!(s.cpu_read32(PWR_WKUPFR), Ok(1));
}

#[test]
fn halted_timer_irq_enters_on_first_step() {
    use mimop::debug::DebugTarget;
    let mut s = program(&[0xe7fe]);
    for (a, v) in [
        (R + 0xe8, 1),
        (TIM2 + 44, 31),
        (TIM2 + 12, 1),
        (TIM2, 1),
        (NVIC_ISER0, 1 << 28),
    ] {
        s.cpu_write32(a, v).unwrap();
    }
    s.run_until(Tick(10));
    s.halt(0);
    let cpu = s.cpu().clone();
    s.run_until(Tick(100));
    assert_eq!(s.cpu(), &cpu);
    s.single_step(0);
    assert_eq!(s.cpu().pc(), 0x0800_0200);
}

// RM0433 §43, LPTIM kernel clocks and wake-up from Stop.
#[test]
fn lptim1_lsi_wakes_stop() {
    let mut s = program(&[0xbf30, 0x2001, 0xe7fe]);
    s.cpu_mut().primask = true;
    let t = 0x40002400;
    for (a, v) in [
        (R + 0xe8, 1 << 9),
        (R + 0x74, 1),
        (R + 0x54, 4 << 28),
        (t + 8, 2),
        (t + 16, 1),
        (t + 24, 10),
        (t + 16, 5),
        (NVIC_ISER0 + 8, 1 << 29),
        (SCR, 4),
    ] {
        s.cpu_write32(a, v).unwrap();
    }
    s.run_until(Tick(100));
    assert!(s.is_sleeping(), "{:?}", s.halt_reason());
    s.run_until(Tick(50000));
    assert!(!s.is_sleeping(), "{:?}", s.halt_reason());
    assert_eq!(s.cpu_read32(t).unwrap() & 2, 2);
}

// RM0433 §8.7, RCC_D2CCIP2R.LPTIM1SEL=5 selects per_ck (HSI at reset).
#[test]
fn lptim1_peripheral_kernel_clock() {
    let mut s = program(&[0xe7fe]);
    let t = 0x40002400;
    for (a, v) in [
        (R + 0xe8, 1 << 9),
        (R + 0x54, 5 << 28),
        (t + 16, 1),
        (t + 24, 500),
        (t + 16, 5),
    ] {
        s.cpu_write32(a, v).unwrap();
    }
    s.run_until(Tick(45));
    assert_eq!(s.cpu_read32(t + 28), Ok(40));
}

// RM0433 §43.4.12. Input 1 clocks the counter without an internal oscillator.
#[test]
fn lptim_counts_pulses_in_stop() {
    let mut s = program(&[0xbf30, 0x2001, 0xe7fe]);
    s.cpu_mut().primask = true;
    let t = 0x40002400;
    for (a, v) in [
        (R + 0xe8, 1 << 9),
        (R + 0xe0, 8),
        (0x58020c00, !0 ^ 1 << 24),
        (0x58020c24, 1 << 16),
        (t + 8, 2),
        (t + 12, 1),
        (t + 16, 1),
        (t + 24, 10),
        (t + 16, 5),
        (NVIC_ISER0 + 8, 1 << 29),
        (SCR, 4),
    ] {
        s.cpu_write32(a, v).unwrap();
    }
    s.run_until(Tick(100));
    assert!(s.is_sleeping(), "{:?}", s.halt_reason());
    let mut pulses = 0;
    while s.is_sleeping() {
        pulses += 1;
        assert!(pulses < 30);
        for high in [true, false] {
            s.bus_mut().gpio_mut(PortId::D).set_external(12, Some(high));
            s.run_until(Tick(s.current_tick().0 + 2000));
        }
    }
    // ENABLE and the start consume five edges. ARRM follows the match on 10.
    assert!((15..=17).contains(&pulses), "{pulses}");
    assert_ne!(s.cpu_read32(t).unwrap() & 2, 0);
}
