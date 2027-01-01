mod common;
use mimop::{state::SaveState, time::Tick};
use mimop_stm32l476::{
    dma_map::{Request::*, request},
    gpio::PortId,
    i2c::{I2cComponent, I2cId::*},
    memory_map::*,
    spi::{SpiComponent, SpiId::*},
};

#[test]
fn cselr_routes() {
    // RM0351 Tables 41/42, stm32-metapac 21.0.0 metadata_0689.
    // DMA2 reverses the DMA1 I2C1 TX/RX channel order.
    for (d, c, sel, first, second) in [
        (1, 2, 1, SpiRx(Spi1), SpiTx(Spi1)),
        (1, 4, 1, SpiRx(Spi2), SpiTx(Spi2)),
        (2, 1, 3, SpiRx(Spi3), SpiTx(Spi3)),
        (2, 3, 4, SpiRx(Spi1), SpiTx(Spi1)),
        (1, 2, 3, I2cTx(I2c3), I2cRx(I2c3)),
        (1, 4, 3, I2cTx(I2c2), I2cRx(I2c2)),
        (1, 6, 3, I2cTx(I2c1), I2cRx(I2c1)),
        (2, 6, 5, I2cRx(I2c1), I2cTx(I2c1)),
    ] {
        assert_eq!(request(d - 1, c - 1, sel), Some(first));
        assert_eq!(request(d - 1, c, sel), Some(second));
    }
}

#[test]
fn gates_resets_and_vectors() {
    for (id, base, en, bit, irq) in [
        (Spi1, SPI1_BASE, 0x60, 12, 35),
        (Spi2, SPI2_BASE, 0x58, 14, 36),
        (Spi3, SPI3_BASE, 0x58, 15, 51),
    ] {
        let mut s = common::program(&[0xe7fe]);
        assert_eq!((id.base(), id.irq()), (base, irq));
        assert_eq!(s.cpu_read32(base + 8), Ok(0));
        s.cpu_write32(RCC_BASE + en, 1 << bit).unwrap();
        assert_eq!(s.cpu_read32(base + 8), Ok(2));
        s.cpu_write32(base + 0x1c, !0).unwrap();
        assert_eq!(s.cpu_read32(base + 0x1c), Ok(0));
        s.cpu_write32(base + 4, 0x780).unwrap();
        s.run_until(Tick(5));
        assert_ne!(s.cpu_read32(0xe000_e204).unwrap() & (1 << (irq - 32)), 0);
        s.cpu_write32(RCC_BASE + en - 0x20, 1 << bit).unwrap();
        assert_eq!(s.cpu_read32(base + 4), Ok(0));
        s.cpu_write32(RCC_BASE + en - 0x20, 0).unwrap();
        assert_eq!(s.cpu_read32(base + 4), Ok(0x700));
    }
    for (id, base, bit, ev, er) in [
        (I2c1, I2C1_BASE, 21, 31, 32),
        (I2c2, I2C2_BASE, 22, 33, 34),
        (I2c3, I2C3_BASE, 23, 72, 73),
    ] {
        let mut s = common::program(&[0xe7fe]);
        assert_eq!((id.base(), id.ev_irq(), id.er_irq()), (base, ev, er));
        assert_eq!(s.cpu_read32(base + 24), Ok(0));
        s.cpu_write32(RCC_BASE + 0x58, 1 << bit).unwrap();
        s.cpu_write32(base, 0x91).unwrap();
        s.cpu_write32(base + 4, 0x20a0).unwrap();
        s.run_until(Tick(30));
        for (irq, pending) in [(ev, true), (er, false)] {
            assert_eq!(
                s.cpu_read32(0xe000_e200 + 4 * (irq as u32 / 32)).unwrap() & (1 << (irq % 32)) != 0,
                pending
            );
        }
        // Single-master operation cannot provoke BERR or ARLO. Exercise
        // the separate ER slot through the NVIC software pending register.
        let ispr = 0xe000_e200 + 4 * (er as u32 / 32);
        let mask = 1 << (er % 32);
        s.cpu_write32(ispr, mask).unwrap();
        assert_eq!(s.cpu_read32(ispr).unwrap() & mask, mask);
        s.cpu_write32(RCC_BASE + 0x38, 1 << bit).unwrap();
        s.cpu_write32(RCC_BASE + 0x38, 0).unwrap();
        assert_eq!(s.cpu_read32(base), Ok(0));
        assert_eq!(s.cpu_read32(base + 24), Ok(1));
    }
}

