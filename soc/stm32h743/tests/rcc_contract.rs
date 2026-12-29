mod common;
use common::*;
#[test]
fn oscillators() {
    let mut b = Bus::new(None, false);
    assert_eq!(b.rcc().clocks().cpu_hz, 64_000_000);
    assert_eq!(r(&mut b, R) & 0xc025, 0xc025);
    w(&mut b, R, 0x10019);
    w(&mut b, R + 16, 2);
    assert_eq!(r(&mut b, R) & 0x20000, 0);
    assert_eq!(r(&mut b, R + 16) & 56, 0);
    assert_eq!(b.rcc().clocks().cpu_hz, 8_000_000);
    w(&mut b, R, 129);
    w(&mut b, R + 16, 1);
    assert_eq!(b.rcc().clocks().cpu_hz, 4_000_000);
    assert_eq!(b.take_unsupported(), None);
}
#[test]
fn four_domains() {
    let mut b = bus();
    pll(&mut b);
    w(&mut b, R, 0x1050001);
    assert_eq!(r(&mut b, R) & 0x2020000, 0x2020000);
    w(&mut b, R + 16, 3);
    assert_eq!(r(&mut b, R + 16) & 63, 27);
    let c = b.rcc().clocks();
    assert_eq!(
        [
            c.sys_hz, c.cpu_hz, c.hclk_hz, c.pclk1_hz, c.pclk2_hz, c.pclk3_hz, c.pclk4_hz
        ],
        [400, 400, 200, 100, 100, 200, 200].map(|x| x * 1_000_000)
    );
    assert_eq!(b.take_unsupported(), None);
    w(&mut b, R + 24, 0x840);
    w(&mut b, R + 32, 0x50);
    let c = b.rcc().clocks();
    assert_eq!(
        (c.cpu_hz, c.pclk3_hz, c.pclk4_hz),
        (200000000, 100000000, 50000000)
    );
    w(&mut b, R + 24, 0);
    op_limit(&mut b, "HCLK");
}
#[test]
fn illegal_pll() {
    for (o, v, msg) in [
        (0x28, 2, "DIVM1"),
        (0x2c, 0x1000c, "RGE"),
        (0x2c, 0x10006, "VCO"),
        (0x30, 399 | (2 << 9), "DIVP1"),
    ] {
        let mut b = bus();
        pll(&mut b);
        w(&mut b, R + o, v);
        w(&mut b, R, 0x1050001);
        halt(&mut b, msg);
    }
    let mut b = bus();
    w(&mut b, R + 0x28, 0);
    w(&mut b, R, 1 << 26);
    halt(&mut b, "DIVM2");
}
#[test]
fn mux_validation_at_enable() {
    let mut b = bus();
    w(&mut b, R + 0x54, 2);
    assert_eq!(b.take_unsupported(), None);
    w(&mut b, R + 0xe8, 1 << 18);
    halt(&mut b, "USART234578SEL");
}

#[test]
fn voltage_limits_at_switch() {
    for (scale, n) in [(1, 400), (2, 300), (3, 200)] {
        for extra in [0, 1] {
            let mut b = bus();
            pll(&mut b);
            w(&mut b, P + 24, (4 - scale) << 14);
            w(&mut b, R + 48, (n + extra - 1) | 512);
            w(&mut b, R, 0x1050001);
            assert_eq!(b.take_unsupported(), None);
            w(&mut b, R + 16, 3);
            if extra == 0 {
                assert_eq!(b.take_unsupported(), None)
            } else {
                op_limit(&mut b, "CPU")
            }
        }
    }
}
#[test]
fn aliases_and_byte_lanes() {
    let mut b = bus();
    b.write8(&(), R + 7, 0xff).unwrap();
    assert_eq!(r(&mut b, R + 4), 0x7f000000);
    assert_eq!(r(&mut b, R + 12), 0x2000_0000);
    b.write8(&(), R + 15, 0xff).unwrap();
    assert_eq!(r(&mut b, R + 12), 0x3f000000);
    for (i, bit) in [1, 1, 1, 1, 8, 1, 2, 1, 2].into_iter().enumerate() {
        for start in [0xd4, 0xfc] {
            let a = R + start + i as u32 * 4;
            w(&mut b, a, bit);
            assert_eq!(r(&mut b, a + 0x60), bit);
            w(&mut b, a + 0x60, 0);
            assert_eq!(r(&mut b, a), 0);
        }
    }
    assert_eq!(b.take_unsupported(), None);
}

