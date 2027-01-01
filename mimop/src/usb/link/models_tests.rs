use super::*;
use crate::usb::{Route, Speed};

fn send(p: &mut Peer, ep: u8, kind: Kind, ack: bool) -> Answer {
    let a = p.token(
        0,
        Token {
            address: p.address,
            ep,
            kind,
        },
    );
    p.handshake(1, ack);
    a
}
fn control(p: &mut Peer, s: [u8; 8]) -> Vec<u8> {
    assert_eq!(send(p, 0, Kind::Setup(Pid::Data0, s), false), Answer::Ack);
    let mut data = vec![];
    loop {
        let Answer::Data(_, b) = send(p, 0, Kind::In, true) else {
            panic!()
        };
        data.extend(b.bytes());
        if b.bytes().len() < 8 || data.len() >= s[6] as usize {
            break;
        }
    }
    if s[0] & 128 != 0 {
        assert_eq!(
            send(p, 0, Kind::Out(Pid::Data1, Packet::default()), true),
            Answer::Ack
        )
    }
    data
}
fn enumerate(p: &mut Peer) {
    assert_eq!(control(p, [128, 6, 0, 1, 0, 0, 18, 0]).len(), 18);
    let config = control(p, [128, 6, 0, 2, 0, 0, 255, 0]);
    assert_eq!(config[2] as usize, config.len());
    control(p, [0, 5, 3, 0, 0, 0, 0, 0]);
    control(p, [0, 9, 1, 0, 0, 0, 0, 0]);
}

// USB Mass Storage Bulk-Only Transport §§5–6, SBC READ(10), WRITE(10).
#[test]
fn writable_disk() {
    let mut p = Peer::storage(2).unwrap();
    enumerate(&mut p);
    for op in [0x2a, 0x28] {
        let mut cbw = [0; 31];
        cbw[..4].copy_from_slice(b"USBC");
        cbw[4] = 9;
        cbw[9] = 2;
        cbw[12] = if op == 0x28 { 128 } else { 0 };
        cbw[14] = 10;
        cbw[15] = op;
        cbw[20] = 1;
        cbw[23] = 1;
        let out = Kind::Out(p.rx, Packet::new(&cbw).unwrap());
        assert_eq!(send(&mut p, 2, out, false), Answer::Ack);
        assert_eq!(send(&mut p, 2, out, true), Answer::Ack);
        for i in 0..8 {
            let packet = Packet::new(&[i; 64]).unwrap();
            if op == 0x2a {
                let k = Kind::Out(p.rx, packet);
                assert_eq!(send(&mut p, 2, k, false), Answer::Ack);
            } else {
                let a = Answer::Data(p.tx, packet);
                assert_eq!(send(&mut p, 2, Kind::In, false), a);
                assert_eq!(send(&mut p, 2, Kind::In, true), a);
            }
            if i == 3 {
                p = postcard::from_bytes(&postcard::to_allocvec(&p).unwrap()).unwrap();
                assert!(p.valid_port())
            }
        }
        let Answer::Data(_, csw) = send(&mut p, 2, Kind::In, true) else {
            panic!()
        };
        assert_eq!(csw.bytes(), b"USBS\x09\0\0\0\0\0\0\0\0");
    }
}

// USB 2.0 §§11.14, 11.24.2. Downstream reset, change bitmap and TT ownership.
#[test]
fn split_keyboard() {
    let mut hub = Peer::hub(Speed::High, vec![Peer::keyboard(), Peer::cdc()]).unwrap();
    enumerate(&mut hub);
    let route = Route::Hub {
        address: 3,
        port: 1,
    };
    assert!(hub.route(route).is_none());
    for feature in [8, 4] {
        control(&mut hub, [35, 3, feature, 0, 1, 0, 0, 0]);
    }
    assert!(hub.route(route).is_none());
    hub.service(120001);
    assert_eq!(hub.route(route).unwrap().speed(), Speed::Low);
    assert!(matches!(
        send(&mut hub, 1, Kind::In, true),
        Answer::Data(..)
    ));
    let child = hub.child(1).unwrap();
    enumerate(child);
    let t = Token {
        address: 3,
        ep: 1,
        kind: Kind::In,
    };
    use crate::usb::bus;
    let mut wire = bus::Bus::new(hub);
    let direct = bus::Token {
        address: t.address,
        ep: 1,
        kind: bus::Kind::In,
    };
    assert!(
        wire.submit(120002, route, bus::Endpoint::Interrupt, direct, true)
            .is_err()
    );
    wire.device.start_split(120002, 1, t).unwrap();
    let saved = postcard::to_allocvec(&wire).unwrap();
    wire.reset(120003);
    wire.restore(&saved).unwrap();
    let hub = &mut wire.device;
    assert_eq!(hub.complete_split(120003, 1), None);
    hub.service(130000);
    assert_eq!(hub.complete_split(130000, 1), Some(Answer::Nak));
    hub.child(1).unwrap().enqueue(&[1; 8]).unwrap();
    hub.start_split(130001, 1, t).unwrap();
    hub.service(140000);
    assert_eq!(
        hub.complete_split(140000, 1),
        Some(Answer::Data(Pid::Data0, Packet::new(&[1; 8]).unwrap()))
    );
    assert_eq!(hub.complete_split(140001, 1), None);
}