#[test]
fn cs_and_mid_transfer_restore() {
    let mut s = common::program(&[0xe7fe]);
    s.attach_spi_component(Spi1, SpiComponent::register_file(), Some((PortId::A, 4)));
    s.attach_i2c_component(I2c1, I2cComponent::register_file(80));
    for (a, v) in [
        (RCC_BASE + 0x4c, 1),
        (GPIOA_BASE, 1 << 8),
        (RCC_BASE + 0x60, 4096),
        (RCC_BASE + 0x58, 1 << 21),
        (SPI1_BASE, 0x344),
        (SPI1_BASE + 12, 0xab03),
        (I2C1_BASE, 1),
        (I2C1_BASE + 4, 0x20124a0),
    ] {
        s.cpu_write32(a, v).unwrap();
    }
    s.run_until(Tick(10));
    let mut b = common::program(&[0xe7fe]);
    b.restore_state(&s.save_state().unwrap()).unwrap();
    assert!(s.bus().next_event().is_some());
    assert_eq!(s.bus().next_event(), b.bus().next_event());
    for sys in [&mut s, &mut b] {
        sys.run_until(Tick(31));
        assert!(sys.spi_port(Spi1).components()[0].selected);
        sys.run_until(Tick(32));
        sys.cpu_write32(GPIOA_BASE + 24, 16).unwrap();
        let d = &sys.spi_port(Spi1).components()[0];
        assert!(!d.selected);
        let SpiComponent::RegisterFile { regs, .. } = &d.model else {
            panic!()
        };
        assert_eq!(regs[0][3], 0xab);
        sys.cpu_write32(GPIOA_BASE + 40, 16).unwrap();
        assert!(sys.spi_port(Spi1).components()[0].selected);
        sys.run_until(Tick(40));
        assert_eq!(sys.cpu_read32(I2C1_BASE + 24).unwrap() & 36, 36);
    }
    assert!(s.save_state().unwrap() == b.save_state().unwrap());
}

#[test]
fn clock_mux_and_prescalers() {
    for (sel, period) in [(0, 80), (1, 40), (2, 10)] {
        let mut s = common::program(&[0xe7fe]);
        s.cpu_write32(RCC_BASE, 0x163).unwrap();
        s.run_until(Tick(100));
        for (a, v) in [
            (RCC_BASE + 8, 4 << 8),
            (RCC_BASE + 0x88, sel << 16),
            (RCC_BASE + 0x58, (1 << 23) | (1 << 15)),
            (I2C3_BASE + 16, 0x1313),
            (I2C3_BASE, 1),
            (I2C3_BASE + 4, 0x20a0),
        ] {
            s.cpu_write32(a, v).unwrap();
        }
        assert_eq!(s.bus().next_event(), Some(Tick(100 + period)));
        s.cpu_write32(SPI3_BASE, 0x344).unwrap();
        s.cpu_write32(SPI3_BASE + 12, 0).unwrap();
        assert_eq!(s.bus().next_event(), Some(Tick(100 + period.min(32))));
    }
}

#[test]
fn unsupported_modes_halt() {
    for (en, bit, a, v, name) in [
        (0x60, 12, SPI1_BASE, 0x2044, "SPI1"),
        (0x58, 21, I2C1_BASE + 4, 0x2000, "I2C1"),
    ] {
        let mut s = common::program(&[0xe7fe]);
        s.cpu_write32(RCC_BASE + en, 1 << bit).unwrap();
        if a == SPI1_BASE {
            s.cpu_write32(a + 16, 2).unwrap();
        }
        s.cpu_write32(a, v).unwrap();
        assert!(!s.step_one());
        assert!(s.halt_reason().unwrap().contains(name));
    }
}

