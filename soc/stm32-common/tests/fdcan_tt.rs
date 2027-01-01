//! RM0433 §§56.4.8 to 56.4.18, time-triggered operation of FDCAN1.
use mimop::can::*;
use mimop_stm32_common::ip::fdcan::*;

const CCCR: u32 = 0x18;
const PSR: u32 = 0x44;
const TXBRP: u32 = 0xcc;
const TXBAR: u32 = 0xd0;
const RMC: u32 = 0x104;
const OCF: u32 = 0x108;
const MLM: u32 = 0x10c;
const TURCF: u32 = 0x110;
const OCN: u32 = 0x114;
const GTP: u32 = 0x118;
const TMK: u32 = 0x11c;
const TTIR: u32 = 0x120;
const OST: u32 = 0x12c;
const TURNA: u32 = 0x130;
const LGT: u32 = 0x134;
const CTC: u32 = 0x138;
const TTS: u32 = 0x300;

const SBC: u32 = 1;
const SMC: u32 = 1 << 1;
const CSM: u32 = 1 << 2;
const SOG: u32 = 1 << 3;
const RTMI: u32 = 1 << 4;
const TTMI: u32 = 1 << 5;
const SWE: u32 = 1 << 6;
const GTW: u32 = 1 << 7;
const GTD: u32 = 1 << 8;
const GTE: u32 = 1 << 9;
const TXU: u32 = 1 << 10;
const TXO: u32 = 1 << 11;
const SE1: u32 = 1 << 12;
const SE2: u32 = 1 << 13;
const ELC: u32 = 1 << 14;
const IWT: u32 = 1 << 15;
const WT: u32 = 1 << 16;
const AW: u32 = 1 << 17;
const CER: u32 = 1 << 18;

/// Message RAM of the tests, in bytes.
const TX: u32 = 0x1000;
const TRIGGERS: u32 = 0x2000;
const FIFO: u32 = 0x400;

/// Trigger types.
const REF: u32 = 0;
const REF_GAP: u32 = 1;
const SINGLE: u32 = 2;
const CONTINUOUS: u32 = 3;
const ARBITRATION: u32 = 4;
const MERGED: u32 = 5;
const WATCH: u32 = 6;
const WATCH_GAP: u32 = 7;
const RX: u32 = 8;
const BASE: u32 = 9;
const END: u32 = 10;

/// Ticks of the common clock in a kernel cycle of a node without drift.
const CYCLE: u64 = 1000;
/// A bit has ten kernel cycles, and an NTU is as long as a bit.
const NTU: u64 = 10 * CYCLE;

struct Board {
    c: Fdcan,
    /// Ticks in a kernel cycle.
    cycle: u64,
    pulses: u8,
}
impl Board {
    fn new(cycle: u64) -> Self {
        let mut c = Fdcan::default();
        c.supply(
            0,
            Supply {
                enabled: true,
                ratio: Some((cycle, 1)),
                kernel_hz: 1_000_000,
                pins: 3,
                ..Supply::default()
            },
        );
        c.connect(0).unwrap();
        Self {
            c,
            cycle,
            pulses: 0,
        }
    }
    fn wr(&mut self, o: u32, v: u32) {
        self.c.access(0, o, Some(v)).unwrap();
    }
    fn rd(&mut self, o: u32) -> u32 {
        self.c.access(0, o, None).unwrap()
    }
    /// Bits `low..=high` of a register.
    fn field(&mut self, o: u32, high: u32, low: u32) -> u32 {
        self.rd(o) >> low & ((1 << (high - low + 1)) - 1)
    }
    fn flags(&mut self) -> u32 {
        let v = self.rd(TTIR);
        self.wr(TTIR, v);
        v
    }
    fn take_pulses(&mut self) -> u8 {
        std::mem::take(&mut self.pulses)
    }
    /// SYS, MS and EL.
    fn state(&mut self) -> (u32, u32, u32) {
        let v = self.rd(OST);
        (v >> 4 & 3, v >> 2 & 3, v & 3)
    }
    fn configure(&mut self, mode: u32, limits: u32, priority: u32) {
        self.open();
        self.wr(0x1c, 1 << 25 | 6 << 8 | 1); // 1 + 7 + 2 quanta
        self.wr(0xa0, 16 << 16 | FIFO);
        self.wr(0xc0, 8 << 16 | TX);
        self.wr(RMC, (0x10 | priority) << 18);
        self.wr(OCF, mode);
        self.wr(MLM, limits);
        self.wr(TURCF, 0x2000 << 16 | 0x4000); // 0x14000 / 0x2000
    }
    /// Time mark, cycle code, type and message number.
    fn triggers(&mut self, list: &[(u32, u32, u32, u32)]) {
        for (i, &(mark, code, kind, number)) in list.iter().enumerate() {
            let at = TRIGGERS + 8 * i as u32;
            self.c.ram(at, Some((mark << 16 | code << 8 | kind, !0)));
            self.c.ram(at + 4, Some((number << 16, !0)));
        }
        self.wr(0x100, (list.len() as u32) << 16 | TRIGGERS);
    }
    fn status(&mut self, trigger: u32) -> u32 {
        self.c.ram(TRIGGERS + 8 * trigger + 4, None) & 7
    }
    fn buffer(&mut self, n: u32, id: u32, data: &[u8; 8]) {
        let at = TX + 16 * n;
        let word = |i: usize| u32::from_le_bytes(data[i..i + 4].try_into().unwrap());
        for (i, v) in [id << 18, 8 << 16, word(0), word(4)]
            .into_iter()
            .enumerate()
        {
            self.c.ram(at + 4 * i as u32, Some((v, !0)));
        }
    }
    fn start(&mut self) {
        self.wr(CCCR, 0);
    }
    /// Stop and open the configuration. CCE can be set only after INIT.
    fn open(&mut self) {
        self.wr(CCCR, 1);
        self.wr(CCCR, 3);
    }
}

