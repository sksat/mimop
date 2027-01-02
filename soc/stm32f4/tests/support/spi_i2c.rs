const RCC: u32 = 0x40023800;
const SPI: u32 = 0x40013000;
const PA: u32 = 0x40020000;
fn w(b: &mut Bus, a: u32, v: u32) {
    b.write32(&(), a, v).unwrap()
}
fn r(b: &mut Bus, a: u32) -> u32 {
    b.read32(&(), a).unwrap()
}
fn assert_clock_gates_irq(sys: &mut System, en: u32, bit: u32, irq: usize) {
    assert!(sys.scs().nvic.is_pending(irq), "{irq}");
    sys.scs_mut().nvic.clear_pending(irq);
    w(sys.bus_mut(), RCC + en, 0);
    sys.run_until(Tick(sys.current_tick().0 + 4));
    assert!(!sys.scs().nvic.is_pending(irq), "{irq}");
    w(sys.bus_mut(), RCC + en, 1 << bit);
    sys.run_until(Tick(sys.current_tick().0 + 4));
    assert!(sys.scs().nvic.is_pending(irq), "{irq}");
}
#[test]
fn gates_reset_and_irq() {
    let mut sys = System::new(None);
    sys.bus_mut()
        .load_flash(0, &[0, 0, 2, 32, 9, 0, 0, 8, 254, 231]);
    sys.reset().unwrap();
    for (i, (a, en, bit, irq)) in [
        (SPI, 68, 12, 35),
        (0x40003800, 64, 14, 36),
        (0x40003c00, 64, 15, 51),
        (0x40013400, 68, 13, 84),
        (0x40015000, 68, 20, 85),
        (0x40005400, 64, 21, 31),
        (0x40005800, 64, 22, 33),
        (0x40005c00, 64, 23, 72),
    ]
    .into_iter()
    .enumerate()
    {
        if i == SPI_COUNT && i == 4 {
            continue;
        }
        let b = sys.bus_mut();
        assert_eq!(r(b, a + 8), 0);
        w(b, RCC + en, 1 << bit);
        assert_eq!(r(b, a + 1020), 0);
        if i < 5 {
            assert_eq!(r(b, a + 8), 2);
            w(b, a + 28, 0xc06);
            assert_eq!(b.take_unsupported().is_some(), i != 3 || SPI_COUNT == 5);
            w(b, a + 28, 0);
            w(b, a, 0x354);
            w(b, a + 4, 128);
        } else {
            w(b, a + 36, 7);
            assert_eq!(r(b, a + 36), 7);
            w(b, a + 28, 1);
            w(b, a + 4, 0x310);
            w(b, a, 0x101);
        }
        sys.run_until(Tick(sys.current_tick().0 + 4));
        assert_clock_gates_irq(&mut sys, en, bit, irq);
        if i >= 5 {
            r(sys.bus_mut(), a + 20);
            w(sys.bus_mut(), a + 16, 0xa0);
            sys.run_until(Tick(sys.current_tick().0 + 21));
            assert_clock_gates_irq(&mut sys, en, bit, irq + 1);
        }
        let b = sys.bus_mut();
        w(b, RCC + en - 32, 1 << bit);
        w(b, a, 1);
        w(b, RCC + en - 32, 0);
        assert_eq!(r(b, a), 0);
        w(b, RCC + en, 0);
    }
}
#[test]
fn chip_select_and_clock() {
    let mut b = Bus::new(None);
    b.attach_spi_component(SpiId::One, SpiComponent::Loopback, Some((PortId::A, 4)));
    w(&mut b, RCC + 48, 1);
    w(&mut b, RCC + 68, 4096);
    w(&mut b, RCC + 8, 4 << 13);
    w(&mut b, PA + 20, 16);
    w(&mut b, PA, 256);
    assert!(!b.spi_port(SpiId::One).components()[0].selected);
    w(&mut b, PA + 24, 16 << 16);
    w(&mut b, SPI, 0xb54);
    b.write16(&(), SPI + 12, 0x4567).unwrap();
    b.set_now(Tick(255));
    assert_eq!(r(&mut b, SPI + 8) & 1, 0);
    b.set_now(Tick(256));
    w(&mut b, PA + 24, 16);
    assert_eq!(b.read16(&(), SPI + 12).unwrap(), 0x4567);
    w(&mut b, PA + 4, 16);
    assert!(!b.spi_port(SpiId::One).components()[0].selected);
    b.gpio_mut(PortId::A).set_external(4, Some(false));
    assert!(b.spi_port(SpiId::One).components()[0].selected);
    b.gpio_mut(PortId::A).set_external(4, Some(true));
    assert!(!b.spi_port(SpiId::One).components()[0].selected);
    w(&mut b, PA + 4, 0);
    b.gpio_mut(PortId::A).set_external(4, None);
    w(&mut b, RCC + 16, 1);
    assert!(!b.spi_port(SpiId::One).components()[0].selected);
}
#[test]
fn dma_routes() {
    let cases = [
        (0, 0, 1, 0, I2cId::One.base() + 16),
        (0, 1, 0, 1, I2cId::One.base() + 16),
        (0, 5, 1, 0, I2cId::One.base() + 16),
        (0, 6, 1, 1, I2cId::One.base() + 16),
        (0, 7, 1, 1, I2cId::One.base() + 16),
        (0, 2, 7, 0, I2cId::Two.base() + 16),
        (0, 3, 7, 0, I2cId::Two.base() + 16),
        (0, 7, 7, 1, I2cId::Two.base() + 16),
        (0, 1, 1, 0, I2cId::Three.base() + 16),
        (0, 2, 3, 0, I2cId::Three.base() + 16),
        (0, 4, 3, 1, I2cId::Three.base() + 16),
        (0, 5, 6, 1, I2cId::Three.base() + 16),
        (1, 0, 3, 0, SpiId::One.base() + 12),
        (1, 2, 2, 1, SpiId::One.base() + 12),
        (1, 2, 3, 0, SpiId::One.base() + 12),
        (1, 3, 3, 1, SpiId::One.base() + 12),
        (1, 5, 3, 1, SpiId::One.base() + 12),
        (0, 3, 3, 0, 0x4000340c),
        (0, 4, 2, 1, 0x4000340c),
        (0, 0, 3, 0, 0x4000400c),
        (0, 2, 2, 0, 0x4000400c),
        (0, 5, 2, 1, 0x4000400c),
        (0, 3, 0, 0, SpiId::Two.base() + 12),
        (0, 4, 0, 1, SpiId::Two.base() + 12),
        (0, 0, 0, 0, SpiId::Three.base() + 12),
        (0, 2, 0, 0, SpiId::Three.base() + 12),
        (0, 5, 0, 1, SpiId::Three.base() + 12),
        (0, 7, 0, 1, SpiId::Three.base() + 12),
        (1, 0, 4, 0, SpiId::Four.base() + 12),
        (1, 1, 4, 1, SpiId::Four.base() + 12),
        (1, 3, 5, 0, SpiId::Four.base() + 12),
        (1, 4, 4, 0, SpiId::Four.base() + 12),
        (1, 4, 5, 1, SpiId::Four.base() + 12),
        (1, 3, 2, 0, SpiId::Five.base() + 12),
        (1, 4, 2, 1, SpiId::Five.base() + 12),
        (1, 5, 5, 1, SpiId::Five.base() + 12),
        (1, 5, 7, 0, SpiId::Five.base() + 12),
        (1, 6, 7, 1, SpiId::Five.base() + 12),
    ];
    for c in 0..2 {
        for s in 0..8 {
            for h in 0..8 {
                for d in 0..3 {
                    if SPI_COUNT == 4 && c == 1 && d < 2 {
                        let addr = match (s, h) {
                            (1 | 3, 0) => Some(0x40015820),
                            (5, 0) | (4, 1) => Some(0x40015840),
                            (4, 3) => Some(0x40015c20),
                            (7, 0) | (6, 3) => Some(0x40015c40),
                            _ => None,
                        };
                        if addr.is_some() {
                            assert_eq!(Chip::dma_request_spi_i2c(c, s, h, d).map(|x| x.dr()), addr);
                            continue;
                        }
                    }
                    if SPI_COUNT == 4 && c == 0 && h == 0 && d == 0 && matches!(s, 1 | 6) {
                        assert_eq!(
                            Chip::dma_request_spi_i2c(c, s, h, d).map(|x| x.dr()),
                            Some(if s == 1 { 0x40004010 } else { 0x40004014 })
                        );
                        continue;
                    }
                    let expected = cases
                        .iter()
                        .find(|&&(a, b, e, f, _)| (a, b, e, f) == (c, s, h, d))
                        .map(|x| x.4)
                        .filter(|&dr| {
                            SPI_COUNT == 5
                                || !(matches!(dr, 0x4001500c | 0x4000340c | 0x4000400c)
                                    || matches!(
                                        (c, s, h),
                                        (0, 1, 0) | (0, 5, 6) | (1, 2, 2) | (1, 4, 4)
                                    ))
                        });
                    assert_eq!(
                        Chip::dma_request_spi_i2c(c, s, h, d).map(|x| x.dr()),
                        expected
                    );
                }
            }
        }
    }
}
#[test]
fn serial_request_and_peripheral_address_are_independent() {
    // RM0383 and RM0390 §9.3. A gated source holds its request low regardless of PAR.
    for (base, ch, address) in [(0x40026410, 3, SPI + 8), (0x40026010, 1, 0x40005810)] {
        let mut b = Bus::new(None);
        w(&mut b, RCC + 48, 0x600000);
        w(&mut b, base + 4, 4);
        w(&mut b, base + 8, address);
        w(&mut b, base + 12, 0x20000000);
        w(&mut b, base, ch << 25 | 1);
        assert_eq!(b.take_unsupported(), None);
        assert_eq!(r(&mut b, base) & 1, 1);
        assert_eq!(r(&mut b, base + 4), 4);
    }
}

