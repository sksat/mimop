mod common;
use common::*;
use mimop::{state::SaveState, time::Tick};
use mimop_stm32h743::{
    i2c::{I2cComponent, I2cId},
    memory_map::*,
    spi::{
        SpiComponent, SpiId,
        bit::{CFG2_MASTER, CFG2_SSOE},
    },
};

fn frame(b: &mut Bus, a: u32) {
    for (o, v) in [
        (8, 7),
        (12, CFG2_MASTER | CFG2_SSOE),
        (4, 1),
        (16, 9),
        (0, 1),
        (32, 0x65),
        (0, 513),
    ] {
        w(b, a + o, v)
    }
}
#[test]
fn gates_vectors_and_reset() {
    for id in SpiId::ALL {
        let mut b = bus();
        let a = id.base();
        let (en, bit) = id.gate();
        b.attach_spi_component(id, SpiComponent::Loopback, None);
        w(&mut b, a + 8, 12);
        assert_eq!(r(&mut b, a + 8), 0);
        w(&mut b, R + en, 1 << bit);
        assert_eq!(r(&mut b, a + 8) & 31, 7);
        if id.index() < 3 {
            pll(&mut b);
            w(&mut b, R, 0x1050001);
        }
        frame(&mut b, a);
        b.sync(Tick(100));
        assert_eq!(b.take_unsupported(), None);
        assert!(b.irq_line(id.irq()), "{id:?}");
        assert_eq!(r(&mut b, a + 48) & 255, 0x65);
        w(&mut b, R + en - 0x58, 1 << bit);
        assert!(!b.irq_line(id.irq()));
        w(&mut b, R + en - 0x58, 0);
        assert_eq!(r(&mut b, a + 12), 0);
        assert_eq!(b.spi_port(id).components().len(), 1);
    }
    for id in I2cId::ALL {
        let mut b = bus();
        let a = id.base();
        let (en, bit) = id.gate();
        assert_eq!(r(&mut b, a + 24), 0);
        w(&mut b, R + en, 1 << bit);
        w(&mut b, a, 0x91);
        w(&mut b, a + 4, 0x20a0);
        b.sync(Tick(30));
        assert!(b.irq_line(id.ev_irq()));
        assert!(!b.irq_line(id.er_irq()));
        w(&mut b, R + en - 0x58, 1 << bit);
        w(&mut b, R + en - 0x58, 0);
        assert_eq!(r(&mut b, a), 0);
    }
}
#[test]
fn kernels() {
    for id in [SpiId::Spi4, SpiId::Spi6] {
        let (en, bit) = id.gate();
        let (sel, shift) = if id == SpiId::Spi4 {
            (0x50, 16)
        } else {
            (0x58, 28)
        };
        for (src, t) in [(0, 32), (3, 16), (4, 256), (5, 128)] {
            let mut b = bus();
            w(&mut b, R, 0x50081);
            w(&mut b, R + 28, 0x400);
            w(&mut b, R + 32, 0x40);
            w(&mut b, R + sel, src << shift);
            w(&mut b, R + en, 1 << bit);
            frame(&mut b, id.base());
            assert_eq!(b.next_event(), Some(Tick(t)), "{id:?} {src}");
        }
    }
    let mut b = bus();
    w(&mut b, R + 0xf0, 4096);
    frame(&mut b, SpiId::Spi1.base());
    assert_eq!(b.next_event(), None);
    w(&mut b, R + 0x50, 3 << 12);
    assert_eq!(b.take_unsupported(), None);
    assert_eq!(b.next_event(), None);
}
#[test]
fn polling_restore() {
    for spi in [true, false] {
        let mut s = program(&[0x6808, if spi { 0x07c0 } else { 0x06c0 }, 0xd5fc, 0xe7fe]);
        let a = SpiId::Spi6.base();
        let i = I2cId::I2c4.base();
        s.cpu_mut().r[1] = if spi { a + 20 } else { i + 24 };
        s.attach_spi_component(SpiId::Spi6, SpiComponent::Loopback, None);
        let b = s.bus_mut();
        w(b, R + 244, 160);
        w(b, R, 129);
        w(b, R + 88, (4 << 28) | (3 << 8));
        if spi {
            frame(b, a)
        } else {
            w(b, i, 1);
            w(b, i + 4, 0x20a0)
        }
        s.run_until(Tick(60));
        let state = s.save_state().unwrap();
        let mut slow = program(&[0xe7fe]);
        slow.restore_state(&state).unwrap();
        s.run_until(Tick(600));
        while slow.current_tick() < s.current_tick() {
            assert!(slow.step_one())
        }
        assert!(s.poll_ff_ticks() > 0);
        assert!(slow.save_state().unwrap() == s.save_state().unwrap());
        if spi {
            assert_eq!(s.cpu_read32(a + 48).unwrap() & 255, 0x65)
        } else {
            assert_ne!(s.cpu_read32(i + 24).unwrap() & 16, 0)
        }
    }
}

const MEM: u32 = 0x3800_0000;
fn transfer(b: &mut Bus, d3: bool, ch: u32, req: u32, par: u32, mem: u32, n: u32, tx: bool) {
    let (mux, c, mode) = if d3 {
        (
            DMAMUX2_BASE,
            BDMA_BASE + 8 + 20 * ch,
            128 | u32::from(tx) << 4,
        )
    } else {
        (
            DMAMUX1_BASE,
            DMA1_BASE + 16 + 24 * ch,
            1024 | u32::from(tx) << 6,
        )
    };
    w(b, mux + 4 * ch, req);
    w(b, c + 4, n);
    w(b, c + 8, par);
    w(b, c + 12, mem);
    w(b, c, mode | 1);
    assert_eq!(b.take_unsupported(), None);
}
#[test]
fn duplex_dma() {
    for (id, rx, d3) in [(SpiId::Spi1, 37, false), (SpiId::Spi6, 11, true)] {
        let mut b = bus();
        let a = id.base();
        let (en, bit) = id.gate();
        if !d3 {
            pll(&mut b);
            w(&mut b, R, 0x1050001);
        }
        w(&mut b, R + en, 1 << bit);
        w(&mut b, R + 0xd8, 1);
        w(&mut b, R + 0xe0, 1 << 21);
        b.attach_spi_component(id, SpiComponent::Loopback, None);
        w(&mut b, MEM, 0x87654321);
        transfer(&mut b, d3, 0, rx, a + 48, MEM + 4, 4, false);
        transfer(&mut b, d3, 1, rx + 1, a + 32, MEM, 4, true);
        for (o, v) in [
            (8, 0xc007),
            (12, CFG2_MASTER | CFG2_SSOE),
            (4, 4),
            (0, 1),
            (0, 513),
        ] {
            w(&mut b, a + o, v)
        }
        b.sync(Tick(200));
        assert_eq!(b.take_unsupported(), None);
        assert_eq!(r(&mut b, MEM + 4), 0x87654321);
    }
}
#[test]
fn eeprom_dma() {
    for (id, rx, d3) in [(I2cId::I2c1, 33, false), (I2cId::I2c4, 13, true)] {
        let mut b = bus();
        let a = id.base();
        let (en, bit) = id.gate();
        w(&mut b, R + en, 1 << bit);
        w(&mut b, R + 0xd8, 1);
        w(&mut b, R + 0xe0, 1 << 21);
        b.attach_i2c_component(id, I2cComponent::eeprom24(80, 256, 8, 1));
        w(&mut b, MEM, 0x123406);
        w(&mut b, a, 0xc001);
        transfer(&mut b, d3, 0, rx + 1, a + 40, MEM, 3, true);
        w(&mut b, a + 4, 0x20320a0);
        b.sync(Tick(100));
        transfer(&mut b, d3, 1, rx + 1, a + 40, MEM, 1, true);
        w(&mut b, a + 4, 0x120a0);
        b.sync(Tick(200));
        transfer(&mut b, d3, 2, rx, a + 36, MEM + 4, 2, false);
        w(&mut b, a + 4, 0x20224a0);
        b.sync(Tick(300));
        assert_eq!(b.take_unsupported(), None);
        assert_eq!(r(&mut b, MEM + 4), 0x1234);
    }
}

#[test]
fn i2c_bit_timing_and_clock_restart() {
    for id in I2cId::ALL {
        for (src, bit_ticks) in [(0, 12), (2, 6), (3, 96)] {
            let mut b = bus();
            let (en, bit) = id.gate();
            let (reg, shift) = id.selector();
            w(&mut b, R, 1);
            w(&mut b, R + 28, 0x40);
            w(&mut b, R + 32, 0x40);
            w(&mut b, R + reg, src << shift);
            w(&mut b, R + en, 1 << bit);
            let a = id.base();
            w(&mut b, a + 16, 0x202);
            w(&mut b, a, 1);
            w(&mut b, a + 4, 0x20a0);
            if src == 3 {
                assert_eq!(b.next_event(), None);
                w(&mut b, R, 129);
            }
            assert_eq!(b.next_event(), Some(Tick(bit_ticks)));
            b.sync(Tick(bit_ticks));
            assert_eq!(b.next_event(), Some(Tick(10 * bit_ticks)));
            b.sync(Tick(10 * bit_ticks));
            assert_ne!(r(&mut b, a + 24) & 16, 0);
            assert_eq!(b.take_unsupported(), None);
        }
    }
}
#[test]
fn fractional_pll_ratios() {
    let mut b = bus();
    pll(&mut b);
    w(&mut b, R + 40, 0x404042);
    for i in 0..3 {
        w(&mut b, R + 48 + 8 * i, 199 | 512 | (2 << 16) | (4 << 24));
        w(&mut b, R + 52 + 8 * i, (i + 1) << 3);
    }
    w(&mut b, R + 44, 0x1ff0555);
    w(&mut b, R, 0x15050001);
    w(&mut b, R + 16, 3);
    w(&mut b, R + 240, 0x3000);
    w(&mut b, R + 232, 1 << 21);
    w(&mut b, R + 80, (1 << 12) | (2 << 16));
    w(&mut b, R + 84, 1 << 12);
    let v = 200 * 8192u64;
    for ((n, d), frac, div) in [
        (b.rcc().spi_ratio(SpiId::Spi1).unwrap().unwrap(), 2, 2),
        (b.rcc().spi_ratio(SpiId::Spi4).unwrap().unwrap(), 3, 3),
        (b.rcc().i2c_ratio(I2cId::I2c1).unwrap(), 3, 5),
    ] {
        assert_eq!(n * 2 * (v + frac), d * div * (v + 1));
    }
    assert_eq!(b.take_unsupported(), None);
}
#[test]
fn cs_and_devices_survive_restore_and_reset() {
    use mimop_stm32h743::gpio::PortId;
    let mut s = program(&[0xe7fe]);
    let id = SpiId::Spi6;
    let g = GPIOA_BASE + 6 * 1024;
    s.cpu_write32(R + 224, 1 << 6).unwrap();
    s.cpu_write32(g, 0).unwrap();
    s.attach_spi_component(id, SpiComponent::Loopback, Some((PortId::G, 15)));
    s.attach_i2c_component(I2cId::I2c4, I2cComponent::register_file(80));
    assert!(!s.spi_port(id).components()[0].selected);
    assert!(!s.fork().unwrap().spi_port(id).components()[0].selected);
    s.cpu_write32(g, 1 << 30).unwrap();
    assert!(s.spi_port(id).components()[0].selected);
    s.cpu_write32(g + 20, 1 << 15).unwrap();
    assert!(!s.spi_port(id).components()[0].selected);
    let mut copy = s.fork().unwrap();
    copy.cpu_write32(g + 20, 0).unwrap();
    assert!(copy.spi_port(id).components()[0].selected);
    copy.reset().unwrap();
    assert!(!copy.spi_port(id).components()[0].selected);
    assert_eq!(copy.i2c_port(I2cId::I2c4).components().len(), 1);
}
#[test]
fn unsupported_modes_halt() {
    for (addr, value, reason) in [
        (SpiId::Spi6.base(), 1, "SPI6 SPI DSIZE"),
        (I2cId::I2c4.base() + 4, 1 << 13, "I2C4 I2C START"),
    ] {
        let mut s = program(&[0x6008]);
        s.cpu_write32(R + 244, 160).unwrap();
        if addr == SpiId::Spi6.base() {
            s.cpu_write32(addr + 8, 1).unwrap();
        }
        s.cpu_mut().r[..2].copy_from_slice(&[value, addr]);
        assert!(!s.step_one());
        assert!(
            s.halt_reason()
                .unwrap()
                .contains(&format!("unsupported STM32H743 {reason}"))
        );
    }
}
#[test]
fn nvic_ev_er_and_spi() {
    let mut s = program(&[0xe7fe]);
    s.cpu_write32(R + 244, 160).unwrap();
    frame(s.bus_mut(), SpiId::Spi6.base());
    let a = I2cId::I2c4.base();
    s.cpu_write32(a, 0x91).unwrap();
    s.cpu_write32(a + 4, 0x20a0).unwrap();
    s.run_until(Tick(30));
    assert_eq!(s.cpu_read32(0xe000_e208).unwrap() & 0x80400000, 0x80400000);
    assert_eq!(s.cpu_read32(0xe000_e20c).unwrap() & 1, 0);
}

