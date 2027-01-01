//! RM0390 §30.5, §30.7.1, §30.7.7 and Figure 396.
use mimop::can::*;

fn data(id: u32) -> CanFrame {
    CanFrame::data(id, false, &[0; 8]).unwrap()
}

#[test]
fn wire_formats() {
    assert!(CanFrame::data(2048, false, &[]).is_err());
    assert!(CanFrame::data(1 << 29, true, &[]).is_err());
    assert!(CanFrame::data(1, true, &[0; 9]).is_err());
    let mut fd = data(1);
    fd.brs = true;
    assert!(fd.validate().is_err());
    fd.fd = true;
    fd.data = vec![1; 64];
    fd.dlc = 15;
    assert!(fd.validate().is_ok());
    fd.remote = true;
    assert!(fd.validate().is_err());
    assert!(data(0).bits().len() > 108);
}

#[test]
fn arbitration_and_checkpoint() {
    let mut b = CanBus::default();
    let [a, r, x, m] = [false, false, false, true].map(|silent| b.attach(Timing::new(8), silent));
    b.set_retry(r, true);
    b.set_retry(x, true);
    let mut remote = data(5);
    remote.data.clear();
    remote.remote = true;
    let ext = CanFrame::data(5 << 18, true, &[]).unwrap();
    assert!(b.inject(m, 10, data(0)).is_err());
    for (node, f) in [(x, ext), (r, remote), (a, data(5))] {
        b.inject(node, 10, f).unwrap();
    }
    assert_eq!(b.next_event(), Some(10));
    let start = b.step_one().unwrap();
    assert_eq!(start.transmitters, [a]);
    assert_eq!(start.lost, [r, x]);
    let bytes = postcard::to_allocvec(&b).unwrap();
    let mut other: CanBus = postcard::from_bytes(&bytes).unwrap();
    let mut events = vec![start];
    while let Some(e) = b.step_one() {
        events.push(e)
    }
    assert_eq!(events[1..], other.run_until(5000));
    assert_eq!(
        events
            .iter()
            .filter(|e| e.kind == Kind::Delivered)
            .map(|e| e.transmitters[0])
            .collect::<Vec<_>>(),
        [a, r, x]
    );
    assert_eq!(b.next_event(), None);
}

#[test]
fn observer_does_not_ack() {
    let mut b = CanBus::default();
    let a = b.attach(Timing::new(4), false);
    b.attach(Timing::new(4), true);
    b.inject(a, 0, data(1)).unwrap();
    assert_eq!(b.run_until(1000)[1].kind, Kind::Error(Fault::Ack));
    b.attach(Timing::new(8), false);
    b.inject(a, 1000, data(1)).unwrap();
    assert_eq!(b.run_until(2000)[1].kind, Kind::Error(Fault::Stuff));
}

