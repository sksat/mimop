mod common;
use mimop::{bus::BusAccessor, state::SaveState, time::Tick};
use mimop_stm32f103::{
    bus::Stm32f103Bus,
    gpio::PortId,
    i2c::{I2cComponent, I2cId},
    memory_map::*,
    spi::{SpiComponent, SpiId},
};
const S: u32 = 0x40013000;
const I: u32 = 0x40005400;
#[test]
fn clocks_reset_and_capabilities() {
    for (base, en, bit, absent) in [
        (S, 24, 12, 28),
        (0x40003800, 28, 14, 28),
        (I, 28, 21, 36),
        (I + 1024, 28, 22, 36),
    ] {
        let mut b = Stm32f103Bus::new(None);
        b.write32(&(), base, 1).unwrap();
        b.write32(&(), RCC_BASE + en, 1 << bit).unwrap();
        assert_eq!(b.read32(&(), base).unwrap(), 0);
        b.write32(&(), base + absent, 0xffff).unwrap();
        assert_eq!(b.read32(&(), base + absent).unwrap(), 0);
        b.write32(&(), base, 1).unwrap();
        assert_eq!(b.read32(&(), base).unwrap(), 1);
        b.write32(&(), RCC_BASE + en - 12, 1 << bit).unwrap();
        b.write32(&(), RCC_BASE + en - 12, 0).unwrap();
        assert_eq!(b.read32(&(), base).unwrap(), 0);
    }
}
#[test]
fn pending_vectors() {
    let mut s = common::program(&[0xe7fe]);
    for (a, v) in [
        (RCC_BASE + 24, 4096),
        (RCC_BASE + 28, 0x604000),
        (S + 4, 128),
        (0x40003804, 128),
    ] {
        s.cpu_write32(a, v).unwrap();
    }
    for i in [I, I + 1024] {
        s.cpu_write32(i + 28, 4).unwrap();
        s.cpu_write32(i + 4, 0x308).unwrap();
        s.cpu_write32(i, 0x101).unwrap();
    }
    s.run_until(Tick(12));
    assert_eq!(s.cpu_read32(0xe000e200).unwrap(), 1 << 31);
    assert_eq!(s.cpu_read32(0xe000e204).unwrap(), 0b11010);
    for i in [I, I + 1024] {
        assert_eq!(s.cpu_read32(i + 20).unwrap() & 1, 1);
        s.cpu_write32(i + 16, 0xa0).unwrap();
    }
    s.run_until(Tick(100));
    assert_eq!(s.cpu_read32(0xe000e204).unwrap(), 31);
}
#[test]
fn dma_table_78() {
    // stm32-metapac 21.0.0 stm32f103c8 metadata_0107, one-based (RX, TX).
    for (base, dr, rx, tx) in [
        (S, 12, 2, 3),
        (0x40003800, 12, 4, 5),
        (I, 16, 7, 6),
        (I + 1024, 16, 5, 4),
    ] {
        for (ch, dir, valid) in [
            (rx, 0, true),
            (tx, 16, true),
            (rx, 16, false),
            (tx, 0, false),
        ] {
            let mut b = Stm32f103Bus::new(None);
            b.write32(&(), RCC_BASE + 20, 1).unwrap();
            // Assert a level on the shared line so the direction check applies.
            let (u, port, pin) = match ch {
                2 | 3 => (USART3_BASE, PortId::B, 11),
                4 | 5 => (USART1_BASE, PortId::A, 10),
                _ => (USART2_BASE, PortId::A, 3),
            };
            for (a, v) in [
                (RCC_BASE + 24, 0x400c),
                (RCC_BASE + 28, 3 << 17),
                (u + 8, 16),
                (u + 12, 0x200c),
                (u + 20, 0xc0),
            ] {
                b.write32(&(), a, v).unwrap();
            }
            assert!(b.inject_rx_on_pin(port, pin, 42, Tick(0)));
            let c = DMA1_BASE + 8 + (ch - 1) * 20;
            for (a, v) in [(8, base + dr), (12, SRAM_BASE), (4, 1), (0, 1 | dir)] {
                b.write32(&(), c + a, v).unwrap();
            }
            assert_eq!(b.take_unsupported().is_none(), valid);
        }
    }
}
#[test]
fn restore_during_both_transfers_and_cs_at_frame_end() {
    let mut s = common::program(&[0xe7fe]);
    s.attach_spi_component(
        SpiId::One,
        SpiComponent::register_file(),
        Some((PortId::A, 4)),
    );
    s.attach_i2c_component(I2cId::One, I2cComponent::register_file(80));
    for (a, v) in [
        (RCC_BASE + 24, 4100),
        (RCC_BASE + 28, 1 << 21),
        (RCC_BASE + 4, 4 << 11),
        (GPIOA_BASE, 0x44414444),
        (I + 28, 2),
        (I, 0x101),
        (S, 0x344),
        (S + 12, 0),
        (S + 12, 42),
    ] {
        s.cpu_write32(a, v).unwrap();
    }
    s.run_until(Tick(5));
    assert_eq!(s.cpu_read32(I + 20).unwrap(), 1);
    s.cpu_write32(I + 16, 160).unwrap();
    s.run_until(Tick(10));
    let mut copy = common::program(&[0xe7fe]);
    copy.restore_state(&s.save_state().unwrap()).unwrap();
    assert!(s.bus().next_event().is_some());
    assert_eq!(s.bus().next_event(), copy.bus().next_event());
    for sys in [&mut s, &mut copy] {
        sys.run_until(Tick(63));
        assert!(sys.spi_port(SpiId::One).components()[0].selected);
        assert_eq!(sys.cpu_read32(I + 20).unwrap() & 2, 2);
        sys.run_until(Tick(64));
        sys.cpu_write32(GPIOA_BASE + 16, 16).unwrap();
        let d = &sys.spi_port(SpiId::One).components()[0];
        assert!(!d.selected);
        let SpiComponent::RegisterFile { regs, .. } = &d.model else {
            panic!()
        };
        assert_eq!(regs[0][0], 42);
        sys.cpu_write32(GPIOA_BASE + 20, 16).unwrap();
        assert!(sys.spi_port(SpiId::One).components()[0].selected);
        sys.cpu_write32(RCC_BASE + 12, 4).unwrap();
        assert!(!sys.spi_port(SpiId::One).components()[0].selected);
    }
    assert_eq!(s.save_state().unwrap(), copy.save_state().unwrap());
}

