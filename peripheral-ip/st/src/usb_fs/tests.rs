use super::*;
fn configured() -> Device {
    let mut d = Device::default();
    d.set_link(true);
    d.set_clock(true);
    for (a, v) in [
        (CNTR, CTR),
        (DADDR, EF),
        (0, CONTROL | RX_VALID | TX_VALID),
        (PMA, 64),
        (PMA + 4, 3),
        (PMA + 8, 128),
        (PMA + 12, 0x8400),
    ] {
        d.write(a, v).unwrap();
    }
    d
}
fn token(d: &mut Device, k: Kind) -> Answer {
    d.token(
        0,
        Token {
            address: 0,
            ep: 0,
            kind: k,
        },
    )
}
#[test]
fn rx_capacity() {
    for (count, n) in [
        (0, 0),
        (0x400, 2),
        (0x7fff, 62),
        (0x8000, 32),
        (0x8400, 64),
        (0xffff, 1024),
    ] {
        assert_eq!(capacity(count), n);
    }
}
#[test]
fn pma_stride_and_ctr() {
    let mut d = configured();
    d.write(PMA + 128, 0x1234).unwrap();
    d.write(PMA + 132, 0x56).unwrap();
    assert!(d.write(PMA + 130, 0).is_err());
    assert!(d.read(PMA + 1024).is_err());
    for ack in [false, true] {
        assert_eq!(
            token(&mut d, Kind::In),
            Answer::Data(Pid::Data0, Packet::new(&[0x34, 0x12, 0x56]).unwrap())
        );
        d.handshake(1, ack);
        assert_eq!(d.irq(), ack);
    }
    assert_eq!(
        token(
            &mut d,
            Kind::Out(Pid::Data0, Packet::new(&[1, 2, 3]).unwrap())
        ),
        Answer::Ack
    );
    d.handshake(1, true);
    assert_eq!(d.read(PMA + 256), Ok(0x201));
    assert_eq!(d.read(PMA + 260), Ok(3));
    assert_eq!(d.read(PMA + 12), Ok(0x8403));
    let both = d.read(0).unwrap();
    assert_eq!(
        both,
        CONTROL | CTR_RX | CTR_TX | DTOG_RX | DTOG_TX | RX_NAK | TX_NAK
    );
    for keep in [CTR_TX, CTR_RX] {
        let mut c = d.clone();
        c.write(0, CONTROL | keep).unwrap();
        assert_eq!(c.read(0), Ok((both & !(CTR_RX | CTR_TX)) | keep));
        assert!(c.irq());
        c.write(0, CONTROL | DTOG_RX | 0x1000).unwrap();
        assert!(!c.irq());
        assert_eq!(c.read(0), Ok(CONTROL | DTOG_TX | RX_VALID | TX_NAK));
    }
}
#[test]
fn setup_while_busy() {
    let mut d = configured();
    let setup = Kind::Setup(Pid::Data0, [42; 8]);
    d.write(0, CONTROL | 0x1000).unwrap();
    assert_eq!(token(&mut d, setup), Answer::Silent);
    d.write(0, CONTROL | RX_VALID).unwrap();
    assert_eq!(token(&mut d, setup), Answer::Ack);
    d.handshake(1, true);
    assert_eq!(
        d.read(0),
        Ok(CONTROL | SETUP | CTR_RX | DTOG_RX | DTOG_TX | RX_NAK | TX_NAK)
    );
    assert_eq!(d.read(PMA + 256), Ok(0x2a2a));
    assert_eq!(token(&mut d, setup), Answer::Silent);
}

proptest::proptest! {
    #[test]
    fn endpoint_writes_preserve_hardware_flags(old in 0u16..=u16::MAX, value in 0u16..=u16::MAX) {
        let mut d=Device::default();
        d.ep[3]=old;
        let value=(value&!EP_TYPE)|CONTROL;
        d.write(12,value).unwrap();
        let after=d.read(12).unwrap();
        for bit in 0..16 {
            let mask=1<<bit;
            let expected=match bit{
                15|7=>old&value,
                12..=14|4..=6=>old^value,
                11=>old,
                _=>value,
            };
            proptest::prop_assert_eq!(after&mask,expected&mask);
        }
    }
}
