//! RM0433 chapter 56, event-driven operation and clock calibration.
use mimop::can::*;
use mimop_stm32_common::ip::fdcan::*;

const CCCR: u32 = 0x18;
const PSR: u32 = 0x44;
const IR: u32 = 0x50;
const RAM: u32 = 0;
/// Message RAM layout of the tests, in bytes.
const FIFO0: u32 = 0x400;
const FIFO1: u32 = 0x800;
const BUFFERS: u32 = 0xc00;
const TX: u32 = 0x1000;
const EVENTS: u32 = 0x2000;
const STD: u32 = 0;
const EXT: u32 = 0x200;

struct Dut(Fdcan);
impl Dut {
    fn new() -> Self {
        let mut c = Fdcan::default();
        c.supply(0, supply());
        Self(c)
    }
    fn wr(&mut self, n: usize, o: u32, v: u32) {
        self.0.access(n, o, Some(v)).unwrap();
    }
    fn rd(&mut self, n: usize, o: u32) -> u32 {
        self.0.access(n, o, None).unwrap()
    }
    fn ram(&mut self, o: u32) -> u32 {
        self.0.ram(RAM + o, None)
    }
    fn set_ram(&mut self, o: u32, v: u32) {
        self.0.ram(RAM + o, Some((v, !0)));
    }
    fn run(&mut self, t: u64) {
        while let Some(d) = self.0.due().filter(|d| d.0 <= t) {
            self.0.service(d.0)
        }
        self.0.service(t)
    }
    /// Ten quanta per bit, FD at twice the rate, and the RAM layout above.
    fn open(&mut self, n: usize, mode: u32) {
        self.wr(n, CCCR, 1);
        self.wr(n, CCCR, 3);
        self.wr(n, CCCR, 3 | mode);
        self.wr(n, 0x1c, 1 << 25 | 6 << 8 | 1); // 1 + 7 + 2
        self.wr(n, 0x0c, 2 << 8); // 1 + 3 + 1
        self.wr(n, 0xa0, 3 << 16 | FIFO0);
        self.wr(n, 0xb0, 2 << 16 | FIFO1);
        self.wr(n, 0xac, BUFFERS);
        self.wr(n, 0xbc, 0x777);
        self.wr(n, 0xc8, 7);
        self.wr(n, 0xc0, 2 << 24 | 2 << 16 | TX);
        self.wr(n, 0xf0, 2 << 16 | EVENTS);
    }
    fn start(&mut self, n: usize) {
        let v = self.rd(n, CCCR);
        self.wr(n, CCCR, v & !3);
        let now = self.0.due().map_or(0, |t| t.0);
        self.run(now);
    }
    fn message(&mut self, buffer: u32, id: u32, head: u32, data: &[u8]) {
        let at = TX + buffer * 72;
        self.set_ram(at, id);
        self.set_ram(at + 4, head);
        for (i, c) in data.chunks(4).enumerate() {
            let mut w = [0; 4];
            w[..c.len()].copy_from_slice(c);
            self.set_ram(at + 8 + 4 * i as u32, u32::from_le_bytes(w));
        }
    }
}
fn supply() -> Supply {
    Supply {
        enabled: true,
        reset: false,
        ratio: Some((1, 1)),
        kernel_hz: 1_000_000,
        pins: 3,
        stamp: 0x1234,
    }
}
const TEST_LOOP: u32 = 1 << 7 | 1 << 5;
const FDOE: u32 = 1 << 8;
const BRSE: u32 = 1 << 9;

/// Loopback needs no other node.
fn looped(mode: u32) -> Dut {
    let mut d = Dut::new();
    d.open(0, TEST_LOOP | mode);
    d.wr(0, 0x10, 16);
    d
}

#[test]
fn reset_values_and_write_protection() {
    let mut d = Dut::new();
    for n in 0..2 {
        for (o, v) in [
            (0x00, 0x3214_1218),
            (0x04, 0x8765_4321),
            (0x0c, 0xa33),
            (0x10, 0x80),
            (0x18, 1),
            (0x1c, 0x0600_0a03),
            (0x28, 0xffff_0000),
            (0x2c, 0xffff),
            (0x44, 0x707),
            (0x90, 0x1fff_ffff),
            (0xc4, 0x20_0000),
        ] {
            assert_eq!(d.rd(n, o), v, "{n} {o:#x}");
        }
        assert_eq!(d.rd(n, IR), 0);
        // §56.4.1. Configuration needs INIT and CCE, and CCE needs INIT first.
        d.wr(n, 0x1c, 0);
        d.wr(n, CCCR, 0xf3e7);
        assert_eq!(d.rd(n, CCCR), 3);
        assert_eq!(d.rd(n, 0x1c), 0x0600_0a03);
        d.wr(n, CCCR, 0xffe7);
        assert_eq!(d.rd(n, CCCR), 0xf3e7);
        d.wr(n, 0x1c, !0);
        assert_eq!(d.rd(n, 0x1c), 0xffff_ff7f);
        // Clearing INIT clears CCE.
        d.wr(n, CCCR, 0xf302);
        assert_eq!(d.rd(n, CCCR), 0xf300);
        d.wr(n, 0x1c, 0);
        assert_eq!(d.rd(n, 0x1c), 0xffff_ff7f);
        // §56.5.15, IR.ARA.
        d.rd(n, 0x60);
        assert_eq!(d.rd(n, IR) >> 29, 1);
        d.wr(n, IR, 1 << 29);
        assert_eq!(d.rd(n, IR), 0);
    }
    assert_eq!(
        [0, 4, 8, 12, 16, 20].map(|o| d.rd(2, o)),
        [0x1114_1218, 4, 0x0203_ffff, 0, 0, 0]
    );
}