#[test]
fn restore_during_frame_and_address() {
    use mimop::state::SaveState;
    let mut sys = System::new(None);
    sys.bus_mut()
        .load_flash(0, &[0, 0, 2, 32, 9, 0, 0, 8, 254, 231]);
    sys.reset().unwrap();
    sys.attach_spi_component(SpiId::One, SpiComponent::Loopback, None);
    sys.attach_i2c_component(I2cId::One, I2cComponent::register_file(0x50));
    let i = I2cId::One.base();
    let b = sys.bus_mut();
    w(b, RCC + 64, 1 << 21);
    w(b, RCC + 68, 1 << 12);
    w(b, i + 28, 8);
    w(b, i, 257);
    sys.run_until(Tick(16));
    let b = sys.bus_mut();
    assert_eq!(r(b, i + 20), 1);
    w(b, i + 16, 160);
    w(b, SPI, 0x354);
    w(b, SPI + 12, 123);
    sys.run_until(Tick(40));
    let mut copy = System::new(None);
    copy.restore_state(&sys.save_state().unwrap()).unwrap();
    assert!(sys.bus().next_event().is_some());
    assert_eq!(sys.bus().next_event(), copy.bus().next_event());
    for machine in [&mut sys, &mut copy] {
        machine.run_until(Tick(80));
        assert_eq!(r(machine.bus_mut(), SPI + 12), 123);
        machine.run_until(Tick(160));
        assert_eq!(r(machine.bus_mut(), i + 20), 2);
    }
    assert!(sys.save_state().unwrap() == copy.save_state().unwrap());
}