#[test]
fn script_and_trace() {
    use mimop::record::input::InputScript;
    let s = InputScript::from_jsonl(r#"{"tick":5,"can":{"send":{"id":2,"dlc":0}}}"#).unwrap();
    assert_eq!(
        s.events,
        InputScript::from_jsonl(&s.to_jsonl().unwrap())
            .unwrap()
            .events
    );
    let mut b = CanBus::default();
    let a = b.attach(Timing::new(4), false);
    b.inject(a, 0, data(2)).unwrap();
    assert!(vcd(&b.run_until(1024)).contains("can_rx"));
}
proptest::proptest! {
    #[test]
    fn stepping_matches_batch(ids in proptest::collection::vec(0u32..2048, 1..30)) {
        let mut b = CanBus::default();
        for id in ids {
            let node = b.attach(Timing::new(8), false);
            b.inject(node, 0, data(id)).unwrap();
            b.set_retry(node, true);
        }
        b.attach(Timing::new(8), false);
        let mut other = b.clone();
        let mut trace = vec![];
        while let Some(e) = b.step_one() {
            trace.push(e);
        }
        proptest::prop_assert_eq!(trace, other.run_until(100_000));
        proptest::prop_assert_eq!(postcard::to_allocvec(&b), postcard::to_allocvec(&other));
    }
}

// RM0390 Fig. 396. Different payloads after identical arbitration fields
// cause a bit error at the first disagreement.
#[test]
fn tied_payload_collision() {
    let mut wire = CanBus::default();
    for v in [0, 128] {
        let n = wire.attach(Timing::new(10), false);
        wire.inject(n, 0, CanFrame::data(10, false, &[v]).unwrap())
            .unwrap();
    }
    let events = wire.run_until(1000);
    assert_eq!(events[1].kind, Kind::Error(Fault::Recessive));
    let bits = events[1].levels();
    assert!(bits.len() < 45);
    assert_eq!(&bits[bits.len() - 14..bits.len() - 8], &[false; 6]);
}

fn fd_frame(id: u32, extended: bool, brs: bool, data: &[u8]) -> CanFrame {
    let sizes = [0, 1, 2, 3, 4, 5, 6, 7, 8, 12, 16, 20, 24, 32, 48, 64];
    CanFrame {
        id,
        extended,
        remote: false,
        fd: true,
        brs,
        esi: false,
        dlc: sizes.iter().position(|&n| n == data.len()).unwrap() as u8,
        data: data.to_vec(),
    }
}

/// A receiver written from ISO 11898-1:2015 §10.4, independent of the encoder.
fn decode(bits: &[bool]) -> CanFrame {
    struct Reader<'a>(&'a [bool], usize, Vec<bool>, u32);
    impl Reader<'_> {
        /// One bit after removing the stuff bit before it.
        fn bit(&mut self) -> bool {
            let run = self.2.iter().rev().take(5).collect::<Vec<_>>();
            if run.len() == 5 && run.iter().all(|v| *v == run[0]) {
                assert_ne!(self.0[self.1], *run[0], "stuff error at {}", self.1);
                self.2.push(self.0[self.1]);
                self.1 += 1;
                self.3 += 1;
            }
            let v = self.0[self.1];
            self.2.push(v);
            self.1 += 1;
            v
        }
        fn field(&mut self, n: usize) -> u32 {
            (0..n).fold(0, |a, _| a << 1 | u32::from(self.bit()))
        }
    }
    let mut r = Reader(bits, 0, vec![], 0);
    assert!(!r.bit(), "SOF");
    let base = r.field(11);
    let substitute = r.bit();
    let extended = r.bit();
    let id = if extended {
        assert!(substitute, "SRR");
        let low = r.field(18);
        assert!(!r.bit(), "RRS");
        base << 18 | low
    } else {
        assert!(!substitute, "RRS");
        base
    };
    assert!(r.bit(), "FDF");
    assert!(!r.bit(), "res");
    let (brs, esi) = (r.bit(), r.bit());
    let dlc = r.field(4) as usize;
    let size = [0, 1, 2, 3, 4, 5, 6, 7, 8, 12, 16, 20, 24, 32, 48, 64][dlc];
    let data: Vec<u8> = (0..size).map(|_| r.field(8) as u8).collect();

    // The CRC field has a fixed stuff bit before every fourth bit.
    let width = if size > 16 { 21 } else { 17 };
    let mut covered = r.2.clone();
    let mut at = r.1;
    let mut field = vec![];
    for i in 0..4 + width {
        if i % 4 == 0 {
            assert_ne!(bits[at], bits[at - 1], "fixed stuff bit at {at}");
            at += 1;
        }
        field.push(bits[at]);
        at += 1;
    }
    let count = field[..3].iter().fold(0, |a, &v| a << 1 | u32::from(v));
    let gray = [0b000, 0b001, 0b011, 0b010, 0b110, 0b111, 0b101, 0b100];
    assert_eq!(count, gray[r.3 as usize % 8], "stuff count {}", r.3);
    assert!(field[..4].iter().filter(|v| **v).count() % 2 == 0, "parity");
    // Divide the message, with the initial one in front of it, by the polynomial.
    covered.extend(&field);
    let terms: &[usize] = if width == 21 {
        &[21, 20, 13, 11, 7, 4, 3, 0]
    } else {
        &[17, 16, 14, 13, 11, 6, 4, 3, 1, 0]
    };
    covered[0] ^= true;
    for i in 0..covered.len() - width {
        if covered[i] {
            for t in terms {
                covered[i + width - t] ^= true;
            }
        }
    }
    assert!(covered.iter().all(|v| !v), "CRC");
    assert_eq!(bits[at..], [&[true, false][..], &[true; 8]].concat());
    CanFrame {
        id,
        extended,
        remote: false,
        fd: true,
        brs,
        esi,
        dlc: dlc as u8,
        data,
    }
}

proptest::proptest! {
    #[test]
    fn fd_frames_decode(
        id in 0u32..1 << 29,
        extended: bool,
        brs: bool,
        esi: bool,
        size in proptest::sample::select(vec![0usize, 1, 7, 8, 12, 16, 20, 24, 32, 48, 64]),
        bytes in proptest::collection::vec(proptest::sample::select(vec![0u8, 0xff, 0x0f, 0x83, 0x55]), 64),
    ) {
        let f = CanFrame {
            esi,
            ..fd_frame(if extended { id } else { id >> 18 }, extended, brs, &bytes[..size])
        };
        f.validate().unwrap();
        proptest::prop_assert_eq!(decode(&f.bits()), f);
    }
}

