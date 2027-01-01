//! RM0433 §§8.5.8, 56.3 and table 487: clocks, pads, interrupts and trigger signals of FDCAN.
mod common;
use common::{Bus, BusAccessor, P, R, bus, pll, r, w};
use mimop::can::{CanFrame, CanHost};
use mimop::{state::SaveState, time::Tick};
use mimop_stm32h743::{gpio::PortId, system::Stm32h743System as System};

const CAN1: u32 = 0x4000_a000;
const CAN2: u32 = 0x4000_a400;
const CCU: u32 = 0x4000_a800;
const RAM: u32 = 0x4000_ac00;
const CCCR: u32 = 0x18;
const IR: u32 = 0x50;
const TXBRP: u32 = 0xcc;
const TXBAR: u32 = 0xd0;
const APB1HRSTR: u32 = R + 0x94;
const APB1HENR: u32 = R + 0xec;
const APB1HLPENR: u32 = R + 0x114;
const D2CCIP1R: u32 = R + 0x50;
const FDCANEN: u32 = 1 << 8;
const TIM2: u32 = 0x4000_0000;
const TIM3: u32 = 0x4000_0400;
const TIM5: u32 = 0x4000_0c00;
/// HSI 64 MHz clocks the CPU and the 8 MHz HSE clocks the 16 quanta of a bit.
const BIT: u64 = 128;

/// Registers of both system and bus tests.
trait Io {
    fn wr(&mut self, a: u32, v: u32);
    fn rd(&mut self, a: u32) -> u32;
    fn host(&mut self) -> &mut dyn CanHost;
}
impl Io for Bus {
    fn wr(&mut self, a: u32, v: u32) {
        w(self, a, v)
    }
    fn rd(&mut self, a: u32) -> u32 {
        r(self, a)
    }
    fn host(&mut self) -> &mut dyn CanHost {
        self.can_connector()
    }
}
impl Io for System {
    fn wr(&mut self, a: u32, v: u32) {
        self.cpu_write32(a, v).unwrap()
    }
    fn rd(&mut self, a: u32) -> u32 {
        self.cpu_read32(a).unwrap()
    }
    fn host(&mut self) -> &mut dyn CanHost {
        self.bus_mut().can_connector()
    }
}

fn clocks(b: &mut impl Io) {
    b.wr(R, 0x5_0001); // HSEBYP, HSEON, HSION
    b.wr(R + 0xe0, 0xf); // GPIOA to GPIOD
    b.wr(APB1HENR, FDCANEN);
}
/// Select AF9 on a pad.
fn route(b: &mut impl Io, port: PortId, pin: u32) {
    let (moder, afr) = (port.base(), port.base() + 0x20 + 4 * (pin / 8));
    let v = b.rd(moder) & !(3 << (2 * pin)) | 2 << (2 * pin);
    b.wr(moder, v);
    let v = b.rd(afr) & !(15 << (4 * (pin % 8))) | 9 << (4 * (pin % 8));
    b.wr(afr, v);
}
fn pads(b: &mut impl Io) {
    for (port, pin) in [
        (PortId::D, 0),
        (PortId::D, 1),
        (PortId::B, 5),
        (PortId::B, 6),
    ] {
        route(b, port, pin);
    }
}
/// 500 kbit/s, Rx FIFO 0 at 0x400 and Tx buffers at 0x1000, both from the start of the RAM.
fn configure(b: &mut impl Io, base: u32, offset: u32) {
    b.wr(base + CCCR, 1);
    b.wr(base + CCCR, 3);
    b.wr(base + 0x1c, 1 << 25 | 12 << 8 | 1);
    b.wr(base + 0xa0, 16 << 16 | (0x400 + offset));
    b.wr(base + 0xc0, 8 << 16 | (0x1000 + offset));
}
/// Another node on the cable acknowledges the frames.
fn start(b: &mut impl Io, base: u32) {
    b.wr(base + CCCR, 0);
    let n = usize::from(base == CAN2);
    b.host().acknowledge(n, true).unwrap();
}
fn buffer(b: &mut impl Io, offset: u32, id: u32, data: u32) {
    for (i, v) in [id << 18, 4 << 16, data].into_iter().enumerate() {
        b.wr(RAM + 0x1000 + offset + 4 * i as u32, v);
    }
}
fn ready() -> Bus {
    let mut b = bus();
    clocks(&mut b);
    pads(&mut b);
    for (base, offset) in [(CAN1, 0), (CAN2, 0x200)] {
        configure(&mut b, base, offset);
        start(&mut b, base);
    }
    b
}