struct Net {
    nodes: Vec<Board>,
    bus: CanBus,
    ids: Vec<Node>,
    now: u64,
}
impl Net {
    fn new(nodes: Vec<Board>) -> Self {
        let mut bus = CanBus::default();
        let ids = nodes
            .iter()
            .map(|_| bus.attach(Timing::new(1), true))
            .collect();
        Self {
            nodes,
            bus,
            ids,
            now: 0,
        }
    }
    /// Run until tick `limit` and return the frames that ended.
    fn run(&mut self, limit: u64) -> Vec<Event> {
        let mut events = vec![];
        // The controllers get a turn now, and again as soon as the bus is free.
        let mut last = None;
        loop {
            let boards = self.nodes.iter().filter_map(|n| n.c.due()).map(|t| t.0);
            let free = Some(self.bus.idle_at().max(self.now)).filter(|&at| last < Some(at));
            let Some(at) = boards.chain(self.bus.next_event()).chain(free).min() else {
                break;
            };
            let at = at.max(self.now);
            if at > limit {
                break;
            }
            last = Some(at);
            self.now = at;
            for n in &mut self.nodes {
                n.c.service(at);
                n.pulses |= n.c.take_pulses();
            }
            if at >= self.bus.idle_at() {
                for (n, &id) in self.nodes.iter_mut().zip(&self.ids) {
                    let p = n.c.port(0);
                    let scale = |t: u64| t * n.cycle;
                    let timing = Timing {
                        bit: scale(p.timing.bit),
                        sample: scale(p.timing.sample),
                        sjw: scale(p.timing.sjw),
                        delay: 0,
                    };
                    self.bus
                        .configure(id, timing, p.silent, p.enabled, p.passive);
                    if let Some(f) = p.request {
                        self.bus.inject(id, at, f).unwrap();
                    }
                }
            }
            if self.bus.next_event() == Some(at) {
                let e = self.bus.step_one().unwrap();
                for (n, &id) in self.nodes.iter_mut().zip(&self.ids) {
                    n.c.observe(0, id, &e);
                }
                if e.kind != Kind::Start {
                    events.push(e)
                }
            }
        }
        self.now = limit;
        for n in &mut self.nodes {
            n.c.service(limit)
        }
        events
    }
    /// Run for a number of NTUs.
    fn wait(&mut self, ntus: u64) -> Vec<Event> {
        self.run(self.now + ntus * NTU)
    }
    /// Run until `count` more reference messages have ended, and return them.
    fn cycles(&mut self, count: usize) -> Vec<Event> {
        let mut found = vec![];
        for _ in 0..10_000 {
            found.extend(self.wait(20).into_iter().filter(is_reference));
            if found.len() >= count {
                return found;
            }
        }
        panic!("no reference message");
    }
}
fn is_reference(e: &Event) -> bool {
    e.frame.id & !7 == 0x10 && e.kind == Kind::Delivered
}

const LEVEL_1: u32 = 1;
const LEVEL_2: u32 = 2;
const LEVEL_0: u32 = 3;
const GEN: u32 = 1 << 3;
const MASTER: u32 = 1 << 4;
const fn offset(ntus: u32) -> u32 {
    ntus << 8
}
const fn limits(transmissions: u32, window: u32, last_cycle: u32) -> u32 {
    transmissions << 16 | window << 8 | last_cycle
}

/// A master, and a slave that only acknowledges.
fn pair(mode: u32, last_cycle: u32, list: &[(u32, u32, u32, u32)]) -> Net {
    let mut a = Board::new(CYCLE);
    let mut b = Board::new(CYCLE);
    a.configure(mode | MASTER, limits(0, 0, last_cycle), 0);
    a.triggers(list);
    b.configure(mode, limits(0, 0, 0), 0);
    b.triggers(&list_of(700));
    a.start();
    b.start();
    Net::new(vec![a, b])
}
fn list_of(watch: u32) -> [(u32, u32, u32, u32); 1] {
    [(watch, 0, WATCH, 0)]
}

#[test]
fn registers_and_their_protection() {
    let mut b = Board::new(CYCLE);
    for (o, v) in [(OCF, 1 << 16), (TURCF, 0x1000_0000), (TURNA, 0x10000)] {
        assert_eq!(b.rd(o), v, "{o:#x}");
    }
    assert_eq!((b.rd(OST), b.rd(CTC)), (0x80, 0x3f_0000));
    // The second controller has no such registers.
    b.c.access(1, OCF, None).unwrap();
    assert_eq!(b.c.access(1, 0x50, None).unwrap() >> 29, 1);
    assert_eq!(b.rd(0x50), 0);

    let protected = [
        (0x100, 0x7f_fffc),
        (RMC, 0xdfff_ffff),
        (OCF, 0x07ff_fffb),
        (MLM, 0x0fff_0fff),
    ];
    let reset = protected.map(|(o, _)| b.rd(o));
    for (o, _) in protected {
        b.wr(o, !0);
    }
    assert_eq!(protected.map(|(o, _)| b.rd(o)), reset);
    b.wr(CCCR, 3);
    for (o, mask) in protected {
        b.wr(o, !0);
        assert_eq!(b.rd(o), mask, "{o:#x}");
    }
    for (o, mask) in [
        (TMK, 0x7f_ffff),
        (0x124, 0x7_ffff),
        (0x128, 0x7_ffff),
        (TTS, 0x33),
    ] {
        b.wr(o, !0);
        assert_eq!(b.rd(o), mask, "{o:#x}");
    }
    // §56.4.9. ELT locks the ratio, which then sets the speed of the local time.
    b.wr(OCF, 0);
    b.wr(TURCF, 0xa000_4000);
    b.wr(TURCF, 0x9000_0000);
    assert_eq!((b.rd(TURCF), b.rd(TURNA)), (0xa000_4000, 0x14000));
    b.c.service(25 * NTU);
    assert_eq!(b.rd(LGT) & 0xffff, 25);
    b.wr(TURCF, 0);
    assert_eq!(b.rd(TURCF), 0x2000_4000);
    b.c.service(50 * NTU);
    assert_eq!(b.rd(LGT) & 0xffff, 25);
    b.wr(0x144, 0);
    assert_eq!(b.rd(0x50) >> 29, 1);
}