#[test]
fn shared_channel_five_uses_cpar_and_ignores_gated_txe() {
    let mut b = Stm32f103Bus::new(None);
    b.attach_i2c_component(I2cId::Two, I2cComponent::eeprom24(80, 256, 8, 1));
    let c = DMA1_BASE + 8 + 4 * 20;
    for (a, v) in [
        (RCC_BASE + 20, 1),
        (RCC_BASE + 28, 0x404000),
        (RCC_BASE + 4, 4 << 8),
        (I2C2_BASE + 28, 2),
        (I2C2_BASE, 0x101),
        (SPI2_BASE + 4, 2),
        (RCC_BASE + 28, 0x400000),
    ] {
        b.write32(&(), a, v).unwrap();
    }
    assert_eq!(b.next_event(), Some(Tick(8)));
    b.set_now(Tick(8));
    b.read32(&(), I2C2_BASE + 20).unwrap();
    b.write8(&(), I2C2_BASE + 16, 161).unwrap();
    b.set_now(Tick(80));
    b.read32(&(), I2C2_BASE + 20).unwrap();
    b.read32(&(), I2C2_BASE + 24).unwrap();
    b.set_now(Tick(152));
    assert_ne!(b.read32(&(), I2C2_BASE + 20).unwrap() & 64, 0);
    // Only SPI2 TXE drives channel 5. I2C2 has DMAEN clear.
    for (off, v) in [(8, I2C2_BASE + 16), (12, SRAM_BASE), (4, 1), (0, 1)] {
        b.write32(&(), c + off, v).unwrap();
    }
    assert_eq!(b.read32(&(), c + 4).unwrap(), 1);
    b.write32(&(), RCC_BASE + 28, 0x404000).unwrap();
    assert_eq!(b.read32(&(), c + 4).unwrap(), 0);
    assert_eq!(b.read8(&(), SRAM_BASE).unwrap(), 255);
    assert_eq!(b.read32(&(), I2C2_BASE + 20).unwrap() & 64, 0);
}

