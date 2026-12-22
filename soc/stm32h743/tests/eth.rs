mod common;
use common::*;
use essiun_core::{state::SaveState, time::Tick};
use essiun_st_ip::eth::reg::*;
use essiun_stm32h743::{
    bus::eth::Rmii,
    gpio::{Pad, PortId::*},
};

const E: u32 = 0x4002_8000;
const EN: u32 = R + 0xd8;
const ALL: u32 = 7 << 15;
const PM: u32 = 0x58000404;
const RAM: u32 = 0x24000000;
const ID: u32 = 0x2040d;
const PADS: Rmii = Rmii {
    ref_clk: (A, 1),
    mdio: [(A, 2), (C, 1)],
    tx: [(G, 11), (G, 13), (B, 13)],
    rx: [(A, 7), (C, 4), (C, 5)],
};

fn af(b: &mut Bus, (port, pin): Pad, on: bool) {
    let base = 0x58020000 + 1024 * port as u32;
    let mode = r(b, base);
    w(b, base, (mode & !(3 << (pin * 2))) | (2 << (pin * 2)));
    let a = base + 32 + (pin / 8) as u32 * 4;
    let v = r(b, a);
    let shift = pin % 8 * 4;
    w(
        b,
        a,
        (v & !(15 << shift)) | if on { 11 << shift } else { 0 },
    );
}
fn setup(b: &mut Bus) {
    w(b, R + 0xe0, 0x47);
    w(b, R + 0xf4, 2);
    w(b, PM, 4 << 21);
    for pad in [PADS.ref_clk]
        .into_iter()
        .chain(PADS.mdio)
        .chain(PADS.tx)
        .chain(PADS.rx)
    {
        af(b, pad, true);
    }
    w(b, EN, ALL);
}
fn connected(b: &mut Bus) {
    b.attach_ethernet(PADS, 0);
    b.plug_ethernet();
    setup(b);
}
fn advance(b: &mut Bus, n: u64) {
    b.sync(Tick(b.now().0 + n));
}
#[test]
fn clocks_reset_and_lanes() {
    for missing in 0..6 {
        let mut b = bus();
        assert_eq!(r(&mut b, E), 0);
        setup(&mut b);
        if missing != 0 {
            b.attach_ethernet(PADS, 0);
        }
        assert_eq!(b.read16(&(), E).unwrap(), 0x8000);
        b.write8(&(), E + MACPFR, 1).unwrap();
        assert_eq!(r(&mut b, E + MACPFR), 1);
        w(&mut b, R + 0x80, 1 << 15);
        w(&mut b, R + 0x80, 0);
        assert_eq!(r(&mut b, E + MACPFR), 0);
        match missing {
            1 | 2 => w(&mut b, EN, ALL & !(1 << (missing + 15))),
            3 => w(&mut b, PM, 0),
            4 => af(&mut b, PADS.ref_clk, false),
            _ => (),
        }
        w(&mut b, E + DMAMR, 1);
        if missing == 5 {
            w(&mut b, EN, ALL & !(1 << 15));
        }
        advance(&mut b, 100);
        if missing == 5 {
            w(&mut b, EN, ALL);
        }
        assert_eq!(r(&mut b, E + DMAMR), 1, "{missing}");
        if missing == 0 {
            b.attach_ethernet(PADS, 0);
        }
        setup(&mut b);
        advance(&mut b, 3);
        assert_eq!(r(&mut b, E + DMAMR), 1);
        advance(&mut b, 1);
        assert_eq!(r(&mut b, E + DMAMR), 0);
    }
}
fn switch(b: &mut Bus) {
    pll(b);
    w(b, R, 0x1050001);
    w(b, R + 16, 3);
    assert_eq!(b.rcc().clocks().hclk_hz, 200_000_000);
}
#[test]
fn mdio_vs_tim16() {
    let mut b = bus();
    connected(&mut b);
    switch(&mut b);
    let t = 0x40014400;
    w(&mut b, R + 0xf0, 1 << 17);
    for pad in PADS.mdio {
        af(&mut b, pad, false);
        w(&mut b, E + MACMDIOAR, ID);
        af(&mut b, pad, true);
        advance(&mut b, 64 * 102 * 2);
        assert_eq!(r(&mut b, E + MACMDIODR), 0xffff);
    }
    w(&mut b, t + 44, 64 * 103 - 1);
    w(&mut b, t, 9);
    w(&mut b, E + MACMDIOAR, ID);
    advance(&mut b, 64 * 102 * 2 - 1);
    assert_eq!(r(&mut b, E + MACMDIOAR) & 1, 1);
    advance(&mut b, 1);
    assert_eq!(r(&mut b, E + MACMDIODR), 7);
    assert_eq!(r(&mut b, t) & 1, 1);
    advance(&mut b, 128);
    assert_eq!(r(&mut b, t) & 1, 0);
}
fn start(b: &mut Bus, tx: bool, buf: u32) {
    let desc = RAM + if tx { 0 } else { 128 };
    let regs = if tx {
        [DMACTXDLAR, DMACTXRLR, DMACTXDTPR, DMACTXCR]
    } else {
        [DMACRXDLAR, DMACRXRLR, DMACRXDTPR, DMACRXCR]
    };
    w(b, desc, buf);
    w(b, desc + 8, if tx { 0x8000003c } else { 0 });
    w(b, desc + 12, if tx { 0xb000003c } else { 0xc1000000 });
    w(b, E + MACCR, 0x6003);
    w(b, E + MACPFR, 1);
    w(b, E + DMACIER, 0x8041);
    for (reg, v) in regs
        .into_iter()
        .zip([desc, 3, desc + 16, if tx { 1 } else { 513 }])
    {
        w(b, E + reg, v);
    }
}
#[test]
fn dma_matrix_and_routing() {
    for addr in [
        RAM + 512,
        0x30000000,
        0x30020000,
        0x30040000,
        0x38000000,
        0x38800000,
        0x20000000,
        0,
        0x08000000,
    ] {
        let mut b = bus();
        connected(&mut b);
        advance(&mut b, 6_400_000);
        if addr == 0x38800000 {
            w(&mut b, R + 0xe0, 0x10000047);
            w(&mut b, P, 1 << 8);
        }
        start(&mut b, false, addr);
        for pad in PADS.rx {
            af(&mut b, pad, false);
            b.push_ethernet_frame(vec![1; 60]).unwrap();
            af(&mut b, pad, true);
            advance(&mut b, 431);
            assert_eq!(r(&mut b, RAM + 140), 0xc1000000);
        }
        b.push_ethernet_frame(vec![2; 60]).unwrap();
        advance(&mut b, 431);
        if matches!(addr, 0x20000000 | 0x38000000 | 0 | 0x08000000) {
            assert_ne!(r(&mut b, E + DMACSR) & 4096, 0);
            continue;
        }
        assert_eq!(r(&mut b, addr), 0x02020202);
        assert!(b.irq_line(61));
    }
}
#[test]
fn tx_pll_and_pads() {
    for missing in PADS.tx.map(Some).into_iter().chain([None]) {
        let mut b = bus();
        connected(&mut b);
        advance(&mut b, 6_400_000);
        if let Some(pad) = missing {
            af(&mut b, pad, false);
        }
        start(&mut b, true, 0x08000000);
        if let Some(pad) = missing {
            af(&mut b, pad, true);
        }
        advance(&mut b, 15);
        switch(&mut b);
        assert_eq!(b.next_event(), Some(Tick(6_400_015 + 2600)));
        advance(&mut b, 2600);
        assert!(b.irq_line(61));
        assert_eq!(
            b.take_ethernet_frames().len(),
            usize::from(missing.is_none())
        );
    }
}

