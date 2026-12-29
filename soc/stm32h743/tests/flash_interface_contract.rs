mod common;
use common::*;
#[test]
fn clock_change_and_acr_write() {
    for latency in [1, 2] {
        let mut b = bus();
        assert_eq!(r(&mut b, F), 0x37);
        pll(&mut b);
        w(&mut b, F, 0x20 | latency);
        assert_eq!(r(&mut b, F), 0x20 | latency);
        w(&mut b, R, 0x1050001);
        w(&mut b, R + 16, 3);
        if latency == 2 {
            assert_eq!(b.take_unsupported(), None);
            w(&mut b, F, 1);
        }
        op_limit(&mut b, "latency");
    }
}
#[test]
fn vos0_runs_at_200_mhz_with_two_wait_states() {
    let mut b = bus();
    pll(&mut b);
    w(&mut b, R + 0xf4, 2);
    w(&mut b, 0x5800_042c, 1);
    assert_eq!(b.pwr().vos(), 0);
    w(&mut b, F, 0x22);
    w(&mut b, R, 0x1050001);
    w(&mut b, R + 16, 3);
    assert_eq!(b.take_unsupported(), None);
    assert_eq!(b.rcc().clocks().hclk_hz, 200_000_000);
}
#[test]
fn locked_controls_ignore_requests() {
    let mut b = bus();
    for o in [12, 0x18, 0x10c] {
        let v = r(&mut b, F + o);
        w(&mut b, F + o, 128);
        assert_eq!(r(&mut b, F + o), v);
    }
    assert_eq!(b.take_unsupported(), None);
}

#[test]
fn inclusive_hclk_boundaries() {
    for (scale, ws, mhz) in [
        (3, 0, 45),
        (3, 1, 90),
        (2, 0, 55),
        (2, 1, 110),
        (1, 0, 70),
        (1, 1, 140),
    ] {
        for extra in [0, 1] {
            let mut b = Bus::new(Some(mhz * 1_000_000 + extra), true);
            w(&mut b, P + 12, 2);
            w(&mut b, P + 24, (4 - scale) << 14);
            w(&mut b, R, 0x50001);
            w(&mut b, R + 16, 2);
            w(&mut b, F, ws);
            if extra == 0 {
                assert_eq!(b.take_unsupported(), None)
            } else {
                op_limit(&mut b, "latency")
            }
        }
    }
}

#[test]
fn locked_factory_options() {
    let mut b = bus();
    for bank in [F, F + 0x100] {
        assert_eq!(r(&mut b, bank + 0x18), 1);
        for o in [0x1c, 0x20] {
            assert_eq!(r(&mut b, bank + o), 0x0006_aad0);
        }
        for o in [0x40, 0x44] {
            assert_eq!(r(&mut b, bank + o), 0x1ff0_0800);
        }
        for o in (0x24..=0x3c).step_by(4) {
            assert_eq!(
                r(&mut b, bank + o),
                match o {
                    0x24 => 0,
                    0x38 | 0x3c => 255,
                    _ => 0xfff,
                }
            );
        }
    }
}

// RM0433 §4.3.8 Table 17 requires more than the two wait states selected by
// hal_stm32 stm32h7xx_ll_utils.c LL_SetFlashLatency at VOS0 and 240 MHz.
#[test]
fn zephyr_nucleo_h743zi_flash_latency() {
    use mimop_core::board::OpLimitPolicy;
    use mimop_stm32h743::system::Stm32h743System;
    let kinds = ["FLASH_ACR latency below HCLK requirement"];
    for policy in [OpLimitPolicy::Warn, OpLimitPolicy::Strict] {
        let mut s = Stm32h743System::with_hse(Some(8_000_000), true);
        s.bus_mut().load_flash(0, &0x2000_5000u32.to_le_bytes());
        s.bus_mut().load_flash(4, &0x0800_0041u32.to_le_bytes());
        s.bus_mut().load_flash(0x40, &0xe7feu16.to_le_bytes());
        s.reset().unwrap();
        s.set_op_limit_policy(policy);
        for (addr, value) in [
            (P + 12, 2),
            (P + 24, 0xc000),
            (R + 0xf4, 2),
            (0x5800_042c, 1),
            (R, 0x50001),
            (R + 0x28, 0x22),
            (R + 0x2c, 0x70004),
            (R + 0x30, 239 | 1 << 9 | 1 << 16 | 1 << 24),
            (R, 0x1050001),
            (F, 0x32),
            (R + 24, 0x48),
            (R + 28, 0x440),
            (R + 32, 0x40),
            (R + 16, 3),
        ] {
            s.cpu_write32(addr, value).unwrap();
            if !s.step_one() {
                break;
            }
        }
        if policy == OpLimitPolicy::Strict {
            assert!(
                s.halt_reason()
                    .unwrap()
                    .starts_with(&format!("unsupported: {} at PC", kinds[0]))
            );
            continue;
        }
        assert!(s.step_one(), "{:?}", s.halt_reason());
        assert_eq!(s.bus().pwr().vos(), 0);
        assert_eq!(s.bus().rcc().clocks().hclk_hz, 240_000_000);
        let warnings = s.op_limit_warnings();
        assert_eq!(warnings.len(), kinds.len(), "{warnings:?}");
        for (warning, kind) in warnings.iter().zip(kinds) {
            assert!(
                warning.starts_with(&format!("operating condition: {kind} (")),
                "{warning}"
            );
        }
    }
}