#[test]
fn packed_dma_and_residual_packet() {
    for d3 in [false, true] {
        for size in [1, 2] {
            let mut b = bus();
            let (id, mux, c, mode) = if d3 {
                w(&mut b, R + 0xe0, 1 << 21);
                (
                    SpiId::Spi6,
                    DMAMUX2_BASE,
                    BDMA_BASE + 8,
                    0x91 | (size << 8) | (size << 10),
                )
            } else {
                w(&mut b, R + 0xd8, 2);
                (
                    SpiId::Spi4,
                    DMAMUX1_BASE + 32,
                    DMA2_BASE + 16,
                    0x441 | (size << 11),
                )
            };
            let (en, bit) = id.gate();
            w(&mut b, R + en, 1 << bit);
            let a = id.base();
            b.attach_spi_component(id, SpiComponent::Loopback, None);
            // FTHLV=4, TSIZE=3. Only EOT can assert the residual RX request.
            w(&mut b, a + 8, 0xc067);
            w(&mut b, a + 12, CFG2_MASTER | CFG2_SSOE);
            w(&mut b, a + 4, 3);
            w(&mut b, MEM, 0x87654321);
            let rx = u32::from(id.dma_rx());
            for (stream, request, par, mem, cr) in [
                (0, rx + 1, a + 32, MEM, mode),
                (1, rx, a + 48, MEM + 4, mode & !0x50),
            ] {
                let reg = c + stream * if d3 { 20 } else { 24 };
                w(&mut b, mux + stream * 4, request);
                w(&mut b, reg + 4, 4 >> size);
                w(&mut b, reg + 8, par);
                w(&mut b, reg + 12, mem);
                w(&mut b, reg, cr);
            }
            w(&mut b, a, 513);
            b.sync(Tick(100));
            assert_eq!(b.take_unsupported(), None);
            assert_eq!(r(&mut b, MEM + 4), 0x654321, "{id:?} {size}");
        }
    }
}
#[test]
fn bdma_wrong_par_does_not_acknowledge() {
    let mut b = bus();
    w(&mut b, R + 224, 1 << 21);
    w(&mut b, R + 244, 160);
    w(&mut b, SPI6_BASE + 8, 0x8007);
    transfer(&mut b, true, 0, 12, I2C4_BASE + 40, MEM, 1, true);
    b.sync(Tick(100));
    assert_eq!(r(&mut b, BDMA_BASE + 12), 1);
}
#[test]
fn poll_windows_and_consuming_registers() {
    use mimop::bus::AccessWidth::Word;
    use mimop_cortex_m::v7m::bus::PollBus;
    let mut b = bus();
    w(&mut b, R + 244, 160);
    frame(&mut b, SPI6_BASE);
    w(&mut b, I2C4_BASE, 1);
    w(&mut b, I2C4_BASE + 4, 0x20a0);
    for a in [
        SPI6_BASE + 32,
        SPI6_BASE + 48,
        I2C4_BASE + 36,
        I2C4_BASE + 40,
    ] {
        assert!(!b.is_poll_register(a, Word));
    }
    for (a, end) in [(SPI6_BASE + 20, 16), (I2C4_BASE + 24, 2)] {
        assert_eq!(
            b.poll_value(a, Word, Tick(0)),
            Some((r(&mut b, a), Tick(end)))
        );
    }
    w(&mut b, R + 224, 1 << 21);
    assert_eq!(
        b.poll_value(SPI6_BASE + 20, Word, Tick(0)).unwrap().1,
        Tick(2)
    );
    w(&mut b, R + 0xd8, 1);
    assert_eq!(b.poll_value(DMA1_BASE, Word, Tick(0)), Some((0, Tick(2))));
    assert!(!b.is_poll_register(DMA1_BASE + 8, Word));
    for a in [SPI6_BASE + 84, I2C4_BASE + 44] {
        assert!(b.read32(&(), a).is_err());
    }
}

#[test]
fn bdma_step_and_bulk_agree_mid_frame() {
    let mut s = program(&[0xe7fe]);
    s.attach_spi_component(SpiId::Spi6, SpiComponent::Loopback, None);
    let b = s.bus_mut();
    w(b, R + 224, 1 << 21);
    w(b, R + 244, 32);
    w(b, R + 0xa8, 33);
    for n in 0..6 {
        w(b, MEM + 4 * n, 0x76543210 + n);
    }
    transfer(b, true, 0, 11, SPI6_BASE + 48, MEM + 32, 24, false);
    transfer(b, true, 1, 12, SPI6_BASE + 32, MEM, 24, true);
    for (off, value) in [
        (12, CFG2_MASTER | CFG2_SSOE),
        (4, 24),
        (8, 0xc007),
        (0, 513),
    ] {
        w(b, SPI6_BASE + off, value);
    }
    s.run_until(Tick(51));
    let mut slow = s.fork().unwrap();
    s.run_until(Tick(400));
    while slow.current_tick() < Tick(400) {
        assert!(slow.step_one());
    }
    assert!(s.save_state().unwrap() == slow.save_state().unwrap());
    for n in 0..6 {
        assert_eq!(s.cpu_read32(MEM + 32 + 4 * n), Ok(0x76543210 + n));
    }
}

#[test]
fn spi1_nss_selects_pa4_only_during_transaction() {
    use mimop_stm32h743::gpio::PortId;
    let mut b = bus();
    pll(&mut b);
    w(&mut b, R, 0x1050001);
    w(&mut b, R + 0xe0, 1);
    w(&mut b, R + 0xf0, 1 << 12);
    w(&mut b, GPIOA_BASE + 0x20, 5 << 16);
    w(&mut b, GPIOA_BASE, 2 << 8);
    let id = SpiId::Spi1;
    b.attach_spi_component(id, SpiComponent::Loopback, Some((PortId::A, 4)));
    let a = id.base();
    w(&mut b, a + 12, (1 << 22) | (1 << 29));
    w(&mut b, a + 4, 1);
    w(&mut b, a, 1);
    assert!(!b.spi_port(id).components()[0].selected);
    w(&mut b, a + 32, 0x65);
    w(&mut b, a, 513);
    assert!(b.spi_port(id).components()[0].selected);
    b.sync(Tick(100));
    assert!(!b.spi_port(id).components()[0].selected);
    assert_eq!(r(&mut b, a + 48) & 255, 0x65);
}

fn route_nss(
    b: &mut Bus,
    id: SpiId,
    port: mimop_stm32h743::gpio::PortId,
    pin: usize,
    af: u32,
    cfg: u32,
) {
    use mimop_stm32h743::spi::bit::*;
    let (en, bit) = id.gate();
    w(b, R + en, 1 << bit);
    if id.index() < 3 {
        pll(b);
        w(b, R, 0x1050001);
    }
    w(b, R + 0xe0, 1 << port as u32);
    let gpio = GPIOA_BASE + 1024 * port as u32;
    w(b, gpio + 0x20 + 4 * (pin as u32 / 8), af << (4 * (pin % 8)));
    w(b, gpio, 2 << (2 * pin));
    w(b, id.base() + 12, CFG2_MASTER | CFG2_SSOE | cfg);
}

#[test]
fn routed_nss_selects_through_last_frame_on_every_pad() {
    for &(port, pin, af, id) in mimop_stm32h743::spi::NSS_PINS {
        let mut b = bus();
        route_nss(&mut b, id, port, pin, af, 0);
        b.attach_spi_component(id, SpiComponent::Loopback, Some((port, pin)));
        let a = id.base();
        w(&mut b, a + 4, 1);
        w(&mut b, a, 1);
        assert!(
            !b.spi_port(id).components()[0].selected,
            "{id:?} {port:?}{pin}"
        );
        w(&mut b, a + 32, 0x65);
        w(&mut b, a, 513);
        assert!(b.spi_port(id).components()[0].selected);
        b.sync(Tick(100));
        assert!(!b.spi_port(id).components()[0].selected);
        assert_eq!(r(&mut b, a + 48) & 255, 0x65);
    }
}

