use essiun_core::{
    board::{BoardControl, BoardSystem, UartRxAccept},
    board_io::{BoardInput, BoardSignals},
    time::Tick,
};
use essiun_nucleo_l476rg::NucleoL476rgSystem as Board;
use essiun_stm32l476::{
    gpio::PortId,
    sleep::{PowerState, StopMode},
};

fn boot(name: &str) -> Option<Board> {
    let elf = essiun_testkit::firmware::build_l476_asm(env!("CARGO_MANIFEST_DIR"), name)?;
    let mut b = Board::new();
    b.load_elf(&elf).unwrap();
    Some(b)
}
fn run(b: &mut Board, end: u64) {
    b.run_until(Tick(end));
    assert!(!b.is_halted(), "{}", b.debug_summary());
    assert_eq!(b.current_tick(), Tick(end));
}

#[test]
fn msi_and_pll_vcp_frames() {
    for (name, hz, bit_ticks, expected) in [
        ("hello", 4_000_000, 35, &b"Hello from L476\r\n"[..]),
        ("pll80", 80_000_000, 694, b"80"),
    ] {
        let Some(mut b) = boot(name) else { return };
        run(&mut b, 30_000);
        assert_eq!(b.sys_clk_hz(), hz);
        let cfg = b.uart_tx_line_config(0).unwrap();
        assert_eq!((cfg.bit_ticks_num, cfg.bit_ticks_den), (bit_ticks, 1));
        let frames = b.take_tx_on_pin(PortId::A, 2);
        assert_eq!(
            frames.iter().map(|f| f.data as u8).collect::<Vec<_>>(),
            expected
        );
        for pair in frames.windows(2) {
            assert_eq!(pair[1].end.0 - pair[0].end.0, 10 * bit_ticks);
        }
    }
}

#[test]
fn pll80_requires_four_wait_states() {
    let Some(mut b) = boot("low_latency") else {
        return;
    };
    b.soc_mut()
        .set_op_limit_policy(essiun_core::board::OpLimitPolicy::Strict);
    b.run_until(Tick(1000));
    assert!(
        b.halt_reason().is_some_and(|r| r.contains("LATENCY")),
        "{}",
        b.debug_summary()
    );
}

#[test]
fn tim6_and_systick_drive_ld2() {
    let Some(mut b) = boot("irq") else { return };
    let mut edges = vec![];
    let mut prev = false;
    for tick in 1..=3200 {
        run(&mut b, tick);
        let pad = b.gpio_pad_levels().unwrap() & 32 != 0;
        assert_eq!(pad, b.led_on());
        if pad != prev {
            edges.push(tick);
            prev = pad;
        }
    }
    assert_eq!(edges, [538, 1031, 1538, 2031, 2538, 3031]);
}

#[test]
fn dma1_ch7_tc_and_ch6_echo() {
    let Some(mut b) = boot("dma") else { return };
    run(&mut b, 3000);
    assert_eq!(b.drain_uart_tx(0), b"DMA!");
    for byte in b"OK" {
        assert!(matches!(
            b.push_uart_rx_paced(0, *byte),
            UartRxAccept::Accepted { .. }
        ));
    }
    run(&mut b, 6000);
    assert_eq!(b.drain_uart_tx(0), b"OK");
}

#[test]
fn falling_b1_triggers_exti13() {
    let Some(mut b) = boot("exti") else { return };
    run(&mut b, 2000);
    assert!(b.drain_uart_tx(0).is_empty());
    b.set_button("B1", true).unwrap();
    run(&mut b, 4000);
    assert_eq!(b.drain_uart_tx(0), b"B1");
}
const STOP2: PowerState = PowerState::Stop {
    mode: StopMode::Stop2,
};
#[test]
fn stop2_freezes_systick_and_repeatedly_wakes_on_b1() {
    let Some(mut b) = boot("stop2") else { return };
    run(&mut b, 500);
    assert_eq!(b.soc().power_state(), STOP2);
    let before = b.snapshot();
    assert_ne!(before.scs.systick_cvr, 0);
    run(&mut b, 40_000_007);
    let after = b.snapshot();
    assert_eq!(before.scs.systick_cvr, after.scs.systick_cvr);
    assert_eq!(before.executed_instructions, after.executed_instructions);
    assert!(after.executed_instructions < 500);
    assert!(b.soc().sleep_ff_ticks() >= 40_000_007 - 500);
    for time in [40_000_007, 40_004_007] {
        b.set_button("B1", true).unwrap();
        run(&mut b, time + 2000);
        assert_eq!(b.drain_uart_tx(0), b"MSI");
        assert_eq!(b.soc().power_state(), STOP2);
        b.set_button("B1", false).unwrap();
        run(&mut b, time + 4000);
    }
}

#[test]
fn lse_lpuart1_stop2_rx_wakes_and_echoes() {
    let Some(mut b) = boot("lpuart") else { return };
    run(&mut b, 15000);
    assert_eq!(b.soc().power_state(), STOP2);
    let frames = b.take_tx_on_pin(PortId::C, 1);
    assert_eq!(
        frames.iter().map(|f| f.data as u8).collect::<Vec<_>>(),
        b"LP"
    );
    assert_eq!(frames[1].end.0 - frames[0].end.0, 4167);
    assert!(b.push_rx_on_pin(PortId::C, 0, u16::from(b'X')));
    run(&mut b, 19166);
    assert_eq!(b.soc().power_state(), STOP2);
    run(&mut b, 19200);
    assert_ne!(b.soc().power_state(), STOP2);
    run(&mut b, 24000);
    let echo = b.take_tx_on_pin(PortId::C, 1);
    assert_eq!(echo.len(), 1);
    assert_eq!(echo[0].data, u16::from(b'X'));
}

#[test]
fn st_link_mco_drives_hse() {
    const CR: u32 = 0x4002_1000;
    const CFGR: u32 = CR + 8;
    for bypass in [0, 1 << 18] {
        let mut board = Board::new();
        let soc = board.soc_mut();
        let cr = soc.cpu_read32(CR).unwrap();
        soc.cpu_write32(CR, cr | bypass | (1 << 16)).unwrap();
        assert_ne!(soc.cpu_read32(CR).unwrap() & (1 << 17), 0);
        soc.cpu_write32(CFGR, 2).unwrap();
        assert_eq!(soc.cpu_read32(CFGR).unwrap() >> 2 & 3, 2);
        assert_eq!(board.sys_clk_hz(), 8_000_000);
        assert_eq!(board.fork().unwrap().sys_clk_hz(), 8_000_000);
    }
}

#[test]
fn mpu_loop() {
    use essiun_core::state::SaveState;
    let Some(elf) =
        essiun_testkit::firmware::build_l476_asm(env!("CARGO_MANIFEST_DIR"), "mpu_loop")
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
