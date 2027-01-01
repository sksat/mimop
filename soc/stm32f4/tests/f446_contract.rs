use mimop::{
    board::MmioPolicy,
    state::{SaveState, StateError},
    time::Tick,
};
use mimop_stm32f4::system::Stm32f411System;
use mimop_stm32f4::{
    af::Signal::{Rx, Tx},
    chip::F4Chip,
    f446::Stm32f446 as Chip,
    f446::Stm32f446System as System,
    f446::rcc::Rcc,
    gpio::PortId::{A, B},
    memory_map::{FLASH_INTERFACE_BASE as FLASH, PWR_BASE as PWR, RCC_BASE as RCC},
    tim::TimId,
    usart::UsartId,
};

fn boot(hse: Option<u32>, op: u16) -> System {
    let mut s = System::new(hse);
    s.bus_mut().load_flash(0, &0x2002_0000u32.to_le_bytes());
    s.bus_mut().load_flash(4, &0x0800_0041u32.to_le_bytes());
    s.bus_mut().load_flash(0x40, &op.to_le_bytes());
    s.reset().unwrap();
    s
}

#[test]
fn identification_and_interrupts() {
    let mut s = System::new(None);
    assert_eq!(s.cpu_read32(0xe000_e01c), Ok(18750));
    assert_eq!(s.cpu_read32(0xe004_2000), Ok(0x1000_6421));
    for (i, mask) in [u32::MAX, 0x9fff_ffff, 0xf892_7fff, 1]
        .into_iter()
        .enumerate()
    {
        let iser = 0xe000_e100 + 4 * i as u32;
        s.cpu_write32(iser, !0).unwrap();
        assert_eq!(s.cpu_read32(iser), Ok(mask));
    }
    s.cpu_write32(0xe000_e460, !0).unwrap();
    assert_eq!(s.cpu_read32(0xe000_e460), Ok(0xf0));
    s.cpu_write32(0xe000_e18c, 1).unwrap();
    assert_eq!(s.cpu_read32(0xe000_e10c), Ok(0));
}

#[test]
fn memory_boundaries() {
    let mut s = System::new(None);
    for addr in [0x2001_bffc, 0x2001_c000, 0x2001_fffc] {
        s.cpu_write32(addr, addr).unwrap();
        s.cpu_write32(0x2200_0000 + (addr - 0x2000_0000) * 32, 1)
            .unwrap();
        assert_eq!(s.cpu_read32(addr), Ok(addr | 1));
    }
    assert!(s.cpu_read32(0x2002_0000).is_err());
    assert_eq!(s.cpu_read32(0x0807_fffc), Ok(!0));
    assert!(s.cpu_read32(0x0808_0000).is_err());
    for addr in [
        0x1fff_0000,
        0x1fff_77ff,
        0x1fff_7800,
        0x1fff_7a0f,
        0x1fff_c000,
        0x1fff_c00f,
    ] {
        assert!(Chip::unmodelled_silicon(addr));
    }
    for addr in [
        0x1fff_8000,
        0x1fff_c010,
        0x4000_2400,
        0x4002_5000,
        0xa000_2000,
    ] {
        assert!(!Chip::unmodelled_silicon(addr));
    }
}

#[test]
fn unmodelled_blocks_and_common_adc() {
    for (addr, name, reset) in [
        (0x4002_4000, "BKPSRAM", 0),
        (0xa000_1000, "QUADSPI", 0),
        (0x4004_0e00, "OTG_HS_PWRCLK", 0),
        (0x4004_1000, "OTG_HS_DFIFO", 0),
        (0x4004_0010, "OTG_HS_GLOBAL", 0x8000_0000),
    ] {
        for policy in [MmioPolicy::Strict, MmioPolicy::Lenient] {
            let mut s = boot(None, 0x6808); // ldr r0, [r1]
            s.set_mmio_policy(policy);
            s.cpu_write32(RCC + 0x44, 1 << 8).unwrap();
            s.cpu_write32(0x4001_2304, 1 << 16).unwrap();
            assert_eq!(s.cpu_read32(0x4001_2304), Ok(1 << 16));
            s.cpu_mut().r[1] = addr;
            s.step_one();
            if policy == MmioPolicy::Strict {
                assert!(
                    s.halt_reason()
                        .unwrap()
                        .contains(&format!("unmodelled silicon address {addr:#010x}"))
                );
            } else {
                assert!(!s.is_halted(), "{:?}", s.halt_reason());
                assert_eq!(s.cpu().r[0], reset, "{name}");
                assert!(s.lenient_mmio_warnings()[0].contains(name));
            }
        }
    }
}

