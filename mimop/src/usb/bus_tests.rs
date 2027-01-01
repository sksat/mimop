use super::*;
use crate::usb::link::Peer;

// USB 2.0 §§5.5–5.8, 8.5. A zero-length packet still needs a data phase.
#[test]
fn packet_limits() {
    use Endpoint::*;
    assert_eq!(Speed::Low.limit(Bulk), None);
    for (speed, ep, n) in [
        (Speed::Low, Interrupt, 8),
        (Speed::Full, Bulk, 64),
        (Speed::Full, Isochronous, 1023),
        (Speed::High, Bulk, 512),
        (Speed::High, Interrupt, 1024),
        (Speed::High, Isochronous, 1024),
    ] {
        assert_eq!(speed.limit(ep), Some(n));
        for len in [0, n, n + 1] {
            let p = Packet::new(&vec![1; len]);
            assert_eq!(p.is_some_and(|p| speed.accepts(ep, &p)), len <= n);
        }
    }
}

// USB 2.0 §§8.5, 8.6. An OUT ACK belongs to the receiver.
#[test]
fn frame_before_token_and_restore_before_ack() {
    let mut b = Bus::new(Peer::cdc());
    let t = Token {
        address: 0,
        ep: 0,
        kind: Kind::Setup(Pid::Data0, [0, 5, 7, 0, 0, 0, 0, 0]),
    };
    b.submit(12000, Route::Root, Endpoint::Control, t, false)
        .unwrap();
    b.step_one();
    assert_eq!(b.device.last_frame(), Some(1));
    assert_eq!(b.phase(), Phase::Handshake);
    let bytes = postcard::to_allocvec(&b).unwrap();
    let mut other: Bus<Peer> = postcard::from_bytes(&bytes).unwrap();
    assert!(other.valid());
    b.step_one();
    let mut seed = 7u32;
    let mut now = 12000;
    while now < 12200 {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        now += u64::from(seed % 23) + 1;
        other.run_until(now);
    }
    assert_eq!(b, other);
    assert_eq!(b.take_result(), Some(Answer::Ack));
    b.submit(
        13000,
        Route::Root,
        Endpoint::Control,
        Token {
            kind: Kind::In,
            ..t
        },
        true,
    )
    .unwrap();
    b.run_until(14000);
    assert!(matches!(b.take_result(), Some(Answer::Data(..))));
}

// USB 2.0 §§5.6, 8.5.5, 9.1.1.6. No handshake or SOF while suspended.
#[test]
fn iso_and_line_state() {
    let mut b = Bus::new(Peer::isochronous());
    for (at, kind) in [
        (0, Kind::Setup(Pid::Data0, [0, 9, 1, 0, 0, 0, 0, 0])),
        (300, Kind::In),
    ] {
        b.submit(
            at,
            Route::Root,
            Endpoint::Control,
            Token {
                address: 0,
                ep: 0,
                kind,
            },
            true,
        )
        .unwrap();
        b.run_until(at + 200);
        b.take_result().unwrap();
    }
    let t = Token {
        address: 0,
        ep: 2,
        kind: Kind::Out(Pid::Data0, Packet::new(b"abc").unwrap()),
    };
    b.submit(600, Route::Root, Endpoint::Isochronous, t, false)
        .unwrap();
    b.step_one();
    assert_eq!(b.phase(), Phase::Data);
    assert!(b.device.take_output().is_empty());
    b.step_one();
    assert_eq!(b.device.take_output(), b"abc");
    b.suspend(800).unwrap();
    assert_eq!(b.next_due(), None);
    b.resume(900);
    assert_eq!(b.next_due(), Some(12900));
    b.set_lines(950, false, true);
    assert_eq!(b.next_due(), None);
    b.set_lines(1000, true, false);
    assert_eq!(b.next_due(), None);
    b.set_lines(1050, true, true);
    assert_eq!(b.next_due(), Some(13050));
}

// USB 2.0 §§5.5, 8.3.2. Reject a corrupt pending transaction before replacing the bus.
#[test]
fn invalid_route_and_payload() {
    let mut b = Bus::new(Peer::cdc());
    let t = Token {
        address: 0,
        ep: 2,
        kind: Kind::Out(Pid::Data0, Packet::default()),
    };
    b.submit(1, Route::Root, Endpoint::Bulk, t, true).unwrap();
    let mut bad = b.clone();
    bad.flight.as_mut().unwrap().route = Route::Hub {
        address: 0,
        port: 0,
    };
    assert!(b.restore(&postcard::to_allocvec(&bad).unwrap()).is_err());
    bad = b.clone();
    bad.flight.as_mut().unwrap().token.kind = Kind::Out(Pid::Data0, Packet::new(&[0; 65]).unwrap());
    assert!(b.restore(&postcard::to_allocvec(&bad).unwrap()).is_err());
    assert_eq!(b.next_due(), Some(1));
}
