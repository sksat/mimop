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
    b.run_until(Tick(50000));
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
    b.run_until(Tick(50500));
    let mut a = XiaoNrf52840::default();
    a.load_elf(&elf).unwrap();
    a.restore_state(&b.save_state().unwrap()).unwrap();
    b.run_until(Tick(58000));
    b.run_until(Tick(100000));
    while a.current_tick() < Tick(100000) {
        assert!(a.step_one(), "{}", a.debug_summary())
    }
    assert_eq!(b.drain_uart_tx(1), b"abc", "{}", b.debug_summary());
    assert_eq!(a.drain_uart_tx(1), b"abc");
    assert!(a.save_state().unwrap() == b.save_state().unwrap());
}