#[test]
fn pll_r_and_extended_bank() {
    let mut r = Rcc::new(None);
    for (offset, reset) in [
        (0x84, 0x2400_3010),
        (0x88, 0x0400_3010),
        (0x8c, 0),
        (0x90, 0),
        (0x94, 0),
    ] {
        assert_eq!(r.read(offset), reset);
        r.write(offset, !0, !0);
        assert_eq!(r.read(offset), Rcc::writable_mask(offset));
    }
    for divider in 0..=7 {
        r.write(4, divider << 28 | 4 << 24 | 360 << 6 | 16, !0);
        assert_eq!(r.read(4) >> 28, divider);
        assert!(r.pll_config_error().is_none());
    }
    r.write(4, 0x3400_0010 | 360 << 6, !0);
    r.write(0, 1 << 24 | 1, !0);
    r.write(8, 3, !0);
    assert_eq!(r.read(8) & 15, 15);
    assert_eq!(r.clocks().sysclk_hz, 120_000_000);
}

#[test]
fn pll_r_must_fit_sysclk_even_when_pll_p_is_in_range() {
    let mut r = Rcc::new(None);
    // VCO 400 MHz, PLLP /4, PLLR /2.
    r.write(4, 0x2801_0010 | 400 << 6, !0);
    r.write(0, 1 << 24 | 1, !0);
    r.write(8, 2, !0);
    assert_eq!(r.clocks().sysclk_hz, 100_000_000);
    r.write(8, 3, !0);
    assert_eq!(r.read(8) >> 2 & 3, 2);
}

#[test]
fn pllsai_lock_and_configuration_protection() {
    let mut r = Rcc::new(None);
    r.write(0, 1 << 28 | 1, !0);
    assert_ne!(r.read(0) & (1 << 29), 0);
    r.write(0x88, 0, !0);
    assert_eq!(r.read(0x88), 0x0400_3010);
    r.write(0, 1, !0);
    assert_eq!(r.read(0) & (1 << 29), 0);
    r.write(0x88, 0, !0);
    r.write(0, 1 << 28 | 1, !0);
    assert_eq!(r.read(0) & (1 << 29), 0);
}

const OD: u32 = 1 << 16;
const SWITCH: u32 = 1 << 17;
#[test]
fn power_sequence() {
    let mut s = System::new(None);
    s.cpu_write32(RCC + 0x40, 1 << 28).unwrap();
    assert_eq!(s.cpu_read32(PWR), Ok(0xc000));
    assert_eq!(s.cpu_read32(PWR + 4), Ok(0));
    s.cpu_write32(PWR, 0xc000 | SWITCH).unwrap();
    assert_eq!(s.cpu_read32(PWR), Ok(0xc000));
    s.cpu_write32(PWR, 0xc000 | OD | SWITCH).unwrap();
    assert_eq!(s.cpu_read32(PWR + 4), Ok(OD));
    s.cpu_write32(PWR, 0xc000 | OD | SWITCH).unwrap();
    assert_eq!(s.cpu_read32(PWR + 4), Ok(OD | SWITCH));
    s.cpu_write32(PWR, 0xcc000 | SWITCH).unwrap();
    assert_eq!(s.cpu_read32(PWR), Ok(0xcc000));
    // UDRDY is W1C and requires a Stop exit (RM0390 §5.4.2).
    s.cpu_write32(PWR + 4, 0xc0000).unwrap();
    assert_eq!(s.cpu_read32(PWR + 4), Ok(0));
}