#[test]
fn unsupported_and_side_effecting_status() {
    use mimop::bus::AccessWidth;
    use mimop_cortex_m::v7m::bus::PollBus;
    let mut b = Stm32f103Bus::new(None);
    for a in [S + 8, I + 20, I + 24] {
        assert!(!b.is_poll_register(a, AccessWidth::Word));
    }
    for (en, bit, base, mode) in [(24, 12, S, 64), (28, 21, I, 3)] {
        b.write32(&(), RCC_BASE + en, 1 << bit).unwrap();
        b.write32(&(), base, mode).unwrap();
        assert!(b.take_unsupported().is_none());
    }
}

// RM0008 §9.1: an input with pull-down reads low, so an active-low CS selects.
#[test]
fn cs_follows_the_pad_level_of_a_pulled_input() {
    let mut s = common::program(&[0xe7fe]);
    s.cpu_write32(RCC_BASE + 24, 8).unwrap();
    // PB15 CNF=10 MODE=00: input with pull-up/pull-down chosen by ODR15.
    s.cpu_write32(GPIOB_BASE + 4, 0x84444444).unwrap();
    s.attach_spi_component(SpiId::Two, SpiComponent::Loopback, Some((PortId::B, 15)));
    for odr in [0, 1 << 15, 0] {
        s.cpu_write32(GPIOB_BASE + 12, odr).unwrap();
        assert_eq!(s.spi_port(SpiId::Two).components()[0].selected, odr == 0);
    }
    // A floating CS counts as released until something drives it low.
    s.cpu_write32(GPIOB_BASE + 4, 0x44444444).unwrap();
    assert!(!s.spi_port(SpiId::Two).components()[0].selected);
    for level in [Some(false), None] {
        s.bus_mut().gpio_mut(PortId::B).set_external(15, level);
        assert_eq!(
            s.spi_port(SpiId::Two).components()[0].selected,
            level == Some(false)
        );
    }
}

#[test]
fn cs_on_another_port_and_external_devices_survive_reset() {
    let mut s = common::program(&[0xe7fe]);
    s.cpu_write32(RCC_BASE + 24, 8).unwrap();
    s.cpu_write32(GPIOB_BASE + 4, 0x14444444).unwrap();
    s.attach_spi_component(SpiId::Two, SpiComponent::Loopback, Some((PortId::B, 15)));
    s.attach_i2c_component(I2cId::Two, I2cComponent::register_file(42));
    assert_eq!(s.spi_port(SpiId::Two).components()[0].cs, Some(31));
    for v in [0, 32768, 0] {
        s.cpu_write32(GPIOB_BASE + 12, v).unwrap();
        assert_eq!(s.spi_port(SpiId::Two).components()[0].selected, v == 0);
    }
    s.reset().unwrap();
    assert!(!s.spi_port(SpiId::Two).components()[0].selected);
    assert_eq!(s.i2c_port(I2cId::Two).components().len(), 1);
}

