use mimop::{bus::BusAccessor, state::SaveState, time::Tick};
use mimop_stm32g071::{
    bus::Stm32g071Bus,
    dma_map::*,
    gpio::PortId,
    i2c::{I2cComponent, I2cId},
    spi::{SpiComponent, SpiId},
    system::Stm32g071System,
};
const RCC: u32 = 0x40021000;
const SPI: u32 = 0x40013000;
const I2C: u32 = 0x40005400;
const PA: u32 = 0x50000000;

fn machine() -> Stm32g071System {
    let mut s = Stm32g071System::new(None);
    s.bus_mut()
        .load_flash(0, &[0, 0x90, 0, 0x20, 9, 0, 0, 8, 0xfe, 0xe7]);
    s.reset().unwrap();
    s
}

#[test]
fn decode_gate_reset_and_vectors() {
    for (base, en, bit, irq) in [
        (SPI, 64, 12, 25),
        (0x40003800, 60, 14, 26),
        (I2C, 60, 21, 23),
        (0x40005800, 60, 22, 24),
    ] {
        let mut s = machine();
        let ctrl = if irq >= 25 { 0x344 } else { 0x11 };
        s.cpu_write32(base, ctrl).unwrap();
        assert_eq!(s.cpu_read32(base).unwrap(), 0);
        s.cpu_write32(RCC + en, 1 << bit).unwrap();
        assert_eq!(s.cpu_read32(base).unwrap(), 0);
        s.cpu_write32(base, ctrl).unwrap();
        assert_eq!(s.cpu_read32(base).unwrap(), ctrl);
        s.cpu_write32(base + 4, if irq >= 25 { 0x1780 } else { 0x020020a0 })
            .unwrap();
        s.run_until(Tick(30));
        assert_eq!(s.scs().nvic.pending() & (15 << 23), 1 << irq);
        s.cpu_write32(RCC + en - 16, 1 << bit).unwrap();
        s.cpu_write32(RCC + en - 16, 0).unwrap();
        assert_eq!(s.cpu_read32(base).unwrap(), 0);
    }
}
#[test]
fn mux_assignments_and_invalid_channels() {
    assert_eq!(
        [
            I2C1_RX, I2C1_TX, I2C2_RX, I2C2_TX, SPI1_RX, SPI1_TX, SPI2_RX, SPI2_TX
        ],
        [10, 11, 12, 13, 16, 17, 18, 19]
    );
    for (req, addr, ccr) in [(17, SPI + 12, 1), (10, I2C + 40, 1), (16, SPI + 12, 17)] {
        let mut b = Stm32g071Bus::new(None);
        for (a, v) in [
            (RCC + 56, 1),
            (0x40020800, req),
            (0x40020010, addr),
            (0x40020014, 0x20000000),
            (0x4002000c, 1),
            (0x40020008, ccr),
        ] {
            b.write32(&(), a, v).unwrap();
        }
        assert!(b.halt_reason().unwrap().contains("DMA"));
    }
}
#[test]
fn kernel_clocks() {
    for (base, sel, ticks) in [(I2C, 0, 4), (I2C, 1, 2), (I2C, 2, 1), (I2C + 1024, 2, 4)] {
        let mut b = Stm32g071Bus::new(None);
        for (a, v) in [
            // HSIDIV divides SYSCLK but leaves the HSI16 kernel source intact.
            (RCC, (1 << 8) | (1 << 11)),
            (RCC + 8, 4 << 12),
            (RCC + 60, 3 << 21),
            (RCC + 84, sel << 12),
            (base, 1),
            (base + 4, 0x2000),
        ] {
            b.write32(&(), a, v).unwrap();
        }
        assert_eq!(b.next_event(), Some(Tick(ticks)));
    }
}
#[test]
fn frame_before_cs_edge_and_concurrent_restore() {
    let mut s = machine();
    let id = SpiId::Spi1;
    s.attach_spi_component(id, SpiComponent::Loopback, Some((PortId::A, 4)));
    s.attach_i2c_component(I2cId::I2c1, I2cComponent::register_file(80));
    for (a, v) in [
        (RCC + 52, 1),
        (PA, 256),
        (RCC + 64, 4096),
        (RCC + 60, 1 << 21),
        (SPI + 4, 0x1700),
        (SPI, 0x344),
        (I2C, 1),
        (I2C + 4, 0x020124a0),
    ] {
        s.cpu_write32(a, v).unwrap();
    }
    s.bus_mut().write8(&(), SPI + 12, 0x55).unwrap();
    s.run_until(Tick(10));
    let mut t = machine();
    t.restore_state(&s.save_state().unwrap()).unwrap();
    assert!(s.bus().next_event().is_some());
    assert_eq!(s.bus().next_event(), t.bus().next_event());
    for m in [&mut s, &mut t] {
        m.run_until(Tick(16));
        m.cpu_write32(PA + 24, 16).unwrap();
        assert_eq!(m.cpu_read32(SPI + 12).unwrap(), 0x55);
        assert!(!m.spi_port(id).components()[0].selected);
        m.cpu_write32(PA + 40, 16).unwrap();
        assert!(m.spi_port(id).components()[0].selected);
        m.run_until(Tick(41));
        assert_ne!(m.cpu_read32(I2C + 24).unwrap() & 32, 0);
    }
    assert_eq!(s.save_state().unwrap(), t.save_state().unwrap());
}
#[test]
fn i2s_only_on_spi1() {
    for (base, en, bit) in [(SPI, 64, 12), (0x40003800, 60, 14)] {
        let mut b = Stm32g071Bus::new(None);
        b.write32(&(), RCC + en, 1 << bit).unwrap();
        b.write32(&(), base + 28, 0xc06).unwrap();
        assert_eq!(b.halt_reason().is_some(), base == SPI);
    }
}