fn clock(hse: bool, mhz: u32, vos: u32, overdrive: bool, ws: u32) -> System {
    let mut s = boot(hse.then_some(8_000_000), 0x6008); // str r0, [r1]
    s.set_op_limit_policy(mimop::board::OpLimitPolicy::Strict);
    s.cpu_write32(RCC + 0x40, 1 << 28).unwrap();
    let scale = vos << 14;
    s.cpu_write32(PWR, scale).unwrap();
    let (src, enable) = if hse { (8 | 1 << 22, 5 << 16) } else { (16, 0) };
    s.cpu_write32(RCC, enable | 1).unwrap();
    // Keep VCO at or above 100 MHz for the 0 WS boundary.
    let (pllp, n) = if mhz < 50 {
        (1 << 16, mhz * 4)
    } else {
        (0, mhz * 2)
    };
    s.cpu_write32(RCC + 4, 0x2800_0000 | src | pllp | n << 6)
        .unwrap();
    s.cpu_write32(RCC, enable | 1 | 1 << 24).unwrap();
    assert_eq!(s.cpu_read32(PWR + 4), Ok(1 << 14));
    if overdrive {
        s.cpu_write32(PWR, scale | OD).unwrap();
        s.cpu_write32(PWR, scale | OD | SWITCH).unwrap();
        assert_eq!(s.cpu_read32(PWR + 4), Ok(OD | SWITCH | 1 << 14));
    }
    s.cpu_write32(FLASH, ws).unwrap();
    s.cpu_mut().r[0] = 2 | 5 << 10 | 4 << 13;
    s.cpu_mut().r[1] = RCC + 8;
    s.step_one();
    s
}

#[test]
fn voltage_and_flash_limits() {
    for ws in 0..5 {
        let limit = 30 * (ws + 1);
        let s = clock(false, limit, 3, true, ws);
        assert!(!s.is_halted());
        assert_eq!(s.sys_clk_hz(), limit * 1_000_000);
        assert!(
            clock(false, limit + 1, 3, true, ws)
                .halt_reason()
                .unwrap()
                .starts_with("unsupported: FLASH latency below HCLK requirement")
        );
    }
    for hse in [false, true] {
        let mut s = clock(hse, 180, 3, true, 5);
        assert!(!s.is_halted(), "{:?}", s.halt_reason());
        assert_eq!(s.sys_clk_hz(), 180_000_000);
        s.cpu_write32(PWR, 0xc000).unwrap();
        assert_eq!(s.cpu_read32(PWR), Ok(0x3c000));
        assert!(
            clock(hse, 180, 3, true, 4)
                .halt_reason()
                .unwrap()
                .starts_with("unsupported: FLASH latency below HCLK requirement")
        );
    }
    for (vos, od, max) in [
        (1, false, 120),
        (1, true, 120),
        (2, false, 144),
        (2, true, 168),
        (3, false, 168),
    ] {
        let s = clock(false, max, vos, od, 5);
        assert!(!s.is_halted());
        assert_eq!(s.sys_clk_hz(), max * 1_000_000);
        for mhz in [max + 1, 180] {
            assert!(
                clock(false, mhz, vos, od, 5)
                    .halt_reason()
                    .unwrap()
                    .starts_with("unsupported: HCLK exceeds voltage scale limit")
            );
        }
    }
}