#[test]
fn cs_tracks_odr_mode_and_gpio_reset() {
    let mut s = common::program(&[0xe7fe]);
    s.cpu_write32(RCC_BASE + 0x4c, 2).unwrap();
    s.cpu_write32(GPIOB_BASE, 0).unwrap();
    s.attach_spi_component(Spi2, SpiComponent::echo(), Some((PortId::B, 6)));
    assert!(!s.spi_port(Spi2).components()[0].selected);
    assert!(!s.fork().unwrap().spi_port(Spi2).components()[0].selected);
    for (a, v, selected) in [
        (GPIOB_BASE, 1 << 12, true),
        (GPIOB_BASE + 20, 64, false),
        (GPIOB_BASE, 0, false),
        (GPIOB_BASE, 1 << 12, false),
        (RCC_BASE + 0x2c, 2, false),
    ] {
        s.cpu_write32(a, v).unwrap();
        assert_eq!(s.spi_port(Spi2).components()[0].selected, selected);
    }
}

#[test]
fn poll_only_side_effect_free_status() {
    use mimop::bus::AccessWidth;
    use mimop_cortex_m::v7m::bus::PollBus;
    let s = common::program(&[0xe7fe]);
    for (addr, allowed) in [
        (SPI1_BASE + 8, false),
        (SPI2_BASE + 12, false),
        (I2C2_BASE + 24, true),
        (I2C3_BASE + 36, false),
    ] {
        assert_eq!(s.bus().is_poll_register(addr, AccessWidth::Word), allowed);
    }
}

#[test]
fn serial_read_boundaries_include_bit_band_accesses() {
    use mimop_cortex_m::v7m::bus::V7mBus;
    let mut sys = common::program(&[0xe7fe]);
    sys.cpu_write32(RCC_BASE + 0x60, 4096).unwrap();
    for (address, needs_boundary) in [
        (RCC_BASE, false),
        (0x4001300c, true),
        (0x42260180, true),
        (RCC_BASE, false),
    ] {
        let mark = sys.bus().read_mark();
        sys.cpu_read32(address).unwrap();
        assert_eq!(sys.bus().read_needs_boundary(mark, address), needs_boundary);
    }
}

#[test]
fn invalid_nor_capacity_leaves_target_unchanged() {
    let mut source = common::program(&[0xe7fe]);
    let mut model = SpiComponent::nor();
    let SpiComponent::Nor { flash, .. } = &mut model else {
        unreachable!()
    };
    flash.capacity = 0;
    source.attach_spi_component(Spi1, model, None);
    let bytes = source.save_state().unwrap();
    let mut target = common::program(&[0xe7fe]);
    let before = target.save_state().unwrap();
    assert!(matches!(
        target.restore_state(&bytes),
        Err(mimop::state::StateError::InvalidState(_))
    ));
    assert!(target.save_state().unwrap() == before);
}

#[test]
fn routed_spi_frame_boundary() {
    use PortId::A;
    use mimop::bus::BusAccessor;
    for (tick, pin, received, previous) in [
        (16, 5, 0, 0xab),
        (15, 5, 0xff, 0),
        (15, 6, 0xff, 0xab),
        (15, 7, 0, 0xff),
    ] {
        let mut s = common::program(&[0xe7fe]);
        s.cpu_write32(RCC_BASE + 0x4c, 1).unwrap();
        s.cpu_write32(RCC_BASE + 0x60, 4096).unwrap();
        s.cpu_write32(GPIOA_BASE, 0xa800).unwrap();
        s.cpu_write32(GPIOA_BASE + 32, 0x55500000).unwrap();
        s.attach_spi_component_routed(
            Spi1,
            SpiComponent::echo(),
            None,
            ((A, 5), Some((A, 7)), Some((A, 6))),
        );
        s.cpu_write32(SPI1_BASE + 4, 0x1700).unwrap();
        s.cpu_write32(SPI1_BASE, 0x344).unwrap();
        s.bus_mut().write8(&(), SPI1_BASE + 12, 0xab).unwrap();
        s.run_until(Tick(tick));
        s.cpu_write32(GPIOA_BASE, 0xa800 & !(3 << (pin * 2)))
            .unwrap();
        s.run_until(Tick(20));
        assert_eq!(s.bus_mut().read8(&(), SPI1_BASE + 12), Ok(received));
        let SpiComponent::Echo { previous: actual } = s.spi_port(Spi1).components()[0].model else {
            panic!()
        };
        assert_eq!(actual, previous);
    }
}