#[test]
fn mux_routes_both_directions_for_every_instance() {
    // RM0444 DMAMUX assignment table, also stm32-metapac 21 metadata_0316.
    for (rx, peripheral) in [
        (10, Serial::I2c(I2cId::I2c1)),
        (12, Serial::I2c(I2cId::I2c2)),
        (16, Serial::Spi(SpiId::Spi1)),
        (18, Serial::Spi(SpiId::Spi2)),
    ] {
        assert_eq!(serial_request(rx), Some((peripheral, false)));
        assert_eq!(serial_request(rx + 1), Some((peripheral, true)));
    }
}

#[test]
fn cs_follows_mode_odr_and_reset_and_keeps_attachments() {
    let mut s = machine();
    let id = SpiId::Spi2;
    let pb = PortId::B.base();
    s.cpu_write32(RCC + 52, 3).unwrap();
    s.cpu_write32(pb, 0).unwrap();
    s.attach_spi_component(id, SpiComponent::Loopback, Some((PortId::B, 4)));
    assert!(!s.spi_port(id).components()[0].selected);
    s.attach_spi_component(id, SpiComponent::Loopback, None);
    s.attach_i2c_component(I2cId::I2c2, I2cComponent::register_file(80));
    for (addr, value, selected) in [
        (pb, 256, true),
        (pb, 0, false),
        (pb + 20, 16, false),
        (pb, 256, false),
        (PA, 256, false),
        (pb + 20, 0, true),
        (pb + 20, 16, false),
        (RCC + 36, 2, false),
    ] {
        s.cpu_write32(addr, value).unwrap();
        let devices = s.spi_port(id).components();
        assert_eq!(devices[0].selected, selected);
        assert!(devices[1].selected);
    }
    s.reset().unwrap();
    assert_eq!(s.spi_port(id).components().len(), 2);
    assert_eq!(s.i2c_port(I2cId::I2c2).components().len(), 1);
}

#[test]
fn unsupported_i2c_modes_halt() {
    for (addr, value) in [(RCC + 84, 3 << 12), (I2C, 1 | (3 << 16))] {
        let mut b = Stm32g071Bus::new(None);
        b.write32(&(), RCC + 60, 1 << 21).unwrap();
        b.write32(&(), addr, value).unwrap();
        assert!(b.halt_reason().unwrap().contains("I2C"));
    }
}

#[test]
fn timer_output_can_change_cs_before_the_first_deadline() {
    let mut b = Stm32g071Bus::new(None);
    let id = SpiId::Spi1;
    b.attach_spi_component(id, SpiComponent::Loopback, Some((PortId::A, 6)));
    let tim3 = 0x4000_0400;
    for (addr, value) in [
        (RCC + 52, 1),
        (RCC + 60, 2),
        (PA + 32, 1 << 24),
        (PA, 2 << 12),
        (tim3 + 0x2c, 3),
        (tim3 + 0x34, 2),
        (tim3 + 0x18, 6 << 4),
        (tim3 + 0x20, 1),
        (tim3, 1),
    ] {
        b.write32(&(), addr, value).unwrap();
    }
    assert!(!b.spi_port(id).components()[0].selected);
    b.set_tick(Tick(2));
    assert!(b.spi_port(id).components()[0].selected);
}