#[test]
fn shared_channel_four_accepts_i2c_txe_on_addr_clear() {
    let mut b = Stm32f103Bus::new(None);
    b.attach_spi_component(SpiId::Two, SpiComponent::Loopback, None);
    b.attach_i2c_component(I2cId::Two, I2cComponent::register_file(80));
    let c = DMA1_BASE + 8 + 3 * 20;
    for (a, v) in [
        (RCC_BASE + 20, 1),
        (RCC_BASE + 28, 0x404000),
        (SPI2_BASE, 0x344),
        (SPI2_BASE + 12, 0x5a),
        (I2C2_BASE + 28, 2),
        (I2C2_BASE + 4, 0x808),
        (I2C2_BASE, 0x101),
        (c + 8, SPI2_BASE + 12),
        (c + 12, SRAM_BASE),
        (c + 4, 1),
        (c, 1),
    ] {
        b.write32(&(), a, v).unwrap();
    }
    b.set_now(Tick(4));
    b.read32(&(), I2C2_BASE + 20).unwrap();
    b.write8(&(), I2C2_BASE + 16, 160).unwrap();
    b.set_now(Tick(40));
    assert_ne!(b.read32(&(), I2C2_BASE + 20).unwrap() & 2, 0);
    assert_eq!(b.read32(&(), c + 4).unwrap(), 1);
    b.read32(&(), I2C2_BASE + 24).unwrap();
    assert_eq!(b.read8(&(), SRAM_BASE).unwrap(), 0x5a);
    assert_eq!(b.read32(&(), c + 4).unwrap(), 0);
}

#[test]
fn lenient_access_still_obeys_f1_register_masks() {
    use mimop::board::MmioPolicy;
    let mut s = common::program(&[0xe7fe]);
    s.set_mmio_policy(MmioPolicy::Lenient);
    s.cpu_write32(RCC_BASE + 24, 4096).unwrap();
    s.cpu_write32(RCC_BASE + 28, 0x604000).unwrap();
    for address in [SPI1_BASE + 4, SPI2_BASE + 4, I2C1_BASE + 36, I2C2_BASE + 36] {
        s.cpu_write32(address, 16).unwrap();
        assert_eq!(s.cpu_read32(address).unwrap(), 0);
    }
    assert!(s.lenient_mmio_warnings().is_empty());
}