// RM0351 Tables 41–42, RCC_APB2ENR and §43.5.
#[test]
fn sai_gating_and_routes() {
    for (d, c, i) in [(1, 6, 1), (2, 1, 0), (2, 3, 1), (2, 6, 0)] {
        for j in 0..2 {
            assert_eq!(request(d - 1, c - 1 + j, 1), Some(Sai(i, j)));
        }
    }
    for (index, addr) in [SAI1_BASE, SAI2_BASE].into_iter().enumerate() {
        let mut s = common::program(&[0xe7fe]);
        s.cpu_write32(RCC_BASE + 0x60, 1 << (21 + index)).unwrap();
        assert_eq!(s.cpu_read32(addr + 4), Ok(64));
        s.cpu_write32(addr + 52, 8).unwrap();
        s.run_until(Tick(5));
        assert_ne!(s.cpu_read32(0xe000e208).unwrap() & (1 << (10 + index)), 0);
        s.cpu_write32(RCC_BASE + 0x40, 1 << (21 + index)).unwrap();
        s.cpu_write32(RCC_BASE + 0x40, 0).unwrap();
        assert_eq!(s.cpu_read32(addr + 52), Ok(0));
    }
}

// RM0351 §42.4. A connected MISO makes SCK and MOSI observable at each half period.
#[test]
fn master_spi_gpio() {
    use mimop::bus::BusAccessor as _;
    let mut b = mimop_stm32l476::bus::Stm32l476Bus::new(true);
    b.gpio_mut(PortId::A).set_external(6, Some(true));
    for (a, v) in [
        (RCC_BASE + 0x4c, 1),
        (RCC_BASE + 0x60, 4096),
        (GPIOA_BASE, 0xaa00),
        (GPIOA_BASE + 32, 0x55550000),
        (SPI1_BASE + 4, 0x1700),
        (SPI1_BASE, 0x344),
        (SPI1_BASE + 12, 0xa5),
    ] {
        b.write32(&(), a, v).unwrap();
    }
    for t in 1..=16 {
        b.set_now(Tick(t));
        let pads = b.read32(&(), GPIOA_BASE + 16).unwrap();
        assert_eq!(pads & 32 != 0, t % 2 == 1);
        if t % 2 == 1 {
            assert_eq!(pads & 128 != 0, 0xa5 & (128 >> (t / 2)) != 0);
        }
    }
    assert_eq!(b.read32(&(), SPI1_BASE + 12).unwrap() & 255, 255);
}

// RM0351 RCC_CCIPR.SAI1SEL and §43. SAI1_EXTCLK feeds the master divider.
#[test]
fn external_sai_kernel() {
    use mimop::bus::BusAccessor as _;
    let mut b = mimop_stm32l476::bus::Stm32l476Bus::new(true);
    let w = |b: &mut mimop_stm32l476::bus::Stm32l476Bus, a, v| b.write32(&(), a, v).unwrap();
    w(&mut b, RCC_BASE + 0x4c, 1);
    w(&mut b, RCC_BASE + 0x60, 1 << 21);
    w(&mut b, RCC_BASE + 0x88, 3 << 22);
    w(&mut b, GPIOA_BASE + 32, 13);
    w(&mut b, GPIOA_BASE, 2);
    let a = SAI1_BASE;
    w(&mut b, a + 12, 15);
    w(&mut b, a + 16, 65536);
    w(&mut b, a + 32, 0x4256);
    w(&mut b, a + 4, 0x90080);
    b.sai_port(0, 0).unwrap();
    for n in 1..=16 {
        b.gpio_mut(PortId::A).set_external(0, Some(false));
        b.gpio_mut(PortId::A).set_external(0, Some(true));
        if n == 15 {
            assert!(b.sai_port(0, 0).unwrap().take().is_none());
        }
    }
    assert_eq!(b.sai_port(0, 0).unwrap().take().unwrap().value, 0x4256);
}