#[test]
fn loopback_stores_fifo_event_and_timestamp() {
    let mut d = looped(0);
    d.wr(0, 0x20, 1);
    d.wr(0, 0xe0, 1);
    d.wr(0, CCCR, TEST_LOOP);
    // Eleven recessive bits of ten cycles.
    d.run(109);
    assert_eq!(d.rd(0, PSR) >> 3 & 3, 0);
    d.run(110);
    assert_eq!(d.rd(0, PSR) >> 3 & 3, 1);
    d.message(0, 0x123 << 18, 0x5a80_0000 | 3 << 16, &[1, 2, 3]);
    d.run(250);
    d.wr(0, 0xd0, 1);
    assert_eq!(d.rd(0, 0xcc), 1);
    d.run(260);
    assert_eq!(d.rd(0, PSR) >> 3 & 3, 3);
    let clone = postcard::to_allocvec(&d.0).unwrap();
    let mut other = Dut(postcard::from_bytes(&clone).unwrap());
    for d in [&mut d, &mut other] {
        d.run(2000);
        assert_eq!([0xcc, 0xd8, 0xdc].map(|o| d.rd(0, o)), [0, 1, 0]);
        // RF0N, TC and TEFN.
        assert_eq!(d.rd(0, IR), 1 | 1 << 9 | 1 << 12);
        assert_eq!(d.rd(0, 0xa4), 1 << 16 | 1);
        assert_eq!(d.ram(FIFO0), 0x123 << 18);
        // ANMF, DLC and the bit count at the start of the frame.
        assert_eq!(d.ram(FIFO0 + 4), 1 << 31 | 3 << 16 | 25);
        assert_eq!(d.ram(FIFO0 + 8), 0x030201);
        assert_eq!(d.rd(0, 0xf4), 1 << 16 | 1);
        assert_eq!(d.ram(EVENTS), 0x123 << 18);
        assert_eq!(d.ram(EVENTS + 4), 0x5a40_0000 | 3 << 16 | 25);
        d.wr(0, 0xa8, 0);
        d.wr(0, 0xf8, 0);
        assert_eq!(d.rd(0, 0xa4), 1 << 16 | 1 << 8);
        assert_eq!(d.rd(0, 0xf4), 1 << 16 | 1 << 8);
        assert_eq!(d.rd(0, 0x24), 200);
        d.wr(0, 0x24, 0);
        assert_eq!(d.rd(0, 0x24), 0);
    }
    assert_eq!(postcard::to_allocvec(&d.0), postcard::to_allocvec(&other.0));
}

#[test]
fn fd_formats_follow_the_configuration() {
    // Table 492.
    for (mode, head, fd, brs) in [
        (0, 3 << 20, false, false),
        (FDOE, 1 << 20, false, false),
        (FDOE, 3 << 20, true, false),
        (FDOE | BRSE, 2 << 20, true, false),
        (FDOE | BRSE, 3 << 20, true, true),
    ] {
        let mut d = looped(mode);
        d.start(0);
        let data: Vec<u8> = (0..64).collect();
        d.message(0, 1 << 31 | 1 << 30 | 0x1234567, head | 15 << 16, &data);
        d.wr(0, 0xd0, 1);
        d.run(20_000);
        let e = d.0.monitor(0).unwrap();
        assert_eq!(e.kind, Kind::Delivered, "{mode:#x}");
        assert_eq!((e.frame.fd, e.frame.brs, e.frame.esi), (fd, brs, fd));
        // A classic frame with DLC 15 has eight data bytes.
        assert_eq!(e.frame.data, data[..if fd { 64 } else { 8 }]);
        assert_eq!(
            d.ram(FIFO0 + 4) >> 16,
            0x8000 | u32::from(fd) << 5 | u32::from(brs) << 4 | 15
        );
        assert_eq!(d.ram(FIFO0) >> 30, 1 | u32::from(fd) << 1);
        assert_eq!(d.ram(FIFO0 + 68), if fd { 0x3f3e3d3c } else { 0 });
        let psr = d.rd(0, PSR);
        assert_eq!(psr >> 11 & 7, (u32::from(fd) * 5) | (u32::from(brs) << 1));
        assert_eq!((psr & 7, psr >> 8 & 7), (0, if brs { 0 } else { 7 }));
        // A read clears the flags and sets both codes to no change.
        assert_eq!(d.rd(0, PSR), 0x70f);
    }
}

