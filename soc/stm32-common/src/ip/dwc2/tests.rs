use super::*;
fn device() -> Device {
    let mut d = Device::new(Instance::F411Fs);
    d.set_link(true, true);
    for (a, v) in [
        (GCCFG, PWRDWN | NOVBUSSENS),
        (DCTL, 0),
        (GRXFSIZ, 128),
        (0x104, 16 << 16 | 128),
        (0x900 + 32, USBAEP | 64 | 1 << 22),
        (0xb20, USBAEP | 64),
    ] {
        d.write(a, v).unwrap();
    }
    assert!(d.pull_up());
    d
}
fn exchange(d: &mut Device, ep: u8, kind: Kind) -> Answer {
    d.token(
        0,
        Token {
            address: 0,
            ep,
            kind,
        },
    )
}
#[test]
fn reset_enumeration_sof() {
    let mut d = device();
    d.write(GRSTCTL, CSRST).unwrap();
    assert_eq!(d.read(GRSTCTL), Ok(AHBIDL));
    d.bus_reset(1);
    assert_eq!(d.read(GINTSTS).unwrap() & (USBRST | ENUMDNE), USBRST);
    d.write(GINTSTS, USBRST).unwrap();
    d.sof(120000, 13);
    assert_eq!(
        d.read(GINTSTS).unwrap() & (USBRST | ENUMDNE | SOF),
        ENUMDNE | SOF
    );
    assert_eq!(d.read(DSTS), Ok(13 << 8 | 6));
}
#[test]
fn tx_space_irq_ack_and_zlp() {
    let mut d = device();
    for (a, v) in [
        (GAHBCFG, 1),
        (GINTMSK, IEPINT),
        (DAINTMSK, 2),
        (DIEPMSK, XFRC),
        (0x930, PKTCNT | 64),
        (0x920, USBAEP | 64 | 1 << 22 | CNAK | EPENA),
    ] {
        d.write(a, v).unwrap();
    }
    assert!(!d.irq());
    d.write(DIEPEMPMSK, 2).unwrap();
    assert!(d.irq());
    for _ in 0..16 {
        d.write(0x2000, 0xabababab).unwrap();
    }
    assert!(!d.irq());
    assert_eq!(d.read(0x938), Ok(0));
    d.write(DIEPEMPMSK, 0).unwrap();
    for ack in [false, true] {
        assert_eq!(
            exchange(&mut d, 1, Kind::In),
            Answer::Data(Pid::Data0, Packet::new(&[0xab; 64]).unwrap())
        );
        assert!(!d.irq());
        d.handshake(1, ack);
        assert_eq!(d.irq(), ack);
    }
    assert_eq!(d.read(0x938), Ok(16));
    d.write(0x928, XFRC).unwrap();
    assert!(!d.irq());
    d.write(0x930, PKTCNT).unwrap();
    d.write(0x920, USBAEP | 64 | 1 << 22 | CNAK | EPENA)
        .unwrap();
    assert_eq!(
        exchange(&mut d, 1, Kind::In),
        Answer::Data(Pid::Data1, Packet::default())
    );
    d.handshake(2, true);
    assert!(d.irq());
}
#[test]
fn shared_rx_completion_and_setup_preemption() {
    let mut d = device();
    d.write(0xb30, PKTCNT | 64).unwrap();
    d.write(0xb20, USBAEP | 64 | EPENA | CNAK).unwrap();
    assert_eq!(
        exchange(&mut d, 1, Kind::Out(Pid::Data0, Packet::new(&[7]).unwrap())),
        Answer::Ack
    );
    d.handshake(1, true);
    for b in [1, 2] {
        assert_eq!(
            exchange(&mut d, 0, Kind::Setup(Pid::Data0, [b; 8])),
            Answer::Ack
        );
        d.handshake(2, true);
    }
    assert_eq!(d.read(GRXSTSR), Ok(2 << 17 | 17));
    assert_eq!(d.read(GRXSTSP), Ok(2 << 17 | 17));
    assert_eq!(d.read(0x2000), Ok(7));
    assert_eq!(d.read(0xb28), Ok(0));
    assert_eq!(d.read(GRXSTSP), Ok(3 << 17 | 1));
    assert_eq!(d.read(0xb28), Ok(XFRC));
    for b in [1, 2] {
        assert_eq!(d.read(GRXSTSP), Ok(6 << 17 | 128));
        for _ in 0..2 {
            assert_eq!(d.read(0x1000), Ok(0x01010101 * b));
        }
        assert_eq!(d.read(GRXSTSP), Ok(4 << 17));
    }
    assert_eq!(d.read(GINTSTS).unwrap() & RXFLVL, 0);
}
#[test]
fn direction_and_flush() {
    let mut d = device();
    let out = Kind::Out(Pid::Data0, Packet::default());
    d.write(0x920, USBAEP | STALL).unwrap();
    assert_eq!(exchange(&mut d, 1, Kind::In), Answer::Stall);
    assert_eq!(exchange(&mut d, 1, out), Answer::Nak);
    d.write(0xb20, USBAEP | STALL).unwrap();
    d.write(0x920, USBAEP | SNAK).unwrap();
    assert_eq!(exchange(&mut d, 1, out), Answer::Stall);
    assert_eq!(exchange(&mut d, 1, Kind::In), Answer::Nak);
    d.write(0xb20, USBAEP | EPENA | CNAK | 64).unwrap();
    d.write(DCTL, SGONAK).unwrap();
    assert_eq!(exchange(&mut d, 1, out), Answer::Nak);
    d.write(DCTL, CGONAK).unwrap();
    assert_eq!(exchange(&mut d, 1, out), Answer::Ack);
    d.handshake(1, true);
    d.write(0x2000, 3).unwrap();
    d.write(GRSTCTL, TXFFLSH | RXFFLSH | 1 << 6).unwrap();
    assert_eq!(d.read(0x938), Ok(16));
    assert_eq!(d.read(GRXSTSR), Ok(0));
}
#[test]
fn instance_and_unsupported() {
    for (i, id, n) in [
        (Instance::F411Fs, 0x1200, 4),
        (Instance::F446Fs, 0x2000, 6),
        (Instance::L476Fs, 0x2000, 6),
    ] {
        let mut d = Device::new(i);
        assert_eq!(d.read(CID), Ok(id));
        for a in [0x900, 0xb00] {
            d.write(a, 0).unwrap();
            assert_eq!(d.read(a).unwrap() & USBAEP, USBAEP);
        }
        assert_eq!(d.read(GHWCFG4).unwrap() >> 14 & 3, 0);
        assert!(d.read(0x900 + n * 32).is_err());
        assert!(d.write(GRXFSIZ, 321).is_err());
        for (a, v) in [
            (GUSBCFG, 1 << 29),
            (GAHBCFG, 32),
            (DCFG, 0),
            (DCTL, 1),
            (0x920, 1 << 18),
            (0x400, 0),
        ] {
            assert!(d.write(a, v).is_err());
        }
    }
}
#[test]
fn set_address_status_uses_previous_address() {
    let mut d = device();
    assert_eq!(
        exchange(&mut d, 0, Kind::Setup(Pid::Data0, [0, 5, 1, 0, 0, 0, 0, 0])),
        Answer::Ack
    );
    d.handshake(1, true);
    d.write(DCFG, 19).unwrap();
    d.write(0x910, PKTCNT).unwrap();
    d.write(0x900, CNAK | EPENA).unwrap();
    for ack in [false, true] {
        assert_eq!(
            exchange(&mut d, 0, Kind::In),
            Answer::Data(Pid::Data1, Packet::default())
        );
        d.handshake(2, ack);
    }
    assert_eq!(exchange(&mut d, 0, Kind::In), Answer::Silent);
}
#[test]
fn out_rearmed_by_cnak() {
    let mut d = device();
    for pid in [Pid::Data0, Pid::Data1] {
        d.write(0xb30, PKTCNT | 64).unwrap();
        d.write(0xb20, USBAEP | CNAK | 64).unwrap();
        assert_eq!(
            exchange(&mut d, 1, Kind::Out(pid, Packet::default())),
            Answer::Ack
        );
        d.handshake(1, true);
    }
}
#[test]
fn h7_instances() {
    for instance in [Instance::H7Otg1, Instance::H7Otg2] {
        let mut d = Device::<9>::h7(instance);
        assert_eq!(d.read(CID), Ok(0x2300));
        d.write(0x120, 16 << 16 | 1008).unwrap();
        assert_eq!(d.read(0xa18), Ok(16));
        assert!(d.write(0x120, 16 << 16 | 1009).is_err());
        assert!(d.write(GAHBCFG, DMAEN).is_err());
        assert!(d.write(0xa14, 0).is_err());
    }
}

