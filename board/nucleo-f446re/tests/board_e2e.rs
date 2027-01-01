use mimop::{
    board::Board as BoardTrait,
    board_io::{BoardInput, BoardSignals},
    state::{SaveState, peek_state_header},
    time::Tick,
};
use mimop_nucleo_f446re::NucleoF446re as Board;
use mimop_stm32f4::gpio::PortId;
use mimop_testkit::firmware;

const DIR: &str = env!("CARGO_MANIFEST_DIR");

fn boot(elf: &[u8]) -> Board {
    let mut board = Board::new();
    board.load_elf(elf).unwrap();
    board.soc_mut().bus_mut().set_pad_edge_recording(true);
    board
}

fn run(board: &mut Board, end: u64) {
    board.run_until(Tick(end));
    assert!(!board.is_halted(), "{}", board.debug_summary());
}

fn blink(board: &mut Board) {
    let levels: Vec<_> = board
        .soc_mut()
        .bus_mut()
        .take_pad_edges()
        .into_iter()
        .filter(|e| e.port == PortId::A && e.pin == 5)
        .map(|e| e.level)
        .collect();
    assert!(levels.windows(2).any(|w| w == [true, false]), "{levels:?}");
}

#[test]
fn board_identity_and_sram() {
    let mut board = Board::new();
    assert_eq!(board.board_name(), "nucleo-f446re");
    let range = board.rtt_capability().unwrap().scan_range;
    assert_eq!(
        (range.sram_base, range.sram_size),
        (0x2000_0000, 128 * 1024)
    );
    let bytes = board.save_state().unwrap();
    let header = peek_state_header(&bytes).unwrap();
    assert_eq!(header.id, board.board_name());
    assert_eq!(header.schema_version, 20);
    assert_eq!(board.fork().unwrap().save_state().unwrap(), bytes);
    let mut other = mimop_nucleo_f411re::NucleoF411re::new();
    assert!(other.restore_state(&bytes).is_err());
    assert!(board.restore_state(&other.save_state().unwrap()).is_err());
}

#[test]
fn hello_and_ld2() {
    let Some(elf) = firmware::build_f446_asm(DIR, "hello") else {
        return;
    };
    let mut board = boot(&elf);
    run(&mut board, 100_000);
    assert_eq!(board.drain_uart_tx(0), b"Hello, Nucleo!\r\n");
    blink(&mut board);
}

#[test]
fn vcp_echo_and_b1_falling_edge_irq() {
    let Some(elf) = firmware::build_f446_asm(DIR, "irq_demo") else {
        return;
    };
    let mut board = boot(&elf);
    run(&mut board, 30_000);
    board.push_uart_rx(0, b'x');
    run(&mut board, 60_000);
    board.set_button("B1", true).unwrap();
    run(&mut board, 70_000);
    assert_eq!(board.drain_uart_tx(0), b"IRQ ready\r\nxB");
    board.set_button("B1", false).unwrap();
    run(&mut board, 80_000);
    assert!(board.drain_uart_tx(0).is_empty());
}

#[test]
fn dma_copy_and_vcp() {
    let Some(elf) = firmware::build_f446_asm(DIR, "dma_demo") else {
        return;
    };
    let mut board = boot(&elf);
    run(&mut board, 5_000);
    assert_eq!(board.drain_uart_tx(0), b"DMA OK");
    assert_eq!(
        [0, 4, 8, 12].map(|o| board.soc().peek(0x2000_0040 + o, 4).unwrap()),
        [0x1122_3344, 0x5566_7788, 0xaabb_ccdd, 0xdead_beef]
    );
}

#[test]
fn adc_scan_dma_and_vcp() {
    let Some(elf) = firmware::build_f446_asm(DIR, "adc_demo") else {
        return;
    };
    let mut board = boot(&elf);
    for (ch, v) in [(0, 0.825), (1, 1.65), (4, 3.3)] {
        board.set_adc_voltage(ch, v).unwrap();
    }
    run(&mut board, 3000);
    assert_eq!(board.drain_uart_tx(0), b"0400 0800 05DE 0FFF ");
}

#[test]
fn pll_180_vcp_frame_timing() {
    let Some(elf) = firmware::build_f446_asm(DIR, "pll180") else {
        return;
    };
    let mut board = boot(&elf);
    run(&mut board, 100_000);
    assert_eq!(board.sys_clk_hz(), 180_000_000);
    let clocks = board.snapshot().rcc;
    assert_eq!((clocks.pclk1_hz, clocks.pclk2_hz), (45_000_000, 90_000_000));
    let line = board.uart_tx_line_config(0).unwrap();
    let bit_ticks = 391 * 4;
    assert_eq!((line.bit_ticks_num, line.bit_ticks_den), (bit_ticks, 1));
    let frames = board.soc_mut().bus_mut().take_tx_on_pin(PortId::A, 2);
    assert_eq!(
        frames.iter().map(|f| f.data as u8).collect::<Vec<_>>(),
        b"180\r\n"
    );
    // Enabling TE sends one idle frame before the first data frame.
    assert!((20 * bit_ticks..20 * bit_ticks + 200).contains(&frames[0].end.0));
    for pair in frames.windows(2) {
        assert_eq!(pair[1].end.0 - pair[0].end.0, 10 * bit_ticks);
    }
}