#[test]
fn element_sizes_truncate_and_pad() {
    let mut d = looped(FDOE);
    d.wr(0, 0xbc, 1);
    d.wr(0, 0xc8, 0);
    let data: Vec<u8> = (1..=16).collect();
    d.start(0);
    d.set_ram(TX + 72, 0x5555_5555);
    d.message(0, 0, 1 << 21 | 10 << 16, &data);
    d.wr(0, 0xd0, 1);
    d.run(20_000);
    let sent = d.0.monitor(0).unwrap().frame.data;
    assert_eq!(sent, [&data[..8], &[0xcc; 8][..]].concat());
    assert_eq!(d.ram(FIFO0 + 4) >> 16 & 15, 10);
    assert_eq!(d.ram(FIFO0 + 16), 0xcccc_cccc);
    assert_eq!(d.ram(FIFO0 + 20), 0);
}

#[test]
fn filters_choose_the_target() {
    let mut d = looped(0);
    // Range to FIFO 1, mask with high priority, buffer 33, reject, and remote frames.
    for (i, v) in [
        1 << 27,
        2 << 27 | 0x100 << 16 | 0x10f,
        2 << 30 | 5 << 27 | 0x200 << 16 | 0x700,
        7 << 27 | 0x300 << 16 | 33,
        1 << 30 | 2 << 27 | 0x300 << 16 | 0x301,
        3 << 27 | 0x400 << 16 | 0x4ff,
        1 << 30 | 4 << 27 | 0x500 << 16 | 0x501,
    ]
    .into_iter()
    .enumerate()
    {
        d.set_ram(STD + 4 * i as u32, v);
    }
    // Extended: range with the AND mask, and range without it.
    d.set_ram(EXT, 1 << 29 | 0x10);
    d.set_ram(EXT + 4, 0x1f);
    d.set_ram(EXT + 8, 2 << 29 | 0xf10);
    d.set_ram(EXT + 12, 3 << 30 | 0xf2f);
    d.wr(0, 0x84, 7 << 16 | STD);
    d.wr(0, 0x88, 2 << 16 | EXT);
    d.wr(0, 0x90, 0xff);
    d.wr(0, 0x80, 2 | 3 << 2 | 1 << 4);
    d.start(0);
    let mut t = 1000;
    let mut send = |d: &mut Dut, t0: u32| {
        d.wr(0, IR, !0);
        d.message(0, t0, 0, &[]);
        d.wr(0, 0xd0, 1);
        t += 2000;
        d.run(t);
        let fill = [0xa4, 0xb4].map(|o| d.rd(0, o) & 127);
        for (o, n) in [(0xa4, 0xa8), (0xb4, 0xb8)] {
            let s = d.rd(0, o);
            if s & 127 != 0 {
                d.wr(0, n, s >> 8 & 63)
            }
        }
        (fill, d.rd(0, IR) & 0x8_01ff & !(1 << 9), d.rd(0, 0x94))
    };
    let std = |id: u32| id << 18;
    assert_eq!(send(&mut d, std(0x10f)), ([0, 1], 1 << 4, 0));
    let index = d.ram(FIFO1 + 4) >> 24;
    assert_eq!(index, 1);
    // FIFO 0 is new, and HPMS names filter 2, MSI 10 and index 0.
    assert_eq!(send(&mut d, std(0x2aa)), ([1, 0], 1 | 256, 2 << 8 | 2 << 6));
    assert_eq!(send(&mut d, std(0x300)), ([0, 0], 1 << 19, 2 << 8 | 2 << 6));
    assert_eq!([0x98, 0x9c].map(|o| d.rd(0, o)), [0, 2]);
    assert_eq!(d.ram(BUFFERS + 33 * 72), std(0x300));
    // §56.4.3. A locked buffer does not match, so the next element takes the frame.
    assert_eq!(send(&mut d, std(0x300)).0, [0, 1]);
    d.wr(0, 0x9c, 2);
    assert_eq!(send(&mut d, std(0x300)).0, [0, 0]);
    assert_eq!(send(&mut d, std(0x4aa)).0, [0, 0]);
    assert_eq!(send(&mut d, std(0x501)), ([0, 0], 256, 6 << 8));
    // No match: FIFO 1 for standard frames, rejection for extended ones.
    assert_eq!(send(&mut d, std(0x600)).0, [0, 1]);
    assert_eq!(send(&mut d, 1 << 30 | 0x20).0, [0, 0]);
    assert_eq!(send(&mut d, 1 << 30 | 0xa12).0, [1, 0]);
    assert_eq!(send(&mut d, 1 << 30 | 0xf25).0, [0, 1]);
    // RRFS rejects standard remote frames only.
    assert_eq!(send(&mut d, 1 << 29 | std(0x10f)).0, [0, 0]);
    assert_eq!(send(&mut d, 3 << 29 | 0x12).0, [1, 0]);
}