#[test]
fn memory_access_preserves_in_flight_deadline() {
    let mut bus = Stm32f103Bus::new(None);
    bus.write32(&(), RCC_BASE + 24, 4096).unwrap();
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
fn serial_read_boundaries_include_bit_band_accesses() {
    use mimop_cortex_m::v7m::bus::V7mBus;
    let mut sys = common::program(&[0xe7fe]);
    sys.cpu_write32(RCC_BASE + 24, 4096).unwrap();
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
    source.attach_spi_component(SpiId::One, model, None);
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
fn floating_cs_is_released_until_driven_low() {
    let mut s = common::program(&[0xe7fe]);
    s.cpu_write32(RCC_BASE + 24, 8).unwrap();
    s.attach_spi_component(SpiId::Two, SpiComponent::Loopback, Some((PortId::B, 15)));
    assert!(!s.spi_port(SpiId::Two).components()[0].selected);
    s.cpu_write32(GPIOB_BASE + 4, 0x1444_4444).unwrap();
    assert!(s.spi_port(SpiId::Two).components()[0].selected);
    s.cpu_write32(GPIOB_BASE + 4, 0x0444_4444).unwrap();
    assert!(!s.spi_port(SpiId::Two).components()[0].selected);
    s.bus_mut()
        .gpio_mut(PortId::B)
        .set_external(15, Some(false));
    assert!(s.spi_port(SpiId::Two).components()[0].selected);
}

#[test]
fn routed_spi_frame_boundary() {
    use PortId::A;
    for (tick, pin, received, previous) in [
        (16, 5, 0, 0xab),
        (15, 5, 0xff, 0),
        (15, 6, 0xff, 0xab),
        (15, 7, 0, 0xff),
    ] {
        let mut b = Stm32f103Bus::new(None);
        b.write32(&(), RCC_BASE + 24, 0x1004).unwrap();
        b.write32(&(), GPIOA_BASE, 0xa4a44444).unwrap();
        b.attach_spi_component_routed(
            SpiId::One,
            SpiComponent::echo(),
            None,
            ((A, 5), Some((A, 7)), Some((A, 6))),
        );
        b.write32(&(), S, 0x344).unwrap();
        b.write8(&(), S + 12, 0xab).unwrap();
        b.set_now(Tick(tick));
        // General-purpose outputs disconnect both AF outputs and the MISO input.
        let shift = pin * 4;
        b.write32(&(), GPIOA_BASE, (0xa4a44444 & !(15 << shift)) | 2 << shift)
            .unwrap();
        b.set_now(Tick(20));
        assert_eq!(b.read8(&(), S + 12), Ok(received));
        let SpiComponent::Echo { previous: actual } = b.spi_port(SpiId::One).components()[0].model
        else {
            panic!()
        };
        assert_eq!(actual, previous);
    }
}

// RM0008 §§9.3, 25.3. SPI2 samples PB13 and PB15 as floating inputs.
#[test]
fn wired_spi2_slave_inputs() {
    let mut s = common::program(&[0xe7fe]);
    s.bus_mut()
        .wire_spi((1, [5, 7, 6]), (2, [29, 31, 30]))
        .unwrap();
    for (a, v) in [
        (RCC_BASE + 24, 0x100c),
        (RCC_BASE + 28, 1 << 14),
        (GPIOA_BASE, 0xa4a44444),
        (GPIOB_BASE + 4, 0x4a444444),
        (SPI2_BASE, 0x240),
        (SPI2_BASE + 12, 0x92),
        (S, 0x344),
        (S + 12, 0x13),
    ] {
        s.cpu_write32(a, v).unwrap();
    }
    s.run_until(Tick(40));
    assert_eq!(s.cpu_read32(S + 12).unwrap(), 0x92);
    assert_eq!(s.cpu_read32(SPI2_BASE + 12).unwrap(), 0x13);
}

// RM0008 §25.3. A connected MISO makes SCK and MOSI observable at each half period.
#[test]
fn master_spi_gpio() {
    use mimop::bus::BusAccessor as _;
    let mut b = Stm32f103Bus::new(None);
    b.gpio_mut(PortId::A).set_external(6, Some(true));
    for (a, v) in [
        (RCC_BASE + 24, 4100),
        (GPIOA_BASE, 0xb4b44444),
        (S, 0x344),
        (S + 12, 0xa5),
    ] {
        b.write32(&(), a, v).unwrap();
    }
    for t in 1..=16 {
        b.set_now(Tick(t));
        let pads = b.read32(&(), GPIOA_BASE + 8).unwrap();
        assert_eq!(pads & 32 != 0, t % 2 == 1);
        if t % 2 == 1 {
            assert_eq!(pads & 128 != 0, 0xa5 & (128 >> (t / 2)) != 0);
        }
    }
    assert_eq!(b.read32(&(), S + 12).unwrap() & 255, 255);
}

// RM0008 §25.3. A passive probe preserves both frame phase and the attached device.
#[test]
fn passive_probe_mid_word() {
    for late in [false, true] {
        use mimop::bus::BusAccessor as _;
        let mut b = Stm32f103Bus::new(None);
        if !late {
            b.attach_spi_component(SpiId::One, SpiComponent::Loopback, None);
        }
        for (a, v) in [
            (RCC_BASE + 24, 4100),
            (GPIOA_BASE, 0xb4b44444),
            (S, 0x344),
            (S + 12, 0xa5),
        ] {
            b.write32(&(), a, v).unwrap();
        }
        b.set_now(Tick(5));
        if late {
            b.gpio_mut(PortId::A).set_external(6, Some(false));
        } else {
            assert_eq!(b.observe_spi_transfer(SpiId::One), Some(Tick(6)));
        }
        for t in 6..=16 {
            b.set_now(Tick(t));
            let pads = b.read32(&(), GPIOA_BASE + 8).unwrap();
            assert_eq!(pads & 32 != 0, t % 2 == 1);
            if t % 2 == 1 {
                assert_eq!(pads & 128 != 0, 0xa5 & (128 >> (t / 2)) != 0);
            }
        }
        assert_eq!(
            b.read32(&(), S + 12).unwrap() & 255,
            if late { 0xe0 } else { 0xa5 }
        );
    }
}
