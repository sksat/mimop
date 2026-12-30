use super::EmulatorBridge;
use mimop_core::board::BoardSystem;
use mimop_core::board_io::BoardInput;
use mimop_nucleo_h743zi2::NucleoH743zi2System;
use mimop_record::{
    pcap::{self, Packet},
    session::Session,
};
use mimop_testkit::firmware::build_h743_eth_ping;

fn packets(mut bytes: &[u8]) -> Vec<Packet> {
    let mut packets = Vec::new();
    while !bytes.is_empty() {
        let ns = u64::from_le_bytes(bytes[..8].try_into().unwrap());
        let len = u16::from_le_bytes(bytes[9..11].try_into().unwrap()) as usize;
        let data = bytes[11..11 + len].to_vec();
        assert_eq!(bytes[8], data[11] - 1);
        packets.push(Packet { ns, data });
        bytes = &bytes[11 + len..];
    }
    packets
}

#[test]
fn pico_has_no_cable() {
    let mut b = EmulatorBridge::new("pico").unwrap();
    assert!(b.input_capabilities_json().contains("\"ethernet\":false"));
    assert_eq!(b.ethernet_cable(), None);
    assert!(b.set_ethernet_cable(true).is_err());
    assert!(b.drain_ethernet_frames().is_empty());
}

#[test]
fn free_run_matches_capture() {
    let Some(elf) = build_h743_eth_ping() else {
        return;
    };
    let mut board = NucleoH743zi2System::new();
    board.load_elf(&elf).unwrap();
    board.ethernet().unwrap().set_cable(true);
    let mut bytes = vec![];
    let mut s = Session::new(Default::default());
    s.start_capture(&mut board, &mut bytes).unwrap();
    s.run_until(&mut board, 7_000_000).unwrap();
    s.finish(&mut board).unwrap();
    let expected = pcap::parse(&bytes).unwrap();
    assert_eq!(expected.len(), 1);
    assert_eq!(&expected[0].data[20..22], &[0, 1]);

    let mut b = EmulatorBridge::new("nucleo-h743zi2").unwrap();
    assert!(b.input_capabilities_json().contains("\"ethernet\":true"));
    for slice in [7_000_000., 13793.] {
        b.load_elf(&elf).unwrap();
        assert_eq!(b.ethernet_cable(), Some(false));
        b.set_ethernet_cable(true).unwrap();
        let mut frames = vec![];
        while b.current_tick() < 7_000_000. {
            b.run_slice(slice);
            frames.extend(b.drain_ethernet_frames());
        }
        assert_eq!(b.led_mask().unwrap() >> 8, 100);
        assert_eq!(packets(&frames), expected);
    }
    let state = b.save_state(false).unwrap();
    b.run_slice(7_000_000.);
    b.set_ethernet_cable(false).unwrap();
    b.restore_state(&state).unwrap();
    assert_eq!(b.ethernet_cable(), Some(true));
    assert!(b.drain_ethernet_frames().is_empty());
}