#[test]
fn level_1_basic_cycle() {
    let mut net = pair(LEVEL_1, 1, &[(500, 0, REF, 0), (700, 0, WATCH, 0)]);
    let refs = net.cycles(1);
    assert_eq!(refs[0].frame.data, [0]);
    for n in &mut net.nodes {
        assert_eq!(n.state().0, 1);
    }
    assert_eq!(net.nodes[0].flags(), SBC | SMC | CSM);
    let refs = [refs, net.cycles(2)].concat();
    let [a, b] = &mut net.nodes[..] else { panic!() };
    assert_eq!((a.state(), b.state()), ((3, 3, 0), (3, 1, 0)));
    assert_eq!((a.rd(0xcc), a.flags() & (SBC | SMC | CSM)), (0, 7));
    // The cycle count runs up to CCM.
    assert_eq!(
        refs.iter().map(|e| e.frame.data[0]).collect::<Vec<_>>(),
        [0, 1, 0]
    );
    // §56.4.9: Tx_Ref_Trigger time mark + 1 NTU + 1 CAN bit time.
    for w in refs.windows(2) {
        assert_eq!(w[1].start - w[0].start, 502 * NTU);
    }
    // The cycle time starts at the sample point of the start of frame bit.
    let now = net.now;
    let origin = refs[2].start + 8 * CYCLE;
    for n in &mut net.nodes {
        assert_eq!(u64::from(n.rd(CTC) & 0xffff), (now - origin) / NTU);
        assert_eq!(n.rd(0x140), 502);
        assert_eq!(n.rd(OST) >> 6 & 3, 2, "QCS is fixed to 1 and QGTP to 0");
    }
}

#[test]
fn exclusive_windows_and_status_counts() {
    let list = [
        (100, 2, SINGLE, 1),     // even cycles
        (100, 3, CONTINUOUS, 2), // odd cycles
        (300, 0, BASE, 0),
        (500, 0, REF, 0),
        (700, 0, WATCH, 0),
    ];
    let mut net = pair(LEVEL_1, 1, &list);
    let [a, b] = &mut net.nodes[..] else { panic!() };
    a.buffer(1, 0x101, b"single!!");
    a.buffer(2, 0x102, b"repeated");
    b.open();
    // The slave checks for 0x101 in even cycles and for 0x102 in odd ones.
    b.c.ram(0x0, Some((1 << 27 | 0x101 << 16 | 0x101, !0)));
    b.c.ram(0x4, Some((1 << 27 | 0x102 << 16 | 0x102, !0)));
    b.wr(0x84, 2 << 16);
    b.triggers(&[(400, 2, RX, 0), (400, 3, RX, 1), (700, 0, WATCH, 0)]);
    b.start();
    a.open();
    a.wr(MLM, limits(2, 3, 1));
    a.start();
    a.wr(TXBAR, 6);

    // While the node synchronizes, its Tx triggers start nothing.
    let refs = net.cycles(2);
    assert_eq!(refs[0].frame.data[0], 0);
    let origin = refs[1].start + 8 * CYCLE;
    let mut sent = net.wait(1900);
    sent.retain(|e| !is_reference(e));
    let ids: Vec<_> = sent.iter().map(|e| e.frame.id).collect();
    assert_eq!(ids, [0x102, 0x101, 0x102]);
    assert_eq!(sent[0].start, origin + 100 * NTU);
    let [a, b] = &mut net.nodes[..] else { panic!() };
    // §56.4.15. Only the single transmission ends its request. Its second window then counts
    // as one that software has disabled.
    assert_eq!((a.rd(TXBRP), a.rd(0xd8)), (1 << 2, 6));
    assert_eq!([a.status(0), a.status(1)], [0, 0]);
    // The Rx trigger of the slave has missed message 0x101 once.
    assert_eq!([b.status(0), b.status(1)], [1, 0]);
    assert_eq!(a.state(), (3, 3, 0));
    assert_eq!((a.flags() | b.flags()) & (TXU | TXO | SE1 | SE2 | ELC), 0);
}

#[test]
fn disturbed_windows_raise_scheduling_errors() {
    let list = [
        (100, 0, CONTINUOUS, 1),
        (200, 0, SINGLE, 2),
        (500, 0, REF, 0),
        (900, 0, WATCH, 0),
    ];
    let mut net = pair(LEVEL_1, 0, &list);
    let a = &mut net.nodes[0];
    a.open();
    a.wr(MLM, limits(2, 0, 0));
    a.buffer(1, 0x101, &[0; 8]);
    a.start();
    a.wr(TXBAR, 2);
    net.nodes[1].open();
    net.nodes[1].triggers(&list_of(900));
    net.nodes[1].start();
    net.cycles(2);
    net.nodes[0].flags();
    let (mut first, mut second, mut last) = (None, None, 0);
    for n in 1..=8 {
        if n < 8 {
            net.bus.fault_next(Fault::Form)
        }
        // The disturbed message is not repeated before the next window.
        let events = net.wait(502);
        if let Some(e) = events.iter().rfind(|e| is_reference(e)) {
            last = e.start
        }
        let errors = events.iter().filter(|e| e.kind != Kind::Delivered).count();
        assert!(errors <= 1, "{errors}");
        let a = &mut net.nodes[0];
        let flags = a.flags();
        if flags & SE1 != 0 {
            first.get_or_insert((n, a.status(0), a.state().2, flags & ELC != 0));
        }
        if flags & SE2 != 0 {
            second.get_or_insert((n, a.status(0), a.state().2, flags & ELC != 0));
        }
    }
    // §56.4.14: a difference of more than two between the counts, then a count of seven.
    assert_eq!(first, Some((3, 3, 1, true)));
    assert_eq!(second, Some((7, 7, 2, true)));
    // At S2 the master sends only reference messages, with the largest offset.
    let a = &mut net.nodes[0];
    assert_eq!(a.field(OST, 15, 8), 127);
    let refs = net.cycles(3);
    assert_eq!(refs[0].start - last, (502 + 127) * NTU);
    // The level ends with a matrix cycle in which no count is seven.
    assert_eq!(refs[2].start - refs[1].start, 502 * NTU);
    // The disabled windows lower the count until the error level recovers.
    net.wait(629 * 7);
    let a = &mut net.nodes[0];
    assert_eq!((a.status(0), a.state()), (0, (3, 3, 0)));
}

