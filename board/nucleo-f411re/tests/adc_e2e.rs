use essiun_core::{board::BoardSystem, board_io::BoardInput, time::Tick};
use essiun_nucleo_f411re::NucleoF411reSystem;
use essiun_stm32f411::{gpio::PortId, snapshot::Stm32f411Snapshot, usart::TxFrame};

fn run(elf: &[u8], chunk: Option<u64>) -> (Stm32f411Snapshot, Vec<TxFrame>, [u32; 4], u64, u64) {
    let mut board = NucleoF411reSystem::new();
    board.set_adc_voltage(0, 0.825).unwrap();
    board.set_adc_voltage(1, 1.650).unwrap();
    board.set_adc_voltage(4, 3.3).unwrap();
    board.load_elf(elf).unwrap();
    let mut start = None;
    let mut first = None;
    while board.current_tick().0 < 3000 {
        if let Some(size) = chunk {
            board.run_until(Tick((board.current_tick().0 + size).min(3000)));
        } else {
            board.step_one();
        }
        assert!(!board.is_halted(), "{:?}", board.halt_reason());
        let snapshot = board.snapshot();
        if start.is_none()
            && snapshot.adc.peek(8) & (1 << 30) == 0
            && snapshot.adc.next_event().is_some()
        {
            start = Some(board.current_tick().0.saturating_sub(1));
        }
        if first.is_none() && board.soc().peek(0x2000_0000, 2).unwrap_or(0) != 0 {
            first = Some(board.current_tick().0);
        }
    }
    let data = [0, 2, 4, 16].map(|o| board.soc().peek(0x2000_0000 + o, 2).unwrap());
    let snapshot = board.snapshot();
    let frames = board.soc_mut().bus_mut().take_tx_on_pin(PortId::A, 2);
    (
        snapshot,
        frames,
        data,
        start.unwrap_or(0),
        first.unwrap_or(0),
    )
}

#[test]
fn adc_dma_scan_poll_and_uart_are_partition_invariant() {
    let Some(elf) = essiun_testkit::firmware::build_m4_asm(env!("CARGO_MANIFEST_DIR"), "adc_demo")
    else {
        return;
    };
    let reference = run(&elf, None);
    assert_eq!(reference.2, [1024, 2048, 1502, 4095]);
    assert_eq!(reference.4 - reference.3, 30);
    let bytes: Vec<_> = reference.1.iter().map(|f| f.data as u8).collect();
    assert_eq!(bytes, b"0400 0800 05DE 0FFF ");
    for chunk in [1, 7, 64, 997] {
        let actual = run(&elf, Some(chunk));
        assert_eq!(actual.0, reference.0, "{chunk}");
        assert_eq!(actual.1, reference.1, "{chunk}");
        assert_eq!(actual.2, reference.2, "{chunk}");
    }
}