#[test]
fn registers_need_the_bus_clock() {
    let mut b = bus();
    assert_eq!(r(&mut b, CAN1 + 4), 0);
    w(&mut b, RAM, 7);
    w(&mut b, APB1HENR, FDCANEN);
    assert_eq!(r(&mut b, RAM), 0);
    // ENDN and the reset values of CCCR.
    for base in [CAN1, CAN2] {
        assert_eq!(r(&mut b, base + 4), 0x8765_4321);
        assert_eq!(r(&mut b, base + CCCR), 1);
    }
    assert_eq!(r(&mut b, CCU), 0x1114_1218 & r(&mut b, CCU));
    // Only FDCAN1 has the time-triggered registers.
    assert!(b.read32(&(), CAN1 + 0x104).is_ok());
    assert!(b.read32(&(), CAN2 + 0x104).is_err());
    // The RAM has 10 KiB. The APB bridge repeats a byte on all lanes, as for other registers.
    w(&mut b, RAM + 0x27fc, 0x1122_3344);
    b.write8(&(), RAM + 0x27fd, 0xaa).unwrap();
    assert_eq!(r(&mut b, RAM + 0x27fc), 0xaaaa_aaaa);
    assert!(b.read32(&(), RAM + 0x2800).is_err());
    assert_eq!(b.take_unsupported(), None);
    // The reset clears the registers and keeps the RAM.
    w(&mut b, CAN1 + CCCR, 3);
    w(&mut b, CAN1 + 0x1c, 0x1234);
    w(&mut b, APB1HRSTR, FDCANEN);
    w(&mut b, APB1HRSTR, 0);
    assert_ne!(r(&mut b, CAN1 + 0x1c), 0x1234);
    assert_eq!(r(&mut b, RAM + 0x27fc), 0xaaaa_aaaa);
}

#[test]
fn both_controllers_send_and_receive() {
    let mut b = ready();
    for (n, base, offset, irq) in [(0, CAN1, 0, 19), (1, CAN2, 0x200, 20)] {
        buffer(&mut b, offset, 0x123 + n as u32, 0x0403_0201);
        w(&mut b, base + 0x54, 1); // RF0NE
        w(&mut b, base + 0x5c, 1); // line 0
        w(&mut b, base + TXBAR, 1);
        let now = b.next_event().unwrap();
        b.sync(Tick(now.0 + 200 * BIT));
        assert_eq!(r(&mut b, base + TXBRP), 0);
        let sent = b.can_connector().take_sent(n).unwrap();
        assert_eq!(
            (sent.id, &sent.data[..]),
            (0x123 + n as u32, &[1, 2, 3, 4][..])
        );

        assert!(!b.irq_line(irq));
        let f = CanFrame::data(0x321, false, &[9, 8]).unwrap();
        b.can_connector().send(n, f).unwrap();
        let now = b.next_event().unwrap();
        b.sync(Tick(now.0 + 200 * BIT));
        assert_eq!(r(&mut b, base + 0xa4) & 127, 1);
        assert_eq!(r(&mut b, RAM + 0x400 + offset) >> 18, 0x321);
        assert_eq!(r(&mut b, RAM + 0x408 + offset) & 0xffff, 0x0809);
        assert!(b.irq_line(irq));
        w(&mut b, base + 0x58, 1); // line 1
        assert!(!b.irq_line(irq));
        w(&mut b, base + 0x5c, 2);
        assert!(b.irq_line(irq + 2));
        w(&mut b, base + IR, !0);
        assert!(!b.irq_line(irq + 2));
    }
}

#[test]
fn a_frame_lasts_as_long_as_its_bits() {
    let mut b = ready();
    b.sync(Tick(100 * BIT));
    buffer(&mut b, 0, 0x555, 0x5555_5555);
    w(&mut b, CAN1 + 0xe0, 1); // TXBTIE
    w(&mut b, CAN1 + 0x54, 1 << 9);
    w(&mut b, CAN1 + 0x5c, 1);
    w(&mut b, CAN1 + TXBAR, 1);
    let start = b.next_event().unwrap().0;
    let mut at = start;
    while !b.irq_line(19) {
        at = b.next_event().unwrap().0;
        b.sync(Tick(at));
        assert!(at < start + 200 * BIT);
    }
    // SOF, 11 + 7 arbitration and control bits, 32 data bits, 15 + 1 CRC bits, ACK, its
    // delimiter and the EOF, without the stuff bits.
    let bits = (at - start) / BIT;
    assert!((76..=95).contains(&bits), "{bits}");
}