#[test]
fn spi6_active_high_endless_nss_survives_restore_until_suspend_or_disable() {
    use mimop_stm32h743::{gpio::PortId::G, spi::bit::*};
    let mut s = program(&[0xe7fe]);
    let b = s.bus_mut();
    let a = SPI6_BASE;
    let high = |b: &Bus| b.gpio(G).pad_levels() & (1 << 8) != 0;
    route_nss(b, SpiId::Spi6, G, 8, 5, CFG2_SSIOP);
    assert!(!high(b));
    w(b, a, CR1_SPE);
    w(b, a + 32, 0x65);
    w(b, a, CR1_SPE | CR1_CSTART);
    s.run_until(Tick(8));
    assert!(high(s.bus()));
    let state = s.save_state().unwrap();
    for stop in [0, CR1_SPE | CR1_CSUSP] {
        let mut copy = program(&[0xe7fe]);
        copy.restore_state(&state).unwrap();
        assert!(high(copy.bus()));
        copy.run_until(Tick(100));
        let b = copy.bus_mut();
        assert!(high(b));
        w(b, a + 32, 0x66);
        w(b, a, stop);
        assert_eq!(high(b), stop != 0);
        b.sync(Tick(200));
        assert!(!high(b));
    }
}

#[test]
fn software_management_and_mux_change_release_nss() {
    use mimop_stm32h743::{gpio::PortId::B, spi::bit::*};
    let mut b = bus();
    route_nss(&mut b, SpiId::Spi2, B, 12, 5, 0);
    let high = |b: &Bus| b.gpio(B).pad_levels() & (1 << 12) != 0;
    assert!(high(&b));
    let cfg = CFG2_MASTER | CFG2_SSOE;
    w(&mut b, SPI2_BASE + 12, cfg | CFG2_SSM);
    assert!(!high(&b));
    w(&mut b, SPI2_BASE + 12, cfg);
    assert!(high(&b));
    w(&mut b, GPIOA_BASE + 1024 + 0x24, 0);
    assert!(!high(&b));
}

#[test]
fn spi123_per_ck_sources() {
    let mut b = bus();
    w(&mut b, R, 0x50081);
    w(&mut b, R + 0x50, 4 << 12);
    w(&mut b, R + 0xf0, 1 << 12);
    for (sel, ratio) in [(0, 1), (1, 16), (2, 8)] {
        w(&mut b, R + 0x4c, sel << 28);
        assert_eq!(b.rcc().spi_ratio(SpiId::Spi1), Ok(Some((ratio, 1))));
        assert_eq!(b.take_unsupported(), None);
    }
    w(&mut b, R + 0x4c, 3 << 28);
    halt(&mut b, "reserved RCC_D1CCIPR.CKPERSEL");
}

#[test]
fn stop_preserves_in_flight_spi_and_i2c_phases() {
    let mut s = program(&[0xbf20, 0xe7fe]);
    let spi = SpiId::Spi4;
    let i2c = I2cId::I2c1;
    s.attach_spi_component(spi, SpiComponent::Loopback, None);
    for (en, bit) in [spi.gate(), i2c.gate()] {
        s.cpu_write32(R + en, 1 << bit).unwrap();
    }
    s.cpu_write32(0xe000ed10, 4).unwrap();
    s.cpu_write32(0x58000084, 1).unwrap();
    frame(s.bus_mut(), spi.base());
    s.cpu_write32(i2c.base(), 0x91).unwrap();
    s.cpu_write32(i2c.base() + 4, 0x20a0).unwrap();
    s.run_until(Tick(1000));
    assert!(s.is_sleeping());
    assert_eq!(s.bus().next_event(), None);
    let mut copy = s.fork().unwrap();
    for m in [&mut s, &mut copy] {
        assert!(!m.bus().irq_line(spi.irq()));
        assert!(!m.bus().irq_line(i2c.ev_irq()));
        m.cpu_write32(0x58000008, 1).unwrap();
        m.run_until(Tick(1030));
        assert!(m.bus().irq_line(spi.irq()));
        assert!(m.bus().irq_line(i2c.ev_irq()));
        assert_eq!(m.cpu_read32(spi.base() + 48).unwrap() & 255, 0x65);
    }
    assert!(s.save_state().unwrap() == copy.save_state().unwrap());
}

#[test]
fn routed_spi_frame_boundary() {
    use mimop_stm32h743::gpio::PortId::E;
    for (tick, pin, received, previous) in [
        (16, 2, 0, 0x65),
        (15, 2, 0xff, 0),
        (15, 5, 0xff, 0x65),
        (15, 6, 0, 0xff),
    ] {
        let mut b = bus();
        let id = SpiId::Spi4;
        let (en, bit) = id.gate();
        w(&mut b, R + en, 1 << bit);
        w(&mut b, R + 0xe0, 1 << 4);
        w(&mut b, E.base(), 0x2820);
        w(&mut b, E.base() + 32, 0x05500500);
        b.attach_spi_component_routed(
            id,
            SpiComponent::echo(),
            None,
            ((E, 2), Some((E, 6)), Some((E, 5))),
        );
        frame(&mut b, id.base());
        b.sync(Tick(tick));
        w(&mut b, E.base() + 32, 0x05500500 & !(15 << (4 * pin)));
        b.sync(Tick(20));
        assert_eq!(r(&mut b, id.base() + 48) & 255, received);
        let SpiComponent::Echo { previous: actual } = b.spi_port(id).components()[0].model else {
            panic!()
        };
        assert_eq!(actual, previous);
    }
}

proptest::proptest! {
    #![proptest_config(proptest::test_runner::Config::with_cases(12))]
    // RM0433 §50.4.11, §50.11.2. Restore with a word in the shifter.
    #[test]
    fn reload_replay(split in 1u64..16, end in 17u64..100, payload in proptest::prelude::any::<u32>()) {
        use mimop_stm32h743::spi::bit::*;
        let mut s = program(&[0xe7fe]);
        let id = SpiId::Spi6;
        let a = id.base();
        s.attach_spi_component(id, SpiComponent::Loopback, None);
        let b = s.bus_mut();
        let (en, bit) = id.gate();
        w(b, R + en, 1 << bit);
        for (off, value) in [(8,7), (12,CFG2_MASTER | CFG2_SSOE), (4,2 | (2 << 16)),
            (16,IER_TSERFIE), (0,CR1_SPE), (32,payload), (32,payload >> 16), (0,CR1_SPE | CR1_CSTART)] {
            w(b, a + off, value);
        }
        s.run_until(Tick(split));
        let mut slow = program(&[0xe7fe]);
        slow.restore_state(&s.save_state().unwrap()).unwrap();
        for t in [end, 120] {
            s.run_until(Tick(t));
            while slow.current_tick() < s.current_tick() {
                assert!(slow.step_one());
            }
            assert!(slow.save_state().unwrap() == s.save_state().unwrap());
        }
        assert_eq!(r(s.bus_mut(), a+20) & (SR_EOT | SR_TSERF), SR_EOT | SR_TSERF);
        assert_eq!(r(s.bus_mut(), a+48), payload);
    }
}

// RM0433 §§50.4.7 and 50.5.2. A peer takes the bus before the first frame ends.
#[test]
fn pad_nss_mode_fault_aborts_the_shifter() {
    use mimop_stm32h743::{gpio::PortId::G, spi::bit::*};
    for active in [false, true] {
        let mut b = bus();
        route_nss(&mut b, SpiId::Spi6, G, 8, 5, 0);
        b.gpio_mut(G).set_external(8, Some(!active));
        let a = SPI6_BASE;
        w(
            &mut b,
            a + 12,
            CFG2_MASTER | if active { CFG2_SSIOP } else { 0 },
        );
        w(&mut b, a + 16, IER_MODFIE);
        w(&mut b, a, CR1_SPE);
        w(&mut b, a + 32, 0x55);
        w(&mut b, a, CR1_SPE | CR1_CSTART);
        b.sync(Tick(7));
        assert_eq!(r(&mut b, a + 20) & SR_MODF, 0);
        b.gpio_mut(G).set_external(8, Some(active));
        b.sync(Tick(8));
        assert!(b.irq_line(SpiId::Spi6.irq()));
        assert_ne!(r(&mut b, a + 20) & SR_MODF, 0);
        assert_eq!(r(&mut b, a) & (CR1_SPE | CR1_CSTART), 0);
        assert_eq!(r(&mut b, a + 12) & CFG2_MASTER, 0);
        b.sync(Tick(32));
        assert_eq!(r(&mut b, a + 20) & SR_RXP, 0);
    }
}

// RM0433 §§50.4.7–8. NSS qualifies the clock, and only the selected sample edge shifts data.
#[test]
fn external_spi6_edges_and_midword_deselect() {
    use mimop_stm32h743::{gpio::PortId::G, spi::bit::*};
    for cpol in [false, true] {
        for cpha in [false, true] {
            let mut b = bus();
            let a = SPI6_BASE;
            route_nss(&mut b, SpiId::Spi6, G, 8, 5, 0);
            w(&mut b, GPIOA_BASE + 6 * 1024 + 0x24, 0x05550005);
            w(&mut b, GPIOA_BASE + 6 * 1024, 0x2a020000);
            b.gpio_mut(G).set_external(8, Some(true));
            b.gpio_mut(G).set_external(13, Some(cpol));
            let mode = (u32::from(cpol) * CFG2_CPOL) | (u32::from(cpha) * CFG2_CPHA);
            w(&mut b, a + 12, mode);
            w(&mut b, a + 16, IER_RXPIE);
            w(&mut b, a, CR1_SPE);
            w(&mut b, a + 32, 0x5a5a5a5a);
            let mut tick = 0;
            let mut drive = |b: &mut Bus, pin, high| {
                b.gpio_mut(G).set_external(pin, Some(high));
                tick += 1;
                b.sync(Tick(tick));
            };
            for bits in [3, 8] {
                drive(&mut b, 8, false);
                for bit in (0..bits).rev() {
                    let data = 0x96 & (1 << bit) != 0;
                    drive(&mut b, 14, data);
                    assert!(!b.irq_line(SpiId::Spi6.irq()));
                    drive(&mut b, 13, !cpol);
                    assert_eq!(
                        b.gpio(G).pad_levels() & (1 << 12) != 0,
                        0x5a & (1 << (8 - bits + bit)) != 0
                    );
                    if !cpha {
                        drive(&mut b, 14, !data);
                    }
                    drive(&mut b, 13, cpol);
                }
                drive(&mut b, 8, true);
                assert_eq!(b.irq_line(SpiId::Spi6.irq()), bits == 8);
            }
            assert_eq!(r(&mut b, a + 48), 0x96);
        }
    }
}

