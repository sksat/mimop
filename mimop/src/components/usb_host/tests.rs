use super::*;
use crate::state::*;
use proptest::prelude::*;
fn config(n: u8) -> Vec<u8> {
    let mut c = vec![
        9,
        2,
        0,
        0,
        1 + n * 2,
        3,
        0,
        128,
        50,
        9,
        4,
        0,
        0,
        0,
        255,
        0,
        0,
        0,
    ];
    for i in 0..n {
        let k = 1 + 2 * i;
        c.extend([
            8,
            11,
            k,
            2,
            2,
            2,
            1,
            0,
            9,
            4,
            k,
            0,
            0,
            2,
            2,
            1,
            0,
            5,
            36,
            6,
            k,
            k + 1,
            9,
            4,
            k + 1,
            0,
            2,
            10,
            0,
            0,
            0,
            7,
            5,
            0x80 + k + 1,
            2,
            64,
            0,
            0,
            7,
            5,
            k,
            2,
            64,
            0,
            0,
        ]);
    }
    c[2] = c.len() as u8;
    c
}
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
pub(crate) struct Script {
    config: Vec<u8>,
    second: Option<Vec<u8>>,
    plugged: bool,
    stall: bool,
    data: VecDeque<u8>,
    requests: Vec<[u8; 8]>,
    pid: Pid,
    coding: Vec<u8>,
    sent: Vec<u8>,
    ready: bool,
    resets: u32,
    polls: Vec<(u64, u8)>,
    zlp: bool,
}
impl Script {
    pub(crate) fn new(n: u8) -> Self {
        Self {
            config: config(n),
            second: None,
            plugged: true,
            stall: false,
            data: VecDeque::new(),
            requests: vec![],
            pid: Pid::Data0,
            coding: vec![],
            sent: vec![],
            ready: false,
            resets: 0,
            polls: vec![],
            zlp: false,
        }
    }
}
impl UsbDevicePort for Script {
    fn pull_up(&self) -> bool {
        self.plugged
    }
    fn bus_reset(&mut self, _: u64) {
        self.resets += 1
    }
    fn sof(&mut self, _: u64, _: u16) {}
    fn suspend(&mut self, _: u64) {}
    fn resume(&mut self, _: u64) {}
    fn can_skip_nak(&self, t: Token) -> bool {
        t.ep == 2 && !self.ready
    }
    fn token(&mut self, at: u64, t: Token) -> Answer {
        if self.stall {
            return Answer::Stall;
        }
        if self.can_skip_nak(t) {
            return Answer::Nak;
        }
        self.polls.push((at, t.ep));
        match t.kind {
            Kind::Setup(Pid::Data0, s) => {
                self.requests.push(s);
                self.pid = Pid::Data1;
                let mut bytes = match s[3] {
                    1 if s[1] == 6 => vec![
                        18,
                        1,
                        0,
                        2,
                        0,
                        0,
                        0,
                        8,
                        1,
                        2,
                        3,
                        4,
                        5,
                        6,
                        7,
                        8,
                        9,
                        1 + u8::from(self.second.is_some()),
                    ],
                    2 if s[1] == 6 && s[2] == 1 => self.second.clone().unwrap(),
                    2 if s[1] == 6 => self.config.clone(),
                    3 if s[1] == 6 => vec![4, 3, 65, 0],
                    _ => vec![],
                };
                bytes.truncate(s[6] as usize);
                self.data = bytes.into();
                Answer::Ack
            }
            Kind::In if t.ep == 0 => {
                let p = self.pid;
                self.pid = p.toggle();
                let b: Vec<_> = self.data.drain(..8.min(self.data.len())).collect();
                if b.is_empty() && self.requests.last().unwrap()[0] == 128 {
                    self.zlp = true
                }
                Answer::Data(p, Packet::new(&b).unwrap())
            }
            Kind::Out(_, b) if t.ep == 0 => {
                self.coding.extend(b.bytes());
                Answer::Ack
            }
            Kind::Out(Pid::Data0, b) if t.ep == 1 => {
                self.sent.extend(b.bytes());
                Answer::Ack
            }
            Kind::In if t.ep == 2 => Answer::Data(Pid::Data0, Packet::new(&[7; 64]).unwrap()),
            _ => panic!("{t:?}"),
        }
    }
    fn handshake(&mut self, _: u64, ack: bool) {
        if ack && self.polls.last().unwrap().1 == 2 {
            self.ready = false
        }
    }
}
fn run(h: &mut Host, d: &mut Script, n: usize) {
    for _ in 0..n {
        let Some(at) = h.next_due(d, 0) else { break };
        h.step(d, at);
    }
}
#[test]
fn composite_and_exact_packets() {
    let mut h = Host::default();
    let mut d = Script::new(2);
    h.send(&[42; 64]);
    d.ready = true;
    run(&mut h, &mut d, 150);
    assert_eq!(h.status(), Status::Ready);
    assert_eq!(h.extra_functions(), 1);
    let sizes: Vec<_> = d
        .requests
        .iter()
        .filter(|s| s[1] == 6 && s[3] == 2)
        .map(|s| s[6])
        .collect();
    assert_eq!(sizes, [9, d.config.len() as u8]);
    assert_eq!(d.coding, [0, 194, 1, 0, 0, 0, 8]);
    assert!(d.requests.contains(&[0x21, 34, 1, 0, 1, 0, 0, 0]));
    assert_eq!(d.sent, [42; 64]);
    assert_eq!(h.receive().collect::<Vec<_>>(), [7; 64]);
    h.set_dtr(false);
    run(&mut h, &mut d, 10);
    assert_eq!(d.requests.last().unwrap()[2], 0);
}
#[test]
fn bad_descriptors_short_zlp_and_stall() {
    for (i, want) in [
        Status::NoCdc,
        Status::Malformed,
        Status::Malformed,
        Status::Stalled,
    ]
    .into_iter()
    .enumerate()
    {
        let mut d = Script::new(if i == 0 { 0 } else { 1 });
        match i {
            1 => d.config[9] = 0,
            2 => d.config.truncate(16),
            3 => d.stall = true,
            _ => {}
        }
        let mut h = Host::default();
        run(&mut h, &mut d, 140);
        assert_eq!(h.status(), want);
        if i == 2 {
            assert!(d.zlp)
        }
    }
}
fn ready(h: &mut Host, d: &mut Script) {
    for _ in 0..160 {
        if h.status() == Status::Ready {
            return;
        }
        run(h, d, 1);
    }
    panic!("enumeration stopped at {:?}", h.status());
}
#[test]
fn reset_and_replug() {
    let mut h = Host::default();
    let mut d = Script::new(1);
    ready(&mut h, &mut d);
    for unplug in [false, true] {
        d.ready = true;
        run(&mut h, &mut d, 1);
        assert!(h.pending.is_some());
        let now = h.next_due(&d, 0).unwrap();
        if unplug {
            d.plugged = false;
            h.step(&mut d, now);
            assert_eq!(h.next_due(&d, now), None);
            d.plugged = true;
            h.step(&mut d, now);
        } else {
            h.reset(&mut d, now)
        }
        ready(&mut h, &mut d);
        assert_eq!(h.status(), Status::Ready);
    }
    assert_eq!(d.resets, 3);
}
fn change_ready(host: &mut Host, dev: &mut Script, change: u64, skip: bool) {
    loop {
        let at = if skip {
            host.next_due(dev, 0).unwrap()
        } else {
            expanded(host)
        };
        if at >= change {
            break;
        }
        host.step(dev, at);
    }
    dev.ready = true;
    let mut now = change;
    let until = change + 3 * FRAME;
    loop {
        now = if skip {
            host.next_due(dev, now).unwrap()
        } else {
            expanded(host)
        };
        if now >= until {
            break;
        }
        host.step(dev, now);
    }
    host.step(dev, host.frame + FRAME);
}
proptest! {
    #[test]
    fn skip_matches_expanded_and_resume(when in 0u64..120000, cut in 0usize..130) {
        let mut h = Host::default();
        let mut d = Script::new(1);
        h.send(&[5; 64]);
        run(&mut h, &mut d, cut);
        let meta = StateMeta {
            id: "host", variant: &[], schema_version: 1, firmware_fingerprint: None,
        };
        let bytes = encode_state_with(meta, &h, StateCodec::Postcard).unwrap();
        let mut copy: Host = decode_state(&bytes, "host", 1).unwrap().1;
        copy.validate_restored().unwrap();
        let mut other = d.clone();
        run(&mut copy, &mut other, 120);
        run(&mut h, &mut d, 120);
        prop_assert_eq!(&h, &copy);
        prop_assert_eq!(&d, &other);
        prop_assert_eq!(h.status(), Status::Ready);
        let change = h.next_due(&d, 0).unwrap() + when;
        change_ready(&mut h, &mut d, change, true);
        change_ready(&mut copy, &mut other, change, false);
        prop_assert_eq!(h, copy);
        prop_assert_eq!(d, other);
    }
}