use essiun_stm32h743::{sleep::PowerState, system::Stm32h743System as System};
const LINK: u64 = 6_400_000;
fn sleeping() -> System {
    let mut s = program(&[0xbf30, 0xe7fe]);
    s.bus_mut().load_flash(77 * 4, &0x08000201u32.to_le_bytes());
    s.bus_mut().load_flash(0x200, &0xe7feu16.to_le_bytes());
    connected(s.bus_mut());
    s.run_until(Tick(LINK));
    assert!(s.is_sleeping());
    s
}
#[test]
fn wfi_nvic_and_restore() {
    for tx in [true, false] {
        let mut s = sleeping();
        s.cpu_write32(0xe000e104, 1 << 29).unwrap();
        let b = s.bus_mut();
        start(b, tx, RAM + 512);
        if !tx {
            b.push_ethernet_frame(vec![3; 60]).unwrap();
        }
        w(b, E + MACMDIOAR, ID);
        s.run_until(Tick(LINK + 100));
        let mut restored = System::new(None);
        restored.restore_state(&s.save_state().unwrap()).unwrap();
        for t in [430, 435, 6600] {
            while s.current_tick() < Tick(LINK + t) {
                assert!(s.step_one());
            }
            restored.run_until(Tick(LINK + t));
            assert_eq!(s.snapshot(), restored.snapshot());
            assert_eq!(s.is_sleeping(), t < 431);
        }
        assert_eq!(s.cpu().exception_number, 77);
        assert_eq!(s.snapshot().eth.macmdiodr, 7);
        assert_eq!(s.save_state().unwrap(), restored.save_state().unwrap());
        if tx {
            assert_eq!(s.bus_mut().take_ethernet_frames().len(), 1);
        } else {
            assert_eq!(s.peek(RAM + 512, 4), Some(0x03030303));
        }
    }
}
#[test]
fn fifo_resume_and_reset() {
    let mut s = sleeping();
    let b = s.bus_mut();
    start(b, false, RAM + 512);
    w(b, RAM + 140, 0);
    b.push_ethernet_frame(vec![4; 60]).unwrap();
    s.run_until(Tick(LINK + 500));
    assert_eq!(s.snapshot().eth.mtlrxqdr >> 16, 1);
    let mut restored = System::new(None);
    restored.restore_state(&s.save_state().unwrap()).unwrap();
    for sys in [&mut s, &mut restored] {
        let b = sys.bus_mut();
        w(b, RAM + 140, 0xc1000000);
        w(b, E + DMACRXDTPR, RAM + 144);
        assert_eq!(r(b, RAM + 512), 0x04040404);
    }
    assert_eq!(s.save_state().unwrap(), restored.save_state().unwrap());
    s.reset().unwrap();
    assert_eq!(s.snapshot().eth.maccr, 0x8000);
    s.bus_mut().push_ethernet_frame(vec![1; 60]).unwrap();
}
#[test]
fn stop_discards_wire_and_freezes_mdio() {
    let mut s = program(&[0xbf30, 0xe7fe]);
    connected(s.bus_mut());
    let mode = r(s.bus_mut(), 0x58020000);
    w(s.bus_mut(), 0x58020000, mode & !3);
    for (a, v) in [
        (0x58000000, 1),
        (0x58000080, 1),
        (0xe000e100, 64),
        (0xe000ed10, 4),
    ] {
        s.cpu_write32(a, v).unwrap();
    }
    start(s.bus_mut(), false, RAM + 512);
    w(s.bus_mut(), E + MACMDIOAR, ID);
    s.run_until(Tick(LINK));
    assert_eq!(s.snapshot().power, PowerState::Stop);
    s.bus_mut().push_ethernet_frame(vec![6; 60]).unwrap();
    s.run_until(Tick(LINK + 500));
    assert_eq!(s.snapshot().eth.macmdioar & 1, 1);
    s.bus_mut().gpio_mut(A).set_external(0, Some(true));
    s.run_until(Tick(LINK + 8000));
    assert_eq!(s.snapshot().eth.macmdiodr, 7);
    assert_eq!(s.peek(RAM + 512, 4), Some(0));
    s.bus_mut().push_ethernet_frame(vec![7; 60]).unwrap();
    s.run_until(Tick(LINK + 8500));
    assert_eq!(s.peek(RAM + 512, 4), Some(0x07070707));
}