#[test]
fn routes() {
    assert_eq!(Chip::usart_route(A, 2, Tx), Some((UsartId::Two, 7)));
    assert_eq!(Chip::usart_route(A, 3, Rx), Some((UsartId::Two, 7)));
    for (port, pin) in [(A, 11), (A, 12), (A, 15), (B, 3)] {
        for sig in [Tx, Rx] {
            assert_eq!(Chip::usart_route(port, pin, sig), None);
        }
    }
    for (pin, ch) in [(2, 3), (8, 0), (9, 1), (11, 3)] {
        assert_eq!(Chip::timer_route(B, pin, 1), Some((TimId::Two, ch)));
    }
    for controller in 0..2 {
        for stream in 0..8 {
            for channel in 0..8 {
                for dir in 0..4 {
                    let key = (controller, stream, channel, dir);
                    let expected = match key {
                        (0, 5, 4, 0) | (0, 6, 4, 1) => Some(1),
                        (0, 1, 4, 0) | (0, 3, 4, 1) | (0, 4, 7, 1) => Some(3),
                        (0, 2, 4, 0) | (0, 4, 4, 1) => Some(4),
                        (0, 0, 4, 0) | (0, 7, 4, 1) => Some(5),
                        (1, 2 | 5, 4, 0) | (1, 7, 4, 1) => Some(0),
                        (1, 1 | 2, 5, 0) | (1, 6 | 7, 5, 1) => Some(2),
                        _ => None,
                    };
                    assert_eq!(
                        Chip::dma_request_usart(controller, stream, channel, dir),
                        expected,
                        "{key:?}"
                    );
                    assert_eq!(
                        Chip::dma_request_adc(controller, stream, channel, dir),
                        matches!(key, (1, 0 | 4, 0, 0) | (1, 2 | 3, 1, 0) | (1, 0 | 1, 2, 0))
                    );
                }
            }
        }
    }
}

#[test]
fn state_identity_and_roundtrip() {
    let mut s = clock(true, 180, 3, true, 5);
    s.cpu_write32(RCC + 0x94, 1 << 29).unwrap();
    s.cpu_write32(0xe000_e10c, 1).unwrap();
    let bytes = s.save_state().unwrap();
    let mut restored = System::new(None);
    restored.restore_state(&bytes).unwrap();
    assert_eq!(restored.save_state().unwrap(), bytes);
    assert_eq!(restored.cpu_read32(RCC + 0x94), Ok(1 << 29));
    assert_eq!(restored.cpu_read32(0xe000_e10c), Ok(1));
    let mut other = Stm32f411System::new(None);
    let f411 = other.save_state().unwrap();
    assert!(
        matches!(s.restore_state(&f411), Err(StateError::IdMismatch { expected, .. })
            if expected == "mimop-stm32f446")
    );
    assert!(
        matches!(other.restore_state(&bytes), Err(StateError::IdMismatch { actual, .. })
            if actual == "mimop-stm32f446")
    );
}

#[test]
fn hello() {
    let Some(elf) = mimop_testkit::firmware::build_m4_asm(env!("CARGO_MANIFEST_DIR"), "hello")
    else {
        return;
    };
    let mut s = System::new(None);
    s.load_elf(&elf).unwrap();
    s.bus_mut().set_pad_edge_recording(true);
    s.run_until(Tick(65_000));
    assert!(!s.is_halted(), "{:?}", s.halt_reason());
    let output: Vec<_> = s
        .bus_mut()
        .take_tx_on_pin(A, 2)
        .into_iter()
        .map(|f| f.data as u8)
        .collect();
    assert_eq!(output, b"Hello, Nucleo!\r\n");
    let levels: Vec<_> = s
        .bus_mut()
        .take_pad_edges()
        .into_iter()
        .filter(|e| e.port == A && e.pin == 5)
        .map(|e| e.level)
        .collect();
    assert!(levels.windows(2).any(|w| w == [true, false]));
}

#[test]
fn auxiliary_plls_require_valid_q() {
    // RM0390 §§6.3.23–24 forbid both reserved Q encodings even with a valid VCO.
    for (offset, enable) in [(0x84, 1 << 26), (0x88, 1 << 28)] {
        for q in 0..=15 {
            let mut r = Rcc::new(None);
            r.write(offset, q << 24, 15 << 24);
            r.write(0, enable | 1, !0);
            assert_eq!(r.read(0) & (enable << 1) != 0, q >= 2, "{offset:#x} Q={q}");
        }
    }
}