#[test]
fn tx_dma_waits_for_addr_clear_on_divided_apb1() {
    let mut bus = Bus::new(None);
    bus.attach_i2c_component(I2cId::One, I2cComponent::eeprom24(0x50, 256, 8, 1));
    let i = I2cId::One.base();
    w(&mut bus, RCC + 48, 1 << 21);
    w(&mut bus, RCC + 64, 1 << 21);
    w(&mut bus, RCC + 8, 4 << 10);
    w(&mut bus, 0x20000000, 0x5a02);
    let s = 0x40026010 + 6 * 24;
    w(&mut bus, s + 4, 2);
    w(&mut bus, s + 8, i + 16);
    w(&mut bus, s + 12, 0x20000000);
    w(&mut bus, s, 0x2000441);
    w(&mut bus, i + 28, 1);
    w(&mut bus, i + 4, 0x808);
    w(&mut bus, i, 257);
    bus.set_now(Tick(4));
    assert_eq!(r(&mut bus, i + 20), 1);
    w(&mut bus, i + 16, 160);
    bus.set_now(Tick(40));
    assert_eq!(r(&mut bus, i + 20), 2);
    assert_eq!(r(&mut bus, s + 4), 2);
    r(&mut bus, i + 24);
    assert_eq!(r(&mut bus, s + 4), 0);
    bus.set_now(Tick(112));
    let I2cComponent::Eeprom24 { memory, .. } = &bus.i2c_port(I2cId::One).components()[0] else {
        panic!()
    };
    assert_eq!(memory[2], 0xff);
    w(&mut bus, i, 1 | (1 << 9));
    bus.set_now(Tick(116));
    let I2cComponent::Eeprom24 { memory, .. } = &bus.i2c_port(I2cId::One).components()[0] else {
        panic!()
    };
    assert_eq!(memory[2], 0x5a);
    w(&mut bus, i, 3);
    assert_eq!(bus.take_unsupported(), None);
    assert_eq!(r(&mut bus, i), 3);
}

#[test]
fn warm_reset_keeps_devices_and_resolves_cs_again() {
    let mut sys = System::new(None);
    sys.bus_mut()
        .load_flash(0, &[0, 0, 2, 32, 9, 0, 0, 8, 254, 231]);
    sys.reset().unwrap();
    sys.attach_spi_component(
        SpiId::One,
        SpiComponent::register_file(),
        Some((PortId::B, 6)),
    );
    sys.attach_i2c_component(I2cId::Three, I2cComponent::register_file(0x50));
    let pb = PA + 0x400;
    let b = sys.bus_mut();
    w(b, RCC + 48, 2);
    w(b, RCC + 68, 1 << 12);
    w(b, pb, 1 << 12);
    w(b, SPI, 0x354);
    w(b, SPI + 12, 2);
    w(b, SPI + 12, 0xab);
    sys.run_until(Tick(128));
    w(sys.bus_mut(), pb + 20, 64);
    assert!(!sys.spi_port(SpiId::One).components()[0].selected);
    sys.reset().unwrap();
    let device = &sys.spi_port(SpiId::One).components()[0];
    assert_eq!(device.cs, Some(22));
    assert!(!device.selected);
    let SpiComponent::RegisterFile { regs, command } = &device.model else {
        panic!()
    };
    assert_eq!(regs[0][2], 0xab);
    assert!(command.is_none());
    assert_eq!(sys.i2c_port(I2cId::Three).components().len(), 1);
}

#[test]
fn gating_completes_only_the_active_spi_frame() {
    let mut bus = Bus::new(None);
    bus.attach_spi_component(SpiId::One, SpiComponent::Loopback, None);
    w(&mut bus, RCC + 68, 1 << 12);
    w(&mut bus, SPI, 0x354);
    w(&mut bus, SPI + 12, 1);
    w(&mut bus, SPI + 12, 2);
    bus.set_now(Tick(32));
    w(&mut bus, RCC + 68, 0);
    assert_eq!(bus.next_event(), Some(Tick(64)));
    bus.set_now(Tick(128));
    assert_eq!(bus.next_event(), None);
    assert_eq!(r(&mut bus, SPI + 12), 0);
    w(&mut bus, RCC + 68, 1 << 12);
    assert_eq!(r(&mut bus, SPI + 12), 1);
    assert_eq!(bus.next_event(), Some(Tick(192)));
    bus.set_now(Tick(192));
    assert_eq!(r(&mut bus, SPI + 12), 2);
}

#[test]
fn held_spi_irq_repends_until_disabled() {
    let mut sys = System::new(None);
    sys.bus_mut()
        .load_flash(0, &[0, 0, 2, 32, 9, 0, 0, 8, 254, 231]);
    sys.reset().unwrap();
    w(sys.bus_mut(), RCC + 68, 1 << 12);
    w(sys.bus_mut(), SPI, 0x354);
    w(sys.bus_mut(), SPI + 4, 128);
    for (tick, expected) in [(4, true), (8, true), (12, false)] {
        if !expected {
            w(sys.bus_mut(), SPI + 4, 0);
        }
        sys.cpu_write32(0xe000_e284, 1 << 3).unwrap();
        sys.run_until(Tick(tick));
        assert_eq!(sys.scs().nvic.is_pending(35), expected);
    }
}

#[test]
fn memory_access_preserves_in_flight_deadline() {
    let mut bus = Bus::new(None);
    bus.write32(&(), RCC + 68, 4096).unwrap();
    bus.write32(&(), 0x40013000, 0x344).unwrap();
    bus.write32(&(), 0x4001300c, 42).unwrap();
    let deadline = bus.next_event().unwrap();
    bus.load_flash(0, &[1, 2, 3, 4]);
    bus.load_sram(0, &[1, 2, 3, 4]);
    for base in [0, 0x08000000, 0x20000000] {
        assert_eq!(bus.read32(&(), base), Ok(0x04030201));
        assert_eq!(bus.read16(&(), base + 2), Ok(0x0403));
        assert!(bus.read32(&(), base + 2).is_err());
        assert_eq!(bus.next_event(), Some(deadline));
    }
}