#[test]
fn transmission_counts() {
    for (expected, flag, level) in [(1, TXO, 2), (3, TXU, 1), (2, 0, 0)] {
        let list = [
            (100, 0, SINGLE, 1),
            (200, 0, ARBITRATION, 2),
            (500, 0, REF, 0),
            (700, 0, WATCH, 0),
        ];
        let mut net = pair(LEVEL_1, 0, &list);
        let a = &mut net.nodes[0];
        a.open();
        a.wr(MLM, limits(expected, 0, 0));
        a.start();
        net.cycles(4);
        let a = &mut net.nodes[0];
        assert_eq!(a.flags() & (TXO | TXU), flag);
        assert_eq!(a.state().2, level);
    }
}

#[test]
fn arbitrating_and_merged_windows() {
    let mut a = Board::new(CYCLE);
    let mut b = Board::new(CYCLE);
    a.configure(LEVEL_1 | MASTER, limits(4, 2, 0), 0);
    a.triggers(&[
        (100, 0, ARBITRATION, 1),
        (250, 0, MERGED, 1),
        (300, 0, MERGED, 2),
        (400, 0, ARBITRATION, 3),
        (900, 0, REF, 0),
        (1100, 0, WATCH, 0),
    ]);
    b.configure(LEVEL_1, limits(2, 2, 0), 0);
    b.triggers(&[
        (100, 0, ARBITRATION, 1),
        (250, 0, ARBITRATION, 1),
        (1100, 0, WATCH, 0),
    ]);
    for (n, board) in [&mut a, &mut b].into_iter().enumerate() {
        for i in 1..=3 {
            board.buffer(i, 0x105 - 2 * i - n as u32, &[i as u8; 8]);
        }
        board.start();
    }
    let mut net = Net::new(vec![a, b]);
    net.cycles(2);
    net.nodes[0].wr(TXBAR, 2);
    net.nodes[1].wr(TXBAR, 2);
    // The slave wins with 0x102. The master repeats 0x103 in the next matching window only.
    let ids = |events: Vec<Event>| -> Vec<u32> {
        events
            .iter()
            .filter(|e| !is_reference(e))
            .map(|e| e.frame.id)
            .collect()
    };
    assert_eq!(ids(net.wait(200)), [0x102]);
    assert_eq!(net.nodes[0].rd(TXBRP), 2);
    // §56.4.15. Messages of a merged window follow in the order of the list. The time mark of
    // the second one passes during the first one.
    net.nodes[0].wr(TXBAR, 4);
    let events = net.wait(400);
    assert_eq!(ids(events.clone()), [0x103, 0x101]);
    let gap = events[1].start - events[0].end;
    assert_eq!(gap, 3 * NTU);
    assert_eq!(net.nodes[0].rd(TXBRP), 0);
    // A message can also start before its time mark.
    net.nodes[0].wr(TXBAR, 4);
    let origin = net.cycles(1)[0].start + 8 * CYCLE;
    let events = net.wait(700);
    assert_eq!(events[0].start, origin + 250 * NTU);
    assert_eq!(ids(events), [0x101]);
    assert_eq!([0, 1, 2, 3].map(|i| net.nodes[0].status(i)), [0; 4]);
}

#[test]
fn backup_master_takes_over_and_loses_the_role() {
    let mut nodes = vec![];
    for priority in [0, 2, 0] {
        let mut b = Board::new(CYCLE);
        let master = nodes.len() < 2;
        let mode = if master { MASTER } else { 0 };
        b.configure(LEVEL_1 | mode | offset(10 * priority), 0, priority);
        b.triggers(if master {
            &[(500, 0, REF, 0), (700, 0, WATCH, 0)]
        } else {
            &[(700, 0, WATCH, 0)]
        });
        b.start();
        nodes.push(b);
    }
    let mut net = Net::new(nodes);
    net.cycles(3);
    assert_eq!([0, 1, 2].map(|i| net.nodes[i].state().1), [3, 2, 1]);
    assert_eq!([0, 1].map(|i| net.nodes[i].field(OST, 15, 8)), [0, 20]);
    assert_eq!(net.nodes[2].field(OST, 26, 24), 0);

    // The master leaves, and the backup follows after its initial offset.
    net.nodes[0].wr(CCCR, 1);
    let first = net.cycles(1);
    assert_eq!(first[0].frame.id, 0x12);
    assert_eq!(net.nodes[1].state().1, 3);
    assert_eq!(net.nodes[2].field(OST, 26, 24), 2);
    let refs = net.cycles(2);
    assert_eq!(refs[1].start - refs[0].start, 502 * NTU);

    // It returns with an offset that becomes smaller until it is the first to send.
    net.nodes[0].start();
    net.wait(502 * 4);
    assert_eq!([0, 1].map(|i| net.nodes[i].state().1), [3, 2]);
    assert_eq!(net.nodes[0].state().0, 3);
    assert_eq!(net.nodes[2].state().2, 0);
    assert!(net.nodes[2].flags() & WT == 0);
}

#[test]
fn a_missing_master_stops_the_schedule() {
    let mut net = pair(LEVEL_1, 0, &[(500, 0, REF, 0), (700, 0, WATCH, 0)]);
    net.cycles(3);
    net.nodes[0].wr(CCCR, 1);
    net.nodes[1].flags();
    net.wait(720);
    let b = &mut net.nodes[1];
    // §56.4.14, Watch_Trigger_Reached.
    assert_eq!(b.state(), (0, 0, 3));
    assert_eq!(b.flags() & (WT | ELC | CSM), WT | ELC | CSM);
    assert_eq!(b.rd(CCCR), 1 << 5);
    // Only the configuration ends the error.
    b.wr(CCCR, 1 | 1 << 5);
    assert_eq!(b.state().2, 3);
    b.wr(CCCR, 3);
    assert_eq!(b.state(), (0, 0, 0));
    b.wr(CCCR, 0);
    net.nodes[0].start();
    net.cycles(2);
    assert_eq!(net.nodes[1].state(), (3, 1, 0));
}