#[test]
fn invalid_pll_r_allows_pll_p_but_blocks_switch_to_r() {
    for divider in [0, 1] {
        let mut r = Rcc::new(None);
        r.write(4, 0x0801_6010 | divider << 28, !0);
        r.write(0, 1 << 24 | 1, !0);
        assert_ne!(r.read(0) & (1 << 25), 0);
        r.write(8, 2, !0);
        assert_eq!(r.read(8) >> 2 & 3, 2);
        assert_eq!(r.clocks().sysclk_hz, 96_000_000);
        r.write(8, 3, !0);
        assert_eq!(r.read(8) >> 2 & 3, 2);
        assert_eq!(r.clocks().sysclk_hz, 96_000_000);
    }
}

#[test]
fn exception_entry_and_return_set_wfe_event_register() {
    let mut s = boot(None, 0xdf00);
    s.bus_mut().load_flash(0x42, &[0x20, 0xbf, 0x20, 0xbf]);
    s.bus_mut()
        .load_flash(11 * 4, &0x0800_0081u32.to_le_bytes());
    s.bus_mut().load_flash(0x80, &[0x20, 0xbf, 0x70, 0x47]);
    assert!(s.step_one());
    assert!(s.event_register());
    assert!(s.step_one());
    assert!(!s.is_sleeping());
    assert!(!s.event_register());
    assert!(s.step_one());
    assert!(s.event_register());
    assert!(s.step_one());
    assert!(!s.is_sleeping());
    assert!(!s.event_register());
    assert!(s.step_one());
    assert!(s.is_sleeping());
}

#[test]
fn fs_core_and_fifo_gate() {
    let mut s = boot(None, 0xe7fe);
    assert_eq!(s.cpu_read32(0x5000_003c), Ok(0));
    s.cpu_write32(RCC + 0x34, 128).unwrap();
    assert_eq!(s.cpu_read32(0x5000_003c), Ok(0x2000));
    s.cpu_write32(0x5000_0114, 16 << 16 | 256).unwrap();
    s.cpu_write32(0x5000_6000, 42).unwrap();
    assert_eq!(s.cpu_read32(0x5000_09b8), Ok(15));
}

// RM0390 §§16.4, 18.4–5, 19.4 and interrupt vector table.
#[test]
fn additional_timer_update_irqs_and_reset_lines() {
    for (base, gate, bit, irq) in [
        (0x40001000, 0x40, 4, 54),
        (0x40001400, 0x40, 5, 55),
        (0x40010400, 0x44, 1, 44),
        (0x40001800, 0x40, 6, 43),
        (0x40001c00, 0x40, 7, 44),
        (0x40002000, 0x40, 8, 45),
    ] {
        let mut s = boot(None, 0xe7fe);
        for (a, v) in [
            (RCC + gate, 1 << bit),
            (base + 44, 9),
            (base + 12, 1),
            (base, 1),
        ] {
            s.cpu_write32(a, v).unwrap();
        }
        s.run_until(Tick(9));
        assert!(!s.bus().tim_irq(irq));
        s.run_until(Tick(10));
        assert!(s.bus().tim_irq(irq), "{base:#x} {:?}", s.halt_reason());
        s.cpu_write32(RCC + gate - 32, 1 << bit).unwrap();
        assert!(!s.bus().tim_irq(irq));
        s.cpu_write32(RCC + gate - 32, 0).unwrap();
        assert_eq!(s.cpu_read32(base), Ok(0));
    }
}