#[test]
fn invalid_nor_capacity_leaves_target_unchanged() {
    use mimop::state::SaveState;
    let mut source = System::new(None);
    let mut model = SpiComponent::nor();
    let SpiComponent::Nor { flash, .. } = &mut model else {
        unreachable!()
    };
    flash.capacity = 0;
    source.attach_spi_component(SpiId::One, model, None);
    let bytes = source.save_state().unwrap();
    let mut target = System::new(None);
    let before = target.save_state().unwrap();
    assert!(matches!(
        target.restore_state(&bytes),
        Err(mimop::state::StateError::InvalidState(_))
    ));
    assert!(target.save_state().unwrap() == before);
}

#[test]
fn floating_cs_is_released_until_driven_low() {
    let mut b = Bus::new(None);
    w(&mut b, RCC + 48, 1);
    w(&mut b, PA, 0);
    b.attach_spi_component(SpiId::One, SpiComponent::Loopback, Some((PortId::A, 4)));
    assert!(!b.spi_port(SpiId::One).components()[0].selected);
    for (addr, value, selected) in [
        (PA, 1 << 8, true),
        (PA, 0, false),
        (PA + 12, 2 << 8, true),
        (PA, 3 << 8, false),
        (PA, 1 << 8, true),
    ] {
        w(&mut b, addr, value);
        assert_eq!(b.spi_port(SpiId::One).components()[0].selected, selected);
    }
}

#[test]
fn routed_spi_frame_boundary() {
    use PortId::{A, B};
    use mimop::{bus_component::BusSignal::*, state::RestoreState};
    for (pin, signal) in [(3, Sck), (4, Miso), (5, Mosi)] {
        assert_eq!(Chip::bus_af(B, pin, signal, 1), Some(5));
        assert_eq!(Chip::bus_af(B, pin, signal, 3), Some(6));
    }
    let mut b = Bus::new(None);
    w(&mut b, RCC + 48, 1);
    w(&mut b, RCC + 68, 4096);
    w(&mut b, PA, 0xa800);
    w(&mut b, PA + 32, 0x66600000);
    b.attach_spi_component_routed(
        SpiId::One,
        SpiComponent::Loopback,
        None,
        ((A, 5), Some((A, 7)), Some((A, 6))),
    );
    let linked = |b: &Bus| b.spi_port(SpiId::One).components()[0].links.sck;
    assert!(!linked(&b));
    w(&mut b, PA + 32, 0x55500000);
    assert!(linked(&b));
    b.rebuild_caches();
    assert!(linked(&b));
    w(&mut b, SPI, 0x354);
    w(&mut b, SPI + 12, 0xab);
    b.set_now(Tick(64));
    w(&mut b, PA, 0);
    assert!(!linked(&b));
    assert_eq!(r(&mut b, SPI + 12), 0xab);
    w(&mut b, PA, 0xa800);
    assert!(linked(&b));
    w(&mut b, RCC + 16, 1);
    assert!(!linked(&b));
}

#[test]
fn routed_i2c_restore_and_reset() {
    use mimop::state::SaveState;
    let mut sys = System::new(None);
    sys.bus_mut()
        .load_flash(0, &[0, 0, 2, 32, 9, 0, 0, 8, 254, 231]);
    sys.reset().unwrap();
    let pb = PA + 0x400;
    w(sys.bus_mut(), RCC + 48, 2);
    w(sys.bus_mut(), pb, 0xa0000);
    w(sys.bus_mut(), pb + 36, 0x44);
    sys.attach_i2c_component_routed(
        I2cId::One,
        I2cComponent::register_file(0x50),
        ((PortId::B, 8), (PortId::B, 9)),
    );
    let linked = |s: &System| s.i2c_port(I2cId::One).routes()[0].linked;
    assert!(linked(&sys));
    let saved = sys.save_state().unwrap();
    let mut restored = System::new(None);
    restored.restore_state(&saved).unwrap();
    assert!(linked(&restored));
    w(restored.bus_mut(), pb + 36, 0x45);
    assert!(!linked(&restored));
    w(restored.bus_mut(), pb + 36, 0x44);
    assert!(linked(&restored));
    restored.reset().unwrap();
    assert!(!linked(&restored));
}

// RM0383 §20.3 and RM0390 SPI functional description. PA5..7 to PB13..15.
#[test]
fn wired_slave() {
    let mut sys = System::new(None);
    sys.bus_mut()
        .load_flash(0, &[0, 0, 2, 32, 9, 0, 0, 8, 254, 231]);
    sys.reset().unwrap();
    let b = sys.bus_mut();
    let pb = PA + 1024;
    let slave = 0x40003800;
    b.wire_spi((1, [5, 7, 6]), (2, [29, 31, 30])).unwrap();
    for (a, v) in [
        (RCC + 48, 3),
        (RCC + 68, 4096),
        (RCC + 64, 1 << 14),
        (PA, 0xa800),
        (PA + 32, 0x55500000),
        (pb, 0xa8000000),
        (pb + 36, 0x55500000),
        (slave, 0x240),
        (slave + 12, 0x92),
        (SPI, 0x344),
        (SPI + 12, 0x13),
    ] {
        w(b, a, v);
    }
    sys.run_until(Tick(20));
    assert_eq!(r(sys.bus_mut(), SPI + 12), 0x92);
    assert_eq!(r(sys.bus_mut(), slave + 12), 0x13);
}

// RM0383 §20.3 and RM0390 SPI. Independent clocks may complete out of order.
#[test]
fn host_completion_order() {
    let mut sys = System::new(None);
    sys.bus_mut()
        .load_flash(0, &[0, 0, 2, 32, 9, 0, 0, 8, 254, 231]);
    sys.reset().unwrap();
    let request = |bus, hz| mimop::board_io::SpiTransfer {
        bus,
        hz,
        words: vec![1],
    };
    sys.bus_mut().spi_transfer(request(1, 1), 16).unwrap();
    sys.bus_mut().spi_transfer(request(2, 8), 16).unwrap();
    sys.run_until(Tick(40));
    sys.bus_mut().spi_transfer(request(2, 8), 16).unwrap();
    sys.run_until(Tick(160));
    for bus in [2, 2, 1] {
        let result = sys.bus_mut().take_spi_result().unwrap();
        assert_eq!(result.bus, bus);
        assert_eq!(result.words, [None]);
    }
    assert!(sys.bus_mut().take_spi_result().is_none());
}