#[test]
fn initialization_watch() {
    // A master without another node repeats its reference message until the cycle time ends.
    let mut a = Board::new(CYCLE);
    a.configure(LEVEL_1 | MASTER, 0, 0);
    a.wr(OCF, LEVEL_1 | MASTER);
    a.triggers(&[(500, 0, REF, 0), (700, 0, WATCH, 0)]);
    a.start();
    let mut b = Board::new(CYCLE);
    b.configure(LEVEL_1, 0, 0);
    b.triggers(&list_of(700));
    let mut net = Net::new(vec![a, b]);
    let events = net.run(65_000 * NTU);
    assert!(events.len() > 500 && events.iter().all(|e| e.kind == Kind::Error(Fault::Ack)));
    assert_eq!(net.nodes[0].flags() & (IWT | WT), 0);
    let events = net.run(66_000 * NTU);
    assert!(events.last().unwrap().start < 65_536 * NTU);
    let a = &mut net.nodes[0];
    assert_eq!(a.rd(TTIR) & (IWT | WT), IWT);
    assert_eq!(a.state(), (0, 0, 0));
    // §56.4.10. Resetting IWT starts the initialization again.
    net.nodes[1].start();
    assert!(net.wait(2000).is_empty());
    net.nodes[0].wr(TTIR, IWT);
    net.cycles(2);
    assert_eq!(net.nodes[0].state(), (3, 3, 0));

    // A slave is frozen as well, and the first reference message starts it.
    let mut net = pair(LEVEL_1, 0, &[(500, 0, REF, 0), (700, 0, WATCH, 0)]);
    net.nodes[0].wr(CCCR, 1);
    net.run(66_000 * NTU);
    assert_eq!(net.nodes[1].flags() & (IWT | WT), IWT);
    net.nodes[0].start();
    net.cycles(2);
    assert_eq!(net.nodes[1].state(), (3, 1, 0));
}

#[test]
fn another_message_before_the_schedule_is_a_fatal_error() {
    let mut a = Board::new(CYCLE);
    a.configure(0, 0, 0);
    a.buffer(1, 0x200, &[0; 8]);
    a.start();
    let mut b = Board::new(CYCLE);
    b.configure(LEVEL_1, 0, 0);
    b.triggers(&list_of(700));
    b.start();
    a.wr(TXBAR, 2);
    let mut net = Net::new(vec![a, b]);
    net.wait(690);
    assert_eq!(net.nodes[1].state().2, 0);
    net.wait(20);
    assert_eq!(net.nodes[1].state(), (0, 0, 3));
    assert_ne!(net.nodes[1].flags() & WT, 0);
}

#[test]
fn application_watchdog() {
    let mut net = pair(LEVEL_1, 0, &[(500, 0, REF, 0), (700, 0, WATCH, 0)]);
    let b = &mut net.nodes[1];
    b.open();
    b.wr(OCF, LEVEL_1 | 2 << 16);
    b.start();
    for _ in 0..5 {
        net.wait(500);
        assert_eq!(net.nodes[1].rd(OST) >> 29 & 1, 0);
    }
    net.wait(511);
    assert_eq!(net.nodes[1].flags() & AW, 0);
    net.wait(2);
    let b = &mut net.nodes[1];
    assert_eq!(b.flags() & (AW | ELC), AW | ELC);
    assert_eq!(
        (b.rd(OST) >> 29 & 1, b.state().2, b.rd(CCCR)),
        (1, 3, 1 << 5)
    );
}

#[test]
fn bus_off_is_a_severe_error() {
    let mut net = pair(LEVEL_1, 0, &[(500, 0, REF, 0), (9000, 0, WATCH, 0)]);
    net.cycles(2);
    for _ in 0..1000 {
        net.bus.fault_next(Fault::Recessive);
        net.wait(5);
    }
    let a = &mut net.nodes[0];
    assert_eq!(a.rd(PSR) >> 7 & 1, 1);
    assert_eq!((a.rd(CCCR) & 1, a.state()), (1, (0, 0, 3)));
}

/// §56.4.10, detection of configuration errors.
#[test]
fn configuration_errors() {
    let end = [(500, 0, REF, 0), (700, 0, WATCH, 0)];
    let good: [&[(u32, u32, u32, u32)]; 5] = [
        &[(100, 0, BASE, 0), (100, 0, BASE, 0)],
        &[
            (100, 0, MERGED, 1),
            (101, 0, BASE, 0),
            (110, 0, ARBITRATION, 1),
        ],
        &[(200, 2, BASE, 0), (100, 3, BASE, 0)],
        &[(100, 0, SINGLE, 1), (104, 0, BASE, 0)],
        &[],
    ];
    let bad: [&[(u32, u32, u32, u32)]; 7] = [
        // Out of order, and before the end of the reference message.
        &[(200, 0, BASE, 0), (100, 0, BASE, 0)],
        &[(10, 0, BASE, 0)],
        // A merged window without its last trigger.
        &[(100, 0, MERGED, 1), (110, 0, SINGLE, 1)],
        &[(100, 0, MERGED, 1)],
        &[(100, 0, MERGED, 1), (110, 0, BASE, 0)],
        // A time mark inside a Tx enable window of four NTUs.
        &[(100, 0, SINGLE, 1), (103, 0, BASE, 0)],
        &[(100, 0, END, 0)],
    ];
    let level = |list: &[(u32, u32, u32, u32)], master: u32| {
        let mut net = pair(LEVEL_1, 1, &end);
        let a = &mut net.nodes[0];
        a.open();
        a.wr(OCF, LEVEL_1 | master);
        a.wr(MLM, limits(9, 3, 1));
        a.triggers(list);
        a.start();
        net.wait(1500);
        let a = &mut net.nodes[0];
        let (flags, state) = (a.flags(), a.state());
        assert_eq!(flags & CER != 0, state.2 == 3, "{list:?}");
        state.2
    };
    for head in good {
        assert!(level(&[head, &end].concat(), MASTER) < 2, "{head:?}");
    }
    for head in bad {
        assert_eq!(level(&[head, &end].concat(), MASTER), 3, "{head:?}");
    }
    // A time slave with a Tx_Ref_Trigger, a Tx trigger after it, and a list without a watch.
    assert_eq!(level(&end, 0), 3);
    let late = [end[0], (600, 0, SINGLE, 1), end[1]];
    assert_eq!(level(&late, MASTER), 3);
    assert_eq!(level(&end[..1], MASTER), 3);
}