#[test]
fn pll_waits_for_the_requested_external_oscillator() {
    let mut b = bus();
    pll(&mut b);
    w(&mut b, R, 0x1040001);
    w(&mut b, R + 16, 3);
    assert_eq!(r(&mut b, R) & 0x2020000, 0);
    assert_eq!(r(&mut b, R + 16) & 56, 0);
    w(&mut b, R, 0x1050001);
    assert_eq!(r(&mut b, R + 16) & 56, 24);
    assert_eq!(b.take_unsupported(), None);
}

#[test]
fn backup_domain_protection_and_reset() {
    let mut b = bus();
    let bd = R + 0x70;
    w(&mut b, bd, 0x8101);
    assert_eq!(r(&mut b, bd), 0);
    w(&mut b, P, 1 << 8);
    w(&mut b, bd, 0x8101);
    assert_eq!(r(&mut b, bd), 0x8101);
    assert_eq!(b.take_unsupported(), None);
    let mut b = bus().with_lse(32_768);
    w(&mut b, P, 1 << 8);
    w(&mut b, bd, 0x8101);
    assert_eq!(r(&mut b, bd), 0x8103);
    w(&mut b, bd, 0x8201);
    assert_eq!(r(&mut b, bd), 0x8103);
    w(&mut b, P, 0);
    w(&mut b, bd, 1 << 16);
    assert_eq!(r(&mut b, bd), 0x8103);
    w(&mut b, P, 1 << 8);
    w(&mut b, bd, 0x18101);
    assert_eq!(r(&mut b, bd), 1 << 16);
    w(&mut b, bd, 0);
    assert_eq!(r(&mut b, bd), 0);
    assert_eq!(b.take_unsupported(), None);
}

#[test]
fn internal_oscillator_ready_follows_enable() {
    let mut b = bus();
    for (addr, bit) in [(R + 0x74, 1), (R, 1 << 12)] {
        w(&mut b, addr, bit);
        assert_eq!(r(&mut b, addr) & (3 * bit), 3 * bit);
        w(&mut b, addr, 2 * bit);
        assert_eq!(r(&mut b, addr) & (3 * bit), 0);
    }
    assert_eq!(b.take_unsupported(), None);
}

#[test]
fn reset_causes_are_sticky_until_rmvf() {
    let mut b = bus();
    assert_eq!(r(&mut b, R + 0xd0), 0xfa0000);
    w(&mut b, R + 0x130, 1 << 16);
    assert_eq!(r(&mut b, R + 0xd0), 0);
    let mut s = program(&[0xe7fe]);
    s.cpu_write32(R + 0xd0, 1 << 16).unwrap();
    s.cpu_write32(P, 256).unwrap();
    s.cpu_write32(R + 0x70, 0x8200).unwrap();
    s.cpu_write32(0xe000ed0c, 0x05fa0004).unwrap();
    assert!(s.step_one());
    assert_eq!(s.cpu_read32(R + 0xd0), Ok(0x1420000));
    assert_eq!(s.cpu_read32(R + 0x70), Ok(0x8200));
    assert_eq!(s.cpu_read32(P).unwrap() & 256, 0);
    s.reset().unwrap();
    assert_eq!(s.cpu_read32(R + 0xd0), Ok(0x1420000));
}