// RM0433 §50.4.8. At BR=0 each half-period spans one kernel clock.
#[test]
fn spi6_observed_master_edges() {
    use mimop_stm32h743::{gpio::PortId::G, spi::bit::*};
    for mode in [0, CFG2_CPHA, CFG2_CPOL, CFG2_CPOL | CFG2_CPHA] {
        let mut b = bus();
        let a = SPI6_BASE;
        route_nss(&mut b, SpiId::Spi6, G, 8, 5, mode);
        w(&mut b, GPIOA_BASE + 6 * 1024 + 0x24, 0x05550005);
        w(&mut b, GPIOA_BASE + 6 * 1024, 0x2a020000);
        b.gpio_mut(G).set_external(12, Some(false));
        frame_with_mode(&mut b, a, mode);
        if mode & CFG2_CPHA == 0 {
            assert_ne!(b.gpio(G).pad_levels() & (1 << 14), 0);
        }
        for edge in 1..=16 {
            let bit = 7 - (edge - 1) / 2;
            let leading = edge % 2 != 0;
            let sample = leading == (mode & CFG2_CPHA == 0);
            b.gpio_mut(G)
                .set_external(12, Some(sample && 0x97 & (1 << bit) != 0));
            assert_eq!(b.next_event(), Some(Tick(edge)));
            b.sync(Tick(edge));
            let levels = b.gpio(G).pad_levels();
            assert_eq!(levels & (1 << 13) != 0, leading != (mode & CFG2_CPOL != 0));
            if leading {
                assert_eq!(levels & (1 << 14) != 0, 0xa6 & (1 << bit) != 0);
            }
            assert_eq!(r(&mut b, a + 20) & SR_EOT != 0, edge == 16);
        }
        assert_eq!(r(&mut b, a + 48), 0x97);
    }
}

fn frame_with_mode(b: &mut Bus, a: u32, mode: u32) {
    use mimop_stm32h743::spi::bit::*;
    w(b, a + 12, CFG2_MASTER | CFG2_SSOE | mode);
    w(b, a + 4, 1);
    w(b, a, CR1_SPE);
    w(b, a + 32, 0xa6);
    w(b, a, CR1_SPE | CR1_CSTART);
}

// RM0433 §50.4.4 and §50.4.8. Loop back the two alternate-function routes.
#[test]
fn spi6_and_spi4_share_clock_and_data() {
    use mimop_stm32h743::{
        gpio::PortId::{E, G},
        spi::bit::*,
    };
    let mut b = bus();
    route_nss(&mut b, SpiId::Spi6, G, 8, 5, 0);
    w(&mut b, GPIOA_BASE + 6 * 1024 + 0x24, 0x05550005);
    w(&mut b, GPIOA_BASE + 6 * 1024, 0x2a020000);
    let (en, bit) = SpiId::Spi4.gate();
    w(&mut b, R + en, 1 << bit);
    w(&mut b, R + 0xe0, 0x50);
    w(&mut b, GPIOA_BASE + 4 * 1024 + 0x20, 0x05500500);
    w(&mut b, GPIOA_BASE + 4 * 1024, 0x2820);
    b.wire_spi((6, [109, 110, 108]), (4, [66, 70, 69])).unwrap();
    w(&mut b, SPI4_BASE + 12, CFG2_SSM);
    w(&mut b, SPI4_BASE, CR1_SPE);
    w(&mut b, SPI4_BASE + 32, 0x39);
    frame_with_mode(&mut b, SPI6_BASE, 0);
    for edge in 1..=16 {
        b.sync(Tick(edge));
        assert_eq!(b.gpio(G).pad_levels() & (1 << 13) != 0, edge % 2 != 0);
        assert_eq!(b.gpio(E).pad_levels() & (1 << 2) != 0, edge % 2 != 0);
    }
    assert_eq!(r(&mut b, SPI4_BASE + 48), 0xa6);
    assert_eq!(r(&mut b, SPI6_BASE + 48), 0x39);
}

// RM0433 §§50.9.7, 50.9.9, DS12110 AF5. PER_CK supplies SPI1 at CPU rate.
#[test]
fn i2s_clock_pads_before_and_after_start() {
    use mimop_stm32h743::{
        gpio::PortId::{A, C},
        spi::bit::*,
    };
    let mut b = bus();
    w(&mut b, R + 0x50, 4 << 12);
    w(&mut b, R + 0xf0, 1 << 12);
    w(&mut b, R + 0xe0, 5);
    for (port, afr, mode) in [(0, 0x55550000, 0xaa00), (2, 0x50000, 0x200)] {
        w(&mut b, GPIOA_BASE + 1024 * port + 32, afr);
        w(&mut b, GPIOA_BASE + 1024 * port, mode);
    }
    let a = SPI1_BASE;
    w(&mut b, a + 0x50, 5 | (2 << 16) | I2SCFGR_MCKOE);
    assert_eq!(b.take_unsupported(), None);
    b.sync(Tick(2));
    assert_ne!(b.gpio(C).pad_levels() & 16, 0);
    b.sync(Tick(4));
    assert_eq!(b.gpio(C).pad_levels() & 16, 0);
    w(&mut b, a, CR1_SPE);
    w(&mut b, a + 32, 0x1234abcd);
    w(&mut b, a, CR1_SPE | CR1_CSTART);
    b.sync(Tick(20));
    assert_ne!(b.gpio(A).pad_levels() & 32, 0);
    b.sync(Tick(36));
    assert_eq!(b.gpio(A).pad_levels() & 32, 0);
    b.sync(Tick(132));
    assert_eq!(b.gpio(A).pad_levels() & 16, 0);
    b.sync(Tick(164));
    assert_ne!(b.gpio(A).pad_levels() & 128, 0);
}

proptest::proptest! {
    #![proptest_config(proptest::test_runner::Config::with_cases(8))]
    // RM0433 §§50.9.7–9. Compare a mid-slot restart with batched execution.
    #[test]
    fn audio_replay(split in 24u64..68, end in 86u64..140, payload in proptest::prelude::any::<u32>()) {
        use mimop_stm32h743::spi::bit::*;
        let mut s = program(&[0xe7fe]);
        let b = s.bus_mut();
        b.audio_port(SpiId::Spi1).unwrap();
        w(b, R+0x50,4<<12);
        w(b,R+0xf0,1<<12);
        w(b,SPI1_BASE+0x50,5|(2<<16));
        w(b,SPI1_BASE,CR1_SPE);
        w(b,SPI1_BASE+32,payload);
        w(b,SPI1_BASE,CR1_SPE|CR1_CSTART);
        s.run_until(Tick(split));
        let mut slow=program(&[0xe7fe]);
        slow.restore_state(&s.save_state().unwrap()).unwrap();
        for t in [end,155] {
            s.run_until(Tick(t));
            while slow.current_tick()<s.current_tick(){
                assert!(slow.step_one());
            }
            assert!(slow.save_state().unwrap()==s.save_state().unwrap());
        }
        let port=s.bus_mut().audio_port(SpiId::Spi1).unwrap();
        assert_eq!(port.take().unwrap().value,payload as i16 as i32);
        assert_eq!(port.take().unwrap().value,(payload as i32)>>16);
    }
}

// RM0433 §50.5.1 Fig.624. NSS pulses high for a full clock before the first MSB.
#[test]
fn spi6_ti_clock_and_sync() {
    use mimop_stm32h743::{gpio::PortId::G, spi::bit::*};
    let mut b = bus();
    let mode = (1 << CFG2_SP_SHIFT) | CFG2_CPOL | CFG2_LSBFRST;
    route_nss(&mut b, SpiId::Spi6, G, 8, 5, mode);
    w(&mut b, GPIOA_BASE + 6 * 1024 + 0x24, 0x05550005);
    w(&mut b, GPIOA_BASE + 6 * 1024, 0x2a020000);
    b.gpio_mut(G).set_external(12, Some(true));
    frame_with_mode(&mut b, SPI6_BASE, mode);
    for t in 1..=18 {
        b.sync(Tick(t));
        let pins = b.gpio(G).pad_levels();
        assert_eq!(pins & (1 << 13) != 0, t % 2 == 1);
        assert_eq!(pins & (1 << 8) != 0, t <= 2);
        if t >= 3 {
            assert_eq!(pins & (1 << 14) != 0, 0xa6 & (1 << (7 - (t - 3) / 2)) != 0);
        }
    }
    assert_eq!(r(&mut b, SPI6_BASE + 48), 255);
}

// RM0433 §§52.3,52.5, RCC_D2CCIP1R.SPDIFSEL, Table 124, IRQ 97.
#[test]
fn spdifrx_sync_and_interrupt() {
    let mut b = bus();
    let a = 0x40004000;
    w(&mut b, R + 0xe8, 1 << 16);
    w(&mut b, R + 0x50, 3 << 20);
    w(&mut b, a, 3);
    w(&mut b, a + 4, 32);
    for j in (0..8).rev() {
        b.spdif_symbol(0, 0xe2 & (1 << j) != 0, 8);
    }
    for j in 0..28 {
        b.spdif_symbol(0, j % 2 == 0, 8);
        b.spdif_symbol(0, j % 2 == 0, 8);
    }
    assert_eq!(r(&mut b, a + 8) & 32, 32);
    assert!(b.irq_line(97));
    w(&mut b, a + 12, 32);
    assert!(!b.irq_line(97));
    w(&mut b, R + 0x90, 1 << 16);
    w(&mut b, R + 0x90, 0);
    assert_eq!(r(&mut b, a), 0);
}

// RM0433 §§51.4.8, 51.6 and Table 433. PER_CK defaults to the undivided HSI.
#[test]
fn sai_master_clocks() {
    for (i, base) in [0x40015800, 0x40015c00, 0x40016000, 0x58005400]
        .into_iter()
        .enumerate()
    {
        let mut b = bus();
        let (en, bit, mux, shift) = match i {
            0 => (0xf0, 22, 80, 0),
            1 | 2 => (0xf0, 22 + i, 80, 6),
            _ => (0xf4, 21, 88, 21),
        };
        w(&mut b, R + en, 1 << bit);
        w(&mut b, R + mux, 4 << shift);
        assert_eq!(r(&mut b, base + 4), 64);
        w(&mut b, base + 12, 15);
        w(&mut b, base + 16, 65536);
        w(&mut b, base + 32, 0x1234);
        w(&mut b, base + 4, 0x90080);
        b.sai_port(i, 0).unwrap();
        b.sync(Tick(16));
        assert_eq!(b.sai_port(i, 0).unwrap().take().unwrap().value, 0x1234);
    }
}

// RM0433 §52.3.9. HSI kernel and CPU clocks are equal after reset.
#[test]
fn spdif_timeout() {
    let mut b = bus();
    let a = 0x40004000;
    w(&mut b, R + 0xe8, 1 << 16);
    w(&mut b, R + 0x50, 3 << 20);
    w(&mut b, a + 4, 64);
    w(&mut b, a, 1);
    b.sync(Tick(8191));
    assert!(!b.irq_line(97));
    b.sync(Tick(8192));
    assert!(b.irq_line(97));
    assert_eq!(r(&mut b, a + 8) & 256, 256);
}

