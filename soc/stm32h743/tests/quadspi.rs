mod common;
use common::{Bus, BusAccessor, R, bus, pll, program, r, w};
use essiun_core::{state::SaveState, time::Tick};
use essiun_peripheral_ip::spi_nor::SpiNor;
use essiun_stm32h743::{Part, bus::QspiWiring, gpio::PortId::*};
const Q: u32 = 0x52005000;
const EN: u32 = 1 << 14;
const ID: u32 = 0x0500019f;
fn init(b: &mut Bus) {
    for (a, v) in [(R + 0xd4, EN), (Q, 1), (Q + 4, 24 << 16), (Q + 16, 3)] {
        w(b, a, v)
    }
}
fn wiring(chip: bool) -> QspiWiring {
    QspiWiring {
        clk: (F, 10),
        ncs: (G, 6),
        io: [(F, 8), (F, 9), (F, 7), (F, 6)],
        gates: vec![((G, 5), chip)],
    }
}
fn route(b: &mut Bus) {
    for (a, v) in [
        (R + 0xe0, 96),
        (F.base(), 0xaaaaaa),
        (F.base() + 32, 0x99000000),
        (F.base() + 36, 0x9aa),
        (G.base(), 0x2400),
        (G.base() + 32, 10 << 24),
    ] {
        w(b, a, v)
    }
}
#[test]
fn mux() {
    let mut b = Bus::with_part(Part::H753, None, false);
    init(&mut b);
    for chip in [false, true] {
        b.attach_qspi_flash(wiring(chip), SpiNor::w25q256jv());
    }
    w(&mut b, Q + 20, ID);
    b.sync(Tick(50));
    assert_eq!(r(&mut b, Q + 32), 0);
    route(&mut b);
    for (cr, afr) in [(129, 0x9aa), (1, 0x90a)] {
        w(&mut b, Q, cr);
        w(&mut b, F.base() + 36, afr);
        w(&mut b, Q + 20, ID);
        let end = b.next_event().unwrap();
        b.sync(Tick(end.0 + 25));
        assert_eq!(r(&mut b, Q + 32), 0);
    }
    route(&mut b);
    assert_eq!(b.take_unsupported(), None);
    let addr = 0x1012345;
    for i in 0..2 {
        let t = 200 + i * 300;
        w(&mut b, G.base() + 20, i << 5);
        w(&mut b, Q + 20, ID);
        b.sync(Tick(t.into()));
        assert_eq!(r(&mut b, Q + 32) & 0xffffff, 0x1940ef);
        w(&mut b, Q + 20, 0x106);
        b.sync(Tick((t + 20).into()));
        for (o, v) in [(20, 0x01003512), (24, addr), (32, 0x44332211 + i)] {
            w(&mut b, Q + o, v)
        }
        b.sync(Tick((t + 120).into()));
    }
    for i in 0..2 {
        w(&mut b, G.base() + 20, i << 5);
        w(&mut b, Q + 20, 0x0720356c);
        w(&mut b, Q + 24, addr);
        b.sync(Tick(700 + 100 * i as u64));
        assert_eq!(r(&mut b, Q + 32), 0x44332211 + i);
    }
    w(&mut b, G.base() + 20, 0);
    w(&mut b, Q + 20, ID);
    b.sync(Tick(818));
    w(&mut b, G.base() + 20, 1 << 5);
    b.sync(Tick(1000));
    assert_eq!(r(&mut b, Q + 32), 0xef);
}
#[test]
fn clocks() {
    let mut b = bus();
    assert!(b.read8(&(), Q + 33).is_err());
    pll(&mut b);
    w(&mut b, R, 0x1050001);
    init(&mut b);
    w(&mut b, Q + 20, ID);
    assert_eq!(b.next_event(), Some(Tick(34)));
    b.sync(Tick(4));
    w(&mut b, R + 0xd4, 0);
    b.sync(Tick(100));
    w(&mut b, R + 0xd4, EN);
    assert_eq!(b.next_event(), Some(Tick(130)));
    w(&mut b, R + 0x7c, EN);
    w(&mut b, R + 0x7c, 0);
    assert_eq!(r(&mut b, Q), 0);
    w(&mut b, R + 0x4c, 16);
    w(&mut b, Q, 1);
    w(&mut b, Q + 20, ID);
    assert_eq!(b.next_event(), Some(Tick(106)));
}
#[test]
fn irq_restore() {
    for ie in [1 << 17, 1 << 18] {
        let mut s = program(&[0xe7fe]);
        s.bus_mut()
            .load_flash(108 * 4, &0x08000201u32.to_le_bytes());
        s.bus_mut().load_flash(0x200, &0xe7feu16.to_le_bytes());
        s.cpu_write32(0xe000e108, 1 << 28).unwrap();
        let b = s.bus_mut();
        init(b);
        w(b, Q, 1 | ie);
        w(b, Q + 20, ID);
        s.run_until(Tick(19));
        let mut copy = program(&[0xe7fe]);
        copy.restore_state(&s.save_state().unwrap()).unwrap();
        s.run_until(Tick(80));
        while copy.current_tick() < s.current_tick() {
            assert!(copy.step_one())
        }
        assert_eq!(s.save_state().unwrap(), copy.save_state().unwrap());
        assert_eq!(s.snapshot().scs.icsr & 511, 108);
        let b = s.bus_mut();
        w(b, Q, 1);
        assert!(!b.irq_line(92));
        w(b, Q, 1 | ie);
        assert!(b.irq_line(92));
        r(b, Q + 32);
        w(b, Q + 12, 2);
        assert!(!b.irq_line(92));
    }
}
#[test]
fn sleep() {
    for (deep, lp) in [(false, true), (false, false), (true, true)] {
        let mut s = program(&[0xbf30, 0xe7fe]);
        s.cpu_write32(0xe000e100, 64).unwrap();
        s.cpu_write32(0xe000ed10, 4 * deep as u32).unwrap();
        let b = s.bus_mut();
        init(b);
        for (a, v) in [
            (R + 0xe0, 1),
            (A.base(), 0),
            (0x58000000, 1),
            (0x58000080, 1),
        ] {
            w(b, a, v)
        }
        w(b, R + 0xfc, EN * lp as u32);
        w(b, Q, 1 | 1 << 17);
        w(b, Q + 20, ID);
        s.run_until(Tick(100));
        assert!(s.is_sleeping());
        assert_eq!(s.bus().irq_line(92), lp && !deep);
        s.bus_mut().gpio_mut(A).set_external(0, Some(true));
        s.run_until(Tick(120));
        assert_eq!(s.bus().irq_line(92), lp && !deep);
        s.run_until(Tick(160));
        assert!(s.bus().irq_line(92));
    }
}
#[test]
fn reset() {
    let mut s = program(&[0xe7fe]);
    let id = s.attach_qspi_flash(wiring(false), SpiNor::w25q256jv());
    s.qspi_storage_mut(id)[1] = 42;
    let b = s.bus_mut();
    init(b);
    route(b);
    w(b, Q + 20, ID);
    s.run_until(Tick(18));
    let mut restored = program(&[0xe7fe]);
    restored.restore_state(&s.save_state().unwrap()).unwrap();
    restored.run_until(Tick(50));
    assert_eq!(restored.cpu_read32(Q + 32).unwrap() & 0xffffff, 0x1940ef);
    assert_eq!(restored.qspi_storage(id)[1], 42);
    s.reset().unwrap();
    assert_eq!(s.qspi_storage(id)[1], 42);
    assert_eq!(s.bus().next_event(), None);
}