#[test]
fn lost_ack_retries_same_pid_and_delivers_once() {
    let mut h = Host::default();
    let mut d = Script::new(1);
    ready(&mut h, &mut d);
    d.ready = true;
    run(&mut h, &mut d, 1);
    let first = h.pending.unwrap();
    h.miss_ack(&mut d, first.at);
    assert!(h.receive().next().is_none());
    run(&mut h, &mut d, 1);
    let retry = h.pending.unwrap();
    assert_eq!(retry.answer, first.answer);
    assert_eq!(retry.at - first.at, 1400);
    run(&mut h, &mut d, 1);
    assert_eq!(h.receive().count(), 64);
}
#[test]
fn restore_checks_pending_out_prefix() {
    let mut h = Host::default();
    let mut d = Script::new(1);
    ready(&mut h, &mut d);
    h.send(b"abc");
    run(&mut h, &mut d, 1);
    h.send(b"d");
    h.validate_restored().unwrap();
    h.tx.pop_front();
    assert!(h.validate_restored().is_err());
    h.pending = None;
    h.cursor = 255;
    assert!(h.validate_restored().is_err());
}

// Independent reference for the configured idle script, whose sole
// active pipe is bulk IN in the second slot of each sweep.
fn expanded(h: &Host) -> u64 {
    if let Some(f) = h.pending {
        return f.at;
    }
    let mut at = h.frame + 40 + 700;
    let mut i = 1;
    while at + 700 <= h.frame + 12000 {
        if i + 1 >= h.cursor && i % 2 == 0 {
            return at;
        }
        at += 700;
        i += 1;
    }
    h.frame + 12000
}