#[test]
fn time_marks_and_pulses() {
    let list = [
        (300, 0, BASE | 3 << 4, 0), // TMIN and TMEX
        (500, 0, REF, 0),
        (700, 0, WATCH, 0),
    ];
    let mut net = pair(LEVEL_1, 1, &list);
    let a = &mut net.nodes[0];
    a.open();
    a.wr(MLM, limits(0, 0, 1) | 2 << 6); // pulse at the start of a matrix cycle
    a.start();
    a.wr(OCN, 1 << 8 | 1 << 6 | 1 << 5); // TTIE, TMC = cycle time, RTIE
    a.wr(TMK, 3 << 16 | 400); // odd cycles
    net.cycles(1);
    let a = &mut net.nodes[0];
    // The cycle count starts at 63, so the register mark has already matched once.
    assert_eq!(a.take_pulses(), PULSE_CYCLE | PULSE_MARK);
    a.flags();
    // Synchronizing, cycle 0.
    net.wait(450);
    let a = &mut net.nodes[0];
    assert_eq!((a.flags() & (RTMI | TTMI), a.take_pulses()), (0, 0));
    net.cycles(1);
    net.nodes[0].flags();
    net.wait(450);
    let a = &mut net.nodes[0];
    assert_eq!(a.flags() & (RTMI | TTMI), RTMI | TTMI);
    assert_eq!(a.take_pulses(), PULSE_MARK | PULSE_TRIGGER);

    // The local time meets the mark once in 65536 NTUs.
    let time = a.rd(LGT) & 0xffff;
    a.wr(OCN, 0);
    a.wr(TMK, time + 10);
    a.wr(OCN, 2 << 6);
    net.wait(9);
    assert_eq!(net.nodes[0].flags() & RTMI, 0);
    net.wait(2);
    assert_ne!(net.nodes[0].flags() & RTMI, 0);
    net.wait(5000);
    assert_eq!(net.nodes[0].flags() & RTMI, 0);
}

#[test]
fn stop_watch() {
    let mut net = pair(LEVEL_1, 0, &[(500, 0, REF, 0), (700, 0, WATCH, 0)]);
    net.cycles(2);
    let now = net.now;
    let a = &mut net.nodes[0];
    a.wr(TTS, 2);
    a.wr(OCN, 1 << 3); // cycle time, rising edge
    let time = a.rd(CTC) & 0xffff;
    a.c.trigger(now, 0, 1);
    assert_eq!(a.flags() & SWE, 0, "another input");
    a.c.trigger(now, 0, 4);
    assert_eq!((a.rd(TTIR) & SWE, a.rd(0x13c)), (SWE, time << 16));
    // The next capture waits until the flag is clear.
    net.wait(50);
    let now = net.now;
    let a = &mut net.nodes[0];
    a.c.trigger(now, 0, 0);
    a.c.trigger(now, 0, 4);
    assert_eq!(a.rd(0x13c), time << 16);
    a.flags();
    a.wr(OCN, 2 << 3 | 1 << 2); // local time, falling edge
    a.c.trigger(now, 0, 0);
    let local = a.rd(LGT) & 0xffff;
    assert_eq!((a.flags() & SWE, a.rd(0x13c) >> 16), (SWE, local));
}

#[test]
fn gap_control() {
    let list = [
        (500, 0, REF, 0),
        (700, 0, WATCH, 0),
        (2000, 0, REF_GAP, 0),
        (2500, 0, WATCH_GAP, 0),
    ];
    let mut a = Board::new(CYCLE);
    a.configure(LEVEL_2 | GEN | MASTER, 0, 0);
    a.triggers(&list);
    a.start();
    let mut b = Board::new(CYCLE);
    b.configure(LEVEL_2 | GEN, 0, 0);
    b.triggers(&[(700, 0, WATCH, 0), (2500, 0, WATCH_GAP, 0)]);
    b.start();
    let mut net = Net::new(vec![a, b]);
    // Before the first reference message, the gap triggers count.
    let first = net.cycles(2);
    assert_eq!(first[0].start, 2001 * NTU + 2 * CYCLE);
    assert_eq!(first[1].start - first[0].start, 502 * NTU);
    assert_eq!(net.nodes[0].state(), (3, 3, 0));

    // §56.4.11. NIG announces a gap with the next reference message.
    net.nodes[0].wr(OCN, 1 << 12);
    net.nodes[0].flags();
    let refs = net.cycles(1);
    assert_eq!(refs[0].frame.data[0], 0x80);
    for n in &mut net.nodes {
        assert_eq!((n.field(OST, 28, 27), n.state().0), (2, 2));
        assert_ne!(n.flags() & SOG, 0);
    }
    assert_eq!(net.nodes[0].rd(OCN), 0);
    net.wait(600);
    assert_eq!([0, 1].map(|i| net.nodes[i].field(OST, 27, 27)), [1, 0]);
    // Software finishes the gap at once.
    let now = net.now;
    net.nodes[0].wr(OCN, 1 << 10);
    assert_eq!(net.nodes[0].field(OST, 23, 23), 1);
    let refs = net.cycles(1);
    assert_eq!(refs[0].start, now + 2 * CYCLE);
    assert_eq!((refs[0].frame.data[0], net.nodes[1].state().0), (0, 3));

    // Without a request, the gap trigger finishes it.
    net.nodes[0].wr(OCN, 1 << 12);
    let refs = net.cycles(2);
    assert_eq!(refs[1].start - refs[0].start, 2002 * NTU);

    // A request during the basic cycle leaves no gap.
    net.nodes[0].wr(OCN, 1 << 12);
    let mut refs = net.cycles(1);
    net.nodes[0].wr(OCN, 1 << 10);
    refs.extend(net.cycles(1));
    assert_eq!(refs[1].start - refs[0].start, 502 * NTU);

    // A register time mark finishes it.
    net.nodes[0].wr(OCN, 1 << 12);
    let mut refs = net.cycles(1);
    net.nodes[0].wr(TMK, 1000);
    net.nodes[0].wr(OCN, 1 << 11 | 1 << 6);
    refs.extend(net.cycles(1));
    let length = refs[1].start - refs[0].start;
    assert!(length.abs_diff(1001 * NTU) <= NTU, "{length}");
    assert_eq!(net.nodes[0].rd(OCN), 1 << 6);

    // With GCS, the event trigger starts a gap by its level and ends it with an edge.
    let now = net.now;
    net.nodes[0].wr(OCN, 1 << 9);
    net.nodes[0].c.trigger(now, 1, 0);
    let refs = net.cycles(1);
    assert_eq!(refs[0].frame.data[0], 0x80);
    net.wait(900);
    let now = net.now;
    net.nodes[0].c.trigger(now, 0, 0);
    let refs = net.cycles(1);
    assert_eq!(refs[0].start, now + 2 * CYCLE);
    assert_eq!(net.nodes[0].state(), (3, 3, 0));
}