// RM0383 §18.3 and RM0390 I2C slave receiver. PB6/7 to PB10/3.
#[test]
fn wired_i2c_dual_address() {
    let mut sys = System::new(None);
    sys.bus_mut()
        .load_flash(0, &[0, 0, 2, 32, 9, 0, 0, 8, 254, 231]);
    sys.reset().unwrap();
    let b = sys.bus_mut();
    let pb = PA + 1024;
    let m = I2cId::One.base();
    let s = I2cId::Two.base();
    b.wire_i2c((1, [22, 23]), (2, [26, 19])).unwrap();
    for (a, v) in [
        (RCC + 48, 2),
        (RCC + 64, 3 << 21),
        (pb, 2 << 6 | 2 << 12 | 2 << 14 | 2 << 20),
        (
            pb + 32,
            Chip::bus_af(PortId::B, 3, mimop::bus_component::BusSignal::Sda, 2).unwrap() << 12
                | 0x44 << 24,
        ),
        (pb + 36, 4 << 8),
        (s + 12, 0x51),
        (s, 0x401),
        (m + 28, 1),
        (m, 0x101),
    ] {
        w(b, a, v)
    }
    sys.run_until(Tick(2));
    assert_eq!(r(sys.bus_mut(), m + 20), 1);
    w(sys.bus_mut(), m + 16, 0x50);
    sys.run_until(Tick(20));
    let b = sys.bus_mut();
    assert_eq!(r(b, s + 20), 2);
    assert_eq!(r(b, s + 24), 0x82);
    assert_eq!(r(b, m + 20), 2);
    r(b, m + 24);
    w(b, m + 16, 0x42);
    w(b, m, 0x201);
    sys.run_until(Tick(40));
    assert_eq!(r(sys.bus_mut(), s + 20), 0x50);
    assert_eq!(r(sys.bus_mut(), s + 16), 0x42);
}

// RM0383 §18.3.9 and RM0390 I2C packet error checking.
#[test]
fn tx_dma_appends_pec_on_eot() {
    let mut bus = Bus::new(None);
    bus.attach_i2c_component(I2cId::One, I2cComponent::eeprom24(0x50, 256, 8, 1));
    let i = I2cId::One.base();
    w(&mut bus, RCC + 48, 1 << 21);
    w(&mut bus, RCC + 64, 1 << 21);
    w(&mut bus, RCC + 8, 4 << 10);
    w(&mut bus, 0x20000000, 0x5a02);
    let s = 0x40026010 + 6 * 24;
    w(&mut bus, s + 4, 2);
    w(&mut bus, s + 8, i + 16);
    w(&mut bus, s + 12, 0x20000000);
    w(&mut bus, s, 0x2000441);
    w(&mut bus, i + 28, 1);
    w(&mut bus, i + 4, 0x1808);
    w(&mut bus, i, 0x123);
    bus.set_now(Tick(4));
    assert_eq!(r(&mut bus, i + 20), 1);
    w(&mut bus, i + 16, 160);
    bus.set_now(Tick(40));
    assert_eq!(r(&mut bus, i + 20), 2);
    assert_eq!(r(&mut bus, s + 4), 2);
    r(&mut bus, i + 24);
    assert_eq!(r(&mut bus, s + 4), 0);
    bus.set_now(Tick(112));
    assert_eq!(r(&mut bus, i + 20) & 4, 0);
    bus.set_now(Tick(148));
    assert_ne!(r(&mut bus, i + 20) & 4, 0);
    w(&mut bus, i, 0x223);
    bus.set_now(Tick(152));
    let I2cComponent::Eeprom24 { memory, .. } = &bus.i2c_port(I2cId::One).components()[0] else {
        panic!()
    };
    assert_eq!(memory[2..4], [0x5a, 0xe3]);
}

// RM0383 §§6.3.20,20.4.5 and RM0390 §§6.3.23,26.6. HSI / 8 * 100 / 2.
#[test]
fn plli2s_drives_all_master_instances() {
    for id in SpiId::ALL
        .into_iter()
        .take(if SPI_COUNT == 5 { 5 } else { 3 })
    {
        let mut b = Bus::new(None);
        let a = id.base();
        let (reg, bit) = [(68, 12), (64, 14), (64, 15), (68, 13), (68, 20)][id.index()];
        w(&mut b, RCC + reg, 1 << bit);
        w(&mut b, RCC + 0x84, 8 | (100 << 6) | (2 << 24) | (2 << 28));
        w(&mut b, a + 32, 2);
        w(&mut b, a + 28, 0xe00);
        assert_eq!(b.take_unsupported(), None);
        b.audio_port(id).unwrap();
        w(&mut b, a + 12, 0x1234);
        b.set_now(Tick(16));
        assert!(b.audio_port(id).unwrap().take().is_none());
        w(&mut b, RCC, 0x04000083);
        b.set_now(Tick(27));
        let sample = b.audio_port(id).unwrap().take().unwrap();
        assert_eq!((sample.channel, sample.value), (0, 0x1234));
    }
}