#[test]
fn debounce_restarts_after_bounce_and_new_setup_replaces_data() {
    let mut h = Host::default();
    let mut d = Script::new(1);
    h.step(&mut d, 0);
    d.plugged = false;
    h.step(&mut d, 100);
    d.plugged = true;
    h.step(&mut d, 200);
    assert_eq!(h.next_due(&d, 200), Some(200 + DEBOUNCE));
    for _ in 0..30 {
        run(&mut h, &mut d, 1);
        if !d.data.is_empty() && h.pending.is_none() {
            break;
        }
    }
    assert_eq!(d.data.len(), 8);
    h.start(Request::Probe);
    ready(&mut h, &mut d);
    assert_eq!(d.requests[0], d.requests[1]);
}

#[test]
fn first_function_follows_descriptor_order_and_respects_iad() {
    let mut b = config(2);
    b[18..].rotate_left(45);
    let first = descriptor::parse(&b).unwrap().unwrap();
    assert_eq!((first.interface, first.extra), (3, 1));
    b[21] = 1;
    assert_eq!(descriptor::parse(&b).unwrap().unwrap().interface, 1);
}
#[test]
fn optional_requests_and_persistent_bulk_stalls() {
    let mut h = Host::default();
    let mut d = Script::new(1);
    for _ in 0..150 {
        d.stall = matches!(h.control.request, Request::Coding | Request::Lines);
        run(&mut h, &mut d, 1);
    }
    assert_eq!(h.status(), Status::Ready);
    h.output_pid = Pid::Data1;
    h.send(b"queued");
    d.ready = true;
    for _ in 0..60 {
        let at = h.next_due(&d, 0).unwrap();
        d.stall = at >= h.frame + FIRST
            && at < h.frame + FRAME
            && (at - h.frame - FIRST).is_multiple_of(SLOT)
            && pipe(((at - h.frame - FIRST) / SLOT) as u8) == 1;
        h.step(&mut d, at);
        h.validate_restored().unwrap();
    }
    assert_eq!(h.receive().count(), 64);
    assert!(
        d.requests
            .iter()
            .filter(|s| **s == [2, 1, 0, 0, 1, 0, 0, 0])
            .count()
            > 1
    );
    d.stall = false;
    run(&mut h, &mut d, 20);
    assert_eq!(d.sent, b"queued");
    assert_eq!(h.input_pid, Pid::Data1);
}