#[test]
fn rx_fifo_blocks_or_overwrites() {
    for overwrite in [false, true] {
        let mut d = looped(0);
        d.wr(
            0,
            0xa0,
            u32::from(overwrite) << 31 | 2 << 24 | 3 << 16 | FIFO0,
        );
        d.start(0);
        let mut flags = vec![];
        for i in 0..5 {
            d.message(0, i << 18, 0, &[]);
            d.wr(0, 0xd0, 1);
            d.run(2000 * u64::from(i + 1));
            flags.push(d.rd(0, IR) & 15);
            d.wr(0, IR, 7);
        }
        let status = d.rd(0, 0xa4);
        let ids = [0, 1, 2].map(|i| d.ram(FIFO0 + i * 72) >> 18);
        if overwrite {
            assert_eq!(flags, [1, 3, 5, 1, 1]);
            assert_eq!(status, 1 << 24 | 2 << 16 | 2 << 8 | 3);
            assert_eq!(ids, [3, 4, 2]);
        } else {
            assert_eq!(flags, [1, 3, 5, 8, 8]);
            assert_eq!(status, 1 << 25 | 1 << 24 | 3);
            assert_eq!(ids, [0, 1, 2]);
            d.wr(0, IR, 8);
            assert_eq!(d.rd(0, 0xa4) >> 25, 0);
        }
        // Acknowledging the second oldest element releases both.
        let second = (status >> 8 & 63) + 1;
        d.wr(0, 0xa8, second % 3);
        assert_eq!(d.rd(0, 0xa4) & 0x7f, 1);
    }
}

#[test]
fn debug_messages_advance_in_order() {
    let mut d = looped(0);
    for i in 0..3 {
        d.set_ram(4 * i, 7 << 27 | (i + 1) << 16 | (i + 1) << 9 | (60 + i));
    }
    d.wr(0, 0xbc, 0);
    d.wr(0, 0x84, 3 << 16);
    d.start(0);
    let mut t = 0;
    for (id, state) in [
        (2, 0),
        (1, 1),
        (1, 1),
        (3, 0),
        (1, 1),
        (2, 2),
        (3, 3),
        (1, 3),
    ] {
        d.message(0, id << 18, 0, &[]);
        d.wr(0, 0xd0, 1);
        t += 2000;
        d.run(t);
        assert_eq!(d.rd(0, 0xb4) >> 30, state);
    }
    assert_eq!([0x98, 0x9c].map(|o| d.rd(0, o)), [0, 0]);
    assert_eq!(d.rd(0, IR) >> 19 & 1, 0);
    assert_eq!(d.ram(BUFFERS + 62 * 16), 3 << 18);
}

#[test]
fn tx_priority_fifo_and_queue() {
    // Figures 741 and 742: three dedicated buffers and a FIFO or queue.
    for queue in [false, true] {
        let mut d = looped(0);
        d.wr(0, 0xc8, 0);
        d.wr(0, 0xc0, u32::from(queue) << 30 | 5 << 24 | 3 << 16 | TX);
        d.start(0);
        assert_eq!(
            d.rd(0, 0xc4),
            if queue { 3 << 16 } else { 3 << 16 | 3 << 8 | 5 }
        );
        for (i, id) in [3, 15, 8, 24, 4, 2].into_iter().enumerate() {
            d.set_ram(TX + 16 * i as u32, id << 18);
            d.set_ram(TX + 16 * i as u32 + 4, 0);
        }
        d.wr(0, 0xd0, 0x3f);
        assert_eq!(
            d.rd(0, 0xc4),
            if queue { 6 << 16 } else { 6 << 16 | 3 << 8 | 2 }
        );
        d.run(50_000);
        let order: Vec<_> = std::iter::from_fn(|| d.0.monitor(0))
            .map(|e| e.frame.id)
            .collect();
        assert_eq!(
            order,
            if queue {
                [2, 3, 4, 8, 15, 24]
            } else {
                [3, 8, 15, 24, 4, 2]
            }
        );
        assert_eq!(d.rd(0, IR) >> 11 & 1, u32::from(!queue));
    }
}