// RM0383 §20.4.2. Each extension takes CK and WS from its own main block.
#[test]
fn full_duplex_extension() {
    if SPI_COUNT != 5 {
        return;
    }
    for (id, ext, bit) in [(SpiId::Two, 0x40003400, 14), (SpiId::Three, 0x40004000, 15)] {
        let mut b = Bus::new(None);
        let a = id.base();
        w(&mut b, RCC + 64, 1 << bit);
        w(&mut b, RCC + 0x84, 8 | (100 << 6) | (2 << 24) | (2 << 28));
        w(&mut b, RCC, 0x04000083);
        w(&mut b, ext + 28, 0xd00);
        w(&mut b, a + 32, 2);
        w(&mut b, a + 28, 0xe00);
        b.extension_audio_port(id)
            .unwrap()
            .enqueue(mimop::components::audio::AudioSample {
                tick: Tick(0),
                channel: 0,
                value: 0x2345,
            })
            .unwrap();
        w(&mut b, a + 12, 0x1234);
        b.set_now(Tick(9));
        assert_eq!(r(&mut b, ext + 8) & 1, 0);
        b.set_now(Tick(10));
        assert_eq!(r(&mut b, ext + 8) & 1, 1);
        assert_eq!(r(&mut b, ext + 12), 0x2345);
        assert_eq!(b.take_unsupported(), None);
    }
}

// RM0390 §26.6.2. WS and CK are shared while the data paths remain independent.
#[test]
fn paired_audio_clocks() {
    let mut b = Bus::new(None);
    let (main, secondary) = (SpiId::One, SpiId::Two);
    b.wire_i2s(main, secondary).unwrap();
    w(&mut b, RCC + 64, 1 << 14);
    w(&mut b, RCC + 68, 1 << 12);
    w(&mut b, RCC + 0x84, 8 | (100 << 6) | (2 << 24) | (2 << 28));
    w(&mut b, RCC, 0x04000083);
    w(&mut b, secondary.base() + 28, 0xc00);
    b.audio_port(secondary).unwrap();
    w(&mut b, secondary.base() + 12, 0x4321);
    w(&mut b, main.base() + 32, 2);
    w(&mut b, main.base() + 28, 0xf00);
    b.set_now(Tick(10));
    assert_eq!(r(&mut b, main.base() + 12), 0);
    assert_eq!(
        b.audio_port(secondary).unwrap().take().unwrap().value,
        0x4321
    );
}

// RM0390 §27.5, RCC_APB1ENR.SPDIFRXEN, DCKCFGR2.SPDIFRXSEL and Table 28.
#[test]
fn receiver_gate_and_lock() {
    if SPI_COUNT != 4 {
        return;
    }
    let mut b = Bus::new(None);
    let a = 0x40004000;
    w(&mut b, RCC + 64, 1 << 16);
    w(&mut b, RCC + 0x84, 8 | (100 << 6) | (2 << 24) | (2 << 28));
    w(&mut b, RCC + 0x94, 1 << 29);
    w(&mut b, a, 3);
    for i in 0..2 {
        for j in (0..8).rev() {
            b.spdif_symbol(0, 0xe2 & (1 << j) != 0, 8);
        }
        for j in 0..28 {
            b.spdif_symbol(0, j % 2 == 0, 8);
            b.spdif_symbol(0, j % 2 == 0, 8);
        }
        assert_eq!(r(&mut b, a + 8) & 32, i * 32);
        w(&mut b, RCC, 0x04000083);
    }
    w(&mut b, RCC + 32, 1 << 16);
    w(&mut b, RCC + 32, 0);
    assert_eq!(r(&mut b, a), 0);
}

// RM0390 §28.5, RCC_DCKCFGR.SAI2SRC and Table 29.
#[test]
fn sai2_hsi_stereo() {
    if SPI_COUNT != 4 {
        return;
    }
    let mut b = Bus::new(None);
    let a = 0x40015c00;
    w(&mut b, RCC + 68, 1 << 23);
    w(&mut b, RCC + 0x8c, 3 << 22);
    assert_eq!(r(&mut b, a + 4), 64);
    w(&mut b, a + 12, 31);
    w(&mut b, a + 16, 0x30100);
    w(&mut b, a + 32, 0x4321);
    w(&mut b, a + 32, 0x3456);
    w(&mut b, a + 4, 0x90080);
    b.sai_port(1, 0).unwrap();
    b.set_now(Tick(32));
    let port = b.sai_port(1, 0).unwrap();
    assert_eq!(port.take().unwrap().value, 0x4321);
    assert_eq!(port.take().unwrap().value, 0x3456);
}

// RM0390 §§6.3.9 and 28.5.1. Neither register of the SAI is accessed after the RCC write.
#[test]
fn rcc_resets_a_running_sai() {
    if SPI_COUNT != 4 {
        return;
    }
    fn clock(b: &mut Bus, cycles: usize) {
        for _ in 0..cycles {
            b.gpio_mut(PortId::C).set_external(9, Some(false));
            b.gpio_mut(PortId::C).set_external(9, Some(true));
        }
    }
    for (register, value) in [(36, 1 << 22), (68, 0)] {
        let mut b = Bus::new(None);
        w(&mut b, RCC + 48, 6);
        w(&mut b, RCC + 68, 1 << 22);
        w(&mut b, RCC + 0x8c, 3 << 20);
        w(&mut b, PA + 0x800 + 36, 5 << 4);
        w(&mut b, PA + 0x800, 2 << 18);
        w(&mut b, PA + 0x400 + 32, 6 << 8);
        w(&mut b, PA + 0x400, 2 << 4);
        let a = 0x40015800;
        w(&mut b, a + 12, 15);
        w(&mut b, a + 16, 1 << 16);
        w(&mut b, a + 32, 0xffff);
        b.sai_port(0, 0).unwrap();
        w(&mut b, a + 4, 0x90080);
        clock(&mut b, 8);
        assert_eq!(b.gpio(PortId::B).af_output(2), Some(true));
        w(&mut b, RCC + register, value);
        clock(&mut b, 32);
        assert_eq!(b.sai_port(0, 0).unwrap().take(), None);
        if register == 36 {
            assert_eq!(b.gpio(PortId::B).af_output(2), None);
            w(&mut b, RCC + register, 0);
            assert_eq!(r(&mut b, a + 4), 64);
        }
    }
}