#[test]
fn pll_180_requires_overdrive() {
    let Some(elf) = firmware::build_f446_asm(DIR, "no_overdrive") else {
        return;
    };
    let mut board = boot(&elf);
    board
        .soc_mut()
        .set_op_limit_policy(mimop::board::OpLimitPolicy::Strict);
    board.run_until(Tick(1000));
    assert!(
        board
            .halt_reason()
            .unwrap()
            .starts_with("unsupported: HCLK exceeds voltage scale limit")
    );
}

#[test]
fn embassy_timer_irq_blinky_and_vcp_echo() {
    let Some(fw) = firmware::build_f446_embassy(DIR) else {
        return;
    };
    let mut board = boot(&fw.blinky);
    run(&mut board, 50_000_000);
    assert!(board.led_on());
    run(&mut board, 60_000_000);
    assert!(!board.led_on());
    assert_eq!(board.sys_clk_hz(), 180_000_000);
    blink(&mut board);
    let mut board = boot(&fw.serial);
    run(&mut board, 600_000);
    assert_eq!(board.sys_clk_hz(), 180_000_000);
    assert_eq!(board.drain_uart_tx(0), b"Hello Embassy World!\r\n");
    board.push_uart_rx(0, b'!');
    run(&mut board, 650_000);
    assert_eq!(board.drain_uart_tx(0), b"!");
}

#[test]
fn hal_blinky_and_serial() {
    let Some(fw) = firmware::build_f446_hal(DIR) else {
        return;
    };
    let mut board = boot(&fw.blinky);
    run(&mut board, 250_000);
    assert_eq!(board.sys_clk_hz(), 180_000_000);
    blink(&mut board);
    let mut board = boot(&fw.serial);
    run(&mut board, 365_000_000);
    assert_eq!(board.sys_clk_hz(), 180_000_000);
    let snapshot = board.snapshot();
    assert_eq!(snapshot.rcc.pclk1_hz, 45_000_000);
    assert_eq!(snapshot.usart[1].brr, 4688);
    assert_eq!((snapshot.gpio[0].afrl >> 8) & 0xf, 7);
    let frames = board.soc_mut().bus_mut().take_tx_on_pin(PortId::A, 2);
    let bytes = frames.iter().map(|f| f.data as u8).collect::<Vec<_>>();
    assert_eq!(bytes, b"value: 00\r\nvalue: 01\r\n");
    let frame_ticks = 10 * 4 * u64::from(snapshot.usart[1].brr);
    for line in frames.as_chunks::<11>().0 {
        for pair in line.windows(2) {
            assert_eq!(pair[1].end.0 - pair[0].end.0, frame_ticks);
        }
    }
    // TIM1 waits two seconds after the last write to the transmit buffer.
    assert!(
        (360_000_000..=360_000_000 + 11 * frame_ticks + 256)
            .contains(&(frames[11].end.0 - frames[0].end.0))
    );
}

#[test]
fn st_link_mco_drives_hse() {
    const CR: u32 = 0x4002_3800;
    const CFGR: u32 = CR + 8;
    for bypass in [0, 1 << 18] {
        let mut board = Board::new();
        let soc = board.soc_mut();
        let cr = soc.cpu_read32(CR).unwrap();
        soc.cpu_write32(CR, cr | bypass | (1 << 16)).unwrap();
        assert_ne!(soc.cpu_read32(CR).unwrap() & (1 << 17), 0);
        soc.cpu_write32(CFGR, 1).unwrap();
        assert_eq!(soc.cpu_read32(CFGR).unwrap() >> 2 & 3, 1);
        assert_eq!(board.sys_clk_hz(), 8_000_000);
    }
}

#[test]
fn mpu_loop() {
    let Some(elf) = mimop_testkit::firmware::build_f446_asm(env!("CARGO_MANIFEST_DIR"), "mpu_loop")
    else {
        return;
    };
    let mut batch = Board::new();
    let mut stepped = Board::new();
    batch.load_elf(&elf).unwrap();
    stepped.load_elf(&elf).unwrap();
    batch.run_until(Tick(2000));
    for _ in 0..2000 {
        assert!(stepped.step_one());
        assert_eq!(stepped.soc().cpu().exception_number, 0);
    }
    assert_eq!(batch.current_tick(), Tick(2000));
    assert!(batch.save_state().unwrap() == stepped.save_state().unwrap());
    assert_eq!(batch.soc_mut().cpu_read32(0xe000_ed94), Ok(5));
    assert_eq!(batch.soc_mut().cpu_read32(0xe000_ed28), Ok(0));
    assert_ne!(batch.soc_mut().cpu_read32(0x2000_0000).unwrap(), 0);
}

// RM0390 SPI functional description. Slave echoes the previous frame.
#[test]
fn embassy_spi_slave_echo() {
    let Some(f) = firmware::build_f446_embassy(DIR) else {
        return;
    };
    let mut b = boot(&f.spi_slave);
    b.run_until(Tick(100_000));
    b.spi_transfer(mimop::board_io::SpiTransfer {
        bus: 1,
        hz: 10000,
        words: vec![0x58, 0],
    })
    .unwrap();
    b.run_until(Tick(300_000));
    assert!(!b.is_halted());
    assert_eq!(b.take_spi_result().unwrap().words, [Some(0x35), Some(0x58)]);
}