#[test]
fn cancellation_and_single_shot() {
    let mut d = Dut::new();
    d.open(0, 0);
    d.wr(0, 0xe4, !0);
    d.start(0);
    for i in 0..3 {
        d.message(i, (i + 1) << 18, 1 << 23, &[]);
    }
    d.wr(0, 0xd0, 7);
    let t = d.0.due().unwrap().0;
    d.run(t);
    // Buffer 0 is on the bus without an acknowledge. Buffer 1 waits.
    d.wr(0, 0xd4, 3);
    assert_eq!([0xcc, 0xdc].map(|o| d.rd(0, o)), [5, 2]);
    assert_eq!(d.rd(0, IR) >> 10 & 1, 1);
    d.run(t + 1000);
    assert_eq!([0xcc, 0xd8, 0xdc].map(|o| d.rd(0, o)), [4, 0, 3]);
    assert_eq!(d.rd(0, PSR) & 7, 3);
    // §56.5.41. An idle buffer finishes at once, one outside TXBC never.
    d.wr(0, IR, !0);
    let buffers = (d.rd(0, 0xc0) >> 16 & 63) + (d.rd(0, 0xc0) >> 24 & 63);
    d.wr(0, 0xd4, 8 | 1 << buffers);
    assert_eq!(d.rd(0, 0xdc), 11);
    assert_eq!(d.rd(0, IR) >> 10 & 1, 1);

    // §56.4.1. DAR reports success as an event in spite of cancellation.
    let mut d = looped(1 << 6);
    d.start(0);
    d.message(0, 0, 1 << 23, &[]);
    d.wr(0, 0xd0, 1);
    d.run(5000);
    assert_eq!([0xcc, 0xd8, 0xdc].map(|o| d.rd(0, o)), [0, 1, 0]);
    assert_eq!(d.ram(EVENTS + 4) >> 22 & 3, 2);
    let mut d = Dut::new();
    d.open(0, 1 << 6);
    d.start(0);
    d.wr(0, 0xd0, 1);
    d.run(5000);
    assert_eq!([0xcc, 0xd8, 0xdc].map(|o| d.rd(0, o)), [0, 0, 1]);
}

#[test]
fn event_fifo_drops_when_full() {
    let mut d = looped(0);
    d.wr(0, 0xf0, 2 << 24 | 2 << 16 | EVENTS);
    d.start(0);
    d.message(0, 0, 1 << 23, &[]);
    let mut flags = vec![];
    for i in 0..3 {
        d.wr(0, 0xd0, 1);
        d.run(5000 * (i + 1));
        flags.push(d.rd(0, IR) >> 12 & 15);
        d.wr(0, IR, 0x7000);
    }
    assert_eq!(flags, [1, 7, 8]);
    assert_eq!(d.rd(0, 0xf4), 3 << 24 | 2);
    d.wr(0, IR, 1 << 15);
    d.wr(0, 0xf8, 1);
    assert_eq!(d.rd(0, 0xf4), 0);
}

#[test]
fn host_frames_errors_and_bus_off() {
    let mut d = Dut::new();
    d.open(0, 0);
    d.wr(0, 0x54, !0);
    d.wr(0, 0x58, 1 << 25);
    d.wr(0, 0x5c, 3);
    d.start(0);
    d.0.send(0, CanFrame::data(7, false, &[9]).unwrap())
        .unwrap();
    d.run(3000);
    assert_eq!(d.ram(FIFO0), 7 << 18);
    assert_eq!(d.0.irqs(), [true, false, false, false, false]);
    d.wr(0, IR, !0);
    assert_eq!(d.0.irqs(), [false; 5]);
    d.0.fault_next(0, Fault::Crc);
    d.0.send(0, CanFrame::data(7, false, &[9]).unwrap())
        .unwrap();
    d.run(6000);
    assert_eq!(d.rd(0, 0x40), 1 << 16 | 1 << 8);
    assert_eq!(d.rd(0, 0x40), 1 << 8);
    assert_eq!(d.rd(0, PSR) & 0x707, 0x706);
    assert_eq!(d.rd(0, IR) >> 27 & 3, 1);

    // §56.4.2. Thirty-two transmit errors lead to Bus_Off, which sets INIT.
    d.wr(0, IR, !0);
    d.message(0, 0, 0, &[]);
    d.wr(0, 0xd0, 1);
    d.0.acknowledge(0, true).unwrap();
    let mut t = 6000;
    while d.rd(0, CCCR) & 1 == 0 {
        d.0.fault_next(0, Fault::Recessive);
        t += 200;
        d.run(t);
        assert!(t < 200_000);
    }
    assert_eq!(d.rd(0, PSR) >> 5 & 7, 7);
    assert_eq!(d.rd(0, IR) >> 23 & 7, 7);
    assert_eq!(d.0.irqs()[..2], [true, true]);
    assert_eq!(d.rd(0, 0xcc), 1);
    d.wr(0, CCCR, 0);
    d.rd(0, PSR);
    d.run(t + 11 * 10 * 3 + 5);
    // ECR.REC counts sequences of eleven recessive bits, each with a Bit0 error.
    assert_eq!(d.rd(0, 0x40) >> 8 & 127, 3);
    assert_eq!(d.rd(0, PSR) & 0x87, 0x85);
    d.run(t + 11 * 10 * 128 + 5);
    assert_eq!(d.rd(0, PSR) >> 7 & 1, 1);
    d.run(t + 11 * 10 * 129);
    assert_eq!(d.rd(0, PSR) >> 5 & 7, 0);
    d.run(t + 11 * 10 * 129 + 3000);
    assert_eq!(d.rd(0, 0xd8), 1);
}

