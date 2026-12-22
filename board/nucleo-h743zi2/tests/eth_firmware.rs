use essiun_core::{
    board::BoardSystem,
    defmt_bridge::DefmtDecoder,
    rtt_poller::{RttPoller, RttPollerConfig},
    state::SaveState,
    time::Tick,
};
use essiun_nucleo_h743zi2::NucleoH743zi2System as Board;
use essiun_testkit::{
    ethernet::*,
    firmware::{build_h743_embassy_eth, build_h743_hal_eth},
};

fn advance(b: &mut Board, ticks: u64) {
    b.run_until(Tick(b.current_tick().0 + ticks));
    assert!(!b.is_halted(), "{}", b.debug_summary());
}

#[test]
fn hal_link_led() {
    let Some(elf) = build_h743_hal_eth(env!("CARGO_MANIFEST_DIR")) else {
        return;
    };
    let mut b = Board::new();
    b.load_elf(&elf).unwrap();
    advance(&mut b, 5_000_000);
    assert!(b.leds()[0]);
    b.plug_ethernet();
    advance(&mut b, 10_000_000);
    assert!(b.leds()[0]);
    advance(&mut b, 40_000_000);
    assert!(!b.leds()[0]);
    b.unplug_ethernet();
    advance(&mut b, 1_000_000);
    assert!(b.leds()[0]);
}

#[test]
fn embassy_udp() {
    let Some(elf) = build_h743_embassy_eth(env!("CARGO_MANIFEST_DIR")) else {
        return;
    };
    let mut b = Board::new();
    b.load_elf(&elf).unwrap();
    b.plug_ethernet();
    advance(&mut b, 800_000_000);
    let cap = b.rtt_capability().unwrap();
    let mut poller = RttPoller::with_config(RttPollerConfig {
        symbol_addr: None,
        sram_base: cap.scan_range.sram_base,
        sram_size: cap.scan_range.sram_size,
    });
    let (bytes, defmt) = poller.poll(cap.memory).unwrap();
    assert!(defmt);
    let lines = DefmtDecoder::from_elf(&elf).unwrap().decode(&bytes);
    assert!(lines.iter().any(|l| l.contains("link up")), "{lines:?}");
    b.take_ethernet_frames();
    b.push_ethernet_frame(arp_request()).unwrap();
    advance(&mut b, 500_000);
    let frames = b.take_ethernet_frames();
    assert_eq!(frames.len(), 1);
    check_arp(&frames[0].data);
    for n in [1, 18, 600, 1472] {
        let data: Vec<_> = (0..n).map(|i| i as u8).collect();
        b.push_ethernet_frame(EMBASSY.echo_request(&data)).unwrap();
        advance(&mut b, 500_000);
        let frames = b.take_ethernet_frames();
        assert_eq!(frames.len(), 1);
        EMBASSY.check_echo(&frames[0].data, &data);
    }
    for i in 0..8 {
        b.push_ethernet_frame(EMBASSY.echo_request(&[i; 600]))
            .unwrap();
    }
    advance(&mut b, 2_000_000);
    let frames = b.take_ethernet_frames();
    assert_eq!(frames.len(), 8);
    for (i, f) in frames.iter().enumerate() {
        EMBASSY.check_echo(&f.data, &[i as u8; 600]);
    }
    let data = [42; 1472];
    b.push_ethernet_frame(EMBASSY.echo_request(&data)).unwrap();
    advance(&mut b, 10000);
    let saved = b.save_state().unwrap();
    advance(&mut b, 200_000);
    let frames = b.take_ethernet_frames();
    assert_eq!(frames.len(), 1);
    EMBASSY.check_echo(&frames[0].data, &data);
    let until = b.current_tick();
    let end = b.save_state().unwrap();
    b.restore_state(&saved).unwrap();
    advance(&mut b, 200_000);
    assert_eq!(b.take_ethernet_frames(), frames);
    assert!(b.save_state().unwrap() == end);
    b.restore_state(&saved).unwrap();
    while b.current_tick() < until {
        assert!(b.step_one(), "{}", b.debug_summary());
    }
    assert_eq!(b.take_ethernet_frames(), frames);
    assert_eq!(b.current_tick(), until);
    assert!(b.save_state().unwrap() == end);
}