#[test]
fn held_spi_irq_repends_until_disabled() {
    let mut s = machine();
    s.cpu_write32(RCC + 64, 4096).unwrap();
    s.cpu_write32(SPI, 0x344).unwrap();
    s.cpu_write32(SPI + 4, 0x780).unwrap();
    for (tick, expected) in [(4, true), (8, true), (12, false)] {
        if !expected {
            s.cpu_write32(SPI + 4, 0x700).unwrap();
        }
        s.cpu_write32(0xe000_e280, 1 << 25).unwrap();
        s.run_until(Tick(tick));
        assert_eq!(s.scs().nvic.pending() & (1 << 25) != 0, expected);
    }
}

#[test]
fn polling_tim6_preserves_spi_then_timer_deadlines() {
    let mut bus = Stm32g071Bus::new(None);
    const TIM6: u32 = 0x4000_1000;
    for (addr, value) in [
        (RCC + 60, 1 << 4),
        (RCC + 64, 1 << 12),
        (TIM6 + 0x2c, 31),
        (TIM6 + 0x0c, 1),
        (TIM6, 1),
        (SPI, 0x344),
    ] {
        bus.write32(&(), addr, value).unwrap();
    }
    bus.write8(&(), SPI + 12, 42).unwrap();
    for tick in 1..32 {
        bus.set_tick(Tick(tick));
        assert_eq!(bus.read32(&(), TIM6 + 0x10).unwrap() & 1, 0);
        assert_eq!(
            bus.next_event(),
            Some(Tick(if tick < 16 { 16 } else { 32 }))
        );
    }
    bus.set_tick(Tick(32));
    assert_eq!(bus.read32(&(), TIM6 + 0x10).unwrap() & 1, 1);
}

#[test]
fn invalid_nor_capacity_leaves_target_unchanged() {
    let mut source = machine();
    let mut model = SpiComponent::nor();
    let SpiComponent::Nor { flash, .. } = &mut model else {
        unreachable!()
    };
    flash.capacity = 0;
    source.attach_spi_component(SpiId::Spi1, model, None);
    let bytes = source.save_state().unwrap();
    let mut target = machine();
    let before = target.save_state().unwrap();
    assert!(matches!(
        target.restore_state(&bytes),
        Err(mimop::state::StateError::InvalidState(_))
    ));
    assert!(target.save_state().unwrap() == before);
}

#[test]
fn unavailable_i2c1_kernel_stalls_until_clock_returns() {
    for sel in [2, 3] {
        let mut b = Stm32g071Bus::new(None);
        for (a, v) in [
            (RCC, 0),
            (RCC + 60, 1 << 21),
            (RCC + 84, sel << 12),
            (I2C, 1),
            (I2C + 4, 0x2000),
        ] {
            b.write32(&(), a, v).unwrap();
        }
        assert_eq!(b.next_event(), None);
        b.set_tick(Tick(10));
        b.write32(&(), RCC, 1 << 8).unwrap();
        if sel == 3 {
            assert_eq!(b.next_event(), None);
            b.write32(&(), RCC + 84, 0).unwrap();
        }
        assert_eq!(b.next_event(), Some(Tick(12)));
    }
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
        let mut s = machine();
        s.cpu_write32(RCC + 0x34, 1).unwrap();
        s.cpu_write32(RCC + 0x40, 4096).unwrap();
        s.cpu_write32(PA, 0xa800).unwrap();
        s.cpu_write32(PA + 32, 0).unwrap();
        s.attach_spi_component_routed(
            SpiId::Spi1,
            SpiComponent::echo(),
            None,
            ((A, 5), Some((A, 7)), Some((A, 6))),
        );
        s.cpu_write32(SPI + 4, 0x1700).unwrap();
        s.cpu_write32(SPI, 0x344).unwrap();
        s.bus_mut().write8(&(), SPI + 12, 0xab).unwrap();
        s.run_until(Tick(tick));
        s.cpu_write32(PA, 0xa800 & !(3 << (pin * 2))).unwrap();
        s.run_until(Tick(20));
        assert_eq!(s.bus_mut().read8(&(), SPI + 12), Ok(received));
        let SpiComponent::Echo { previous: actual } = s.spi_port(SpiId::Spi1).components()[0].model
        else {
            panic!()
        };
        assert_eq!(actual, previous);
    }
}