#[test]
fn monitoring_and_restricted_operation() {
    // Bus monitoring sends nothing, so the host gets no acknowledge, and TXBRP stays empty.
    for (mode, acknowledged) in [(1 << 5, false), (1 << 2, true)] {
        let mut d = Dut::new();
        d.open(0, mode);
        d.start(0);
        d.wr(0, 0xd0, 1);
        assert_eq!(d.rd(0, 0xcc), u32::from(acknowledged));
        d.0.send(0, CanFrame::data(7, false, &[9]).unwrap())
            .unwrap();
        d.run(3000);
        let e = d.0.monitor(0).unwrap();
        assert_eq!(e.transmitters, [1]);
        assert_eq!(e.kind == Kind::Delivered, acknowledged);
        assert_eq!(d.rd(0, 0xa4) & 1, u32::from(acknowledged));
        d.0.fault_next(0, Fault::Crc);
        d.0.send(0, CanFrame::data(7, false, &[9]).unwrap())
            .unwrap();
        d.run(6000);
        // Restricted operation logs the error but keeps the counters.
        if acknowledged {
            assert_eq!(d.rd(0, 0x40), 1 << 16);
            let v = d.rd(0, CCCR);
            d.wr(0, CCCR, v & !4);
            d.run(9000);
            assert!(d.0.monitor(0).is_some());
        }
    }
}

#[test]
fn timeout_and_stamp_counters() {
    let mut d = Dut::new();
    d.open(0, 0);
    d.wr(0, 0x20, 1 << 16 | 1);
    d.wr(0, 0x28, 50 << 16 | 1);
    assert_eq!(d.rd(0, 0x2c), 50);
    d.wr(0, CCCR, 0);
    // The prescaler counts two bits of ten cycles.
    d.run(100);
    assert_eq!(d.rd(0, 0x2c), 45);
    d.wr(0, 0x2c, 0);
    d.run(1090);
    assert_eq!((d.rd(0, 0x2c), d.rd(0, IR)), (1, 0));
    d.run(1100);
    assert_eq!((d.rd(0, 0x2c), d.rd(0, IR)), (50, 1 << 18));
    d.run(20 * 0xffff);
    assert_eq!(d.rd(0, 0x24), 0xffff);
    d.wr(0, IR, !0);
    assert_eq!(d.rd(0, IR), 0);
    d.run(20 * 0x10000);
    assert_eq!(d.rd(0, 0x24), 0);
    assert_eq!(d.rd(0, IR) >> 16 & 1, 1);

    // Rx FIFO 0 starts the counter with its first element.
    let mut d = Dut::new();
    d.open(0, 0);
    d.wr(0, 0x28, 30 << 16 | 2 << 1 | 1);
    d.start(0);
    d.run(5000);
    assert_eq!((d.rd(0, 0x2c), d.rd(0, IR)), (30, 0));
    d.0.send(0, CanFrame::data(7, false, &[]).unwrap()).unwrap();
    while d.rd(0, 0xa4) == 0 {
        let t = d.0.due().unwrap().0;
        d.run(t)
    }
    let t = d.0.due().unwrap().0 - 300;
    d.run(t + 250);
    assert_eq!(d.rd(0, 0x2c), 5);
    let mut empty = Dut(d.0.clone());
    empty.wr(0, 0xa8, 0);
    assert_eq!(empty.rd(0, 0x2c), 30);
    d.run(t + 300);
    assert_eq!((d.rd(0, 0x2c), d.rd(0, IR) >> 18), (0, 1));
    d.run(t + 9000);
    assert_eq!(d.rd(0, 0x2c), 0);

    // The external counter is TIM3.
    let mut d = looped(0);
    d.wr(0, 0x20, 2);
    assert_eq!(d.rd(0, 0x24), 0x1234);
    d.start(0);
    d.wr(0, 0xd0, 1);
    d.run(3000);
    assert_eq!(d.ram(FIFO0 + 4) & 0xffff, 0x1234);
}

#[test]
fn clock_stop_waits_for_the_last_frame() {
    let mut d = looped(0);
    d.start(0);
    d.wr(0, 0xd0, 1);
    d.wr(0, CCCR, TEST_LOOP | 16);
    assert_eq!(d.rd(0, CCCR), TEST_LOOP | 16);
    d.run(3000);
    assert_eq!(d.rd(0, 0xd8), 1);
    assert_eq!(d.rd(0, CCCR), TEST_LOOP | 16 | 9);
    // INIT stays set until the request is withdrawn.
    d.wr(0, CCCR, TEST_LOOP | 16);
    assert_eq!(d.rd(0, CCCR), TEST_LOOP | 16 | 9);
    d.wr(0, CCCR, TEST_LOOP);
    assert_eq!(d.rd(0, CCCR), TEST_LOOP | 1);
    d.wr(0, CCCR, TEST_LOOP);
    assert_eq!(d.rd(0, CCCR), TEST_LOOP);
}