#[test]
fn leave_in_capacity_for_terminating_zero_length_packets() {
    let mut host = Host::default();
    let mut device = Script::new(1);
    ready(&mut host, &mut device);
    host.send(&[0; 128]);
    for (first, second) in [(1, 2), (3, 4), (5, 6), (7, 8), (9, 10)] {
        assert_eq!(host.slot(first).is_some(), matches!(first, 1 | 9));
        assert_eq!(host.slot(second).unwrap().kind, Kind::In);
    }
    host.cursor = 4;
    assert_eq!(host.next_due(&device, 0), Some(host.frame + offset(9)));
}

#[test]
fn bounded_serial_before_enumeration() {
    let mut h = Host::default();
    assert_eq!(h.send(&[1; 4095]), 4095);
    assert_eq!(h.send_capacity(), 1);
    assert_eq!(h.send(&[2, 3]), 1);
    assert_eq!(h.send(&[4]), 0);
    h.detach();
    assert_eq!(h.tx.len(), 4096);
    assert_eq!(h.tx.back(), Some(&2));
}

#[test]
fn vendor_control_and_alternate_setting() {
    let mut h = Host::default();
    let mut d = Script::new(1);
    d.config.extend([9, 4, 0, 2, 0, 255, 0, 0, 0]);
    d.config[2] = d.config.len() as u8;
    ready(&mut h, &mut d);
    h.submit(Transfer::control(
        [0x41, 7, 0, 0, 1, 0, 17, 0],
        vec![42; 17],
    ))
    .unwrap();
    run(&mut h, &mut d, 22);
    assert_eq!(h.result(), Some(Ok(vec![])));
    assert!(d.coding.ends_with(&[42; 17]));
    h.submit(Transfer::alternate(0, 2)).unwrap();
    run(&mut h, &mut d, 12);
    assert_eq!(d.requests.last(), Some(&[1, 11, 2, 0, 0, 0, 0, 0]));
    assert_eq!(h.result(), Some(Ok(vec![])));
    h.submit(Transfer::string(1, 0x409)).unwrap();
    run(&mut h, &mut d, 14);
    assert_eq!(h.result(), Some(Ok(vec![4, 3, 65, 0])));
}

#[test]
fn configuration_zero_unconfigures_the_device() {
    let mut h = Host::default();
    let mut d = Script::new(1);
    ready(&mut h, &mut d);
    for (value, status) in [(0, Status::NoCdc), (3, Status::Ready)] {
        h.submit(Transfer::control([0, 9, value, 0, 0, 0, 0, 0], vec![]))
            .unwrap();
        run(&mut h, &mut d, 15);
        assert_eq!(h.result(), Some(Ok(vec![])));
        assert_eq!(h.status(), status);
    }
}

#[test]
fn bulk_only_read_and_write() {
    for write in [false, true] {
        let mut h = Host::default();
        h.raw.status = Status::NoCdc;
        h.submit(Transfer::Sector {
            input: 0x83,
            output: 3,
            lba: 0x12345678,
            write: write.then(|| vec![42; 512]),
        })
        .unwrap();
        let mut packets = vec![];
        for n in 0..10 {
            let token = h.raw.token(1).unwrap();
            let answer = match token.kind {
                Kind::Out(_, p) => {
                    packets.push(p.bytes().to_vec());
                    Answer::Ack
                }
                Kind::In => {
                    let pid = if (n - 1) % 2 == 0 {
                        Pid::Data0
                    } else {
                        Pid::Data1
                    };
                    let data = if n == 9 {
                        vec![85, 83, 66, 83, 1, 0, 0, 0, 0, 0, 0, 0, 0]
                    } else {
                        vec![42; 64]
                    };
                    Answer::Data(pid, Packet::new(&data).unwrap())
                }
                _ => unreachable!(),
            };
            h.raw.complete(Flight {
                at: 0,
                token,
                answer,
            });
        }
        assert_eq!(packets[0].len(), 31);
        assert_eq!(&packets[0][17..21], &[0x12, 0x34, 0x56, 0x78]);
        assert_eq!(packets[0][15], if write { 0x2a } else { 0x28 });
        assert_eq!(
            packets[1..].concat(),
            if write { vec![42; 512] } else { vec![] }
        );
        assert_eq!(
            h.result(),
            Some(Ok(if write { vec![] } else { vec![42; 512] }))
        );
    }
}