/// The write of the flash loader that probe-rs takes from ST's CMSIS pack.
#[test]
fn second_core_flash_clock_enable_is_ignored() {
    let mut b = bus();
    w(&mut b, R + 0x194, 1 << 8);
    assert_eq!(r(&mut b, R + 0x194), 0);
    assert_eq!(b.take_unsupported(), None);
    assert!(b.write32(&(), R + 0x198, 1).is_err());
}

#[test]
fn freeze_configuration_storage() {
    let mut b = bus();
    for (offset, mask) in [(0x4c, 0x30010033), (0x50, 0xb13771c7), (0x58, 0x77e3ff07)] {
        w(&mut b, R + offset, u32::MAX);
        assert_eq!(r(&mut b, R + offset), mask);
    }
    w(&mut b, P, 0x64000);
    assert_eq!(r(&mut b, P), 0xf0064000);
    w(&mut b, P + 12, 0x3000002);
    assert_eq!(r(&mut b, P + 12) & 0x3000000, 0x3000000);
    w(&mut b, P + 24, 0xc000);
    assert_eq!(r(&mut b, P + 4), 0xe000);
    assert_eq!(b.take_unsupported(), None);
}

#[test]
fn lse_security_and_rtc_are_outside_the_clock_model() {
    let mut b = bus().with_lse(32_768);
    w(&mut b, P, 1 << 8);
    w(&mut b, R + 0x70, 0x8101);
    assert!(b.read32(&(), 0x5800_4000).is_err());
    w(&mut b, R + 0x70, 0x8121);
    halt(&mut b, "RCC_BDCR.LSECSSON");
}

#[test]
fn pll_range_selects_vco_at_shared_endpoint() {
    // 2 MHz reference and 400 MHz VCO are in both numeric ranges.
    for cfg in [0, 2, 4, 6] {
        let mut b = bus();
        pll(&mut b);
        w(&mut b, R + 0x30, 199 | (1 << 9));
        w(&mut b, R + 0x2c, 0x70000 | cfg);
        w(&mut b, R, 0x1050001);
        if matches!(cfg, 2 | 4) {
            assert_eq!(b.take_unsupported(), None);
        } else {
            halt(&mut b, "VCOSEL");
        }
    }
}

#[test]
fn fractional_edge_and_pll_kernel_clocks() {
    use mimop_stm32h743::usart::UsartId::Usart3;
    for i in 0..3 {
        let mut b = bus();
        pll(&mut b);
        let cfg = 0x1ff0000 | (4 << (4 * i));
        let en = 1 << (4 * i);
        w(&mut b, R + 40, 2 | (4 << (4 + 8 * i)));
        w(&mut b, R + 44, cfg);
        w(&mut b, R + 48 + i * 8, 199 | 512 | (3 << 16));
        w(&mut b, R + 52 + i * 8, 4096 << 3);
        w(&mut b, R + 44, cfg | en);
        let on = 1 << (24 + 2 * i);
        w(&mut b, R, on | 0x50001);
        assert_eq!(r(&mut b, R) & (on * 3), on * 3);
        if i == 0 {
            w(&mut b, R + 16, 3);
        } else {
            w(&mut b, R + 84, i);
            w(&mut b, R + 0xe8, 1 << 18);
        }
        let rate = |b: &Bus| {
            if i == 0 {
                b.rcc().clocks().sys_hz
            } else {
                b.rcc().usart_hz(Usart3).unwrap() * 2
            }
        };
        assert_eq!(rate(&b), 200_500_000);
        w(&mut b, R + 52 + i * 8, 2048 << 3);
        assert_eq!(rate(&b), 200_500_000);
        w(&mut b, R + 44, cfg);
        assert_eq!(rate(&b), 200_500_000);
        w(&mut b, R + 44, cfg | en);
        assert_eq!(rate(&b), 200_250_000);
        w(&mut b, R, on | 0x40001);
        assert_ne!(r(&mut b, R) & 0x10000, 0);
        assert_eq!(b.take_unsupported(), None);
        w(&mut b, R + 48 + i * 8, 100);
        halt(&mut b, "running");
    }
}