#[test]
fn transmit_pause_and_test_pins() {
    for (pause, gap) in [(0, 30), (1 << 14, 50)] {
        let mut d = looped(pause);
        d.start(0);
        d.wr(0, 0xd0, 3);
        d.run(5000);
        let [a, b] = [(); 2].map(|()| d.0.monitor(0).unwrap());
        assert_eq!(b.start - a.end, gap);
    }
    let mut d = Dut::new();
    d.open(0, 1 << 7);
    d.wr(0, 0x10, 2 << 5);
    assert_eq!(d.rd(0, 0x10), 2 << 5);
    d.wr(0, 0x10, 3 << 5);
    assert_eq!(d.rd(0, 0x10), 3 << 5 | 1 << 7);
    // The register holds its reset value without CCCR.TEST.
    d.wr(0, CCCR, 3);
    assert_eq!(d.rd(0, 0x10), 1 << 7);
}

#[test]
fn protocol_exception() {
    for (disabled, pxe) in [(0, 1), (1 << 12, 0)] {
        let mut d = Dut::new();
        d.open(0, FDOE | disabled);
        d.start(0);
        let mut f = CanFrame::data(7, false, &[9]).unwrap();
        f.fd = true;
        d.0.reserve_next(0);
        d.0.send(0, f.clone()).unwrap();
        d.run(5000);
        assert_eq!(d.rd(0, 0xa4), 0);
        assert_eq!(d.rd(0, PSR) >> 14, pxe);
        assert_eq!(d.rd(0, 0x40) >> 16, u32::from(pxe == 0));
        d.0.send(0, f).unwrap();
        d.run(10_000);
        assert_eq!(d.rd(0, 0xa4) & 127, 1);
    }
}

#[test]
fn transmitter_delay_offset() {
    let mut d = looped(FDOE | BRSE);
    d.wr(0, 0x0c, 1 << 23 | 2 << 8);
    d.wr(0, 0x48, 5 << 8);
    d.start(0);
    d.message(0, 0, 3 << 20, &[]);
    d.wr(0, 0xd0, 1);
    d.run(3000);
    assert_eq!(d.rd(0, PSR) >> 16, 5);
}

#[test]
fn kernel_clock_and_gating() {
    let mut d = looped(0);
    d.wr(0, 0x20, 1);
    d.wr(0, CCCR, TEST_LOOP);
    // Five CPU cycles for two kernel cycles.
    let s = Supply {
        ratio: Some((5, 2)),
        ..supply()
    };
    d.0.supply(0, s);
    assert_eq!(d.0.due(), Some(mimop::Tick(275)));
    d.run(2500);
    assert_eq!(d.rd(0, 0x24), 100);
    d.0.supply(2500, Supply { ratio: None, ..s });
    assert_eq!(d.0.due(), None);
    d.run(10_000);
    assert_eq!(d.rd(0, 0x24), 100);
    d.0.supply(10_000, s);
    d.run(12_500);
    assert_eq!(d.rd(0, 0x24), 200);
    d.0.supply(
        12_500,
        Supply {
            enabled: false,
            ..s
        },
    );
    assert_eq!(d.rd(0, CCCR), 0);
    d.0.supply(12_500, Supply { reset: true, ..s });
    d.0.supply(12_500, s);
    assert_eq!(d.rd(0, CCCR), 1);

    // §56.7.2. CDIV divides the kernel clock for both controllers, and the register needs
    // FDCAN1 in configuration mode.
    let mut d = Dut::new();
    d.wr(2, 4, 1 << 6 | 3 << 16);
    assert_eq!(d.rd(2, 4), 4);
    d.open(1, TEST_LOOP);
    d.wr(0, CCCR, 1);
    d.wr(0, CCCR, 3);
    d.wr(2, 4, 1 << 6 | 3 << 16);
    assert_eq!(d.rd(2, 4), 1 << 6 | 3 << 16);
    d.wr(1, 0x20, 1);
    d.wr(1, CCCR, TEST_LOOP);
    d.run(6000);
    assert_eq!(d.rd(1, 0x24), 100);
}