/// A level 2 master and a slave whose clock is slower by 500 ppm.
fn drifting(mode: u32) -> Net {
    let mut a = Board::new(CYCLE * 2);
    let mut b = Board::new(CYCLE * 2 + 1);
    a.configure(mode | MASTER, 0, 0);
    a.triggers(&[(2000, 0, REF, 0), (3000, 0, WATCH, 0)]);
    b.configure(mode, 0, 0);
    b.triggers(&list_of(3000));
    a.start();
    b.start();
    Net::new(vec![a, b])
}
const ECC: u32 = 1 << 25;
const EGTF: u32 = 1 << 24;
const EECS: u32 = 1 << 15;
const SDL: u32 = 2 << 5;

fn globals(net: &mut Net) -> [u32; 2] {
    [0, 1].map(|i| net.nodes[i].rd(LGT) >> 16)
}

#[test]
fn global_time_and_drift_compensation() {
    let mut net = drifting(LEVEL_2 | ECC | SDL);
    net.cycles(2);
    let refs = net.cycles(2);
    // Bytes 2 to 4 hold the fraction and the reference mark of the master.
    let mark = |e: &Event| {
        u32::from(u16::from_le_bytes([e.frame.data[2], e.frame.data[3]])) * 8
            + u32::from(e.frame.data[1] >> 5)
    };
    assert_eq!(refs[0].frame.dlc, 4);
    assert!((mark(&refs[1]) - mark(&refs[0])).abs_diff(2002 * 8) <= 1);
    net.cycles(4);
    // The slower clock needs fewer periods for one NTU.
    let nav = net.nodes[1].rd(TURNA);
    assert!(nav.abs_diff(0x14000 - 0x14000 / 2000) <= 8, "{nav:#x}");
    assert_eq!(net.nodes[0].rd(TURNA), 0x14000);
    for n in &mut net.nodes {
        assert_eq!(n.field(OST, 7, 6), 3);
    }
    let [a, b] = globals(&mut net);
    assert!(a.abs_diff(b) <= 1);
    // §56.5: NAV returns to NC when the node loses the synchronization.
    net.nodes[0].wr(CCCR, 1);
    net.wait(8000);
    assert_eq!(net.nodes[1].rd(TURNA), 0x14000);

    // With the smallest limit, the same drift exceeds it.
    let mut net = drifting(LEVEL_2 | ECC);
    let b = &mut net.nodes[1];
    b.open();
    b.wr(TURCF, 0x2000 << 16 | 0x4100);
    b.start();
    net.cycles(4);
    let b = &mut net.nodes[1];
    assert_eq!((b.rd(TURNA), b.field(OST, 7, 6)), (0x14100, 0));
    assert_ne!(b.flags() & GTE, 0);
}

#[test]
fn the_master_sets_the_global_time() {
    let mut net = drifting(LEVEL_2 | ECC | EGTF | EECS | SDL);
    net.cycles(4);
    for n in &mut net.nodes {
        n.flags();
    }
    // §56.4.13. The preset takes effect with the next reference message.
    let [before, _] = globals(&mut net);
    let a = &mut net.nodes[0];
    a.wr(GTP, 0xf000);
    a.wr(OCN, 1);
    assert_eq!((a.rd(OCN), a.field(OST, 22, 22)), (0, 1));
    a.wr(GTP, 1);
    assert_eq!(a.rd(GTP), 0xf000);
    let now = net.now;
    let refs = net.cycles(1);
    assert_eq!(refs[0].frame.data[1] & 1, 1);
    let elapsed = ((net.now - now) / (2 * NTU)) as u32;
    let [a, b] = globals(&mut net);
    assert!((a.wrapping_sub(before + 0xf000 + elapsed) as u16 as i16).abs() <= 1);
    assert!(a.abs_diff(b) <= 1, "{a:#x} {b:#x}");
    for n in &mut net.nodes {
        assert_ne!(n.flags() & GTD, 0);
        assert_eq!(n.field(OST, 22, 22), 0);
    }
    assert_eq!(net.nodes[0].rd(GTP), 0);
    let refs = net.cycles(1);
    assert_eq!(refs[0].frame.data[1] & 1, 0);

    // The global time wraps once in 65536 NTUs in both nodes.
    for n in &mut net.nodes {
        n.flags();
    }
    let left = 0x10000 - u64::from(globals(&mut net)[0]);
    net.wait(2 * (left - 3));
    assert_eq!([0, 1].map(|i| net.nodes[i].flags() & GTW), [0, 0]);
    net.wait(2 * 6);
    assert_eq!([0, 1].map(|i| net.nodes[i].flags() & GTW), [GTW, GTW]);

    // ECS changes the speed of the master, and the slave follows.
    let a = &mut net.nodes[0];
    a.wr(TURCF, 0x4020);
    a.wr(OCN, 2);
    assert_eq!((a.field(OST, 30, 30), a.rd(TURNA)), (1, 0x14000));
    net.cycles(1);
    let a = &mut net.nodes[0];
    assert_eq!((a.field(OST, 30, 30), a.rd(TURNA)), (0, 0x14020));
    net.cycles(8);
    let nav = net.nodes[1].rd(TURNA);
    let expected = 0x14020 - 0x14020 / 2000;
    assert!(nav.abs_diff(expected) <= 8, "{nav:#x} {expected:#x}");
    let [a, b] = globals(&mut net);
    assert!(a.abs_diff(b) <= 1);
}