fn fd_bus(nodes: usize) -> (CanBus, Vec<Node>) {
    let mut b = CanBus::default();
    let nodes = (0..nodes)
        .map(|_| {
            let n = b.attach(Timing::new(80), false);
            b.set_fd(
                n,
                Some(Fd {
                    data: Timing::new(16),
                    iso: true,
                    exceptions: true,
                }),
            );
            n
        })
        .collect();
    (b, nodes)
}

// The rate changes at the sample points of BRS and of the CRC delimiter.
#[test]
fn bit_rate_switch() {
    let (mut b, n) = fd_bus(2);
    let f = fd_frame(0x123, false, true, &[0x55; 64]);
    b.inject(n[0], 0, f.clone()).unwrap();
    let e = b.run_until(1_000_000).pop().unwrap();
    assert_eq!((e.kind, &e.receivers[..]), (Kind::Delivered, &n[1..]));
    assert!(e.in_data_phase());
    let wave = e.waveform();
    let brs = wave.iter().position(|w| w.0 != 80).unwrap();
    assert_eq!(
        brs, 16,
        "SOF, ID, RRS, IDE, FDF, res; no stuff bits in 0x123"
    );
    assert_eq!(wave[brs].0, 60 + 4);
    let end = wave.iter().rposition(|w| w.0 != 80).unwrap();
    assert_eq!(wave[end], (12 + 20, true));
    assert_eq!(
        wave.len() - end,
        10,
        "ACK slot, ACK delimiter and EOF follow"
    );
    assert!(wave[brs + 1..end].iter().all(|w| w.0 == 16));
    assert_eq!(e.end, wave.iter().map(|w| w.0).sum::<u64>());
    assert!(vcd(&[e]).contains("#1280\n1!"), "BRS");

    let now = b.idle_at();
    b.inject(n[0], now, CanFrame { brs: false, ..f }).unwrap();
    let e = b.run_until(10_000_000).pop().unwrap();
    assert!(e.waveform().iter().all(|w| w.0 == 80) && !e.in_data_phase());
}

// A classical node, a node with another data rate and a node with the older format
// destroy the frame at different places.
#[test]
fn nodes_that_reject_fd_frames() {
    let f = fd_frame(0x123, false, true, &[0; 8]);
    let end = |fd: Option<Fd>| {
        let (mut b, n) = fd_bus(3);
        b.set_fd(n[2], fd);
        b.inject(n[0], 0, f.clone()).unwrap();
        let e = b.run_until(1_000_000).pop().unwrap();
        (e.kind, e.error_after.unwrap(), e.in_data_phase())
    };
    let good = Fd {
        data: Timing::new(16),
        iso: true,
        exceptions: true,
    };
    assert_eq!(end(None), (Kind::Error(Fault::Form), 15, false));
    let (kind, at, fast) = end(Some(Fd {
        data: Timing::new(32),
        ..good
    }));
    assert!(kind == Kind::Error(Fault::Stuff) && at > 17 && fast);
    let (kind, at, _) = end(Some(Fd { iso: false, ..good }));
    assert_eq!((kind, at), (Kind::Error(Fault::Crc), f.bits().len() - 7));
}

#[test]
fn reserved_bit_after_fdf() {
    let f = fd_frame(0x123, false, false, &[1]);
    let (mut b, n) = fd_bus(3);
    b.reserve_next();
    b.inject(n[0], 0, f.clone()).unwrap();
    let e = b.run_until(1_000_000).pop().unwrap();
    assert!(e.reserved && e.receivers.is_empty());
    assert_eq!(e.kind, Kind::Error(Fault::Ack));
    b.set_fd(
        n[2],
        Some(Fd {
            data: Timing::new(16),
            iso: true,
            exceptions: false,
        }),
    );
    b.reserve_next();
    let now = b.idle_at();
    b.inject(n[0], now, f.clone()).unwrap();
    let e = b.run_until(2_000_000).pop().unwrap();
    assert_eq!(
        (e.kind, e.error_after),
        (Kind::Error(Fault::Form), Some(16))
    );
    let now = b.idle_at();
    b.inject(n[0], now, f).unwrap();
    assert_eq!(b.run_until(3_000_000).pop().unwrap().kind, Kind::Delivered);
}

// ISO 11898-1:2015 §10.5.2.5: without the stuff count, the CRC field is shorter.
#[test]
fn bosch_format() {
    let (mut b, n) = fd_bus(2);
    for &n in &n {
        b.set_fd(
            n,
            Some(Fd {
                data: Timing::new(16),
                iso: false,
                exceptions: true,
            }),
        );
    }
    let f = fd_frame(0x123, false, false, &[1]);
    b.inject(n[0], 0, f.clone()).unwrap();
    let e = b.run_until(1_000_000).pop().unwrap();
    assert_eq!(e.kind, Kind::Delivered);
    assert_eq!(e.levels().len() + 5, f.bits().len());
}