// RM0383 §20.3 and RM0390 §26. NSS releases a partial byte independently of SCK.
#[test]
fn spi1_gpio_deselect() {
    let mut b = Bus::new(None);
    w(&mut b, RCC + 48, 1);
    w(&mut b, RCC + 68, 4096);
    w(&mut b, PA, 0xaa00);
    w(&mut b, PA + 32, 0x55550000);
    b.gpio_mut(PortId::A).set_external(4, Some(true));
    b.gpio_mut(PortId::A).set_external(5, Some(false));
    w(&mut b, SPI, 64);
    for bits in [4, 8] {
        b.gpio_mut(PortId::A).set_external(4, Some(false));
        for j in 0..bits {
            let mut p = b.gpio_mut(PortId::A);
            p.set_external(7, Some(0xa7 & (128 >> j) != 0));
            p.set_external(5, Some(true));
            p.set_external(5, Some(false));
        }
        b.gpio_mut(PortId::A).set_external(4, Some(true));
        assert_eq!(r(&mut b, SPI + 8) & 1, u32::from(bits == 8));
    }
    assert_eq!(r(&mut b, SPI + 12), 0xa7);
    w(&mut b, SPI, 68);
    b.gpio_mut(PortId::A).set_external(4, Some(false));
    assert_ne!(r(&mut b, SPI + 8) & 32, 0);
}

// RM0383 §20.4 and RM0390 §26.6. Divide by 16 to observe single CK edges.
#[test]
fn master_audio_gpio() {
    let mut b = Bus::new(None);
    w(&mut b, RCC + 48, 1);
    w(&mut b, RCC + 68, 4096);
    w(&mut b, PA, 0xaa00);
    w(&mut b, PA + 32, 0x55550000);
    w(&mut b, RCC + 0x84, 8 | (100 << 6) | (2 << 24) | (2 << 28));
    w(&mut b, RCC, 0x04000083);
    w(&mut b, SPI + 32, 8);
    w(&mut b, SPI + 28, 0xe00);
    w(&mut b, SPI + 12, 0x8000);
    let mut last = false;
    let mut data = 0u16;
    let mut edges = 0;
    for t in 1..=41 {
        b.set_now(Tick(t));
        let pads = b.gpio(PortId::A).pad_levels();
        let ck = pads & 32 != 0;
        if ck && !last {
            data = (data << 1) | ((pads >> 7) & 1);
            edges += 1;
        }
        last = ck;
    }
    assert_eq!((edges, data), (16, 0x8000));
}

// RM0383 §20.3 and RM0390 §26.5. Sample at the selected edge and launch on the opposite edge.
#[test]
fn master_spi_gpio() {
    for mode in 0..4 {
        let mut b = Bus::new(None);
        w(&mut b, RCC + 48, 1);
        w(&mut b, RCC + 68, 4096);
        w(&mut b, PA, 0xaa00);
        w(&mut b, PA + 32, 0x55550000);
        b.gpio_mut(PortId::A).set_external(6, Some(false));
        w(&mut b, SPI + 4, 4);
        w(&mut b, SPI, 68 | mode);
        w(&mut b, SPI + 12, 0xb5);
        for i in 0..16 {
            let bit = 128 >> (i / 2);
            b.gpio_mut(PortId::A).set_external(6, Some(0x56 & bit != 0));
            b.set_now(Tick(i + 1));
            let pads = b.gpio(PortId::A).pad_levels();
            assert_eq!(pads & 16, 0);
            assert_eq!(pads & 32 != 0, (mode & 2 != 0) ^ (i % 2 == 0));
            if i % 2 == u64::from(mode & 1) {
                assert_eq!(pads & 128 != 0, 0xb5 & bit != 0);
            }
        }
        assert_eq!(r(&mut b, SPI + 12), 0x56);
    }
}

// RM0390 §27.3, RCC_DCKCFGR2.SPDIFRXSEL. PLLI2S_P at 100 MHz, HCLK at 16 MHz.
#[test]
fn spdif_timeout() {
    if SPI_COUNT != 4 {
        return;
    }
    let mut b = Bus::new(None);
    let a = 0x40004000;
    w(&mut b, RCC + 64, 1 << 16);
    w(&mut b, RCC + 0x84, 8 | (100 << 6) | (2 << 24) | (2 << 28));
    w(&mut b, RCC + 0x94, 1 << 29);
    w(&mut b, RCC, 0x04000083);
    w(&mut b, a, 1);
    b.set_now(Tick(1310));
    assert_eq!(r(&mut b, a + 8) & 256, 0);
    b.set_now(Tick(1311));
    assert_eq!(r(&mut b, a + 8) & 256, 256);
}

// RM0383 §20.4.5 and RM0390 §26.6. PC9 AF5 supplies the kernel, not the bit clock.
#[test]
fn external_audio_kernel() {
    let mut b = Bus::new(None);
    w(&mut b, RCC + 48, 4);
    w(&mut b, RCC + 68, 1 << 12);
    if SPI_COUNT == 5 {
        w(&mut b, RCC + 8, 1 << 23);
    } else {
        w(&mut b, RCC + 0x8c, 1 << 27);
    }
    w(&mut b, SPI + 32, 2);
    w(&mut b, SPI + 28, 0xe00);
    w(&mut b, SPI + 12, 0x2468);
    assert_eq!(b.take_unsupported(), None);
    b.audio_port(SpiId::One).unwrap();
    let cycle = |b: &mut Bus| {
        b.gpio_mut(PortId::C).set_external(9, Some(true));
        b.gpio_mut(PortId::C).set_external(9, Some(false));
    };
    for _ in 0..64 {
        cycle(&mut b);
    }
    w(&mut b, PA + 2048 + 36, 5 << 4);
    w(&mut b, PA + 2048, 2 << 18);
    for _ in 0..61 {
        cycle(&mut b);
    }
    b.set_now(Tick(10000));
    assert!(b.audio_port(SpiId::One).unwrap().take().is_none());
    cycle(&mut b);
    let sample = b.audio_port(SpiId::One).unwrap().take().unwrap();
    assert_eq!((sample.tick, sample.value), (Tick(10000), 0x2468));
}