#[cfg(feature = "scenario")]
#[test]
fn scenario_matches_capture() {
    use mimop_scenario::{
        runner::{Progress, RunConfig},
        ts::{TsRun, compile},
    };
    const SOURCE: &str = include_str!("../../../examples/scenarios/nucleo_eth_udp.ts");
    let Some(elf) = build_h743_eth_ping() else {
        return;
    };
    let mut board = NucleoH743zi2System::new();
    board.load_elf(&elf).unwrap();
    let mut bytes = vec![];
    let mut s = Session::new(mimop_record::session::SessionOptions { step_mode: true });
    s.start_capture(&mut board, &mut bytes).unwrap();
    let mut run = TsRun::start(
        &mut board,
        s,
        RunConfig {
            seed: 1,
            limit_ticks: None,
        },
        compile(SOURCE, "scenario.ts").unwrap(),
        |_, _| Ok(()),
    );
    assert!(matches!(run.resume(&mut board, u64::MAX), Progress::Done(out) if out.passed));
    run.finish(&mut board).unwrap();
    let expected = pcap::parse(&bytes).unwrap();
    assert_eq!(expected.len(), 10);
    let mut b = EmulatorBridge::new("nucleo-h743zi2").unwrap();
    b.load_elf(&elf).unwrap();
    b.scenario_start(SOURCE, "1", None).unwrap();
    assert!(b.set_ethernet_cable(false).is_err());
    let mut frames = vec![];
    while b.scenario_active() {
        let result = b.scenario_resume(9973.);
        frames.extend(b.drain_ethernet_frames());
        if !b.scenario_active() {
            assert_eq!(
                serde_json::from_str::<serde_json::Value>(&result).unwrap()["passed"],
                true
            );
        }
    }
    assert_eq!(packets(&frames), expected);
    let peer = format!(
        r#"export default async function(s){{
        s.ethernet.plug();
        await s.wait(s.ethernet.frame());
        s.ethernet.send({:?});
    }}"#,
        expected[1].data
    );
    b.scenario_start(&peer, "1", None).unwrap();
    b.scenario_resume(1e9);
    assert!(!b.scenario_active());
    b.step_batch(250_000);
    assert_eq!(packets(&b.drain_ethernet_frames()), expected[..3]);
    let pending = r#"export default async function(s) {
        s.ethernet.plug();
        s.ethernet.send(new Uint8Array(60));
        await s.sleep("1ms");
    }"#;
    b.scenario_start(pending, "1", None).unwrap();
    assert!(b.scenario_active());
    b.scenario_stop();
    b.set_ethernet_cable(false).unwrap();
    assert_eq!(b.drain_ethernet_frames().len(), 71);
}

#[test]
fn reset_between_large_slices_matches_capture() {
    use mimop_record::input::Action;
    use mimop_testkit::firmware::build_h743_eth_ping_with_flags;
    let Some(elf) = build_h743_eth_ping_with_flags(&["-DDIVIDE_HSI"]) else {
        return;
    };
    const SLICE: u64 = 1_000_000;
    let mut board = NucleoH743zi2System::new();
    board.load_elf(&elf).unwrap();
    board.ethernet().unwrap().set_cable(true);
    let mut bytes = vec![];
    let mut s = Session::new(Default::default());
    s.start_capture(&mut board, &mut bytes).unwrap();
    s.run_until(&mut board, SLICE).unwrap();
    assert_eq!(board.sys_clk_hz(), 8_000_000);
    let reset_tick = board.current_tick().0;
    s.push_scenario_input(&mut board, Action::Reset).unwrap();
    assert_eq!(board.sys_clk_hz(), 64_000_000);
    s.run_until(&mut board, reset_tick + SLICE).unwrap();
    s.finish(&mut board).unwrap();
    let expected = pcap::parse(&bytes).unwrap();
    assert_eq!(expected.len(), 2);

    let mut b = EmulatorBridge::new("nucleo-h743zi2").unwrap();
    b.load_elf(&elf).unwrap();
    b.set_ethernet_cable(true).unwrap();
    b.run_slice(SLICE as f64);
    assert_eq!(b.current_tick(), reset_tick as f64);
    b.board_reset().unwrap();
    assert_eq!(b.ethernet_cable(), Some(true));
    assert_eq!(packets(&b.drain_ethernet_frames()), expected[..1]);
    b.run_slice(SLICE as f64);
    assert_eq!(packets(&b.drain_ethernet_frames()), expected[1..]);
}

#[test]
fn reset_preserves_frames_from_single_steps() {
    use mimop_testkit::firmware::build_h743_eth_ping_with_flags;
    let Some(elf) = build_h743_eth_ping_with_flags(&["-DDIVIDE_HSI"]) else {
        return;
    };
    let mut b = EmulatorBridge::new("nucleo-h743zi2").unwrap();
    b.load_elf(&elf).unwrap();
    b.set_ethernet_cable(true).unwrap();
    while b.current_tick() < 1_000_000. {
        assert!(b.step_one());
    }
    b.board_reset().unwrap();
    assert_eq!(packets(&b.drain_ethernet_frames()).len(), 1);
}