// HID 1.11 §§7.2.2–7.2.6, USB 2.0 §9.4.9. Polling, idle repeat and remote wake.
#[test]
fn idle_and_wake() {
    let mut p = Peer::keyboard();
    enumerate(&mut p);
    control(&mut p, [33, 10, 0, 1, 0, 0, 0, 0]);
    assert_eq!(send(&mut p, 1, Kind::In, true), Answer::Nak);
    let t = Token {
        address: 3,
        ep: 1,
        kind: Kind::In,
    };
    assert_eq!(
        p.token(48001, t),
        Answer::Data(Pid::Data0, Packet::new(&[0; 8]).unwrap())
    );
    p.handshake(48002, true);
    control(&mut p, [0, 3, 1, 0, 0, 0, 0, 0]);
    let mut bus = crate::usb::bus::Bus::new(p);
    bus.suspend(50000).unwrap();
    assert_eq!(bus.next_due(), None);
    bus.device.enqueue(&[1; 8]).unwrap();
    assert_eq!(bus.next_due(), Some(50000));
    bus.step_one();
    assert_eq!(bus.next_due(), Some(62000));
}

fn active_hub(child: Peer) -> Peer {
    let mut h = Peer::hub(Speed::High, vec![child]).unwrap();
    enumerate(&mut h);
    for f in [8, 4] {
        control(&mut h, [35, 3, f, 0, 1, 0, 0, 0]);
    }
    h.service(120001);
    enumerate(h.child(1).unwrap());
    h
}

#[test]
fn unchanged_connection() {
    let mut h = active_hub(Peer::cdc());
    for on in [true, false] {
        if !on {
            h.connect_port(1, false).unwrap();
        }
        control(&mut h, [35, 1, 16, 0, 1, 0, 0, 0]);
        let before = h.clone();
        h.connect_port(1, on).unwrap();
        assert_eq!(h, before);
    }
}

#[test]
fn split_retries() {
    for ep in [0, 2] {
        let mut h = active_hub(Peer::cdc());
        let child = h.child(1).unwrap();
        if ep == 0 {
            send(
                child,
                0,
                Kind::Setup(Pid::Data0, [128, 6, 0, 1, 0, 0, 18, 0]),
                true,
            );
        } else {
            child.enqueue(&[1]).unwrap();
            child.enqueue(&[2]).unwrap();
        }
        let t = Token {
            address: 3,
            ep,
            kind: Kind::In,
        };
        h.start_split(130000, 1, t).unwrap();
        assert!(h.start_split(130001, 1, t).is_err());
        h.service(131000);
        let advanced = h.child(1).unwrap().clone();
        assert!(h.start_split(131000, 1, Token { ep: 2 - ep, ..t }).is_err());
        let first = h.complete_split(131000, 1);
        assert!(matches!(first, Some(Answer::Data(..))));
        h = restore(&h);
        assert_eq!(h.complete_split(131001, 1), first);
        assert_eq!(h.child(1).unwrap(), &advanced);
        h.start_split(131002, 1, t).unwrap();
        assert_eq!(h.complete_split(131003, 1), None);
        let second = h.complete_split(132000, 1);
        assert!(matches!(second, Some(Answer::Data(..))));
        assert_ne!(first, second);
    }
}

fn restore(p: &Peer) -> Peer {
    let saved: Peer = postcard::from_bytes(&postcard::to_allocvec(p).unwrap()).unwrap();
    assert!(saved.valid_port());
    saved
}