#[test]
fn protected_pll_fields() {
    for (offset, bit) in [
        (40, 1),
        (40, 16),
        (44, 2),
        (44, 4),
        (44, 1 << 16),
        (48, 512),
    ] {
        let mut b = bus();
        pll(&mut b);
        w(&mut b, R, 0x1050001);
        let v = r(&mut b, R + offset);
        w(&mut b, R + offset, v ^ bit);
        if offset == 40 {
            assert_eq!(b.take_unsupported(), None);
            assert_eq!(r(&mut b, R + offset), v);
        } else {
            halt(&mut b, "running");
        }
    }
}

#[test]
fn concurrent_plls_and_exact_independent_ratios() {
    use mimop_stm32h743::{
        rcc::Output,
        usart::UsartId::{Usart1, Usart3},
    };
    let mut b = bus().with_lse(32768);
    pll(&mut b);
    w(&mut b, R + 40, 0x404042);
    for i in 0..3 {
        w(&mut b, R + 48 + 8 * i, 199 | 512 | (2 << 16) | (4 << 24));
        w(&mut b, R + 52 + 8 * i, (i + 1) << 3);
    }
    w(&mut b, R + 44, 0x1ff0555);
    w(&mut b, R, 0x15050001);
    w(&mut b, R + 16, 3);
    w(&mut b, R + 84, 1 | (2 << 3));
    w(&mut b, R + 232, 1 << 18);
    w(&mut b, R + 240, 1 << 4);
    for (id, n) in [(Usart3, 2u128), (Usart1, 3)] {
        let (cpu, kernel) = b.rcc().usart_ratio(id).unwrap().unwrap();
        assert_eq!(
            cpu as u128 * 2 * (200 * 8192 + n),
            kernel as u128 * 3 * (200 * 8192 + 1)
        );
    }
    for i in 1..=3 {
        for (output, d) in [(Output::P, 2), (Output::Q, 3), (Output::R, 5)] {
            let (num, den) = b.rcc().pll_output(i, output).unwrap();
            assert_eq!(num * 8192 * d, den * 2_000_000 * (200 * 8192 + i as u64));
        }
    }
    w(&mut b, P, 256);
    w(&mut b, R + 112, 1);
    w(&mut b, R + 84, 5);
    assert_eq!(b.rcc().usart_hz(Usart3), Ok(32768));
    w(&mut b, R, 0x15000001);
    assert_eq!(r(&mut b, R) & 0x2a020000, 0x2a020000);
    assert_eq!(b.take_unsupported(), None);
}

#[test]
fn disabled_outputs_are_checked_at_use() {
    use mimop_stm32h743::rcc::Output;
    let mut b = bus();
    pll(&mut b);
    w(&mut b, R + 40, 0x4042);
    w(&mut b, R + 44, 0x44);
    w(&mut b, R + 56, 199);
    w(&mut b, R, 0x5050001);
    assert_eq!(r(&mut b, R) & 0xa000000, 0xa000000);
    assert_eq!(b.rcc().pll_output(2, Output::Q), None);
    w(&mut b, R + 84, 1);
    assert_eq!(b.take_unsupported(), None);
    w(&mut b, R + 232, 1 << 18);
    halt(&mut b, "USART234578SEL");
    w(&mut b, R + 16, 3);
    halt(&mut b, "PLL1P");
}

