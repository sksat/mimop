use mimop::{
    board::{Board, BoardInput, BoardSignals},
    state::SaveState,
    time::Tick,
};
use mimop_nrf52840_dk::Nrf52840Dk;
use mimop_testkit::firmware::build_nrf;
use mimop_xiao_nrf52840::XiaoNrf52840;
#[test]
fn hello() {
    let Some(elf) = build_nrf(env!("CARGO_MANIFEST_DIR"), "firmware-hal", "uart-hello") else {
        return;
    };
    let mut b = Nrf52840Dk::default();
    b.load_elf(&elf).unwrap();
    b.run_until(Tick(200000));
    assert_eq!(
        b.drain_uart_tx(0),
        b"Hello, World!\r\n",
        "{}",
        b.debug_summary()
    );
}
#[test]
fn echo() {
    let Some(elf) = build_nrf(env!("CARGO_MANIFEST_DIR"), "firmware-embassy", "echo") else {
        return;
    };
    let mut b = XiaoNrf52840::default();
    b.load_elf(&elf).unwrap();
    b.run_until(Tick(120000));
    for byte in b"abc" {
        assert!(
            matches!(
                b.push_uart_rx_paced(1, *byte),
                mimop::board::UartRxAccept::Accepted { .. }
            ),
            "{}",
            b.debug_summary()
        )
    }
    b.run_until(Tick(120500));
    let mut a = XiaoNrf52840::default();
    a.load_elf(&elf).unwrap();
    a.restore_state(&b.save_state().unwrap()).unwrap();
    b.run_until(Tick(128000));
    b.run_until(Tick(170000));
    while a.current_tick() < Tick(170000) {
        assert!(a.step_one(), "{}", a.debug_summary())
    }
    assert_eq!(b.drain_uart_tx(1), b"abc", "{}", b.debug_summary());
    assert_eq!(a.drain_uart_tx(1), b"abc");
    assert!(a.save_state().unwrap() == b.save_state().unwrap());
}

#[test]
fn controllers() {
    use mimop::bus_component::{BusComponentModel::*, BusComponentSpec, BusSignal::*};
    let Some(elf) = build_nrf(
        env!("CARGO_MANIFEST_DIR"),
        "firmware-embassy",
        "controllers",
    ) else {
        return;
    };
    let mut b = Nrf52840Dk::default();
    b.load_elf(&elf).unwrap();
    b.attach_bus_component(&BusComponentSpec {
        model: SpiNorW25q16,
        address: None,
        pins: vec![
            (Sck, "P0.02".into()),
            (Mosi, "P0.03".into()),
            (Miso, "P0.04".into()),
        ],
        instance: Some(3),
    })
    .unwrap();
    b.attach_bus_component(&BusComponentSpec {
        model: I2cRegisterFile,
        address: Some(80),
        pins: vec![(Scl, "P0.26".into()), (Sda, "P0.27".into())],
        instance: Some(1),
    })
    .unwrap();
    b.run_until(Tick(500000));
    assert_ne!(
        b.gpio_output_state().output & (1 << 13),
        0,
        "{}",
        b.debug_summary()
    );
    assert!(b.bus_components().iter().all(|r| r.ever_routed));
    b.restore_state(&b.save_state().unwrap()).unwrap();
}

#[test]
fn hal_twim() {
    use mimop::{
        bus_component::{BusComponentModel::*, BusComponentSpec, BusSignal::*},
        rtt_poller::{RttPoller, RttPollerConfig},
    };
    let Some(elf) = build_nrf(env!("CARGO_MANIFEST_DIR"), "firmware-hal", "twim-demo") else {
        return;
    };
    let mut b = Nrf52840Dk::default();
    b.load_elf(&elf).unwrap();
    b.attach_bus_component(&BusComponentSpec {
        model: I2cRegisterFile,
        address: Some(0x1a),
        pins: vec![(Scl, "P0.30".into()), (Sda, "P0.31".into())],
        instance: Some(1),
    })
    .unwrap();
    b.run_until(Tick(100000));
    b.set_button("B2", true).unwrap();
    b.run_until(Tick(4000000));
    let range = b.rtt_capability().unwrap().scan_range;
    let mut poller = RttPoller::with_config(RttPollerConfig {
        symbol_addr: None,
        sram_base: range.sram_base,
        sram_size: range.sram_size,
    });
    let (data, _) = poller.poll(b.rtt_capability().unwrap().memory).unwrap();
    let log = String::from_utf8_lossy(&data);
    assert!(log.contains("Result: Ok"), "{} {log}", b.debug_summary());
}