fn cbw(op: u8, len: u32, input: bool) -> [u8; 31] {
    let mut b = [0; 31];
    b[..4].copy_from_slice(b"USBC");
    b[4] = 9;
    b[8..12].copy_from_slice(&len.to_le_bytes());
    b[12] = if input { 128 } else { 0 };
    b[14] = 10;
    b[15] = op;
    b[23] = 1;
    b
}
fn bulk_out(p: &mut Peer, b: &[u8]) -> Answer {
    let k = Kind::Out(p.rx, Packet::new(b).unwrap());
    send(p, 2, k, true)
}
fn clear_halt(p: &mut Peer, ep: u8) {
    control(p, [2, 1, 0, 0, ep, 0, 0, 0]);
}
#[test]
fn invalid_cbw_recovery() {
    let good = cbw(0, 0, false);
    for (size, index, value) in [
        (30, 0, b'U'),
        (31, 0, 0),
        (31, 13, 1),
        (31, 14, 0),
        (31, 14, 17),
    ] {
        let mut p = Peer::storage(1).unwrap();
        enumerate(&mut p);
        let mut bad = good;
        bad[index] = value;
        assert_eq!(bulk_out(&mut p, &bad[..size]), Answer::Stall);
        p = restore(&p);
        assert_eq!(send(&mut p, 2, Kind::In, true), Answer::Stall);
        for ep in [2, 130] {
            clear_halt(&mut p, ep);
        }
        assert_eq!(bulk_out(&mut p, &good), Answer::Stall);
        control(&mut p, [33, 255, 0, 0, 0, 0, 0, 0]);
        clear_halt(&mut p, 2);
        p = restore(&p);
        assert_eq!(bulk_out(&mut p, &good), Answer::Stall);
        assert_eq!(send(&mut p, 2, Kind::In, true), Answer::Stall);
        clear_halt(&mut p, 130);
        assert_eq!(bulk_out(&mut p, &good), Answer::Ack);
    }
}

#[test]
fn bot_cases() {
    // Signed lengths distinguish IN (+) from OUT (-).
    for (case, host, op, transfer, status) in [
        (1, 0i32, 0, 0, 0),
        (2, 0, 0x28, 0, 2),
        (3, 0, 0x2a, 0, 2),
        (4, 64, 0, 0, 0),
        (5, 576, 0x28, 512, 0),
        (6, 512, 0x28, 512, 0),
        (7, 65, 0x28, 65, 2),
        (8, 64, 0x2a, 0, 2),
        (9, -64, 0, 0, 0),
        (10, -64, 0x28, 0, 2),
        (11, -576, 0x2a, 512, 0),
        (12, -512, 0x2a, 512, 0),
        (13, -65, 0x2a, 0, 2),
        (4, 64, 0xff, 0, 1),
        (9, -64, 0xff, 0, 1),
        (5, 64, 0x25, 8, 0),
    ] {
        let mut p = Peer::storage(1).unwrap();
        enumerate(&mut p);
        let len = host.unsigned_abs();
        assert_eq!(bulk_out(&mut p, &cbw(op, len, host > 0)), Answer::Ack);
        p = restore(&p);
        for i in (0..transfer).step_by(64) {
            if host > 0 {
                let Answer::Data(_, b) = send(&mut p, 2, Kind::In, true) else {
                    panic!("case {case}")
                };
                assert_eq!(b.bytes().len(), (transfer - i).min(64) as usize);
            } else {
                assert_eq!(bulk_out(&mut p, &[1; 64]), Answer::Ack);
            }
        }
        if len > transfer {
            let a = if host > 0 {
                send(&mut p, 2, Kind::In, true)
            } else {
                bulk_out(&mut p, &[1; 64])
            };
            assert_eq!(a, Answer::Stall, "case {case}");
            clear_halt(&mut p, if host > 0 { 130 } else { 2 });
        }
        let Answer::Data(_, s) = send(&mut p, 2, Kind::In, true) else {
            panic!("case {case}")
        };
        assert_eq!(&s.bytes()[..8], b"USBS\x09\0\0\0");
        assert_eq!(s.bytes()[12], status, "case {case}");
        assert_eq!(s.bytes()[8..12], (len - transfer).to_le_bytes());
    }
}

#[test]
fn tinyusb_hub_descriptor() {
    let mut hub = Peer::hub(Speed::Full, vec![Peer::keyboard()]).unwrap();
    assert_eq!(
        control(&mut hub, [160, 6, 0, 0, 0, 0, 9, 0]),
        control(&mut hub, [160, 6, 0, 41, 0, 0, 9, 0])
    );
}