#[test]
fn external_time_schedule() {
    let mut net = drifting(LEVEL_2 | EECS);
    net.cycles(2);
    let a = &mut net.nodes[0];
    a.wr(GTP, 1000 << 16);
    a.wr(OCN, 1 << 13);
    assert_eq!(a.rd(OST) >> 31, 1);
    a.wr(GTP, 5 << 16);
    assert_eq!(a.rd(GTP) >> 16, 1000);
    // The event comes six NTUs late, so the next cycle starts later by as much.
    let refs = net.cycles(1);
    let origin = refs[0].start + 16 * CYCLE;
    net.run(origin + 1006 * 2 * NTU + 100);
    let now = net.now;
    net.nodes[0].c.trigger(now, 1, 0);
    net.nodes[0].c.trigger(now, 0, 0);
    assert_eq!(net.nodes[0].field(OST, 15, 8), 6);
    let next = net.cycles(1);
    assert_eq!(next[0].start - refs[0].start, (2002 + 6) * 2 * NTU);
    assert_eq!(net.nodes[0].field(OST, 15, 8), 0);
    // A difference of more than nine NTUs ends the lock.
    let origin = next[0].start + 16 * CYCLE;
    net.nodes[0].flags();
    net.run(origin + 1011 * 2 * NTU);
    let now = net.now;
    net.nodes[0].c.trigger(now, 1, 0);
    let a = &mut net.nodes[0];
    assert_eq!((a.rd(OST) >> 31, a.flags() & CSM), (0, CSM));
}

#[test]
fn reference_message_payload() {
    let list = [(500, 0, REF, 0), (700, 0, WATCH, 0)];
    let mut net = pair(LEVEL_1, 0, &list);
    let a = &mut net.nodes[0];
    a.open();
    a.wr(RMC, 1 << 31 | 0x10 << 18);
    a.buffer(0, 0x7ff, b"?payload");
    a.start();
    let refs = net.cycles(1);
    assert_eq!(refs[0].frame.data, [0]);
    // Table 500: the request of buffer 0 adds its data.
    net.nodes[0].wr(TXBAR, 1);
    let refs = net.cycles(1);
    assert_eq!(refs[0].frame.id, 0x10);
    assert_eq!(refs[0].frame.data, b"\0payload");
    assert_eq!(net.nodes[0].rd(TXBRP), 0);
    assert_eq!(net.cycles(1)[0].frame.dlc, 1);
}

#[test]
fn level_0() {
    let mut a = Board::new(CYCLE);
    let mut b = Board::new(CYCLE);
    a.configure(LEVEL_0 | MASTER | offset(1), 0, 0);
    b.configure(LEVEL_0 | offset(2), 0, 0);
    a.buffer(1, 0x300, &[0; 8]);
    a.start();
    b.start();
    let mut net = Net::new(vec![a, b]);
    // Other messages are event-driven, and buffer 0 sends the reference message.
    net.nodes[0].wr(TXBAR, 3);
    let events = net.wait(400);
    let ids: Vec<_> = events.iter().map(|e| e.frame.id).collect();
    assert_eq!(ids, [0x10, 0x300]);
    assert_eq!(events[0].frame.data[0], 0);
    assert_eq!([0, 1].map(|i| net.nodes[i].state()), [(1, 3, 0), (1, 1, 0)]);
    // §56.4.17: the reminder comes at cycle time IRTO * 0x200.
    assert_eq!([0, 1].map(|i| net.nodes[i].flags() & TTMI), [0, 0]);
    net.wait(200);
    assert_eq!([0, 1].map(|i| net.nodes[i].flags() & TTMI), [TTMI, 0]);
    net.nodes[0].wr(TXBAR, 1);
    net.wait(200);
    assert_eq!([0, 1].map(|i| net.nodes[i].state()), [(3, 3, 0), (3, 1, 0)]);

    // Without reference messages, the error ends with the next one and stops nothing.
    for n in &mut net.nodes {
        n.flags();
    }
    net.wait(0xff00);
    for n in &mut net.nodes {
        assert_eq!(n.state(), (0, 0, 3));
        assert_eq!(n.flags() & (WT | GTE | GTD | ELC), WT | GTE | GTD | ELC);
        assert_eq!(n.rd(CCCR), 0);
    }
    net.nodes[0].wr(TXBAR, 1);
    net.wait(100);
    assert_eq!([0, 1].map(|i| net.nodes[i].state()), [(1, 3, 0), (1, 1, 0)]);
}

#[test]
fn saved_state_continues_the_schedule() {
    let mut net = drifting(LEVEL_2 | ECC | EGTF | SDL);
    net.cycles(3);
    net.wait(37);
    let mut copy = Net::new(vec![]);
    copy.bus = net.bus.clone();
    copy.ids = net.ids.clone();
    copy.now = net.now;
    for n in &net.nodes {
        let bytes = serde_json::to_vec(&n.c).unwrap();
        let c: Fdcan = serde_json::from_slice(&bytes).unwrap();
        assert!(c.valid());
        copy.nodes.push(Board {
            c,
            cycle: n.cycle,
            pulses: n.pulses,
        });
    }
    assert_eq!(net.cycles(5), copy.cycles(5));
    for (a, b) in net.nodes.iter_mut().zip(&mut copy.nodes) {
        assert_eq!(a.rd(TURNA), b.rd(TURNA));
        assert_eq!(a.rd(LGT), b.rd(LGT));
    }
}