#[test]
fn saved_pll_distinguishes_latched_and_staged_fraction() {
    use mimop_core::state::SaveState;
    use mimop_stm32h743::rcc::Output;
    let mut s = program(&[0xe7fe]);
    // HSI / 32 gives a 2 MHz reference for PLL3.
    for (offset, value) in [
        (40, 32 << 20),
        (44, 0x1ff0400),
        (64, 199 | 512),
        (68, 4096 << 3),
        (44, 0x1ff0500),
        (0, 0x10000001),
        (68, 2048 << 3),
    ] {
        s.cpu_write32(R + offset, value).unwrap();
    }
    let mut restored = program(&[0xe7fe]);
    restored.restore_state(&s.save_state().unwrap()).unwrap();
    assert_eq!(restored.cpu_read32(R + 68), Ok(2048 << 3));
    assert_eq!(
        restored.bus().rcc().pll_output(3, Output::P),
        Some((200500000, 1))
    );
    restored.cpu_write32(R + 44, 0x1ff0400).unwrap();
    restored.cpu_write32(R + 44, 0x1ff0500).unwrap();
    assert_eq!(
        restored.bus().rcc().pll_output(3, Output::P),
        Some((200250000, 1))
    );
    restored.cpu_write32(R, 1).unwrap();
    restored.cpu_write32(R + 44, 0x1ff0400).unwrap();
    restored.cpu_write32(R, 0x10000001).unwrap();
    assert_eq!(
        restored.bus().rcc().pll_output(3, Output::P),
        Some((200000000, 1))
    );
}

#[test]
fn pllckselr_protects_only_live_fields() {
    let mut b = bus();
    pll(&mut b);
    let sel = R + 0x28;
    let active = r(&mut b, sel) & 0x3f3;
    w(&mut b, sel, active | (3 << 12) | (4 << 20));
    w(&mut b, R, 0x1050001);
    // Embassy 0.6 disable_pll writes the entire register for an unused PLL.
    w(&mut b, sel, 0);
    assert_eq!(b.take_unsupported(), None);
    assert_eq!(r(&mut b, sel), active);
    w(&mut b, R + 16, 3);
    assert_eq!(b.rcc().clocks().sys_hz, 400_000_000);
}

#[test]
fn adc_sources_and_gates() {
    use mimop_stm32h743::adc::Block::*;
    let mut b = bus();
    for (block, en, bit) in [(Adc12, 0xd8, 5), (Adc3, 0xe0, 24)] {
        assert_eq!(b.rcc().adc_sclk(block), None);
        w(&mut b, R + en, 1 << bit);
        for sel in 0..4 {
            w(&mut b, R + 0x58, sel << 16);
            assert_eq!(
                b.rcc().adc_ratio(block),
                match sel {
                    0 | 1 => Ok(None),
                    2 => Ok(Some((1, 1))),
                    _ => Err("reserved RCC_D3CCIPR.ADCSEL"),
                }
            );
        }
        assert_eq!(b.rcc().adc_sclk(block), Some((1, 1)));
        w(&mut b, R + 24, 9); // HPRE /4 still selects sys_ck /2
        assert_eq!(b.rcc().adc_sclk(block), Some((2, 1)));
        // D1CPRE /2 and HPRE /4 give equal CPU and ADC source rates.
        w(&mut b, R + 24, 0x809);
        assert_eq!(b.rcc().adc_sclk(block), Some((1, 1)));
        w(&mut b, R + 24, 0);
    }
}

#[test]
fn adc_pll_outputs() {
    use mimop_stm32h743::adc::Block::Adc12;
    let mut b = bus();
    for (o, v) in [
        (0xd8, 32),
        (40, (32 << 12) | (32 << 20)),
        (44, 0x1ff0440),
        (56, 199 | (3 << 9)),
        (64, 199 | (7 << 24)),
        (0, 0x14000001),
    ] {
        w(&mut b, R + o, v)
    }
    assert_eq!(b.rcc().adc_ratio(Adc12), Ok(Some((16, 25))));
    w(&mut b, R + 0x58, 1 << 16);
    assert_eq!(b.rcc().adc_ratio(Adc12), Ok(Some((32, 25))));
    w(&mut b, R + 0x80, 32);
    assert_eq!(b.rcc().adc_ratio(Adc12), Ok(None));
}