#[test]
fn independent_kernel_clocks() {
    for tx in [true, false] {
        let mut b = bus();
        connected(&mut b);
        advance(&mut b, LINK);
        w(&mut b, EN, if tx { 3 << 15 } else { 5 << 15 });
        start(&mut b, tx, RAM + 512);
        if !tx {
            b.push_ethernet_frame(vec![1; 60]).unwrap();
        }
        advance(&mut b, 431);
        assert!(b.irq_line(61));
    }
}
#[test]
fn disconnected_mdio_writes_and_phy_power_down() {
    let mut b = bus();
    connected(&mut b);
    w(&mut b, E + MACMDIODR, 0x800);
    af(&mut b, PADS.mdio[0], false);
    w(&mut b, E + MACMDIOAR, 0x405);
    af(&mut b, PADS.mdio[0], true);
    advance(&mut b, 6528);
    w(&mut b, E + MACMDIOAR, 0x40d);
    advance(&mut b, 6528);
    assert_eq!(r(&mut b, E + MACMDIODR), 0x1000);
    w(&mut b, E + MACMDIODR, 0x800);
    w(&mut b, E + MACMDIOAR, 0x405);
    advance(&mut b, 6528);
    w(&mut b, E + DMAMR, 1);
    advance(&mut b, 100);
    assert_eq!(r(&mut b, E + DMAMR), 1);
}