// RM0390 tables 108 and 112. ITR1 on TIM2 and ITR3 on TIM4/5 consume TIM8.
#[test]
fn tim8_update_clocks_three_slaves() {
    let mut s = boot(None, 0xe7fe);
    s.cpu_write32(RCC + 0x40, 13).unwrap();
    s.cpu_write32(RCC + 0x44, 2).unwrap();
    for (base, ts) in [(0x40000000, 1), (0x40000800, 3), (0x40000c00, 3)] {
        s.cpu_write32(base + 44, 99).unwrap();
        s.cpu_write32(base + 8, ts << 4 | 7).unwrap();
        s.cpu_write32(base, 1).unwrap();
    }
    s.cpu_write32(0x40010404, 32).unwrap();
    s.cpu_write32(0x40010414, 1).unwrap();
    for base in [0x40000000, 0x40000800, 0x40000c00] {
        assert_eq!(s.cpu_read32(base + 36), Ok(1));
    }
}

// RM0390 ADC_CR2.EXTSEL 1110 selects TIM8_TRGO.
#[test]
fn tim8_trgo_starts_adc() {
    let mut s = boot(None, 0xe7fe);
    for (a, v) in [
        (RCC + 0x44, 258),
        (0x40010404, 32),
        (0x40012008, 0x1e000001),
        (0x40010414, 1),
    ] {
        s.cpu_write32(a, v).unwrap();
    }
    s.run_until(Tick(100));
    assert_eq!(
        s.cpu_read32(0x40012000).unwrap() & 2,
        2,
        "{:?}",
        s.halt_reason()
    );
}

// STM32F446xx table 74, STM32F411xC/E table 65. VDDA = 3.3 V.
#[test]
fn adc_clock_limit_at_apb2_div_two() {
    for (mhz, over) in [(144, false), (146, true)] {
        let mut s = clock(false, mhz, 3, true, 5);
        s.cpu_write32(RCC + 0x44, 1 << 8).unwrap();
        s.cpu_write32(0x40012008, 1).unwrap();
        assert_eq!(s.bus().has_op_limits() || s.is_halted(), over);
    }
}

// RM0390 §17.4.19. Live ITR1 remapping disconnects TIM8 even without USB traffic.
#[test]
fn tim2_itr1_remap_disconnects_and_restores_tim8() {
    let mut s = boot(None, 0xe7fe);
    s.cpu_write32(RCC + 0x40, 1).unwrap();
    s.cpu_write32(RCC + 0x44, 2).unwrap();
    s.cpu_write32(0x40010404, 32).unwrap();
    s.cpu_write32(0x4000002c, 99).unwrap();
    s.cpu_write32(0x40000008, 0x17).unwrap();
    s.cpu_write32(0x40000000, 1).unwrap();
    for (sel, count) in [(0, 1), (2, 1), (3, 1), (0, 2)] {
        s.cpu_write32(0x40000050, sel << 10).unwrap();
        s.cpu_write32(0x40010414, 1).unwrap();
        assert_eq!(s.cpu_read32(0x40000024), Ok(count));
    }
}

// RM0390 §17.3.3 and STM32_open_pin_data STM32F446RE. AF1 shares TIM2_CH1 and ETR.
#[test]
fn tim2_external_clock_on_every_etr_pad() {
    let mut count = 0;
    for &(pad, af, signals) in Chip::PIN_SIGNALS {
        if !signals.contains(&"TIM2_ETR") {
            continue;
        }
        count += 1;
        let mut s = boot(None, 0xe7fe);
        let port = if pad < 16 { A } else { B };
        let pin = usize::from(pad % 16);
        let gpio = 0x40020000 + u32::from(pad / 16) * 1024;
        for (a, v) in [
            (RCC + 0x30, 3),
            (RCC + 0x40, 1),
            (
                gpio + 32 + (pin as u32 / 8) * 4,
                u32::from(af) << (pin % 8 * 4),
            ),
            (gpio, 2 << (pin * 2)),
            (0x4000002c, 99),
            (0x40000008, 1 << 14),
            (0x40000000, 1),
        ] {
            s.cpu_write32(a, v).unwrap();
        }
        for high in [false, true, false, true] {
            s.bus_mut().gpio_mut(port).set_external(pin, Some(high));
        }
        assert_eq!(s.cpu_read32(0x40000024), Ok(2), "pad {pad}");
    }
    assert_eq!(count, 4);
}