#[test]
fn h7_requires_the_embedded_phy() {
    let mut d = Device::h7(Instance::H7Otg2);
    d.set_link(true, true);
    d.write(GCCFG, PWRDWN | VBDEN).unwrap();
    assert!(!d.pull_up());
    assert!(d.write(GUSBCFG, 0).unwrap_err().contains("ULPI"));
    d.write(GUSBCFG, PHYSEL).unwrap();
    assert!(d.pull_up());
    d.set_link(true, false);
    assert!(!d.pull_up());
    d.write(GOTGCTL, BVALOEN | BVALOVAL).unwrap();
    assert!(d.pull_up());
}

#[test]
fn txfe_threshold_and_global_in_nak() {
    let mut d = device();
    for _ in 0..8 {
        d.write(0x2000, 0).unwrap();
    }
    assert_eq!(d.read(0x928), Ok(TXFE));
    d.write(GAHBCFG, TXFELVL).unwrap();
    assert_eq!(d.read(0x928), Ok(0));
    d.write(0x930, PKTCNT | 32).unwrap();
    d.write(0x920, USBAEP | 64 | 1 << 22 | CNAK | EPENA)
        .unwrap();
    d.write(DCTL, SGINAK).unwrap();
    assert_eq!(exchange(&mut d, 1, Kind::In), Answer::Nak);
    assert_ne!(d.read(GINTSTS).unwrap() & GINAKEFF, 0);
    d.write(DCTL, CGINAK).unwrap();
    assert!(matches!(exchange(&mut d, 1, Kind::In), Answer::Data(..)));
    d.handshake(1, true);
    assert_eq!(d.read(0x928), Ok(XFRC | TXFE));
}