// RM0351 §42.4.13. Choose the midpoint of the documented resynchronization interval.
#[test]
fn ti_miso_release() {
    for br in [0, 2, 5] {
        use mimop::bus::BusAccessor as _;
        let mut b = mimop_stm32l476::bus::Stm32l476Bus::new(true);
        for (a, v) in [
            (RCC_BASE + 0x4c, 1),
            (RCC_BASE + 0x60, 4096),
            (GPIOA_BASE, 0xaa00),
            (GPIOA_BASE + 32, 0x55550000),
            (SPI1_BASE + 4, 0x1710),
            (SPI1_BASE, 64 | br << 3),
            (SPI1_BASE + 12, 1),
        ] {
            b.write32(&(), a, v).unwrap();
        }
        b.gpio_mut(PortId::A).set_external(5, Some(false));
        for bit in 0..9 {
            let mut p = b.gpio_mut(PortId::A);
            p.set_external(4, Some(bit == 0));
            p.set_external(5, Some(true));
            p.set_external(5, Some(false));
        }
        let due = (1u64 << br) + 5;
        b.set_now(Tick(due - 1));
        assert_ne!(b.read32(&(), GPIOA_BASE + 16).unwrap() & 64, 0);
        b.set_now(Tick(due));
        assert_eq!(b.read32(&(), GPIOA_BASE + 16).unwrap() & 64, 0);
    }
}

// RM0351 §42.4. A passive probe preserves both frame phase and the attached device.
#[test]
fn passive_probe_mid_word() {
    for late in [false, true] {
        use mimop::bus::BusAccessor as _;
        let mut b = mimop_stm32l476::bus::Stm32l476Bus::new(true);
        if !late {
            b.attach_spi_component(Spi1, SpiComponent::Loopback, None);
        }
        for (a, v) in [
            (RCC_BASE + 0x4c, 1),
            (RCC_BASE + 0x60, 4096),
            (GPIOA_BASE, 0xaa00),
            (GPIOA_BASE + 32, 0x55550000),
            (SPI1_BASE + 4, 0x1700),
            (SPI1_BASE, 0x344),
            (SPI1_BASE + 12, 0xa5),
        ] {
            b.write32(&(), a, v).unwrap();
        }
        b.set_now(Tick(5));
        if late {
            b.gpio_mut(PortId::A).set_external(6, Some(false));
        } else {
            assert_eq!(b.observe_spi_transfer(Spi1), Some(Tick(6)));
        }
        for t in 6..=16 {
            b.set_now(Tick(t));
            let pads = b.read32(&(), GPIOA_BASE + 16).unwrap();
            assert_eq!(pads & 32 != 0, t % 2 == 1);
            if t % 2 == 1 {
                assert_eq!(pads & 128 != 0, 0xa5 & (128 >> (t / 2)) != 0);
            }
        }
        assert_eq!(
            b.read32(&(), SPI1_BASE + 12).unwrap() & 255,
            if late { 0xe0 } else { 0xa5 }
        );
    }
}

// RM0351 §6.4.28. An absent EXTCLK blocks only its own clock selector.
#[test]
fn sai_clock_switch_requires_external_source() {
    use mimop::bus::BusAccessor as _;
    for (shift, port, base, pin) in [
        (22, PortId::A, GPIOA_BASE, 0),
        (24, PortId::A, GPIOA_BASE, 2),
        (24, PortId::C, GPIOC_BASE, 9),
    ] {
        let mut b = mimop_stm32l476::bus::Stm32l476Bus::new(true);
        let sel = 3 << shift;
        let ccipr = RCC_BASE + 0x88;
        b.write32(&(), RCC_BASE + 0x4c, 5).unwrap();
        b.write32(&(), ccipr, sel).unwrap();
        b.write32(&(), ccipr, 1).unwrap();
        assert_eq!(b.rcc().read(0x88), sel | 1);
        assert!(b.take_unsupported().unwrap().contains("EXTCLK"));
        b.gpio_mut(port).set_external(pin, Some(true));
        b.write32(&(), ccipr, 2).unwrap();
        assert_eq!(b.rcc().read(0x88), sel | 2);
        assert!(b.take_unsupported().is_some());
        let afr = base + 32 + (pin as u32 / 8) * 4;
        b.write32(&(), afr, 13 << (4 * (pin % 8))).unwrap();
        b.write32(&(), base, 2 << (pin * 2)).unwrap();
        for level in [false, true] {
            b.write32(&(), ccipr, sel).unwrap();
            b.gpio_mut(port).set_external(pin, Some(level));
            b.write32(&(), ccipr, 1 << shift).unwrap();
            assert_eq!(b.rcc().read(0x88), 1 << shift);
            assert_eq!(b.take_unsupported(), None);
        }
    }
}