// RM0383 §14.5.11 and RM0390 §18.5.11. Only F446 selects SPDIFRX on 01.
#[test]
fn tim11_gpio_aliases_and_inactive_spdif() {
    fn check<C: F4Chip>(spdif: bool) {
        for option in [0, 1, 3] {
            let mut s = mimop_stm32f4::system::Stm32f4System::<C>::new(None);
            let base = TimId::Eleven.base();
            for (a, v) in [
                (RCC + 0x30, 2),
                (RCC + 0x44, 1 << 18),
                (0x40020424, 3 << 4),
                (0x40020400, 2 << 18),
                (base + 0x50, option),
                (base + 0x18, 1),
                (base + 0x20, 1),
                (base, 1),
            ] {
                s.cpu_write32(a, v).unwrap();
            }
            for level in [false, true] {
                s.bus_mut().gpio_mut(B).set_external(9, Some(level));
            }
            assert_eq!(
                s.cpu_read32(base + 0x10).unwrap() & 2 != 0,
                !(spdif && option == 1)
            );
        }
    }
    check::<mimop_stm32f4::f411::Stm32f411>(false);
    check::<Chip>(true);
}

// DS10314 table 9 and DS10693 table 10, as exported by STM32_open_pin_data.
#[test]
fn timer_channels_match_st_pin_data() {
    fn check<C: F4Chip>() {
        use mimop_stm32f4::gpio::PortId;
        let numbers = [1, 2, 3, 4, 5, 9, 10, 11, 6, 7, 8, 12, 13, 14];
        for &(pad, af, signals) in C::PIN_SIGNALS {
            for &name in signals {
                if !name.starts_with("TIM") || !name.contains("_CH") {
                    continue;
                }
                let (id, ch) = C::timer_route(
                    PortId::ALL[usize::from(pad / 16)],
                    usize::from(pad % 16),
                    af.into(),
                )
                .unwrap_or_else(|| panic!("{name} on {pad} AF{af}"));
                let suffix = if ch >= 4 { "N" } else { "" };
                assert_eq!(
                    name,
                    format!("TIM{}_CH{}{suffix}", numbers[id.index()], ch % 4 + 1)
                );
            }
        }
    }
    check::<mimop_stm32f4::f411::Stm32f411>();
    check::<Chip>();
}

#[test]
fn additional_adc_dma_routes() {
    // RM0390 Table 29 and §13. ADC2 and ADC3 share the prescaler and status.
    for (unit, stream) in [(1, 2), (1, 3), (2, 0), (2, 1)] {
        let mut s = boot(None, 0xe7fe);
        let adc = 0x40012000 + 256 * unit;
        let d = 0x40026410 + 24 * stream;
        s.bus_mut().set_analog_input(0, Some(1650));
        for (a, v) in [
            (RCC + 0x30, 1 << 22),
            (RCC + 0x44, 1 << (8 + unit)),
            (0x40012304, 1 << 16),
            (d + 4, 1),
            (d + 8, adc + 76),
            (d + 12, 0x20000000),
            (d, unit << 25 | 0x2801),
            (adc + 8, 0x101),
            (adc + 8, 0x40000101),
        ] {
            s.cpu_write32(a, v).unwrap();
        }
        s.run_until(Tick(10));
        let mut restored = boot(None, 0xe7fe);
        restored.restore_state(&s.save_state().unwrap()).unwrap();
        for _ in 0..100 {
            s.step_one();
        }
        restored.run_until(s.current_tick());
        for sys in [&mut s, &mut restored] {
            assert_eq!(sys.cpu_read32(0x20000000), Ok(2048));
            assert_eq!(sys.cpu_read32(d + 4), Ok(0));
            assert_eq!(
                sys.cpu_read32(0x40012300).unwrap() >> (8 * unit) & 63,
                sys.cpu_read32(adc).unwrap()
            );
        }
        assert_eq!(s.save_state().unwrap(), restored.save_state().unwrap());
    }
}