// RM0433 §52.3.5 and DS12110 AF9. PC4 drives input 2. The other input cannot arm WFA.
#[test]
fn spdif_pad_activity() {
    use mimop_stm32h743::gpio::PortId;
    let mut b = bus();
    let a = 0x40004000;
    w(&mut b, R + 0xe8, 1 << 16);
    w(&mut b, R + 0x50, 3 << 20);
    w(&mut b, R + 0xe0, 4);
    w(&mut b, 0x58020800, 2 << 8);
    w(&mut b, 0x58020820, 9 << 16);
    w(&mut b, a, 0x24001);
    for n in 1..=4 {
        b.sync(Tick(10000 * n));
        b.gpio_mut(PortId::C).set_external(4, Some(n % 2 == 1));
    }
    b.sync(Tick(48191));
    assert_eq!(r(&mut b, a + 8) & 256, 0);
    b.sync(Tick(48192));
    assert_eq!(r(&mut b, a + 8) & 256, 256);
}

// RM0433 §51.6.2. CKSTR=0 changes SD on the rising edge, MCLK=256 Fs.
#[test]
fn sai_pad_edges() {
    use mimop_stm32h743::gpio::PortId::D;
    let mut b = bus();
    let base = 0x40016000;
    w(&mut b, R + 0xf0, 1 << 24);
    w(&mut b, R + 80, 4 << 6);
    w(&mut b, R + 0xe0, 8);
    w(&mut b, 0x58020c00, 0x8000020a);
    w(&mut b, 0x58020c20, 0x60066);
    w(&mut b, 0x58020c24, 6 << 28);
    w(&mut b, base + 12, 15 | (1 << 17));
    w(&mut b, base + 16, 65536);
    w(&mut b, base + 32, 0x8000);
    w(&mut b, base + 4, 0x210080);
    for (t, expected) in [(1, 0x8000), (2, 0), (16, 19), (32, 18), (48, 1)] {
        b.sync(Tick(t));
        assert_eq!(b.gpio(D).pad_levels() & 0x8013, expected, "tick {t}");
    }
}

// RM0433 §51.6.2. An asynchronously clocked slave waits for FS and samples on falling SCK.
#[test]
fn sai_slave_edges() {
    use mimop_stm32h743::gpio::PortId::D;
    let mut b = bus();
    let base = 0x40016000;
    w(&mut b, R + 0xf0, 1 << 24);
    w(&mut b, R + 80, 4 << 6);
    w(&mut b, R + 0xe0, 8);
    w(&mut b, 0x58020c00, 0x20a);
    w(&mut b, 0x58020c20, 0x60066);
    w(&mut b, base + 12, 15 | (1 << 17));
    w(&mut b, base + 16, 65536);
    w(&mut b, base + 4, 0x90083);
    for n in (0..20).rev() {
        b.gpio_mut(D).set_external(4, Some(n == 15));
        b.gpio_mut(D).set_external(1, Some(0x8215 & (1 << n) != 0));
        b.gpio_mut(D).set_external(0, Some(true));
        b.gpio_mut(D).set_external(0, Some(false));
    }
    assert_eq!(r(&mut b, base + 32), 0x8215);
}

// RM0433 §50.4 Fig. 620. MIDI=3 leaves NSS inactive for two SCK periods.
#[test]
fn spi6_interleaved_nss_replay() {
    use mimop_stm32h743::{gpio::PortId::G, spi::bit::*};
    for phase in [0, CFG2_CPHA] {
        for polarity in [0, CFG2_SSIOP] {
            let mut s = program(&[0xe7fe]);
            let b = s.bus_mut();
            let a = SPI6_BASE;
            route_nss(b, SpiId::Spi6, G, 8, 5, CFG2_SSOM | 0x31 | phase | polarity);
            w(b, GPIOA_BASE + 6 * 1024 + 0x24, 0x05550005);
            w(b, GPIOA_BASE + 6 * 1024, 0x2a020000);
            b.gpio_mut(G).set_external(12, Some(true));
            w(b, a + 4, 2);
            w(b, a, CR1_SPE);
            w(b, a + 32, 0x3412);
            w(b, a, CR1_SPE | CR1_CSTART);
            let released = 19 + u64::from(phase != 0);
            let selected = |sys: &mimop_stm32h743::system::Stm32h743System| {
                (sys.bus().gpio(G).pad_levels() & 256 != 0) == (polarity != 0)
            };
            s.run_until(Tick(18));
            assert!(selected(&s));
            assert_eq!(s.bus().next_event(), Some(Tick(released)));
            s.run_until(Tick(released));
            assert!(!selected(&s));
            assert_eq!(s.bus().next_event(), Some(Tick(released + 4)));
            let mut other = program(&[0xe7fe]);
            other.restore_state(&s.save_state().unwrap()).unwrap();
            for end in [released + 3, released + 4, 25, 40] {
                s.run_until(Tick(end));
                while other.current_tick() < Tick(end) {
                    assert!(other.step_one());
                }
                assert_eq!(selected(&s), (released + 4..40).contains(&end));
                assert_eq!(selected(&s), selected(&other));
            }
            assert_eq!(r(s.bus_mut(), a + 48), 0xffff);
        }
    }
}

// RM0433 RCC_D2CCIP1R.SPI123SEL and §50.9.7. Stopping CKIN freezes the divider.
#[test]
fn external_audio_kernel() {
    use mimop_stm32h743::{gpio::PortId::C, spi::bit::*};
    let mut b = bus();
    b.audio_port(SpiId::Spi1).unwrap();
    w(&mut b, R + 0xe0, 4);
    w(&mut b, GPIOA_BASE + 2048 + 36, 5 << 4);
    w(&mut b, GPIOA_BASE + 2048, 2 << 18);
    w(&mut b, R + 0x50, 3 << 12);
    w(&mut b, R + 0xf0, 1 << 12);
    w(&mut b, SPI1_BASE + 0x50, 5 | (2 << 16));
    w(&mut b, SPI1_BASE, CR1_SPE);
    w(&mut b, SPI1_BASE + 32, 0x12345678);
    w(&mut b, SPI1_BASE, CR1_SPE | CR1_CSTART);
    assert_eq!(b.take_unsupported(), None);
    for n in 1..=82 {
        b.gpio_mut(C).set_external(9, Some(false));
        b.gpio_mut(C).set_external(9, Some(true));
        if n == 81 {
            b.sync(Tick(10000));
            assert_eq!(b.next_event(), None);
            assert!(b.audio_port(SpiId::Spi1).unwrap().take().is_none());
        }
    }
    assert_eq!(
        b.audio_port(SpiId::Spi1).unwrap().take().unwrap().value,
        0x5678
    );
}