#[test]
fn kernel_clock_and_pads_are_necessary() {
    let sends = |change: &dyn Fn(&mut Bus)| {
        let mut b = ready();
        change(&mut b);
        buffer(&mut b, 0, 1, 2);
        w(&mut b, CAN1 + TXBAR, 1);
        b.sync(Tick(400 * BIT));
        r(&mut b, CAN1 + TXBRP) == 0
    };
    assert!(sends(&|_| {}));
    assert!(!sends(&|b| w(b, R, 1)), "HSE off");
    assert!(!sends(&|b| w(b, D2CCIP1R, 1 << 28)), "PLL1 off");
    assert!(!sends(&|b| w(b, D2CCIP1R, 3 << 28)), "reserved");
    assert!(!sends(&|b| w(b, PortId::D.base(), 0)), "pads are inputs");
    // Another pad of the same signal serves as well.
    assert!(sends(&|b| {
        w(b, PortId::D.base(), 0);
        route(b, PortId::A, 11);
        route(b, PortId::B, 9);
    }));

    // PLL1Q runs at 100 MHz from the 8 MHz HSE.
    let mut b = bus();
    w(&mut b, P + 12, 2);
    pll(&mut b);
    clocks(&mut b);
    w(&mut b, R, 0x105_0001);
    pads(&mut b);
    w(&mut b, D2CCIP1R, 1 << 28);
    configure(&mut b, CAN1, 0);
    start(&mut b, CAN1);
    buffer(&mut b, 0, 1, 2);
    let start = b.next_event().unwrap_or(Tick(0)).0;
    w(&mut b, CAN1 + TXBAR, 1);
    // A bit has 16 cycles of 100 MHz, which is at most 64 CPU ticks.
    b.sync(Tick(start + 120 * 64));
    assert_eq!(r(&mut b, CAN1 + TXBRP), 0);
}

#[test]
fn sleep_and_reset() {
    const WFI: [u16; 2] = [0xbf30, 0xe7fd];
    for (running, sent) in [(0, false), (FDCANEN, true)] {
        let mut s = common::program_on(System::with_hse(Some(8_000_000), true), &WFI);
        clocks(&mut s);
        pads(&mut s);
        configure(&mut s, CAN1, 0);
        start(&mut s, CAN1);
        buffer(&mut s, 0, 1, 2);
        s.wr(APB1HLPENR, running);
        s.wr(CAN1 + TXBAR, 1);
        // The interrupt of a received frame wakes the core.
        s.wr(CAN1 + 0x54, 1);
        s.wr(CAN1 + 0x5c, 1);
        s.wr(0xe000_e100, 1 << 19);
        let t = s.current_tick().0;
        s.run_until(Tick(t + 300 * BIT));
        assert_eq!(s.host().take_sent(0).is_some(), sent);
        if sent {
            let f = CanFrame::data(0x321, false, &[9]).unwrap();
            s.host().send(0, f).unwrap();
            let before = s.current_tick().0;
            s.run_until(Tick(before + 300 * BIT));
            // The handler at 0x200 returns without clearing the flag.
            assert_eq!(s.rd(CAN1 + IR) & 1, 1);
        }
        let saved = s.save_state().unwrap();
        s.host().connect(0).unwrap();
        s.reset().unwrap();
        clocks(&mut s);
        assert_eq!(s.rd(CAN1 + CCCR), 1);
        assert!(s.host().connect(0).is_err(), "the cable stays connected");
        drop(saved);
    }
}

/// FDCAN1 as the only master of TTCAN level 1. The NTU is a bit of 80 ticks.
fn master(b: &mut Bus) {
    clocks(b);
    pads(b);
    w(b, CAN1 + CCCR, 3);
    w(b, CAN1 + 0x1c, 1 << 25 | 6 << 8 | 1);
    w(b, CAN1 + 0xc0, 8 << 16 | 0x1000);
    w(b, CAN1 + 0x104, 0x10 << 18);
    w(b, CAN1 + 0x108, 1 | 1 << 4);
    w(b, CAN1 + 0x10c, 1 << 16 | 1 << 6); // pulse at each basic cycle
    w(b, CAN1 + 0x110, 0x2000 << 16 | 0x4000);
    let list = [(300, 9 | 1 << 4), (500, 0), (700, 6)];
    for (i, (mark, kind)) in list.into_iter().enumerate() {
        w(b, RAM + 0x2000 + 8 * i as u32, mark << 16 | kind);
    }
    w(b, CAN1 + 0x100, 3 << 16 | 0x2000);
    start(b, CAN1);
}
const CYCLE: u64 = 502 * 80;

