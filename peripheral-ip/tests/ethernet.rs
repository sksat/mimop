use essiun_core::time::Tick;
use essiun_peripheral_ip::ethernet::{EthernetFrame, EthernetPort, Lan8742a, PushError};

#[test]
fn cable_bounds_padding_and_history() {
    let mut port = EthernetPort::default();
    let frame = EthernetFrame {
        start: Tick(1),
        end: Tick(2),
        data: vec![1; 60],
    };
    port.record_tx(frame.clone());
    assert_eq!(port.push(vec![0; 60]), Err(PushError::Unplugged));
    port.set_plugged(true);
    for n in [13, 1519] {
        assert_eq!(port.push(vec![1; n]), Err(PushError::InvalidLength(n)));
    }
    port.push(vec![1; 14]).unwrap();
    port.push(vec![2; 1518]).unwrap();
    let data = port.take_rx().unwrap();
    assert_eq!(&data[..14], &[1; 14]);
    assert_eq!(&data[14..], &[0; 46]);
    assert_eq!(port.take_rx().unwrap(), vec![2; 1518]);
    port.push(vec![3; 60]).unwrap();
    port.record_tx(frame.clone());
    port.set_plugged(false);
    assert_eq!(port.take_rx(), None);
    assert_eq!(port.transcript(), &[frame]);
    assert!(port.valid());
}

fn phy() -> Lan8742a {
    let mut phy = Lan8742a::new(1, 1000);
    phy.set_plugged(true, Tick(0));
    phy
}

#[test]
fn resets_masks_and_straps() {
    let mut p = phy();
    for (reg, value) in [
        (0, 0x1000),
        (1, 0x7809),
        (2, 7),
        (3, 0xc130),
        (4, 0x1e1),
        (5, 1),
        (6, 0x64),
        (7, 0x2000),
        (16, 1),
        (17, 2),
        (18, 0xe1),
        (24, 0xb9d),
        (31, 0x40),
    ] {
        assert_eq!(p.read(reg, Tick(0)), value, "reg {reg}");
    }
    for (reg, value) in [
        (2, 0xffff),
        (3, 0xffff),
        (4, 0xadff),
        (7, 0xb7ff),
        (9, 0),
        (16, 0xfc03),
        (27, 0xa800),
        (30, 0x1fe),
    ] {
        p.write(reg, 0xffff, Tick(0)).unwrap();
        assert_eq!(p.read(reg, Tick(0)), value, "reg {reg}");
    }
    p.write(18, 0x63, Tick(0)).unwrap();
    p.write(0, 0x8000, Tick(0)).unwrap();
    assert_ne!(p.read(0, Tick(0)) & 0x8000, 0);
    assert_eq!(p.read(0, Tick(1)), 0x2100);
    assert_eq!(p.address(), 3);
    assert_eq!(p.read(27, Tick(1)), 0xa800);
    assert_eq!(p.read(30, Tick(1)), 0);
    assert_eq!(p.read(2, Tick(1)), 7);
    assert!(!p.link_up(Tick(100)));
    assert!(p.link_up(Tick(101)));
    p.reset(Tick(101));
    assert_eq!(p.address(), 1);
    assert_ne!(p.read(0, Tick(101)) & 0x8000, 0);
    assert_eq!(p.read(27, Tick(102)), 0);
    assert!(!p.link_up(Tick(201)));
    assert!(p.link_up(Tick(202)));
    assert!(p.valid());
}

#[test]
fn negotiation_rate_change_and_latches() {
    let mut p = phy();
    p.set_tick_rate(Tick(49), 1500);
    assert!(!p.link_up(Tick(125)));
    let t = Tick(126);
    assert!(p.link_up(t));
    assert_eq!(p.read(1, t), 0x782d);
    assert_eq!(p.read(5, t), 0x41e1);
    assert_eq!(p.read(31, t), 0x1058);
    assert_eq!(p.read(29, t) & 0x4a, 0x4a);
    assert_eq!(p.read(29, t), 0);
    assert_eq!(p.read(6, t), 0x67);
    assert_eq!(p.read(6, t), 0x65);
    p.set_plugged(false, t);
    p.set_plugged(true, t);
    let t = Tick(276);
    assert!(p.link_up(t));
    assert_ne!(p.read(29, t) & 16, 0);
    assert_eq!(p.read(1, t) & 4, 0);
    assert_eq!(p.read(1, t) & 4, 4);
    assert!(p.valid());
}