// RM0444 §32.3 table 165 and §32.4 target reception, NOSTRETCH.
#[test]
fn host_write_survives_restore_and_random_run_boundaries() {
    let mut a = machine();
    a.cpu_write32(RCC + 60, 3 << 21).unwrap();
    a.cpu_write32(I2C + 0x400, 0xf40001).unwrap();
    assert_eq!(a.cpu_read32(I2C + 0x400).unwrap(), 1);
    a.cpu_write32(I2C + 8, 0x8050).unwrap();
    a.cpu_write32(I2C, 0x20001).unwrap();
    a.bus_mut()
        .i2c_transfer(
            mimop::board_io::I2cTransfer {
                bus: 1,
                address: 40,
                write: vec![37],
                read: 0,
                restart: false,
                hz: 100_000,
            },
            1_000_000,
        )
        .unwrap();
    a.run_until(Tick(123));
    let mut b = machine();
    b.restore_state(&a.save_state().unwrap()).unwrap();
    let mut seed = 123u32;
    while a.current_tick() < Tick(300) {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        for _ in 0..=seed % 17 {
            assert!(a.step_one());
        }
        b.run_until(a.current_tick());
        assert!(a.save_state().unwrap() == b.save_state().unwrap());
    }
    assert_eq!(a.bus_mut().take_i2c_result().unwrap().acks, [true, true]);
    assert_eq!(a.cpu_read32(I2C + 36).unwrap(), 37);
}

// RM0444 §32.4 SMBus PEC reception, slave byte control and DMA requests.
#[test]
fn slave_dma_captures_pec_even_when_nacked() {
    for pec in [0x11, 0x10] {
        let mut s = machine();
        for (a, v) in [
            (RCC + 56, 1),
            (RCC + 60, 1 << 21),
            (0x40020800, 10),
            (0x40020010, I2C + 36),
            (0x40020014, 0x20000000),
            (0x4002000c, 2),
            (0x40020008, 0x81),
            (I2C, 0xa18001),
        ] {
            s.cpu_write32(a, v).unwrap();
        }
        s.bus_mut()
            .i2c_transfer(
                mimop::board_io::I2cTransfer {
                    bus: 1,
                    address: 0x61,
                    write: vec![42, pec],
                    read: 0,
                    restart: false,
                    hz: 100_000,
                },
                1_000_000,
            )
            .unwrap();
        s.run_until(Tick(110));
        assert_ne!(s.cpu_read32(I2C + 24).unwrap() & 8, 0);
        s.cpu_write32(I2C + 4, 0x4020000).unwrap();
        s.cpu_write32(I2C + 28, 8).unwrap();
        s.run_until(Tick(400));
        assert_eq!(s.cpu_read32(0x4002000c).unwrap(), 0);
        assert_eq!(
            s.cpu_read32(0x20000000).unwrap() & 65535,
            42 | (u32::from(pec) << 8)
        );
        assert_eq!(
            s.bus_mut().take_i2c_result().unwrap().acks,
            [true, true, pec == 0x11]
        );
        assert_eq!(
            s.cpu_read32(I2C + 24).unwrap() & 0x820,
            if pec == 0x11 { 32 } else { 0x820 }
        );
    }
}

// RM0444 RCC_CCIPR.I2C2I2S1SEL and §35.7. Master clocked by SYSCLK.
#[test]
fn i2s_sysclk_stereo() {
    let mut b = Stm32g071Bus::new(None);
    for (a, v) in [
        (RCC + 52, 1),
        (PA, 0xaa00),
        (RCC + 64, 1 << 12),
        (SPI + 32, 2),
        (SPI + 28, 0xe00),
        (SPI + 12, 0x8000),
    ] {
        b.write32(&(), a, v).unwrap();
    }
    assert!(b.halt_reason().is_none());
    b.audio_port(SpiId::Spi1).unwrap();
    b.set_tick(Tick(2));
    assert_eq!(b.read32(&(), PA + 16).unwrap() & 0xa0, 0xa0);
    b.set_tick(Tick(4));
    assert_eq!(b.read32(&(), PA + 16).unwrap() & 0xa0, 0x80);
    b.write32(&(), SPI + 12, 0x7fff).unwrap();
    b.set_tick(Tick(128));
    let p = b.audio_port(SpiId::Spi1).unwrap();
    assert_eq!(p.take().unwrap().value, -32768);
    assert_eq!(p.take().unwrap().value, 32767);
    assert!(b.audio_port(SpiId::Spi2).is_none());
}

