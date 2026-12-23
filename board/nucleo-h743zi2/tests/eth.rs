use essiun_core::ethernet::{EthernetHost, LostFrames};
use essiun_core::{board::BoardSystem, state::SaveState, time::Tick};
use essiun_nucleo_h743zi2::NucleoH743zi2System as Board;

#[test]
fn host_losses() {
    let mut b = Board::new();
    b.plug_ethernet();
    b.push_frame(vec![0; 60]).unwrap();
    let bytes = b.save_state().unwrap();
    assert_eq!(
        b.take_lost_frames(),
        Some(LostFrames {
            count: 1,
            first: Tick(0)
        })
    );
    assert_eq!(bytes, b.save_state().unwrap());

    b.soc_mut().cpu_write32(0x580244d8, 7 << 15).unwrap();
    b.push_frame(vec![0; 60]).unwrap();
    assert_eq!(b.take_lost_frames(), None);
    b.soc_mut().bus_mut().sync(Tick(10_000));
    let lost = b.take_lost_frames().unwrap();
    assert_eq!(lost.count, 1);
    assert!(lost.first.0 > 0 && lost.first.0 <= 10_000);

    // RCC_AHB1RSTR, RCC_AHB1ENR, then the cable.
    for loss in [Some((0x58024480, 1 << 15)), Some((0x580244d8, 0)), None] {
        b.soc_mut().cpu_write32(0x58024480, 0).unwrap();
        b.soc_mut().cpu_write32(0x580244d8, 7 << 15).unwrap();
        for _ in 0..3 {
            b.push_frame(vec![0; 60]).unwrap();
        }
        match loss {
            Some((reg, value)) => b.soc_mut().cpu_write32(reg, value).unwrap(),
            None => b.unplug_ethernet(),
        }
        assert_eq!(b.take_lost_frames().unwrap().count, 3);
        assert_eq!(b.take_lost_frames(), None);
    }
}

#[test]
fn strap_and_cable() {
    let mut b = Board::new();
    assert!(b.push_ethernet_frame(vec![0; 60]).is_err());
    b.plug_ethernet();
    b.push_ethernet_frame(vec![1; 60]).unwrap();
    let bytes = b.save_state().unwrap();
    b.unplug_ethernet();
    b.restore_state(&bytes).unwrap();
    b.push_ethernet_frame(vec![2; 60]).unwrap();
    let s = b.soc_mut();
    for (a, v) in [
        (0x580244e0, 5),
        (0x58020000, 2 << 4),
        (0x58020020, 11 << 8),
        (0x58020800, 2 << 2),
        (0x58020820, 11 << 4),
        (0x580244d8, 1 << 15),
        (0x40028200, 0x2040d),
    ] {
        s.cpu_write32(a, v).unwrap();
    }
    s.bus_mut().sync(Tick(6528));
    assert_eq!(s.snapshot().eth.macmdiodr, 7);
    assert!(b.take_ethernet_frames().is_empty());
}
#[test]
fn firmware_load_lifetime() {
    let Some(elf) = essiun_testkit::firmware::build_h743_asm(env!("CARGO_MANIFEST_DIR"), "hello")
    else {
        return;
    };
    let mut b = Board::new();
    b.plug_ethernet();
    b.soc_mut().load_elf(&elf).unwrap();
    b.push_ethernet_frame(vec![1; 60]).unwrap();
    b.load_elf(&elf).unwrap();
    assert!(b.push_ethernet_frame(vec![2; 60]).is_err());
    b.plug_ethernet();
    b.push_ethernet_frame(vec![3; 60]).unwrap();
}

#[test]
fn capture_before_link_up() {
    use essiun_wave::{
        input::{Action, EthernetInput},
        pcap::{self, Packet},
        session::Session,
    };
    let mut b = Board::new();
    let mut bytes = vec![];
    let mut session = Session::new(Default::default());
    session.start_capture(&mut b, &mut bytes).unwrap();
    session
        .push_scenario_input(&mut b, Action::Ethernet(EthernetInput::Cable(true)))
        .unwrap();
    let packet = Packet {
        ns: 0,
        data: vec![7; 60],
    };
    session.start_packets(&b, vec![packet.clone()], 0).unwrap();
    let report = session.finish(&mut b).unwrap();
    assert_eq!(report.applied.events.len(), 2);
    assert_eq!(pcap::parse(&bytes).unwrap(), [packet]);
}
