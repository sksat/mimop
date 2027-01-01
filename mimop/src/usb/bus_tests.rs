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