#[test]
fn timestamp_enable_is_never_lenient() {
    use essiun_core::board::MmioPolicy;
    for policy in [MmioPolicy::Strict, MmioPolicy::Lenient] {
        let mut s = program(&[0x6008, 0xe7fe]);
        s.set_mmio_policy(policy);
        connected(s.bus_mut());
        s.cpu_mut().r[..2].copy_from_slice(&[1, E + MACTSCR]);
        s.run_until(Tick(10));
        assert!(
            s.halt_reason()
                .is_some_and(|reason| reason.contains("timestamp"))
        );
    }
}

#[test]
fn energy_detect_clock_loss_stalls_reset_until_cable_arrives() {
    let mut b = bus();
    b.attach_ethernet(PADS, 0);
    setup(&mut b);
    w(&mut b, E + MACMDIODR, 1 << 13);
    w(&mut b, E + MACMDIOAR, (17 << 16) | 0x405);
    advance(&mut b, 64_000 * 256);
    w(&mut b, E + DMAMR, 1);
    advance(&mut b, 20);
    assert_eq!(r(&mut b, E + DMAMR), 1);
    b.plug_ethernet();
    advance(&mut b, 4);
    assert_eq!(r(&mut b, E + DMAMR), 0);
}

#[test]
fn reset_restores_phy_straps_and_reacquires_link() {
    let mut s = sleeping();
    w(s.bus_mut(), E + MACMDIODR, 0xe1);
    w(s.bus_mut(), E + MACMDIOAR, (18 << 16) | 0x405);
    s.run_until(Tick(LINK + 6600));
    w(s.bus_mut(), E + MACMDIOAR, ID);
    s.run_until(Tick(LINK + 13200));
    assert_eq!(s.snapshot().eth.macmdiodr, 0xffff);
    s.reset().unwrap();
    setup(s.bus_mut());
    s.run_until(Tick(2 * LINK + 100_000));
    w(s.bus_mut(), E + MACMDIOAR, 0x1040d);
    s.run_until(Tick(2 * LINK + 107_000));
    assert_eq!(s.snapshot().eth.macmdiodr & 0x24, 0x24);
}

#[test]
fn dma_updates_executing_sram() {
    let mut s = program(&[0x4700]);
    let buf = RAM + 512;
    s.cpu_mut().r[0] = buf | 1;
    let b = s.bus_mut();
    connected(b);
    w(b, buf, 0xe7fee7fe);
    w(b, RAM + 1024, 0xe7fe212a);
    start(b, false, buf);
    start(b, true, RAM + 1024);
    w(b, E + MACCR, 0x7003);
    let mut stepped = s.fork().unwrap();
    for (tick, value) in [(430, 0), (440, 42)] {
        s.run_until(Tick(tick));
        while stepped.current_tick() < Tick(tick) {
            assert!(stepped.step_one());
        }
        assert_eq!(s.snapshot(), stepped.snapshot());
        assert_eq!(s.cpu().reg.r[1], value);
    }
}