#[test]
fn time_triggered_pulses_reach_tim5() {
    let mut b = bus();
    master(&mut b);
    w(&mut b, R + 0xe8, 1 << 3);
    w(&mut b, CAN1 + 0x114, 1 << 8 | 1 << 6); // TTIE, marks in cycle time
    // Count the starts of the basic cycles on ITR6.
    w(&mut b, TIM5 + 0x2c, !0);
    w(&mut b, TIM5 + 8, 1 << 20 | 2 << 4 | 7);
    w(&mut b, TIM5, 1);
    b.sync(Tick(10 * CYCLE + CYCLE / 2));
    let count = r(&mut b, TIM5 + 0x24);
    assert!((9..=11).contains(&count), "{count}");
    assert_eq!(r(&mut b, CAN1 + 0x12c) >> 2 & 15, 0xf, "master in schedule");

    // Capture the trigger time marks on TI1.
    w(&mut b, TIM5, 0);
    w(&mut b, TIM5 + 8, 0);
    w(&mut b, TIM5 + 0x68, 1);
    w(&mut b, TIM5 + 0x18, 1);
    w(&mut b, TIM5 + 0x20, 1);
    w(&mut b, TIM5, 1);
    let mut captures = vec![];
    for _ in 0..3 {
        while r(&mut b, TIM5 + 0x10) & 2 == 0 {
            let at = b.next_event().unwrap();
            b.sync(at);
        }
        captures.push(r(&mut b, TIM5 + 0x34));
    }
    let apart = captures[2] - captures[1];
    assert!(u64::from(apart).abs_diff(CYCLE) <= 80, "{captures:?}");
    assert_eq!(b.take_unsupported(), None);
}

#[test]
fn tim2_triggers_the_stop_watch() {
    let mut b = bus();
    master(&mut b);
    b.sync(Tick(4 * CYCLE));
    w(&mut b, CAN1 + 0x120, !0);
    w(&mut b, CAN1 + 0x114, 1 << 3); // capture the cycle time at a rising edge
    w(&mut b, R + 0xe8, 1);
    w(&mut b, TIM2 + 4, 2 << 4); // TRGO on update
    w(&mut b, TIM2 + 0x2c, 999);
    w(&mut b, TIM2, 1);
    b.sync(Tick(4 * CYCLE + 900));
    assert_eq!(r(&mut b, CAN1 + 0x120) & 1 << 6, 0);
    let before = r(&mut b, CAN1 + 0x138) & 0xffff;
    b.sync(Tick(4 * CYCLE + 1100));
    assert_ne!(r(&mut b, CAN1 + 0x120) & 1 << 6, 0);
    let captured = r(&mut b, CAN1 + 0x13c) >> 16;
    assert!(captured.wrapping_sub(before) <= 2, "{before} {captured}");
}

#[test]
fn tim3_stamps_the_frames() {
    let mut b = ready();
    w(&mut b, CAN1 + CCCR, 1);
    w(&mut b, CAN1 + CCCR, 3);
    w(&mut b, CAN1 + 0x20, 2); // TSS = external
    start(&mut b, CAN1);
    w(&mut b, R + 0xe8, 2);
    w(&mut b, TIM3 + 0x2c, 0xffff);
    w(&mut b, TIM3, 1);
    b.sync(Tick(30 * BIT));
    let f = CanFrame::data(0x321, false, &[9, 8]).unwrap();
    b.can_connector().send(0, f).unwrap();
    while r(&mut b, CAN1 + 0xa4) & 127 == 0 {
        let at = b.next_event().unwrap();
        b.sync(at);
    }
    let end = r(&mut b, TIM3 + 0x24);
    let stamp = r(&mut b, RAM + 0x404) & 0xffff;
    assert!(
        stamp > 30 * BIT as u32 - 64 && stamp < end - 30 * BIT as u32,
        "{stamp} {end}"
    );
    assert_eq!(r(&mut b, CAN1 + 0x24), r(&mut b, TIM3 + 0x24));
}