// RM0444 §35.5. A connected MISO makes SCK and MOSI observable at each half period.
#[test]
fn master_spi_gpio() {
    use mimop::bus::BusAccessor as _;
    let mut b = Stm32g071Bus::new(None);
    b.gpio_mut(PortId::A).set_external(6, Some(true));
    for (a, v) in [
        (RCC + 52, 1),
        (RCC + 64, 4096),
        (PA, 0xaa00),
        (SPI + 4, 0x1700),
        (SPI, 0x344),
        (SPI + 12, 0xa5),
    ] {
        b.write32(&(), a, v).unwrap();
    }
    for t in 1..=16 {
        b.set_tick(Tick(t));
        let pads = b.read32(&(), PA + 16).unwrap();
        assert_eq!(pads & 32 != 0, t % 2 == 1);
        if t % 2 == 1 {
            assert_eq!(pads & 128 != 0, 0xa5 & (128 >> (t / 2)) != 0);
        }
    }
    assert_eq!(b.read32(&(), SPI + 12).unwrap() & 255, 255);
}

// RM0444 §§5,35.7. The I2S_CKIN prescaler advances only on external clock cycles.
#[test]
fn external_audio_kernel() {
    let mut b = Stm32g071Bus::new(None);
    for (addr, v) in [
        (RCC + 52, 1),
        (RCC + 64, 1 << 12),
        (RCC + 0x54, 3 << 14),
        (PA + 36, 5 << 16),
        (PA, 2 << 24),
        (SPI + 32, 2),
        (SPI + 28, 0xe00),
        (SPI + 12, 0x1234),
    ] {
        b.write32(&(), addr, v).unwrap();
    }
    assert!(b.halt_reason().is_none());
    b.audio_port(SpiId::Spi1).unwrap();
    for i in 1..=62 {
        b.set_tick(Tick(i * 100));
        assert!(b.audio_port(SpiId::Spi1).unwrap().take().is_none());
        b.gpio_mut(PortId::A).set_external(12, Some(true));
        b.gpio_mut(PortId::A).set_external(12, Some(false));
    }
    let sample = b.audio_port(SpiId::Spi1).unwrap().take().unwrap();
    assert_eq!((sample.tick, sample.value), (Tick(6200), 0x1234));
}

// RM0444 §35.5.13. Choose the midpoint of the documented resynchronization interval.
#[test]
fn ti_miso_release() {
    for br in [0, 2, 5] {
        let mut b = Stm32g071Bus::new(None);
        for (a, v) in [
            (RCC + 52, 1),
            (RCC + 64, 4096),
            (PA, 0xaa00),
            (SPI + 4, 0x1710),
            (SPI, 64 | br << 3),
            (SPI + 12, 1),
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
        b.set_tick(Tick(due - 1));
        assert_ne!(b.read32(&(), PA + 16).unwrap() & 64, 0);
        b.set_tick(Tick(due));
        assert_eq!(b.read32(&(), PA + 16).unwrap() & 64, 0);
    }
}

// RM0444 §35.5. A passive probe preserves both frame phase and the attached device.
#[test]
fn passive_probe_mid_word() {
    for late in [false, true] {
        use mimop::bus::BusAccessor as _;
        let mut b = Stm32g071Bus::new(None);
        if !late {
            b.attach_spi_component(SpiId::Spi1, SpiComponent::Loopback, None);
        }
        for (a, v) in [
            (RCC + 52, 1),
            (RCC + 64, 4096),
            (PA, 0xaa00),
            (SPI + 4, 0x1700),
            (SPI, 0x344),
            (SPI + 12, 0xa5),
        ] {
            b.write32(&(), a, v).unwrap();
        }
        b.set_tick(Tick(5));
        if late {
            b.gpio_mut(PortId::A).set_external(6, Some(false));
        } else {
            assert_eq!(b.observe_spi_transfer(SpiId::Spi1), Some(Tick(6)));
        }
        for t in 6..=16 {
            b.set_tick(Tick(t));
            let pads = b.read32(&(), PA + 16).unwrap();
            assert_eq!(pads & 32 != 0, t % 2 == 1);
            if t % 2 == 1 {
                assert_eq!(pads & 128 != 0, 0xa5 & (128 >> (t / 2)) != 0);
            }
        }
        assert_eq!(
            b.read32(&(), SPI + 12).unwrap() & 255,
            if late { 0xe0 } else { 0xa5 }
        );
    }
}