/// Two controllers of one board on an external bus whose times are kernel cycles.
struct Net {
    d: Dut,
    bus: CanBus,
    quartz: Node,
    nodes: [Node; 2],
}
impl Net {
    fn new(d: Dut, bit: u64) -> Self {
        let mut bus = CanBus::default();
        let quartz = bus.source(Timing::new(bit), Timing::new(bit), 0);
        let nodes = [(); 2].map(|()| bus.attach(Timing::new(1), true));
        let mut net = Self {
            d,
            bus,
            quartz,
            nodes,
        };
        for n in 0..2 {
            net.d.0.connect(n).unwrap();
        }
        net
    }
    fn run(&mut self, limit: u64) -> Vec<Event> {
        let mut events = vec![];
        let mut last = 0;
        loop {
            let board = self.d.0.due().map(|t| t.0);
            // The controllers get a turn as soon as the bus is free.
            let free = Some(self.bus.idle_at()).filter(|&at| at > last);
            let next = self.bus.next_event();
            let Some(at) = [board, next, free].into_iter().flatten().min() else {
                break;
            };
            if at > limit {
                break;
            }
            last = at;
            self.d.0.service(at);
            if at >= self.bus.idle_at() {
                for (n, &id) in self.nodes.iter().enumerate() {
                    let p = self.d.0.port(n);
                    self.bus.set_fd(id, p.fd);
                    self.bus
                        .configure(id, p.timing, p.silent, p.enabled, p.passive);
                    if let Some(f) = p.request {
                        self.bus.inject(id, at, f).unwrap();
                    }
                }
            }
            if self.bus.next_event() == Some(at) {
                let e = self.bus.step_one().unwrap();
                for (n, &id) in self.nodes.iter().enumerate() {
                    self.d.0.observe(n, id, &e);
                }
                events.push(e);
            }
        }
        self.d.0.service(limit);
        events
    }
}

#[test]
fn clock_calibration() {
    let mut d = Dut::new();
    for n in 0..2 {
        d.open(n, 0);
    }
    // §56.4.6. Ten quanta per bit, a field of 64 bits, and a minimum of 4 * 32 periods.
    d.wr(2, 4, 4 << 8 | 1 << 7 | 10);
    d.wr(2, 12, 2000);
    d.wr(2, 20, 3);
    // Messages with identifier 1 come from the node with a quartz and go to buffer 0.
    d.set_ram(STD, 7 << 27 | 1 << 16);
    d.wr(0, 0x84, 1 << 16 | STD);
    let mut net = Net::new(d, 83);
    for n in 0..2 {
        assert_eq!(net.d.rd(n, CCCR) & 4, 4, "restricted until calibration");
        net.d.wr(n, CCCR, 4);
    }
    let frame = |id| CanFrame::data(id, false, &[0xaa; 8]).unwrap();
    // The first frame only gives the shortest distance between falling edges.
    net.bus.inject(net.quartz, 1000, frame(2)).unwrap();
    net.run(20_000);
    assert_eq!(net.d.rd(2, 8) >> 30, 0);
    assert_eq!(net.d.rd(0, 0xa4) & 127, 0);
    net.bus.inject(net.quartz, 20_000, frame(2)).unwrap();
    let e = net.run(40_000).pop().unwrap();
    assert_eq!((e.kind, e.receivers), (Kind::Delivered, net.nodes.to_vec()));
    assert_eq!(net.d.rd(2, 8) >> 30, 1);
    assert_eq!(net.d.rd(2, 16), 2);
    assert!(net.d.0.irqs()[4]);
    net.d.wr(2, 16, 3);
    // Neither controller sends before the precision calibration.
    net.d.message(0, 9 << 18, 0, &[]);
    net.d.wr(1, 0xd0, 1);
    net.d.wr(1, 0xe0, 1);
    net.run(42_000);
    assert_eq!(net.d.rd(1, 0xcc), 1);
    // §56.4.6. Five bytes are too short for a field of 64 bits.
    let short = CanFrame::data(1, false, &[0xaa; 5]).unwrap();
    let left = net.d.rd(2, 12) >> 16;
    net.bus.inject(net.quartz, 42_000, short).unwrap();
    net.run(55_000);
    assert_eq!(net.d.rd(2, 8) >> 30, 1);
    assert!(net.d.rd(2, 12) >> 16 < left, "waits for a quartz message");
    net.d.wr(0, 0x98, 1);
    net.bus.inject(net.quartz, 55_000, frame(1)).unwrap();
    net.run(73_000);
    assert_eq!(net.d.rd(2, 8), 2 << 30 | 640 << 18 | (83 * 64));
    assert_eq!(net.d.rd(2, 16), 2);
    assert_eq!(net.d.rd(0, CCCR) & 4, 0);
    assert_eq!(net.d.rd(1, 0xd8), 1);
    // The watchdog counts bit times after the last quartz message.
    let left = net.d.rd(2, 12) >> 16;
    assert!((1870..1910).contains(&left), "{left}");
    net.run(73_000 + 83 * (u64::from(left) - 2));
    assert_eq!(net.d.rd(2, 16), 2);
    net.run(73_000 + 83 * u64::from(left));
    assert_eq!(net.d.rd(2, 16), 3);
    assert_eq!(net.d.rd(2, 8) >> 30, 1);
    assert_eq!(net.d.rd(1, CCCR) & 4, 4);
    net.run(73_000 + 83 * u64::from(left + 2000));
    assert_eq!(net.d.rd(2, 8) >> 30, 0);
}