// RM0390 RCC_DCKCFGR.SAI1SRC and §28. SAI2 uses HSI/HSE for this selection.
#[test]
fn external_sai_kernel() {
    if SPI_COUNT != 4 {
        return;
    }
    let mut b = Bus::new(None);
    w(&mut b, RCC + 48, 4);
    w(&mut b, RCC + 68, 1 << 22);
    w(&mut b, RCC + 0x8c, 3 << 20);
    w(&mut b, PA + 2048 + 36, 5 << 4);
    w(&mut b, PA + 2048, 2 << 18);
    let a = 0x40015800;
    w(&mut b, a + 12, 15);
    w(&mut b, a + 16, 65536);
    w(&mut b, a + 32, 0x4256);
    w(&mut b, a + 4, 0x90080);
    b.sai_port(0, 0).unwrap();
    for n in 1..=16 {
        b.gpio_mut(PortId::C).set_external(9, Some(false));
        b.gpio_mut(PortId::C).set_external(9, Some(true));
        if n == 15 {
            assert!(b.sai_port(0, 0).unwrap().take().is_none());
        }
    }
    assert_eq!(b.sai_port(0, 0).unwrap().take().unwrap().value, 0x4256);
}

// RM0383 Fig. 196 and RM0390 TI mode. Choose the midpoint of the documented resynchronization interval.
#[test]
fn ti_miso_release() {
    for br in [0, 2, 5] {
        let mut b = Bus::new(None);
        w(&mut b, RCC + 48, 1);
        w(&mut b, RCC + 68, 4096);
        w(&mut b, PA, 0xaa00);
        w(&mut b, PA + 32, 0x55550000);
        w(&mut b, SPI + 4, 16);
        w(&mut b, SPI, 64 | br << 3);
        w(&mut b, SPI + 12, 1);
        b.gpio_mut(PortId::A).set_external(5, Some(false));
        for bit in 0..9 {
            let mut p = b.gpio_mut(PortId::A);
            p.set_external(4, Some(bit == 0));
            p.set_external(5, Some(true));
            p.set_external(5, Some(false));
        }
        let due = (1u64 << br) + 5;
        b.set_now(Tick(due - 1));
        assert_ne!(r(&mut b, PA + 16) & 64, 0);
        b.set_now(Tick(due));
        assert_eq!(r(&mut b, PA + 16) & 64, 0);
    }
}

// RM0383 §20.3 and RM0390 §26.5. A probe preserves phase and the frame device.
#[test]
fn passive_probe_mid_word() {
    for late in [false, true] {
        let mut b = Bus::new(None);
        if !late {
            b.attach_spi_component(SpiId::One, SpiComponent::Loopback, None);
        }
        for (a, v) in [
            (RCC + 48, 1),
            (RCC + 68, 4096),
            (PA, 0xaa00),
            (PA + 32, 0x55550000),
            (SPI, 0x344),
            (SPI + 12, 0xa5),
        ] {
            w(&mut b, a, v);
        }
        b.set_now(Tick(5));
        if late {
            b.gpio_mut(PortId::A).set_external(6, Some(false));
        } else {
            assert_eq!(b.observe_spi_transfer(SpiId::One), Some(Tick(6)));
        }
        for t in 6..=16 {
            b.set_now(Tick(t));
            assert_eq!(b.gpio(PortId::A).pad_levels() & 32 != 0, t % 2 == 1);
        }
        assert_eq!(r(&mut b, SPI + 12) & 255, if late { 0xe0 } else { 0xa5 });
    }
}

// RM0383 §20.4.2 and RM0390 §26.6.2. Shared CK and WS leave SD independent.
#[test]
fn secondary_sd_pads() {
    for (id, secondary, pin, af) in if SPI_COUNT == 5 {
        vec![
            (SpiId::Two, 0x40003400, 14, 6),
            (SpiId::Three, 0x40004000, 4, 7),
        ]
    } else {
        vec![(SpiId::One, SpiId::Two.base(), 15, 5)]
    } {
        for receive in [true, false] {
            let mut b = Bus::new(None);
            let main = id.base();
            if SPI_COUNT != 5 {
                b.wire_i2s(id, SpiId::Two).unwrap();
            }
            w(&mut b, RCC + 48, 2);
            w(&mut b, RCC + 64, 3 << 14);
            w(&mut b, RCC + 68, 1 << 12);
            w(&mut b, RCC + 0x84, 8 | (100 << 6) | (2 << 24) | (2 << 28));
            w(&mut b, RCC, 0x04000083);
            w(&mut b, PA + 1024, 2 << (2 * pin));
            w(
                &mut b,
                PA + 1056 + 4 * (pin / 8) as u32,
                af << (4 * (pin % 8)),
            );
            w(&mut b, secondary + 28, if receive { 0xd00 } else { 0xc00 });
            w(&mut b, main + 32, 32);
            w(&mut b, main + 28, if receive { 0xe00 } else { 0xf00 });
            w(&mut b, if receive { main } else { secondary } + 12, 0xa561);
            for bit in (0..16).rev() {
                let level = 0xa561 & (1 << bit) != 0;
                if receive {
                    b.gpio_mut(PortId::B).set_external(pin, Some(level));
                }
                for _ in 0..2 {
                    let due = b.next_event().unwrap();
                    b.set_now(due);
                    if !receive {
                        assert_eq!(b.gpio(PortId::B).af_output(pin), Some(level), "bit {bit}");
                    }
                }
            }
            if receive {
                assert_eq!(r(&mut b, secondary + 12), 0xa561);
            }
            w(&mut b, secondary + 28, 0x800);
            assert_eq!(b.gpio(PortId::B).af_output(pin), None);
        }
    }
}
