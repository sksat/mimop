use mimop::{bus::BusAccessor, time::Tick};
use mimop_stm32g071::{bus::Stm32g071Bus, dma_map, gpio::PortId};

#[test]
fn usart2_dma_tx_reaches_pa2_on_frame_end() {
    let mut b = Stm32g071Bus::new(None);
    b.write32(&(), 0x4002_1034, 1).unwrap();
    b.write32(&(), 0x4002_1038, 1).unwrap();
    b.write32(&(), 0x4002_103c, 1 << 17).unwrap();
    b.write32(&(), 0x5000_0000, 0xebff_ffef).unwrap();
    b.write32(&(), 0x5000_0020, 1 << 8).unwrap();
    b.write32(&(), 0x4000_440c, 16).unwrap();
    b.write32(&(), 0x4000_4408, 1 << 7).unwrap();
    b.write32(&(), 0x4000_4400, 1 | 1 << 3).unwrap();
    b.load_sram(0, b"AB");
    b.write32(&(), 0x4002_0800, dma_map::USART2_TX as u32)
        .unwrap();
    b.write32(&(), 0x4002_0010, 0x4000_4428).unwrap();
    b.write32(&(), 0x4002_0014, 0x2000_0000).unwrap();
    b.write32(&(), 0x4002_000c, 2).unwrap();
    b.write32(&(), 0x4002_0008, 1 | 1 << 4 | 1 << 7).unwrap();
    for tick in 1..500 {
        b.set_tick(Tick(tick));
    }
    let frames = b.take_tx_on_pin(PortId::A, 2);
    assert_eq!(
        frames.iter().map(|f| f.data as u8).collect::<Vec<_>>(),
        b"AB"
    );
    assert_eq!(
        frames.iter().map(|f| f.end.0).collect::<Vec<_>>(),
        vec![320, 480]
    );
}

#[test]
fn unsupported_request_selected_for_enabled_channel_halts() {
    let mut b = Stm32g071Bus::new(None);
    b.write32(&(), 0x4002_1038, 1).unwrap();
    b.write32(&(), 0x4002_0008, 1).unwrap();
    b.write32(&(), 0x4002_0800, 99).unwrap();
    assert!(b.halt_reason().unwrap().contains("DMAMUX request 99"));
}

#[test]
fn usart2_pa0_pa1_flow() {
    let mut b = Stm32g071Bus::new(None);
    b.write32(&(), 0x4002103c, 1 << 17).unwrap();
    {
        let mut p = b.gpio_mut(PortId::A);
        p.write(0, 10, !0);
        p.write(32, 0x11, !0);
    }
    b.write32(&(), 0x4000440c, 16).unwrap();
    b.write32(&(), 0x40004408, 0x700).unwrap();
    b.write32(&(), 0x40004400, 13).unwrap();
    b.set_external(PortId::A, 0, Some(true));
    assert!(b.usart[1].cts_irq());
    b.usart[1].push_rx(1, Tick(0));
    b.set_tick(Tick(160));
    assert_ne!(b.gpio_mut(PortId::A).pad_levels() & 2, 0);
    b.read32(&(), 0x40004424).unwrap();
    assert_eq!(b.gpio_mut(PortId::A).pad_levels() & 2, 0);
}

// RM0444 §33.5.6, figure 318 and §33.5.20. PA3 AF1 selects USART2_RX.
#[test]
fn rx_pad_at_unequal_rate() {
    let mut b = Stm32g071Bus::new(None);
    b.write32(&(), 0x4002_1034, 1).unwrap();
    b.write32(&(), 0x4002_103c, 1 << 17).unwrap();
    b.write32(&(), 0x5000_0000, 2 << 6).unwrap();
    b.write32(&(), 0x5000_0020, 1 << 12).unwrap();
    b.write32(&(), 0x4000_440c, 64).unwrap();
    b.write32(&(), 0x4000_4400, 5).unwrap();
    b.set_external(PortId::A, 3, Some(true));
    for slot in 0..10 {
        b.set_tick(Tick(64 + slot * 65));
        b.set_external(PortId::A, 3, Some((0x34a >> slot) & 1 != 0));
    }
    b.set_tick(Tick(720));
    assert_eq!(b.read32(&(), 0x4000_441c).unwrap() & 0x2f, 0x20);
    assert_eq!(b.read32(&(), 0x4000_4424).unwrap(), 0xa5);
}