#[test]
fn enumerate_all_configurations_and_switch() {
    let mut d = Script::new(0);
    d.second = Some(config(1));
    d.second.as_mut().unwrap()[5] = 7;
    let mut h = Host::default();
    for _ in 0..180 {
        run(&mut h, &mut d, 1);
        h.validate_restored().unwrap();
        if h.status() == Status::NoCdc {
            break;
        }
    }
    assert_eq!(h.configurations().len(), 2);
    assert_eq!(h.configuration, 3);
    h.submit(Transfer::configuration(7)).unwrap();
    run(&mut h, &mut d, 15);
    assert_eq!(h.result(), Some(Ok(vec![])));
    assert_eq!(h.configuration, 7);
    assert_eq!(h.status(), Status::Ready);
}

#[test]
fn changing_data_interface_rebinds_bulk_endpoints() {
    let mut h = Host::default();
    let mut d = Script::new(1);
    d.config.extend([
        9, 4, 2, 1, 2, 10, 0, 0, 0, 7, 5, 0x84, 2, 32, 0, 0, 7, 5, 3, 2, 32, 0, 0,
    ]);
    d.config[2] = d.config.len() as u8;
    ready(&mut h, &mut d);
    h.submit(Transfer::alternate(2, 1)).unwrap();
    for _ in 0..16 {
        run(&mut h, &mut d, 1);
        if h.result().is_some() {
            break;
        }
    }
    let c = h.cdc.unwrap();
    assert_eq!((c.input.ep, c.output.ep, c.input.size), (4, 3, 32));
}

// Boards with no device attached store only the detached tag for session state.
#[test]
fn detached_host_state() {
    let bytes = postcard::to_allocvec(&Host::default()).unwrap();
    assert_eq!(bytes, vec![0; 22]);
}

// USB 2.0 §§8.5, 9.4, MSC BOT §5. Exercise both ends of the shared port.
#[test]
fn enumerate_virtual_peers() {
    use crate::usb::link::Peer;
    for (mut d, status, requests) in [
        (
            Peer::storage(4).unwrap(),
            Status::NoCdc,
            vec![
                (
                    Transfer::Sector {
                        input: 130,
                        output: 2,
                        lba: 2,
                        write: Some(vec![23; 512]),
                    },
                    vec![],
                ),
                (
                    Transfer::Sector {
                        input: 130,
                        output: 2,
                        lba: 2,
                        write: None,
                    },
                    vec![23; 512],
                ),
            ],
        ),
        (
            Peer::isochronous(),
            Status::NoCdc,
            vec![(
                Transfer::Iso {
                    endpoint: 2,
                    data: b"stream".to_vec(),
                },
                vec![],
            )],
        ),
        (Peer::cdc(), Status::Ready, vec![]),
    ] {
        let mut host = Host::default();
        let mut now = 0;
        for _ in 0..300 {
            if host.status() == status {
                break;
            }
            now = host.next_due(&d, now).unwrap();
            host.step(&mut d, now);
        }
        assert_eq!(host.status(), status);
        for (request, expected) in requests {
            host.submit(request).unwrap();
            for _ in 0..200 {
                now = host.next_due(&d, now).unwrap();
                host.step(&mut d, now);
                if host.raw.result.is_some() {
                    break;
                }
            }
            assert_eq!(host.result(), Some(Ok(expected)));
        }
        if status == Status::Ready {
            host.send(b"hello");
            d.enqueue(b"world").unwrap();
            for _ in 0..40 {
                now = host.next_due(&d, now).unwrap();
                host.step(&mut d, now);
            }
            assert_eq!(host.receive().collect::<Vec<_>>(), b"world");
            assert_eq!(d.take_output(), b"hello");
        }
    }
}