// RM0433 RCC_D2CCIP1R.SAI1SEL and §51. PC9 clocks SAI1 independently of SPI123.
#[test]
fn external_sai_kernel() {
    use mimop_stm32h743::gpio::PortId;
    let mut b = bus();
    w(&mut b, R + 0xe0, 4);
    w(&mut b, R + 0xf0, 1 << 22);
    w(&mut b, R + 80, 3);
    w(&mut b, GPIOA_BASE + 2048 + 36, 5 << 4);
    w(&mut b, GPIOA_BASE + 2048, 2 << 18);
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

// RM0433 §51.3 Table 430 and §51.4.10 Fig. 655. Discard two startup frames.
#[test]
fn pdm_gpio() {
    use mimop_stm32h743::gpio::PortId::E;
    for (a, af, en, gate, mux, sel) in [
        (0x40015800, 2, 0xf0, 22, 80, 0),
        (0x58005400, 10, 0xf4, 21, 88, 21),
    ] {
        let mut b = bus();
        let pe = GPIOA_BASE + 4096;
        w(&mut b, R + 0xe0, 16);
        w(
            &mut b,
            pe + 32,
            af << 8 | af << 20 | (if af == 10 { 9 } else { 2 }) << 24,
        );
        w(&mut b, pe, 2 << 4 | 2 << 10 | 2 << 12);
        w(&mut b, R + en, 1 << gate);
        w(&mut b, R + mux, 4 << sel);
        w(&mut b, a + 12, 0x2000f);
        w(&mut b, a + 16, 65536);
        w(&mut b, a + 68, 0x331);
        assert!(b.take_unsupported().is_some());
        w(&mut b, a + 68, 0x301);
        w(&mut b, a + 4, 0x90081);
        assert_eq!(b.take_unsupported(), None);
        for t in 1..=48 {
            b.gpio_mut(E).set_external(6, Some(t % 2 == 1));
            b.sync(Tick(t));
            assert_eq!(b.gpio(E).pad_levels() & 36, if t % 2 == 1 { 36 } else { 0 });
        }
        r(&mut b, a + 32);
        r(&mut b, a + 32);
        assert_eq!(r(&mut b, a + 32), 0xff00);
    }
}

proptest::proptest! {
    #![proptest_config(proptest::test_runner::Config::with_cases(6))]
    // RM0433 §§50.9 and 51.4. One PC9 source drives two independent dividers.
    #[test]
    fn ckin_replay(split in 11u64..47, payload in 0u32..32768) {
        use mimop_stm32h743::{gpio::PortId::C,spi::bit::*};
        let mut fast=program(&[0xe7fe]);
        let b=fast.bus_mut();
        let a=0x40015800;
        b.audio_port(SpiId::Spi1).unwrap();
        w(b,R+0xe0,4);
        w(b,GPIOA_BASE+2048+36,5<<4);
        w(b,GPIOA_BASE+2048,2<<18);
        w(b,R+0x50,3<<12|3);
        w(b,R+0xf0,1<<12|1<<22);
        w(b,a+12,15);
        w(b,a+16,65536);
        w(b,a+32,payload);
        w(b,a+4,0x390080);
        b.sai_port(0,0).unwrap();
        w(b,SPI1_BASE+0x50,5|(2<<16)|(1<<24));
        w(b,SPI1_BASE,CR1_SPE);
        w(b,SPI1_BASE+32,payload);
        w(b,SPI1_BASE,CR1_SPE|CR1_CSTART);
        let cycle=|b:&mut Bus|{
            b.gpio_mut(C).set_external(9,Some(false));
            b.gpio_mut(C).set_external(9,Some(true));
        };
        for _ in 0..split {cycle(b);}
        let mut slow=program(&[0xe7fe]);
        slow.restore_state(&fast.save_state().unwrap()).unwrap();
        for t in split+1..=103 {
            fast.run_until(Tick(4*t));
            while slow.current_tick()<fast.current_tick(){assert!(slow.step_one());}
            cycle(fast.bus_mut());
            cycle(slow.bus_mut());
        }
        assert!(fast.save_state().unwrap()==slow.save_state().unwrap());
        let b=fast.bus_mut();
        assert_eq!(b.sai_port(0,0).unwrap().take().unwrap().value,payload as i32);
        assert_eq!(b.audio_port(SpiId::Spi1).unwrap().take().unwrap().value,payload as i32);
    }
}

// RM0433 §50.6 and RCC_D2CCIP1R.SPI123SEL. No PLL1Q or I2S_CKIN is needed for SCK input.
#[test]
fn slave_sck_on_spi1() {
    use mimop_stm32h743::{gpio::PortId::A, spi::bit::*};
    for sel in [3, 0] {
        let mut b = bus();
        w(&mut b, R + 0xe0, 1);
        w(&mut b, R + 0x50, sel << 12);
        w(&mut b, R + 0xf0, 1 << 12);
        w(&mut b, GPIOA_BASE + 32, 0x55550000);
        w(&mut b, GPIOA_BASE, 0xaa00);
        b.gpio_mut(A).set_external(4, Some(true));
        w(&mut b, SPI1_BASE + 4, 1);
        w(&mut b, SPI1_BASE, CR1_SPE);
        assert_eq!(b.take_unsupported(), None);
        b.gpio_mut(A).set_external(4, Some(false));
        for bit in (0..8).rev() {
            b.gpio_mut(A).set_external(7, Some(0xa6 & (1 << bit) != 0));
            b.gpio_mut(A).set_external(5, Some(true));
            b.gpio_mut(A).set_external(5, Some(false));
        }
        assert_ne!(r(&mut b, SPI1_BASE + 20) & SR_EOT, 0);
        assert_eq!(r(&mut b, SPI1_BASE + 48), 0xa6);
    }
}

// RM0433 §50.4 Fig. 613. Only master MOSI and slave MISO carry the shared signal.
#[test]
fn half_duplex_pads() {
    use mimop_stm32h743::{
        gpio::PortId::{E, G},
        spi::bit::*,
    };
    let mut b = bus();
    route_nss(&mut b, SpiId::Spi6, G, 8, 5, 0);
    w(&mut b, GPIOA_BASE + 6 * 1024 + 0x24, 0x05550005);
    w(&mut b, GPIOA_BASE + 6 * 1024, 0x2a020000);
    let (en, bit) = SpiId::Spi4.gate();
    w(&mut b, R + en, 1 << bit);
    w(&mut b, R + 0xe0, 0x50);
    w(&mut b, GPIOA_BASE + 4 * 1024 + 32, 0x05500500);
    w(&mut b, GPIOA_BASE + 4 * 1024, 0x2820);
    b.wire_spi((6, [109, 110, 108]), (4, [66, 70, 69])).unwrap();
    let (m, s) = (SPI6_BASE, SPI4_BASE);
    w(&mut b, s + 12, CFG2_COMM_MASK | CFG2_SSM);
    w(&mut b, m + 12, CFG2_COMM_MASK | CFG2_MASTER | CFG2_SSOE);
    for (start, tx, rx, data) in [(0, m, s, 0xa6), (16, s, m, 0x93)] {
        w(&mut b, tx + 4, 1);
        w(&mut b, rx + 4, 1);
        w(&mut b, tx, CR1_HDDIR | CR1_SPE);
        w(&mut b, rx, CR1_SPE);
        w(&mut b, tx + 32, data);
        w(
            &mut b,
            m,
            CR1_SPE | CR1_CSTART | if tx == m { CR1_HDDIR } else { 0 },
        );
        for bit in 0..8 {
            b.sync(Tick(start + 2 * bit + 1));
            let high = data & (128 >> bit) != 0;
            assert_eq!(b.gpio(G).pad_levels() & (1 << 14) != 0, high);
            assert_eq!(b.gpio(E).pad_levels() & (1 << 5) != 0, high);
            assert_eq!(b.gpio(G).pad_levels() & (1 << 12), 0);
            assert_eq!(b.gpio(E).pad_levels() & (1 << 6), 0);
        }
        b.sync(Tick(start + 16));
        assert_eq!(r(&mut b, rx + 48), data);
        w(&mut b, m, 0);
        w(&mut b, s, 0);
    }
}

// RM0433 §50.5.1 Fig. 624. Choose the midpoint of the documented resynchronization interval.
#[test]
fn ti_miso_release() {
    for external in [false, true] {
        for br in [0, 2, 5] {
            use mimop_stm32h743::{gpio::PortId, spi::bit::*};
            let mut b = bus();
            w(&mut b, R + 0xe0, 5);
            w(&mut b, GPIOA_BASE + 2048 + 36, 5 << 4);
            w(&mut b, GPIOA_BASE + 2048, 2 << 18);
            w(&mut b, R + 0x50, if external { 3 << 12 } else { 4 << 12 });
            w(&mut b, R + 0xf0, 4096);
            w(&mut b, GPIOA_BASE, 0xaa00);
            w(&mut b, GPIOA_BASE + 32, 0x55550000);
            w(&mut b, SPI1_BASE + 8, 7 | br << CFG1_MBR_SHIFT);
            w(&mut b, SPI1_BASE + 12, 1 << CFG2_SP_SHIFT);
            w(&mut b, SPI1_BASE, CR1_SPE);
            w(&mut b, SPI1_BASE + 32, 1);
            b.gpio_mut(PortId::A).set_external(5, Some(false));
            for bit in 0..9 {
                let mut p = b.gpio_mut(PortId::A);
                p.set_external(4, Some(bit == 0));
                p.set_external(5, Some(true));
                p.set_external(5, Some(false));
            }
            let due = (1u64 << br) + 3;
            let cycle = |b: &mut Bus| {
                b.gpio_mut(PortId::C).set_external(9, Some(false));
                b.gpio_mut(PortId::C).set_external(9, Some(true));
            };
            b.sync(Tick(due - 1));
            if external {
                b.sync(Tick(100));
                for _ in 1..due {
                    cycle(&mut b);
                }
            }
            assert_ne!(r(&mut b, GPIOA_BASE + 16) & 64, 0);
            if external {
                cycle(&mut b);
            } else {
                b.sync(Tick(due));
            }
            assert_eq!(r(&mut b, GPIOA_BASE + 16) & 64, 0);
        }
    }
}

// RM0433 RCC_D2CCIP1R.SPI123SEL and §50.5. Only PC9 rising edges advance MBR.
#[test]
fn spi_ckin_prescaler_restore() {
    use mimop_stm32h743::gpio::PortId::C;
    for id in SpiId::ALL.into_iter().take(3) {
        let mut s = program(&[0xe7fe]);
        let b = s.bus_mut();
        let (en, bit) = id.gate();
        w(b, R + 0xe0, 4);
        w(b, GPIOA_BASE + 2048 + 36, 5 << 4);
        w(b, GPIOA_BASE + 2048, 2 << 18);
        w(b, R + 0x50, 3 << 12);
        w(b, R + en, 1 << bit);
        frame(b, id.base());
        assert_eq!(b.take_unsupported(), None);
        let cycle = |b: &mut Bus| {
            b.gpio_mut(C).set_external(9, Some(false));
            b.gpio_mut(C).set_external(9, Some(true));
        };
        for _ in 0..7 {
            cycle(b);
        }
        assert_eq!(b.next_event(), None);
        let mut restored = program(&[0xe7fe]);
        restored.restore_state(&s.save_state().unwrap()).unwrap();
        for soc in [&mut s, &mut restored] {
            soc.run_until(Tick(600));
            let b = soc.bus_mut();
            for _ in 7..15 {
                cycle(b);
            }
            assert!(!b.irq_line(id.irq()));
            cycle(b);
            assert!(b.irq_line(id.irq()));
            assert_eq!(b.next_event(), None);
        }
        assert!(s.save_state().unwrap() == restored.save_state().unwrap());
    }
}

// RM0433 §50.4.8. External kernel edges also drive the SPI pad divider.
#[test]
fn spi_ckin_observed() {
    use mimop_stm32h743::gpio::PortId::{A, C};
    let mut b = bus();
    w(&mut b, R + 0xe0, 5);
    w(&mut b, GPIOA_BASE + 2048 + 36, 5 << 4);
    w(&mut b, GPIOA_BASE + 2048, 2 << 18);
    w(&mut b, GPIOA_BASE, 0xaa00);
    w(&mut b, GPIOA_BASE + 32, 0x55550000);
    w(&mut b, R + 0x50, 3 << 12);
    w(&mut b, R + 0xf0, 4096);
    b.gpio_mut(A).set_external(6, Some(true));
    frame(&mut b, SPI1_BASE);
    for n in 0..16 {
        b.gpio_mut(C).set_external(9, Some(false));
        assert_eq!(b.gpio(A).pad_levels() & 32 != 0, n % 2 == 1);
        b.gpio_mut(C).set_external(9, Some(true));
        assert_eq!(b.gpio(A).pad_levels() & 32 != 0, n % 2 == 0);
    }
    assert_eq!(r(&mut b, SPI1_BASE + 48) & 255, 255);
}

// RM0433 §50.4.8. Attaching a passive probe must preserve the divider phase.
#[test]
fn passive_probe_mid_word() {
    for late in [false, true] {
        use mimop_stm32h743::gpio::PortId::A;
        let mut b = bus();
        w(&mut b, R + 0xe0, 1);
        w(&mut b, GPIOA_BASE, 0xaa00);
        w(&mut b, GPIOA_BASE + 32, 0x55550000);
        w(&mut b, R + 0x50, 4 << 12);
        w(&mut b, R + 0xf0, 4096);
        frame(&mut b, SPI1_BASE);
        assert_eq!(b.next_event(), Some(Tick(16)));
        b.sync(Tick(5));
        if late {
            b.gpio_mut(A).set_external(6, Some(false));
        } else {
            assert_eq!(b.observe_spi_transfer(SpiId::Spi1), Some(Tick(6)));
        }
        assert_eq!(b.gpio(A).af_output(5), Some(true));
        assert_eq!(b.gpio(A).external_inputs()[6], late.then_some(false));
        for t in 6..=16 {
            assert_eq!(b.next_event(), Some(Tick(t)));
            b.sync(Tick(t));
            assert_eq!(b.gpio(A).af_output(5), Some(t % 2 == 1));
        }
        assert!(b.irq_line(SpiId::Spi1.irq()));
        assert_eq!(
            r(&mut b, SPI1_BASE + 48) & 255,
            if late { 0xe0 } else { 0xff }
        );
    }
}

// RM0433 §50.4.8. Probing the clock does not replace the device on the bus.
#[test]
fn passive_probe_preserves_frame_component() {
    let mut b = bus();
    b.attach_spi_component(SpiId::Spi1, SpiComponent::Loopback, None);
    w(&mut b, R + 0xe0, 1);
    w(&mut b, GPIOA_BASE, 0xaa00);
    w(&mut b, GPIOA_BASE + 32, 0x55550000);
    w(&mut b, R + 0x50, 4 << 12);
    w(&mut b, R + 0xf0, 4096);
    frame(&mut b, SPI1_BASE);
    assert_eq!(b.observe_spi_transfer(SpiId::Spi1), Some(Tick(1)));
    b.sync(Tick(16));
    assert_eq!(r(&mut b, SPI1_BASE + 48) & 255, 0x65);
}

// RM0433 §50.4.6 Fig. 613 and §50.11.1. HDDIR matters only in half duplex.
#[test]
fn half_duplex_direction_requires_disable() {
    use mimop_stm32h743::spi::bit::{CFG2_COMM_MASK, CR1_HDDIR, CR1_SPE};
    let a = SpiId::Spi6.base();
    for comm in [0, CFG2_COMM_MASK] {
        let mut s = program(&[0xe7fe]);
        s.cpu_write32(R + 244, 1 << 5).unwrap();
        s.cpu_write32(a + 8, 7).unwrap();
        s.cpu_write32(a + 12, comm).unwrap();
        for value in [CR1_SPE, 0, CR1_HDDIR, CR1_HDDIR | CR1_SPE] {
            s.cpu_write32(a, value).unwrap();
            assert!(s.step_one());
        }
        s.cpu_write32(a, CR1_SPE).unwrap();
        assert_eq!(s.step_one(), comm == 0);
        if comm != 0 {
            assert!(s.halt_reason().unwrap().contains("SPI6 HDDIR"));
        }
    }
}

// RM0433 §51.4.11 Fig. 659. Even with external SCK, the link controller supplies FS.
#[test]
fn ac97_slave_drives_sync() {
    use mimop_stm32h743::gpio::PortId::D;
    let mut b = bus();
    w(&mut b, R + 0xf0, 1 << 24);
    w(&mut b, R + 0xe0, 8);
    w(&mut b, 0x58020c00, 0x20a);
    w(&mut b, 0x58020c20, 0x60066);
    w(&mut b, 0x40016004, 0x1008b);
    for n in 0..17 {
        b.gpio_mut(D).set_external(0, Some(true));
        b.gpio_mut(D).set_external(0, Some(false));
        assert_eq!(b.gpio(D).af_output(4), Some(n < 16));
    }
}

// RM0433 §51.4.14, RM0390 §28.3.13, RM0351 §43.3.13.
// An early pulse raises AFSDET without realigning data. The expected edge can still be late.
#[test]
fn sai_slave_sync_errors() {
    use mimop_stm32h743::gpio::PortId::D;
    for early in [false, true] {
        for high in [false, true] {
            let mut b = bus();
            let a = 0x40016000;
            w(&mut b, R + 0xf0, 1 << 24);
            w(&mut b, R + 0xe0, 8);
            w(&mut b, 0x58020c00, 0x20a);
            w(&mut b, 0x58020c20, 0x60066);
            w(
                &mut b,
                a + 12,
                15 | (u32::from(high) << 17) | (u32::from(early) << 18),
            );
            w(&mut b, a + 16, 65536);
            w(&mut b, a + 20, 96);
            w(&mut b, a + 4, 0x90083);
            for n in 0u32..=32 {
                let fs = matches!(n, 0 | 5 | 16);
                let data = 0x8215u16.rotate_left(n.wrapping_sub(u32::from(early))) & 0x8000 != 0;
                b.gpio_mut(D).set_external(4, Some(fs == high));
                b.gpio_mut(D).set_external(1, Some(data));
                b.gpio_mut(D).set_external(0, Some(true));
                b.gpio_mut(D).set_external(0, Some(false));
                let expected = match n {
                    5 => 32,
                    32 => 64,
                    _ => 0,
                };
                assert_eq!(r(&mut b, a + 24) & 96, expected, "edge {n}");
                assert_eq!(b.irq_line(114), expected != 0);
                if expected != 0 {
                    w(&mut b, a + 28, expected);
                    assert!(!b.irq_line(114));
                }
                if n == 15 + u32::from(early) {
                    assert_eq!(r(&mut b, a + 32), 0x8215);
                }
            }
        }
    }
}

// RM0433 §50.11.1. Clearing SUSP acknowledges the interrupt but cannot replace SPE cycling.
#[test]
fn software_suspend_requires_disable_after_restore() {
    use mimop_stm32h743::spi::bit::*;
    let mut s = program(&[0xe7fe]);
    let a = SPI6_BASE;
    let b = s.bus_mut();
    w(b, R + 244, 1 << 5);
    w(b, a + 12, CFG2_MASTER | CFG2_SSOE);
    w(b, a, CR1_SPE | CR1_CSTART);
    w(b, a, CR1_SPE | CR1_CSUSP);
    assert_eq!(r(b, a + 20) & SR_SUSP, SR_SUSP);
    w(b, a + 24, IFCR_SUSPC);
    let state = s.save_state().unwrap();
    let mut restored = program(&[0xe7fe]);
    restored.restore_state(&state).unwrap();
    restored.cpu_write32(a, CR1_SPE | CR1_CSTART).unwrap();
    assert!(!restored.step_one());
    assert!(restored.halt_reason().unwrap().contains("SPI6 CSTART"));
}

// RM0433 §§50.11.8–9. A forbidden access cannot consume a fraction of a frame.
#[test]
fn narrow_spi_access_preserves_fifo() {
    use mimop_stm32h743::spi::bit::*;
    for (id, bits) in [(SpiId::Spi6, 16), (SpiId::Spi1, 24), (SpiId::Spi1, 32)] {
        let mut b = bus();
        let a = id.base();
        let (en, bit) = id.gate();
        b.attach_spi_component(id, SpiComponent::Loopback, None);
        w(&mut b, R + en, 1 << bit);
        if id == SpiId::Spi1 {
            pll(&mut b);
            w(&mut b, R, 0x1050001);
        }
        w(&mut b, a + 8, bits - 1);
        w(&mut b, a + 12, CFG2_MASTER | CFG2_SSOE);
        w(&mut b, a + 4, 1);
        w(&mut b, a, CR1_SPE | CR1_CSTART);
        if bits == 16 {
            b.write8(&(), a + 32, 0xab).unwrap();
        } else {
            b.write16(&(), a + 32, 0xabcd).unwrap();
        }
        assert!(b.take_unsupported().unwrap().contains("TXDR"));
        w(&mut b, a + 32, 0x12345678);
        b.sync(Tick(500));
        assert_eq!(r(&mut b, a + 20) & SR_EOT, SR_EOT);
        if bits == 16 {
            b.read8(&(), a + 48).unwrap();
        } else {
            b.read16(&(), a + 48).unwrap();
        }
        assert!(b.take_unsupported().unwrap().contains("RXDR"));
        assert_eq!(r(&mut b, a + 48), 0x12345678 & (u32::MAX >> (32 - bits)));
        assert_eq!(b.take_unsupported(), None);
    }
}

// RM0433 §§50.4.14 and 50.11.8. Enabling the stream before SPI must not hide an invalid beat.
#[test]
fn narrow_spi_dma_reports_invalid_beat() {
    for (id, tx, d3) in [(SpiId::Spi1, 38, false), (SpiId::Spi6, 12, true)] {
        let mut b = bus();
        let a = id.base();
        let (en, bit) = id.gate();
        w(&mut b, R + en, 1 << bit);
        w(&mut b, R + 0xd8, 1);
        w(&mut b, R + 0xe0, 1 << 21);
        transfer(&mut b, d3, 1, tx, a + 32, MEM, 1, true);
        w(&mut b, a + 8, 0x800f);
        w(&mut b, a + 12, CFG2_MASTER | CFG2_SSOE);
        w(&mut b, a, 1);
        b.sync(Tick(100));
        assert!(
            b.take_unsupported().is_some_and(|msg| msg.contains("TXDR")),
            "{id:?}"
        );
    }
}

// RM0433 §50.11.1. A repeated CSTART during a word leaves its phase and pending CSUSP intact.
#[test]
fn repeated_start_preserves_active_spi() {
    use mimop_stm32h743::spi::bit::*;
    for observed in [false, true] {
        let mut b = bus();
        let a = SPI6_BASE;
        if observed {
            w(&mut b, R + 0xe0, 1 << 6);
            w(&mut b, GPIOA_BASE + 6 * 1024 + 0x24, 0x05550005);
            w(&mut b, GPIOA_BASE + 6 * 1024, 0x2a020000);
        }
        w(&mut b, R + 244, 1 << 5);
        b.attach_spi_component(SpiId::Spi6, SpiComponent::Loopback, None);
        w(&mut b, a + 12, CFG2_MASTER | CFG2_SSM);
        w(&mut b, a, CR1_SPE | CR1_SSI);
        w(&mut b, a + 32, 0x1234);
        let go = CR1_SPE | CR1_SSI | CR1_CSTART;
        w(&mut b, a, go);
        if observed {
            assert_eq!(b.observe_spi_transfer(SpiId::Spi6), Some(Tick(1)));
        }
        b.sync(Tick(7));
        let deadline = b.next_event();
        w(&mut b, a, go);
        assert_eq!(b.next_event(), deadline);
        w(&mut b, a, go | CR1_CSUSP);
        w(&mut b, a, go);
        b.sync(Tick(16));
        assert_eq!(r(&mut b, a + 48), 0x34);
        assert_eq!(r(&mut b, a + 20) & SR_SUSP, SR_SUSP);
        assert_eq!(b.next_event(), None);
        assert_eq!(b.take_unsupported(), None);
    }
}

// RM0433 Fig. 61, RCC_D2CCIP1R.SPI123SEL and SAI1SEL. A stopped CKIN
// holds both switches. The first returning rising edge releases the muxes.
// The manual bounds but does not specify the additional synchronizer delay.
#[test]
fn clock_switch_waits_for_pc9_and_replays() {
    use mimop_stm32h743::gpio::PortId::C;
    let mut s = program(&[0xe7fe]);
    let b = s.bus_mut();
    w(b, R + 0xe0, 4);
    w(b, GPIOA_BASE + 2048 + 36, 5 << 4);
    w(b, GPIOA_BASE + 2048, 2 << 18);
    w(b, R + 0x50, 3 << 12 | 3);
    w(b, R + 0xf0, 1 << 12 | 1 << 22);
    let a = 0x40015800;
    w(b, a + 12, 15);
    w(b, a + 16, 65536);
    w(b, a + 32, 0x3456);
    w(b, a + 4, 0x390080);
    b.sai_port(0, 0).unwrap();
    frame(b, SPI1_BASE);
    let cycle = |b: &mut Bus| {
        b.gpio_mut(C).set_external(9, Some(false));
        b.gpio_mut(C).set_external(9, Some(true));
    };
    for _ in 0..7 {
        cycle(b);
    }
    w(b, R + 0x50, 4 << 12 | 4);
    assert_eq!(r(b, R + 0x50), 4 << 12 | 4);
    assert_eq!(b.next_event(), None);
    let mut other = program(&[0xe7fe]);
    other.restore_state(&s.save_state().unwrap()).unwrap();
    for soc in [&mut s, &mut other] {
        soc.run_until(Tick(600));
        let b = soc.bus_mut();
        assert!(!b.irq_line(SpiId::Spi1.irq()));
        assert_eq!(b.sai_port(0, 0).unwrap().take(), None);
        cycle(b);
        let start = soc.current_tick().0;
        soc.run_until(Tick(start + 8));
        assert!(!soc.bus().irq_line(SpiId::Spi1.irq()));
        soc.run_until(Tick(start + 9));
        assert!(soc.bus().irq_line(SpiId::Spi1.irq()));
        soc.run_until(Tick(start + 128));
        assert_eq!(
            soc.bus_mut().sai_port(0, 0).unwrap().take().unwrap().value,
            0x3456
        );
    }
    assert!(s.save_state().unwrap() == other.save_state().unwrap());
}

// RM0433 Fig. 61 and §50.4.8. Count unshifted clocks across source changes,
// even when the external pulse count is behind the current CPU tick.
#[test]
fn clock_switch_into_ckin_keeps_only_unshifted_cycles() {
    use mimop_stm32h743::gpio::PortId::C;
    for initial in [0, 1000] {
        let mut b = bus();
        w(&mut b, R + 0xe0, 4);
        w(&mut b, GPIOA_BASE + 2048 + 36, 5 << 4);
        w(&mut b, GPIOA_BASE + 2048, 2 << 18);
        w(&mut b, R + 0x50, 4 << 12);
        w(&mut b, R + 0xf0, 1 << 12);
        b.sync(Tick(initial));
        frame(&mut b, SPI1_BASE);
        b.sync(Tick(initial + 5));
        w(&mut b, R + 0x50, 3 << 12);
        assert_eq!(b.next_event(), None);
        for k in 1..=11 {
            b.gpio_mut(C).set_external(9, Some(false));
            b.gpio_mut(C).set_external(9, Some(true));
            assert_eq!(
                b.irq_line(SpiId::Spi1.irq()),
                k == 11,
                "tick {initial} cycle {k}"
            );
        }
        assert_eq!(b.take_unsupported(), None);
    }
}

// RM0433 §§50.9.9, 8 (Fig. 61). With I2SDIV=2 and ODD=1, seven source
// cycles leave four half-cycles of credit toward the next five-half-cycle edge.
#[test]
fn clock_switch_preserves_odd_i2s_divider() {
    use mimop_stm32h743::{gpio::PortId::C, spi::bit::*};
    for external in [true, false] {
        let mut b = bus();
        b.audio_port(SpiId::Spi1).unwrap();
        w(&mut b, R + 0xe0, 4);
        w(&mut b, GPIOA_BASE + 2048 + 36, 5 << 4);
        w(&mut b, GPIOA_BASE + 2048, 2 << 18);
        w(&mut b, R + 0x50, if external { 3 << 12 } else { 4 << 12 });
        w(&mut b, R + 0xf0, 1 << 12);
        w(&mut b, SPI1_BASE + 0x50, 5 | (2 << 16) | (1 << 24));
        w(&mut b, SPI1_BASE, CR1_SPE);
        w(&mut b, SPI1_BASE + 32, 0x12345678);
        w(&mut b, SPI1_BASE, CR1_SPE | CR1_CSTART);
        let cycle = |b: &mut Bus| {
            b.gpio_mut(C).set_external(9, Some(false));
            b.gpio_mut(C).set_external(9, Some(true));
        };
        if external {
            for _ in 0..7 {
                cycle(&mut b);
            }
            w(&mut b, R + 0x50, 4 << 12);
            b.sync(Tick(1000));
            assert_eq!(b.next_event(), None);
            cycle(&mut b);
            assert_eq!(b.next_event(), Some(Tick(1001)));
            b.sync(Tick(1095));
        } else {
            b.sync(Tick(7));
            w(&mut b, R + 0x50, 3 << 12);
            for _ in 0..95 {
                cycle(&mut b);
            }
        }
        assert!(b.audio_port(SpiId::Spi1).unwrap().take().is_none());
        if external {
            b.sync(Tick(1096));
        } else {
            cycle(&mut b);
        }
        assert_eq!(
            b.audio_port(SpiId::Spi1).unwrap().take().unwrap().value,
            0x5678
        );
    }
}

// RM0433 Fig. 61 and §51.6.2. At MCKDIV=3, 16 unobserved bits need
// 48 kernel clocks, including those already supplied by the first source.
#[test]
fn clock_switch_preserves_sai_divider() {
    use mimop_stm32h743::gpio::PortId::C;
    for external in [true, false] {
        let mut b = bus();
        w(&mut b, R + 0xe0, 4);
        w(&mut b, GPIOA_BASE + 2048 + 36, 5 << 4);
        w(&mut b, GPIOA_BASE + 2048, 2 << 18);
        w(&mut b, R + 0x50, if external { 3 } else { 4 });
        w(&mut b, R + 0xf0, 1 << 22);
        let a = 0x40015800;
        w(&mut b, a + 12, 15);
        w(&mut b, a + 16, 65536);
        w(&mut b, a + 32, 0x3456);
        w(&mut b, a + 4, 0x390080);
        b.sai_port(0, 0).unwrap();
        let cycle = |b: &mut Bus| {
            b.gpio_mut(C).set_external(9, Some(false));
            b.gpio_mut(C).set_external(9, Some(true));
        };
        if external {
            for _ in 0..7 {
                cycle(&mut b);
            }
            w(&mut b, R + 0x50, 4);
            b.sync(Tick(1000));
            cycle(&mut b);
            assert_eq!(b.next_event(), Some(Tick(1002)));
            b.sync(Tick(1040));
        } else {
            b.sync(Tick(7));
            w(&mut b, R + 0x50, 3);
            for _ in 0..40 {
                cycle(&mut b);
            }
        }
        assert!(b.sai_port(0, 0).unwrap().take().is_none());
        if external {
            b.sync(Tick(1041));
        } else {
            cycle(&mut b);
        }
        assert_eq!(b.sai_port(0, 0).unwrap().take().unwrap().value, 0x3456);
    }
}

// RM0433 §50.4.8, Fig. 61 and RCC_D1CCIPR.CKPERSEL. Each half-bit
// takes one kernel cycle at MBR=0. CSI takes 16 CPU ticks here.
#[test]
fn clock_switch_rescales_observed_and_unobserved_spi() {
    use mimop_stm32h743::gpio::PortId::{A, C};
    for observed in [false, true] {
        let mut b = bus();
        w(&mut b, R, 0x50081);
        w(&mut b, R + 0xe0, 5);
        w(&mut b, GPIOA_BASE + 2048 + 36, 5 << 4);
        w(&mut b, GPIOA_BASE + 2048, 2 << 18);
        w(&mut b, GPIOA_BASE, 0xaa00);
        w(&mut b, GPIOA_BASE + 32, 0x55550000);
        w(&mut b, R + 0x4c, 1 << 28);
        w(&mut b, R + 0x50, 4 << 12);
        w(&mut b, R + 0xf0, 4096);
        if observed {
            b.gpio_mut(A).set_external(6, Some(true));
        }
        frame(&mut b, SPI1_BASE);
        b.sync(Tick(80));
        w(&mut b, R + 0x50, 3 << 12);
        let cycle = |b: &mut Bus| {
            b.gpio_mut(C).set_external(9, Some(false));
            b.gpio_mut(C).set_external(9, Some(true));
        };
        for k in 1..=4 {
            cycle(&mut b);
            if observed {
                assert_eq!(b.gpio(A).pad_levels() & 32 != 0, k % 2 == 0);
            }
        }
        w(&mut b, R + 0x50, 4 << 12);
        b.sync(Tick(400));
        cycle(&mut b);
        assert_eq!(b.next_event(), Some(Tick(if observed { 416 } else { 512 })));
        b.sync(Tick(511));
        assert!(!b.irq_line(SpiId::Spi1.irq()));
        b.sync(Tick(512));
        assert!(b.irq_line(SpiId::Spi1.irq()));
        if observed {
            assert_eq!(r(&mut b, SPI1_BASE + 48) & 255, 255);
        }
    }
}

// RM0433 §50.4.7 Fig. 620, §50.11.5. MIDI=3 makes NSS inactive for
// two clocks. A FIFO refill must not move or repeat the pulse.
#[test]
fn interleaved_nss_late_refill() {
    use mimop_stm32h743::{gpio::PortId::G, spi::bit::*};
    for phase in [0, CFG2_CPHA] {
        for refill in [18, 21, 24, 29] {
            let mut s = program(&[0xe7fe]);
            let b = s.bus_mut();
            let a = SPI6_BASE;
            route_nss(b, SpiId::Spi6, G, 8, 5, CFG2_SSOM | 0x31 | phase);
            w(b, GPIOA_BASE + 6 * 1024 + 0x24, 0x05550005);
            w(b, GPIOA_BASE + 6 * 1024, 0x2a020000);
            b.gpio_mut(G).set_external(12, Some(true));
            w(b, a + 4, 2);
            w(b, a, CR1_SPE);
            b.write8(&(), a + 32, 0x12).unwrap();
            w(b, a, CR1_SPE | CR1_CSTART);
            let release = 19 + u64::from(phase != 0);
            let done = refill.max(24) + 16;
            s.run_until(Tick(18));
            assert_eq!(s.bus().next_event(), Some(Tick(release)));
            for t in 18..=done {
                s.run_until(Tick(t));
                if t == refill {
                    s.bus_mut().write8(&(), a + 32, 0x34).unwrap();
                }
                let high = s.bus().gpio(G).pad_levels() & 256 != 0;
                assert_eq!(
                    high,
                    (release..release + 4).contains(&t) || t == done,
                    "tick {t} refill {refill}"
                );
                if t == 21 && refill == 29 {
                    let mut restored = program(&[0xe7fe]);
                    restored.restore_state(&s.save_state().unwrap()).unwrap();
                    s = restored;
                }
            }
            assert_eq!(r(s.bus_mut(), a + 48), 0xffff);
        }
    }
}