// RM0444 §33.5.6. A snapshot between votes preserves the partial word.
#[test]
fn pad_deadlines_match_single_steps() {
    use mimop::state::SaveState;
    use mimop_stm32g071::system::Stm32g071System;
    let mut fast = Stm32g071System::new(None);
    let mut flash = [0; 66];
    flash[..4].copy_from_slice(&0x2000_1000u32.to_le_bytes());
    flash[4..8].copy_from_slice(&0x0800_0041u32.to_le_bytes());
    flash[64..].copy_from_slice(&0xe7feu16.to_le_bytes());
    fast.bus_mut().load_flash(0, &flash);
    fast.reset().unwrap();
    for (address, value) in [
        (0x4002_1034, 1),
        (0x4002_103c, 1 << 17),
        (0x5000_0000, 2 << 6),
        (0x5000_0020, 1 << 12),
        (0x4000_440c, 64),
        (0x4000_4400, 5),
    ] {
        fast.cpu_write32(address, value).unwrap();
    }
    let mut slow = fast.fork().unwrap();
    let mut seed = 12345u32;
    for frame in 0..8 {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        let byte = seed >> 24;
        let period = 63 + u64::from(seed % 3);
        for slot in 0..=10 {
            let at = Tick(64 + frame * 768 + slot * period);
            fast.run_until(at);
            while slow.current_tick() < at {
                slow.step_one();
            }
            assert_eq!(fast.current_tick(), slow.current_tick());
            let high = ((byte << 1 | 0x600) >> slot) & 1 != 0;
            for s in [&mut fast, &mut slow] {
                s.bus_mut().set_external(PortId::A, 3, Some(high));
            }
            if slot == 4 {
                let state = fast.save_state().unwrap();
                fast.restore_state(&state).unwrap();
            }
        }
        for s in [&mut fast, &mut slow] {
            assert_eq!(s.cpu_read32(0x4000_441c).unwrap() & 0x2f, 0x20);
            assert_eq!(s.cpu_read32(0x4000_4424).unwrap(), byte);
        }
    }
}

// RM0444 §33.5.14. PA0 NSS gates the clock on PA1, PA3 supplies RX.
#[test]
fn slave_uses_selected_nss_ck_and_rx() {
    let mut b = Stm32g071Bus::new(None);
    for (address, value) in [
        (0x4002_1034, 1),
        (0x4002_103c, 1 << 17),
        (0x5000_0000, 0xaa),
        (0x5000_0020, 0x1111),
        (0x4000_4404, 1),
        (0x4000_4400, 5),
    ] {
        b.write32(&(), address, value).unwrap();
    }
    for nss in [true, false] {
        b.set_external(PortId::A, 0, Some(nss));
        for i in 0..8 {
            b.set_external(PortId::A, 3, Some((0x93 >> i) & 1 != 0));
            for ck in [true, false] {
                b.set_external(PortId::A, 1, Some(ck));
            }
        }
        assert_eq!(b.read32(&(), 0x4000_441c).unwrap() & 32 != 0, !nss);
    }
    assert_eq!(b.read32(&(), 0x4000_4424).unwrap(), 0x93);
}

// RM0444 §33.5.6. Reapplying an undriven board input creates no falling edge.
#[test]
fn floating_rx_does_not_start_a_frame() {
    let mut b = Stm32g071Bus::new(None);
    for (address, value) in [
        (0x4002_1034, 1),
        (0x4002_103c, 1 << 17),
        (0x5000_0000, 2 << 6),
        (0x5000_0020, 1 << 12),
        (0x4000_440c, 16),
        (0x4000_4400, 5),
    ] {
        b.write32(&(), address, value).unwrap();
    }
    b.set_external(PortId::A, 3, None);
    b.set_tick(Tick(200));
    assert_eq!(b.read32(&(), 0x4000_441c).unwrap() & 0x2f, 0);
}

#[test]
fn exti_generator_issues_two_requests() {
    // RM0444 DMAMUX trigger inputs and RGxCR.GNBREQ.
    let mut b = Stm32g071Bus::new(None);
    b.load_sram(0, b"AB");
    b.write32(&(), 0x40021034, 1).unwrap();
    b.write32(&(), 0x50000000, 0).unwrap();
    for (a, v) in [
        (0x40021038, 1),
        (0x40020800, 1),
        (0x40020900, 0xb0000),
        (0x40020010, 0x20000000),
        (0x40020014, 0x20000004),
        (0x4002000c, 2),
        (0x40020008, 0xc1),
    ] {
        b.write32(&(), a, v).unwrap();
    }
    b.set_external(PortId::A, 0, Some(true));
    b.sample_exti_edges();
    for tick in 1..=2 {
        b.set_tick(Tick(tick));
    }
    assert_eq!(b.read32(&(), 0x20000004), Ok(0x4241));
}

#[test]
fn tim14_compare_drives_generator_without_pad() {
    // RM0444 Tables 56–57. Two falling edges from TIM14_OC, no alternate pin.
    let mut b = Stm32g071Bus::new(None);
    b.load_sram(0, b"AB");
    let t = 0x40002000;
    for (a, v) in [
        (0x40021038, 1),
        (0x40021040, 1 << 15),
        (0x40020800, 1),
        (0x40020900, 0x50000 | 22),
        (0x40020010, 0x20000000),
        (0x40020014, 0x20000004),
        (0x4002000c, 2),
        (0x40020008, 0xc1),
        (t + 44, 9),
        (t + 52, 4),
        (t + 24, 6 << 4),
        (t + 32, 1),
        (t + 20, 1),
        (t, 1),
    ] {
        b.write32(&(), a, v).unwrap();
    }
    for n in 1..=20 {
        b.set_tick(Tick(n));
    }
    assert_eq!(b.read32(&(), 0x20000004), Ok(0x4241));
}