#[test]
fn restart_selects_highest_common_ability() {
    let mut p = phy();
    for (i, (adv, status)) in [(0xe1, 8), (0x61, 20), (0x21, 4), (1, 0)]
        .into_iter()
        .enumerate()
    {
        let t = Tick(100 + i as u64 * 100);
        p.write(4, adv, t).unwrap();
        assert!(p.link_up(t));
        p.write(0, 0x1200, t).unwrap();
        assert_eq!(p.read(0, t), 0x1000);
        assert!(!p.link_up(Tick(t.0 + 99)));
        assert_eq!(p.read(31, Tick(t.0 + 100)) & 28, status);
        assert_eq!(p.link_up(Tick(t.0 + 100)), status != 0);
        assert!(p.valid());
    }
}

#[test]
fn isolation_power_and_forced_mode() {
    let mut p = phy();
    let t = Tick(100);
    p.write(0, 0x1400, t).unwrap();
    assert!(p.link_up(t));
    assert!(p.isolated(t));
    p.write(0, 0x800, t).unwrap();
    assert!(!p.link_up(Tick(300)));
    p.write(0, 0x100, Tick(300)).unwrap();
    assert!(!p.link_up(Tick(399)));
    let t = Tick(400);
    assert_eq!(p.speed_mbps(t), 10);
    assert!(p.full_duplex(t));
    assert_eq!(p.read(31, t), 0x54);
    assert_eq!(p.read(1, t) & 32, 0);
    p.write(0, 0x4100, t).unwrap();
    assert!(p.loopback(t));
    assert!(p.valid());
}

#[test]
fn indirect_access_and_retention() {
    let mut p = phy();
    let t = Tick(0);
    p.write(13, 3, t).unwrap();
    p.write(14, 0x8010, t).unwrap();
    p.write(13, 0x4003, t).unwrap();
    p.write(14, 0xffff, t).unwrap();
    assert!(p.isolated(t));
    p.write(0, 0x8000, t).unwrap();
    let t = Tick(1);
    for (dev, addr, value) in [
        (3, 0x8010, 0xfb0f),
        (3, 0x8061, 0xffff),
        (3, 0x8000, 0),
        (30, 8, 0x8000),
        (30, 11, 0x249),
    ] {
        p.write(13, dev, t).unwrap();
        p.write(14, addr, t).unwrap();
        p.write(13, 0x4000 | dev, t).unwrap();
        assert_eq!(p.read(14, t), value);
    }
    assert!(p.write(13, 0x8003, t).is_err());
    assert!(p.write(25, 0x8000, t).is_err());
    assert!(p.valid());
}

#[test]
fn alternate_interrupts_require_inactive_source_and_write_one() {
    let mut p = phy();
    p.write(17, 0x40, Tick(0)).unwrap();
    let t = Tick(100);
    p.write(29, 0x40, t).unwrap();
    assert_ne!(p.read(29, t) & 0x40, 0);
    assert_ne!(p.read(29, t) & 0x40, 0);
    p.set_plugged(false, t);
    p.write(29, 0x50, t).unwrap();
    assert_eq!(p.read(29, t) & 0x50, 0x10);
    assert_eq!(p.read(17, Tick(356)) & 2, 0);
}

#[test]
fn restored_reset_preserves_remaining_ticks_and_host_queue() {
    use essiun_core::state::{StateMeta, decode_state, encode_state};
    let mut p = Lan8742a::new(0, 25_000_000);
    p.reset(Tick(0));
    p.set_plugged(true, Tick(500));
    p.set_tick_rate(Tick(12500), 2_000_000);
    let mut port = EthernetPort::default();
    port.set_plugged(true);
    port.push(vec![42; 60]).unwrap();
    let bytes = encode_state(
        StateMeta {
            id: "ethernet",
            variant: &[],
            schema_version: 1,
            firmware_fingerprint: None,
        },
        &(p, port),
    )
    .unwrap();
    let (_, (mut p, mut port)) =
        decode_state::<(Lan8742a, EthernetPort)>(&bytes, "ethernet", 1).unwrap();
    assert!(p.valid() && port.valid());
    assert_eq!(port.take_rx(), Some(vec![42; 60]));
    assert_ne!(p.read(0, Tick(13499)) & 0x8000, 0);
    assert_eq!(p.read(0, Tick(13500)) & 0x8000, 0);
    assert!(!p.link_up(Tick(213499)));
    assert_eq!(p.speed_mbps(Tick(213500)), 100);
}
